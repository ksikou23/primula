use crate::audit::{self, AuditLog, Event, Severity};
use crate::dialog_capture::Source;
use crate::input::{MAX_COMMAND_BYTES, WindowController};
use crate::signalling_proxy::UpstreamRegistry;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_webrtc::WebRTCDataChannel;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

const CHANNEL_LABEL: &str = "primula-input";
const RESERVATION_DURATION: Duration = Duration::from_secs(60);
const DIALOG_FRAME_INTERVAL: Duration = Duration::from_millis(300);
const DIALOG_CAPTURE_TIMEOUT: Duration = Duration::from_secs(3);
const MENU_BAR_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// The loudest the controlling device may make the stream's audio, as a percentage of the game's.
const MAX_STREAM_VOLUME_PERCENT: u64 = 300;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Game,
    Dialog(Source),
    Minimized,
    Unavailable,
}

fn detect_target(game: usize, pid: u32) -> Result<Target, String> {
    if crate::capture::validate_window_shown(game, pid).is_ok()
        && crate::capture::window_minimized(game)
    {
        return Ok(Target::Minimized);
    }
    Ok(match crate::dialog_capture::find(game, pid)? {
        None => Target::Game,
        Some(source) => Target::Dialog(source),
    })
}

struct Peer {
    webrtcbin: gst::Element,
    channel: WebRTCDataChannel,
    device_id: Option<String>,
    viewer_token: Option<String>,
}

struct State {
    controller: WindowController,
    registry: Option<Arc<UpstreamRegistry>>,
    audit: Option<Arc<AuditLog>>,
    peers: HashMap<u64, Peer>,
    owner: Option<u64>,
    reservation: Option<(String, Instant)>,
    next_id: u64,
    stopped: bool,
    /// When a device last opened the stream, took control or sent input.
    last_activity: Instant,
    game: usize,
    pid: u32,
    target: Target,
    view: u64,
    image: Option<String>,
    dialog_error: bool,
    menu_bar: Vec<crate::menu_bar::MenuBarItem>,
    /// The `volume` element that sets how loud the stream's audio is.
    volume: gst::Element,
}

pub(crate) struct DataInput {
    state: Arc<Mutex<State>>,
    errors: mpsc::Receiver<String>,
    worker: crate::dialog_capture::Worker,
    capture_started: Option<Instant>,
    next_capture: Instant,
    last_image_broadcast: Option<Instant>,
    next_menu_bar_check: Instant,
}

fn notify_dialog(state: &State, only: Option<u64>) -> Result<(), String> {
    let status = match state.target {
        Target::Game => "game",
        Target::Minimized => "minimized",
        Target::Unavailable => "unavailable",
        Target::Dialog(_) if state.dialog_error => "unavailable",
        Target::Dialog(_) if state.image.is_some() => "image",
        Target::Dialog(_) => "pending",
    };
    let message = serde_json::json!({
        "type": "dialog", "view": state.view, "status": status, "image": state.image,
        "menu": matches!(state.target, Target::Dialog(Source::Menu(_))),
        "menuBar": state.menu_bar,
    })
    .to_string();
    for (id, peer) in &state.peers {
        if only.is_some_and(|only| only != *id)
            || peer.device_id.is_none()
            || peer.channel.ready_state() != gstreamer_webrtc::WebRTCDataChannelState::Open
        {
            continue;
        }
        if let Some(registry) = &state.registry {
            let token = peer.viewer_token.as_deref().ok_or("Missing viewer token")?;
            if !registry.viewer_active(token)? {
                continue;
            }
        }
        if status == "image" && peer.channel.buffered_amount() > 256 * 1024 {
            continue;
        }
        if let Err(error) = peer.channel.send_string_full(Some(&message)) {
            eprintln!("Failed to send dialog state: {error}");
        }
    }
    Ok(())
}

/// The stream volume in a `stream_volume` request, as the factor for the `volume` element.
fn requested_stream_volume(value: &serde_json::Value) -> Result<f64, String> {
    let percent = value
        .get("percent")
        .and_then(serde_json::Value::as_u64)
        .filter(|percent| *percent <= MAX_STREAM_VOLUME_PERCENT)
        .ok_or("Invalid stream volume")?;
    if value.as_object().is_none_or(|object| object.len() != 2) {
        return Err("Invalid stream volume request".to_owned());
    }
    Ok(percent as f64 / 100.0)
}

fn input_view_is_current(
    view: u64,
    current_view: u64,
    displayed: Target,
    detected: Target,
    image_ready: bool,
) -> bool {
    view == current_view
        && displayed == detected
        && !matches!(displayed, Target::Unavailable | Target::Minimized)
        && (!matches!(displayed, Target::Dialog(_)) || image_ready)
}

/// The route a stream's media takes, as the PC sees it.
#[derive(Debug, PartialEq)]
struct Route {
    address: String,
    port: u32,
    candidate_type: String,
    protocol: String,
    local_address: String,
}

/// Reads the selected ICE candidate pair from webrtcbin's statistics. The remote candidate is the
/// device's address as packets actually arrive, not one the browser reported.
fn selected_route(stats: &gst::StructureRef) -> Option<Route> {
    let stat = |id: &str| stats.get::<gst::Structure>(id).ok();
    let pair_id = stats.iter().find_map(|(_, value)| {
        value
            .get::<gst::Structure>()
            .ok()?
            .get::<String>("selected-candidate-pair-id")
            .ok()
    })?;
    let pair = stat(&pair_id)?;
    let remote = stat(&pair.get::<String>("remote-candidate-id").ok()?)?;
    let local = stat(&pair.get::<String>("local-candidate-id").ok()?)?;
    Some(Route {
        address: remote.get("address").ok()?,
        port: remote.get("port").ok()?,
        candidate_type: remote.get("candidate-type").ok()?,
        protocol: remote.get("protocol").ok()?,
        local_address: local.get("address").ok()?,
    })
}

/// Records the route of a device's stream once webrtcbin reports it.
fn record_stream_route(audit: Arc<AuditLog>, webrtcbin: &gst::Element, device_id: String) {
    let promise = gst::Promise::with_change_func(move |reply| {
        let route = match reply {
            Ok(Some(stats)) => selected_route(stats),
            _ => None,
        };
        let detail = route.as_ref().map(|route| {
            serde_json::json!({
                "port": route.port,
                "candidate_type": route.candidate_type,
                "protocol": route.protocol,
                "local_address": route.local_address,
            })
        });
        audit.record_now(Event {
            severity: Severity::Info,
            kind: "stream_connected",
            device_id: Some(&device_id),
            device_name: None,
            source: route
                .as_ref()
                .map_or(audit::UNKNOWN_SOURCE, |route| route.address.as_str()),
            detail,
        });
    });
    webrtcbin.emit_by_name::<()>("get-stats", &[&None::<gst::Pad>, &promise]);
}

fn record_control(state: &State, id: u64, result: &str) {
    let (Some(audit), Some(peer)) = (&state.audit, state.peers.get(&id)) else {
        return;
    };
    audit.record_now(Event {
        severity: Severity::Info,
        kind: "operation",
        device_id: peer.device_id.as_deref(),
        device_name: None,
        source: audit::DATA_CHANNEL_SOURCE,
        detail: Some(serde_json::json!({ "action": "take_control", "result": result })),
    });
}

fn notify_control(state: &State) {
    for (id, peer) in &state.peers {
        if peer.device_id.is_some()
            && peer.channel.ready_state() == gstreamer_webrtc::WebRTCDataChannelState::Open
        {
            let message =
                serde_json::json!({ "type": "control", "owned": state.owner == Some(*id) })
                    .to_string();
            if let Err(error) = peer.channel.send_string_full(Some(&message)) {
                eprintln!("Failed to notify input control state: {error}");
            }
        }
    }
}

fn remove_peer(state: &Mutex<State>, id: u64) -> Result<(), String> {
    let mut state = state.lock().map_err(|_| "Input state lock poisoned")?;
    if state.owner == Some(id) {
        state
            .controller
            .release()
            .map_err(|error| error.to_string())?;
        state.owner = None;
    }
    state.peers.remove(&id);
    notify_control(&state);
    Ok(())
}

fn disconnect(
    state: &Mutex<State>,
    id: u64,
    errors: &mpsc::Sender<String>,
    channel: &WebRTCDataChannel,
) {
    if let Err(error) = remove_peer(state, id) {
        let _ = errors.send(error);
    }
    channel.close();
}

impl DataInput {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        controller: WindowController,
        sink: &gst::Element,
        volume: gst::Element,
        registry: Option<Arc<UpstreamRegistry>>,
        audit: Option<Arc<AuditLog>>,
        preferred_device: Option<String>,
        game: usize,
        pid: u32,
    ) -> Self {
        let state = Arc::new(Mutex::new(State {
            controller,
            registry: registry.clone(),
            audit,
            peers: HashMap::new(),
            owner: None,
            reservation: preferred_device
                .map(|device| (device, Instant::now() + RESERVATION_DURATION)),
            next_id: 0,
            stopped: false,
            last_activity: Instant::now(),
            game,
            pid,
            target: Target::Game,
            view: 0,
            image: None,
            dialog_error: false,
            menu_bar: Vec::new(),
            volume,
        }));
        let (error_tx, errors) = mpsc::channel::<String>();
        let added_state = Arc::clone(&state);
        let added_errors = error_tx.clone();
        sink.connect("consumer-added", false, move |values| {
            let webrtcbin = values[2]
                .get::<gst::Element>()
                .expect("consumer-added webrtcbin");
            let id = {
                let mut state = match added_state.lock() {
                    Ok(state) => state,
                    Err(_) => {
                        let _ = added_errors.send("Input state lock poisoned".to_owned());
                        return None;
                    }
                };
                if state.stopped {
                    return None;
                }
                let Some(id) = state.next_id.checked_add(1) else {
                    let _ = added_errors.send("Input session ID exhausted".to_owned());
                    return None;
                };
                state.next_id = id;
                id
            };
            let channel = webrtcbin.emit_by_name::<Option<WebRTCDataChannel>>(
                "create-data-channel",
                &[&CHANNEL_LABEL, &None::<gst::Structure>],
            );
            let Some(channel) = channel else {
                let _ = added_errors.send("Failed to create input data channel".to_owned());
                return None;
            };
            {
                let mut state = match added_state.lock() {
                    Ok(state) => state,
                    Err(_) => {
                        let _ = added_errors.send("Input state lock poisoned".to_owned());
                        channel.close();
                        return None;
                    }
                };
                if state.stopped {
                    channel.close();
                    return None;
                }
                let device_id = registry.is_none().then(|| id.to_string());
                if device_id.is_some() && state.owner.is_none() {
                    state.owner = Some(id);
                }
                state.peers.insert(
                    id,
                    Peer {
                        webrtcbin,
                        channel: channel.clone(),
                        device_id,
                        viewer_token: None,
                    },
                );
            }
            let open_state = Arc::clone(&added_state);
            let open_errors = added_errors.clone();
            channel.connect_on_open(move |_| {
                let result = open_state
                    .lock()
                    .map_err(|_| "Input state lock poisoned".to_owned())
                    .and_then(|state| {
                        notify_control(&state);
                        notify_dialog(&state, Some(id))
                    });
                if let Err(error) = result {
                    let _ = open_errors.send(error);
                }
            });
            let message_state = Arc::clone(&added_state);
            let message_errors = added_errors.clone();
            let message_registry = registry.clone();
            channel.connect_on_message_string(move |channel, message| {
                let Some(message) = message else {
                    disconnect(&message_state, id, &message_errors, channel);
                    return;
                };
                if message.len() as u64 > MAX_COMMAND_BYTES {
                    eprintln!("Input data channel message exceeds size limit");
                    disconnect(&message_state, id, &message_errors, channel);
                    return;
                }
                let parsed = serde_json::from_str::<serde_json::Value>(message);
                let action = parsed
                    .as_ref()
                    .ok()
                    .and_then(|value| value.get("action"))
                    .and_then(serde_json::Value::as_str);
                let response = (|| -> Result<Option<String>, String> {
                    let mut state = message_state
                        .lock()
                        .map_err(|_| "Input state lock poisoned")?;
                    let identified = state
                        .peers
                        .get(&id)
                        .is_some_and(|peer| peer.device_id.is_some());
                    if action == Some("identify") {
                        if identified {
                            return Err("Duplicate input identification".to_owned());
                        }
                        let value = parsed.as_ref().map_err(|error| error.to_string())?;
                        let token = value
                            .get("token")
                            .and_then(serde_json::Value::as_str)
                            .ok_or("Missing viewer token")?;
                        if value.as_object().is_none_or(|object| object.len() != 2) {
                            return Err("Invalid input identification".to_owned());
                        }
                        let device_id = message_registry
                            .as_ref()
                            .ok_or("Viewer authentication unavailable")?
                            .identify_viewer(token)?
                            .ok_or("Invalid viewer token")?;
                        let peer = state.peers.get_mut(&id).ok_or("Input peer is missing")?;
                        peer.device_id = Some(device_id.clone());
                        peer.viewer_token = Some(token.to_owned());
                        state.last_activity = Instant::now();
                        // The data channel is open, so ICE has selected the route by now.
                        if let Some(audit) = &state.audit {
                            let webrtcbin = &state.peers[&id].webrtcbin;
                            record_stream_route(Arc::clone(audit), webrtcbin, device_id.clone());
                        }
                        let reserved = state
                            .reservation
                            .as_ref()
                            .is_some_and(|(_, until)| *until > Instant::now());
                        let preferred = state
                            .reservation
                            .as_ref()
                            .is_some_and(|(device, _)| device == &device_id);
                        if state.owner.is_none() && (!reserved || preferred) {
                            state.owner = Some(id);
                            state.reservation = None;
                        }
                        notify_control(&state);
                        notify_dialog(&state, Some(id))?;
                        return Ok(None);
                    }
                    if !identified {
                        return Err("Input peer is not authenticated".to_owned());
                    }
                    if let Some(registry) = &state.registry {
                        let token = state
                            .peers
                            .get(&id)
                            .and_then(|peer| peer.viewer_token.as_deref())
                            .ok_or("Missing viewer token")?;
                        if !registry.viewer_active(token)? {
                            return Err("Input viewer disconnected".to_owned());
                        }
                    }
                    state.last_activity = Instant::now();
                    if action == Some("take_control") {
                        let value = parsed.as_ref().map_err(|error| error.to_string())?;
                        if value.as_object().is_none_or(|object| object.len() != 1) {
                            return Err("Invalid control request".to_owned());
                        }
                        if state
                            .reservation
                            .as_ref()
                            .is_some_and(|(_, until)| *until > Instant::now())
                        {
                            record_control(&state, id, "control_reserved");
                            return Ok(Some(
                                serde_json::json!({ "ok": false, "error": "control_reserved" })
                                    .to_string(),
                            ));
                        }
                        if state.owner != Some(id) {
                            state
                                .controller
                                .release()
                                .map_err(|error| error.to_string())?;
                            state.owner = Some(id);
                            record_control(&state, id, "ok");
                        }
                        state.reservation = None;
                        notify_control(&state);
                        return Ok(None);
                    }
                    if state.owner != Some(id) {
                        return Ok(Some(
                            serde_json::json!({ "ok": false, "error": "not_controller" })
                                .to_string(),
                        ));
                    }
                    // The audio is the same for every viewer, so the controlling device sets it.
                    if action == Some("stream_volume") {
                        let value = parsed.as_ref().map_err(|error| error.to_string())?;
                        state
                            .volume
                            .set_property("volume", requested_stream_volume(value)?);
                        return Ok(None);
                    }
                    if action == Some("restore") {
                        let value = parsed.as_ref().map_err(|error| error.to_string())?;
                        if value.as_object().is_none_or(|object| object.len() != 1) {
                            return Err("Invalid restore request".to_owned());
                        }
                        let result = crate::capture::restore_window(state.game, state.pid);
                        if let Err(error) = &result {
                            eprintln!("Failed to restore the game window: {error}");
                        }
                        return Ok(Some(
                            serde_json::json!({
                                "ok": result.is_ok(),
                                "error": result.is_err().then_some("restore_failed"),
                                "action": action,
                            })
                            .to_string(),
                        ));
                    }
                    let mut value = parsed.as_ref().map_err(|error| error.to_string())?.clone();
                    let object = value.as_object_mut().ok_or("Invalid input message")?;
                    let view = object
                        .remove("view")
                        .and_then(|value| value.as_u64())
                        .ok_or("Missing input view")?;
                    let current_target =
                        detect_target(state.game, state.pid).unwrap_or(Target::Unavailable);
                    if !input_view_is_current(
                        view,
                        state.view,
                        state.target,
                        current_target,
                        state.image.is_some() && !state.dialog_error,
                    ) {
                        state
                            .controller
                            .release()
                            .map_err(|error| error.to_string())?;
                        return Ok(Some(
                            serde_json::json!({ "ok": false, "error": "stale_view" }).to_string(),
                        ));
                    }

                    let input = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
                    let result = state
                        .controller
                        .handle_message(&input)
                        .map_err(|error| error.to_string())?;
                    Ok(Some(
                        serde_json::json!({
                            "ok": result.is_ok(),
                            "error": result.as_ref().err().map(|error| error.to_string()),
                            "action": action,
                        })
                        .to_string(),
                    ))
                })();
                match response {
                    Ok(Some(response)) => {
                        if let Err(error) = channel.send_string_full(Some(&response)) {
                            eprintln!("Failed to send input response: {error}");
                            disconnect(&message_state, id, &message_errors, channel);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!("Input data channel error: {error}");
                        disconnect(&message_state, id, &message_errors, channel);
                    }
                }
            });
            let binary_state = Arc::clone(&added_state);
            let binary_errors = added_errors.clone();
            channel.connect_on_message_data(move |channel, _| {
                eprintln!("Binary input data channel messages are not supported");
                disconnect(&binary_state, id, &binary_errors, channel);
            });
            let close_state = Arc::clone(&added_state);
            let close_errors = added_errors.clone();
            channel.connect_on_close(move |_| {
                if let Err(error) = remove_peer(&close_state, id) {
                    let _ = close_errors.send(error);
                }
            });
            let failed_state = Arc::clone(&added_state);
            let failed_errors = added_errors.clone();
            channel.connect_on_error(move |channel, error| {
                eprintln!("Input data channel failed: {error}");
                disconnect(&failed_state, id, &failed_errors, channel);
            });
            None
        });
        let removed_state = Arc::clone(&state);
        sink.connect("consumer-removed", false, move |values| {
            let webrtcbin = values[2]
                .get::<gst::Element>()
                .expect("consumer-removed webrtcbin");
            let id = match removed_state.lock() {
                Ok(state) => state
                    .peers
                    .iter()
                    .find(|(_, peer)| peer.webrtcbin == webrtcbin)
                    .map(|(id, _)| *id),
                Err(_) => {
                    let _ = error_tx.send("Input state lock poisoned".to_owned());
                    return None;
                }
            };
            if let Some(id) = id
                && let Err(error) = remove_peer(&removed_state, id)
            {
                let _ = error_tx.send(error);
            }
            None
        });
        Self {
            state,
            errors,
            worker: crate::dialog_capture::Worker::new(),
            capture_started: None,
            next_capture: Instant::now(),
            last_image_broadcast: None,
            next_menu_bar_check: Instant::now(),
        }
    }

    pub(crate) fn check(&mut self) -> Result<(), String> {
        match self.errors.try_recv() {
            Ok(error) => return Err(error),
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err("Input channel monitor stopped".to_owned());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
        let stale = {
            let mut state = self.state.lock().map_err(|_| "Input state lock poisoned")?;
            state
                .controller
                .release_if_unavailable()
                .map_err(|error| error.to_string())?;
            let target = match detect_target(state.game, state.pid) {
                Ok(target) => target,
                Err(error) => {
                    if state.target != Target::Unavailable {
                        eprintln!("Dialog detection unavailable: {error}")
                    }
                    Target::Unavailable
                }
            };
            if state.target != target {
                state
                    .controller
                    .release()
                    .map_err(|error| error.to_string())?;
                let source = match target {
                    Target::Game => Some(Source::Window(state.game)),
                    Target::Dialog(source) => Some(source),
                    Target::Minimized | Target::Unavailable => None,
                };
                if let Some(source) = source {
                    state
                        .controller
                        .set_target(source)
                        .map_err(|error| error.to_string())?;
                }
                state.target = target;
                state.view = state
                    .view
                    .checked_add(1)
                    .ok_or("Dialog view ID exhausted")?;
                state.image = None;
                state.dialog_error = false;
                self.next_capture = Instant::now();
                self.last_image_broadcast = None;
                notify_dialog(&state, None)?;
            }
            // Games hide the menu bar in fullscreen, so its items are read again periodically.
            if Instant::now() >= self.next_menu_bar_check {
                self.next_menu_bar_check = Instant::now() + MENU_BAR_CHECK_INTERVAL;
                let menu_bar = crate::menu_bar::items(state.game);
                if menu_bar != state.menu_bar {
                    state.menu_bar = menu_bar;
                    notify_dialog(&state, None)?;
                }
            }
            while let Ok((view, result)) = self.worker.frames.try_recv() {
                self.capture_started = None;
                match result {
                    Ok(frame)
                        if frame.game == state.game
                            && frame.pid == state.pid
                            && frame.view == state.view
                            && state.target == Target::Dialog(frame.source) =>
                    {
                        if state.image.as_deref() == Some(frame.image.as_str())
                            && !state.dialog_error
                        {
                            if self
                                .last_image_broadcast
                                .is_none_or(|last| last.elapsed() >= Duration::from_secs(3))
                            {
                                notify_dialog(&state, None)?;
                                self.last_image_broadcast = Some(Instant::now());
                            }
                            continue;
                        }
                        state
                            .controller
                            .release()
                            .map_err(|error| error.to_string())?;
                        state.view = state
                            .view
                            .checked_add(1)
                            .ok_or("Dialog view ID exhausted")?;
                        state.image = Some(frame.image);
                        state.dialog_error = false;
                        notify_dialog(&state, None)?;
                        self.last_image_broadcast = Some(Instant::now());
                    }
                    Ok(_) => {}
                    Err(error) => {
                        if view == state.view && matches!(state.target, Target::Dialog(_)) {
                            if !state.dialog_error {
                                eprintln!("Dialog capture failed: {error}")
                            }
                            state.image = None;
                            state.dialog_error = true;
                            self.next_capture = Instant::now() + Duration::from_secs(2);
                            self.last_image_broadcast = None;
                            notify_dialog(&state, None)?;
                        }
                    }
                }
            }
            if let Some(started) = self.capture_started {
                if started.elapsed() >= DIALOG_CAPTURE_TIMEOUT
                    && !state.dialog_error
                    && matches!(state.target, Target::Dialog(_))
                {
                    eprintln!("Dialog capture timed out");
                    state.image = None;
                    state.dialog_error = true;
                    notify_dialog(&state, None)?;
                }
            } else if let Target::Dialog(source) = state.target
                && Instant::now() >= self.next_capture
            {
                match self
                    .worker
                    .request(state.game, source, state.pid, state.view)
                {
                    Ok(()) => {
                        self.capture_started = Some(Instant::now());
                        self.next_capture = Instant::now() + DIALOG_FRAME_INTERVAL;
                    }
                    Err(error) => {
                        if !state.dialog_error {
                            eprintln!("{error}")
                        }
                        state.image = None;
                        state.dialog_error = true;
                        self.next_capture = Instant::now() + Duration::from_secs(2);
                        notify_dialog(&state, None)?;
                    }
                }
            }
            let mut stale = Vec::new();
            if let Some(registry) = &state.registry {
                for (id, peer) in &state.peers {
                    if let Some(token) = &peer.viewer_token
                        && !registry.viewer_active(token)?
                    {
                        stale.push((*id, peer.channel.clone()));
                    }
                }
            }
            stale
        };
        for (id, channel) in stale {
            remove_peer(&self.state, id)?;
            channel.close();
        }
        Ok(())
    }

    /// How long no device has used the stream. Input made on the PC itself does not count.
    pub(crate) fn idle_for(&self) -> Result<Duration, String> {
        let state = self.state.lock().map_err(|_| "Input state lock poisoned")?;
        Ok(state.last_activity.elapsed())
    }

    pub(crate) fn stop(&self) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| "Input state lock poisoned")?;
        state.stopped = true;
        state.owner = None;
        state
            .controller
            .release()
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_route_follows_the_transport_to_the_remote_candidate() {
        gst::init().unwrap();
        let candidate = |address: &str, port: u32, kind: &str| {
            gst::Structure::builder("candidate")
                .field("address", address)
                .field("port", port)
                .field("candidate-type", kind)
                .field("protocol", "udp")
                .build()
        };
        let stats = gst::Structure::builder("application/x-webrtc-stats")
            .field(
                "transport",
                gst::Structure::builder("transport")
                    .field("selected-candidate-pair-id", "pair")
                    .build(),
            )
            .field(
                "pair",
                gst::Structure::builder("candidate-pair")
                    .field("local-candidate-id", "local")
                    .field("remote-candidate-id", "remote")
                    .build(),
            )
            .field("local", candidate("192.0.2.1", 50000, "host"))
            .field("remote", candidate("192.0.2.23", 50001, "prflx"))
            .field("other", candidate("198.51.100.1", 50002, "host"))
            .build();
        assert_eq!(
            selected_route(&stats),
            Some(Route {
                address: "192.0.2.23".to_owned(),
                port: 50001,
                candidate_type: "prflx".to_owned(),
                protocol: "udp".to_owned(),
                local_address: "192.0.2.1".to_owned(),
            })
        );
        let unselected = gst::Structure::builder("application/x-webrtc-stats")
            .field("remote", candidate("192.0.2.23", 50001, "prflx"))
            .build();
        assert_eq!(selected_route(&unselected), None);
    }

    #[test]
    fn stream_volume_requests_are_percentages_up_to_the_limit() {
        let request = |value: serde_json::Value| requested_stream_volume(&value);
        assert_eq!(
            request(serde_json::json!({ "action": "stream_volume", "percent": 0 })),
            Ok(0.0)
        );
        assert_eq!(
            request(serde_json::json!({ "action": "stream_volume", "percent": 250 })),
            Ok(2.5)
        );
        assert_eq!(
            request(serde_json::json!({ "action": "stream_volume", "percent": 300 })),
            Ok(3.0)
        );
        for invalid in [
            serde_json::json!({ "action": "stream_volume", "percent": 301 }),
            serde_json::json!({ "action": "stream_volume", "percent": -1 }),
            serde_json::json!({ "action": "stream_volume", "percent": 1.5 }),
            serde_json::json!({ "action": "stream_volume" }),
            serde_json::json!({ "action": "stream_volume", "percent": 100, "view": 0 }),
        ] {
            assert!(request(invalid).is_err());
        }
    }

    #[test]
    fn input_requires_the_current_visible_target() {
        assert!(input_view_is_current(
            0,
            0,
            Target::Game,
            Target::Game,
            false
        ));
        assert!(!input_view_is_current(
            0,
            1,
            Target::Dialog(Source::Window(42)),
            Target::Dialog(Source::Window(42)),
            true
        ));
        assert!(!input_view_is_current(
            1,
            1,
            Target::Dialog(Source::Window(42)),
            Target::Game,
            true
        ));
        assert!(!input_view_is_current(
            1,
            1,
            Target::Dialog(Source::Window(42)),
            Target::Dialog(Source::Window(42)),
            false
        ));
        assert!(!input_view_is_current(
            1,
            1,
            Target::Unavailable,
            Target::Unavailable,
            true
        ));
        assert!(input_view_is_current(
            1,
            1,
            Target::Dialog(Source::Window(42)),
            Target::Dialog(Source::Window(42)),
            true
        ));
        assert!(!input_view_is_current(
            1,
            1,
            Target::Minimized,
            Target::Minimized,
            true
        ));
    }
}
