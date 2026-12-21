use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::settings::SettingsState;

#[cfg(target_os = "windows")]
use tauri_plugin_autostart::ManagerExt;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowsStartupStatus {
    available: bool,
    enabled: Option<bool>,
}

pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "windows")]
    let args: Vec<String> = std::env::args().collect();
    let start_in_tray = if crate::games::shortcut::requested_game(&args).is_some() {
        // Started by a game's shortcut, Primula stays in the tray while the game starts, when
        // there is a tray to reach it from.
        match app.state::<SettingsState>().get() {
            Ok(settings) => settings.tray_enabled,
            Err(error) => {
                eprintln!("Failed to load tray settings: {error}");
                false
            }
        }
    } else {
        args.iter().any(|argument| argument == "--autostart")
            && match app.state::<SettingsState>().start_in_tray_on_startup() {
                Ok(start_in_tray) => start_in_tray,
                Err(error) => {
                    eprintln!("Failed to load Windows startup behavior: {error}");
                    false
                }
            }
    };
    #[cfg(not(target_os = "windows"))]
    let start_in_tray = false;

    let window = app
        .get_webview_window("main")
        .ok_or("Missing main window")?;
    match app.state::<SettingsState>().remember_window() {
        Ok(true) => crate::window_state::restore(&window),
        Ok(false) => {}
        Err(error) => eprintln!("Failed to load whether to remember the window: {error}"),
    }
    if !start_in_tray {
        window.show()?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn get_windows_startup_status(app: AppHandle) -> Result<WindowsStartupStatus, String> {
    #[cfg(target_os = "windows")]
    {
        return Ok(WindowsStartupStatus {
            available: true,
            enabled: Some(
                app.autolaunch()
                    .is_enabled()
                    .map_err(|error| error.to_string())?,
            ),
        });
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Ok(WindowsStartupStatus {
            available: false,
            enabled: None,
        })
    }
}

#[tauri::command]
pub(crate) fn set_windows_startup_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let manager = app.autolaunch();
        return if enabled {
            manager.enable()
        } else {
            manager.disable()
        }
        .map_err(|error| error.to_string());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, enabled);
        Err("Windows startup is not supported on this platform".to_owned())
    }
}
