use super::{ExecutablePathError, WindowInfo};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_GEN_FAILURE, ERROR_INVALID_PARAMETER, FILETIME, GetLastError, HWND,
    LPARAM, RECT, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};
use windows_sys::core::BOOL;

pub(crate) fn list_windows() -> Result<Vec<WindowInfo>, String> {
    let mut windows = Vec::new();
    let enumeration_succeeded = unsafe {
        EnumWindows(
            Some(collect_window),
            (&mut windows as *mut Vec<WindowInfo>) as LPARAM,
        )
    };

    if enumeration_succeeded == 0 {
        return Err("window_enumeration_failed".to_owned());
    }

    Ok(windows)
}

pub(crate) fn foreground_process_id() -> Result<Option<u32>, String> {
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return Ok(None);
    }
    let mut process_id = 0;
    if unsafe { GetWindowThreadProcessId(window, &mut process_id) } == 0 || process_id == 0 {
        return Err("Failed to identify the foreground window process".to_owned());
    }
    Ok(Some(process_id))
}

unsafe extern "system" fn collect_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if unsafe { IsWindowVisible(hwnd) } == 0 || !has_area(hwnd) {
        return 1;
    }

    let title_length = unsafe { GetWindowTextLengthW(hwnd) };
    if title_length <= 0 {
        return 1;
    }

    let mut title_buffer = vec![0_u16; title_length as usize + 1];
    let copied_length =
        unsafe { GetWindowTextW(hwnd, title_buffer.as_mut_ptr(), title_buffer.len() as i32) };
    if copied_length <= 0 {
        return 1;
    }

    let mut process_id = 0;
    if unsafe { GetWindowThreadProcessId(hwnd, &mut process_id) } == 0 || process_id == 0 {
        return 1;
    }

    let (exe_path, exe_path_error) = match executable_path(process_id) {
        Ok(path) => (Some(path), None),
        Err(error) => (None, Some(error)),
    };
    let exe_name = exe_path.as_deref().and_then(executable_name);
    let windows = unsafe { &mut *(lparam as *mut Vec<WindowInfo>) };
    windows.push(WindowInfo {
        title: String::from_utf16_lossy(&title_buffer[..copied_length as usize]),
        exe_name,
        exe_path,
        exe_path_error,
        last_active: None,
        process_id,
        window_id: hwnd as usize,
    });

    1
}

// Some frameworks such as Delphi's VCL keep a visible zero-sized application window titled like
// the main form; it stands in for the app only while minimized.
fn has_area(hwnd: HWND) -> bool {
    if unsafe { IsIconic(hwnd) } != 0 {
        return true;
    }
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return true;
    }
    rect.right > rect.left && rect.bottom > rect.top
}

pub(crate) fn executable_path(process_id: u32) -> Result<String, ExecutablePathError> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
    if process.is_null() {
        return Err(path_error(unsafe { GetLastError() }));
    }
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    handle_executable_path(&process)
}

/// Returns when the process was created, in 100-nanosecond intervals since 1601.
pub(crate) fn process_creation_time(process_id: u32) -> Option<u64> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
    if process.is_null() {
        return None;
    }
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    let succeeded = unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    (succeeded != 0)
        .then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// Returns the process's mandatory integrity level, such as 0x2000 for medium or 0x3000 for high.
pub(crate) fn integrity_level(process_id: u32) -> Result<u32, String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
    if process.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut length = 0_u32;
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            std::ptr::null_mut(),
            0,
            &mut length,
        )
    };
    if (length as usize) < size_of::<TOKEN_MANDATORY_LABEL>() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    // u64 elements keep the label and the SID that follows it aligned.
    let mut buffer = vec![0_u64; (length as usize).div_ceil(size_of::<u64>())];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            length,
            &mut length,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let label = unsafe { &*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>() };
    let sid = label.Label.Sid;
    let count = unsafe { *GetSidSubAuthorityCount(sid) };
    if count == 0 {
        return Err("The integrity label has no subauthority".to_owned());
    }
    Ok(unsafe { *GetSidSubAuthority(sid, u32::from(count) - 1) })
}

fn handle_executable_path(process: &OwnedHandle) -> Result<String, ExecutablePathError> {
    let mut path_buffer = vec![0_u16; 32_768];
    let mut path_length = path_buffer.len() as u32;
    let query_succeeded = unsafe {
        QueryFullProcessImageNameW(
            process.as_raw_handle(),
            0,
            path_buffer.as_mut_ptr(),
            &mut path_length,
        )
    };
    if query_succeeded == 0 {
        return Err(path_error(unsafe { GetLastError() }));
    }
    if path_length == 0 {
        return Err(ExecutablePathError::Unknown);
    }

    Ok(String::from_utf16_lossy(
        &path_buffer[..path_length as usize],
    ))
}

pub(crate) struct TerminableProcess(OwnedHandle);

impl TerminableProcess {
    // The path is read from the opened handle so a reused process ID cannot be terminated by mistake.
    pub(crate) fn open(process_id: u32) -> Result<(Self, String), ExecutablePathError> {
        let process = unsafe {
            OpenProcess(
                PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                process_id,
            )
        };
        if process.is_null() {
            return Err(path_error(unsafe { GetLastError() }));
        }
        let process = unsafe { OwnedHandle::from_raw_handle(process) };
        let path = handle_executable_path(&process)?;
        Ok((Self(process), path))
    }

    pub(crate) fn terminate(&self) -> std::io::Result<()> {
        if unsafe { TerminateProcess(self.0.as_raw_handle(), 1) } != 0 || self.wait(0)? {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    pub(crate) fn wait(&self, timeout_ms: u32) -> std::io::Result<bool> {
        match unsafe { WaitForSingleObject(self.0.as_raw_handle(), timeout_ms) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(std::io::Error::last_os_error()),
        }
    }
}

fn path_error(error: u32) -> ExecutablePathError {
    match error {
        ERROR_ACCESS_DENIED => ExecutablePathError::AccessDenied,
        ERROR_INVALID_PARAMETER => ExecutablePathError::ProcessUnavailable,
        // A process whose threads have all exited but that is still referenced by an open handle
        // has no image left to query.
        ERROR_GEN_FAILURE => ExecutablePathError::ProcessUnavailable,
        _ => ExecutablePathError::Unknown,
    }
}

fn executable_name(path: &str) -> Option<String> {
    path.rsplit('\\')
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::{TerminableProcess, executable_name, executable_path};

    #[test]
    fn gets_current_process_path_and_executable_name() {
        let path = executable_path(std::process::id()).expect("current process path");
        let current_exe = std::env::current_exe().expect("current executable");

        assert!(std::path::Path::new(&path).is_absolute());
        assert_eq!(
            executable_name(&path).as_deref(),
            current_exe.file_name().and_then(|name| name.to_str())
        );
    }

    #[test]
    fn extracts_unicode_name_and_rejects_empty_name() {
        assert_eq!(
            executable_name(r"C:\Games\ゲーム.exe").as_deref(),
            Some("ゲーム.exe")
        );
        assert_eq!(executable_name("C:\\"), None);
    }

    #[test]
    fn terminates_opened_process_and_reports_its_path() {
        let mut child = std::process::Command::new("ping.exe")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("child process");
        let (process, path) = TerminableProcess::open(child.id()).expect("open child");

        assert_eq!(
            executable_name(&path)
                .as_deref()
                .map(str::to_lowercase)
                .as_deref(),
            Some("ping.exe")
        );
        assert!(!process.wait(0).unwrap());
        process.terminate().unwrap();
        assert!(process.wait(3000).unwrap());
        process.terminate().unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(1));
    }
}
