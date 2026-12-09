//! The hub-only sidecar, which Primula starts in place of the remote on PCs without GStreamer.

use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

#[test]
fn the_hub_starts_without_gstreamer_and_refuses_to_stream() {
    let directory = tempfile::tempdir().unwrap();
    let assets = directory.path().join("assets");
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
