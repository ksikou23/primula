//! The games of other PCs that this PC shows among its own as their hub, and the window of this
//! PC's remote in which Primula opens them.

use crate::games::RemoteSearchTerm;
use crate::remote_process::Remote;
use serde::{Deserialize, Serialize};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

const WINDOW_LABEL: &str = "remote-viewer";
/// Where the remote's page in the window goes to have the window fill the screen or not, with
/// the query `on` or `off`. Primula cancels the navigation and changes the window instead: the
/// page cannot fill the screen itself without the user's activation, and gets no commands, as a
/// page from another origin.
const FULLSCREEN_PATH: &str = "/.primula/window-fullscreen";
/// Where the remote's page in the window goes to have Primula close the window, as it does a
/// while after its stream ends.
const CLOSE_PATH: &str = "/.primula/window-close";
/// Stops a PC that keeps saying it has more games from keeping Primula reading.
const MAX_PEER_PAGES: usize = 1000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PeerPage {
    pc: Option<PeerPc>,
    games: Vec<PeerPageGame>,
    more: bool,
    next_source: Option<String>,
    error: Option<String>,
    /// The game that the PC streams, which any of its pages may name.
    stream_game_id: Option<String>,
}

#[derive(Deserialize)]
struct PeerPc {
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PeerPageGame {
    game_id: String,
    title: Option<String>,
    romanized_title: Option<String>,
    furigana: Option<String>,
    release_date: Option<String>,
    last_played_at: Option<String>,
    #[serde(default)]
    total_playtime_seconds: u64,
    running: Option<bool>,
    /// What its PC finds it by, or none until Primula there has prepared it.
    search_terms: Option<Vec<RemoteSearchTerm>>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PeerGame {
    /// The ID that the remote of this PC gives the game: `peer:<PC>:<game>`.
    game_id: String,
    pc_id: String,
    pc_name: String,
    /// The game's ID on its PC.
    peer_game_id: String,
    title: Option<String>,
    romanized_title: Option<String>,
    furigana: Option<String>,
    release_date: Option<String>,
    last_played_at: Option<String>,
    total_playtime_seconds: u64,
    running: Option<bool>,
    /// Whether its PC streams it.
    streaming: bool,
    search_terms: Option<Vec<RemoteSearchTerm>>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PeerGames {
    games: Vec<PeerGame>,
    /// The PCs that did not answer, whose games are missing.
    failed_pcs: Vec<String>,
}

/// Reads every page of the other PCs' games, PC after PC.
fn collect_peer_games(
    mut page: impl FnMut(Option<&str>, usize) -> Result<PeerPage, String>,
) -> Result<PeerGames, String> {
    let mut result = PeerGames {
        games: Vec::new(),
        failed_pcs: Vec::new(),
    };
    let mut streamed = Vec::new();
    let mut source: Option<String> = None;
    let mut offset = 0;
    for _ in 0..MAX_PEER_PAGES {
        let current = page(source.as_deref(), offset)?;
        let count = current.games.len();
        if let (Some(pc), Some(game_id)) = (&current.pc, &current.stream_game_id) {
            streamed.push(format!("peer:{}:{game_id}", pc.id));
        }
        if let Some(pc) = current.pc {
            if current.error.is_some() {
                result.failed_pcs.push(pc.name.clone());
            }
            result
                .games
                .extend(current.games.into_iter().map(|game| PeerGame {
                    game_id: format!("peer:{}:{}", pc.id, game.game_id),
                    pc_id: pc.id.clone(),
                    pc_name: pc.name.clone(),
                    peer_game_id: game.game_id,
                    title: game.title,
                    romanized_title: game.romanized_title,
                    furigana: game.furigana,
                    release_date: game.release_date,
                    last_played_at: game.last_played_at,
                    total_playtime_seconds: game.total_playtime_seconds,
                    running: game.running,
                    streaming: false,
                    search_terms: game.search_terms,
                }));
        }
        if !current.more {
            break;
        }
        match current.next_source {
            Some(next) => {
                source = Some(next);
                offset = 0;
            }
            None if count == 0 => break,
            None => offset += count,
        }
    }
    for game in &mut result.games {
        game.streaming = streamed.contains(&game.game_id);
    }
    Ok(result)
}

/// The games of the other PCs that this PC is the hub of, or none when it is not one.
#[tauri::command]
pub(crate) async fn get_peer_games(app: tauri::AppHandle) -> Result<PeerGames, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let remote = Remote::new(&app, false);
        collect_peer_games(|peer_id, offset| {
            remote.request(serde_json::json!({
                "action": "peer_games", "peer_id": peer_id, "offset": offset
            }))
        })
    })
    .await
    .map_err(|error| format!("Peer game task failed: {error}"))?
}

/// The thumbnail of a game on another PC, as the remote shows it.
#[tauri::command]
pub(crate) async fn get_peer_thumbnail(
    app: tauri::AppHandle,
    pc_id: String,
    game_id: String,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Remote::new(&app, false).request(serde_json::json!({
            "action": "peer_thumbnail", "peer_id": pc_id, "game_id": game_id, "version": null
        }))
    })
    .await
    .map_err(|error| format!("Peer thumbnail task failed: {error}"))?
}

/// The details of a game on another PC, with its playtime on the date or on the last day played.
#[tauri::command]
pub(crate) async fn get_peer_game_details(
    app: tauri::AppHandle,
    pc_id: String,
    game_id: String,
    date: Option<String>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Remote::new(&app, false).request(serde_json::json!({
            "action": "peer_game_details", "peer_id": pc_id, "game_id": game_id, "date": date
        }))
    })
    .await
    .map_err(|error| format!("Peer game details task failed: {error}"))?
}

/// What the remote is asked to do: pair with the ticket under the name, and start the game.
fn launch_query(ticket: &str, name: &str, game_id: &str) -> String {
    let mut params = reqwest::Url::parse("http://localhost/").expect("valid URL");
    params
        .query_pairs_mut()
        .append_pair("ticket", ticket)
        .append_pair("name", name)
        .append_pair("game", game_id);
    params.query().unwrap_or_default().to_owned()
}

/// The remote's address with the request in the fragment, which the browser does not send to
/// the server.
fn remote_game_url(origin: &str, query: &str) -> Result<reqwest::Url, String> {
    let mut url = reqwest::Url::parse(origin).map_err(|error| error.to_string())?;
    url.set_path("/");
    url.set_fragment(Some(query));
    Ok(url)
}

/// What the remote's page asks of its window.
#[derive(Debug, PartialEq)]
enum WindowRequest {
    Fullscreen(bool),
    Close,
}

/// What a navigation in the window asks of it; none for others.
fn window_request(url: &reqwest::Url, origin: &str) -> Option<WindowRequest> {
    let origin = reqwest::Url::parse(origin).ok()?;
    if url.origin() != origin.origin() {
        return None;
    }
    match (url.path(), url.query()) {
        (FULLSCREEN_PATH, Some("on")) => Some(WindowRequest::Fullscreen(true)),
        (FULLSCREEN_PATH, Some("off")) => Some(WindowRequest::Fullscreen(false)),
        (CLOSE_PATH, None) => Some(WindowRequest::Close),
        _ => None,
    }
}

/// Opens the game in the remote's window, which stays one window: opening another game switches it.
#[tauri::command]
pub(crate) async fn open_remote_game(
    app: tauri::AppHandle,
    game_id: String,
    name: String,
) -> Result<(), String> {
    let settings = app.state::<crate::settings::SettingsState>().get()?;
    let origin = settings.remote.origin;
    if origin.is_empty() {
        return Err("remote_not_configured".to_owned());
    }
    let task_app = app.clone();
    let ticket =
        tauri::async_runtime::spawn_blocking(move || Remote::new(&task_app, false).issue_ticket())
            .await
            .map_err(|error| format!("Remote ticket task failed: {error}"))??;
    let query = launch_query(&ticket, &name, &game_id);
    let url = remote_game_url(&origin, &query)?;
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        window.navigate(url).map_err(|error| error.to_string())?;
        let _ = window.unminimize();
        return window.set_focus().map_err(|error| error.to_string());
    }
    let window_app = app.clone();
    WebviewWindowBuilder::new(&app, WINDOW_LABEL, WebviewUrl::External(url))
        .title("Primula Remote")
        .inner_size(1280.0, 800.0)
        .on_navigation(move |url| {
            // The remote's address as it is now, which the window follows when it changes.
            let origin = window_app
                .state::<crate::settings::SettingsState>()
                .get()
                .map(|settings| settings.remote.origin);
            let Some(request) = origin.ok().and_then(|origin| window_request(url, &origin)) else {
                return true;
            };
            // Not in the handler, which runs while the webview handles the navigation.
            let app = window_app.clone();
            tauri::async_runtime::spawn(async move {
                let Some(window) = app.get_webview_window(WINDOW_LABEL) else {
                    return;
                };
                let result = match request {
                    WindowRequest::Fullscreen(fullscreen) => window.set_fullscreen(fullscreen),
                    WindowRequest::Close => window.close(),
                };
                if let Err(error) = result {
                    eprintln!("Failed to carry out the remote window's request: {error}");
                }
            });
            false
        })
        .build()
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(value: serde_json::Value) -> PeerPage {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn games_are_read_page_after_page_and_pc_after_pc() {
        let mut requests = Vec::new();
        let result = collect_peer_games(|source, offset| {
            requests.push((source.map(str::to_owned), offset));
            Ok(match (source, offset) {
                (None, 0) => page(serde_json::json!({
                    "pc": { "id": "b", "name": "pc-b" },
                    "games": [{
                        "gameId": "game-1", "title": "A", "totalPlaytimeSeconds": 60,
                        "searchTerms": [{ "value": "a", "priority": 0 }],
                    }],
                    "more": true,
                    "streamGameId": null,
                })),
                // The PC's last page names the game it streams, which an earlier page listed.
                (None, 1) => page(serde_json::json!({
                    "pc": { "id": "b", "name": "pc-b" },
                    "games": [], "more": true, "nextSource": "c", "streamGameId": "game-1",
                })),
                (Some("c"), 0) => page(serde_json::json!({
                    "pc": { "id": "c", "name": "pc-c" },
                    "games": [], "more": false, "error": "peer_unreachable",
                })),
                _ => panic!("unexpected page"),
            })
        })
        .unwrap();
        assert_eq!(requests, [(None, 0), (None, 1), (Some("c".to_owned()), 0)]);
        assert_eq!(result.failed_pcs, ["pc-c"]);
        assert_eq!(result.games.len(), 1);
        assert_eq!(result.games[0].game_id, "peer:b:game-1");
        assert_eq!(result.games[0].peer_game_id, "game-1");
        assert_eq!(result.games[0].pc_name, "pc-b");
        assert_eq!(result.games[0].total_playtime_seconds, 60);
        assert!(result.games[0].streaming);
        assert_eq!(result.games[0].search_terms.as_ref().unwrap().len(), 1);
    }

    #[test]
    fn a_pc_without_other_pcs_has_no_games_to_add() {
        let result =
            collect_peer_games(|_, _| Ok(page(serde_json::json!({ "games": [], "more": false }))))
                .unwrap();
        assert!(result.games.is_empty() && result.failed_pcs.is_empty());
    }

    #[test]
    fn the_page_asks_its_window_only_at_its_own_origin() {
        let request = |url: &str| {
            window_request(
                &reqwest::Url::parse(url).unwrap(),
                "https://pc.example.ts.net",
            )
        };
        assert_eq!(
            request("https://pc.example.ts.net/.primula/window-fullscreen?on"),
            Some(WindowRequest::Fullscreen(true))
        );
        assert_eq!(
            request("https://pc.example.ts.net/.primula/window-fullscreen?off"),
            Some(WindowRequest::Fullscreen(false))
        );
        assert_eq!(
            request("https://pc.example.ts.net/.primula/window-close"),
            Some(WindowRequest::Close)
        );
        assert_eq!(
            request("https://pc.example.ts.net/.primula/window-fullscreen"),
            None
        );
        assert_eq!(request("https://pc.example.ts.net/#ticket=abc"), None);
        assert_eq!(
            request("https://other.example.ts.net/.primula/window-fullscreen?on"),
            None
        );
        assert_eq!(
            request("https://other.example.ts.net/.primula/window-close"),
            None
        );
    }

    #[test]
    fn the_request_goes_in_the_fragment_of_the_remote_address() {
        let query = launch_query("0123abcd", "このPC", "peer:0123:game-1");
        let url = remote_game_url("https://pc.example.ts.net", &query).unwrap();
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
