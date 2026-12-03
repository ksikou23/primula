use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
};

struct PairingProcess {
    child: Child,
    input: ChildStdin,
    output: BufReader<std::process::ChildStdout>,
}

impl PairingProcess {
    fn start(path: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_primula-remote"))
            .arg("--pairing-stdio")
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            input,
            output,
        }
    }

    fn request(&mut self, message: Value) -> Value {
        writeln!(self.input, "{message}").unwrap();
        self.input.flush().unwrap();
        let mut line = String::new();
        assert_ne!(self.output.read_line(&mut line).unwrap(), 0);
        serde_json::from_str(&line).unwrap()
    }

    fn stop(self, secrets: &[&str]) {
        drop(self.input);
        let output = self.child.wait_with_output().unwrap();
        assert!(output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        for secret in secrets {
            assert!(!stderr.contains(secret), "credential was logged");
        }
    }
}

#[test]
fn pairing_credentials_survive_restart_and_revocation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.sqlite3");
    let mut process = PairingProcess::start(&path);
    let begin = process.request(json!({ "action": "begin" }));
    assert_eq!(begin["ok"], true);
    let pin = begin["data"]["pin"].as_str().unwrap();
    let paired = process.request(json!({ "action": "pair", "pin": pin, "name": "Phone" }));
    assert_eq!(paired["ok"], true);
    let token = paired["data"]["token"].as_str().unwrap();
    let id = paired["data"]["device"]["id"].as_str().unwrap();
    assert_eq!(
        process.request(json!({ "action": "pair", "pin": pin, "name": "Other" }))["ok"],
        false
    );
    let listed = process.request(json!({ "action": "list" }));
    assert_eq!(listed["data"]["devices"][0]["id"], id);
    assert!(!listed.to_string().contains(token));
    process.stop(&[pin, token]);

    let mut process = PairingProcess::start(&path);
    let authenticated = process.request(json!({ "action": "authenticate", "token": token }));
    assert_eq!(authenticated["data"]["device"]["id"], id);
    assert_eq!(
        process.request(json!({ "action": "revoke", "id": id }))["ok"],
        true
    );
    assert_eq!(
        process.request(json!({ "action": "authenticate", "token": token }))["ok"],
        false
    );
    process.stop(&[pin, token]);
}

#[test]
fn oversized_pairing_command_stops_the_process() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.sqlite3");
    let mut child = Command::new(env!("CARGO_BIN_EXE_primula-remote"))
        .arg("--pairing-stdio")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(&vec![b'x'; 65_537]).unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("Pairing command exceeds size limit")
    );
}
