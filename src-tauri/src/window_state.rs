//! Opens the main window where it was and as large as it was when it was last used.

use tauri::plugin::TauriPlugin;
use tauri_plugin_window_state::{AppHandleExt, Builder, StateFlags};

/// Whether the window is shown is left out, as that depends on the startup settings.
const FLAGS: StateFlags = StateFlags::SIZE
    .union(StateFlags::POSITION)
    .union(StateFlags::MAXIMIZED);

pub(crate) fn plugin() -> TauriPlugin<tauri::Wry> {
    Builder::new()
        .with_state_flags(FLAGS)
        .with_filter(|label| label == "main")
        .build()
}

pub(crate) fn save(app: &tauri::AppHandle) {
    if let Err(error) = app.save_window_state(FLAGS) {
        eprintln!("Failed to save the position and size of the window: {error}");
    }
}
