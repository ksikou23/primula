#[cfg(target_os = "windows")]
mod win32;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowInfo {
    title: String,
    exe_name: Option<String>,
    exe_path: Option<String>,
}

#[tauri::command]
pub(crate) fn list_windows() -> Result<Vec<WindowInfo>, String> {
    #[cfg(target_os = "windows")]
    {
        win32::list_windows()
    }

    #[cfg(not(target_os = "windows"))]
    {
        Err("unsupported_platform".to_owned())
    }
}
