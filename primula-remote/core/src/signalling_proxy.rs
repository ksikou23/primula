use axum::extract::ws::{Message as ClientMessage, WebSocket};
use futures_util::StreamExt;
use gst_plugin_webrtc_signalling::server::async_tungstenite::{
    tokio::connect_async,
    tungstenite::{
        Message as ServerMessage,
        client::IntoClientRequest,
        http::{HeaderValue, header::AUTHORIZATION},
    },
};
use gst_plugin_webrtc_signalling_protocol::{IncomingMessage, PeerRole};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, watch};

const MAX_SIGNAL_BYTES: usize = 65_536;
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);
const SWITCH_HISTORY_DURATION: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct Upstream {
    pub port: u16,
    pub token: String,
}

struct PublishedUpstream {
    upstream: Upstream,
    stopping: watch::Sender<Option<StreamEndReason>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamEndReason {
    WindowClosed,
    Stopped,
    Failed,
    Switched,
    /// No device used the stream for the time set on the PC.
    Idle,
}

#[derive(Default)]
pub struct UpstreamRegistry {
    state: Mutex<UpstreamState>,
}

#[derive(Default)]
struct UpstreamState {
    current: Option<PublishedUpstream>,
    end_reason: Option<StreamEndReason>,
    generation: u64,
    revision: u64,
    switched: VecDeque<(u64, Instant)>,
    viewers: HashMap<String, Viewer>,
}

struct Viewer {
    device_id: String,
    used: bool,
}

pub(crate) struct ViewerGuard {
    registry: Arc<UpstreamRegistry>,
    token: String,
}

pub type StopReceiver = watch::Receiver<Option<StreamEndReason>>;

pub(crate) struct ViewerSubscription {
    upstream: Upstream,
    stopping: StopReceiver,
    viewer: ViewerGuard,
    generation: String,
}

pub(crate) struct SessionInfo {
    pub available: bool,
    pub end_reason: Option<StreamEndReason>,
    pub stream_id: Option<String>,
    pub switched: Vec<String>,
}

impl Drop for ViewerGuard {
    fn drop(&mut self) {
        match self.registry.state.lock() {
            Ok(mut state) => {
                if state.viewers.remove(&self.token).is_some() {
                    state.revision = state.revision.saturating_add(1);
                }
            }
            Err(_) => eprintln!("Failed to remove remote viewer: upstream lock poisoned"),
        }
    }
}

impl UpstreamRegistry {
    pub fn replace(&self, upstream: Option<Upstream>) -> Result<(), String> {
        self.update(upstream, None)
    }

    pub fn end(&self, reason: StreamEndReason) -> Result<(), String> {
        self.update(None, Some(reason))
    }

    fn update(
        &self,
        upstream: Option<Upstream>,
        end_reason: Option<StreamEndReason>,
    ) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| "Upstream lock poisoned")?;
        let revision = state
            .revision
            .checked_add(1)
            .ok_or("Stream revision exhausted")?;
        let generation = if upstream.is_some() {
            state
                .generation
                .checked_add(1)
                .ok_or("Stream generation exhausted")?
        } else {
            state.generation
        };
        if let Some(previous) = state.current.take() {
            let _ = previous
                .stopping
                .send(Some(end_reason.unwrap_or(StreamEndReason::Stopped)));
        }
        if end_reason == Some(StreamEndReason::Switched) {
            let generation = state.generation;
            record_switch(&mut state, generation);
        }
        state.viewers.clear();
        state.revision = revision;
        state.generation = generation;
        state.current = upstream.map(|upstream| {
            let (stopping, _) = watch::channel(None);
            PublishedUpstream { upstream, stopping }
        });
        state.end_reason = end_reason;
        Ok(())
    }

    pub fn available(&self) -> Result<bool, String> {
        Ok(self.status()?.0)
    }

    pub fn status(&self) -> Result<(bool, Option<StreamEndReason>), String> {
        let state = self.state.lock().map_err(|_| "Upstream lock poisoned")?;
        Ok((state.current.is_some(), state.end_reason))
    }

    /// The current upstream and its stop signal. Tests of the streaming side use it as well.
    pub fn subscribe(&self) -> Result<Option<(Upstream, StopReceiver)>, String> {
        let state = self.state.lock().map_err(|_| "Upstream lock poisoned")?;
        Ok(state
            .current
            .as_ref()
            .map(|current| (current.upstream.clone(), current.stopping.subscribe())))
    }

    pub(crate) fn subscribe_viewer(
        self: &Arc<Self>,
        device_id: &str,
    ) -> Result<Option<ViewerSubscription>, String> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut state = self.state.lock().map_err(|_| "Upstream lock poisoned")?;
        let Some(current) = state.current.as_ref() else {
            return Ok(None);
        };
        let upstream = current.upstream.clone();
        let stopping = current.stopping.subscribe();
        let generation = state.generation.to_string();
        if state.viewers.contains_key(&token) {
            return Err("Viewer token collision".to_owned());
        }
        state.revision = state
            .revision
            .checked_add(1)
            .ok_or("Stream revision exhausted")?;
        state.viewers.insert(
            token.clone(),
            Viewer {
                device_id: device_id.to_owned(),
                used: false,
            },
        );
        Ok(Some(ViewerSubscription {
            upstream,
            stopping,
            viewer: ViewerGuard {
                registry: Arc::clone(self),
                token,
            },
            generation,
        }))
    }

    pub fn identify_viewer(&self, token: &str) -> Result<Option<String>, String> {
        let mut state = self.state.lock().map_err(|_| "Upstream lock poisoned")?;
        let Some(viewer) = state.viewers.get_mut(token) else {
            return Ok(None);
        };
        if viewer.used {
            return Ok(None);
        }
        viewer.used = true;
        Ok(Some(viewer.device_id.clone()))
    }

    /// Whether the device is watching the current stream.
    pub(crate) fn device_viewing(&self, device_id: &str) -> Result<bool, String> {
        let state = self.state.lock().map_err(|_| "Upstream lock poisoned")?;
        Ok(state.current.is_some()
            && state
                .viewers
                .values()
                .any(|viewer| viewer.device_id == device_id))
    }

    pub fn viewer_active(&self, token: &str) -> Result<bool, String> {
        let state = self.state.lock().map_err(|_| "Upstream lock poisoned")?;
        Ok(state.viewers.contains_key(token))
    }

    pub(crate) fn session_info(&self) -> Result<SessionInfo, String> {
        let mut state = self.state.lock().map_err(|_| "Upstream lock poisoned")?;
        prune_switches(&mut state);
        Ok(SessionInfo {
            available: state.current.is_some(),
            end_reason: state.end_reason,
            stream_id: state.current.as_ref().map(|_| state.generation.to_string()),
            switched: state
                .switched
                .iter()
                .map(|(id, _)| id.to_string())
                .collect(),
        })
    }

    pub fn prepare_switch(
        &self,
        device_id: &str,
        confirmation: Option<&str>,
    ) -> Result<Option<String>, String> {
        let mut state = self.state.lock().map_err(|_| "Upstream lock poisoned")?;
        if state.current.is_none() {
            return Err("No active stream".to_owned());
        }
        let revision = state.revision.to_string();
        if state
            .viewers
            .values()
            .any(|viewer| viewer.device_id != device_id)
            && confirmation != Some(revision.as_str())
        {
            return Ok(Some(revision));
        }
        let revision = state
            .revision
            .checked_add(1)
            .ok_or("Stream revision exhausted")?;
        let previous = state.current.take().ok_or("No active stream")?;
        let _ = previous.stopping.send(Some(StreamEndReason::Switched));
        let generation = state.generation;
        record_switch(&mut state, generation);
        state.end_reason = Some(StreamEndReason::Switched);
        state.viewers.clear();
        state.revision = revision;
        Ok(None)
    }
}

fn prune_switches(state: &mut UpstreamState) {
    let now = Instant::now();
    while state
        .switched
        .front()
        .is_some_and(|(_, at)| now.duration_since(*at) > SWITCH_HISTORY_DURATION)
    {
        state.switched.pop_front();
    }
}

fn record_switch(state: &mut UpstreamState, generation: u64) {
    prune_switches(state);
    state.switched.push_back((generation, Instant::now()));
}

fn consumer_message(text: &str, started: &mut bool) -> Option<String> {
    if text.len() > MAX_SIGNAL_BYTES {
        return None;
    }
    let mut message: IncomingMessage = serde_json::from_str(text).ok()?;
    match &mut message {
        IncomingMessage::SetPeerStatus(status) => {
            if status.meta.is_some()
                || status
                    .roles
                    .iter()
                    .any(|role| !matches!(role, PeerRole::Listener))
            {
                return None;
            }
            status.peer_id = None;
        }
        IncomingMessage::StartSession(session) => {
            if *started || session.offer.is_some() {
                return None;
            }
            *started = true;
        }
        IncomingMessage::List | IncomingMessage::Peer(_) | IncomingMessage::EndSession(_) => {}
        IncomingMessage::NewPeer | IncomingMessage::ListConsumers => return None,
    }
    serde_json::to_string(&message).ok()
}

pub(crate) async fn relay(
    mut client: WebSocket,
    subscription: ViewerSubscription,
    mut revoked: broadcast::Receiver<String>,
    device_id: String,
    primula_protocol: bool,
) {
    let ViewerSubscription {
        upstream,
        mut stopping,
        viewer,
        generation,
    } = subscription;
    if stopping.borrow().is_some() {
        return;
    }
    if primula_protocol {
        let hello = serde_json::json!({ "type": "primulaSession", "token": viewer.token, "streamId": generation }).to_string();
        if client
            .send(ClientMessage::Text(hello.into()))
            .await
            .is_err()
        {
            eprintln!("Failed to send remote session identity");
            return;
        }
    }
    let url = format!("ws://127.0.0.1:{}", upstream.port);
    let Ok(mut request) = url.as_str().into_client_request() else {
        eprintln!("Failed to create internal signalling request");
        return;
    };
    let Ok(value) = HeaderValue::from_str(&format!("Bearer {}", upstream.token)) else {
        eprintln!("Invalid internal signalling credential");
        return;
    };
    request.headers_mut().insert(AUTHORIZATION, value);
    let connection = tokio::time::timeout(Duration::from_secs(5), connect_async(request));
    tokio::pin!(connection);
    let mut server = loop {
        tokio::select! {
            biased;
            _ = stopping.changed() => return,
            result = &mut connection => {
                match result {
                    Ok(Ok((socket, _))) => break socket,
                    _ => {
                        eprintln!("Failed to connect to internal signalling");
                        return;
                    }
                }
            }
            result = revoked.recv() => match result {
                Ok(id) if id != device_id => {}
                _ => return,
            },
        }
    };
    let mut started = false;
    let mut heartbeat = tokio::time::interval_at(
        tokio::time::Instant::now() + HEARTBEAT_INTERVAL,
        HEARTBEAT_INTERVAL,
    );
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut sequence = 0u64;
    let mut pending_pong = None;
    loop {
        tokio::select! {
            biased;
            _ = stopping.changed() => {
                let reason = *stopping.borrow();
                if let Some(reason) = reason && primula_protocol {
                    let message = serde_json::json!({ "type": "primulaStreamEnded", "reason": reason }).to_string();
                    let _ = tokio::time::timeout(Duration::from_secs(2), client.send(ClientMessage::Text(message.into()))).await;
                }
                return;
            },
            _ = heartbeat.tick() => {
                if pending_pong.is_some() {
                    eprintln!("Signalling heartbeat timed out");
                    return;
                }
                let Some(next) = sequence.checked_add(1) else {
                    eprintln!("Signalling heartbeat sequence exhausted");
                    return;
                };
                sequence = next;
                let payload = sequence.to_be_bytes();
                let result = tokio::select! {
                    biased;
                    _ = stopping.changed() => return,
                    result = tokio::time::timeout(Duration::from_secs(5), client.send(ClientMessage::Ping(payload.to_vec().into()))) => result,
                };
                if !matches!(result, Ok(Ok(()))) {
                    eprintln!("Failed to send signalling heartbeat");
                    return;
                }
                pending_pong = Some(payload);
            }
            result = revoked.recv() => match result {
                Ok(id) if id != device_id => {}
                _ => return,
            },
            message = client.next() => {
                match message {
                    Some(Ok(ClientMessage::Text(text))) => {
                        let Some(message) = consumer_message(&text, &mut started) else {
                            eprintln!("Rejected invalid consumer signalling message");
                            return;
                        };
                        let result = tokio::select! {
                            biased;
                            _ = stopping.changed() => return,
                            result = tokio::time::timeout(Duration::from_secs(5), server.send(ServerMessage::text(message))) => result,
                        };
                        if !matches!(result, Ok(Ok(()))) {
                            eprintln!("Failed to forward consumer signalling");
                            return;
                        }
                    }
                    Some(Ok(ClientMessage::Ping(_))) => {}
                    Some(Ok(ClientMessage::Pong(payload))) => {
                        if pending_pong.as_ref().is_some_and(|expected| payload.as_ref() == expected) {
                            pending_pong = None;
                        }
                    }
                    Some(Ok(ClientMessage::Close(_))) | None => return,
                    Some(Ok(ClientMessage::Binary(_))) | Some(Err(_)) => {
                        eprintln!("Invalid consumer signalling frame");
                        return;
                    }
                }
            }
            message = server.next() => {
                match message {
                    Some(Ok(ServerMessage::Text(text))) if text.len() <= MAX_SIGNAL_BYTES => {
                        let result = tokio::select! {
                            biased;
                            _ = stopping.changed() => return,
                            result = tokio::time::timeout(Duration::from_secs(5), client.send(ClientMessage::Text(text.to_string().into()))) => result,
                        };
                        if !matches!(result, Ok(Ok(()))) {
                            eprintln!("Failed to forward server signalling");
                            return;
                        }
                    }
                    Some(Ok(ServerMessage::Ping(_) | ServerMessage::Pong(_))) => {}
                    Some(Ok(ServerMessage::Close(_))) | None => return,
                    _ => {
                        eprintln!("Invalid internal signalling frame");
                        return;
                    }
                }
            }
        }
    }
}

/// Relays a hub's device's signalling to the PC whose stream it watches, which checks the
/// messages itself. The hub watches only that the device stays connected and paired.
pub(crate) async fn relay_to_peer(
    mut client: WebSocket,
    mut server: crate::peers::PeerSocket,
    mut revoked: broadcast::Receiver<String>,
    device_id: String,
) {
    let mut heartbeat = tokio::time::interval_at(
        tokio::time::Instant::now() + HEARTBEAT_INTERVAL,
        HEARTBEAT_INTERVAL,
    );
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut sequence = 0u64;
    let mut pending_pong = None;
    loop {
        tokio::select! {
            biased;
            _ = heartbeat.tick() => {
                if pending_pong.is_some() {
                    eprintln!("Signalling heartbeat timed out");
                    break;
                }
                sequence = sequence.wrapping_add(1);
                let payload = sequence.to_be_bytes();
                let result = tokio::time::timeout(Duration::from_secs(5), client.send(ClientMessage::Ping(payload.to_vec().into()))).await;
                if !matches!(result, Ok(Ok(()))) {
                    eprintln!("Failed to send signalling heartbeat");
                    break;
                }
                pending_pong = Some(payload);
            }
            result = revoked.recv() => match result {
                Ok(id) if id != device_id => {}
                _ => break,
            },
            message = client.next() => {
                match message {
                    Some(Ok(ClientMessage::Text(text))) => {
                        let result = tokio::time::timeout(Duration::from_secs(5), server.send(ServerMessage::text(text.as_str()))).await;
                        if !matches!(result, Ok(Ok(()))) {
                            eprintln!("Failed to forward consumer signalling to another PC");
                            break;
                        }
                    }
                    Some(Ok(ClientMessage::Ping(_))) => {}
                    Some(Ok(ClientMessage::Pong(payload))) => {
                        if pending_pong.as_ref().is_some_and(|expected| payload.as_ref() == expected) {
                            pending_pong = None;
                        }
                    }
                    Some(Ok(ClientMessage::Close(_))) | None => break,
                    Some(Ok(ClientMessage::Binary(_))) | Some(Err(_)) => {
                        eprintln!("Invalid consumer signalling frame");
                        break;
                    }
                }
            }
            message = server.next() => {
                match message {
                    Some(Ok(ServerMessage::Text(text))) if text.len() <= MAX_SIGNAL_BYTES => {
                        let result = tokio::time::timeout(Duration::from_secs(5), client.send(ClientMessage::Text(text.as_str().into()))).await;
                        if !matches!(result, Ok(Ok(()))) {
                            eprintln!("Failed to forward signalling from another PC");
                            break;
                        }
                    }
                    Some(Ok(ServerMessage::Ping(_) | ServerMessage::Pong(_))) => {}
                    Some(Ok(ServerMessage::Close(_))) | None => break,
                    _ => {
                        eprintln!("Invalid signalling frame from another PC");
                        break;
                    }
                }
            }
        }
    }
    // Closing ends the device's viewer session on the other PC now, not at its next heartbeat.
    let _ = tokio::time::timeout(Duration::from_secs(2), server.close(None)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_devices_watching_the_current_stream_are_viewing() {
        let registry = Arc::new(UpstreamRegistry::default());
        assert!(!registry.device_viewing("device-a").unwrap());
        registry
            .replace(Some(Upstream {
                port: 1,
                token: "upstream".into(),
            }))
            .unwrap();
        assert!(!registry.device_viewing("device-a").unwrap());
        let subscription = registry.subscribe_viewer("device-a").unwrap().unwrap();
        assert!(registry.device_viewing("device-a").unwrap());
        assert!(!registry.device_viewing("device-b").unwrap());
        drop(subscription);
        assert!(!registry.device_viewing("device-a").unwrap());

        let _subscription = registry.subscribe_viewer("device-a").unwrap().unwrap();
        registry.replace(None).unwrap();
        assert!(!registry.device_viewing("device-a").unwrap());
    }

    #[test]
    fn viewer_tokens_are_single_use_and_expire_with_the_socket() {
        let registry = Arc::new(UpstreamRegistry::default());
        registry
            .replace(Some(Upstream {
                port: 1,
                token: "upstream".into(),
            }))
            .unwrap();
        let ViewerSubscription { viewer, .. } =
            registry.subscribe_viewer("device-a").unwrap().unwrap();
        let token = viewer.token.clone();
        assert_eq!(
            registry.identify_viewer(&token).unwrap().as_deref(),
            Some("device-a")
        );
        assert_eq!(registry.identify_viewer(&token).unwrap(), None);
        assert!(registry.viewer_active(&token).unwrap());
        drop(viewer);
        assert!(!registry.viewer_active(&token).unwrap());
    }

    #[test]
    fn switch_confirmation_is_invalidated_by_viewer_or_stream_changes() {
        let registry = Arc::new(UpstreamRegistry::default());
        registry
            .replace(Some(Upstream {
                port: 1,
                token: "first".into(),
            }))
            .unwrap();
        let ViewerSubscription {
            mut stopping,
            viewer: _other,
            generation: first_id,
            ..
        } = registry.subscribe_viewer("other").unwrap().unwrap();
        let confirmation = registry.prepare_switch("requester", None).unwrap().unwrap();
        let extra = registry.subscribe_viewer("another").unwrap().unwrap();
        let updated = registry
            .prepare_switch("requester", Some(&confirmation))
            .unwrap()
            .unwrap();
        assert_ne!(confirmation, updated);
        drop(extra);
        let updated = registry
            .prepare_switch("requester", Some(&updated))
            .unwrap()
            .unwrap();
        assert_eq!(
            registry
                .prepare_switch("requester", Some(&updated))
                .unwrap(),
            None
        );
        assert_eq!(
            *stopping.borrow_and_update(),
            Some(StreamEndReason::Switched)
        );
        registry
            .replace(Some(Upstream {
                port: 2,
                token: "second".into(),
            }))
            .unwrap();
        assert!(
            registry
                .session_info()
                .unwrap()
                .switched
                .contains(&first_id)
        );
        let _new_viewer = registry.subscribe_viewer("other").unwrap().unwrap();
        assert!(
            registry
                .prepare_switch("requester", Some(&updated))
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn switching_with_only_the_requesting_device_needs_no_confirmation() {
        let registry = Arc::new(UpstreamRegistry::default());
        registry
            .replace(Some(Upstream {
                port: 1,
                token: "first".into(),
            }))
            .unwrap();
        let _viewer = registry.subscribe_viewer("requester").unwrap().unwrap();
        assert_eq!(registry.prepare_switch("requester", None).unwrap(), None);
    }

    #[test]
    fn replacing_upstream_cancels_previous_subscribers() {
        let registry = UpstreamRegistry::default();
        assert!(!registry.available().unwrap());
        assert!(registry.subscribe().unwrap().is_none());
        registry
            .replace(Some(Upstream {
                port: 1,
                token: "first".to_owned(),
            }))
            .unwrap();
        let (first, mut old) = registry.subscribe().unwrap().unwrap();
        assert_eq!(first.port, 1);
        assert!(!old.has_changed().unwrap());
        registry
            .replace(Some(Upstream {
                port: 2,
                token: "second".to_owned(),
            }))
            .unwrap();
        assert!(old.has_changed().is_err());
        assert_eq!(*old.borrow_and_update(), Some(StreamEndReason::Stopped));
        let (second, mut current) = registry.subscribe().unwrap().unwrap();
        assert_eq!(second.port, 2);
        assert!(!current.has_changed().unwrap());
        registry.replace(None).unwrap();
        assert!(current.has_changed().is_err());
        assert_eq!(*current.borrow_and_update(), Some(StreamEndReason::Stopped));
        assert!(!registry.available().unwrap());
    }

    #[test]
    fn allows_only_consumer_protocol_and_one_session() {
        let mut started = false;
        assert!(
            !consumer_message(
                r#"{"type":"setPeerStatus","roles":["listener"],"meta":null,"peerId":"other"}"#,
                &mut started
            )
            .unwrap()
            .contains("peerId")
        );
        assert!(
            consumer_message(
                r#"{"type":"setPeerStatus","roles":["producer"],"meta":null}"#,
                &mut started
            )
            .is_none()
        );
        assert!(
            consumer_message(
                r#"{"type":"setPeerStatus","roles":["consumer"],"meta":null}"#,
                &mut started
            )
            .is_none()
        );
        assert!(
            consumer_message(
                r#"{"type":"startSession","peerId":"producer","offer":"sdp"}"#,
                &mut started
            )
            .is_none()
        );
        assert!(consumer_message(r#"{"type":"listConsumers"}"#, &mut started).is_none());
        assert!(consumer_message(&"x".repeat(MAX_SIGNAL_BYTES + 1), &mut started).is_none());
        assert!(consumer_message(r#"{"type":"list"}"#, &mut started).is_some());
        assert!(
            consumer_message(
                r#"{"type":"startSession","peerId":"producer"}"#,
                &mut started
            )
            .is_some()
        );
        assert!(
            consumer_message(
                r#"{"type":"startSession","peerId":"producer"}"#,
                &mut started
            )
            .is_none()
        );
        assert!(consumer_message(r#"{"type":"newPeer"}"#, &mut started).is_none());
    }
}
