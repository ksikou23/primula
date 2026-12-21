//! Opens the main window where it was and as large as it was when it was last used, unless the
//! user turned that off.

use tauri::plugin::TauriPlugin;
use tauri::{LogicalSize, Manager, WebviewWindow};
use tauri_plugin_window_state::{AppHandleExt, Builder, StateFlags, WindowExt};

/// Whether the window is shown is left out, as that depends on the startup settings.
const FLAGS: StateFlags = StateFlags::SIZE
    .union(StateFlags::POSITION)
    .union(StateFlags::MAXIMIZED);
/// The size in `tauri.conf.json`, which the window opens at without a saved one.
const DEFAULT_SIZE: LogicalSize<f64> = LogicalSize::new(1280.0, 800.0);

pub(crate) fn plugin() -> TauriPlugin<tauri::Wry> {
    Builder::new()
        .with_state_flags(FLAGS)
        .with_filter(|label| label == "main")
        // Restored at startup only when the setting is on.
        .skip_initial_state("main")
        .build()
}

pub(crate) fn restore(window: &WebviewWindow) {
    if let Err(error) = window.restore_state(FLAGS) {
        eprintln!("Failed to restore the position and size of the window: {error}");
    }
}

pub(crate) fn save(app: &tauri::AppHandle) {
    if let Err(error) = app.save_window_state(FLAGS) {
        eprintln!("Failed to save the position and size of the window: {error}");
    }
}

/// Puts the window back to the size it first opens at, in the middle of its screen.
#[tauri::command]
pub(crate) fn reset_window(app: tauri::AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or("Missing main window")?;
    window
        .unmaximize()
        .and_then(|_| window.set_size(DEFAULT_SIZE))
        .and_then(|_| window.center())
        .map_err(|error| {
            eprintln!("Failed to reset the window: {error}");
            error.to_string()
        })
    // The plugin keeps the new position and size from the window's events and saves them on exit.
}
