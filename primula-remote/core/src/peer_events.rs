//! Notices of changes to a PC's games: when one starts or exits, or a stream starts or ends. A PC
//! sends them to the hubs that listen, and a hub with Primula listens to each PC whose games it
//! shows, so that Primula reads them again then, whichever hub or device made the change.

use crate::peers::{Peer, PeerClient, PeerSocket};
use futures_util::StreamExt;
use gst_plugin_webrtc_signalling::server::async_tungstenite::tungstenite::Message;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{sync::Notify, task::JoinHandle};

/// The WebSocket subprotocol of the notices.
pub(crate) const PROTOCOL: &str = "primula-events-v1";
/// The one notice there is: something about the PC's games changed.
pub(crate) const GAMES_CHANGED: &str = r#"{"event":"games_changed"}"#;
/// How often a PC pings a hub that listens, so that both can tell the connection still works.
pub(crate) const PING_INTERVAL: Duration = Duration::from_secs(30);
/// A connection on which nothing came this long, not even a ping, has broken off: the PC went
/// to sleep, say.
const SILENCE_LIMIT: Duration = Duration::from_secs(75);
const FIRST_RETRY: Duration = Duration::from_secs(5);
/// The longest wait before connecting again to a PC that is off, or too old to send notices.
const LAST_RETRY: Duration = Duration::from_secs(60);

/// Listens to each paired PC, as `peers` lists them whenever `peers_changed` is notified, and
/// calls `changed` on each notice. Runs until the runtime stops.
pub(crate) async fn listen_to_peers(
    client: Arc<PeerClient>,
    peers_changed: Arc<Notify>,
    peers: impl Fn() -> Vec<(Peer, String)>,
    changed: impl Fn() + Clone + Send + Sync + 'static,
) {
    let mut listening: HashMap<String, ((Peer, String), JoinHandle<()>)> = HashMap::new();
    loop {
        let current = peers();
        // A PC paired again in place has another credential: listen with that one.
        listening.retain(|id, (paired, task)| {
            let kept = current
                .iter()
                .any(|peer| peer.0.id == *id && peer == paired);
            if !kept {
                task.abort();
            }
            kept
        });
        for (peer, token) in current {
            if listening.contains_key(&peer.id) {
                continue;
            }
            let task = tokio::spawn(listen_to_peer(
                Arc::clone(&client),
                peer.clone(),
                token.clone(),
                changed.clone(),
            ));
            listening.insert(peer.id.clone(), ((peer, token), task));
        }
        peers_changed.notified().await;
    }
}

/// Listens to one PC, connecting again whenever the connection fails or breaks off. Each time it
/// connects again, the PC's games may have changed in between, so that counts as a notice.
async fn listen_to_peer(
    client: Arc<PeerClient>,
    peer: Peer,
    token: String,
    changed: impl Fn() + Send + Sync,
) {
    let mut first = true;
    let mut retry = FIRST_RETRY;
    loop {
        match client.connect_events(&peer, &token).await {
            Ok(socket) => {
                if !first {
                    changed();
                }
                retry = FIRST_RETRY;
                receive(socket, &changed).await;
            }
            Err(_) if !first => retry = (retry * 2).min(LAST_RETRY),
            Err(_) => {}
        }
        first = false;
        tokio::time::sleep(retry).await;
    }
}

/// Calls `changed` on each notice until the connection ends or falls silent.
async fn receive(mut socket: PeerSocket, changed: &impl Fn()) {
    loop {
        match tokio::time::timeout(SILENCE_LIMIT, socket.next()).await {
            Ok(Some(Ok(Message::Text(text)))) if text.as_str() == GAMES_CHANGED => changed(),
            Ok(Some(Ok(Message::Close(_)) | Err(_)) | None) | Err(_) => return,
            // Pings, which the socket answers itself.
            Ok(Some(Ok(_))) => {}
        }
    }
}
