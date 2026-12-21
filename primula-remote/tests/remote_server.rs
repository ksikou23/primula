use futures_util::StreamExt;
use gst::prelude::*;
use gst_plugin_webrtc_signalling::server::async_tungstenite::{
    tokio::connect_async,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        http::{HeaderValue, header},
    },
};
use gstreamer as gst;
#[cfg(windows)]
use gstreamer_webrtc::{WebRTCDataChannel, WebRTCDataChannelState};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const HOST: &str = "primula.example.ts.net";
const ORIGIN: &str = "https://primula.example.ts.net";

fn add_pwa_assets(assets: &Path) {
    for (name, body) in [
        ("manifest.webmanifest", r#"{"display":"standalone"}"#),
        ("remote-icon-192.png", "icon-192"),
        ("remote-icon-512.png", "icon-512"),
    ] {
        std::fs::write(assets.join(name), body).unwrap();
    }
}

/// The address of a node that Tailscale does not know.
const UNKNOWN_NODE: &str = "100.64.0.99";
/// An address whose node Tailscale fails to look up, as when tailscaled is not running.
const FAILING_NODE: &str = "100.64.0.98";

/// A stand-in for the Tailscale CLI's `whois`, where the phone's addresses, IPv4 and IPv6, share
/// one node, every other address is a node of its own, `UNKNOWN_NODE` is not found and looking up
/// `FAILING_NODE` fails.
fn fake_tailscale_cli() -> &'static Path {
    static CLI: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    CLI.get_or_init(|| {
        let path = std::env::temp_dir().join(format!(
            "primula-remote-test-tailscale-{}.cmd",
            std::process::id()
        ));
        let script = [
            "@echo off",
            &format!("if \"%3\"==\"{UNKNOWN_NODE}\" (echo peer not found>&2& exit /b 1)"),
            &format!(
                "if \"%3\"==\"{FAILING_NODE}\" (echo failed to connect to local tailscaled>&2& exit /b 1)"
            ),
            "if \"%3\"==\"100.64.0.5\" goto phone",
            "if \"%3\"==\"100.127.0.1\" goto phone",
            "if \"%3\"==\"fd7a:115c:a1e0::1\" goto phone",
            "echo {\"Node\":{\"StableID\":\"node-%3\"}}",
            "exit /b 0",
            ":phone",
            "echo {\"Node\":{\"StableID\":\"node-phone\"}}",
            "",
        ]
        // Batch files need CRLF for their labels.
        .join("\r\n");
        std::fs::write(&path, script).unwrap();
        path
    })
}

struct TestServer {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<std::process::ChildStdout>,
    port: u16,
    stream_ends: usize,
    connected_devices: Vec<String>,
    /// How many times the server told Primula that other PCs' games changed.
    peer_game_changes: usize,
}

impl TestServer {
    fn start(path: &Path) -> Self {
        Self::start_mode(path, "--tailscale-auth-check", &[])
    }

    fn start_mode(path: &Path, mode: &str, extra_args: &[&str]) -> Self {
        Self::start_with(path, mode, ORIGIN, extra_args, &[])
    }

    fn start_with(
        path: &Path,
        mode: &str,
        origin: &str,
        extra_args: &[&str],
        envs: &[(&str, &str)],
    ) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_primula-remote"))
            .arg(mode)
            .arg(origin)
            .arg(path)
            .arg("0")
            .args(extra_args)
            .env("GST_DEBUG", "webrtc-signaller:7")
            .env("PRIMULA_TAILSCALE_CLI", fake_tailscale_cli())
            .envs(envs.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0);
        let ready: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(ready["event"], "ready");
        assert!(ready.get("token").is_none());
        let port = u16::try_from(ready["port"].as_u64().unwrap()).unwrap();
        Self {
            child,
            input: Some(input),
            output,
            port,
            stream_ends: 0,
            connected_devices: Vec::new(),
            peer_game_changes: 0,
        }
    }

    fn parent(&mut self, command: Value) -> Value {
        let input = self.input.as_mut().unwrap();
        writeln!(input, "{command}").unwrap();
        input.flush().unwrap();
        loop {
            let mut line = String::new();
            assert_ne!(self.output.read_line(&mut line).unwrap(), 0);
            let value: Value = serde_json::from_str(&line).unwrap();
            if value == json!({ "event": "stream_ended", "idle": false }) {
                self.stream_ends += 1;
                continue;
            }
            if value["event"] == "device_connected" {
                self.connected_devices
                    .push(value["name"].as_str().unwrap().to_owned());
                continue;
            }
            if value == json!({ "event": "peer_games_changed" }) {
                self.peer_game_changes += 1;
                continue;
            }
            return value;
        }
    }

    fn stop(mut self, secrets: &[&str]) {
        drop(self.input.take());
        let status = self.child.wait().unwrap();
        assert!(status.success());
        let mut stderr = String::new();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert!(
            !stderr.contains("Bearer "),
            "signalling credential was logged"
        );
        for secret in secrets {
            assert!(!stderr.contains(secret), "authentication secret was logged");
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

fn request(port: u16, path: &str, headers: &[(&str, &str)], body: &str) -> HttpResponse {
    request_method(port, "POST", path, headers, body)
}

fn request_method(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> HttpResponse {
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    let mut stream = TcpStream::connect_timeout(&address.into(), Duration::from_secs(5)).unwrap();
    // Well past the server's 5-second Tailscale lookup timeout, so that a slow lookup comes back as
    // the server's response. Lookups through the batch file stand-in take seconds when the other
    // tests stream in parallel.
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    )
    .unwrap();
    for (name, value) in headers {
        write!(stream, "{name}: {value}\r\n").unwrap();
    }
    write!(stream, "\r\n{body}").unwrap();
    stream.flush().unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    let mut lines = head.lines();
    let status = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .map(|line| {
            let (name, value) = line.split_once(':').unwrap();
            (name.to_owned(), value.trim().to_owned())
        })
        .collect();
    HttpResponse {
        status,
        headers,
        body: body.to_owned(),
    }
}

#[test]
fn client_assets_allow_navigation_without_origin_but_not_untrusted_requests() {
    let directory = tempfile::tempdir().unwrap();
    let assets = directory.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    for (name, body) in [
        ("remote.html", "<html>client</html>"),
        ("remote.js", "client();"),
        ("remote.css", "body{}"),
    ] {
        std::fs::write(assets.join(name), body).unwrap();
    }
    add_pwa_assets(&assets);
    let path = directory.path().join("devices.sqlite3");
    let server = TestServer::start_mode(
        &path,
        "--tailscale-synthetic-check",
        &[assets.to_str().unwrap()],
    );
    let headers = [("Host", HOST), ("X-Forwarded-Proto", "https")];
    for (path, body, content_type) in [
        ("/", "<html>client</html>", "text/html; charset=utf-8"),
        ("/remote.js", "client();", "text/javascript; charset=utf-8"),
        ("/remote.css", "body{}", "text/css; charset=utf-8"),
        (
            "/manifest.webmanifest",
            r#"{"display":"standalone"}"#,
            "application/manifest+json",
        ),
        ("/remote-icon-192.png", "icon-192", "image/png"),
        ("/remote-icon-512.png", "icon-512", "image/png"),
    ] {
        let response = request_method(server.port, "GET", path, &headers, "");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, body);
        assert_eq!(response.header("content-type"), Some(content_type));
        assert_eq!(response.header("cache-control"), Some("no-store"));
        let csp = response.header("content-security-policy").unwrap();
        assert!(csp.contains("script-src 'self'"));
        assert!(csp.contains("manifest-src 'self'"));
        assert!(csp.contains("img-src 'self'"));
        assert!(csp.contains("wss://primula.example.ts.net"));
    }
    let invalid_origin = [
        ("Host", HOST),
        ("X-Forwarded-Proto", "https"),
        ("Origin", "https://attacker.example"),
    ];
    for path in [
        "/",
        "/manifest.webmanifest",
        "/remote-icon-192.png",
        "/remote-icon-512.png",
    ] {
        assert_eq!(
            request_method(server.port, "GET", path, &invalid_origin, "").status,
            403
        );
    }
    assert_eq!(
        request(server.port, "/api/session", &headers, "{}").status,
        403
    );
    assert_eq!(
        request_method(server.port, "GET", "/other", &trusted_headers(), "").status,
        404
    );
    server.stop(&[]);
}

#[test]
fn requests_from_outside_the_tailnet_are_rejected_and_recorded() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.sqlite3");
    let mut server = TestServer::start(&path);
    let begin = server.parent(json!({ "action": "begin" }));
    let pin = begin["data"]["pin"].as_str().unwrap().to_owned();
    let body = json!({ "pin": pin, "name": "Phone" }).to_string();
    let funnel = || {
        let mut headers = trusted_headers();
        headers.push(("Tailscale-Funnel-Request", "?1"));
        headers
    };
    let forwarded = |address| {
        let mut headers = trusted_headers();
        headers.retain(|(name, _)| *name != "X-Forwarded-For");
        headers.push(("X-Forwarded-For", address));
        headers
    };
    for headers in [
        funnel(),
        forwarded("192.0.2.1"),
        forwarded("100.64.0.5, 192.0.2.1"),
        forwarded("not-an-address"),
    ] {
        assert_eq!(
            request(server.port, "/api/pair", &headers, &body).status,
            403
        );
    }
    // The rejected attempts did not count against the PIN.
    let paired = request(server.port, "/api/pair", &trusted_headers(), &body);
    assert_eq!(paired.status, 200);
    let cookie = paired
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let mut headers = forwarded("192.0.2.1");
    headers.push(("Cookie", &cookie));
    assert_eq!(
        request(server.port, "/api/session", &headers, "{}").status,
        403
    );
    for address in ["100.127.0.1", "fd7a:115c:a1e0::1"] {
        let mut headers = forwarded(address);
        headers.push(("Cookie", &cookie));
        assert_eq!(
            request(server.port, "/api/session", &headers, "{}").status,
            200
        );
    }
    server.stop(&[&pin, cookie.split_once('=').unwrap().1]);
    let db = rusqlite::Connection::open(&path).unwrap();
    let mut query = db
        .prepare(
            "SELECT severity, source FROM device_events WHERE kind = 'outside_tailnet' ORDER BY id",
        )
        .unwrap();
    let events: Vec<(String, String)> = query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(!events.is_empty());
    assert!(events.iter().all(|(severity, _)| severity == "warning"));
    assert!(events.iter().any(|(_, source)| source == "192.0.2.1"));
}

#[test]
fn credentials_only_work_from_the_node_they_are_bound_to() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.sqlite3");
    let mut server = TestServer::start(&path);
    let from = |address: &'static str, cookie: Option<&str>| {
        let mut headers = trusted_headers();
        headers.retain(|(name, _)| *name != "X-Forwarded-For");
        headers.push(("X-Forwarded-For", address));
        let cookie = cookie.map(str::to_owned);
        move |port| {
            let mut headers = headers.clone();
            if let Some(cookie) = &cookie {
                headers.push(("Cookie", cookie));
            }
            request(port, "/api/session", &headers, "{}").status
        }
    };

    // A device paired through Serve is bound to its node, whichever of its addresses it uses.
    let (pin, cookie, phone) = pair_test_device(&mut server);
    for address in ["100.64.0.5", "fd7a:115c:a1e0::1"] {
        assert_eq!(from(address, Some(&cookie))(server.port), 200);
    }
    assert_eq!(from("100.64.0.6", Some(&cookie))(server.port), 401);
    assert_eq!(from(UNKNOWN_NODE, Some(&cookie))(server.port), 503);
    assert_eq!(from(FAILING_NODE, Some(&cookie))(server.port), 503);

    // A device without a node, as one paired before binding, is bound to the next node it uses.
    let begin = server.parent(json!({ "action": "begin" }));
    let next_pin = begin["data"]["pin"].as_str().unwrap().to_owned();
    let mut local = trusted_headers();
    local.retain(|(name, _)| *name != "X-Forwarded-For");
    let paired = request(
        server.port,
        "/api/pair",
        &local,
        &json!({ "pin": next_pin, "name": "Tablet" }).to_string(),
    );
    assert_eq!(paired.status, 200);
    let tablet = serde_json::from_str::<Value>(&paired.body).unwrap()["device"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let tablet_cookie = paired
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(from("100.64.0.7", Some(&tablet_cookie))(server.port), 200);
    assert_eq!(from("100.64.0.8", Some(&tablet_cookie))(server.port), 401);
    assert_eq!(from("100.64.0.7", Some(&tablet_cookie))(server.port), 200);

    // A failed lookup does not use up the PIN.
    let begin = server.parent(json!({ "action": "begin" }));
    let last_pin = begin["data"]["pin"].as_str().unwrap().to_owned();
    let body = json!({ "pin": last_pin, "name": "Laptop" }).to_string();
    let mut unknown = local.clone();
    unknown.push(("X-Forwarded-For", UNKNOWN_NODE));
    assert_eq!(
        request(server.port, "/api/pair", &unknown, &body).status,
        503
    );
    assert_eq!(request(server.port, "/api/pair", &local, &body).status, 200);

    server.stop(&[
        &pin,
        cookie.split_once('=').unwrap().1,
        &next_pin,
        tablet_cookie.split_once('=').unwrap().1,
        &last_pin,
    ]);
    let db = rusqlite::Connection::open(&path).unwrap();
    let mut query = db
        .prepare(
            "SELECT kind, device_id, source, count FROM device_events
             WHERE kind IN ('node_mismatch', 'node_not_found', 'node_lookup_failed')
             ORDER BY id",
        )
        .unwrap();
    let events: Vec<(String, Option<String>, String, i64)> = query
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let event = |kind: &str, device: Option<&str>, source: &str, count| {
        (
            kind.to_owned(),
            device.map(str::to_owned),
            source.to_owned(),
            count,
        )
    };
    // Both lookups of the unknown node came from one address within a minute, so they share a
    // row, and a lookup that could not be done is told apart from them.
    assert_eq!(
        events,
        [
            event("node_mismatch", Some(&phone), "100.64.0.6", 1),
            event("node_not_found", None, UNKNOWN_NODE, 2),
            event("node_lookup_failed", None, FAILING_NODE, 1),
            event("node_mismatch", Some(&tablet), "100.64.0.8", 1),
        ]
    );
}

fn trusted_headers() -> Vec<(&'static str, &'static str)> {
    vec![
        ("Host", HOST),
        ("Origin", ORIGIN),
        ("X-Forwarded-Proto", "https"),
        ("X-Forwarded-For", "100.64.0.5"),
        ("Content-Type", "application/json"),
    ]
}

fn pair_test_device(server: &mut TestServer) -> (String, String, String) {
    let begin = server.parent(json!({ "action": "begin" }));
    let pin = begin["data"]["pin"].as_str().unwrap().to_owned();
    let body = json!({ "pin": pin, "name": "Phone" }).to_string();
    let paired = request(server.port, "/api/pair", &trusted_headers(), &body);
    assert_eq!(paired.status, 200);
    let cookie = paired
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let device: Value = serde_json::from_str(&paired.body).unwrap();
    (
        pin,
        cookie,
        device["device"]["id"].as_str().unwrap().to_owned(),
    )
}

#[test]
fn authenticated_client_requests_are_correlated_and_revocation_blocks_queued_requests() {
    let directory = tempfile::tempdir().unwrap();
    let assets = directory.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    for (name, body) in [
        ("remote.html", "client"),
        ("remote.js", "script"),
        ("remote.css", "style"),
    ] {
        std::fs::write(assets.join(name), body).unwrap();
    }
    add_pwa_assets(&assets);
    let mut server = TestServer::start_mode(
        &directory.path().join("devices.sqlite3"),
        "--tailscale-pairing-server",
        &[assets.to_str().unwrap()],
    );
    assert_eq!(
        request(
            server.port,
            "/api/games",
            &trusted_headers(),
            r#"{"offset":0}"#
        )
        .status,
        401
    );
    assert_eq!(
        request(server.port, "/api/games/status", &trusted_headers(), "{}").status,
        401
    );
    assert_eq!(
        request(
            server.port,
            "/api/games/thumbnail",
            &trusted_headers(),
            r#"{"gameId":"registered-id"}"#
        )
        .status,
        401
    );
    assert_eq!(
        request(
            server.port,
            "/api/stream/prepare",
            &trusted_headers(),
            r#"{"gameId":"registered-id"}"#
        )
        .status,
        401
    );
    for (path, body) in [
        ("/api/games/terminate", r#"{"gameId":"registered-id"}"#),
        ("/api/game/exit/prepare", "{}"),
        ("/api/game/exit/close", r#"{"targetId":"target"}"#),
        ("/api/game/exit/terminate", r#"{"targetId":"target"}"#),
        ("/api/game/volume", "{}"),
        ("/api/game/volume/set", r#"{"percent":50,"muted":false}"#),
        ("/api/game/volume/capture/reset", "{}"),
        ("/api/game/isolation/set", r#"{"enabled":true}"#),
        ("/api/game/screenshot", "{}"),
        ("/api/games/screenshots", r#"{"gameId":"registered-id"}"#),
        (
            "/api/games/screenshots/image",
            r#"{"gameId":"registered-id","name":"a.png","preview":true}"#,
        ),
        (
            "/api/games/screenshots/file",
            r#"{"gameId":"registered-id","name":"a.png","offset":0}"#,
        ),
    ] {
        assert_eq!(
            request(server.port, path, &trusted_headers(), body).status,
            401
        );
    }
    let (pin, cookie, device_id) = pair_test_device(&mut server);
    let port = server.port;
    let invalid = {
        let mut headers = trusted_headers();
        headers.push(("Cookie", &cookie));
        request(
            port,
            "/api/games/launch",
            &headers,
            r#"{"gameId":"x","path":"C:\\bad.exe"}"#,
        )
    };
    assert_eq!(invalid.status, 422);
    let mut headers = trusted_headers();
    headers.push(("Cookie", &cookie));
    assert_eq!(
        request(
            port,
            "/api/game/exit/terminate",
            &headers,
            r#"{"targetId":"target","pid":123}"#
        )
        .status,
        422
    );

    let send = |path: &'static str, body: &'static str| {
        let cookie = cookie.clone();
        std::thread::spawn(move || {
            let mut headers = trusted_headers();
            headers.push(("Cookie", &cookie));
            request(port, path, &headers, body)
        })
    };
    // With no other PCs registered, games are listed without a PC name.
    let first = send("/api/games", r#"{"offset":20}"#);
    let second = send("/api/games/launch", r#"{"gameId":"registered-id"}"#);
    let mut events = Vec::new();
    for _ in 0..2 {
        let mut line = String::new();
        assert_ne!(server.output.read_line(&mut line).unwrap(), 0);
        let event: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(event["event"], "client_request");
        assert!(event.get("cookie").is_none());
        events.push(event);
    }
    for event in events.iter().rev() {
        let id = event["id"].as_u64().unwrap();
        assert_eq!(
            server.parent(json!({"action":"client_claim","id":id}))["ok"],
            true
        );
        let data = if event["request"]["action"] == "games" {
            assert_eq!(event["request"]["offset"], 20);
            json!({"games": [{"gameId": "registered-id"}], "more": false, "streamGameId": "registered-id"})
        } else {
            assert_eq!(event["request"]["game_id"], "registered-id");
            json!({})
        };
        assert_eq!(
            server.parent(json!({"action":"client_complete","id":id,"ok":true,"data":data}))["ok"],
            true
        );
    }
    assert_eq!(
        serde_json::from_str::<Value>(&first.join().unwrap().body).unwrap(),
        json!({"games": [{"gameId": "registered-id"}], "more": false, "streamGameId": "registered-id"})
    );
    assert_eq!(
        serde_json::from_str::<Value>(&second.join().unwrap().body).unwrap(),
        json!({})
    );

    let thumbnail = send(
        "/api/games/thumbnail",
        r#"{"gameId":"registered-id","version":"v1"}"#,
    );
    let mut line = String::new();
    server.output.read_line(&mut line).unwrap();
    let event: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        event["request"],
        json!({"action":"thumbnail","game_id":"registered-id","version":"v1"})
    );
    assert_eq!(
        server.parent(json!({"action":"client_claim","id":event["id"]}))["ok"],
        true
    );
    assert_eq!(
        server.parent(
            json!({"action":"client_complete","id":event["id"],"ok":true,"data":{"unchanged":true}})
        )["ok"],
        true
    );
    assert_eq!(
        serde_json::from_str::<Value>(&thumbnail.join().unwrap().body).unwrap(),
        json!({"unchanged":true})
    );

    let status = send("/api/games/status", "{}");
    let mut line = String::new();
    server.output.read_line(&mut line).unwrap();
    let event: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(event["request"], json!({"action":"game_status"}));
    let status_data = json!({"runningGameIds":["registered-id"],"uncertainGameIds":[],"incomplete":false,"streamGameId":null});
    assert_eq!(
        server.parent(json!({"action":"client_claim","id":event["id"]}))["ok"],
        true
    );
    assert_eq!(server.parent(json!({"action":"client_complete","id":event["id"],"ok":true,"data":status_data.clone()}))["ok"], true);
    assert_eq!(
        serde_json::from_str::<Value>(&status.join().unwrap().body).unwrap(),
        status_data
    );

    let prepare = send(
        "/api/stream/prepare",
        r#"{"gameId":"registered-id","quality":"saver"}"#,
    );
    let mut line = String::new();
    server.output.read_line(&mut line).unwrap();
    let event: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        event["request"],
        json!({"action":"prepare_stream","game_id":"registered-id","confirmation":null,"quality":"saver"})
    );
    assert_eq!(
        server.parent(json!({"action":"client_claim","id":event["id"]}))["ok"],
        true
    );
    assert_eq!(server.parent(json!({"action":"client_complete","id":event["id"],"ok":true,"data":{"status":"stopped"}}))["ok"], true);
    assert_eq!(
        serde_json::from_str::<Value>(&prepare.join().unwrap().body).unwrap(),
        json!({"status":"stopped"})
    );

    for (path, body, expected, reply) in [
        (
            "/api/games/terminate",
            r#"{"gameId":"registered-id"}"#,
            json!({"action":"terminate_game","game_id":"registered-id"}),
            json!({}),
        ),
        (
            "/api/game/exit/prepare",
            "{}",
            json!({"action":"prepare_terminate"}),
            json!({"targetId":"target","title":"Game"}),
        ),
        (
            "/api/game/exit/close",
            r#"{"targetId":"target"}"#,
            json!({"action":"close_game","target_id":"target"}),
            json!({"gameId":"registered-id"}),
        ),
        (
            "/api/game/exit/terminate",
            r#"{"targetId":"target"}"#,
            json!({"action":"terminate","target_id":"target"}),
            json!({}),
        ),
        (
            "/api/games/screenshots",
            r#"{"gameId":"registered-id"}"#,
            json!({"action":"screenshot_list","game_id":"registered-id"}),
            json!({"screenshots":[{"name":"a.png","modifiedAt":1}]}),
        ),
        (
            "/api/games/screenshots/image",
            r#"{"gameId":"registered-id","name":"a.png","preview":true}"#,
            json!({"action":"screenshot_image","game_id":"registered-id","name":"a.png","preview":true}),
            json!({"image":"data:image/jpeg;base64,AA=="}),
        ),
        // A part of a screenshot's file is far larger than other answers.
        (
            "/api/games/screenshots/file",
            r#"{"gameId":"registered-id","name":"a.png","offset":0}"#,
            json!({"action":"screenshot_file","game_id":"registered-id","name":"a.png","offset":0}),
            json!({"data":"A".repeat(700_000),"size":524_288}),
        ),
    ] {
        let response = send(path, body);
        let mut line = String::new();
        server.output.read_line(&mut line).unwrap();
        let event: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(event["request"], expected);
        assert_eq!(
            server.parent(json!({"action":"client_claim","id":event["id"]}))["ok"],
            true
        );
        assert_eq!(
            server.parent(
                json!({"action":"client_complete","id":event["id"],"ok":true,"data":reply})
            )["ok"],
            true
        );
        assert_eq!(
            serde_json::from_str::<Value>(&response.join().unwrap().body).unwrap(),
            reply
        );
    }

    // Volume control and screenshots are limited to devices watching the stream and never reach the
    // parent otherwise.
    for (path, body) in [
        ("/api/game/volume", "{}"),
        ("/api/game/volume/set", r#"{"percent":50,"muted":null}"#),
        ("/api/game/volume/capture/reset", "{}"),
        ("/api/game/isolation/set", r#"{"enabled":false}"#),
        ("/api/game/screenshot", "{}"),
    ] {
        let response = send(path, body).join().unwrap();
        assert_eq!(response.status, 409);
        assert_eq!(
            serde_json::from_str::<Value>(&response.body).unwrap(),
            json!({"error":"not_viewing"})
        );
    }

    let waiting = send(
        "/api/stream/start",
        r#"{"gameId":"registered-id","quality":"saver"}"#,
    );
    let mut line = String::new();
    server.output.read_line(&mut line).unwrap();
    let event: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        event["request"],
        json!({"action":"start_stream","game_id":"registered-id","quality":"saver"})
    );
    assert_eq!(
        server.parent(json!({"action":"client_claim","id":event["id"]}))["ok"],
        true
    );
    assert_eq!(
        server.parent(json!({"action":"client_complete","id":event["id"],"ok":false,"error":"window_not_found"}))["ok"],
        true
    );
    let response = waiting.join().unwrap();
    assert_eq!(response.status, 409);
    assert_eq!(
        serde_json::from_str::<Value>(&response.body).unwrap(),
        json!({"error":"window_not_found"})
    );

    let pending = send("/api/games", r#"{"offset":0}"#);
    let mut line = String::new();
    server.output.read_line(&mut line).unwrap();
    let event: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        server.parent(json!({"action":"revoke","id":device_id}))["ok"],
        true
    );
    assert_eq!(
        server.parent(json!({"action":"client_claim","id":event["id"]}))["ok"],
        false
    );
    assert_eq!(pending.join().unwrap().status, 409);
    let mut headers = trusted_headers();
    headers.push(("Cookie", &cookie));
    assert_eq!(
        request(port, "/api/games", &headers, r#"{"offset":0}"#).status,
        401
    );
    server.stop(&[&pin, cookie.split_once('=').unwrap().1]);
    let db = rusqlite::Connection::open(directory.path().join("devices.sqlite3")).unwrap();
    let mut query = db
        .prepare("SELECT detail FROM device_events WHERE kind = 'operation' ORDER BY id")
        .unwrap();
    let operations: Vec<Value> = query
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(|detail| serde_json::from_str(&detail.unwrap()).unwrap())
        .collect();
    // Reads are not recorded, nor is waiting for the game's window, which the client retries.
    assert_eq!(
        operations,
        [
            json!({"action":"launch","game_id":"registered-id","result":"ok"}),
            json!({"action":"terminate_game","game_id":"registered-id","result":"ok"}),
            json!({"action":"close_game","target_id":"target","game_id":"registered-id","result":"ok"}),
            json!({"action":"terminate","target_id":"target","result":"ok"}),
        ]
    );
}

/// Headers of a request that a hub sends through Tailscale Serve from its own node.
fn hub_headers(protocol: &'static str) -> Vec<(&'static str, &'static str)> {
    vec![
        ("Host", HOST),
        ("Origin", ORIGIN),
        ("X-Forwarded-Proto", "https"),
        ("X-Forwarded-For", "100.64.0.7"),
        ("Content-Type", "application/json"),
        ("Primula-Protocol", protocol),
    ]
}

#[test]
fn hubs_pair_with_a_hub_pin_and_use_games_with_their_credential() {
    let directory = tempfile::tempdir().unwrap();
    let assets = directory.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    for (name, body) in [
        ("remote.html", "client"),
        ("remote.js", "script"),
        ("remote.css", "style"),
    ] {
        std::fs::write(assets.join(name), body).unwrap();
    }
    add_pwa_assets(&assets);
    let mut server = TestServer::start_mode(
        &directory.path().join("devices.sqlite3"),
        "--tailscale-pairing-server",
        &[assets.to_str().unwrap()],
    );
    let (_, phone_cookie, _) = pair_test_device(&mut server);
    let phone_token = phone_cookie.split_once('=').unwrap().1.to_owned();

    // Only a relay is managed from another PC: Primula manages its own remote.
    let admin = server.parent(json!({ "action": "begin", "kind": "admin" }));
    assert_eq!(admin["ok"], false);
    for (path, body) in [
        ("/api/admin/pair", json!({ "pin": "000000", "name": "PC" })),
        ("/api/admin", json!({ "action": "list" })),
    ] {
        assert_eq!(
            request(server.port, path, &hub_headers("1"), &body.to_string()).status,
            404
        );
    }

    let begin = server.parent(json!({ "action": "begin", "kind": "hub" }));
    let pin = begin["data"]["pin"].as_str().unwrap().to_owned();
    let body = json!({ "pin": pin, "name": "PC" }).to_string();
    let mismatch = request(server.port, "/api/peer/pair", &hub_headers("0"), &body);
    assert_eq!(mismatch.status, 409);
    assert_eq!(
        serde_json::from_str::<Value>(&mismatch.body).unwrap(),
        json!({ "error": "protocol_mismatch", "protocol": 1 })
    );
    // A phone cannot use a hub's PIN.
    assert_eq!(
        request(server.port, "/api/pair", &trusted_headers(), &body).status,
        403
    );
    let paired = request(server.port, "/api/peer/pair", &hub_headers("1"), &body);
    assert_eq!(paired.status, 200);
    assert!(paired.header("set-cookie").is_none());
    let paired: Value = serde_json::from_str(&paired.body).unwrap();
    assert_eq!(paired["device"]["kind"], "hub");
    let token = paired["token"].as_str().unwrap().to_owned();
    let devices = server.parent(json!({ "action": "list" }));
    let kinds: Vec<&str> = devices["data"]["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|device| device["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["hub", "device"]);

    let bearer = format!("Bearer {token}");
    let hub = |protocol: &'static str, authorization: &str| {
        let mut headers = hub_headers(protocol);
        headers.push(("Authorization", authorization));
        request(server.port, "/api/games/status", &headers, "{}").status
    };
    assert_eq!(hub("2", &bearer), 409);
    assert_eq!(hub("1", "Bearer 0123"), 401);
    // A phone's credential does not work as a hub's, nor a hub's as a phone's.
    assert_eq!(hub("1", &format!("Bearer {phone_token}")), 401);
    let mut headers = trusted_headers();
    let hub_cookie = format!("__Host-primula_device={token}");
    headers.push(("Cookie", &hub_cookie));
    assert_eq!(
        request(server.port, "/api/games/status", &headers, "{}").status,
        401
    );
    // The credential is bound to the hub's node.
    let mut headers = trusted_headers();
    headers.push(("Primula-Protocol", "1"));
    headers.push(("Authorization", &bearer));
    assert_eq!(
        request(server.port, "/api/games/status", &headers, "{}").status,
        401
    );
    let mut headers = hub_headers("1");
    headers.push(("Authorization", &bearer));
    // A hub's requests are for this PC's games, not passed on to the PCs this one is a hub of.
    let peer_game = request(
        server.port,
        "/api/games/launch",
        &headers,
        r#"{"gameId":"peer:0123:game-1"}"#,
    );
    assert_eq!(peer_game.status, 409);
    assert!(peer_game.body.contains("peer_game"));
    // Only a hub reads the stream this way: a device has it with its session.
    let stream = request(server.port, "/api/peer/stream", &headers, "{}");
    assert_eq!(stream.status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&stream.body).unwrap(),
        json!({
            "streamAvailable": false, "streamEndReason": null, "streamIdle": false,
            "streamId": null, "switchedStreamIds": []
        })
    );
    let mut headers = trusted_headers();
    headers.push(("Primula-Protocol", "1"));
    headers.push(("Cookie", &phone_cookie));
    assert_eq!(
        request(server.port, "/api/peer/stream", &headers, "{}").status,
        401
    );

    let port = server.port;
    let send = |path: &'static str, body: &'static str| {
        let bearer = bearer.clone();
        std::thread::spawn(move || {
            let mut headers = hub_headers("1");
            headers.push(("Authorization", &bearer));
            request(port, path, &headers, body)
        })
    };
    for (path, body, expected, reply) in [
        (
            "/api/games",
            r#"{"offset":20}"#,
            json!({"action":"games","offset":20}),
            json!({"games": [], "more": false, "streamGameId": null}),
        ),
        (
            "/api/games/status",
            "{}",
            json!({"action":"game_status"}),
            json!({"runningGameIds":[],"uncertainGameIds":[],"incomplete":false,"streamGameId":null}),
        ),
        (
            "/api/games/thumbnail",
            r#"{"gameId":"registered-id"}"#,
            json!({"action":"thumbnail","game_id":"registered-id"}),
            json!({"image":null}),
        ),
        (
            "/api/games/launch",
            r#"{"gameId":"registered-id"}"#,
            json!({"action":"launch","game_id":"registered-id"}),
            json!({"gameId":"registered-id"}),
        ),
    ] {
        let response = send(path, body);
        let mut line = String::new();
        assert_ne!(server.output.read_line(&mut line).unwrap(), 0);
        let event: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(event["event"], "client_request");
        assert_eq!(event["request"], expected);
        assert_eq!(
            server.parent(json!({"action":"client_claim","id":event["id"]}))["ok"],
            true
        );
        assert_eq!(
            server.parent(
                json!({"action":"client_complete","id":event["id"],"ok":true,"data":reply.clone()})
            )["ok"],
            true
        );
        let response = response.join().unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(
            serde_json::from_str::<Value>(&response.body).unwrap(),
            reply
        );
    }
    // A hub does not show up as a device connecting to the PC.
    assert!(server.connected_devices.iter().all(|name| name != "PC"));
    server.stop(&[&token, &pin]);
}

#[test]
fn peers_are_validated_before_pairing_and_listed_with_their_status() {
    let directory = tempfile::tempdir().unwrap();
    let mut server = TestServer::start(&directory.path().join("devices.sqlite3"));
    for (origin, error) in [
        ("http://pc.example.ts.net", "peer_invalid_origin"),
        ("https://pc.example.com", "peer_invalid_origin"),
        ("https://pc.example.ts.net/path", "peer_invalid_origin"),
        (ORIGIN, "peer_is_self"),
        ("https://PRIMULA.example.ts.net:443/", "peer_is_self"),
    ] {
        assert_eq!(
            server.parent(json!({ "action": "add_peer", "origin": origin, "pin": "123456" })),
            json!({ "ok": false, "error": error }),
            "{origin}"
        );
    }
    assert_eq!(
        server.parent(json!({ "action": "list_peers" })),
        json!({ "ok": true, "data": { "peers": [] } })
    );
    assert_eq!(
        server.parent(json!({ "action": "remove_peer", "id": "missing" })),
        json!({ "ok": false, "error": "Peer not found" })
    );
    server.stop(&[]);
}

/// Answers the next request the server passes to Primula, checking what it asks for.
fn answer_client_request(server: &mut TestServer, expected: Value, reply: Value) {
    let event = loop {
        let mut line = String::new();
        assert_ne!(server.output.read_line(&mut line).unwrap(), 0);
        let event: Value = serde_json::from_str(&line).unwrap();
        if event != json!({ "event": "peer_games_changed" }) {
            break event;
        }
        server.peer_game_changes += 1;
    };
    assert_eq!(event["event"], "client_request");
    assert_eq!(event["request"], expected);
    assert_eq!(
        server.parent(json!({"action":"client_claim","id":event["id"]}))["ok"],
        true
    );
    assert_eq!(
        server.parent(json!({"action":"client_complete","id":event["id"],"ok":true,"data":reply}))
            ["ok"],
        true
    );
}

#[test]
fn the_game_list_goes_on_to_other_pcs_and_reports_those_that_do_not_answer() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("devices.sqlite3");
    let assets = directory.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    for (name, body) in [
        ("remote.html", "client"),
        ("remote.js", "script"),
        ("remote.css", "style"),
    ] {
        std::fs::write(assets.join(name), body).unwrap();
    }
    add_pwa_assets(&assets);
    let mut server = TestServer::start_mode(
        &database,
        "--tailscale-pairing-server",
        &[assets.to_str().unwrap()],
    );
    let (_, cookie, _) = pair_test_device(&mut server);
    // A PC paired earlier, which does not answer: nothing serves its address.
    let peer_id = "0123456789abcdef0123456789abcdef";
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute(
            "INSERT INTO remote_peers (id, name, origin, token) VALUES (?1, 'pc-b', 'https://pc-b.invalid.ts.net', 'token')",
            [peer_id],
        )
        .unwrap();
    let port = server.port;
    let send = |path: &'static str, body: String| {
        let cookie = cookie.clone();
        std::thread::spawn(move || {
            let mut headers = trusted_headers();
            headers.push(("Cookie", &cookie));
            request(port, path, &headers, &body)
        })
    };
    let body = |response: std::thread::JoinHandle<HttpResponse>| {
        let response = response.join().unwrap();
        (
            response.status,
            serde_json::from_str::<Value>(&response.body).unwrap(),
        )
    };

    let page = send("/api/games", json!({ "offset": 0 }).to_string());
    answer_client_request(
        &mut server,
        json!({ "action": "games", "offset": 0 }),
        json!({ "games": [{ "gameId": "game-1" }], "more": false, "streamGameId": "game-1" }),
    );
    assert_eq!(
        body(page),
        (
            200,
            json!({
                "games": [{ "gameId": "game-1", "pc": { "name": "primula" } }],
                "more": true,
                "streamGameId": "game-1",
                "nextSource": peer_id,
            })
        )
    );
    assert_eq!(
        body(send(
            "/api/games",
            json!({ "offset": 0, "source": peer_id }).to_string()
        )),
        (
            200,
            json!({
                "games": [],
                "more": false,
                "streamGameId": null,
                "sourceError": { "name": "pc-b", "error": "peer_unreachable" },
            })
        )
    );
    assert_eq!(
        body(send(
            "/api/games",
            json!({ "offset": 0, "source": "removed" }).to_string()
        )),
        (
            200,
            json!({ "games": [], "more": false, "streamGameId": null })
        )
    );

    let status = send("/api/games/status", "{}".to_owned());
    let local = json!({"runningGameIds":["game-1"],"uncertainGameIds":[],"incomplete":false,"streamGameId":null});
    answer_client_request(
        &mut server,
        json!({ "action": "game_status" }),
        local.clone(),
    );
    assert_eq!(body(status), (200, local));

    let peer_game = format!("peer:{peer_id}:game-2");
    assert_eq!(
        body(send(
            "/api/games/thumbnail",
            json!({ "gameId": peer_game }).to_string()
        )),
        (409, json!({ "error": "peer_unreachable" }))
    );
    assert_eq!(
        body(send(
            "/api/games/thumbnail",
            json!({ "gameId": "peer:fedcba9876543210fedcba9876543210:game-2" }).to_string()
        )),
        (409, json!({ "error": "peer_not_found" }))
    );
    // Actions for games on other PCs go to those PCs, never to this PC's Primula.
    for (path, request) in [
        ("/api/games/launch", json!({ "gameId": peer_game })),
        ("/api/games/terminate", json!({ "gameId": peer_game })),
        ("/api/stream/prepare", json!({ "gameId": peer_game })),
        (
            "/api/stream/start",
            json!({ "gameId": peer_game, "quality": "standard" }),
        ),
    ] {
        assert_eq!(
            body(send(path, request.to_string())),
            (409, json!({ "error": "peer_unreachable" })),
            "{path}"
        );
    }
    // The next request Primula sees is this one, not one of the refused ones.
    let thumbnail = send(
        "/api/games/thumbnail",
        json!({ "gameId": "game-1" }).to_string(),
    );
    answer_client_request(
        &mut server,
        json!({ "action": "thumbnail", "game_id": "game-1" }),
        json!({ "image": null }),
    );
    assert_eq!(body(thumbnail), (200, json!({ "image": null })));
    server.stop(&[]);
}

/// Where the hub in `a_hub_passes_actions_and_signalling_on_to_the_pc_that_has_the_game` reaches
/// the other PC, as Tailscale Serve would.
const PEER_ORIGIN: &str = "https://pc-b.example.ts.net";

#[test]
fn a_hub_passes_actions_and_signalling_on_to_the_pc_that_has_the_game() {
    let directory = tempfile::tempdir().unwrap();
    let assets = directory.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    for (name, body) in [
        ("remote.html", "client"),
        ("remote.js", "script"),
        ("remote.css", "style"),
    ] {
        std::fs::write(assets.join(name), body).unwrap();
    }
    add_pwa_assets(&assets);
    let assets = assets.to_str().unwrap();
    let mut peer = TestServer::start_with(
        &directory.path().join("peer.sqlite3"),
        "--tailscale-pairing-synthetic-check",
        PEER_ORIGIN,
        &[assets],
        &[],
    );
    let peer_base = format!("http://127.0.0.1:{}", peer.port);
    let mut hub = TestServer::start_with(
        &directory.path().join("hub.sqlite3"),
        "--tailscale-pairing-server",
        ORIGIN,
        &[assets],
        &[("PRIMULA_PEER_BASE", &peer_base)],
    );
    let begin = peer.parent(json!({ "action": "begin", "kind": "hub" }));
    let pin = begin["data"]["pin"].as_str().unwrap().to_owned();
    let added = hub.parent(json!({ "action": "add_peer", "origin": PEER_ORIGIN, "pin": pin }));
    assert_eq!(added["ok"], true, "{added}");
    let peer_id = added["data"]["peer"]["id"].as_str().unwrap().to_owned();
    let (_, cookie, phone) = pair_test_device(&mut hub);

    let port = hub.port;
    let send = |path: &'static str, body: Value| {
        let cookie = cookie.clone();
        std::thread::spawn(move || {
            let mut headers = trusted_headers();
            headers.push(("Cookie", &cookie));
            let response = request(port, path, &headers, &body.to_string());
            let body = serde_json::from_str::<Value>(&response.body).unwrap_or(Value::Null);
            (response.status, body)
        })
    };
    let session = || {
        let mut headers = trusted_headers();
        headers.push(("Cookie", &cookie));
        serde_json::from_str::<Value>(&request(port, "/api/session", &headers, "{}").body).unwrap()
    };
    let game = format!("peer:{peer_id}:game-2");

    // Primula on the hub shows the details of a game as the other PC gives them.
    let details = std::thread::scope(|scope| {
        let details = scope.spawn(|| {
            hub.parent(json!({
                "action": "peer_game_details", "peer_id": peer_id, "game_id": "game-2",
                "date": "2026-01-30"
            }))
        });
        answer_client_request(
            &mut peer,
            json!({ "action": "game_details", "game_id": "game-2", "date": "2026-01-30" }),
            json!({ "totalPlaytimeSeconds": 60 }),
        );
        details.join().unwrap()
    });
    assert_eq!(details["data"], json!({ "totalPlaytimeSeconds": 60 }));

    // So does the icon of a game, for a shortcut to it.
    let icon = std::thread::scope(|scope| {
        let icon = scope.spawn(|| {
            hub.parent(json!({
                "action": "peer_game_icon", "peer_id": peer_id, "game_id": "game-2"
            }))
        });
        answer_client_request(
            &mut peer,
            json!({ "action": "game_icon", "game_id": "game-2" }),
            json!({ "icon": "AAABAA==" }),
        );
        icon.join().unwrap()
    });
    assert_eq!(icon["data"], json!({ "icon": "AAABAA==" }));

    // Preparing the stream of a game on the other PC makes it the PC the phone watches.
    let prepared = send(
        "/api/stream/prepare",
        json!({ "gameId": game, "confirmation": null }),
    );
    answer_client_request(
        &mut peer,
        json!({ "action": "prepare_stream", "game_id": "game-2", "confirmation": null, "quality": null }),
        json!({ "status": "ready" }),
    );
    assert_eq!(
        prepared.join().unwrap(),
        (200, json!({ "status": "ready" }))
    );
    assert_eq!(session()["streamAvailable"], false);
    // The other PC refuses this before its Primula sees it: the phone does not watch yet.
    assert_eq!(
        send("/api/game/volume", json!({})).join().unwrap(),
        (409, json!({ "error": "not_viewing" }))
    );

    assert_eq!(
        peer.parent(json!({ "action": "start_synthetic" }))["ok"],
        true
    );
    let stream = session();
    assert_eq!(stream["streamAvailable"], true);
    // Opening the remote does not wait for the other PC, which may be off.
    let (status, opened) = send("/api/session", json!({ "skipPeer": true }))
        .join()
        .unwrap();
    assert_eq!(status, 200);
    assert_eq!(opened["streamPending"], true);
    assert_eq!(opened["streamAvailable"], false);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut viewer = runtime.block_on(async {
        let mut socket_request = websocket_request(hub.port, &cookie);
        socket_request.headers_mut().insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_static("primula-v1"),
        );
        let (mut viewer, response) = connect_async(socket_request).await.unwrap();
        assert_eq!(
            response.headers()[header::SEC_WEBSOCKET_PROTOCOL],
            "primula-v1"
        );
        let identity: Value =
            serde_json::from_str(viewer.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(identity["type"], "primulaSession");
        assert_eq!(identity["streamId"], stream["streamId"]);
        viewer
    });

    // Watching through the hub, the phone controls the game on the other PC.
    let volume = send("/api/game/volume", json!({}));
    answer_client_request(
        &mut peer,
        json!({ "action": "game_volume" }),
        json!({ "gameId": "game-2", "percent": 50, "muted": false }),
    );
    assert_eq!(
        volume.join().unwrap(),
        (
            200,
            json!({ "gameId": game, "percent": 50, "muted": false })
        )
    );
    let status = send("/api/games/status", json!({}));
    answer_client_request(
        &mut hub,
        json!({ "action": "game_status" }),
        json!({"runningGameIds":["game-1"],"uncertainGameIds":[],"incomplete":false,"streamGameId":"game-1"}),
    );
    answer_client_request(
        &mut peer,
        json!({ "action": "game_status" }),
        json!({"runningGameIds":["game-2"],"uncertainGameIds":[],"incomplete":false,"streamGameId":"game-2"}),
    );
    assert_eq!(
        status.join().unwrap(),
        (
            200,
            json!({
                "runningGameIds": ["game-1", game],
                "uncertainGameIds": [],
                "incomplete": false,
                "streamGameId": game,
            })
        )
    );

    // The list names the stream on the other PC's page, not this PC's.
    let page = send("/api/games", json!({ "offset": 0 }));
    answer_client_request(
        &mut hub,
        json!({ "action": "games", "offset": 0 }),
        json!({ "games": [], "more": false, "streamGameId": "game-1" }),
    );
    assert_eq!(
        page.join().unwrap(),
        (
            200,
            json!({ "games": [], "more": true, "streamGameId": null, "nextSource": peer_id })
        )
    );
    let page = send("/api/games", json!({ "offset": 0, "source": peer_id }));
    answer_client_request(
        &mut peer,
        json!({ "action": "games", "offset": 0 }),
        json!({ "games": [{ "gameId": "game-2", "running": true }], "more": false, "streamGameId": "game-2" }),
    );
    assert_eq!(
        page.join().unwrap(),
        (
            200,
            json!({
                "games": [{ "gameId": game, "running": true, "pc": { "name": "pc-b" } }],
                "more": false,
                "streamGameId": game,
            })
        )
    );

    // Preparing a game on the hub itself turns the phone back to the hub's stream.
    let prepared = send(
        "/api/stream/prepare",
        json!({ "gameId": "game-1", "confirmation": null }),
    );
    answer_client_request(
        &mut hub,
        json!({ "action": "prepare_stream", "game_id": "game-1", "confirmation": null, "quality": null }),
        json!({ "status": "ready" }),
    );
    assert_eq!(
        prepared.join().unwrap(),
        (200, json!({ "status": "ready" }))
    );
    assert_eq!(session()["streamAvailable"], false);

    // Removing the phone ends its signalling on the other PC too.
    assert_eq!(
        hub.parent(json!({ "action": "revoke", "id": phone }))["ok"],
        true
    );
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(Ok(message)) = viewer.next().await {
                if message.is_close() {
                    break;
                }
            }
        })
        .await
        .unwrap();
    });
    // Primula on the hub heard that the games on the other PC changed: it read them again.
    assert!(hub.peer_game_changes > 0);
    hub.stop(&[&cookie]);
    peer.stop(&[&pin]);
}

#[test]
fn pairing_server_works_without_a_game_and_keeps_registered_devices() {
    let directory = tempfile::tempdir().unwrap();
    let assets = directory.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    for (name, body) in [
        ("remote.html", "client"),
        ("remote.js", "script"),
        ("remote.css", "style"),
    ] {
        std::fs::write(assets.join(name), body).unwrap();
    }
    add_pwa_assets(&assets);
    let path = directory.path().join("devices.sqlite3");
    let mut server = TestServer::start_mode(
        &path,
        "--tailscale-pairing-server",
        &[assets.to_str().unwrap()],
    );
    assert_eq!(
        server.parent(json!({ "action": "stream_status" }))["data"],
        json!({ "active": false, "error": null, "quality": null })
    );
    assert_eq!(
        server.parent(json!({ "action": "start_stream", "hwnd": 0, "pid": 0 }))["ok"],
        false
    );
    assert_eq!(
        server.parent(json!({ "action": "start_synthetic" }))["ok"],
        false
    );
    assert_eq!(
        server.parent(json!({ "action": "stop_stream" }))["ok"],
        true
    );
    assert_eq!(
        request_method(
            server.port,
            "GET",
            "/",
            &[("Host", HOST), ("X-Forwarded-Proto", "https")],
            ""
        )
        .status,
        200
    );
    assert_eq!(
        request(server.port, "/api/session", &trusted_headers(), "{}").status,
        401
    );
    let pin_response = server.parent(json!({ "action": "begin" }));
    let pin = pin_response["data"]["pin"].as_str().unwrap();
    let paired = request(
        server.port,
        "/api/pair",
        &trusted_headers(),
        &json!({ "pin": pin, "name": "Phone" }).to_string(),
    );
    assert_eq!(paired.status, 200);
    let body: Value = serde_json::from_str(&paired.body).unwrap();
    assert_eq!(body["streamAvailable"], false);
    let cookie = paired
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let token = cookie.split_once('=').unwrap().1;
    let device_id = body["device"]["id"].as_str().unwrap();
    let mut headers = trusted_headers();
    headers.push(("Cookie", &cookie));
    let session = request(server.port, "/api/session", &headers, "{}");
    assert_eq!(session.status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&session.body).unwrap()["streamAvailable"],
        false
    );
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let error = connect_async(websocket_request(server.port, &cookie)).await.unwrap_err();
        assert!(matches!(error,
            gst_plugin_webrtc_signalling::server::async_tungstenite::tungstenite::Error::Http(response)
                if response.status().as_u16() == 503
        ));
    });
    server.stop(&[pin, token]);

    let mut server = TestServer::start_mode(
        &path,
        "--tailscale-pairing-server",
        &[assets.to_str().unwrap()],
    );
    assert_eq!(
        request(server.port, "/api/session", &headers, "{}").status,
        200
    );
    assert_eq!(
        server.parent(json!({ "action": "revoke", "id": device_id }))["ok"],
        true
    );
    assert_eq!(
        request(server.port, "/api/session", &headers, "{}").status,
        401
    );
    // Only the visit after the restart is a new connection; pairing happens at the PC.
    assert_eq!(server.connected_devices, ["Phone"]);
    server.stop(&[token]);
    let db = rusqlite::Connection::open(&path).unwrap();
    let mut query = db
        .prepare("SELECT severity, kind, device_id, source FROM device_events ORDER BY id")
        .unwrap();
    let events: Vec<(String, String, Option<String>, String)> = query
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let device = Some(device_id.to_owned());
    let tailnet = "100.64.0.5".to_owned();
    assert_eq!(
        events,
        [
            (
                "info".to_owned(),
                "pin_issued".to_owned(),
                None,
                "pc".to_owned()
            ),
            (
                "info".to_owned(),
                "paired".to_owned(),
                device.clone(),
                tailnet.clone()
            ),
            (
                "info".to_owned(),
                "connected".to_owned(),
                device.clone(),
                tailnet.clone()
            ),
            (
                "info".to_owned(),
                "revoked".to_owned(),
                device,
                "pc".to_owned()
            ),
            (
                "warning".to_owned(),
                "invalid_credential".to_owned(),
                None,
                tailnet
            ),
        ]
    );
}

#[test]
#[ignore = "takes over 60 seconds to verify managed server lifetime"]
fn pairing_server_remains_available_past_diagnostic_limit() {
    let directory = tempfile::tempdir().unwrap();
    let assets = directory.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    for (name, body) in [
        ("remote.html", "client"),
        ("remote.js", "script"),
        ("remote.css", "style"),
    ] {
        std::fs::write(assets.join(name), body).unwrap();
    }
    add_pwa_assets(&assets);
    let path = directory.path().join("devices.sqlite3");
    let mut server = TestServer::start_mode(
        &path,
        "--tailscale-pairing-server",
        &[assets.to_str().unwrap()],
    );
    std::thread::sleep(Duration::from_secs(62));
    let (pin, cookie, _) = pair_test_device(&mut server);
    let mut headers = trusted_headers();
    headers.push(("Cookie", &cookie));
    assert_eq!(
        request(server.port, "/api/session", &headers, "{}").status,
        200
    );
    server.stop(&[&pin, cookie.split_once('=').unwrap().1]);
}

fn websocket_request(
    port: u16,
    cookie: &str,
) -> gst_plugin_webrtc_signalling::server::async_tungstenite::tungstenite::http::Request<()> {
    let url = format!("ws://127.0.0.1:{port}/ws");
    let mut request = url.as_str().into_client_request().unwrap();
    let headers = request.headers_mut();
    headers.insert(header::HOST, HeaderValue::from_static(HOST));
    headers.insert(header::ORIGIN, HeaderValue::from_static(ORIGIN));
    headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
    headers.insert(header::COOKIE, HeaderValue::from_str(cookie).unwrap());
    request
}

async fn wait_for_producer(port: u16, cookie: &str) {
    let url = format!("ws://127.0.0.1:{port}/ws");
    let mut request = url.as_str().into_client_request().unwrap();
    let headers = request.headers_mut();
    headers.insert(header::HOST, HeaderValue::from_static(HOST));
    headers.insert(header::ORIGIN, HeaderValue::from_static(ORIGIN));
    headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
    headers.insert(header::COOKIE, HeaderValue::from_str(cookie).unwrap());
    let (mut listener, _) = connect_async(request).await.unwrap();
    let welcome = listener.next().await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(welcome.to_text().unwrap()).unwrap()["type"],
        "welcome"
    );
    listener
        .send(Message::text(
            r#"{"type":"setPeerStatus","roles":["listener"]}"#,
        ))
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        assert!(
            tokio::time::Instant::now() < deadline,
            "producer did not register"
        );
        listener
            .send(Message::text(r#"{"type":"list"}"#))
            .await
            .unwrap();
        let message = tokio::time::timeout(Duration::from_secs(3), listener.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if !message.is_text() {
            continue;
        }
        let message: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
        if message["type"] == "list"
            && message["producers"]
                .as_array()
                .is_some_and(|peers| !peers.is_empty())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    listener.close(None).await.unwrap();
}

struct TestPipeline(gst::Pipeline);

impl Drop for TestPipeline {
    fn drop(&mut self) {
        if let Err(error) = self.0.set_state(gst::State::Null) {
            eprintln!("Failed to stop receiver: {error}");
        }
    }
}

fn receiver(port: u16, cookie: &str) -> (TestPipeline, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    gst::init().unwrap();
    let pipeline = gst::parse::launch(
        "webrtcsrc name=receiver connect-to-first-producer=true stun-server=\"\" \
         receiver.video_0 ! queue ! video/x-raw ! fakesink name=video_check signal-handoffs=true sync=false \
         receiver.audio_0 ! queue ! audio/x-raw ! fakesink name=audio_check signal-handoffs=true sync=false",
    )
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let pipeline = TestPipeline(pipeline);
    let receiver = pipeline.0.by_name("receiver").unwrap();
    let signaller = receiver.property::<gst::glib::Object>("signaller");
    signaller.set_property("uri", format!("ws://127.0.0.1:{port}/ws"));
    signaller.set_property(
        "headers",
        gst::Structure::builder("headers")
            .field("Host", HOST)
            .field("Origin", ORIGIN)
            .field("X-Forwarded-Proto", "https")
            .field("Cookie", cookie)
            .build(),
    );
    let video = Arc::new(AtomicUsize::new(0));
    let audio = Arc::new(AtomicUsize::new(0));
    for (name, count) in [
        ("video_check", video.clone()),
        ("audio_check", audio.clone()),
    ] {
        pipeline
            .0
            .by_name(name)
            .unwrap()
            .connect("handoff", false, move |_| {
                count.fetch_add(1, Ordering::Relaxed);
                None
            });
    }
    (pipeline, video, audio)
}

fn wait_for_media(pipeline: &gst::Pipeline, video: &AtomicUsize, audio: &AtomicUsize) {
    let bus = pipeline.bus().unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while video.load(Ordering::Relaxed) < 10 || audio.load(Ordering::Relaxed) < 10 {
        assert!(
            Instant::now() < deadline,
            "media reception timed out: video={} audio={}",
            video.load(Ordering::Relaxed),
            audio.load(Ordering::Relaxed)
        );
        if let Some(message) = bus.timed_pop_filtered(
            gst::ClockTime::from_mseconds(100),
            &[gst::MessageType::Error, gst::MessageType::Eos],
        ) {
            panic!("receiver stopped: {message:?}");
        }
    }
}

#[test]
fn another_viewer_requires_confirmation_and_receives_switch_notice() {
    let directory = tempfile::tempdir().unwrap();
    let mut server = TestServer::start_mode(
        &directory.path().join("devices.sqlite3"),
        "--tailscale-managed-synthetic-check",
        &[],
    );
    let (pin_a, cookie_a, _) = pair_test_device(&mut server);
    let (pin_b, cookie_b, device_b) = pair_test_device(&mut server);
    assert_eq!(
        server.parent(json!({ "action": "start_synthetic" }))["ok"],
        true
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut socket_request = websocket_request(server.port, &cookie_a);
        socket_request.headers_mut().insert(header::SEC_WEBSOCKET_PROTOCOL, HeaderValue::from_static("primula-v1"));
        let (mut viewer, response) = connect_async(socket_request).await.unwrap();
        assert_eq!(response.headers()[header::SEC_WEBSOCKET_PROTOCOL], "primula-v1");
        let identity: Value = serde_json::from_str(viewer.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(identity["type"], "primulaSession");
        let stream_id = identity["streamId"].as_str().unwrap();
        let pending = server.parent(json!({ "action": "stop_stream_for_switch", "device_id": device_b }));
        assert_eq!(pending["data"]["status"], "confirmation_required");
        let confirmation = pending["data"]["confirmation"].as_str().unwrap();
        assert_eq!(server.stream_ends, 0);
        let switched = server.parent(json!({ "action": "stop_stream_for_switch", "device_id": device_b, "confirmation": confirmation }));
        assert_eq!(switched["data"]["status"], "stopped");
        assert_eq!(server.stream_ends, 1);
        let notice = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(Ok(message)) = viewer.next().await {
                if message.is_text() {
                    let value: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                    if value["type"] == "primulaStreamEnded" { return value; }
                }
            }
            panic!("switch notice was not delivered");
        }).await.unwrap();
        assert_eq!(notice["reason"], "switched");
        assert_eq!(server.parent(json!({ "action": "start_synthetic" }))["ok"], true);
        let mut headers = trusted_headers();
        headers.push(("Cookie", &cookie_a));
        let status: Value = serde_json::from_str(&request(server.port, "/api/session", &headers, "{}").body).unwrap();
        assert!(status["switchedStreamIds"].as_array().unwrap().iter().any(|id| id == stream_id));
    });
    server.stop(&[
        &pin_a,
        &pin_b,
        cookie_a.split_once('=').unwrap().1,
        cookie_b.split_once('=').unwrap().1,
    ]);
}

#[test]
fn managed_stream_restarts_without_restarting_authenticated_server() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.sqlite3");
    let mut server = TestServer::start_mode(&path, "--tailscale-managed-synthetic-check", &[]);
    let (pin, cookie, _) = pair_test_device(&mut server);
    let token = cookie.split_once('=').unwrap().1;
    let mut headers = trusted_headers();
    headers.push(("Cookie", &cookie));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    for iteration in 0..2 {
        assert_eq!(
            serde_json::from_str::<Value>(
                &request(server.port, "/api/session", &headers, "{}").body
            )
            .unwrap()["streamAvailable"],
            false
        );
        assert_eq!(
            server.parent(json!({ "action": "start_synthetic" }))["ok"],
            true
        );
        assert_eq!(
            server.parent(json!({ "action": "stream_status" }))["data"],
            json!({ "active": true, "error": null, "quality": "standard" })
        );
        assert_eq!(
            server.parent(json!({ "action": "start_synthetic" }))["ok"],
            false
        );
        assert_eq!(
            serde_json::from_str::<Value>(
                &request(server.port, "/api/session", &headers, "{}").body
            )
            .unwrap()["streamAvailable"],
            true
        );
        runtime.block_on(wait_for_producer(server.port, &cookie));
        let (pipeline, video, audio) = receiver(server.port, &cookie);
        pipeline.0.set_state(gst::State::Playing).unwrap();
        wait_for_media(&pipeline.0, &video, &audio);
        runtime.block_on(async {
            let (mut socket, _) = connect_async(websocket_request(server.port, &cookie))
                .await
                .unwrap();
            socket.next().await.unwrap().unwrap();
            assert_eq!(
                server.parent(json!({ "action": "stop_stream" }))["ok"],
                true
            );
            assert_eq!(server.stream_ends, iteration + 1);
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(Ok(message)) = socket.next().await {
                    if message.is_close() {
                        break;
                    }
                }
            })
            .await
            .unwrap();
        });
        drop(pipeline);
        assert_eq!(
            server.parent(json!({ "action": "stream_status" }))["data"],
            json!({ "active": false, "error": null, "quality": null }),
            "iteration {iteration}"
        );
        assert_eq!(
            request(server.port, "/api/session", &headers, "{}").status,
            200
        );
    }
    assert_eq!(
        server.parent(json!({ "action": "start_synthetic" }))["ok"],
        true
    );
    runtime.block_on(async {
        let (mut socket, _) = connect_async(websocket_request(server.port, &cookie))
            .await
            .unwrap();
        socket.next().await.unwrap().unwrap();
        server.stop(&[&pin, token]);
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(Ok(message)) = socket.next().await {
                if message.is_close() {
                    break;
                }
            }
        })
        .await
        .unwrap();
    });
}

#[cfg(windows)]
fn attach_input_channel(pipeline: &gst::Pipeline) -> std::sync::mpsc::Receiver<WebRTCDataChannel> {
    let signaller = pipeline
        .by_name("receiver")
        .unwrap()
        .property::<gst::glib::Object>("signaller");
    let (channel_tx, channel_rx) = std::sync::mpsc::channel::<WebRTCDataChannel>();
    signaller.connect("webrtcbin-ready", false, move |values| {
        let webrtcbin = values[2].get::<gst::Element>().unwrap();
        let channel_tx = channel_tx.clone();
        webrtcbin.connect("on-data-channel", false, move |values| {
            let channel = values[1].get::<WebRTCDataChannel>().unwrap();
            if channel.label().as_deref() == Some("primula-input") {
                let _ = channel_tx.send(channel);
            }
            None
        });
        None
    });
    channel_rx
}

#[cfg(windows)]
fn wait_for_input_channel(
    channel_rx: std::sync::mpsc::Receiver<WebRTCDataChannel>,
) -> WebRTCDataChannel {
    let channel = channel_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("input data channel was not received");
    let deadline = Instant::now() + Duration::from_secs(5);
    while channel.ready_state() != WebRTCDataChannelState::Open {
        assert!(Instant::now() < deadline, "input data channel did not open");
        std::thread::sleep(Duration::from_millis(10));
    }
    channel
}

/// Opens signalling as the Primula client does and keeps it open in the background. Returns the
/// viewer token that identifies an input data channel, and a receiver told when the server closes
/// the signalling.
#[cfg(windows)]
fn viewer_session(
    runtime: &tokio::runtime::Runtime,
    port: u16,
    cookie: &str,
) -> (String, std::sync::mpsc::Receiver<()>) {
    let mut request = websocket_request(port, cookie);
    request.headers_mut().insert(
        header::SEC_WEBSOCKET_PROTOCOL,
        HeaderValue::from_static("primula-v1"),
    );
    let (mut socket, hello) = runtime.block_on(async {
        let (mut socket, _) = connect_async(request).await.unwrap();
        let hello = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
        (socket, hello.unwrap().unwrap().unwrap())
    });
    let hello: Value = serde_json::from_str(hello.to_text().unwrap()).unwrap();
    assert_eq!(hello["type"], "primulaSession");
    let (closed_tx, closed) = std::sync::mpsc::channel();
    runtime.spawn(async move {
        while let Some(Ok(message)) = socket.next().await {
            if matches!(message, Message::Close(_)) {
                break;
            }
        }
        let _ = closed_tx.send(());
    });
    (hello["token"].as_str().unwrap().to_owned(), closed)
}

/// Identifies the input data channel as the viewer. Returns the view that input must name, from
/// the dialog state the server sends then, and a receiver of the responses to input.
#[cfg(windows)]
fn identify_input(
    channel: &WebRTCDataChannel,
    viewer: &str,
) -> (u64, std::sync::mpsc::Receiver<Value>) {
    let (response_tx, response_rx) = std::sync::mpsc::channel();
    let (view_tx, view_rx) = std::sync::mpsc::channel();
    channel.connect_on_message_string(move |_, message| {
        let Some(message) = message.and_then(|message| serde_json::from_str::<Value>(message).ok())
        else {
            return;
        };
        if message["type"] == "dialog" {
            let _ = view_tx.send(message["view"].as_u64().unwrap());
        } else if message.get("ok").is_some() {
            let _ = response_tx.send(message);
        }
    });
    channel
        .send_string_full(Some(
            &json!({ "action": "identify", "token": viewer }).to_string(),
        ))
        .unwrap();
    let view = view_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("dialog state was not received after identification");
    (view, response_rx)
}

#[test]
fn pairing_through_proxy_requires_origin_and_persists_until_revoked() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.sqlite3");
    let mut server = TestServer::start(&path);
    let headers = trusted_headers();
    assert_eq!(server.parent(json!({ "action": "unknown" }))["ok"], false);
    assert_eq!(
        request(server.port, "/api/session", &headers, "{}").status,
        401
    );

    let begin = server.parent(json!({ "action": "begin" }));
    let pin = begin["data"]["pin"].as_str().unwrap();
    let pair_body = json!({ "pin": pin, "name": "Phone" }).to_string();
    for invalid_headers in [
        vec![
            ("Host", HOST),
            ("Origin", "https://attacker.example"),
            ("X-Forwarded-Proto", "https"),
            ("Content-Type", "application/json"),
        ],
        vec![
            ("Host", "localhost"),
            ("Origin", ORIGIN),
            ("X-Forwarded-Proto", "https"),
            ("Content-Type", "application/json"),
        ],
        vec![
            ("Host", HOST),
            ("Origin", ORIGIN),
            ("X-Forwarded-Proto", "http"),
            ("Content-Type", "application/json"),
        ],
        vec![
            ("Host", HOST),
            ("X-Forwarded-Proto", "https"),
            ("Content-Type", "application/json"),
        ],
        vec![
            ("Host", HOST),
            ("Origin", ORIGIN),
            ("Origin", ORIGIN),
            ("X-Forwarded-Proto", "https"),
            ("Content-Type", "application/json"),
        ],
    ] {
        assert_eq!(
            request(server.port, "/api/pair", &invalid_headers, &pair_body).status,
            403
        );
    }
    let wrong_pin = if pin == "000000" { "000001" } else { "000000" };
    let incorrect = json!({ "pin": wrong_pin, "name": "Phone" }).to_string();
    assert_eq!(
        request(server.port, "/api/pair", &headers, &incorrect).status,
        403
    );
    let paired = request(server.port, "/api/pair", &headers, &pair_body);
    assert_eq!(paired.status, 200);
    assert_eq!(paired.header("cache-control"), Some("no-store"));
    let set_cookie = paired.header("set-cookie").unwrap();
    assert!(set_cookie.contains("Secure"));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Path=/"));
    assert!(!set_cookie.contains("Domain="));
    let cookie = set_cookie.split(';').next().unwrap();
    let token = cookie.split_once('=').unwrap().1;
    assert!(!paired.body.contains(token));
    assert!(!paired.body.contains(pin));
    let device: Value = serde_json::from_str(&paired.body).unwrap();
    let id = device["device"]["id"].as_str().unwrap();
    assert_eq!(
        request(server.port, "/api/pair", &headers, &pair_body).status,
        403
    );

    let mut authenticated_headers = headers.clone();
    authenticated_headers.push(("Cookie", cookie));
    assert_eq!(
        request(server.port, "/api/session", &authenticated_headers, "{}").status,
        200
    );
    authenticated_headers.push(("Cookie", cookie));
    assert_eq!(
        request(server.port, "/api/session", &authenticated_headers, "{}").status,
        401
    );
    let duplicate = format!("{cookie}; {cookie}");
    let mut duplicate_headers = headers.clone();
    duplicate_headers.push(("Cookie", &duplicate));
    assert_eq!(
        request(server.port, "/api/session", &duplicate_headers, "{}").status,
        401
    );
    assert_eq!(
        request(server.port, "/api/pair", &headers, &"x".repeat(2049)).status,
        413
    );
    server.stop(&[pin, token]);

    let mut server = TestServer::start(&path);
    let mut headers = trusted_headers();
    headers.push(("Cookie", cookie));
    assert_eq!(
        request(server.port, "/api/session", &headers, "{}").status,
        200
    );
    assert_eq!(
        server.parent(json!({ "action": "revoke", "id": id }))["ok"],
        true
    );
    assert_eq!(
        request(server.port, "/api/session", &headers, "{}").status,
        401
    );
    let next = server.parent(json!({ "action": "begin" }));
    let next_pin = next["data"]["pin"].as_str().unwrap();
    let wrong = if next_pin == "000000" {
        "000001"
    } else {
        "000000"
    };
    let incorrect = json!({ "pin": wrong, "name": "Phone" }).to_string();
    for _ in 0..5 {
        assert_eq!(
            request(server.port, "/api/pair", &headers, &incorrect).status,
            403
        );
    }
    let correct = json!({ "pin": next_pin, "name": "Phone" }).to_string();
    assert_eq!(
        request(server.port, "/api/pair", &headers, &correct).status,
        403
    );
    server.stop(&[pin, token, next_pin]);
}

#[test]
fn registered_device_receives_media_and_revocation_ends_signalling() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.sqlite3");
    let mut server = TestServer::start_mode(&path, "--tailscale-synthetic-check", &[]);
    let begin = server.parent(json!({ "action": "begin" }));
    let pin = begin["data"]["pin"].as_str().unwrap();
    let pair_body = json!({ "pin": pin, "name": "Phone" }).to_string();
    let paired = request(server.port, "/api/pair", &trusted_headers(), &pair_body);
    assert_eq!(paired.status, 200);
    let cookie = paired
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let token = cookie.split_once('=').unwrap().1;
    let device: Value = serde_json::from_str(&paired.body).unwrap();
    assert_eq!(device["streamAvailable"], true);
    let id = device["device"]["id"].as_str().unwrap();
    let mut headers = trusted_headers();
    headers.push(("Cookie", cookie));
    let session = request(server.port, "/api/session", &headers, "{}");
    assert_eq!(
        serde_json::from_str::<Value>(&session.body).unwrap()["streamAvailable"],
        true
    );

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let url = format!("ws://127.0.0.1:{}/ws", server.port);
        let make_request = |origin: &str, cookie: Option<&str>, url: &str| {
            let mut request = url.into_client_request().unwrap();
            let headers = request.headers_mut();
            headers.insert(header::HOST, HeaderValue::from_static(HOST));
            headers.insert(header::ORIGIN, HeaderValue::from_str(origin).unwrap());
            headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
            if let Some(cookie) = cookie {
                headers.insert(header::COOKIE, HeaderValue::from_str(cookie).unwrap());
            }
            request
        };
        for (origin, cookie, url, expected) in [
            (ORIGIN, None, url.clone(), 401),
            ("https://attacker.example", Some(cookie), url.clone(), 403),
            (ORIGIN, Some(cookie), format!("{url}?token=bad"), 400),
        ] {
            let error = connect_async(make_request(origin, cookie, &url)).await.unwrap_err();
            match error {
                gst_plugin_webrtc_signalling::server::async_tungstenite::tungstenite::Error::Http(response) => {
                    assert_eq!(response.status().as_u16(), expected);
                }
                other => panic!("unexpected handshake failure: {other}"),
            }
        }
        let (mut forbidden, _) = connect_async(make_request(ORIGIN, Some(cookie), &url)).await.unwrap();
        forbidden.next().await.unwrap().unwrap();
        forbidden.send(Message::text(r#"{"type":"setPeerStatus","roles":["producer"]}"#)).await.unwrap();
        let closed = tokio::time::timeout(Duration::from_secs(5), forbidden.next()).await.unwrap();
        assert!(matches!(closed, None | Some(Err(_)) | Some(Ok(Message::Close(_)))));

        let mut sockets = Vec::new();
        for _ in 0..8 {
            let (mut socket, _) = connect_async(make_request(ORIGIN, Some(cookie), &url)).await.unwrap();
            socket.next().await.unwrap().unwrap();
            sockets.push(socket);
        }
        let error = connect_async(make_request(ORIGIN, Some(cookie), &url)).await.unwrap_err();
        assert!(matches!(
            error,
            gst_plugin_webrtc_signalling::server::async_tungstenite::tungstenite::Error::Http(response)
                if response.status().as_u16() == 503
        ));
        for mut socket in sockets {
            socket.close(None).await.unwrap();
            let _ = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
        }

        wait_for_producer(server.port, cookie).await;
    });

    let (pipeline, video, audio) = receiver(server.port, cookie);
    pipeline.0.set_state(gst::State::Playing).unwrap();
    wait_for_media(&pipeline.0, &video, &audio);
    runtime.block_on(async {
        let url = format!("ws://127.0.0.1:{}/ws", server.port);
        let mut request = url.as_str().into_client_request().unwrap();
        let headers = request.headers_mut();
        headers.insert(header::HOST, HeaderValue::from_static(HOST));
        headers.insert(header::ORIGIN, HeaderValue::from_static(ORIGIN));
        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        headers.insert(header::COOKIE, HeaderValue::from_str(cookie).unwrap());
        let (mut socket, _) = connect_async(request).await.unwrap();
        socket.next().await.unwrap().unwrap();
        assert_eq!(
            server.parent(json!({ "action": "revoke", "id": id }))["ok"],
            true
        );
        let closed = tokio::time::timeout(Duration::from_secs(5), socket.next())
            .await
            .unwrap();
        assert!(matches!(
            closed,
            None | Some(Err(_)) | Some(Ok(Message::Close(_)))
        ));
    });
    std::thread::sleep(Duration::from_secs(2));
    let before = (video.load(Ordering::Relaxed), audio.load(Ordering::Relaxed));
    std::thread::sleep(Duration::from_secs(2));
    let after = (video.load(Ordering::Relaxed), audio.load(Ordering::Relaxed));
    assert_eq!(before, after, "media continued after revocation");
    pipeline.0.set_state(gst::State::Null).unwrap();
    let mut headers = trusted_headers();
    headers.push(("Cookie", cookie));
    assert_eq!(
        request(server.port, "/api/session", &headers, "{}").status,
        401
    );
    server.stop(&[pin, token]);
}

#[test]
#[ignore = "takes over 20 seconds to exercise the heartbeat timeout"]
fn unresponsive_clients_release_signalling_slots() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.sqlite3");
    let mut server = TestServer::start_mode(&path, "--tailscale-synthetic-check", &[]);
    let (pin, cookie, _) = pair_test_device(&mut server);
    let token = cookie.split_once('=').unwrap().1;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut sockets = Vec::new();
        for _ in 0..8 {
            let (mut socket, _) = connect_async(websocket_request(server.port, &cookie))
                .await
                .unwrap();
            socket.next().await.unwrap().unwrap();
            sockets.push(socket);
        }
        let error = connect_async(websocket_request(server.port, &cookie)).await.unwrap_err();
        assert!(matches!(
            error,
            gst_plugin_webrtc_signalling::server::async_tungstenite::tungstenite::Error::Http(response)
                if response.status().as_u16() == 503
        ));
        tokio::time::sleep(Duration::from_secs(23)).await;
        let (mut replacement, _) = connect_async(websocket_request(server.port, &cookie)).await.unwrap();
        replacement.next().await.unwrap().unwrap();
        replacement.close(None).await.unwrap();
        drop(sockets);
    });
    server.stop(&[&pin, token]);
}

#[cfg(windows)]
#[test]
#[ignore = "takes over 60 seconds and requires PRIMULA_TEST_HWND and PRIMULA_TEST_PID"]
fn managed_window_stream_and_signalling_continue_past_diagnostic_limit() {
    let hwnd = std::env::var("PRIMULA_TEST_HWND").unwrap();
    let pid = std::env::var("PRIMULA_TEST_PID").unwrap();
    let directory = tempfile::tempdir().unwrap();
    let assets = directory.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    for (name, body) in [
        ("remote.html", "client"),
        ("remote.js", "client"),
        ("remote.css", "client"),
    ] {
        std::fs::write(assets.join(name), body).unwrap();
    }
    add_pwa_assets(&assets);
    let mut diagnostic = TestServer::start_mode(
        &directory.path().join("diagnostic.sqlite3"),
        "--tailscale-synthetic-check",
        &[],
    );
    let mut server = TestServer::start_mode(
        &directory.path().join("managed.sqlite3"),
        "--tailscale-window-server",
        &[&hwnd, &pid, assets.to_str().unwrap()],
    );
    let (pin, cookie, id) = pair_test_device(&mut server);
    let token = cookie.split_once('=').unwrap().1;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(wait_for_producer(server.port, &cookie));
    let websocket_port = server.port;
    let websocket_cookie = cookie.clone();
    let websocket = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (mut socket, _) =
                connect_async(websocket_request(websocket_port, &websocket_cookie))
                    .await
                    .unwrap();
            socket.next().await.unwrap().unwrap();
            socket
                .send(Message::text(
                    r#"{"type":"setPeerStatus","roles":["listener"]}"#,
                ))
                .await
                .unwrap();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(63);
            let mut pings = 0;
            loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline) => break,
                    message = socket.next() => {
                        match message.unwrap().unwrap() {
                            Message::Ping(_) => pings += 1,
                            Message::Text(_) | Message::Pong(_) => {}
                            other => panic!("unexpected signalling frame: {other:?}"),
                        }
                    }
                }
            }
            assert!(pings >= 5, "signalling heartbeats were not received");
            socket
                .send(Message::text(r#"{"type":"list"}"#))
                .await
                .unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    match socket.next().await.unwrap().unwrap() {
                        Message::Text(text) => {
                            if serde_json::from_str::<Value>(&text).unwrap()["type"] == "list" {
                                break;
                            }
                        }
                        Message::Ping(_) | Message::Pong(_) => {}
                        other => panic!("unexpected signalling frame: {other:?}"),
                    }
                }
            })
            .await
            .unwrap();
            socket.close(None).await.unwrap();
        });
    });
    let (pipeline, video, audio) = receiver(server.port, &cookie);
    pipeline.0.set_state(gst::State::Playing).unwrap();
    wait_for_media(&pipeline.0, &video, &audio);
    std::thread::sleep(Duration::from_secs(62));
    assert!(
        server.child.try_wait().unwrap().is_none(),
        "managed server stopped"
    );
    assert!(
        diagnostic.child.try_wait().unwrap().is_some(),
        "diagnostic did not stop"
    );
    assert_eq!(server.parent(json!({ "action": "list" }))["ok"], true);
    let before = (video.load(Ordering::Relaxed), audio.load(Ordering::Relaxed));
    std::thread::sleep(Duration::from_secs(3));
    let after = (video.load(Ordering::Relaxed), audio.load(Ordering::Relaxed));
    assert!(after.0 > before.0 + 10, "video stopped after 60 seconds");
    assert!(after.1 > before.1 + 10, "audio stopped after 60 seconds");
    websocket.join().unwrap();
    assert_eq!(
        server.parent(json!({ "action": "revoke", "id": id }))["ok"],
        true
    );
    std::thread::sleep(Duration::from_secs(2));
    let before = (video.load(Ordering::Relaxed), audio.load(Ordering::Relaxed));
    std::thread::sleep(Duration::from_secs(2));
    let after = (video.load(Ordering::Relaxed), audio.load(Ordering::Relaxed));
    assert_eq!(before, after, "media continued after revocation");
    pipeline.0.set_state(gst::State::Null).unwrap();
    diagnostic.stop(&[]);
    server.stop(&[&pin, token]);
}

#[cfg(windows)]
#[test]
#[ignore = "requires PRIMULA_TEST_HWND and PRIMULA_TEST_PID for a visible window"]
fn registered_device_receives_window_media_and_input_until_revoked() {
    let hwnd = std::env::var("PRIMULA_TEST_HWND").unwrap();
    let pid = std::env::var("PRIMULA_TEST_PID").unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.sqlite3");
    // Streams as Primula does, so that input channels must identify their viewer.
    let mut server = TestServer::start_mode(&path, "--tailscale-managed-synthetic-check", &[]);
    let start = json!({
        "action": "start_stream",
        "hwnd": hwnd.parse::<usize>().unwrap(),
        "pid": pid.parse::<u32>().unwrap(),
        "owner_device_id": null,
    });
    assert_eq!(server.parent(start)["ok"], true);
    let begin = server.parent(json!({ "action": "begin" }));
    let pin = begin["data"]["pin"].as_str().unwrap();
    let paired = request(
        server.port,
        "/api/pair",
        &trusted_headers(),
        &json!({ "pin": pin, "name": "Phone" }).to_string(),
    );
    assert_eq!(paired.status, 200);
    let cookie = paired
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let token = cookie.split_once('=').unwrap().1;
    let device: Value = serde_json::from_str(&paired.body).unwrap();
    let id = device["device"]["id"].as_str().unwrap();

    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(wait_for_producer(server.port, cookie));

    let (pipeline, video, audio) = receiver(server.port, cookie);
    let channel_rx = attach_input_channel(&pipeline.0);
    pipeline.0.set_state(gst::State::Playing).unwrap();
    wait_for_media(&pipeline.0, &video, &audio);
    let channel = wait_for_input_channel(channel_rx);
    let (viewer, viewer_closed) = viewer_session(&runtime, server.port, cookie);
    let (view, response_rx) = identify_input(&channel, &viewer);
    for (action, expected) in [("up", true), ("unknown", false), ("up", true)] {
        let command = json!({ "action": action, "view": view }).to_string();
        channel.send_string_full(Some(&command)).unwrap();
        let response = response_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(response["ok"], expected);
    }

    assert_eq!(
        server.parent(json!({ "action": "revoke", "id": id }))["ok"],
        true
    );
    viewer_closed
        .recv_timeout(Duration::from_secs(5))
        .expect("revoked viewer's signalling stayed open");
    std::thread::sleep(Duration::from_secs(2));
    let before = (video.load(Ordering::Relaxed), audio.load(Ordering::Relaxed));
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(
        before,
        (video.load(Ordering::Relaxed), audio.load(Ordering::Relaxed)),
        "media continued after revocation"
    );
    let command = json!({ "action": "up", "view": view }).to_string();
    if channel.send_string_full(Some(&command)).is_ok() {
        assert!(
            response_rx.recv_timeout(Duration::from_secs(2)).is_err(),
            "revoked input channel received a response"
        );
    }
    pipeline.0.set_state(gst::State::Null).unwrap();

    let begin = server.parent(json!({ "action": "begin" }));
    let next_pin = begin["data"]["pin"].as_str().unwrap();
    let next_device = request(
        server.port,
        "/api/pair",
        &trusted_headers(),
        &json!({ "pin": next_pin, "name": "Other phone" }).to_string(),
    );
    assert_eq!(next_device.status, 200);
    let next_cookie = next_device
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let next_token = next_cookie.split_once('=').unwrap().1;
    runtime.block_on(wait_for_producer(server.port, next_cookie));
    let (next_pipeline, video, audio) = receiver(server.port, next_cookie);
    let channel_rx = attach_input_channel(&next_pipeline.0);
    next_pipeline.0.set_state(gst::State::Playing).unwrap();
    wait_for_media(&next_pipeline.0, &video, &audio);
    let channel = wait_for_input_channel(channel_rx);
    let (next_viewer, _next_viewer_closed) = viewer_session(&runtime, server.port, next_cookie);
    let (view, response_rx) = identify_input(&channel, &next_viewer);
    channel
        .send_string_full(Some(&json!({ "action": "up", "view": view }).to_string()))
        .unwrap();
    let response = response_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(response["ok"], true);
    next_pipeline.0.set_state(gst::State::Null).unwrap();
    server.stop(&[pin, token, next_pin, next_token]);
}

/// A software passkey authenticator with one ES256 key, standing in for a device's.
struct TestPasskey {
    key: ring::signature::EcdsaKeyPair,
    id: Vec<u8>,
}

impl TestPasskey {
    fn new() -> Self {
        use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair};
        let random = ring::rand::SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random).unwrap();
        let key =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &random)
                .unwrap();
        Self {
            key,
            id: vec![9; 16],
        }
    }

    fn encode(value: &[u8]) -> String {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value)
    }

    fn client_data(kind: &str, challenge: &str) -> Vec<u8> {
        json!({ "type": kind, "challenge": challenge, "origin": ORIGIN })
            .to_string()
            .into_bytes()
    }

    /// Authenticator data for the remote's host, with the user present and verified.
    fn header() -> Vec<u8> {
        let mut data = ring::digest::digest(&ring::digest::SHA256, HOST.as_bytes())
            .as_ref()
            .to_vec();
        data.push(0x05);
        data.extend_from_slice(&0u32.to_be_bytes());
        data
    }

    /// The body of a registration answering `options`.
    fn register(&self, options: &Value) -> String {
        use ciborium::Value as Cbor;
        use ring::signature::KeyPair;
        let point = self.key.public_key().as_ref();
        let entry = |label: i64, value: Cbor| (Cbor::Integer(label.into()), value);
        let cose = Cbor::Map(vec![
            entry(1, Cbor::Integer(2.into())),
            entry(3, Cbor::Integer((-7).into())),
            entry(-1, Cbor::Integer(1.into())),
            entry(-2, Cbor::Bytes(point[1..33].to_vec())),
            entry(-3, Cbor::Bytes(point[33..].to_vec())),
        ]);
        let mut data = Self::header();
        data[32] |= 0x40;
        data.extend_from_slice(&[0; 16]);
        data.extend_from_slice(&(self.id.len() as u16).to_be_bytes());
        data.extend_from_slice(&self.id);
        ciborium::into_writer(&cose, &mut data).unwrap();
        let mut attestation = Vec::new();
        ciborium::into_writer(
            &Cbor::Map(vec![
                (Cbor::Text("fmt".into()), Cbor::Text("none".into())),
                (Cbor::Text("attStmt".into()), Cbor::Map(Vec::new())),
                (Cbor::Text("authData".into()), Cbor::Bytes(data)),
            ]),
            &mut attestation,
        )
        .unwrap();
        let challenge = options["challenge"].as_str().unwrap();
        json!({
            "clientDataJson": Self::encode(&Self::client_data("webauthn.create", challenge)),
            "attestationObject": Self::encode(&attestation),
        })
        .to_string()
    }

    /// The body of an assertion answering `options`.
    fn assert(&self, options: &Value) -> String {
        let client = Self::client_data("webauthn.get", options["challenge"].as_str().unwrap());
        let data = Self::header();
        let mut message = data.clone();
        message.extend_from_slice(ring::digest::digest(&ring::digest::SHA256, &client).as_ref());
        let signature = self
            .key
            .sign(&ring::rand::SystemRandom::new(), &message)
            .unwrap();
        json!({
            "credentialId": Self::encode(&self.id),
            "clientDataJson": Self::encode(&client),
            "authenticatorData": Self::encode(&data),
            "signature": Self::encode(signature.as_ref()),
        })
        .to_string()
    }
}

fn set_cookie(response: &HttpResponse) -> String {
    response
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

#[test]
fn passkey_devices_stay_locked_until_unlocked_with_a_registered_passkey() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.sqlite3");
    let mut server = TestServer::start(&path);
    let (pin, device_cookie, device_id) = pair_test_device(&mut server);
    let port = server.port;
    let call = |path: &str, cookies: &[&str], body: &str| {
        let cookie = cookies.join("; ");
        let mut headers = trusted_headers();
        headers.push(("Cookie", &cookie));
        request(port, path, &headers, body)
    };
    let session = |cookies: &[&str]| -> Value {
        let response = call("/api/session", cookies, "{}");
        assert_eq!(response.status, 200);
        serde_json::from_str(&response.body).unwrap()
    };
    let json_of =
        |response: &HttpResponse| -> Value { serde_json::from_str(&response.body).unwrap() };
    let device = [device_cookie.as_str()];
    assert_eq!(session(&device)["locked"], false);
    assert_eq!(session(&device)["device"]["background_lock_seconds"], 120);
    let set_background_lock = |server: &mut TestServer, seconds: u32| {
        server
            .parent(json!({ "action": "set_background_lock", "id": device_id, "seconds": seconds }))
    };
    assert_eq!(set_background_lock(&mut server, 0)["ok"], true);
    assert_eq!(set_background_lock(&mut server, 30)["ok"], false);
    assert_eq!(session(&device)["device"]["background_lock_seconds"], 0);
    assert_eq!(
        call("/api/unlock/options", &device, "{}").status,
        409,
        "a device without a lock has nothing to unlock"
    );

    let set_unlock = |server: &mut TestServer, method: &str| {
        server.parent(json!({ "action": "set_unlock", "id": device_id, "method": method }))
    };
    assert_eq!(set_unlock(&mut server, "passkey")["ok"], true);
    assert_eq!(
        server.parent(json!({ "action": "set_unlock", "id": "0".repeat(32), "method": "passkey" }))
            ["ok"],
        false
    );
    let locked = session(&device);
    assert_eq!(locked["locked"], true);
    assert_eq!(locked["passkeyRegistration"], false);
    assert!(locked.get("streamAvailable").is_none());
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let error = connect_async(websocket_request(port, &device_cookie))
            .await
            .unwrap_err();
        assert!(matches!(error,
            gst_plugin_webrtc_signalling::server::async_tungstenite::tungstenite::Error::Http(response)
                if response.status().as_u16() == 423
        ));
    });
    let options = json_of(&call("/api/unlock/options", &device, "{}"));
    assert_eq!(options["rpId"], HOST);
    assert_eq!(options["credentialIds"], json!([]));

    // Registration needs the PC's permission, which allows one passkey.
    let closed = call("/api/passkeys/register/options", &device, "{}");
    assert_eq!(closed.status, 409);
    assert_eq!(json_of(&closed)["error"], "registration_closed");
    let accepted = server.parent(json!({ "action": "accept_passkey" }));
    assert_eq!(accepted["data"]["expires_in_seconds"], 300);
    assert_eq!(session(&device)["passkeyRegistration"], true);
    let passkey = TestPasskey::new();
    let options = json_of(&call("/api/passkeys/register/options", &device, "{}"));
    assert_eq!(options["userId"], TestPasskey::encode(b"primula-owner"));
    let registered = call(
        "/api/passkeys/register",
        &device,
        &passkey.register(&options),
    );
    assert_eq!(registered.status, 200);
    let unlock_cookie = set_cookie(&registered);
    assert!(unlock_cookie.starts_with("__Host-primula_unlock="));
    let unlocked = [device_cookie.as_str(), unlock_cookie.as_str()];
    assert_eq!(session(&unlocked)["locked"], false);
    assert_eq!(session(&unlocked)["passkeyRegistration"], false);
    assert_eq!(
        call("/api/passkeys/register/options", &device, "{}").status,
        409
    );

    // Locking ends the session, and the passkey unlocks the device again.
    assert_eq!(call("/api/unlock/lock", &unlocked, "{}").status, 200);
    assert_eq!(session(&unlocked)["locked"], true);
    let options = json_of(&call("/api/unlock/options", &device, "{}"));
    assert_eq!(
        options["credentialIds"],
        json!([TestPasskey::encode(&passkey.id)])
    );
    let answer = passkey.assert(&options);
    let response = call("/api/unlock", &device, &answer);
    assert_eq!(response.status, 200);
    let unlock_cookie = set_cookie(&response);
    let unlocked = [device_cookie.as_str(), unlock_cookie.as_str()];
    assert_eq!(session(&unlocked)["locked"], false);
    // A challenge is answered once.
    assert_eq!(call("/api/unlock", &device, &answer).status, 403);
    // Another device's unlock does not unlock this one.
    let (_, other_cookie, _) = pair_test_device(&mut server);
    server.parent(json!({
        "action": "set_unlock",
        "id": json_of(&call("/api/session", &[other_cookie.as_str()], "{}"))["device"]["id"],
        "method": "passkey"
    }));
    assert_eq!(
        session(&[other_cookie.as_str(), unlock_cookie.as_str()])["locked"],
        true
    );

    let passkeys = server.parent(json!({ "action": "list_passkeys" }));
    let listed = passkeys["data"]["passkeys"].as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["name"], "Phone");
    assert!(listed[0]["last_used_at"].is_i64());
    let id = listed[0]["id"].as_str().unwrap();
    assert_eq!(
        server.parent(json!({ "action": "delete_passkey", "id": id }))["ok"],
        true
    );
    let options = json_of(&call("/api/unlock/options", &device, "{}"));
    assert_eq!(options["credentialIds"], json!([]));
    assert_eq!(
        call("/api/unlock", &device, &passkey.assert(&options)).status,
        403
    );

    // Changing the device's lock ends its unlocked session.
    assert_eq!(set_unlock(&mut server, "none")["ok"], true);
    assert_eq!(session(&device)["locked"], false);
    assert_eq!(set_unlock(&mut server, "passkey")["ok"], true);
    assert_eq!(session(&unlocked)["locked"], true);
    server.stop(&[&pin, device_cookie.split_once('=').unwrap().1]);

    let db = rusqlite::Connection::open(&path).unwrap();
    let background_lock: Vec<Option<String>> = db
        .prepare("SELECT detail FROM device_events WHERE kind = 'background_lock_changed'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(background_lock, [Some(r#"{"seconds":0}"#.to_owned())]);
    let mut query = db
        .prepare(
            "SELECT kind, detail FROM device_events WHERE kind IN ('unlock_changed',
             'passkey_registration_opened', 'passkey_registered', 'unlocked', 'unlock_failed',
             'passkey_deleted') ORDER BY id",
        )
        .unwrap();
    let events: Vec<(String, Option<String>)> = query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let kinds: Vec<_> = events.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "unlock_changed",
            "passkey_registration_opened",
            "passkey_registered",
            "unlocked",
            "unlock_failed",
            "unlock_changed",
            "passkey_deleted",
            "unlock_failed",
            "unlock_changed",
            "unlock_changed",
        ]
    );
    assert_eq!(
        events[4].1.as_deref(),
        Some(r#"{"reason":"challenge_expired"}"#)
    );
    assert_eq!(
        events[7].1.as_deref(),
        Some(r#"{"reason":"unknown_passkey"}"#)
    );
}
