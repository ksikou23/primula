#![cfg(windows)]

use std::io::Write;
use std::process::{Command, Stdio};

fn run(request: &str) -> (bool, serde_json::Value) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_primula-sandboxie"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(request.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    (
        output.status.success(),
        serde_json::from_slice(&output.stdout).unwrap(),
    )
}

#[test]
fn rejects_invalid_requests() {
    let (success, response) = run("not json");
    assert!(success);
    assert_eq!(response["type"], "failed");
}

#[test]
fn reports_missing_installation_as_unavailable() {
    let directory =
        std::env::temp_dir().join(format!("primula-sandboxie-helper-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let request = serde_json::json!({
        "installDir": directory,
        "operation": { "type": "inspect", "processes": [] },
    });
    let (success, response) = run(&request.to_string());
    std::fs::remove_dir(&directory).unwrap();
    assert!(success);
    assert_eq!(response["type"], "unavailable");
    assert!(
        response["error"].as_str().unwrap().contains("Start.exe"),
        "{response}"
    );
}
