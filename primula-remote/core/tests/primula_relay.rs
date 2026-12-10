//! The relay, which runs as a service without Primula and is managed from its command line.

use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
};

const ORIGIN: &str = "https://relay.example.ts.net";

/// A stand-in for the Tailscale CLI's `whois`, where every address is a node of its own.
fn fake_tailscale_cli(directory: &Path) -> PathBuf {
    let reply = r#"{"Node":{"StableID":"node-test"}}"#;
    #[cfg(windows)]
    {
        let path = directory.join("tailscale.cmd");
        std::fs::write(&path, format!("@echo {reply}\r\n")).unwrap();
        path
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = directory.join("tailscale");
        std::fs::write(&path, format!("#!/bin/sh\necho '{reply}'\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
}

struct Relay(Child);

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn command(data: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_primula-relay"))
        .arg("--data")
        .arg(data)
        .args(args)
        .output()
        .unwrap()
}

/// Sends a request to the relay as Tailscale Serve would, returning the status, the body and the
/// cookie set.
fn post(
    port: u16,
    path: &str,
    headers: &[(&str, &str)],
    body: Value,
) -> (u16, Value, Option<String>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut request = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{port}{path}"))
        .header("host", "relay.example.ts.net")
        .header("origin", ORIGIN)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "100.64.0.5")
        .json(&body);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    runtime.block_on(async {
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let cookie = response
            .headers()
            .get("set-cookie")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::to_owned);
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        (status, body, cookie)
    })
}

/// The PIN in the output of a command that issues one, after `prefix`.
fn issued_pin(output: Output, prefix: &str) -> String {
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .strip_prefix(prefix)
        .and_then(|rest| rest.get(..6))
        .unwrap()
        .to_owned()
}

/// Starts a relay with its data in `directory`, returning it, its data directory and its port.
/// `peers` stands in for the addresses of other PCs.
fn start_relay(directory: &Path, peers: Option<&str>) -> (Relay, PathBuf, u16) {
    let data = directory.join("data");
    let assets = directory.join("assets");
    std::fs::create_dir(&data).unwrap();
    std::fs::create_dir(&assets).unwrap();
    for name in [
        "remote.html",
        "remote.js",
        "remote.css",
        "manifest.webmanifest",
        "remote-icon-192.png",
        "remote-icon-512.png",
    ] {
        std::fs::write(assets.join(name), "asset").unwrap();
    }
    let mut relay = Relay(
        Command::new(env!("CARGO_BIN_EXE_primula-relay"))
            .args(["serve", ORIGIN])
            .arg(&data)
            .arg("0")
            .arg(&assets)
            .env("PRIMULA_TAILSCALE_CLI", fake_tailscale_cli(directory))
            .envs(peers.map(|base| ("PRIMULA_PEER_BASE", base)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(relay.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(ready["event"], "ready");
    let port = ready["port"].as_u64().unwrap();
    (relay, data, u16::try_from(port).unwrap())
}

#[test]
fn the_relay_is_managed_from_its_command_line_and_has_no_games_of_its_own() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    // The version needs no running relay.
    let version = command(&data, &["--version"]);
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim_end(),
        concat!("primula-relay ", env!("CARGO_PKG_VERSION"))
    );
    // Before the relay runs, there is nothing to send commands to.
    let early = command(&data, &["pin"]);
    assert!(!early.status.success());
    assert!(String::from_utf8_lossy(&early.stderr).contains("is the relay running"));

    let (relay, data, port) = start_relay(directory.path(), None);

    let pin = issued_pin(command(&data, &["pin"]), "PIN: ");
    let (status, paired, cookie) = post(
        port,
        "/api/pair",
        &[],
        json!({ "pin": pin, "name": "Phone" }),
    );
    assert_eq!(status, 200);
    assert_eq!(paired["device"]["name"], "Phone");
    let cookie = cookie.unwrap();
    let cookie = [("cookie", cookie.as_str())];

    // Without Primula, the relay lists only other PCs' games, and none are registered yet.
    assert_eq!(
        post(port, "/api/games", &cookie, json!({ "offset": 0 })),
        (
            200,
            json!({ "games": [], "more": false, "streamGameId": null }),
            None
        )
    );
    assert_eq!(
        post(
            port,
            "/api/games/launch",
            &cookie,
            json!({ "gameId": "game-1" })
        ),
        (409, json!({ "error": "not_found" }), None)
    );

    let devices = command(&data, &["devices"]);
    assert!(devices.status.success());
    let devices = String::from_utf8(devices.stdout).unwrap();
    assert!(devices.contains("\tdevice\tPhone"), "{devices}");
    let invalid = command(&data, &["add-pc", "http://pc.example.ts.net", "123456"]);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("peer_invalid_origin"));
    // Only those who can read the control file can send commands.
    let control: Value =
        serde_json::from_slice(&std::fs::read(data.join("control.json")).unwrap()).unwrap();
    let control_port = u16::try_from(control["port"].as_u64().unwrap()).unwrap();
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", control_port)).unwrap();
    // Send only the token: on Linux, closing a socket with unread data resets the connection.
    writeln!(stream, "{}", "0".repeat(64)).unwrap();
    let mut answer = String::new();
    BufReader::new(&stream).read_line(&mut answer).unwrap();
    assert_eq!(answer, "");
    let pcs = command(&data, &["pcs"]);
    assert!(pcs.status.success());
    assert!(pcs.stdout.is_empty());
    drop(relay);
}

#[test]
fn pcs_paired_with_an_admin_pin_manage_the_relay() {
    let directory = tempfile::tempdir().unwrap();
    // A PC that accepts connections but never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_base = format!("http://{}", silent.local_addr().unwrap());
    let (relay, data, port) = start_relay(directory.path(), Some(&silent_base));
    const PROTOCOL: (&str, &str) = ("primula-protocol", "1");

    // An admin PIN pairs only through the admin API, which returns the credential.
    let pin = issued_pin(command(&data, &["admin-pin"]), "Admin PIN: ");
    let request = json!({ "pin": pin, "name": "Desk PC" });
    assert_eq!(post(port, "/api/admin/pair", &[], request.clone()).0, 409);
    assert_eq!(post(port, "/api/pair", &[], request.clone()).0, 403);
    let pin = issued_pin(command(&data, &["admin-pin"]), "Admin PIN: ");
    let (status, paired, cookie) = post(
        port,
        "/api/admin/pair",
        &[PROTOCOL],
        json!({ "pin": pin, "name": "Desk PC" }),
    );
    assert_eq!(status, 200);
    assert_eq!(paired["device"]["kind"], "admin");
    assert_eq!(cookie, None);
    let bearer = format!("Bearer {}", paired["token"].as_str().unwrap());
    let admin = [PROTOCOL, ("authorization", bearer.as_str())];

    // The admin PC issues PINs, including one for another admin PC, and lists the devices.
    let (status, issued, _) = post(port, "/api/admin", &admin, json!({ "action": "begin" }));
    assert_eq!(status, 200);
    let (status, phone, cookie) = post(
        port,
        "/api/pair",
        &[],
        json!({ "pin": issued["pin"], "name": "Phone" }),
    );
    assert_eq!(status, 200);
    let (status, issued, _) = post(
        port,
        "/api/admin",
        &admin,
        json!({ "action": "begin", "kind": "admin" }),
    );
    assert_eq!(status, 200);
    let (status, second, _) = post(
        port,
        "/api/admin/pair",
        &[PROTOCOL],
        json!({ "pin": issued["pin"], "name": "Laptop" }),
    );
    assert_eq!(status, 200);
    let (status, listed, _) = post(port, "/api/admin", &admin, json!({ "action": "list" }));
    assert_eq!(status, 200);
    let mut kinds: Vec<_> = listed["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|device| format!("{} {}", device["kind"], device["name"]))
        .collect();
    kinds.sort();
    assert_eq!(
        kinds,
        [
            r#""admin" "Desk PC""#,
            r#""admin" "Laptop""#,
            r#""device" "Phone""#
        ]
    );

    assert_eq!(
        post(port, "/api/admin", &admin, json!({ "action": "version" })),
        (200, json!({ "version": env!("CARGO_PKG_VERSION") }), None)
    );

    // Errors come back as codes, and commands for streaming are not the relay's to take.
    assert_eq!(
        post(
            port,
            "/api/admin",
            &admin,
            json!({ "action": "add_peer", "origin": "http://pc.example.ts.net", "pin": "123456" }),
        )
        .0,
        409
    );
    assert_eq!(
        post(
            port,
            "/api/admin",
            &admin,
            json!({ "action": "stream_status" })
        )
        .0,
        422
    );
    // A PC that does not answer is reported as such, rather than the relay cutting off the request.
    assert_eq!(
        post(
            port,
            "/api/admin",
            &admin,
            json!({ "action": "add_peer", "origin": "https://pc.example.ts.net", "pin": "123456" }),
        ),
        (409, json!({ "error": "peer_unreachable" }), None)
    );

    // A phone's cookie or a missing credential is not an admin's.
    let phone_cookie = cookie.unwrap();
    assert_eq!(
        post(
            port,
            "/api/admin",
            &[PROTOCOL, ("cookie", phone_cookie.as_str())],
            json!({ "action": "list" }),
        )
        .0,
        401
    );
    let second_bearer = format!("Bearer {}", second["token"].as_str().unwrap());
    let second_admin = [PROTOCOL, ("authorization", second_bearer.as_str())];

    // An admin PC removes the phone, and the change and who made it are in the log it reads.
    let (status, _, _) = post(
        port,
        "/api/admin",
        &second_admin,
        json!({ "action": "revoke", "id": phone["device"]["id"] }),
    );
    assert_eq!(status, 200);
    let (status, log, _) = post(
        port,
        "/api/admin",
        &admin,
        json!({ "action": "list_events" }),
    );
    assert_eq!(status, 200);
    let kinds: Vec<_> = log["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["kind"].as_str().unwrap())
        .collect();
    assert_eq!(&kinds[..2], ["admin_command", "revoked"], "{log}");
    assert_eq!(log["events"][0]["deviceName"], "Laptop");
    assert_eq!(
        log["events"][0]["detail"],
        json!({ "action": "revoke", "ok": true })
    );
    let (status, connected, _) = post(
        port,
        "/api/admin",
        &admin,
        json!({ "action": "last_connected" }),
    );
    assert_eq!(status, 200);
    assert!(connected[second["device"]["id"].as_str().unwrap()].is_i64());
    drop(relay);
}
