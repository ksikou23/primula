use std::sync::Mutex;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, State, WindowEvent};

use crate::settings::SettingsState;
use crate::window_state;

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
    let (enabled, load_error) = match app.state::<SettingsState>().get() {
        Ok(settings) => (settings.tray_enabled, None),
        Err(error) => {
            eprintln!("Failed to load tray settings: {error}");
            (true, Some(error))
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
                // Shutting down the PC may end the app without another chance to save it.
                window_state::save(window.app_handle());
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
    settings: State<'_, SettingsState>,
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
    let result = settings.update(|settings| {
        settings.tray_enabled = enabled;
        Ok(())
    });
    if let Err(error) = result {
        if let Err(rollback_error) = state.icon.set_visible(status.enabled) {
            eprintln!("Failed to restore tray icon visibility: {rollback_error}");
            status.enabled = enabled;
        }
        return Err(error);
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
