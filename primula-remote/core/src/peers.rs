//! The other PCs whose games a hub shows among its own: the credentials the hub received when it
//! paired with them, and the requests it sends them.

use crate::tailscale::TailscaleOrigin;
use crate::{PROTOCOL_HEADER, PROTOCOL_VERSION};
use gst_plugin_webrtc_signalling::server::async_tungstenite::{
    self,
    tokio::connect_async,
    tungstenite::{
        self,
        client::IntoClientRequest,
        http::{HeaderValue, header},
    },
};
use reqwest::StatusCode;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;
use std::{error::Error, fmt, time::Duration};

const PAIR_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// A PC that is off does not accept the connection, so it is given up on before the time that a PC
/// that is on may take to answer.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// Checking every PC, for the settings screen or the running games that the remote polls, should
/// not keep it waiting on one that is off.
const CHECK_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_RESPONSE_BYTES: usize = 1 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Peer {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) origin: String,
}

/// The PCs a hub has paired with, kept in the device database.
pub(crate) struct Peers {
    db: Connection,
}

impl Peers {
    pub(crate) fn new(db: Connection) -> Result<Self, Box<dyn Error>> {
        // The credential is kept as it is, since the hub sends it with each request. The database
        // is in the user's profile, like the rest of Primula's data.
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS remote_peers (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                origin TEXT UNIQUE NOT NULL,
                token TEXT NOT NULL
            ) STRICT;",
        )?;
        Ok(Self { db })
    }

    /// Saves the credential for a PC, replacing the one of a PC paired again.
    pub(crate) fn save(&self, origin: &str, token: &str) -> Result<Peer, Box<dyn Error>> {
        let name = host_label(origin)?;
        let id = match self
            .db
            .query_row(
                "SELECT id FROM remote_peers WHERE origin = ?1",
                [origin],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            Some(id) => id,
            None => random_hex(16)?,
        };
        self.db.execute(
            "INSERT INTO remote_peers (id, name, origin, token) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (origin) DO UPDATE SET name = excluded.name, token = excluded.token",
            params![id, name, origin, token],
        )?;
        Ok(Peer {
            id,
            name,
            origin: origin.to_owned(),
        })
    }

    pub(crate) fn list(&self) -> Result<Vec<(Peer, String)>, Box<dyn Error>> {
        let mut query = self
            .db
            .prepare("SELECT id, name, origin, token FROM remote_peers ORDER BY name, origin")?;
        let peers = query
            .query_map([], |row| {
                Ok((
                    Peer {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        origin: row.get(2)?,
                    },
                    row.get(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(peers)
    }

    /// Forgets a PC. Returns whether it was paired.
    pub(crate) fn remove(&self, id: &str) -> Result<bool, Box<dyn Error>> {
        Ok(self
            .db
            .execute("DELETE FROM remote_peers WHERE id = ?1", [id])?
            == 1)
    }
}

/// The first label of an origin's host name, which names the PC: `pc` for `https://pc.example.ts.net`.
pub(crate) fn host_label(origin: &str) -> Result<String, Box<dyn Error>> {
    let origin = TailscaleOrigin::parse(origin)?;
    Ok(origin
        .host()
        .split('.')
        .next()
        .unwrap_or_default()
        .to_owned())
}

fn random_hex(size: usize) -> Result<String, Box<dyn Error>> {
    let mut bytes = vec![0; size];
    getrandom::fill(&mut bytes).map_err(|error| format!("Random generation failed: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Why a request to another PC failed, as a code that Primula and the remote show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PeerError {
    /// The PC did not answer: it is off, asleep or not on the tailnet, or its remote is stopped.
    Unreachable,
    /// The PC refused the PIN or the credential: it was not issued, or the hub was removed there.
    Rejected,
    /// The PC speaks another protocol, so one of the two PCs needs updating.
    ProtocolMismatch,
    /// The PC's remote is running, but Primula is not answering for its games.
    Unavailable,
    /// The PC did not finish in time, so the result is unknown.
    TimedOut,
    /// The PC could not do what was asked, for the reason it gave, such as `game_not_running`.
    Refused(String),
    /// The PC answered with something this hub does not understand.
    InvalidResponse,
}

impl PeerError {
    pub(crate) fn code(&self) -> &str {
        match self {
            Self::Unreachable => "peer_unreachable",
            Self::Rejected => "peer_rejected",
            Self::ProtocolMismatch => "peer_protocol_mismatch",
            Self::Unavailable => "peer_unavailable",
            Self::TimedOut => "peer_timed_out",
            Self::Refused(code) => code,
            Self::InvalidResponse => "peer_invalid_response",
        }
    }
}

impl fmt::Display for PeerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

impl Error for PeerError {}

/// A failure as Primula's settings show it, which tell only whether the PC answers.
fn settings_error(error: PeerError) -> PeerError {
    match error {
        PeerError::TimedOut => PeerError::Unreachable,
        PeerError::Refused(_) => PeerError::InvalidResponse,
        error => error,
    }
}

/// Overrides where requests to other PCs go, so that tests can stand in for Tailscale Serve
/// with a server on loopback: `http://127.0.0.1:1234` for every PC.
const BASE_VARIABLE: &str = "PRIMULA_PEER_BASE";
/// The address that stands in for the hub's own Tailscale address when `BASE_VARIABLE` is set.
const TEST_SOURCE: &str = "100.64.0.9";

/// Sends a hub's requests to other PCs through their Tailscale Serve addresses.
pub(crate) struct PeerClient {
    http: reqwest::Client,
    /// Where requests go instead of the PC's address, for tests that stand in for a PC.
    base: Option<String>,
}

impl PeerClient {
    pub(crate) fn new() -> Result<Self, Box<dyn Error>> {
        Ok(Self {
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(CONNECT_TIMEOUT)
                .build()?,
            base: std::env::var(BASE_VARIABLE).ok(),
        })
    }

    #[cfg(test)]
    fn with_base(base: &str) -> Self {
        Self {
            base: Some(base.to_owned()),
            ..Self::new().unwrap()
        }
    }

    /// Pairs with a PC using a hub PIN issued there, and returns the credential it gave.
    pub(crate) async fn pair(
        &self,
        origin: &str,
        pin: &str,
        name: &str,
    ) -> Result<String, PeerError> {
        let response = self
            .send(
                origin,
                None,
                "/api/peer/pair",
                serde_json::json!({ "pin": pin, "name": name }),
                PAIR_TIMEOUT,
            )
            .await
            .map_err(settings_error)?;
        response
            .get("token")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or(PeerError::InvalidResponse)
    }

    /// Sends a request to a paired PC's remote, as the device the hub acts for.
    pub(crate) async fn request(
        &self,
        peer: &Peer,
        token: &str,
        path: &str,
        body: Value,
    ) -> Result<Value, PeerError> {
        self.send(&peer.origin, Some(token), path, body, REQUEST_TIMEOUT)
            .await
    }

    /// Which of a paired PC's games are running.
    pub(crate) async fn status(&self, peer: &Peer, token: &str) -> Result<Value, PeerError> {
        self.send(
            &peer.origin,
            Some(token),
            "/api/games/status",
            serde_json::json!({}),
            CHECK_TIMEOUT,
        )
        .await
    }

    /// The stream on a paired PC, for a device of this hub that watches it.
    pub(crate) async fn stream(&self, peer: &Peer, token: &str) -> Result<Value, PeerError> {
        self.send(
            &peer.origin,
            Some(token),
            "/api/peer/stream",
            serde_json::json!({}),
            CHECK_TIMEOUT,
        )
        .await
    }

    /// Whether a paired PC answers for its games now.
    pub(crate) async fn check(&self, peer: &Peer, token: &str) -> Result<(), PeerError> {
        self.status(peer, token)
            .await
            .map(|_| ())
            .map_err(settings_error)
    }

    /// Opens a paired PC's signalling, to relay a device's to it.
    pub(crate) async fn connect_signalling(
        &self,
        peer: &Peer,
        token: &str,
    ) -> Result<PeerSocket, PeerError> {
        self.connect(peer, token, "/ws", "primula-v1").await
    }

    /// Opens a paired PC's notices of changes to its games; see `peer_events`.
    pub(crate) async fn connect_events(
        &self,
        peer: &Peer,
        token: &str,
    ) -> Result<PeerSocket, PeerError> {
        self.connect(
            peer,
            token,
            "/api/peer/events",
            crate::peer_events::PROTOCOL,
        )
        .await
    }

    async fn connect(
        &self,
        peer: &Peer,
        token: &str,
        path: &str,
        protocol: &'static str,
    ) -> Result<PeerSocket, PeerError> {
        let base = self
            .base
            .clone()
            .unwrap_or_else(|| peer.origin.clone())
            .replacen("https://", "wss://", 1)
            .replacen("http://", "ws://", 1);
        let mut request = format!("{base}{path}")
            .into_client_request()
            .map_err(|_| PeerError::InvalidResponse)?;
        let headers = request.headers_mut();
        for (name, value) in self.headers(&peer.origin, Some(token)) {
            let value = HeaderValue::from_str(&value).map_err(|_| PeerError::InvalidResponse)?;
            headers.insert(name, value);
        }
        headers.insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_static(protocol),
        );
        let connection = tokio::time::timeout(REQUEST_TIMEOUT, connect_async(request)).await;
        match connection {
            Ok(Ok((socket, _))) => Ok(socket),
            Ok(Err(tungstenite::Error::Http(response))) => Err(match response.status().as_u16() {
                401 | 403 => PeerError::Rejected,
                409 => PeerError::ProtocolMismatch,
                502 => PeerError::Unreachable,
                503 => PeerError::Unavailable,
                _ => PeerError::InvalidResponse,
            }),
            Ok(Err(error)) => {
                eprintln!("Connection to another PC failed: {error}");
                Err(PeerError::Unreachable)
            }
            Err(_) => Err(PeerError::TimedOut),
        }
    }

    /// The headers of a request to a PC, which accepts requests only from its own origin.
    fn headers(&self, origin: &str, token: Option<&str>) -> Vec<(&'static str, String)> {
        let mut headers = vec![
            ("origin", origin.to_owned()),
            (PROTOCOL_HEADER, PROTOCOL_VERSION.to_string()),
        ];
        if let Some(token) = token {
            headers.push(("authorization", format!("Bearer {token}")));
        }
        // What Tailscale Serve adds in front of the PC, which a test's stand-in does not.
        if self.base.is_some() {
            let host = origin.trim_start_matches("https://").to_owned();
            headers.push(("host", host));
            headers.push(("x-forwarded-proto", "https".to_owned()));
            headers.push(("x-forwarded-for", TEST_SOURCE.to_owned()));
        }
        headers
    }

    async fn send(
        &self,
        origin: &str,
        token: Option<&str>,
        path: &str,
        body: Value,
        timeout: Duration,
    ) -> Result<Value, PeerError> {
        let base = self.base.as_deref().unwrap_or(origin);
        let mut request = self
            .http
            .post(format!("{base}{path}"))
            .timeout(timeout)
            .json(&body);
        for (name, value) in self.headers(origin, token) {
            request = request.header(name, value);
        }
        let response = request.send().await.map_err(|error| {
            // Without a connection the PC was not asked anything, so the result is not in doubt.
            if error.is_timeout() && !error.is_connect() {
                return PeerError::TimedOut;
            }
            eprintln!("Request to another PC failed: {}", error.without_url());
            PeerError::Unreachable
        })?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(|_| PeerError::Unreachable)?;
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err(PeerError::InvalidResponse);
        }
        let value = serde_json::from_slice::<Value>(&bytes).ok();
        let error = value
            .as_ref()
            .and_then(|value| value.get("error"))
            .and_then(Value::as_str);
        match status {
            StatusCode::OK => value.ok_or(PeerError::InvalidResponse),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(PeerError::Rejected),
            StatusCode::CONFLICT if error == Some("protocol_mismatch") => {
                Err(PeerError::ProtocolMismatch)
            }
            StatusCode::CONFLICT => Err(error
                .map(|error| PeerError::Refused(error.to_owned()))
                .unwrap_or(PeerError::InvalidResponse)),
            // Tailscale Serve answers 502 when nothing listens behind it: the remote is stopped.
            StatusCode::BAD_GATEWAY => Err(PeerError::Unreachable),
            StatusCode::SERVICE_UNAVAILABLE => Err(PeerError::Unavailable),
            StatusCode::GATEWAY_TIMEOUT => Err(PeerError::TimedOut),
            _ => Err(PeerError::InvalidResponse),
        }
    }
}

/// A WebSocket connection to another PC.
pub(crate) type PeerSocket =
    async_tungstenite::WebSocketStream<async_tungstenite::tokio::ConnectStream>;

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
        routing::post,
    };

    const PEER: &str = "https://pc-b.example.ts.net";
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn peers_are_named_after_their_host_and_paired_again_in_place() {
        let peers = Peers::new(Connection::open_in_memory().unwrap()).unwrap();
        let first = peers.save(PEER, "first").unwrap();
        assert_eq!(first.name, "pc-b");
        let again = peers.save(PEER, "second").unwrap();
        assert_eq!(again, first);
        let other = peers
            .save("https://pc-a.example.ts.net:8443", "other")
            .unwrap();
        assert_eq!(other.name, "pc-a");
        assert_eq!(
            peers.list().unwrap(),
            [
                (other.clone(), "other".to_owned()),
                (first.clone(), "second".to_owned())
            ]
        );
        assert!(peers.remove(&first.id).unwrap());
        assert!(!peers.remove(&first.id).unwrap());
        assert_eq!(peers.list().unwrap(), [(other, "other".to_owned())]);
        assert!(peers.save("https://example.com", "token").is_err());
    }

    /// Stands in for another PC: answers as the remote server does, checking what a hub sends.
    async fn peer(headers: HeaderMap, Json(body): Json<Value>) -> axum::response::Response {
        if headers.get("origin").and_then(|value| value.to_str().ok()) != Some(PEER) {
            return (StatusCode::FORBIDDEN, "Invalid request origin").into_response();
        }
        if headers
            .get(PROTOCOL_HEADER)
            .and_then(|value| value.to_str().ok())
            != Some("1")
        {
            return (
                StatusCode::CONFLICT,
                Json(serde_json::json!({ "error": "protocol_mismatch", "protocol": 2 })),
            )
                .into_response();
        }
        if body.get("pin").is_some() {
            return if body == serde_json::json!({ "pin": "123456", "name": "pc-a" }) {
                Json(serde_json::json!({ "device": {}, "token": TOKEN })).into_response()
            } else {
                (StatusCode::FORBIDDEN, "Pairing failed").into_response()
            };
        }
        match headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
        {
            Some(value) if value == format!("Bearer {TOKEN}") => {
                Json(serde_json::json!({ "runningGameIds": [] })).into_response()
            }
            Some("Bearer unavailable") => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Game management unavailable",
            )
                .into_response(),
            Some("Bearer stopped") => StatusCode::BAD_GATEWAY.into_response(),
            Some("Bearer refused") => (
                StatusCode::CONFLICT,
                Json(serde_json::json!({ "error": "game_not_running" })),
            )
                .into_response(),
            Some("Bearer slow") => StatusCode::GATEWAY_TIMEOUT.into_response(),
            Some("Bearer invalid") => "not json".into_response(),
            _ => (StatusCode::UNAUTHORIZED, "Not authenticated").into_response(),
        }
    }

    #[test]
    fn the_client_pairs_and_maps_answers_to_errors() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let router = Router::new()
                .route("/api/peer/pair", post(peer))
                .route("/api/games/status", post(peer));
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let client = PeerClient::with_base(&base);

            assert_eq!(
                client.pair(PEER, "000000", "pc-a").await,
                Err(PeerError::Rejected)
            );
            assert_eq!(client.pair(PEER, "123456", "pc-a").await.unwrap(), TOKEN);
            let peer = Peer {
                id: "id".to_owned(),
                name: "pc-b".to_owned(),
                origin: PEER.to_owned(),
            };
            assert_eq!(client.check(&peer, TOKEN).await, Ok(()));
            assert_eq!(
                client.status(&peer, TOKEN).await,
                Ok(serde_json::json!({ "runningGameIds": [] }))
            );
            // An answer that is not JSON, here the router's own for a missing route.
            assert_eq!(
                client
                    .request(&peer, TOKEN, "/api/games", serde_json::json!({}))
                    .await,
                Err(PeerError::InvalidResponse)
            );
            for (token, error) in [
                ("revoked", PeerError::Rejected),
                ("unavailable", PeerError::Unavailable),
                ("stopped", PeerError::Unreachable),
                ("invalid", PeerError::InvalidResponse),
            ] {
                assert_eq!(client.check(&peer, token).await, Err(error), "{token}");
            }
            // A device's action passed on gets the PC's reason, which the settings do not show.
            for (token, error, checked) in [
                (
                    "refused",
                    PeerError::Refused("game_not_running".to_owned()),
                    PeerError::InvalidResponse,
                ),
                ("slow", PeerError::TimedOut, PeerError::Unreachable),
            ] {
                assert_eq!(client.status(&peer, token).await, Err(error), "{token}");
                assert_eq!(client.check(&peer, token).await, Err(checked), "{token}");
            }
            let other = Peer {
                origin: "https://pc-c.example.ts.net".to_owned(),
                ..peer.clone()
            };
            // The stand-in refuses another origin, as a PC does.
            assert_eq!(client.check(&other, TOKEN).await, Err(PeerError::Rejected));
            server.abort();

            let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", closed.local_addr().unwrap());
            drop(closed);
            assert_eq!(
                PeerClient::with_base(&base).check(&peer, TOKEN).await,
                Err(PeerError::Unreachable)
            );
        });
    }

    #[test]
    fn the_client_gives_up_early_on_a_pc_that_does_not_connect() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            // Nothing answers the TLS handshake, so the connection is never established.
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("https://{}", listener.local_addr().unwrap());
            let peer = Peer {
                id: "id".to_owned(),
                name: "pc-b".to_owned(),
                origin: PEER.to_owned(),
            };
            let start = std::time::Instant::now();
            assert_eq!(
                PeerClient::with_base(&base)
                    .request(&peer, TOKEN, "/api/games", serde_json::json!({}))
                    .await,
                Err(PeerError::Unreachable)
            );
            assert!(start.elapsed() < REQUEST_TIMEOUT);
        });
    }

    #[test]
    fn the_client_reports_a_protocol_mismatch() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            // A PC on another protocol answers every request with a mismatch.
            let router = Router::new().route(
                "/api/peer/pair",
                post(|| async {
                    (
                        StatusCode::CONFLICT,
                        Json(serde_json::json!({ "error": "protocol_mismatch", "protocol": 2 })),
                    )
                }),
            );
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            assert_eq!(
                PeerClient::with_base(&base)
                    .pair(PEER, "123456", "pc-a")
                    .await,
                Err(PeerError::ProtocolMismatch)
            );
            server.abort();
        });
    }
}
