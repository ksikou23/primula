use std::collections::{HashMap, HashSet};
use std::io;
use std::mem::size_of;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_NO_MORE_FILES, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

pub(crate) struct ProcessInfo {
    pub(crate) id: u32,
    pub(crate) parent_id: u32,
    pub(crate) name: String,
}

struct Snapshot(HANDLE);

impl Drop for Snapshot {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub(crate) fn list_processes() -> io::Result<Vec<ProcessInfo>> {
    let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let snapshot = Snapshot(handle);
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut result = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    let mut processes = Vec::new();
    while result != 0 {
        let length = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        processes.push(ProcessInfo {
            id: entry.th32ProcessID,
            parent_id: entry.th32ParentProcessID,
            name: String::from_utf16_lossy(&entry.szExeFile[..length]),
        });
        result = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    let error = unsafe { GetLastError() };
    if error != ERROR_NO_MORE_FILES {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    Ok(processes)
}

/// Collects the processes started by the roots and by their descendants, excluding the roots.
/// A process created before its recorded parent holds a parent process ID that was reused, so it
/// and processes whose creation time is unknown are left out.
pub(crate) fn launched_descendants(
    roots: &[u32],
    processes: &[ProcessInfo],
    mut created_at: impl FnMut(u32) -> Option<u64>,
) -> HashSet<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for process in processes {
        if process.id != process.parent_id {
            children
                .entry(process.parent_id)
                .or_default()
                .push(process.id);
        }
    }
    let mut times = HashMap::new();
    let mut time = |id: u32| *times.entry(id).or_insert_with(|| created_at(id));
    let mut descendants = HashSet::new();
    let mut pending = roots.to_vec();
    while let Some(parent) = pending.pop() {
        let Some(parent_created) = time(parent) else {
            continue;
        };
        for &child in children.get(&parent).into_iter().flatten() {
            if roots.contains(&child) || descendants.contains(&child) {
                continue;
            }
            if time(child).is_some_and(|created| created >= parent_created) {
                descendants.insert(child);
                pending.push(child);
            }
        }
    }
    descendants
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(id: u32, parent_id: u32) -> ProcessInfo {
        ProcessInfo {
            id,
            parent_id,
            name: String::new(),
        }
    }

    #[test]
    fn launched_descendants_follow_parents_created_earlier() {
        let processes = [
            process(10, 1),
            process(11, 10),
            process(12, 11),
            process(13, 10),
            process(14, 10),
            process(15, 14),
            process(20, 1),
            process(0, 0),
        ];
        // 13 predates 10, so it belongs to an exited process whose ID 10 reuses; 14's time is
        // unknown, so neither it nor its child is trusted.
        let created = |id| match id {
            10 => Some(100),
            11 => Some(110),
            12 => Some(120),
            13 => Some(50),
            15 => Some(150),
            20 => Some(200),
            _ => None,
        };
        assert_eq!(
            launched_descendants(&[10], &processes, created),
            HashSet::from([11, 12])
        );
        assert_eq!(
            launched_descendants(&[10, 11], &processes, created),
            HashSet::from([12])
        );
        assert!(launched_descendants(&[99], &processes, created).is_empty());
        assert!(launched_descendants(&[14], &processes, created).is_empty());
    }

    #[test]
    fn launched_descendants_include_a_spawned_child() {
        let mut child = std::process::Command::new("ping.exe")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("child process");
        let processes = list_processes().unwrap();
        let descendants = launched_descendants(
            &[std::process::id()],
            &processes,
            crate::windows::process_creation_time,
        );
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(descendants.contains(&child.id()));
    }
}
