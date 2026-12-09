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

#[test]
fn the_relay_is_managed_from_its_command_line_and_has_no_games_of_its_own() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let assets = directory.path().join("assets");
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
    // Before the relay runs, there is nothing to send commands to.
    let early = command(&data, &["pin"]);
    assert!(!early.status.success());
    assert!(String::from_utf8_lossy(&early.stderr).contains("is the relay running"));

    let mut relay = Relay(
        Command::new(env!("CARGO_BIN_EXE_primula-relay"))
            .args(["serve", ORIGIN])
            .arg(&data)
            .arg("0")
            .arg(&assets)
            .env(
                "PRIMULA_TAILSCALE_CLI",
                fake_tailscale_cli(directory.path()),
            )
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

    let pin = command(&data, &["pin"]);
    assert!(pin.status.success());
    let pin = String::from_utf8(pin.stdout).unwrap();
    let pin = pin
        .strip_prefix("PIN: ")
        .and_then(|rest| rest.get(..6))
        .unwrap()
        .to_owned();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let client = reqwest::Client::new();
    let post = |path: &str, cookie: Option<&str>, body: Value| {
        let mut request = client
            .post(format!("http://127.0.0.1:{port}{path}"))
            .header("host", "relay.example.ts.net")
            .header("origin", ORIGIN)
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-for", "100.64.0.5")
            .json(&body);
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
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
    };
    let (status, paired, cookie) = post("/api/pair", None, json!({ "pin": pin, "name": "Phone" }));
    assert_eq!(status, 200);
    assert_eq!(paired["device"]["name"], "Phone");
    let cookie = cookie.unwrap();

    // Without Primula, the relay lists only other PCs' games, and none are registered yet.
    assert_eq!(
        post("/api/games", Some(&cookie), json!({ "offset": 0 })),
        (
            200,
            json!({ "games": [], "more": false, "streamGameId": null }),
            None
        )
    );
    assert_eq!(
        post(
            "/api/games/launch",
            Some(&cookie),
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
    let port = u16::try_from(control["port"].as_u64().unwrap()).unwrap();
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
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
