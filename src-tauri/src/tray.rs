use std::io::{self, Write};
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, State, WindowEvent};

const SETTINGS_FILE: &str = "tray.json";

#[derive(Deserialize, Serialize)]
struct TraySettings {
    enabled: bool,
}

struct TrayStatus {
    enabled: bool,
    load_error: Option<String>,
}

pub(crate) struct TrayState {
    status: Mutex<TrayStatus>,
    icon: TrayIcon,
    show: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

fn load_settings(path: &Path) -> io::Result<TraySettings> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(TraySettings { enabled: true }),
        Err(error) => Err(error),
    }
}

fn save_settings(path: &Path, enabled: bool) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing settings directory"))?;
    std::fs::create_dir_all(parent)?;
    let temporary = parent.join(format!(".tray-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        serde_json::to_writer(&mut file, &TraySettings { enabled }).map_err(io::Error::other)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() && temporary.exists() {
        if let Err(error) = std::fs::remove_file(&temporary) {
            eprintln!("Failed to remove temporary tray settings: {error}");
        }
    }
    result
}

fn settings_path(app: &tauri::AppHandle) -> tauri::Result<std::path::PathBuf> {
    Ok(app.path().app_config_dir()?.join(SETTINGS_FILE))
}

pub(crate) fn show_window(app: &tauri::AppHandle) {
    match app.get_webview_window("main") {
        Some(window) => {
            if let Err(error) = window
                .show()
                .and_then(|_| window.unminimize())
                .and_then(|_| window.set_focus())
            {
                eprintln!("Failed to show the main window: {error}");
            }
        }
        None => eprintln!("Failed to show the main window: window not found"),
    }
}

pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let (enabled, load_error) = match settings_path(app.handle())
        .map_err(io::Error::other)
        .and_then(|path| load_settings(&path))
    {
        Ok(settings) => (settings.enabled, None),
        Err(error) => {
            eprintln!("Failed to load tray settings: {error}");
            (true, Some(error.to_string()))
        }
    };
    let show = MenuItem::with_id(app, "tray-show", "Show Primula", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "tray-quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let icon = app
        .default_window_icon()
        .ok_or("Missing application icon")?
        .clone();
    let tray = TrayIconBuilder::new()
        .icon(icon)
        .tooltip("Primula")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-show" => show_window(app),
            "tray-quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        })
        .build(app)?;
    if !enabled {
        tray.set_visible(false)?;
    }
    app.manage(TrayState {
        status: Mutex::new(TrayStatus {
            enabled,
            load_error,
        }),
        icon: tray,
        show,
        quit,
    });
    Ok(())
}

pub(crate) fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    if let WindowEvent::CloseRequested { api, .. } = event {
        let state = window.state::<TrayState>();
        match state.status.try_lock() {
            Ok(status) if status.enabled => {
                api.prevent_close();
                if let Err(error) = window.hide() {
                    eprintln!("Failed to hide the main window: {error}");
                }
            }
            Ok(_) => {
                api.prevent_close();
                window.app_handle().exit(0);
            }
            Err(error) => {
                api.prevent_close();
                eprintln!("Failed to check tray settings before closing: {error}");
            }
        }
    }
}

#[tauri::command]
pub(crate) async fn get_tray_enabled(state: State<'_, TrayState>) -> Result<bool, String> {
    let status = state.status.lock().map_err(|error| error.to_string())?;
    if let Some(error) = &status.load_error {
        return Err(error.clone());
    }
    Ok(status.enabled)
}

#[tauri::command]
pub(crate) async fn set_tray_enabled(
    app: tauri::AppHandle,
    state: State<'_, TrayState>,
    enabled: bool,
) -> Result<(), String> {
    let mut status = state.status.lock().map_err(|error| error.to_string())?;
    if status.load_error.is_some() {
        return Err("Tray settings could not be loaded".to_owned());
    }
    if status.enabled == enabled {
        return Ok(());
    }
    state
        .icon
        .set_visible(enabled)
        .map_err(|error| error.to_string())?;
    let result = settings_path(&app)
        .map_err(io::Error::other)
        .and_then(|path| save_settings(&path, enabled));
    if let Err(error) = result {
        if let Err(rollback_error) = state.icon.set_visible(status.enabled) {
            eprintln!("Failed to restore tray icon visibility: {rollback_error}");
            status.enabled = enabled;
        }
        return Err(error.to_string());
    }
    status.enabled = enabled;
    Ok(())
}

#[tauri::command]
pub(crate) async fn set_tray_menu_text(
    state: State<'_, TrayState>,
    show: String,
    quit: String,
) -> Result<(), String> {
    state
        .show
        .set_text(show)
        .map_err(|error| error.to_string())?;
    state
        .quit
        .set_text(quit)
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_settings_default_to_enabled_and_persist_changes() {
        let directory =
            std::env::temp_dir().join(format!("primula-tray-test-{}", uuid::Uuid::new_v4()));
        let path = directory.join(SETTINGS_FILE);
        assert!(load_settings(&path).unwrap().enabled);
        save_settings(&path, false).unwrap();
        assert!(!load_settings(&path).unwrap().enabled);
        save_settings(&path, true).unwrap();
        assert!(load_settings(&path).unwrap().enabled);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn invalid_settings_are_reported() {
        let directory =
            std::env::temp_dir().join(format!("primula-tray-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join(SETTINGS_FILE);
        std::fs::write(&path, b"invalid").unwrap();
        assert!(load_settings(&path).is_err());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }
}
