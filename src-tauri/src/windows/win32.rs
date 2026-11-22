use super::{ExecutablePathError, WindowInfo};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, GetLastError, HWND, LPARAM,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible,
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

pub(crate) fn foreground_executable() -> Result<Option<String>, String> {
    foreground_process_id()?
        .map(executable_path)
        .transpose()
        .map_err(|error| format!("Failed to inspect foreground process: {error:?}"))
}

unsafe extern "system" fn collect_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if unsafe { IsWindowVisible(hwnd) } == 0 {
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

pub(crate) fn executable_path(process_id: u32) -> Result<String, ExecutablePathError> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
    if process.is_null() {
        return Err(path_error(unsafe { GetLastError() }));
    }

    let mut path_buffer = vec![0_u16; 32_768];
    let mut path_length = path_buffer.len() as u32;
    let query_succeeded = unsafe {
        QueryFullProcessImageNameW(process, 0, path_buffer.as_mut_ptr(), &mut path_length)
    };
    let query_error = if query_succeeded == 0 {
        Some(unsafe { GetLastError() })
    } else {
        None
    };
    unsafe {
        CloseHandle(process);
    }

    if let Some(error) = query_error {
        return Err(path_error(error));
    }
    if path_length == 0 {
        return Err(ExecutablePathError::Unknown);
    }

    Ok(String::from_utf16_lossy(
        &path_buffer[..path_length as usize],
    ))
}

fn path_error(error: u32) -> ExecutablePathError {
    match error {
        ERROR_ACCESS_DENIED => ExecutablePathError::AccessDenied,
        ERROR_INVALID_PARAMETER => ExecutablePathError::ProcessUnavailable,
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
    use super::{executable_name, executable_path};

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
}
