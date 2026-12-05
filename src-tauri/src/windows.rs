#[cfg(target_os = "windows")]
pub(crate) mod icons;
#[cfg(target_os = "windows")]
pub(crate) mod processes;
#[cfg(target_os = "windows")]
mod win32;
#[cfg(target_os = "windows")]
pub(crate) use win32::TerminableProcess;
#[cfg(target_os = "windows")]
pub(crate) use win32::executable_path;
#[cfg(target_os = "windows")]
pub(crate) use win32::foreground_executable;
#[cfg(target_os = "windows")]
pub(crate) use win32::foreground_process_id;
#[cfg(target_os = "windows")]
pub(crate) use win32::list_windows as enumerate_windows;
#[cfg(target_os = "windows")]
pub(crate) use win32::process_creation_time;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowInfo {
    pub(crate) title: String,
    pub(crate) exe_name: Option<String>,
    pub(crate) exe_path: Option<String>,
    pub(crate) exe_path_error: Option<ExecutablePathError>,
    pub(crate) last_active: Option<u64>,
    pub(crate) process_id: u32,
    #[serde(skip_serializing)]
    pub(crate) window_id: usize,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExecutablePathError {
    AccessDenied,
    ProcessUnavailable,
    Unknown,
}

#[tauri::command]
pub(crate) async fn list_windows(app: tauri::AppHandle) -> Result<Vec<WindowInfo>, String> {
    #[cfg(target_os = "windows")]
    {
        use tauri::Manager;
        let mut windows = win32::list_windows()?;
        app.state::<crate::foreground::ForegroundMonitor>()
            .rank_windows(&mut windows)?;
        Ok(windows)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn window_executable_icon(exe_path: String) -> Result<Option<Vec<u8>>, String> {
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
