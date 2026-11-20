#[cfg(target_os = "windows")]
pub(crate) mod processes;
#[cfg(target_os = "windows")]
mod win32;
#[cfg(target_os = "windows")]
pub(crate) use win32::executable_path;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowInfo {
    title: String,
    exe_name: Option<String>,
    exe_path: Option<String>,
    exe_path_error: Option<ExecutablePathError>,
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
