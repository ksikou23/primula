#[cfg(target_os = "windows")]
mod icons;
#[cfg(target_os = "windows")]
pub(crate) mod processes;
#[cfg(target_os = "windows")]
mod win32;
#[cfg(target_os = "windows")]
pub(crate) use win32::executable_path;
#[cfg(target_os = "windows")]
pub(crate) use win32::foreground_executable;
#[cfg(target_os = "windows")]
pub(crate) use win32::list_windows as enumerate_windows;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowInfo {
    pub(crate) title: String,
    pub(crate) exe_name: Option<String>,
    pub(crate) exe_path: Option<String>,
    pub(crate) exe_path_error: Option<ExecutablePathError>,
    #[serde(skip_serializing)]
    pub(crate) process_id: u32,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExecutablePathError {
    AccessDenied,
    ProcessUnavailable,
    Unknown,
}

#[tauri::command]
pub(crate) async fn list_windows() -> Result<Vec<WindowInfo>, String> {
    #[cfg(target_os = "windows")]
    {
        win32::list_windows()
    }

    #[cfg(not(target_os = "windows"))]
    {
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn window_executable_icon(exe_path: String) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "windows")]
    {
        icons::executable_icon(&exe_path).map_err(|error| {
            eprintln!("Failed to retrieve executable icon for {exe_path}: {error}");
            "icon_unavailable".to_owned()
        })
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = exe_path;
        Err("unsupported_platform".to_owned())
    }
}
