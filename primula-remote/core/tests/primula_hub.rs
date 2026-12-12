//! The hub-only sidecar, which Primula starts in place of the remote on PCs without GStreamer.

use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn write_assets(directory: &Path) -> PathBuf {
    let assets = directory.join("assets");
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
    assets
}

#[test]
fn the_hub_starts_without_gstreamer_and_refuses_to_stream() {
    let directory = tempfile::tempdir().unwrap();
    let assets = write_assets(directory.path());
    let mut child = Command::new(env!("CARGO_BIN_EXE_primula-hub"))
        .arg("--tailscale-pairing-server")
        .arg("https://primula.example.ts.net")
        .arg(directory.path().join("devices.sqlite3"))
        .arg("0")
        .arg(&assets)
        // Only the system folders, so a GStreamer installation cannot be what makes it run.
        .env(
            "PATH",
            std::env::var_os("SystemRoot")
                .map(|root| std::path::PathBuf::from(root).join("System32"))
                .unwrap_or_default(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut read = || {
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0);
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let ready = read();
    assert_eq!(ready["event"], "ready");
    assert!(ready["port"].as_u64().unwrap() > 0);
    for (command, expected) in [
        (
            json!({ "action": "stream_status" }),
            json!({ "ok": true, "data": { "active": false, "error": null, "quality": null } }),
        ),
        (
            json!({ "action": "start_synthetic" }),
            json!({ "ok": false, "error": "stream_unavailable" }),
        ),
        (
            json!({ "action": "stop_stream" }),
            json!({ "ok": true, "data": {} }),
        ),
    ] {
        writeln!(input, "{command}").unwrap();
        input.flush().unwrap();
        assert_eq!(read(), expected, "{command}");
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

/// Windows only, as the sidecar is, for the stand-in for the Tailscale CLI.
#[cfg(windows)]
#[test]
fn a_pc_that_is_only_a_hub_keeps_its_own_games_to_itself() {
    let directory = tempfile::tempdir().unwrap();
    let assets = write_assets(directory.path());
    let tailscale = directory.path().join("tailscale.cmd");
    // This PC is `node-own` at 100.64.0.9, and every other address is the device `node-test`.
    std::fs::write(
        &tailscale,
        concat!(
            "@if \"%1\"==\"status\" (echo {\"Self\":{\"ID\":\"node-own\"}}& exit /b)\r\n",
            "@if \"%3\"==\"100.64.0.9\" (echo {\"Node\":{\"StableID\":\"node-own\"}}& exit /b)\r\n",
            "@echo {\"Node\":{\"StableID\":\"node-test\"}}\r\n",
        ),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_primula-hub"))
        .arg("--tailscale-hub-server")
        .arg("https://primula.example.ts.net")
        .arg(directory.path().join("devices.sqlite3"))
        .arg("0")
        .arg(&assets)
        .env("PRIMULA_TAILSCALE_CLI", tailscale)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut read = || {
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0);
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let port = read()["port"].as_u64().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let client = reqwest::Client::new();
    let post_from = |source: &str, path: &str, cookie: &str, body: Value| {
        let request = client
            .post(format!("http://127.0.0.1:{port}{path}"))
            .header("host", "primula.example.ts.net")
            .header("origin", "https://primula.example.ts.net")
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-for", source)
            .header("cookie", cookie)
            .json(&body);
        runtime.block_on(async { request.send().await.unwrap() })
    };
    let post = |path: &str, cookie: &str, body: Value| post_from("100.64.0.5", path, cookie, body);
    let json = |response: reqwest::Response| {
        runtime.block_on(async { response.json::<Value>().await.unwrap() })
    };

    // Primula manages the devices as on any PC.
    writeln!(input, "{}", json!({ "action": "begin", "kind": "device" })).unwrap();
    input.flush().unwrap();
    let pin = read()["data"]["pin"].as_str().unwrap().to_owned();
    let paired = post("/api/pair", "", json!({ "pin": pin, "name": "Phone" }));
    assert_eq!(paired.status(), 200);
    let cookie = paired.headers()["set-cookie"].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();

    // Answered at once, without asking Primula, which nobody answers for here.
    assert_eq!(
        json(post("/api/games", &cookie, json!({ "offset": 0 }))),
        json!({ "games": [], "more": false, "streamGameId": null })
    );
    let launch = post("/api/games/launch", &cookie, json!({ "gameId": "game-1" }));
    assert_eq!(launch.status(), 409);
    assert_eq!(json(launch), json!({ "error": "not_found" }));

    // A window that Primula opens pairs with a ticket instead of a PIN, as a device only, and from
    // this PC only: a ticket used from another node has leaked, and is used up.
    let mut issue_ticket = || {
        writeln!(input, "{}", json!({ "action": "issue_ticket" })).unwrap();
        input.flush().unwrap();
        read()["data"]["ticket"].as_str().unwrap().to_owned()
    };
    let this_pc = |ticket: &str| {
        post_from(
            "100.64.0.9",
            "/api/pair",
            "",
            json!({ "ticket": ticket, "name": "PC" }),
        )
    };
    let ticket = issue_ticket();
    let both = json!({ "pin": "000000", "ticket": ticket, "name": "PC" });
    assert_eq!(post_from("100.64.0.9", "/api/pair", "", both).status(), 403);
    let ticket = issue_ticket();
    let other = json!({ "ticket": ticket, "name": "PC" });
    assert_eq!(post("/api/pair", "", other).status(), 403);
    assert_eq!(this_pc(&ticket).status(), 403);
    let ticket = issue_ticket();
    let paired = this_pc(&ticket);
    assert_eq!(paired.status(), 200);
    assert!(paired.headers().contains_key("set-cookie"));
    assert_eq!(this_pc(&ticket).status(), 403);
    drop(input);
    assert!(child.wait().unwrap().success());
}
