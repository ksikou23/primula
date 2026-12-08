use std::sync::Mutex;

use tauri::{Manager, State};
use tauri_plugin_notification::NotificationExt;

/// Shown until the frontend sets the text in the user's language.
const DEFAULT_CONNECTED_TEXT: &str = "Connected to Primula remote";

/// The notification text in the user's language, set by the frontend like the tray menu text.
#[derive(Default)]
pub(crate) struct ConnectionNotificationText(Mutex<Option<String>>);

#[tauri::command]
pub(crate) fn set_remote_notification_text(
    state: State<'_, ConnectionNotificationText>,
    connected: String,
) -> Result<(), String> {
    *state.0.lock().map_err(|error| error.to_string())? = Some(connected);
    Ok(())
}

/// Tells the user on the PC that a paired device has connected, unless turned off in the settings.
pub(crate) fn notify_device_connected(app: &tauri::AppHandle, name: &str) {
    match app.state::<crate::settings::SettingsState>().get() {
        Ok(settings) if !settings.remote.notify_connections => return,
        Ok(_) => {}
        // Notifying is the safer choice when the setting cannot be read.
        Err(error) => eprintln!("Failed to load remote notification settings: {error}"),
    }
    let body = app
        .state::<ConnectionNotificationText>()
        .0
        .lock()
        .ok()
        .and_then(|text| text.clone())
        .unwrap_or_else(|| DEFAULT_CONNECTED_TEXT.to_owned());
    if let Err(error) = app.notification().builder().title(name).body(body).show() {
        eprintln!("Failed to show remote connection notification: {error}");
    }
}
