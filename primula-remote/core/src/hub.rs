//! How a hub shows other PCs' games among its own: their IDs carry the PC they are on, the game
//! list continues from one PC to the next, and their running states join this PC's.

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

/// A page of another PC's games as the hub lists them: with IDs that name the PC, and the PC
/// shown on each game.
pub(crate) fn peer_page(page: Value, peer: &Peer) -> Result<Value, PeerError> {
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
            game.insert(
                "pc".to_owned(),
                serde_json::json!({ "name": peer.name, "origin": peer.origin }),
            );
            Ok(Value::Object(game))
        })
        .collect::<Result<Vec<_>, PeerError>>()?;
    // The other PC's stream is not this PC's.
    Ok(serde_json::json!({ "games": games, "more": more, "streamGameId": null }))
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
    fn peer_pages_name_the_pc_on_each_game() {
        let page = json!({
            "games": [{ "gameId": "game-1", "title": "Title", "running": false }],
            "more": true,
            "streamGameId": "game-1",
        });
        assert_eq!(
            peer_page(page, &peer("b")).unwrap(),
            json!({
                "games": [{
                    "gameId": "peer:b:game-1",
                    "title": "Title",
                    "running": false,
                    "pc": { "name": "pc-b", "origin": "https://pc-b.example.ts.net" },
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
                peer_page(invalid, &peer("b")),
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
}
