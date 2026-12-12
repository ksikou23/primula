//! Opens the remote of this PC in a window of Primula, to watch a game on another PC that this PC
//! shows among its own as their hub.

use crate::remote_process::Remote;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

const WINDOW_LABEL: &str = "remote-viewer";

/// The remote's address with what it is asked to do in the fragment, which the browser does not
/// send to the server: pair with the ticket under the name, and start the game.
fn remote_game_url(
    origin: &str,
    ticket: &str,
    name: &str,
    game_id: &str,
) -> Result<reqwest::Url, String> {
    let mut url = reqwest::Url::parse(origin).map_err(|error| error.to_string())?;
    let mut params = reqwest::Url::parse("http://localhost/").expect("valid URL");
    params
        .query_pairs_mut()
        .append_pair("ticket", ticket)
        .append_pair("name", name)
        .append_pair("game", game_id);
    url.set_path("/");
    url.set_fragment(params.query());
    Ok(url)
}

/// Opens the game in the remote's window, which stays one window: opening another game switches it.
#[tauri::command]
pub(crate) async fn open_remote_game(
    app: tauri::AppHandle,
    game_id: String,
    name: String,
) -> Result<(), String> {
    let origin = app
        .state::<crate::settings::SettingsState>()
        .get()?
        .remote
        .origin;
    if origin.is_empty() {
        return Err("remote_not_configured".to_owned());
    }
    let task_app = app.clone();
    let ticket =
        tauri::async_runtime::spawn_blocking(move || Remote::new(&task_app, false).issue_ticket())
            .await
            .map_err(|error| format!("Remote ticket task failed: {error}"))??;
    let url = remote_game_url(&origin, &ticket, &name, &game_id)?;
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        window.navigate(url).map_err(|error| error.to_string())?;
        let _ = window.unminimize();
        return window.set_focus().map_err(|error| error.to_string());
    }
    WebviewWindowBuilder::new(&app, WINDOW_LABEL, WebviewUrl::External(url))
        .title("Primula Remote")
        .inner_size(1280.0, 800.0)
        .build()
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_goes_in_the_fragment_of_the_remote_address() {
        let url = remote_game_url(
            "https://pc.example.ts.net",
            "0123abcd",
            "このPC",
            "peer:0123:game-1",
        )
        .unwrap();
        assert_eq!(
            url.origin().ascii_serialization(),
            "https://pc.example.ts.net"
        );
        assert_eq!(url.path(), "/");
        assert_eq!(url.query(), None);
        assert_eq!(
            url.fragment(),
            Some("ticket=0123abcd&name=%E3%81%93%E3%81%AEPC&game=peer%3A0123%3Agame-1")
        );
    }
}
