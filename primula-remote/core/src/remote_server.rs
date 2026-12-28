use crate::audit::{self, AuditLog, Event, RecentDevices, Severity};
use crate::client_requests::{ClientAction, ClientRequests, StreamQuality};
use crate::hub;
use crate::pairing::{self, Device, DeviceKind, PIN_LIFETIME, Pairing, PairingRejected};
use crate::peer_events;
use crate::peers::{self, Peer, PeerClient, PeerError, Peers};
use crate::signalling_proxy::{self, SessionInfo, StreamEndReason, Upstream, UpstreamRegistry};
use crate::tailscale::{self, LookupError, NodeLookup, TailscaleOrigin};
use crate::unlock::{self, Passkeys, Purpose, UnlockMethod, Unlocks};
use crate::webauthn::{self, RelyingParty};
use crate::{PROTOCOL_HEADER, PROTOCOL_VERSION};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Request, State, WebSocketUpgrade},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{MethodRouter, get, post},
};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::HashMap,
    error::Error,
    fs::File,
    io::{self, BufRead, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{
    runtime::Runtime,
    sync::{Notify, Semaphore, broadcast},
};

const COOKIE_NAME: &str = "__Host-primula_device";
/// Holds the token of an unlocked session, and ends with the browser session.
const UNLOCK_COOKIE: &str = "__Host-primula_unlock";
/// The user handle of every passkey, which belong to the PC's owner rather than to one device.
const PASSKEY_USER_ID: &[u8] = b"primula-owner";
/// How long one connection may take. It is longer than a request passed on to another PC may wait
/// (see `peers`), so that a PC that does not answer is reported as such rather than cutting off the
/// connection that asked.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(20);
/// Large enough for a part of a screenshot that Primula sends in its answer to a device.
const MAX_PARENT_COMMAND: u64 = 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy)]
pub enum Lifetime {
    Diagnostic,
    Managed,
}

struct StaticAssets {
    html: Bytes,
    script: Bytes,
    style: Bytes,
    manifest: Bytes,
    icon_192: Bytes,
    icon_512: Bytes,
}

impl StaticAssets {
    fn load(directory: &Path) -> Result<Self, Box<dyn Error>> {
        fn read(path: &Path) -> Result<Bytes, Box<dyn Error>> {
            let mut bytes = Vec::new();
            File::open(path)?
                .take(MAX_ASSET_BYTES + 1)
                .read_to_end(&mut bytes)?;
            if bytes.is_empty() || bytes.len() as u64 > MAX_ASSET_BYTES {
                return Err(format!("Invalid remote client asset: {}", path.display()).into());
            }
            Ok(bytes.into())
        }
        Ok(Self {
            html: read(&directory.join("remote.html"))?,
            script: read(&directory.join("remote.js"))?,
            style: read(&directory.join("remote.css"))?,
            manifest: read(&directory.join("manifest.webmanifest"))?,
            icon_192: read(&directory.join("remote-icon-192.png"))?,
            icon_512: read(&directory.join("remote-icon-512.png"))?,
        })
    }
}

#[derive(Clone)]
struct AppState {
    pairing: Arc<Mutex<Pairing>>,
    passkeys: Arc<Mutex<Passkeys>>,
    unlocks: Arc<Mutex<Unlocks>>,
    audit: Arc<AuditLog>,
    recent: Arc<RecentDevices>,
    origin: Arc<TailscaleOrigin>,
    nodes: Arc<NodeLookup>,
    upstream: Arc<UpstreamRegistry>,
    /// Ends the viewer sessions of the device whose ID is sent: when it is revoked or locked.
    revoked: broadcast::Sender<String>,
    sockets: Arc<Semaphore>,
    assets: Option<Arc<StaticAssets>>,
    lifetime: Lifetime,
    client_requests: Arc<ClientRequests>,
    client_requests_enabled: bool,
    /// A relay, which runs without Primula and is managed by admin PCs.
    relay: bool,
    /// Whether devices get this PC's own games as well as other PCs'. A relay has none, and a PC
    /// set to be only a hub keeps its own to itself.
    own_games: bool,
    /// The other PCs whose games this PC shows among its own, as their hub.
    peers: Arc<Mutex<Peers>>,
    peer_client: Arc<PeerClient>,
    /// The other PC whose stream each of this hub's devices watches, by device ID; a device not
    /// listed watches this PC's.
    stream_targets: Arc<Mutex<HashMap<String, String>>>,
    /// How many signalling connections each device has to other PCs through this hub, which
    /// count as watching a stream.
    relayed_viewers: Arc<Mutex<HashMap<String, usize>>>,
    /// Tells the hubs that listen that this PC's games changed; see `peer_events`.
    games_changed: broadcast::Sender<()>,
    /// The connections of hubs that listen, apart from `sockets` so that they never keep a
    /// device from watching a stream.
    listeners: Arc<Semaphore>,
    /// Notified when a PC is paired or removed, so that this hub listens to the PCs it has.
    peers_changed: Arc<Notify>,
}

impl AppState {
    fn new(
        pairing: Pairing,
        passkeys: Passkeys,
        audit: AuditLog,
        peers: Peers,
        origin: &str,
    ) -> Result<Self, Box<dyn Error>> {
        Ok(Self {
            pairing: Arc::new(Mutex::new(pairing)),
            passkeys: Arc::new(Mutex::new(passkeys)),
            unlocks: Arc::default(),
            audit: Arc::new(audit),
            recent: Arc::default(),
            origin: Arc::new(TailscaleOrigin::parse(origin)?),
            nodes: Arc::new(NodeLookup::new()),
            upstream: Arc::new(UpstreamRegistry::default()),
            revoked: broadcast::channel(64).0,
            sockets: Arc::new(Semaphore::new(8)),
            assets: None,
            lifetime: Lifetime::Diagnostic,
            client_requests: Arc::new(ClientRequests::default()),
            client_requests_enabled: false,
            relay: false,
            own_games: true,
            peers: Arc::new(Mutex::new(peers)),
            peer_client: Arc::new(PeerClient::new()?),
            stream_targets: Arc::default(),
            relayed_viewers: Arc::default(),
            games_changed: broadcast::channel(16).0,
            listeners: Arc::new(Semaphore::new(8)),
            peers_changed: Arc::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_upstream_closes_existing_connections_and_keeps_authentication() {
        use futures_util::StreamExt;
        use gst_plugin_webrtc_signalling::server::async_tungstenite::{
            tokio::connect_async,
            tungstenite::{Error, Message, client::IntoClientRequest},
        };

        let first = crate::signalling::Signalling::start(0).unwrap();
        let second = crate::signalling::Signalling::start(0).unwrap();
        let pairing = Pairing::new(Connection::open_in_memory().unwrap()).unwrap();
        let audit = AuditLog::new(Connection::open_in_memory().unwrap()).unwrap();
        let passkeys = Passkeys::new(Connection::open_in_memory().unwrap()).unwrap();
        let state = AppState::new(
            pairing,
            passkeys,
            audit,
            Peers::new(Connection::open_in_memory().unwrap()).unwrap(),
            "https://host.example.ts.net",
        )
        .unwrap();
        let token = {
            let mut pairing = state.pairing.lock().unwrap();
            let pin = pairing.begin(Instant::now(), DeviceKind::Device).unwrap();
            pairing
                .pair(&pin, "Phone", DeviceKind::Device, Instant::now())
                .unwrap()
                .1
        };
        let upstream = |signalling: &crate::signalling::Signalling| Upstream {
            port: signalling.port,
            token: signalling.token().to_owned(),
        };
        state.upstream.replace(Some(upstream(&first))).unwrap();
        let runtime = Runtime::new().unwrap();
        runtime.block_on(async {
            async fn assert_availability(
                state: &AppState,
                token: &str,
                expected: bool,
                reason: Option<&str>,
            ) {
                let mut headers = HeaderMap::new();
                headers.insert(
                    header::COOKIE,
                    HeaderValue::from_str(&format!("{COOKIE_NAME}={token}")).unwrap(),
                );
                let response = session(
                    State(state.clone()),
                    headers,
                    Json(SessionRequest::default()),
                )
                .await;
                assert_eq!(response.status(), StatusCode::OK);
                let body = axum::body::to_bytes(response.into_body(), 2048)
                    .await
                    .unwrap();
                let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["streamAvailable"], expected);
                assert_eq!(body["streamEndReason"], serde_json::json!(reason));
            }

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let router = Router::new()
                .route("/ws", get(signalling_socket))
                .layer(middleware::from_fn_with_state(state.clone(), guard))
                .with_state(state.clone());
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let request = || {
                let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
                let headers = request.headers_mut();
                headers.insert(
                    header::HOST,
                    HeaderValue::from_static("host.example.ts.net"),
                );
                headers.insert(
                    header::ORIGIN,
                    HeaderValue::from_static("https://host.example.ts.net"),
                );
                headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
                headers.insert(
                    header::COOKIE,
                    HeaderValue::from_str(&format!("{COOKIE_NAME}={token}")).unwrap(),
                );
                request
            };
            let (mut socket, _) = connect_async(request()).await.unwrap();
            assert_availability(&state, &token, true, None).await;
            tokio::time::timeout(Duration::from_secs(5), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            state.upstream.end(StreamEndReason::WindowClosed).unwrap();
            assert_availability(&state, &token, false, Some("window_closed")).await;
            let idle = stream_info(&SessionInfo {
                available: false,
                end_reason: Some(StreamEndReason::Idle),
                stream_id: None,
                switched: Vec::new(),
            });
            assert_eq!(idle["streamEndReason"], "stopped");
            assert_eq!(idle["streamIdle"], true);
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(Ok(message)) = socket.next().await {
                    if matches!(message, Message::Close(_)) {
                        break;
                    }
                }
            })
            .await
            .unwrap();
            let error = connect_async(request()).await.unwrap_err();
            assert!(matches!(error, Error::Http(response) if response.status().as_u16() == 503));
            state.upstream.replace(Some(upstream(&second))).unwrap();
            assert_availability(&state, &token, true, None).await;
            let (mut replacement, _) = connect_async(request()).await.unwrap();
            tokio::time::timeout(Duration::from_secs(5), replacement.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            state.upstream.replace(Some(upstream(&first))).unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(Ok(message)) = replacement.next().await {
                    if matches!(message, Message::Close(_)) {
                        break;
                    }
                }
            })
            .await
            .unwrap();
            let (mut switched, _) = connect_async(request()).await.unwrap();
            tokio::time::timeout(Duration::from_secs(5), switched.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            switched.close(None).await.unwrap();
            server.abort();
        });
    }

    #[test]
    fn revoking_a_device_ends_only_its_viewer_sessions_and_their_input() {
        use futures_util::StreamExt;
        use gst_plugin_webrtc_signalling::server::async_tungstenite::{
            tokio::connect_async,
            tungstenite::{Message, client::IntoClientRequest},
        };

        let signalling = crate::signalling::Signalling::start(0).unwrap();
        let pairing = Pairing::new(Connection::open_in_memory().unwrap()).unwrap();
        let audit = AuditLog::new(Connection::open_in_memory().unwrap()).unwrap();
        let passkeys = Passkeys::new(Connection::open_in_memory().unwrap()).unwrap();
        let state = AppState::new(
            pairing,
            passkeys,
            audit,
            Peers::new(Connection::open_in_memory().unwrap()).unwrap(),
            "https://host.example.ts.net",
        )
        .unwrap();
        let pair = |name| {
            let mut pairing = state.pairing.lock().unwrap();
            let pin = pairing.begin(Instant::now(), DeviceKind::Device).unwrap();
            pairing
                .pair(&pin, name, DeviceKind::Device, Instant::now())
                .unwrap()
        };
        let (revoked, revoked_token) = pair("Phone");
        let (kept, kept_token) = pair("Tablet");
        state
            .upstream
            .replace(Some(Upstream {
                port: signalling.port,
                token: signalling.token().to_owned(),
            }))
            .unwrap();
        let runtime = Runtime::new().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let router = Router::new()
                .route("/ws", get(signalling_socket))
                .layer(middleware::from_fn_with_state(state.clone(), guard))
                .with_state(state.clone());
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            // Opens signalling as the Primula client does, which gives the viewer token that
            // identifies the device's input data channel.
            let open = |credential: String| async move {
                let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
                let headers = request.headers_mut();
                headers.insert(
                    header::HOST,
                    HeaderValue::from_static("host.example.ts.net"),
                );
                headers.insert(
                    header::ORIGIN,
                    HeaderValue::from_static("https://host.example.ts.net"),
                );
                headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
                headers.insert(
                    header::COOKIE,
                    HeaderValue::from_str(&format!("{COOKIE_NAME}={credential}")).unwrap(),
                );
                headers.insert(
                    header::SEC_WEBSOCKET_PROTOCOL,
                    HeaderValue::from_static("primula-v1"),
                );
                let (mut socket, _) = connect_async(request).await.unwrap();
                let hello = tokio::time::timeout(Duration::from_secs(5), socket.next())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                let hello: serde_json::Value =
                    serde_json::from_str(hello.to_text().unwrap()).unwrap();
                assert_eq!(hello["type"], "primulaSession");
                let token = hello["token"].as_str().unwrap().to_owned();
                (socket, token)
            };
            let (mut revoked_socket, revoked_viewer) = open(revoked_token).await;
            let (mut kept_socket, kept_viewer) = open(kept_token).await;
            for (viewer, device) in [(&revoked_viewer, &revoked), (&kept_viewer, &kept)] {
                assert_eq!(
                    state.upstream.identify_viewer(viewer).unwrap().as_deref(),
                    Some(device.id.as_str())
                );
            }
            assert!(state.upstream.device_viewing(&revoked.id).unwrap());

            state.revoked.send(revoked.id.clone()).unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(Ok(message)) = revoked_socket.next().await {
                    if matches!(message, Message::Close(_)) {
                        break;
                    }
                }
            })
            .await
            .unwrap();
            // The input data channel accepts a message only while its viewer is active, and
            // drops its peer once the viewer is gone.
            tokio::time::timeout(Duration::from_secs(5), async {
                while state.upstream.viewer_active(&revoked_viewer).unwrap() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            assert!(!state.upstream.device_viewing(&revoked.id).unwrap());
            assert!(state.upstream.viewer_active(&kept_viewer).unwrap());
            let next = tokio::time::timeout(Duration::from_millis(200), kept_socket.next()).await;
            assert!(
                !matches!(next, Ok(None | Some(Err(_)) | Some(Ok(Message::Close(_))))),
                "the other device's signalling closed"
            );
            kept_socket.close(None).await.unwrap();
            server.abort();
        });
    }
}

async fn guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let static_request = request.method() == Method::GET
        && matches!(
            request.uri().path(),
            "/" | "/remote.js"
                | "/remote.css"
                | "/manifest.webmanifest"
                | "/remote-icon-192.png"
                | "/remote-icon-512.png"
        );
    let mut response = if outside_tailnet(request.headers()) {
        record_request(
            &state,
            request.headers(),
            Severity::Warning,
            "outside_tailnet",
            None,
            None,
        );
        (StatusCode::FORBIDDEN, "Outside the tailnet").into_response()
    } else if state
        .origin
        .accepts_headers(request.headers(), !static_request)
    {
        next.run(request).await
    } else {
        (StatusCode::FORBIDDEN, "Invalid request origin").into_response()
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let csp = if static_request && state.assets.is_some() {
        let websocket_origin = state.origin.websocket_origin();
        HeaderValue::from_str(&format!(
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; manifest-src 'self'; connect-src 'self' {websocket_origin}; media-src blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
        ))
        .expect("validated origin is a valid CSP header")
    } else {
        HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'")
    };
    headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn client_asset(State(state): State<AppState>, uri: Uri) -> Response {
    let Some(assets) = &state.assets else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (body, content_type) = match uri.path() {
        "/" => (&assets.html, "text/html; charset=utf-8"),
        "/remote.js" => (&assets.script, "text/javascript; charset=utf-8"),
        "/remote.css" => (&assets.style, "text/css; charset=utf-8"),
        "/manifest.webmanifest" => (&assets.manifest, "application/manifest+json"),
        "/remote-icon-192.png" => (&assets.icon_192, "image/png"),
        "/remote-icon-512.png" => (&assets.icon_512, "image/png"),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    ([(header::CONTENT_TYPE, content_type)], body.clone()).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairRequest {
    /// A PIN that the user enters, or a ticket that Primula on this PC passes to a window or a
    /// browser it opens.
    pin: Option<String>,
    ticket: Option<String>,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyRequest {}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SessionRequest {
    /// Answers without asking the other PC whose stream the device watches, which may be off.
    #[serde(default)]
    skip_peer: bool,
}

/// A page of the game list a device sees, which goes on from this PC's games to each other PC's.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GameListRequest {
    offset: u32,
    /// The ID of the other PC whose games the page is from, or none for this PC's.
    #[serde(default)]
    source: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GameRequest {
    game_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ThumbnailRequest {
    game_id: String,
    version: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GameDetailsRequest {
    game_id: String,
    date: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScreenshotImageRequest {
    game_id: String,
    name: String,
    preview: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScreenshotFileRequest {
    game_id: String,
    name: String,
    offset: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartStreamRequest {
    game_id: String,
    quality: StreamQuality,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PrepareStreamRequest {
    game_id: String,
    confirmation: Option<String>,
    /// Given to restart the game's active stream in this quality.
    quality: Option<StreamQuality>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExitGameRequest {
    target_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GameVolumeRequest {
    percent: Option<u8>,
    muted: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GameIsolationRequest {
    enabled: bool,
}

fn server_error(error: impl std::fmt::Display) -> Response {
    eprintln!("Remote authentication error: {error}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "Authentication unavailable",
    )
        .into_response()
}

async fn pair(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<PairRequest>,
) -> Response {
    pair_kind(state, headers, request, DeviceKind::Device).await
}

/// Pairs a hub, which keeps the credential itself rather than in a cookie.
async fn pair_hub(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<PairRequest>,
) -> Response {
    if !same_protocol(&headers) {
        return protocol_mismatch();
    }
    pair_kind(state, headers, request, DeviceKind::Hub).await
}

/// Pairs a PC that manages this relay with an admin PIN; see `admin`.
async fn pair_admin(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<PairRequest>,
) -> Response {
    if !state.relay {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !same_protocol(&headers) {
        return protocol_mismatch();
    }
    pair_kind(state, headers, request, DeviceKind::Admin).await
}

/// Carries out a command from a PC that manages this relay: the commands of the relay's command
/// line, apart from those for streaming and for Primula's requests, which a relay has none of.
async fn admin(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(command): Json<serde_json::Value>,
) -> Response {
    if !state.relay {
        return StatusCode::NOT_FOUND.into_response();
    }
    let device = match bearer_device(&state, &headers, DeviceKind::Admin).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    let action = command["action"].as_str().unwrap_or_default().to_owned();
    let command = match serde_json::from_value::<ParentCommand>(command) {
        Ok(
            command @ (ParentCommand::Begin { .. }
            | ParentCommand::List {}
            | ParentCommand::Revoke { .. }
            | ParentCommand::SetUnlock { .. }
            | ParentCommand::SetBackgroundLock { .. }
            | ParentCommand::AcceptPasskey {}
            | ParentCommand::ListPasskeys {}
            | ParentCommand::DeletePasskey { .. }
            | ParentCommand::AddPeer { .. }
            | ParentCommand::ListPeers {}
            | ParentCommand::RemovePeer { .. }
            | ParentCommand::ListEvents { .. }
            | ParentCommand::LastConnected {}
            | ParentCommand::Version {}),
        ) => command,
        _ => return (StatusCode::UNPROCESSABLE_ENTITY, "Invalid command").into_response(),
    };
    let reads = matches!(
        command,
        ParentCommand::List {}
            | ParentCommand::ListPasskeys {}
            | ParentCommand::ListPeers {}
            | ParentCommand::ListEvents { .. }
            | ParentCommand::LastConnected {}
            | ParentCommand::Version {}
    );
    let runtime = tokio::runtime::Handle::current();
    let task_state = state.clone();
    let result = tokio::task::spawn_blocking(move || {
        run_command(&task_state, &runtime, None, command).map_err(|error| error.to_string())
    })
    .await
    .unwrap_or_else(|error| Err(error.to_string()));
    // Which PC changed the relay, since the change itself is recorded as the relay's own.
    if !reads {
        record_request(
            &state,
            &headers,
            Severity::Info,
            "admin_command",
            Some(&device),
            Some(serde_json::json!({ "action": action, "ok": result.is_ok() })),
        );
    }
    match result {
        Ok(data) => Json(data).into_response(),
        Err(error) => conflict(&error),
    }
}

async fn pair_kind(
    state: AppState,
    headers: HeaderMap,
    request: PairRequest,
    kind: DeviceKind,
) -> Response {
    let available = match state.upstream.available() {
        Ok(available) => available,
        Err(error) => return server_error(error),
    };
    // Looked up first, so that a failed lookup does not use up the PIN.
    let node = match request_node(&state, &headers).await {
        Ok(node) => node,
        Err(response) => return response,
    };
    // A ticket is for Primula's window on this PC, which reaches it through Serve as this
    // PC's own node.
    let from_this_pc = match (&request.ticket, &node) {
        (Some(_), Some(node)) => match own_node(&state, &headers).await {
            Ok(own) => own == *node,
            Err(response) => return response,
        },
        _ => false,
    };
    let result = {
        let mut pairing = match state.pairing.lock() {
            Ok(pairing) => pairing,
            Err(error) => return server_error(error),
        };
        let now = Instant::now();
        match (&request.pin, &request.ticket) {
            (Some(pin), None) => pairing.pair(pin, &request.name, kind, now),
            (None, Some(ticket)) if kind == DeviceKind::Device => {
                pairing.pair_with_ticket(ticket, &request.name, from_this_pc, now)
            }
            _ => Err(PairingRejected("invalid_request").into()),
        }
        .and_then(|(mut device, token)| {
            if let Some(node) = node {
                pairing.bind_node(&device.id, &node)?;
                device.node_id = Some(node);
            }
            Ok((device, token))
        })
    };
    match &result {
        Ok((device, _)) => {
            // Pairing happens at the PC, so it does not count as a connection to notify.
            state.recent.seen(&device.id, audit::unix_now());
            record_request(
                &state,
                &headers,
                Severity::Info,
                "paired",
                Some(device),
                None,
            );
        }
        Err(error) if error.is::<PairingRejected>() => record_request(
            &state,
            &headers,
            Severity::Warning,
            "pair_failed",
            None,
            Some(serde_json::json!({ "reason": error.to_string() })),
        ),
        Err(_) => {}
    }
    match result {
        Ok((device, token)) if kind != DeviceKind::Device => {
            Json(serde_json::json!({ "device": device, "token": token })).into_response()
        }
        Ok((device, token)) => {
            let cookie = format!(
                "{COOKIE_NAME}={token}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=31536000"
            );
            let Ok(cookie) = HeaderValue::from_str(&cookie) else {
                return server_error("Invalid device cookie");
            };
            let mut response = Json(serde_json::json!({
                "device": device, "streamAvailable": available
            }))
            .into_response();
            response.headers_mut().insert(header::SET_COOKIE, cookie);
            response
        }
        Err(error) if error.is::<PairingRejected>() => {
            (StatusCode::FORBIDDEN, "Pairing failed").into_response()
        }
        Err(error) => server_error(error),
    }
}

/// The device's Tailscale address, from the `X-Forwarded-For` header that Tailscale Serve sets.
///
/// The server listens only on loopback, so only Tailscale Serve or a program on this PC can reach
/// it, and a missing header means the request did not pass through Serve. If the server ever
/// listens on another address, devices could connect directly and set this header themselves:
/// record the connection's actual peer address instead.
fn forwarded_source(headers: &HeaderMap) -> Option<String> {
    forwarded_address(headers).map(|address| address.to_string())
}

/// The stable ID of the Tailscale node that sent a request through Tailscale Serve, or `None` for
/// a request from this PC. A failed lookup is recorded and becomes the response: an address of no
/// node apart from a lookup that could not be done, which is usually brief.
async fn request_node(state: &AppState, headers: &HeaderMap) -> Result<Option<String>, Response> {
    let Some(address) = forwarded_address(headers) else {
        return Ok(None);
    };
    let nodes = Arc::clone(&state.nodes);
    let result = tokio::task::spawn_blocking(move || nodes.stable_id(address))
        .await
        .unwrap_or_else(|error| Err(LookupError::Failed(error.to_string())));
    result.map(Some).map_err(|error| {
        eprintln!("Tailscale node lookup failed: {error}");
        let kind = match error {
            LookupError::NotFound => "node_not_found",
            LookupError::Failed(_) => "node_lookup_failed",
        };
        record_request(state, headers, Severity::Warning, kind, None, None);
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "Tailscale node lookup failed",
        )
            .into_response()
    })
}

/// The stable ID of this PC's own Tailscale node. A failed lookup is recorded and becomes the
/// response.
async fn own_node(state: &AppState, headers: &HeaderMap) -> Result<String, Response> {
    let nodes = Arc::clone(&state.nodes);
    let result = tokio::task::spawn_blocking(move || nodes.own_stable_id())
        .await
        .unwrap_or_else(|error| Err(error.to_string()));
    result.map_err(|error| {
        eprintln!("Tailscale own node lookup failed: {error}");
        record_request(
            state,
            headers,
            Severity::Warning,
            "node_lookup_failed",
            None,
            None,
        );
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "Tailscale node lookup failed",
        )
            .into_response()
    })
}

fn forwarded_address(headers: &HeaderMap) -> Option<std::net::IpAddr> {
    // Serve appends the address it saw, so the last entry is the one a device cannot forge.
    let value = headers.get_all("x-forwarded-for").iter().next_back()?;
    value.to_str().ok()?.rsplit(',').next()?.trim().parse().ok()
}

/// Whether a request reached Tailscale Serve from outside the tailnet: through Tailscale Funnel,
/// which marks the requests it forwards, or from an address Tailscale does not assign. Funnel
/// would otherwise expose the server to the internet if it were turned on for its port by mistake.
fn outside_tailnet(headers: &HeaderMap) -> bool {
    headers.contains_key("tailscale-funnel-request")
        || (headers.contains_key("x-forwarded-for")
            && !forwarded_address(headers).is_some_and(tailscale::is_tailnet_address))
}

/// Records an event for a request, as a warning when it did not pass through Tailscale Serve.
fn record_request(
    state: &AppState,
    headers: &HeaderMap,
    severity: Severity,
    kind: &'static str,
    device: Option<&Device>,
    detail: Option<serde_json::Value>,
) {
    let source = forwarded_source(headers);
    state.audit.record_now(Event {
        severity: if source.is_some() {
            severity
        } else {
            Severity::Warning
        },
        kind,
        device_id: device.map(|device| device.id.as_str()),
        device_name: device.map(|device| device.name.as_str()),
        source: source.as_deref().unwrap_or(audit::LOCAL_SOURCE),
        detail,
    });
}

/// What a credential was found to be.
enum Credential {
    Valid(Device),
    /// Not the credential of a paired device.
    Invalid,
    /// A paired device's credential, sent from a node other than the one it is bound to.
    OtherNode(Device),
}

/// Checks a credential, and binds a device paired before credentials were bound to nodes to the
/// node it connects from.
fn check_credential(
    pairing: &mut Pairing,
    token: &str,
    node: Option<String>,
) -> Result<Credential, Box<dyn Error>> {
    let Some(mut device) = pairing.authenticate(token)? else {
        return Ok(Credential::Invalid);
    };
    match (&device.node_id, node) {
        (Some(bound), Some(node)) if *bound != node => return Ok(Credential::OtherNode(device)),
        (None, Some(node)) => {
            pairing.bind_node(&device.id, &node)?;
            device.node_id = Some(node);
        }
        _ => {}
    }
    Ok(Credential::Valid(device))
}

/// Authenticates a device by its credential, from the Tailscale node it is bound to. A device
/// connecting again after being away is recorded, and Primula is told so that the PC can notify
/// the user.
async fn authenticate_device(
    state: &AppState,
    headers: &HeaderMap,
    token: &str,
    kind: DeviceKind,
) -> Result<Option<Device>, Response> {
    let node = request_node(state, headers).await?;
    let credential = match state.pairing.lock() {
        Ok(mut pairing) => check_credential(&mut pairing, token, node).map_err(server_error)?,
        Err(error) => return Err(server_error(error)),
    };
    let device = match credential {
        Credential::Valid(device) if device.kind == kind => device,
        // A hub's credential is not a device's, and the other way around.
        Credential::Valid(_) | Credential::Invalid => {
            record_request(
                state,
                headers,
                Severity::Warning,
                "invalid_credential",
                None,
                None,
            );
            return Ok(None);
        }
        Credential::OtherNode(device) => {
            record_request(
                state,
                headers,
                Severity::Warning,
                "node_mismatch",
                Some(&device),
                None,
            );
            return Ok(None);
        }
    };
    if state.recent.seen(&device.id, audit::unix_now()) {
        record_request(
            state,
            headers,
            Severity::Info,
            "connected",
            Some(&device),
            None,
        );
        // A hub connects on behalf of devices that the hub has already told its user about.
        if matches!(state.lifetime, Lifetime::Managed)
            && device.kind == DeviceKind::Device
            && let Err(error) = emit_device_connected(&device.name)
        {
            eprintln!("Failed to report device connection: {error}");
        }
    }
    Ok(Some(device))
}

/// Client actions that change the PC, which are recorded with their outcome. Reads, input and
/// volume changes are left out to keep the log small.
fn audited(action: &ClientAction) -> bool {
    match action {
        ClientAction::Launch { .. }
        | ClientAction::TerminateGame { .. }
        | ClientAction::StartStream { .. }
        | ClientAction::StopStream {}
        | ClientAction::Terminate { .. }
        | ClientAction::CloseGame { .. }
        | ClientAction::SetGameIsolation { .. }
        | ClientAction::TakeScreenshot {}
        | ClientAction::ContinueSandboxieReminder {} => true,
        // Confirming a switch stops another device's stream.
        ClientAction::PrepareStream { confirmation, .. } => confirmation.is_some(),
        ClientAction::Games { .. }
        | ClientAction::GameStatus {}
        | ClientAction::Thumbnail { .. }
        | ClientAction::GameDetails { .. }
        | ClientAction::GameIcon { .. }
        | ClientAction::CurrentGame {}
        | ClientAction::PrepareTerminate {}
        | ClientAction::GameVolume {}
        | ClientAction::SetGameVolume { .. }
        | ClientAction::ResetCaptureVolume {}
        | ClientAction::ScreenshotList { .. }
        | ClientAction::ScreenshotImage { .. }
        | ClientAction::ScreenshotFile { .. }
        | ClientAction::SandboxieReminder {} => false,
    }
}

fn cookie_token(headers: &HeaderMap) -> Option<&str> {
    cookie_value(headers, COOKIE_NAME)
}

/// The value of the cookie `name`, when the request sends it once.
fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut headers = headers.get_all(header::COOKIE).iter();
    let cookie = headers.next()?.to_str().ok()?;
    if headers.next().is_some() {
        return None;
    }
    let mut matching = cookie.split(';').filter_map(|part| {
        let (key, value) = part.trim().split_once('=')?;
        (key == name).then_some(value)
    });
    let token = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some(token)
}

async fn session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<SessionRequest>,
) -> Response {
    let Some(token) = cookie_token(&headers) else {
        return (StatusCode::UNAUTHORIZED, "Not authenticated").into_response();
    };
    let device = match authenticate_device(&state, &headers, token, DeviceKind::Device).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    let Some(device) = device else {
        return (StatusCode::UNAUTHORIZED, "Not authenticated").into_response();
    };
    // Checking the session is not use: the client checks it periodically on its own.
    let unlocked = match unlocked(&state, &headers, &device, false) {
        Ok(unlocked) => unlocked,
        Err(response) => return response,
    };
    let registration = match state.unlocks.lock() {
        Ok(unlocks) => unlocks.registration_open(Instant::now()),
        Err(error) => return server_error(error),
    };
    if !unlocked {
        return Json(serde_json::json!({
            "device": device, "locked": true, "passkeyRegistration": registration
        }))
        .into_response();
    }
    let stream = match stream_target(&state, &device) {
        Ok(Some(_)) if request.skip_peer => serde_json::json!({
            "streamAvailable": false, "streamEndReason": null,
            "streamId": null, "switchedStreamIds": [], "streamPending": true
        }),
        Ok(Some((peer, token))) => peer_stream_info(&state, &peer, &token).await,
        Ok(None) => match state.upstream.session_info() {
            Ok(info) => stream_info(&info),
            Err(error) => return server_error(error),
        },
        Err(response) => return response,
    };
    let mut body = serde_json::json!({
        "device": device, "locked": false, "passkeyRegistration": registration
    });
    if let (Some(body), Value::Object(stream)) = (body.as_object_mut(), stream) {
        body.extend(stream);
    }
    Json(body).into_response()
}

fn stream_info(info: &SessionInfo) -> Value {
    // Pages served by an older hub reject reasons they do not know, so an idle end is sent as a stop
    // with a separate mark.
    let idle = info.end_reason == Some(StreamEndReason::Idle);
    let end_reason = if idle {
        Some(StreamEndReason::Stopped)
    } else {
        info.end_reason
    };
    serde_json::json!({
        "streamAvailable": info.available, "streamEndReason": end_reason, "streamIdle": idle,
        "streamId": info.stream_id, "switchedStreamIds": info.switched
    })
}

/// The stream on another PC that a device watches through this hub. One that does not answer
/// has no stream to watch for now.
async fn peer_stream_info(state: &AppState, peer: &Peer, token: &str) -> Value {
    let info = state.peer_client.stream(peer, token).await;
    let info = info.ok().and_then(|info| {
        let info = info.as_object()?;
        let field = |key: &str| info.get(key).cloned().unwrap_or(Value::Null);
        info.get("streamAvailable")?.as_bool()?;
        Some(serde_json::json!({
            "streamAvailable": field("streamAvailable"),
            "streamEndReason": field("streamEndReason"),
            "streamIdle": field("streamIdle"),
            "streamId": field("streamId"),
            "switchedStreamIds": info.get("switchedStreamIds").filter(|ids| ids.is_array()).cloned().unwrap_or_default(),
        }))
    });
    info.unwrap_or_else(|| {
        serde_json::json!({
            "streamAvailable": false, "streamEndReason": null,
            "streamId": null, "switchedStreamIds": []
        })
    })
}

/// The stream on this PC, for a hub whose device watches it.
async fn peer_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(_request): Json<EmptyRequest>,
) -> Response {
    if let Err(response) = hub_device(&state, &headers).await {
        return response;
    }
    match state.upstream.session_info() {
        Ok(info) => Json(stream_info(&info)).into_response(),
        Err(error) => server_error(error),
    }
}

/// Sends a hub that listens a notice whenever this PC's games change, until its credential is
/// revoked.
async fn peer_events_socket(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    upgrade: WebSocketUpgrade,
) -> Response {
    if uri.query().is_some() {
        return (StatusCode::BAD_REQUEST, "Unexpected query").into_response();
    }
    // Subscribed before authenticating, so that nothing in between is missed.
    let mut revoked = state.revoked.subscribe();
    let mut changes = state.games_changed.subscribe();
    let device = match hub_device(&state, &headers).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    let Ok(permit) = Arc::clone(&state.listeners).try_acquire_owned() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "Too many connections").into_response();
    };
    upgrade
        .protocols([peer_events::PROTOCOL])
        .max_message_size(1024)
        .max_frame_size(1024)
        .on_upgrade(move |mut socket| async move {
            use axum::extract::ws::Message;
            let _permit = permit;
            let mut ping = tokio::time::interval(peer_events::PING_INTERVAL);
            loop {
                let message = tokio::select! {
                    change = changes.recv() => match change {
                        Ok(()) | Err(broadcast::error::RecvError::Lagged(_)) => {
                            Message::Text(peer_events::GAMES_CHANGED.into())
                        }
                        Err(broadcast::error::RecvError::Closed) => return,
                    },
                    revocation = revoked.recv() => match revocation {
                        Ok(id) if id != device.id => continue,
                        // A missed revocation may have been this hub's.
                        _ => return,
                    },
                    received = socket.recv() => match received {
                        Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                        Some(Ok(_)) => continue,
                    },
                    _ = ping.tick() => Message::Ping(Bytes::new()),
                };
                if socket.send(message).await.is_err() {
                    return;
                }
            }
        })
}

/// The other PC whose stream a device of this hub watches, with the credential sent to it.
fn stream_target(state: &AppState, device: &Device) -> Result<Option<(Peer, String)>, Response> {
    if device.kind != DeviceKind::Device {
        return Ok(None);
    }
    let target = state
        .stream_targets
        .lock()
        .map_err(server_error)?
        .get(&device.id)
        .cloned();
    let Some(target) = target else {
        return Ok(None);
    };
    // A PC removed from the hub leaves its devices watching this PC's stream.
    Ok(paired_peers(state)?
        .into_iter()
        .find(|(peer, _)| peer.id == target))
}

fn set_stream_target(
    state: &AppState,
    device: &Device,
    peer: Option<&Peer>,
) -> Result<(), Response> {
    let mut targets = state.stream_targets.lock().map_err(server_error)?;
    match peer {
        Some(peer) => targets.insert(device.id.clone(), peer.id.clone()),
        None => targets.remove(&device.id),
    };
    Ok(())
}

/// Counts a device as watching a stream on another PC while it lives.
struct RelayedViewer {
    viewers: Arc<Mutex<HashMap<String, usize>>>,
    device_id: String,
}

impl RelayedViewer {
    fn new(state: &AppState, device_id: &str) -> Result<Self, Response> {
        *state
            .relayed_viewers
            .lock()
            .map_err(server_error)?
            .entry(device_id.to_owned())
            .or_default() += 1;
        Ok(Self {
            viewers: Arc::clone(&state.relayed_viewers),
            device_id: device_id.to_owned(),
        })
    }
}

impl Drop for RelayedViewer {
    fn drop(&mut self) {
        let Ok(mut viewers) = self.viewers.lock() else {
            eprintln!("Failed to remove relayed viewer: lock poisoned");
            return;
        };
        if let Some(count) = viewers.get_mut(&self.device_id) {
            *count -= 1;
            if *count == 0 {
                viewers.remove(&self.device_id);
            }
        }
    }
}

fn locked_response() -> Response {
    (
        StatusCode::LOCKED,
        Json(serde_json::json!({ "error": "locked" })),
    )
        .into_response()
}

/// Whether a device may use the remote now: it needs no unlocking, or its unlocked session goes
/// on. Being `active` extends the session, and so does watching a stream.
fn unlocked(
    state: &AppState,
    headers: &HeaderMap,
    device: &Device,
    active: bool,
) -> Result<bool, Response> {
    if device.unlock == UnlockMethod::None {
        return Ok(true);
    }
    let viewing = state
        .upstream
        .device_viewing(&device.id)
        .map_err(server_error)?
        || state
            .relayed_viewers
            .lock()
            .map_err(server_error)?
            .contains_key(&device.id);
    let mut unlocks = state.unlocks.lock().map_err(server_error)?;
    Ok(unlocks.check(
        cookie_value(headers, UNLOCK_COOKIE),
        &device.id,
        active || viewing,
        Instant::now(),
    ))
}

/// Authenticates a device by its credential, whatever its lock.
async fn paired_device(state: &AppState, headers: &HeaderMap) -> Result<Device, Response> {
    let Some(token) = cookie_token(headers) else {
        return Err((StatusCode::UNAUTHORIZED, "Not authenticated").into_response());
    };
    authenticate_device(state, headers, token, DeviceKind::Device)
        .await?
        .ok_or_else(|| (StatusCode::UNAUTHORIZED, "Not authenticated").into_response())
}

/// Authenticates a device that may use the remote now, which counts as use: a device by its
/// cookie, or a hub by its bearer token.
async fn usable_device(state: &AppState, headers: &HeaderMap) -> Result<Device, Response> {
    if headers.contains_key(header::AUTHORIZATION) {
        return hub_device(state, headers).await;
    }
    let device = paired_device(state, headers).await?;
    if !unlocked(state, headers, &device, true)? {
        return Err(locked_response());
    }
    Ok(device)
}

/// Whether a request names the protocol this PC speaks; see `PROTOCOL_VERSION`.
fn same_protocol(headers: &HeaderMap) -> bool {
    let mut values = headers.get_all(PROTOCOL_HEADER).iter();
    let version = values.next().and_then(|value| value.to_str().ok());
    values.next().is_none() && version == Some(PROTOCOL_VERSION.to_string().as_str())
}

/// The response to a hub that speaks another protocol, naming the one this PC speaks so that the
/// hub can tell which PC needs updating.
fn protocol_mismatch() -> Response {
    (
        StatusCode::CONFLICT,
        Json(serde_json::json!({ "error": "protocol_mismatch", "protocol": PROTOCOL_VERSION })),
    )
        .into_response()
}

/// Authenticates a hub by the credential it sends as a bearer token. A hub has no lock: it is a
/// PC that locks its own devices.
async fn hub_device(state: &AppState, headers: &HeaderMap) -> Result<Device, Response> {
    bearer_device(state, headers, DeviceKind::Hub).await
}

/// Authenticates a PC of a kind by the credential it sends as a bearer token.
async fn bearer_device(
    state: &AppState,
    headers: &HeaderMap,
    kind: DeviceKind,
) -> Result<Device, Response> {
    if !same_protocol(headers) {
        return Err(protocol_mismatch());
    }
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let token = values
        .next()
        .filter(|_| values.next().is_none())
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let Some(token) = token else {
        return Err((StatusCode::UNAUTHORIZED, "Not authenticated").into_response());
    };
    authenticate_device(state, headers, token, kind)
        .await?
        .ok_or_else(|| (StatusCode::UNAUTHORIZED, "Not authenticated").into_response())
}

fn unlock_cookie(token: &str) -> Result<HeaderValue, Response> {
    HeaderValue::from_str(&format!(
        "{UNLOCK_COOKIE}={token}; Path=/; Secure; HttpOnly; SameSite=Strict"
    ))
    .map_err(|_| server_error("Invalid unlock cookie"))
}

fn relying_party(state: &AppState) -> RelyingParty<'_> {
    RelyingParty {
        origin: state.origin.origin(),
        id: state.origin.host(),
    }
}

fn decode(value: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(value)
        .ok()
}

fn conflict(error: &str) -> Response {
    (
        StatusCode::CONFLICT,
        Json(serde_json::json!({ "error": error })),
    )
        .into_response()
}

async fn unlock_options(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(_request): Json<EmptyRequest>,
) -> Response {
    let device = match paired_device(&state, &headers).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    if device.unlock != UnlockMethod::Passkey {
        return conflict("not_required");
    }
    let challenge = match state.unlocks.lock() {
        Ok(mut unlocks) => unlocks.challenge(&device.id, Purpose::Unlock, Instant::now()),
        Err(error) => return server_error(error),
    };
    let ids = match state.passkeys.lock() {
        Ok(passkeys) => passkeys.ids(),
        Err(error) => return server_error(error),
    };
    match (challenge, ids) {
        (Ok(challenge), Ok(ids)) => Json(serde_json::json!({
            "challenge": unlock::encode_id(&challenge),
            "rpId": state.origin.host(),
            "credentialIds": ids.iter().map(|id| unlock::encode_id(id)).collect::<Vec<_>>(),
        }))
        .into_response(),
        (Err(error), _) | (_, Err(error)) => server_error(error),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UnlockRequest {
    credential_id: String,
    client_data_json: String,
    authenticator_data: String,
    signature: String,
}

async fn unlock_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<UnlockRequest>,
) -> Response {
    let device = match paired_device(&state, &headers).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    if device.unlock != UnlockMethod::Passkey {
        return conflict("not_required");
    }
    let (Some(id), Some(client_data), Some(auth_data), Some(signature)) = (
        unlock::decode_id(&request.credential_id),
        decode(&request.client_data_json),
        decode(&request.authenticator_data),
        decode(&request.signature),
    ) else {
        return (StatusCode::BAD_REQUEST, "Invalid assertion").into_response();
    };
    let now = Instant::now();
    let challenge = match state.unlocks.lock() {
        Ok(mut unlocks) => webauthn::answered_challenge(&client_data).and_then(|answered| {
            unlocks.take_challenge(&device.id, Purpose::Unlock, &answered, now)
        }),
        Err(error) => return server_error(error),
    };
    let result = (|| -> Result<Result<String, &'static str>, Box<dyn Error>> {
        let Some(challenge) = challenge else {
            return Ok(Err("challenge_expired"));
        };
        let mut passkeys = state.passkeys.lock().map_err(|error| error.to_string())?;
        let Some(key) = passkeys.key(&id)? else {
            return Ok(Err("unknown_passkey"));
        };
        match webauthn::authenticate(
            &relying_party(&state),
            &challenge,
            &key.public_key,
            key.sign_count,
            &client_data,
            &auth_data,
            &signature,
        ) {
            Ok(sign_count) => passkeys.used(&id, sign_count, audit::unix_now())?,
            Err(rejected) => return Ok(Err(rejected.0)),
        }
        drop(passkeys);
        let mut unlocks = state.unlocks.lock().map_err(|error| error.to_string())?;
        Ok(Ok(unlocks.unlock(&device.id, now)?))
    })();
    match result {
        Ok(Ok(token)) => {
            record_request(
                &state,
                &headers,
                Severity::Info,
                "unlocked",
                Some(&device),
                None,
            );
            let cookie = match unlock_cookie(&token) {
                Ok(cookie) => cookie,
                Err(response) => return response,
            };
            let mut response = Json(serde_json::json!({})).into_response();
            response.headers_mut().insert(header::SET_COOKIE, cookie);
            response
        }
        Ok(Err(reason)) => {
            record_request(
                &state,
                &headers,
                Severity::Warning,
                "unlock_failed",
                Some(&device),
                Some(serde_json::json!({ "reason": reason })),
            );
            (StatusCode::FORBIDDEN, "Unlock failed").into_response()
        }
        Err(error) => server_error(error),
    }
}

async fn lock_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(_request): Json<EmptyRequest>,
) -> Response {
    let device = match paired_device(&state, &headers).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    match state.unlocks.lock() {
        Ok(mut unlocks) => unlocks.lock(&device.id),
        Err(error) => return server_error(error),
    }
    if device.unlock == UnlockMethod::Passkey {
        let _ = state.revoked.send(device.id);
    }
    let mut response = Json(serde_json::json!({})).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static(
            "__Host-primula_unlock=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0",
        ),
    );
    response
}

async fn passkey_options(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(_request): Json<EmptyRequest>,
) -> Response {
    let device = match paired_device(&state, &headers).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    let challenge = match state.unlocks.lock() {
        Ok(mut unlocks) => {
            let now = Instant::now();
            if !unlocks.registration_open(now) {
                return conflict("registration_closed");
            }
            unlocks.challenge(&device.id, Purpose::Register, now)
        }
        Err(error) => return server_error(error),
    };
    let ids = match state.passkeys.lock() {
        Ok(passkeys) => passkeys.ids(),
        Err(error) => return server_error(error),
    };
    match (challenge, ids) {
        (Ok(challenge), Ok(ids)) => Json(serde_json::json!({
            "challenge": unlock::encode_id(&challenge),
            "rpId": state.origin.host(),
            "userId": unlock::encode_id(PASSKEY_USER_ID),
            "excludeCredentialIds": ids.iter().map(|id| unlock::encode_id(id)).collect::<Vec<_>>(),
        }))
        .into_response(),
        (Err(error), _) | (_, Err(error)) => server_error(error),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegisterPasskeyRequest {
    client_data_json: String,
    attestation_object: String,
}

async fn register_passkey(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<RegisterPasskeyRequest>,
) -> Response {
    let device = match paired_device(&state, &headers).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    let (Some(client_data), Some(attestation)) = (
        decode(&request.client_data_json),
        decode(&request.attestation_object),
    ) else {
        return (StatusCode::BAD_REQUEST, "Invalid registration").into_response();
    };
    let now = Instant::now();
    let challenge = match state.unlocks.lock() {
        Ok(mut unlocks) => {
            if !unlocks.registration_open(now) {
                return conflict("registration_closed");
            }
            webauthn::answered_challenge(&client_data).and_then(|answered| {
                unlocks.take_challenge(&device.id, Purpose::Register, &answered, now)
            })
        }
        Err(error) => return server_error(error),
    };
    let result = (|| -> Result<Result<String, &'static str>, Box<dyn Error>> {
        let Some(challenge) = challenge else {
            return Ok(Err("challenge_expired"));
        };
        let passkey = match webauthn::register(
            &relying_party(&state),
            &challenge,
            &client_data,
            &attestation,
        ) {
            Ok(passkey) => passkey,
            Err(rejected) => return Ok(Err(rejected.0)),
        };
        let mut passkeys = state.passkeys.lock().map_err(|error| error.to_string())?;
        if passkeys.key(&passkey.id)?.is_some() {
            return Ok(Err("already_registered"));
        }
        passkeys.add(&passkey, &device.name, audit::unix_now())?;
        drop(passkeys);
        let mut unlocks = state.unlocks.lock().map_err(|error| error.to_string())?;
        unlocks.close_registration();
        // Registering verified the user as an unlock would.
        Ok(Ok(unlocks.unlock(&device.id, now)?))
    })();
    match result {
        Ok(Ok(token)) => {
            record_request(
                &state,
                &headers,
                Severity::Info,
                "passkey_registered",
                Some(&device),
                None,
            );
            let cookie = match unlock_cookie(&token) {
                Ok(cookie) => cookie,
                Err(response) => return response,
            };
            let mut response = Json(serde_json::json!({})).into_response();
            response.headers_mut().insert(header::SET_COOKIE, cookie);
            response
        }
        Ok(Err(reason)) => {
            record_request(
                &state,
                &headers,
                Severity::Warning,
                "passkey_registration_failed",
                Some(&device),
                Some(serde_json::json!({ "reason": reason })),
            );
            (StatusCode::FORBIDDEN, "Registration failed").into_response()
        }
        Err(error) => server_error(error),
    }
}

/// Authenticates a device that may manage this PC's games now.
async fn game_client(state: &AppState, headers: &HeaderMap) -> Result<Device, Response> {
    if !state.client_requests_enabled && state.own_games {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "Game management unavailable",
        )
            .into_response());
    }
    usable_device(state, headers).await
}

/// The game an action is for, when it names one.
fn action_game_id(action: &ClientAction) -> Option<&str> {
    match action {
        ClientAction::Thumbnail { game_id, .. }
        | ClientAction::GameDetails { game_id, .. }
        | ClientAction::GameIcon { game_id }
        | ClientAction::ScreenshotList { game_id }
        | ClientAction::ScreenshotImage { game_id, .. }
        | ClientAction::ScreenshotFile { game_id, .. }
        | ClientAction::Launch { game_id }
        | ClientAction::TerminateGame { game_id }
        | ClientAction::PrepareStream { game_id, .. }
        | ClientAction::StartStream { game_id, .. } => Some(game_id),
        _ => None,
    }
}

/// A device's request for a client action as it came, which a hub passes on to the PC that the
/// action is for.
struct ClientRequest {
    path: String,
    body: Value,
}

async fn client_request(
    state: AppState,
    headers: HeaderMap,
    request: ClientRequest,
    action: ClientAction,
) -> Response {
    let device = match game_client(&state, &headers).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    let peer_game = action_game_id(&action).and_then(hub::split_peer_game_id);
    if device.kind == DeviceKind::Hub {
        // A hub's requests are for this PC's own games: they are not passed on again.
        if peer_game.is_some() {
            return conflict("peer_game");
        }
        return submit_client_request(state, headers, device, action).await;
    }
    // An action for a game goes to the PC it is on; one for the stream, to the PC streaming.
    let target = match peer_game {
        Some((peer_id, game_id)) => {
            let peers = match paired_peers(&state) {
                Ok(peers) => peers,
                Err(response) => return response,
            };
            let Some(peer) = peers.into_iter().find(|(peer, _)| peer.id == peer_id) else {
                return conflict("peer_not_found");
            };
            Some((peer, Some(game_id.to_owned())))
        }
        None if action_game_id(&action).is_some() => None,
        None => match stream_target(&state, &device) {
            Ok(target) => target.map(|peer| (peer, None)),
            Err(response) => return response,
        },
    };
    let preparing = matches!(action, ClientAction::PrepareStream { .. });
    let Some(((peer, token), game_id)) = target else {
        let result = client_value(&state, &headers, &device, action).await;
        if preparing
            && result.is_ok()
            && let Err(response) = set_stream_target(&state, &device, None)
        {
            return response;
        }
        return match result {
            Ok(result) => Json(result).into_response(),
            Err(response) => response,
        };
    };
    let ClientRequest { path, mut body } = request;
    if let (Some(game_id), Some(body)) = (game_id, body.as_object_mut()) {
        body.insert("gameId".to_owned(), game_id.into());
    }
    let result = state.peer_client.request(&peer, &token, &path, body).await;
    record_peer_request(&state, &headers, &device, &action, &peer, &result);
    // Primula shows the other PCs' games too, with whether they run and stream.
    // It tells Primula at once, also when the other PC is too old to send notices of its own.
    if result.is_ok() && audited(&action) && reports_peer_games(&state) {
        report_peer_games_changed();
    }
    match result {
        Ok(result) => {
            if preparing && let Err(response) = set_stream_target(&state, &device, Some(&peer)) {
                return response;
            }
            Json(hub::peer_result(result, &peer)).into_response()
        }
        Err(error) => peer_failure(&error),
    }
}

/// Records an action passed on to another PC, as `client_value` does this PC's.
fn record_peer_request(
    state: &AppState,
    headers: &HeaderMap,
    device: &Device,
    action: &ClientAction,
    peer: &Peer,
    result: &Result<Value, PeerError>,
) {
    if !audited(action) {
        return;
    }
    let Ok(mut detail) = serde_json::to_value(action) else {
        return;
    };
    let outcome = match result {
        Ok(_) => "ok",
        Err(error) => error.code(),
    };
    // The client retries until the game's window appears, which is not worth recording.
    if matches!(action, ClientAction::StartStream { .. }) && outcome == "window_not_found" {
        return;
    }
    detail["result"] = outcome.into();
    detail["pc"] = peer.name.clone().into();
    if detail.get("game_id").is_none()
        && let Some(game_id) = result.as_ref().ok().and_then(|result| result.get("gameId"))
        && let Some(game_id) = game_id.as_str()
    {
        detail["game_id"] = hub::peer_game_id(&peer.id, game_id).into();
    }
    record_request(
        state,
        headers,
        Severity::Info,
        "operation",
        Some(device),
        Some(detail),
    );
}

/// The response to a device whose action another PC did not do. It is never 401, which would
/// tell the device that it is not paired with this hub.
fn peer_failure(error: &PeerError) -> Response {
    match error {
        PeerError::TimedOut => (
            StatusCode::GATEWAY_TIMEOUT,
            "Request timed out; result may be unknown",
        )
            .into_response(),
        error => conflict(error.code()),
    }
}

/// The PCs whose games this PC shows, with the credentials it sends them.
fn paired_peers(state: &AppState) -> Result<Vec<(Peer, String)>, Response> {
    state
        .peers
        .lock()
        .map_err(server_error)?
        .list()
        .map_err(server_error)
}

/// A page of the game list: this PC's games first, then each other PC's in turn.
async fn games(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<GameListRequest>,
) -> Response {
    let device = match game_client(&state, &headers).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    // A hub lists its own PCs: this PC's games are all it gets.
    let peers = match device.kind {
        DeviceKind::Device => match paired_peers(&state) {
            Ok(peers) => peers,
            Err(response) => return response,
        },
        DeviceKind::Hub | DeviceKind::Admin => Vec::new(),
    };
    let target = match stream_target(&state, &device) {
        Ok(target) => target.map(|(peer, _)| peer.id),
        Err(response) => return response,
    };
    let Some(source) = request.source else {
        let action = ClientAction::Games {
            offset: request.offset,
        };
        let mut page = match client_value(&state, &headers, &device, action).await {
            Ok(page) => page,
            Err(response) => return response,
        };
        // The page of the other PC that the device watches names the game it streams.
        if target.is_some()
            && let Some(page) = page.as_object_mut()
        {
            page.insert("streamGameId".to_owned(), Value::Null);
        }
        // Without other PCs there is nothing to tell this PC's games apart from.
        if !peers.is_empty() {
            match peers::host_label(state.origin.origin()) {
                Ok(name) => hub::name_own_games(&mut page, &name),
                Err(error) => return server_error(error),
            }
        }
        hub::continue_with(&mut page, peers.first().map(|(peer, _)| peer));
        return Json(page).into_response();
    };
    // A PC removed while the list loads has no games to add.
    let Some(index) = peers.iter().position(|(peer, _)| peer.id == source) else {
        return Json(serde_json::json!({ "games": [], "more": false, "streamGameId": null }))
            .into_response();
    };
    let (peer, token) = &peers[index];
    let body = serde_json::json!({ "offset": request.offset });
    let mut page = match state
        .peer_client
        .request(peer, token, "/api/games", body)
        .await
        .and_then(|page| hub::peer_page(page, peer, target.as_ref() == Some(&peer.id)))
    {
        Ok(page) => page,
        Err(error) => hub::failed_page(peer, error),
    };
    hub::continue_with(&mut page, peers.get(index + 1).map(|(peer, _)| peer));
    Json(page).into_response()
}

/// Which games are running, on this PC and on the other PCs that answer in time.
async fn game_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(_request): Json<EmptyRequest>,
) -> Response {
    let device = match game_client(&state, &headers).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    let peers = match device.kind {
        DeviceKind::Device => match paired_peers(&state) {
            Ok(peers) => peers,
            Err(response) => return response,
        },
        DeviceKind::Hub | DeviceKind::Admin => Vec::new(),
    };
    let target = match stream_target(&state, &device) {
        Ok(target) => target.map(|(peer, _)| peer.id),
        Err(response) => return response,
    };
    let checks = peers
        .iter()
        .map(|(peer, token)| state.peer_client.status(peer, token));
    let (local, others) = tokio::join!(
        client_value(&state, &headers, &device, ClientAction::GameStatus {}),
        futures_util::future::join_all(checks),
    );
    let mut status = match local {
        Ok(status) => status,
        Err(response) => return response,
    };
    if target.is_some() {
        status["streamGameId"] = Value::Null;
    }
    // A PC that does not answer leaves its games as they were listed.
    for ((peer, _), other) in peers.iter().zip(others) {
        if let Ok(other) = other {
            hub::add_peer_status(&mut status, peer, &other);
            if target.as_ref() == Some(&peer.id) {
                status["streamGameId"] = hub::peer_stream_game_id(peer, &other);
            }
        }
    }
    Json(status).into_response()
}

/// Passes an authenticated device's action to Primula and returns its result.
async fn submit_client_request(
    state: AppState,
    headers: HeaderMap,
    device: Device,
    action: ClientAction,
) -> Response {
    match client_value(&state, &headers, &device, action).await {
        Ok(result) => Json(result).into_response(),
        Err(response) => response,
    }
}

/// Passes an authenticated device's action to Primula, and returns its result or the response
/// that reports its failure.
async fn client_value(
    state: &AppState,
    headers: &HeaderMap,
    device: &Device,
    action: ClientAction,
) -> Result<serde_json::Value, Response> {
    // The client retries until the game's window appears, which is not worth recording.
    let starting_stream = matches!(action, ClientAction::StartStream { .. });
    let audited_action = audited(&action)
        .then(|| serde_json::to_value(&action).ok())
        .flatten();
    if matches!(
        action,
        ClientAction::GameVolume {}
            | ClientAction::SetGameVolume { .. }
            | ClientAction::ResetCaptureVolume {}
            | ClientAction::SetGameIsolation { .. }
            | ClientAction::TakeScreenshot {}
    ) {
        match state.upstream.device_viewing(&device.id) {
            Ok(true) => {}
            Ok(false) => {
                return Err((
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({ "error": "not_viewing" })),
                )
                    .into_response());
            }
            Err(error) => return Err(server_error(error)),
        }
    }
    if !state.own_games {
        return hub::no_games_result(&action).map_err(conflict);
    }
    let record = |result: &str, response: Option<&serde_json::Value>| {
        if let Some(mut detail) = audited_action.clone() {
            detail["result"] = result.into();
            // Exiting a game names only its target, so Primula reports which game it was.
            if detail.get("game_id").is_none()
                && let Some(game_id) = response.and_then(|response| response.get("gameId"))
            {
                detail["game_id"] = game_id.clone();
            }
            record_request(
                state,
                headers,
                Severity::Info,
                "operation",
                Some(device),
                Some(detail),
            );
        }
    };
    let (_guard, response) = match state.client_requests.submit(device.id.clone(), action) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("Failed to submit client request: {error}");
            record("unavailable", None);
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "Game management unavailable",
            )
                .into_response());
        }
    };
    match tokio::time::timeout(Duration::from_secs(8), response).await {
        Ok(Ok(Ok(result))) => {
            record("ok", Some(&result));
            Ok(result)
        }
        Ok(Ok(Err(error))) => {
            if !(starting_stream && error == "window_not_found") {
                record(&error, None);
            }
            Err((
                StatusCode::CONFLICT,
                Json(serde_json::json!({ "error": error })),
            )
                .into_response())
        }
        Ok(Err(_)) => {
            record("unavailable", None);
            Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "Game management unavailable",
            )
                .into_response())
        }
        Err(_) => {
            record("timeout", None);
            Err((
                StatusCode::GATEWAY_TIMEOUT,
                "Request timed out; result may be unknown",
            )
                .into_response())
        }
    }
}

/// A POST route that forwards its request body to Primula as the client action it maps to.
fn client_route<R>(action: fn(R) -> ClientAction) -> MethodRouter<AppState>
where
    R: DeserializeOwned + Send + 'static,
{
    post(
        move |State(state): State<AppState>,
              headers: HeaderMap,
              uri: Uri,
              Json(body): Json<Value>| async move {
            let request = match R::deserialize(&body) {
                Ok(request) => request,
                Err(error) => {
                    return (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        format!(
                            "Failed to deserialize the JSON body into the target type: {error}"
                        ),
                    )
                        .into_response();
                }
            };
            let request_as_sent = ClientRequest {
                path: uri.path().to_owned(),
                body,
            };
            client_request(state, headers, request_as_sent, action(request)).await
        },
    )
}

async fn signalling_socket(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    upgrade: WebSocketUpgrade,
) -> Response {
    if uri.query().is_some() {
        return (StatusCode::BAD_REQUEST, "Unexpected query").into_response();
    }
    // Subscribed before authenticating, so that a revocation in between is not missed.
    let revoked = state.revoked.subscribe();
    let device = match usable_device(&state, &headers).await {
        Ok(device) => device,
        Err(response) => return response,
    };
    let Ok(permit) = Arc::clone(&state.sockets).try_acquire_owned() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "Too many connections").into_response();
    };
    match stream_target(&state, &device) {
        Ok(Some((peer, token))) => {
            let server = match state.peer_client.connect_signalling(&peer, &token).await {
                Ok(server) => server,
                Err(error) => {
                    eprintln!("Signalling of another PC unavailable: {error}");
                    return (StatusCode::SERVICE_UNAVAILABLE, "Signalling unavailable")
                        .into_response();
                }
            };
            let viewer = match RelayedViewer::new(&state, &device.id) {
                Ok(viewer) => viewer,
                Err(response) => return response,
            };
            let lifetime = state.lifetime;
            return upgrade
                .protocols(["primula-v1"])
                .max_message_size(65_536)
                .max_frame_size(65_536)
                .on_upgrade(move |socket| async move {
                    let _permit = permit;
                    let _viewer = viewer;
                    let relay = signalling_proxy::relay_to_peer(socket, server, revoked, device.id);
                    match lifetime {
                        Lifetime::Diagnostic => {
                            if tokio::time::timeout(Duration::from_secs(60), relay)
                                .await
                                .is_err()
                            {
                                eprintln!("Signalling connection expired");
                            }
                        }
                        Lifetime::Managed => relay.await,
                    }
                });
        }
        Ok(None) => {}
        Err(response) => return response,
    }
    let device_id = device.id;
    let subscription = match state.upstream.subscribe_viewer(&device_id) {
        Ok(Some(upstream)) => upstream,
        Ok(None) => {
            return (StatusCode::SERVICE_UNAVAILABLE, "Signalling unavailable").into_response();
        }
        Err(error) => return server_error(error),
    };
    let lifetime = state.lifetime;
    let recent = Arc::clone(&state.recent);
    let primula_protocol = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|protocol| protocol.trim() == "primula-v1")
        });
    upgrade
        .protocols(["primula-v1"])
        .max_message_size(65_536)
        .max_frame_size(65_536)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            let relay = signalling_proxy::relay(
                socket,
                subscription,
                revoked,
                device_id.clone(),
                primula_protocol,
            );
            match lifetime {
                Lifetime::Diagnostic => {
                    if tokio::time::timeout(Duration::from_secs(60), relay)
                        .await
                        .is_err()
                    {
                        eprintln!("Signalling connection expired");
                    }
                }
                Lifetime::Managed => relay.await,
            }
            // A long stream should not count as being away when the device reconnects.
            recent.seen(&device_id, audit::unix_now());
        })
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ParentCommand {
    Begin {
        /// What the PIN pairs: a device, unless a hub is named.
        #[serde(default)]
        kind: DeviceKind,
    },
    List {},
    Revoke {
        id: String,
    },
    SetUnlock {
        id: String,
        method: UnlockMethod,
    },
    SetBackgroundLock {
        id: String,
        seconds: u32,
    },
    AcceptPasskey {},
    ListPasskeys {},
    DeletePasskey {
        id: String,
    },
    /// Pairs with another PC, with a hub PIN issued there, to show its games among this PC's.
    AddPeer {
        origin: String,
        pin: String,
    },
    /// Lists the paired PCs, checking whether each answers now.
    ListPeers {},
    /// Issues a ticket with which the window of the remote that Primula opens pairs.
    IssueTicket {},
    /// Tells the hubs that listen that this PC's games changed: one started or exited.
    GamesChanged {},
    /// A page of another PC's games, for Primula to show among this PC's own: of the first PC
    /// unless one is named. The page that ends a PC's games names the next PC.
    PeerGames {
        #[serde(default)]
        peer_id: Option<String>,
        offset: u32,
    },
    /// The thumbnail of a game on another PC.
    PeerThumbnail {
        peer_id: String,
        game_id: String,
        version: Option<String>,
    },
    /// The details of a game on another PC, with its playtime on a day.
    PeerGameDetails {
        peer_id: String,
        game_id: String,
        date: Option<String>,
    },
    /// The icon of a game on another PC, for a shortcut to it.
    PeerGameIcon {
        peer_id: String,
        game_id: String,
    },
    RemovePeer {
        id: String,
    },
    /// A page of the audit log, for a PC that manages a relay; Primula reads its own log itself.
    ListEvents {
        #[serde(default)]
        warnings_only: bool,
        before_id: Option<i64>,
    },
    /// When each device last connected; see `ListEvents`.
    LastConnected {},
    /// The version of the relay that is running, which Primula shows on the PC that manages it.
    Version {},
    StartStream {
        hwnd: usize,
        pid: u32,
        owner_device_id: Option<String>,
        /// Absent when the stream is started from the PC.
        #[serde(default)]
        quality: StreamQuality,
        /// Ends the stream after this long without input from a device; 0 never does.
        #[serde(default)]
        idle_stop_minutes: u32,
    },
    StartSynthetic {},
    StopStream {},
    StopStreamForSwitch {
        device_id: String,
        confirmation: Option<String>,
    },
    StreamStatus {},
    Foreground {
        hwnd: usize,
        pid: u32,
    },
    ClientClaim {
        id: u64,
    },
    ClientComplete {
        id: u64,
        ok: bool,
        data: Option<serde_json::Value>,
        error: Option<String>,
    },
}

/// A parent command that the program running the server carries out, such as streaming.
pub struct HostRequest {
    pub command: ParentCommand,
    pub reply: mpsc::Sender<Result<serde_json::Value, String>>,
}

fn read_parent(
    state: AppState,
    runtime: tokio::runtime::Handle,
    events: mpsc::Sender<Result<(), String>>,
    host_commands: Option<mpsc::Sender<HostRequest>>,
) {
    let result = answer_commands(
        &state,
        &runtime,
        host_commands.as_ref(),
        io::stdin().lock(),
        |response| {
            let mut output = io::stdout().lock();
            serde_json::to_writer(&mut output, response)?;
            output.write_all(b"\n")?;
            output.flush()
        },
    )
    .map_err(|error| error.to_string());
    let _ = events.send(result);
}

/// Answers commands, one JSON line each, until the input ends: from Primula, or on a relay, from
/// its command line.
fn answer_commands(
    state: &AppState,
    runtime: &tokio::runtime::Handle,
    host_commands: Option<&mpsc::Sender<HostRequest>>,
    mut input: impl BufRead,
    mut write: impl FnMut(&serde_json::Value) -> io::Result<()>,
) -> Result<(), Box<dyn Error>> {
    loop {
        let mut line = Vec::new();
        let read = (&mut input)
            .take(MAX_PARENT_COMMAND + 1)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(());
        }
        if read as u64 > MAX_PARENT_COMMAND {
            return Err("Parent command exceeds size limit".into());
        }
        let result = serde_json::from_slice::<ParentCommand>(&line)
            .map_err(|error| -> Box<dyn Error> { error.into() })
            .and_then(|command| run_command(state, runtime, host_commands, command));
        let response = match result {
            Ok(data) => serde_json::json!({ "ok": true, "data": data }),
            Err(error) => serde_json::json!({ "ok": false, "error": error.to_string() }),
        };
        write(&response)?;
    }
}

fn run_command(
    state: &AppState,
    runtime: &tokio::runtime::Handle,
    host_commands: Option<&mpsc::Sender<HostRequest>>,
    command: ParentCommand,
) -> Result<serde_json::Value, Box<dyn Error>> {
    match command {
        ParentCommand::Begin { kind } => {
            // Only a relay is managed from another PC.
            if kind == DeviceKind::Admin && !state.relay {
                return Err("Admin PINs are only for relays".into());
            }
            let mut pairing = state.pairing.lock().map_err(|_| "Pairing lock poisoned")?;
            let pin = pairing.begin(Instant::now(), kind)?;
            state.audit.record_now(Event {
                detail: (kind != DeviceKind::Device).then(|| serde_json::json!({ "kind": kind })),
                ..pc_event("pin_issued", None)
            });
            Ok(serde_json::json!({
                "pin": pin,
                "expires_in_seconds": PIN_LIFETIME.as_secs(),
            }))
        }
        ParentCommand::List {} => {
            let pairing = state.pairing.lock().map_err(|_| "Pairing lock poisoned")?;
            Ok(serde_json::json!({ "devices": pairing.list()? }))
        }
        ParentCommand::IssueTicket {} => {
            let mut pairing = state.pairing.lock().map_err(|_| "Pairing lock poisoned")?;
            let ticket = pairing.issue_ticket(Instant::now())?;
            Ok(serde_json::json!({ "ticket": ticket }))
        }
        ParentCommand::GamesChanged {} => {
            // No hub may listen.
            let _ = state.games_changed.send(());
            Ok(serde_json::json!({}))
        }
        ParentCommand::Revoke { id } => {
            let mut pairing = state.pairing.lock().map_err(|_| "Pairing lock poisoned")?;
            let device = pairing.list()?.into_iter().find(|device| device.id == id);
            if !pairing.revoke(&id)? {
                return Err("Device not found".into());
            }
            state.audit.record_now(pc_event("revoked", device.as_ref()));
            state
                .unlocks
                .lock()
                .map_err(|_| "Unlock lock poisoned")?
                .lock(&id);
            let _ = state.revoked.send(id);
            Ok(serde_json::json!({}))
        }
        ParentCommand::SetUnlock { id, method } => {
            let mut pairing = state.pairing.lock().map_err(|_| "Pairing lock poisoned")?;
            if !pairing.set_unlock(&id, method)? {
                return Err("Device not found".into());
            }
            let device = pairing.list()?.into_iter().find(|device| device.id == id);
            drop(pairing);
            state.audit.record_now(Event {
                detail: Some(serde_json::json!({ "method": method })),
                ..pc_event("unlock_changed", device.as_ref())
            });
            state
                .unlocks
                .lock()
                .map_err(|_| "Unlock lock poisoned")?
                .lock(&id);
            // A device that now has to unlock stops using the remote until it does.
            if method == UnlockMethod::Passkey {
                let _ = state.revoked.send(id);
            }
            Ok(serde_json::json!({}))
        }
        ParentCommand::SetBackgroundLock { id, seconds } => {
            let mut pairing = state.pairing.lock().map_err(|_| "Pairing lock poisoned")?;
            if !pairing.set_background_lock(&id, seconds)? {
                return Err("Device not found".into());
            }
            let device = pairing.list()?.into_iter().find(|device| device.id == id);
            drop(pairing);
            // The app reads the new time from its next session check; it stays unlocked.
            state.audit.record_now(Event {
                detail: Some(serde_json::json!({ "seconds": seconds })),
                ..pc_event("background_lock_changed", device.as_ref())
            });
            Ok(serde_json::json!({}))
        }
        ParentCommand::AcceptPasskey {} => {
            state
                .unlocks
                .lock()
                .map_err(|_| "Unlock lock poisoned")?
                .open_registration(Instant::now());
            state
                .audit
                .record_now(pc_event("passkey_registration_opened", None));
            Ok(serde_json::json!({
                "expires_in_seconds": unlock::REGISTRATION_LIFETIME.as_secs(),
            }))
        }
        ParentCommand::ListPasskeys {} => {
            let passkeys = state.passkeys.lock().map_err(|_| "Passkey lock poisoned")?;
            Ok(serde_json::json!({ "passkeys": passkeys.list()? }))
        }
        ParentCommand::DeletePasskey { id } => {
            let mut passkeys = state.passkeys.lock().map_err(|_| "Passkey lock poisoned")?;
            if !passkeys.delete(&id)? {
                return Err("Passkey not found".into());
            }
            state.audit.record_now(pc_event("passkey_deleted", None));
            Ok(serde_json::json!({}))
        }
        ParentCommand::AddPeer { origin, pin } => {
            let origin = TailscaleOrigin::parse(&origin)
                .map_err(|_| "peer_invalid_origin")?
                .origin()
                .to_owned();
            if origin == state.origin.origin() {
                return Err("peer_is_self".into());
            }
            let name = peers::host_label(state.origin.origin())?;
            let token = runtime
                .block_on(state.peer_client.pair(&origin, &pin, &name))
                .map_err(|error| error.code().to_owned())?;
            let peer = state
                .peers
                .lock()
                .map_err(|_| "Peer lock poisoned")?
                .save(&origin, &token)?;
            state.audit.record_now(Event {
                device_name: Some(&peer.name),
                detail: Some(serde_json::json!({ "origin": peer.origin })),
                ..pc_event("peer_added", None)
            });
            state.peers_changed.notify_one();
            Ok(serde_json::json!({ "peer": peer }))
        }
        ParentCommand::ListPeers {} => {
            let peers = state
                .peers
                .lock()
                .map_err(|_| "Peer lock poisoned")?
                .list()?;
            let checks = peers
                .iter()
                .map(|(peer, token)| state.peer_client.check(peer, token));
            let results = runtime.block_on(futures_util::future::join_all(checks));
            let peers: Vec<_> = peers
                .into_iter()
                .zip(results)
                .map(|((peer, _), result)| {
                    serde_json::json!({
                        "id": peer.id,
                        "name": peer.name,
                        "origin": peer.origin,
                        "status": result.as_ref().err().map_or("ok", PeerError::code),
                    })
                })
                .collect();
            Ok(serde_json::json!({ "peers": peers }))
        }
        ParentCommand::PeerGames { peer_id, offset } => {
            let peers = state
                .peers
                .lock()
                .map_err(|_| "Peer lock poisoned")?
                .list()?;
            // A PC removed while the list loads has no games to add.
            let index = match &peer_id {
                Some(id) => peers.iter().position(|(peer, _)| peer.id == *id),
                None => Some(0),
            };
            let Some((peer, token)) = index.and_then(|index| peers.get(index)) else {
                return Ok(serde_json::json!({ "games": [], "more": false }));
            };
            let body = serde_json::json!({ "offset": offset });
            let page = runtime.block_on(state.peer_client.request(peer, token, "/api/games", body));
            let mut page = match page.and_then(|page| hub::primula_page(page, peer)) {
                Ok(page) => page,
                Err(error) => hub::primula_failed_page(peer, error),
            };
            let next = index.and_then(|index| peers.get(index + 1));
            hub::continue_with(&mut page, next.map(|(peer, _)| peer));
            Ok(page)
        }
        ParentCommand::PeerThumbnail {
            peer_id,
            game_id,
            version,
        } => {
            let peers = state
                .peers
                .lock()
                .map_err(|_| "Peer lock poisoned")?
                .list()?;
            let (peer, token) = peers
                .iter()
                .find(|(peer, _)| peer.id == peer_id)
                .ok_or("not_found")?;
            // Left out when there is none, since a PC from before versions refuses the field.
            let mut body = serde_json::json!({ "gameId": game_id });
            if let Some(version) = version {
                body["version"] = version.into();
            }
            Ok(runtime.block_on(state.peer_client.request(
                peer,
                token,
                "/api/games/thumbnail",
                body,
            ))?)
        }
        ParentCommand::PeerGameDetails {
            peer_id,
            game_id,
            date,
        } => {
            let peers = state
                .peers
                .lock()
                .map_err(|_| "Peer lock poisoned")?
                .list()?;
            let (peer, token) = peers
                .iter()
                .find(|(peer, _)| peer.id == peer_id)
                .ok_or("not_found")?;
            Ok(runtime.block_on(state.peer_client.request(
                peer,
                token,
                "/api/games/details",
                serde_json::json!({ "gameId": game_id, "date": date }),
            ))?)
        }
        ParentCommand::PeerGameIcon { peer_id, game_id } => {
            let peers = state
                .peers
                .lock()
                .map_err(|_| "Peer lock poisoned")?
                .list()?;
            let (peer, token) = peers
                .iter()
                .find(|(peer, _)| peer.id == peer_id)
                .ok_or("not_found")?;
            Ok(runtime.block_on(state.peer_client.request(
                peer,
                token,
                "/api/games/icon",
                serde_json::json!({ "gameId": game_id }),
            ))?)
        }
        ParentCommand::RemovePeer { id } => {
            let peers = state.peers.lock().map_err(|_| "Peer lock poisoned")?;
            let peer = peers.list()?.into_iter().find(|(peer, _)| peer.id == id);
            if !peers.remove(&id)? {
                return Err("Peer not found".into());
            }
            drop(peers);
            state.audit.record_now(Event {
                device_name: peer.as_ref().map(|(peer, _)| peer.name.as_str()),
                ..pc_event("peer_removed", None)
            });
            state.peers_changed.notify_one();
            Ok(serde_json::json!({}))
        }
        ParentCommand::ListEvents {
            warnings_only,
            before_id,
        } => state.audit.events(warnings_only, before_id),
        ParentCommand::LastConnected {} => state.audit.last_connected(),
        ParentCommand::Version {} => {
            Ok(serde_json::json!({ "version": env!("CARGO_PKG_VERSION") }))
        }
        ParentCommand::ClientClaim { id } => {
            let device_id = state.client_requests.claim(id, |device_id| {
                let pairing = state.pairing.lock().map_err(|error| error.to_string())?;
                pairing
                    .list()
                    .map(|devices| devices.iter().any(|device| device.id == device_id))
                    .map_err(|error| error.to_string())
            })?;
            Ok(serde_json::json!({ "device_id": device_id }))
        }
        ParentCommand::ClientComplete {
            id,
            ok,
            data,
            error,
        } => {
            let result = match (ok, data, error) {
                (true, Some(data), None) => Ok(data),
                (false, None, Some(error)) if !error.is_empty() => Err(error),
                _ => return Err("Invalid client response".into()),
            };
            state.client_requests.complete(id, result)?;
            Ok(serde_json::json!({}))
        }
        command @ (ParentCommand::StartStream { .. }
        | ParentCommand::StartSynthetic {}
        | ParentCommand::StopStream {}
        | ParentCommand::StopStreamForSwitch { .. }
        | ParentCommand::StreamStatus {}
        | ParentCommand::Foreground { .. }) => {
            let sender = host_commands
                .as_ref()
                .ok_or("Stream management is unavailable")?;
            let (reply, response) = mpsc::channel();
            sender
                .send(HostRequest { command, reply })
                .map_err(|_| "Stream manager stopped")?;
            response
                .recv()
                .map_err(|_| "Stream manager stopped")?
                .map_err(Into::into)
        }
    }
}

/// Writes the control file so that only the relay's owner can read it.
fn write_relay_control(path: &Path, control: &RelayControl) -> Result<(), Box<dyn Error>> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    serde_json::to_writer(&mut file, control)?;
    Ok(())
}

/// Answers the relay's command line, one connection at a time: the first line of each must be
/// the token from the control file.
fn control_relay(
    state: &AppState,
    runtime: &tokio::runtime::Handle,
    listener: &TcpListener,
    token: &str,
) -> Box<dyn Error> {
    loop {
        let (stream, _) = match listener.accept() {
            Ok(connection) => connection,
            Err(error) => return format!("Relay control listener failed: {error}").into(),
        };
        let result = (|| -> Result<(), Box<dyn Error>> {
            stream.set_read_timeout(Some(Duration::from_secs(30)))?;
            let mut input = io::BufReader::new(stream.try_clone()?);
            let mut line = Vec::new();
            (&mut input).take(256).read_until(b'\n', &mut line)?;
            let sent = line.strip_suffix(b"\n").unwrap_or(&line);
            if !bool::from(sent.ct_eq(token.as_bytes())) {
                return Err("Invalid relay control token".into());
            }
            let mut output = &stream;
            answer_commands(state, runtime, None, input, |response| {
                serde_json::to_writer(&mut output, response)?;
                output.write_all(b"\n")?;
                output.flush()
            })
        })();
        if let Err(error) = result {
            eprintln!("Relay command failed: {error}");
        }
    }
}

fn pc_event<'a>(kind: &'static str, device: Option<&'a Device>) -> Event<'a> {
    Event {
        severity: Severity::Info,
        kind,
        device_id: device.map(|device| device.id.as_str()),
        device_name: device.map(|device| device.name.as_str()),
        source: audit::PC_SOURCE,
        detail: None,
    }
}

fn emit_device_connected(name: &str) -> io::Result<()> {
    let mut output = io::stdout().lock();
    serde_json::to_writer(
        &mut output,
        &serde_json::json!({ "event": "device_connected", "name": name }),
    )?;
    output.write_all(b"\n")?;
    output.flush()
}

/// Whether there is Primula to tell when other PCs' games change: not on a relay.
fn reports_peer_games(state: &AppState) -> bool {
    matches!(state.lifetime, Lifetime::Managed) && !state.relay
}

/// Tells Primula that other PCs' games changed, so that it reads them again.
fn report_peer_games_changed() {
    let mut output = io::stdout().lock();
    let result = serde_json::to_writer(
        &mut output,
        &serde_json::json!({ "event": "peer_games_changed" }),
    )
    .map_err(io::Error::from)
    .and_then(|()| output.write_all(b"\n"))
    .and_then(|()| output.flush());
    if let Err(error) = result {
        eprintln!("Failed to report a change of other PCs' games: {error}");
    }
}

pub struct AuthServer {
    runtime: Option<Runtime>,
    events: mpsc::Receiver<Result<(), String>>,
    pub upstream: Arc<UpstreamRegistry>,
    pub audit: Arc<AuditLog>,
    games_changed: broadcast::Sender<()>,
}

/// Where the server takes its commands from.
enum Commands {
    /// From Primula on standard input; the stream commands are passed on to the sender.
    Parent(Option<mpsc::Sender<HostRequest>>),
    /// From Primula, as `Parent`, on a PC that is only a hub: its own games are left out.
    Hub(mpsc::Sender<HostRequest>),
    /// On a relay, from its command line, which reads how to reach the server from this file.
    Relay(PathBuf),
}

/// How a relay's command line reaches the running relay: a loopback port, and a token that only
/// those who can read the file know.
#[derive(Serialize, Deserialize)]
pub struct RelayControl {
    pub port: u16,
    pub token: String,
}

impl AuthServer {
    pub fn start(
        origin: &str,
        path: &Path,
        port: u16,
        upstream: Option<Upstream>,
        assets: Option<&Path>,
        lifetime: Lifetime,
        host_commands: Option<mpsc::Sender<HostRequest>>,
    ) -> Result<Self, Box<dyn Error>> {
        Self::start_with(
            origin,
            path,
            port,
            upstream,
            assets,
            lifetime,
            Commands::Parent(host_commands),
        )
    }

    /// Starts the server for a PC that is only a hub: devices get other PCs' games, not its own.
    pub fn start_hub(
        origin: &str,
        path: &Path,
        port: u16,
        assets: &Path,
        host_commands: mpsc::Sender<HostRequest>,
    ) -> Result<Self, Box<dyn Error>> {
        Self::start_with(
            origin,
            path,
            port,
            None,
            Some(assets),
            Lifetime::Managed,
            Commands::Hub(host_commands),
        )
    }

    /// Starts a relay: the server without Primula, which has no games of its own and takes its
    /// commands from its command line through `control`, a file that only its owner can read.
    pub fn start_relay(
        origin: &str,
        path: &Path,
        port: u16,
        assets: &Path,
        control: &Path,
    ) -> Result<Self, Box<dyn Error>> {
        Self::start_with(
            origin,
            path,
            port,
            None,
            Some(assets),
            Lifetime::Managed,
            Commands::Relay(control.to_owned()),
        )
    }

    fn start_with(
        origin: &str,
        path: &Path,
        port: u16,
        upstream: Option<Upstream>,
        assets: Option<&Path>,
        lifetime: Lifetime,
        commands: Commands,
    ) -> Result<Self, Box<dyn Error>> {
        let mut state = AppState::new(
            Pairing::new(Connection::open(path)?)?,
            Passkeys::new(Connection::open(path)?)?,
            AuditLog::new(Connection::open(path)?)?,
            Peers::new(Connection::open(path)?)?,
            origin,
        )?;
        state.assets = assets.map(StaticAssets::load).transpose()?.map(Arc::new);
        state.lifetime = lifetime;
        state.client_requests_enabled =
            matches!(lifetime, Lifetime::Managed) && matches!(commands, Commands::Parent(Some(_)));
        state.relay = matches!(commands, Commands::Relay(_));
        state.own_games = matches!(commands, Commands::Parent(_));
        // Only loopback, so devices reach the server through Tailscale Serve. Listening on another
        // address would let devices connect directly: record their actual peer address in the
        // audit log then, since they could forge `X-Forwarded-For` (see `forwarded_source`).
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let (events_tx, events) = mpsc::channel();
        let server = Self {
            runtime: Some(runtime),
            events,
            upstream: Arc::clone(&state.upstream),
            audit: Arc::clone(&state.audit),
            games_changed: state.games_changed.clone(),
        };
        server.set_upstream(upstream)?;
        {
            let runtime = server.runtime.as_ref().expect("authentication runtime");
            let _guard = runtime.enter();
            let listener = tokio::net::TcpListener::from_std(listener)?;
            let router = Router::new()
                .route("/", get(client_asset))
                .route("/remote.js", get(client_asset))
                .route("/remote.css", get(client_asset))
                .route("/manifest.webmanifest", get(client_asset))
                .route("/remote-icon-192.png", get(client_asset))
                .route("/remote-icon-512.png", get(client_asset))
                .route("/api/pair", post(pair))
                .route("/api/peer/pair", post(pair_hub))
                .route("/api/peer/stream", post(peer_stream))
                .route("/api/peer/events", get(peer_events_socket))
                .route("/api/admin/pair", post(pair_admin))
                .route("/api/admin", post(admin))
                .route("/api/session", post(session))
                .route("/api/unlock/options", post(unlock_options))
                .route("/api/unlock", post(unlock_device))
                .route("/api/unlock/lock", post(lock_device))
                .route("/api/passkeys/register/options", post(passkey_options))
                // An attestation object is larger than other requests.
                .route(
                    "/api/passkeys/register",
                    post(register_passkey).layer(DefaultBodyLimit::max(16_384)),
                )
                .route("/api/games", post(games))
                .route("/api/games/status", post(game_status))
                .route(
                    "/api/games/thumbnail",
                    client_route(|request: ThumbnailRequest| ClientAction::Thumbnail {
                        game_id: request.game_id,
                        version: request.version,
                    }),
                )
                .route(
                    "/api/games/icon",
                    client_route(|request: GameRequest| ClientAction::GameIcon {
                        game_id: request.game_id,
                    }),
                )
                .route(
                    "/api/games/details",
                    client_route(|request: GameDetailsRequest| ClientAction::GameDetails {
                        game_id: request.game_id,
                        date: request.date,
                    }),
                )
                .route(
                    "/api/games/screenshots",
                    client_route(|request: GameRequest| ClientAction::ScreenshotList {
                        game_id: request.game_id,
                    }),
                )
                .route(
                    "/api/games/screenshots/image",
                    client_route(
                        |request: ScreenshotImageRequest| ClientAction::ScreenshotImage {
                            game_id: request.game_id,
                            name: request.name,
                            preview: request.preview,
                        },
                    ),
                )
                .route(
                    "/api/games/screenshots/file",
                    client_route(
                        |request: ScreenshotFileRequest| ClientAction::ScreenshotFile {
                            game_id: request.game_id,
                            name: request.name,
                            offset: request.offset,
                        },
                    ),
                )
                .route(
                    "/api/games/launch",
                    client_route(|request: GameRequest| ClientAction::Launch {
                        game_id: request.game_id,
                    }),
                )
                .route(
                    "/api/games/terminate",
                    client_route(|request: GameRequest| ClientAction::TerminateGame {
                        game_id: request.game_id,
                    }),
                )
                .route(
                    "/api/stream/prepare",
                    client_route(
                        |request: PrepareStreamRequest| ClientAction::PrepareStream {
                            game_id: request.game_id,
                            confirmation: request.confirmation,
                            quality: request.quality,
                        },
                    ),
                )
                .route(
                    "/api/stream/start",
                    client_route(|request: StartStreamRequest| ClientAction::StartStream {
                        game_id: request.game_id,
                        quality: request.quality,
                    }),
                )
                .route(
                    "/api/stream/stop",
                    client_route(|_: EmptyRequest| ClientAction::StopStream {}),
                )
                .route(
                    "/api/game/current",
                    client_route(|_: EmptyRequest| ClientAction::CurrentGame {}),
                )
                .route(
                    "/api/game/exit/prepare",
                    client_route(|_: EmptyRequest| ClientAction::PrepareTerminate {}),
                )
                .route(
                    "/api/game/exit/close",
                    client_route(|request: ExitGameRequest| ClientAction::CloseGame {
                        target_id: request.target_id,
                    }),
                )
                .route(
                    "/api/game/exit/terminate",
                    client_route(|request: ExitGameRequest| ClientAction::Terminate {
                        target_id: request.target_id,
                    }),
                )
                .route(
                    "/api/game/volume",
                    client_route(|_: EmptyRequest| ClientAction::GameVolume {}),
                )
                .route(
                    "/api/game/volume/set",
                    client_route(|request: GameVolumeRequest| ClientAction::SetGameVolume {
                        percent: request.percent,
                        muted: request.muted,
                    }),
                )
                .route(
                    "/api/game/volume/capture/reset",
                    client_route(|_: EmptyRequest| ClientAction::ResetCaptureVolume {}),
                )
                .route(
                    "/api/game/isolation/set",
                    client_route(
                        |request: GameIsolationRequest| ClientAction::SetGameIsolation {
                            enabled: request.enabled,
                        },
                    ),
                )
                .route(
                    "/api/game/screenshot",
                    client_route(|_: EmptyRequest| ClientAction::TakeScreenshot {}),
                )
                .route(
                    "/api/sandboxie/reminder",
                    client_route(|_: EmptyRequest| ClientAction::SandboxieReminder {}),
                )
                .route(
                    "/api/sandboxie/reminder/continue",
                    client_route(|_: EmptyRequest| ClientAction::ContinueSandboxieReminder {}),
                )
                .route("/ws", get(signalling_socket))
                .layer(DefaultBodyLimit::max(2048))
                .layer(middleware::from_fn_with_state(state.clone(), guard))
                .with_state(state.clone());
            if reports_peer_games(&state) {
                let peers = Arc::clone(&state.peers);
                runtime.spawn(peer_events::listen_to_peers(
                    Arc::clone(&state.peer_client),
                    Arc::clone(&state.peers_changed),
                    move || {
                        let listed = peers
                            .lock()
                            .map_err(|error| error.to_string())
                            .and_then(|peers| peers.list().map_err(|error| error.to_string()));
                        listed.unwrap_or_else(|error| {
                            eprintln!("Failed to list other PCs to listen to: {error}");
                            Vec::new()
                        })
                    },
                    report_peer_games_changed,
                ));
            }
            let server_events = events_tx.clone();
            runtime.spawn(async move {
                let permits = Arc::new(Semaphore::new(32));
                loop {
                    let stream = match crate::signalling::accept(|| listener.accept()).await {
                        Ok((stream, _)) => stream,
                        Err(error) => {
                            let _ = server_events
                                .send(Err(format!("Authentication listener failed: {error}")));
                            return;
                        }
                    };
                    let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
                        continue;
                    };
                    let service = TowerToHyperService::new(router.clone());
                    tokio::spawn(async move {
                        let _permit = permit;
                        let mut builder = http1::Builder::new();
                        builder
                            .keep_alive(false)
                            .timer(TokioTimer::new())
                            .header_read_timeout(Duration::from_secs(5))
                            .max_buf_size(16_384);
                        let connection = builder
                            .serve_connection(TokioIo::new(stream), service)
                            .with_upgrades();
                        match tokio::time::timeout(CONNECTION_TIMEOUT, connection).await {
                            Ok(Ok(())) => {}
                            Ok(Err(error)) => {
                                eprintln!("Authentication connection failed: {error}")
                            }
                            Err(_) => eprintln!("Authentication connection timed out"),
                        }
                    });
                }
            });
        }
        {
            let mut output = io::stdout().lock();
            serde_json::to_writer(
                &mut output,
                &serde_json::json!({ "event": "ready", "port": port }),
            )?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
        let runtime = server
            .runtime
            .as_ref()
            .expect("authentication runtime")
            .handle()
            .clone();
        match commands {
            Commands::Parent(host_commands) => {
                thread::spawn(move || read_parent(state, runtime, events_tx, host_commands));
            }
            Commands::Hub(host_commands) => {
                thread::spawn(move || read_parent(state, runtime, events_tx, Some(host_commands)));
            }
            Commands::Relay(control) => {
                let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))?;
                let token = pairing::random_hex(32)?;
                write_relay_control(
                    &control,
                    &RelayControl {
                        port: listener.local_addr()?.port(),
                        token: token.clone(),
                    },
                )?;
                thread::spawn(move || {
                    let error = control_relay(&state, &runtime, &listener, &token);
                    let _ = events_tx.send(Err(error.to_string()));
                });
            }
        }
        Ok(server)
    }

    /// Tells the hubs that listen that this PC's games changed: a stream started or ended.
    pub fn games_changed(&self) {
        // No hub may listen.
        let _ = self.games_changed.send(());
    }

    pub fn set_upstream(&self, upstream: Option<Upstream>) -> Result<(), String> {
        self.upstream.replace(upstream)
    }

    pub fn check(&self) -> Result<bool, Box<dyn Error>> {
        match self.events.try_recv() {
            Ok(Ok(())) => Ok(true),
            Ok(Err(error)) => Err(error.into()),
            Err(mpsc::TryRecvError::Disconnected) => Err("Authentication monitor stopped".into()),
            Err(mpsc::TryRecvError::Empty) => Ok(false),
        }
    }
}

impl Drop for AuthServer {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}
