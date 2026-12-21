//! How a hub shows other PCs' games among its own: their IDs carry the PC they are on, the game
//! list continues from one PC to the next, their running states join this PC's, and the results
//! of actions passed on to them name their games the same way.

use crate::client_requests::ClientAction;
use crate::peers::{Peer, PeerError};
use serde_json::{Map, Value};

const PREFIX: &str = "peer:";

/// The ID that a game on another PC has in the hub's list.
pub(crate) fn peer_game_id(peer_id: &str, game_id: &str) -> String {
    format!("{PREFIX}{peer_id}:{game_id}")
}

/// The PC and the game an ID from `peer_game_id` names, or `None` for a game on this PC.
pub(crate) fn split_peer_game_id(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix(PREFIX)?.split_once(':')
}

/// Makes a page that ends one PC's games continue with the next PC's, which the client asks for
/// by its ID.
pub(crate) fn continue_with(page: &mut Value, next: Option<&Peer>) {
    if page.get("more") == Some(&Value::Bool(false))
        && let (Some(next), Some(page)) = (next, page.as_object_mut())
    {
        page.insert("more".to_owned(), true.into());
        page.insert("nextSource".to_owned(), next.id.clone().into());
    }
}

/// Shows this PC's name on each of its own games, as `peer_page` does for another PC's.
pub(crate) fn name_own_games(page: &mut Value, name: &str) {
    let games = page.get_mut("games").and_then(Value::as_array_mut);
    for game in games.into_iter().flatten().filter_map(Value::as_object_mut) {
        game.insert("pc".to_owned(), serde_json::json!({ "name": name }));
    }
}

/// A page of another PC's games as the hub lists them: with IDs that name the PC, the PC shown on
/// each game, and the PC's stream when the device `watches` it.
pub(crate) fn peer_page(page: Value, peer: &Peer, watches: bool) -> Result<Value, PeerError> {
    let more = page
        .get("more")
        .and_then(Value::as_bool)
        .ok_or(PeerError::InvalidResponse)?;
    let Some(Value::Array(games)) = page.get("games") else {
        return Err(PeerError::InvalidResponse);
    };
    let games = games
        .iter()
        .map(|game| {
            let mut game: Map<String, Value> = game
                .as_object()
                .cloned()
                .ok_or(PeerError::InvalidResponse)?;
            let id = game
                .get("gameId")
                .and_then(Value::as_str)
                .ok_or(PeerError::InvalidResponse)?;
            let id = peer_game_id(&peer.id, id);
            game.insert("gameId".to_owned(), id.into());
            game.insert("pc".to_owned(), serde_json::json!({ "name": peer.name }));
            Ok(Value::Object(game))
        })
        .collect::<Result<Vec<_>, PeerError>>()?;
    let stream = if watches {
        peer_stream_game_id(peer, &page)
    } else {
        Value::Null
    };
    Ok(serde_json::json!({ "games": games, "more": more, "streamGameId": stream }))
}

/// A page of another PC's games for Primula on the hub, with the PC they are on and the game it
/// streams. Their IDs are left as the PC gives them, which keeps the page within what one message
/// to Primula may hold.
pub(crate) fn primula_page(page: Value, peer: &Peer) -> Result<Value, PeerError> {
    let more = page
        .get("more")
        .and_then(Value::as_bool)
        .ok_or(PeerError::InvalidResponse)?;
    let games = page
        .get("games")
        .filter(|games| games.is_array())
        .ok_or(PeerError::InvalidResponse)?;
    Ok(serde_json::json!({
        "pc": { "id": peer.id, "name": peer.name },
        "games": games,
        "more": more,
        "streamGameId": page.get("streamGameId").and_then(Value::as_str),
    }))
}

/// The page for a PC that did not answer, for Primula on the hub.
pub(crate) fn primula_failed_page(peer: &Peer, error: PeerError) -> Value {
    serde_json::json!({
        "pc": { "id": peer.id, "name": peer.name },
        "games": [],
        "more": false,
        "error": error.code(),
    })
}

/// The page for a PC that did not answer, which tells the client which PC is missing.
pub(crate) fn failed_page(peer: &Peer, error: PeerError) -> Value {
    serde_json::json!({
        "games": [],
        "more": false,
        "streamGameId": null,
        "sourceError": { "name": peer.name, "error": error.code() },
    })
}

/// Adds another PC's running and uncertain games to this PC's status.
pub(crate) fn add_peer_status(status: &mut Value, peer: &Peer, peer_status: &Value) {
    for key in ["runningGameIds", "uncertainGameIds"] {
        let ids = peer_status
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|id| Value::from(peer_game_id(&peer.id, id)));
        if let Some(Value::Array(list)) = status.get_mut(key) {
            list.extend(ids);
        }
    }
}

/// The game that another PC streams, by its ID in the hub's list.
pub(crate) fn peer_stream_game_id(peer: &Peer, peer_status: &Value) -> Value {
    peer_status
        .get("streamGameId")
        .and_then(Value::as_str)
        .map_or(Value::Null, |id| peer_game_id(&peer.id, id).into())
}

/// Another PC's result for an action passed on to it, naming its game as the hub's list does.
pub(crate) fn peer_result(mut result: Value, peer: &Peer) -> Value {
    if let Some(id) = result.get("gameId").and_then(Value::as_str) {
        result["gameId"] = peer_game_id(&peer.id, id).into();
    }
    result
}

/// What a hub without games of its own, such as a relay, answers for an action on this PC's games:
/// no games, nothing running, and nothing to exit.
pub(crate) fn no_games_result(action: &ClientAction) -> Result<Value, &'static str> {
    match action {
        ClientAction::Games { .. } => Ok(serde_json::json!({
            "games": [], "more": false, "streamGameId": null
        })),
        ClientAction::GameStatus {} => Ok(serde_json::json!({
            "runningGameIds": [], "uncertainGameIds": [], "incomplete": false, "streamGameId": null
        })),
        ClientAction::CurrentGame {} => Ok(serde_json::json!({
            "gameId": null, "title": null, "quality": null
        })),
        ClientAction::StopStream {} => Ok(serde_json::json!({})),
        ClientAction::SandboxieReminder {} => Ok(serde_json::json!({
            "open": false, "image": null, "message": null, "continuable": false
        })),
        ClientAction::ContinueSandboxieReminder {} => {
            Err("sandboxie_reminder_continue_unavailable")
        }
        ClientAction::PrepareTerminate {}
        | ClientAction::CloseGame { .. }
        | ClientAction::Terminate { .. } => Err("game_not_running"),
        ClientAction::GameVolume {}
        | ClientAction::SetGameVolume { .. }
        | ClientAction::ResetCaptureVolume {}
        | ClientAction::SetGameIsolation { .. }
        | ClientAction::TakeScreenshot {} => Err("not_viewing"),
        ClientAction::Thumbnail { .. }
        | ClientAction::GameDetails { .. }
        | ClientAction::GameIcon { .. }
        | ClientAction::Launch { .. }
        | ClientAction::TerminateGame { .. }
        | ClientAction::PrepareStream { .. }
        | ClientAction::StartStream { .. }
        | ClientAction::ScreenshotList { .. }
        | ClientAction::ScreenshotImage { .. }
        | ClientAction::ScreenshotFile { .. } => Err("not_found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn peer(id: &str) -> Peer {
        Peer {
            id: id.to_owned(),
            name: "pc-b".to_owned(),
            origin: "https://pc-b.example.ts.net".to_owned(),
        }
    }

    #[test]
    fn peer_game_ids_name_the_pc_and_keep_the_game_id() {
        let id = peer_game_id("0123", "game:1");
        assert_eq!(id, "peer:0123:game:1");
        assert_eq!(split_peer_game_id(&id), Some(("0123", "game:1")));
        assert_eq!(split_peer_game_id("game-1"), None);
        assert_eq!(split_peer_game_id("peer:only"), None);
    }

    #[test]
    fn the_last_page_of_a_pc_continues_with_the_next_one() {
        let mut page = json!({ "games": [], "more": true, "streamGameId": null });
        continue_with(&mut page, Some(&peer("b")));
        assert_eq!(
            page,
            json!({ "games": [], "more": true, "streamGameId": null })
        );

        let mut page = json!({ "games": [], "more": false, "streamGameId": "game-1" });
        continue_with(&mut page, None);
        assert_eq!(page["more"], false);
        continue_with(&mut page, Some(&peer("b")));
        assert_eq!(
            page,
            json!({ "games": [], "more": true, "streamGameId": "game-1", "nextSource": "b" })
        );
    }

    #[test]
    fn primula_gets_the_pc_once_with_its_games_as_the_pc_lists_them() {
        let page =
            json!({ "games": [{ "gameId": "game-1" }], "more": true, "streamGameId": "game-1" });
        assert_eq!(
            primula_page(page, &peer("b")).unwrap(),
            json!({
                "pc": { "id": "b", "name": "pc-b" },
                "games": [{ "gameId": "game-1" }],
                "more": true,
                "streamGameId": "game-1",
            })
        );
        assert_eq!(
            primula_page(json!({ "games": {} , "more": true }), &peer("b")),
            Err(PeerError::InvalidResponse)
        );
        assert_eq!(
            primula_failed_page(&peer("b"), PeerError::Unreachable),
            json!({
                "pc": { "id": "b", "name": "pc-b" },
                "games": [],
                "more": false,
                "error": "peer_unreachable",
            })
        );
    }

    #[test]
    fn own_games_are_named_like_those_of_other_pcs() {
        let mut page = json!({ "games": [{ "gameId": "game-1" }], "more": false });
        name_own_games(&mut page, "pc-a");
        assert_eq!(
            page,
            json!({ "games": [{ "gameId": "game-1", "pc": { "name": "pc-a" } }], "more": false })
        );
    }

    #[test]
    fn peer_pages_name_the_pc_on_each_game() {
        let page = json!({
            "games": [{ "gameId": "game-1", "title": "Title", "running": false }],
            "more": true,
            "streamGameId": "game-1",
        });
        assert_eq!(
            peer_page(page.clone(), &peer("b"), true).unwrap()["streamGameId"],
            "peer:b:game-1"
        );
        // A stream the device does not watch is not its stream.
        assert_eq!(
            peer_page(page, &peer("b"), false).unwrap(),
            json!({
                "games": [{
                    "gameId": "peer:b:game-1",
                    "title": "Title",
                    "running": false,
                    "pc": { "name": "pc-b" },
                }],
                "more": true,
                "streamGameId": null,
            })
        );
        for invalid in [
            json!({ "games": [] }),
            json!({ "games": {}, "more": false }),
            json!({ "games": [1], "more": false }),
            json!({ "games": [{ "title": "Title" }], "more": false }),
        ] {
            assert_eq!(
                peer_page(invalid, &peer("b"), false),
                Err(PeerError::InvalidResponse)
            );
        }
        assert_eq!(
            failed_page(&peer("b"), PeerError::Unreachable)["sourceError"],
            json!({ "name": "pc-b", "error": "peer_unreachable" })
        );
    }

    #[test]
    fn peer_running_games_join_the_status() {
        let mut status = json!({
            "runningGameIds": ["game-1"],
            "uncertainGameIds": [],
            "incomplete": false,
            "streamGameId": null,
        });
        add_peer_status(
            &mut status,
            &peer("b"),
            &json!({ "runningGameIds": ["game-2"], "uncertainGameIds": ["game-3"] }),
        );
        add_peer_status(&mut status, &peer("c"), &json!({ "error": "unexpected" }));
        assert_eq!(
            status,
            json!({
                "runningGameIds": ["game-1", "peer:b:game-2"],
                "uncertainGameIds": ["peer:b:game-3"],
                "incomplete": false,
                "streamGameId": null,
            })
        );
    }

    #[test]
    fn results_and_streams_of_other_pcs_name_their_games_as_the_hub_lists_them() {
        let peer = peer("b");
        assert_eq!(
            peer_result(json!({ "gameId": "game-1", "percent": 50 }), &peer),
            json!({ "gameId": "peer:b:game-1", "percent": 50 })
        );
        assert_eq!(
            peer_result(json!({ "gameId": null }), &peer),
            json!({ "gameId": null })
        );
        assert_eq!(
            peer_result(json!({ "ok": true }), &peer),
            json!({ "ok": true })
        );
        assert_eq!(
            peer_stream_game_id(&peer, &json!({ "streamGameId": "game-1" })),
            json!("peer:b:game-1")
        );
        assert_eq!(
            peer_stream_game_id(&peer, &json!({ "streamGameId": null })),
            Value::Null
        );
    }

    #[test]
    fn a_relay_has_no_games_of_its_own() {
        assert_eq!(
            no_games_result(&ClientAction::Games { offset: 0 }).unwrap()["games"],
            json!([])
        );
        assert_eq!(
            no_games_result(&ClientAction::GameStatus {}).unwrap()["runningGameIds"],
            json!([])
        );
        assert_eq!(
            no_games_result(&ClientAction::Launch {
                game_id: "game-1".to_owned()
            }),
            Err("not_found")
        );
        assert_eq!(
            no_games_result(&ClientAction::PrepareTerminate {}),
            Err("game_not_running")
        );
    }
}
