//! Managing a relay, the hub that runs without Primula on an always-on Linux PC, from this PC: it
//! pairs with the relay with an admin PIN and sends the relay the same management commands as
//! this PC's own remote, through Tailscale Serve.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tauri::Manager;

const RELAY_FILE: &str = "managed-relay.json";
/// The version of the protocol between PCs that this PC speaks; see `primula-remote-core`.
const PROTOCOL_VERSION: &str = "1";
/// Long enough for the relay to check each of its PCs when listing them.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BYTES: u64 = 1_048_576;

/// The relay this PC manages, with the credential it gave this PC.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ManagedRelay {
    origin: String,
    /// This PC's ID among the relay's devices, to remove itself when it stops managing the relay.
    device_id: String,
    token: String,
}

#[derive(Deserialize)]
struct PairedDevice {
    id: String,
}

#[derive(Deserialize)]
struct Paired {
    device: PairedDevice,
    token: String,
}

fn relay_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Failed to resolve application data directory: {error}"))?
        .join(RELAY_FILE))
}

fn load(path: &Path) -> Result<Option<ManagedRelay>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| format!("Failed to read the managed relay: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Failed to read the managed relay: {error}")),
    }
}

fn save(path: &Path, relay: &ManagedRelay) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec(relay).map_err(|error| error.to_string())?;
    std::fs::write(path, bytes)
        .map_err(|error| format!("Failed to save the managed relay: {error}"))
}

/// Sends a request to the relay at `base`, as the relay at `origin` expects it through Tailscale
/// Serve, and returns its answer or the code of its failure.
fn send(
    base: &str,
    origin: &str,
    token: Option<&str>,
    path: &str,
    body: &Value,
) -> Result<Value, String> {
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|error| error.to_string())?;
    let mut request = client
        .post(format!("{base}{path}"))
        .header("origin", origin)
        .header("primula-protocol", PROTOCOL_VERSION)
        .header("content-type", "application/json")
        .body(body.to_string());
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().map_err(|error| {
        eprintln!("Request to the relay failed: {}", error.without_url());
        "relay_unreachable".to_owned()
    })?;
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(response, MAX_RESPONSE_BYTES + 1),
        &mut bytes,
    )
    .map_err(|_| "relay_unreachable".to_owned())?;
    if bytes.len() as u64 > MAX_RESPONSE_BYTES {
        return Err("relay_invalid_response".to_owned());
    }
    let value = serde_json::from_slice::<Value>(&bytes).ok();
    let error = value
        .as_ref()
        .and_then(|value| value.get("error"))
        .and_then(Value::as_str);
    match status {
        200 => value.ok_or_else(|| "relay_invalid_response".to_owned()),
        401 | 403 => Err("relay_rejected".to_owned()),
        409 if error == Some("protocol_mismatch") => Err("relay_protocol_mismatch".to_owned()),
        409 => Err(error.unwrap_or("relay_invalid_response").to_owned()),
        // Tailscale Serve answers 502 when nothing listens behind it: the relay is stopped.
        502 | 503 => Err("relay_unavailable".to_owned()),
        // A PC with Primula has no admin API.
        404 => Err("relay_not_relay".to_owned()),
        _ => Err("relay_invalid_response".to_owned()),
    }
}

/// Sends a management command to the relay this PC manages.
pub(crate) fn request<T: DeserializeOwned>(
    app: &tauri::AppHandle,
    command: Value,
) -> Result<T, String> {
    let relay = load(&relay_path(app)?)?.ok_or("relay_not_managed")?;
    let data = send(
        &relay.origin,
        &relay.origin,
        Some(&relay.token),
        "/api/admin",
        &command,
    )?;
    serde_json::from_value(data).map_err(|_| "relay_invalid_response".to_owned())
}

/// Pairs with the relay at `origin` with an admin PIN issued there.
fn pair(base: &str, origin: &str, pin: &str, name: &str) -> Result<ManagedRelay, String> {
    let paired = send(
        base,
        origin,
        None,
        "/api/admin/pair",
        &json!({ "pin": pin, "name": name }),
    )
    .map_err(|error| {
        // The relay answers a wrong or expired PIN as it answers any refused pairing.
        if error == "relay_rejected" {
            "relay_pairing_failed".to_owned()
        } else {
            error
        }
    })?;
    let paired: Paired =
        serde_json::from_value(paired).map_err(|_| "relay_invalid_response".to_owned())?;
    Ok(ManagedRelay {
        origin: origin.to_owned(),
        device_id: paired.device.id,
        token: paired.token,
    })
}

/// The name this PC pairs with: its computer name.
fn pc_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "PC".to_owned())
}

/// The address of the relay this PC manages, if any.
#[tauri::command]
pub(crate) fn get_managed_relay(app: tauri::AppHandle) -> Result<Option<String>, String> {
    Ok(load(&relay_path(&app)?)?.map(|relay| relay.origin))
}

#[derive(Deserialize)]
struct RelayVersion {
    version: String,
}

/// The version of the relay this PC manages. Relays before 0.2.0 do not know the command, which
/// fails as `relay_invalid_response`.
#[tauri::command]
pub(crate) async fn get_managed_relay_version(app: tauri::AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        request::<RelayVersion>(&app, json!({ "action": "version" })).map(|relay| relay.version)
    })
    .await
    .map_err(|error| format!("Relay version task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn pair_managed_relay(
    app: tauri::AppHandle,
    origin: String,
    pin: String,
) -> Result<String, String> {
    crate::remote_process::validate_origin(&origin).map_err(|_| "peer_invalid_origin")?;
    let origin = origin.trim_end_matches('/').to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let path = relay_path(&app)?;
        let relay = pair(&origin, &origin, pin.trim(), &pc_name())?;
        save(&path, &relay)?;
        Ok(relay.origin)
    })
    .await
    .map_err(|error| format!("Relay pairing task failed: {error}"))?
}

/// Stops managing the relay, first removing this PC from the relay's devices where it can: a
/// relay that cannot be reached is forgotten all the same.
#[tauri::command]
pub(crate) async fn forget_managed_relay(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = relay_path(&app)?;
        let Some(relay) = load(&path)? else {
            return Ok(());
        };
        if let Err(error) = send(
            &relay.origin,
            &relay.origin,
            Some(&relay.token),
            "/api/admin",
            &json!({ "action": "revoke", "id": relay.device_id }),
        ) {
            eprintln!("Failed to remove this PC from the relay: {error}");
        }
        std::fs::remove_file(&path).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Relay removal task failed: {error}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
    };

    const ORIGIN: &str = "https://relay.example.ts.net";

    /// Answers one request with `status` and `body`, returning the base URL and the request's
    /// head and body.
    fn answer_once(status: &str, body: &str) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (sent, received) = mpsc::channel();
        let response = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                request.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            std::io::Read::read_exact(&mut reader, &mut body).unwrap();
            request.push_str(&String::from_utf8(body).unwrap());
            (&stream).write_all(response.as_bytes()).unwrap();
            sent.send(request).unwrap();
        });
        (base, received)
    }

    #[test]
    fn pairing_keeps_the_credential_the_relay_gave() {
        let (base, request) = answer_once(
            "200 OK",
            r#"{"device":{"id":"0123456789abcdef0123456789abcdef","name":"PC","kind":"admin"},"token":"secret"}"#,
        );
        let relay = pair(&base, ORIGIN, "123456", "PC").unwrap();
        assert_eq!(relay.origin, ORIGIN);
        assert_eq!(relay.device_id, "0123456789abcdef0123456789abcdef");
        assert_eq!(relay.token, "secret");
        let request = request.recv().unwrap();
        assert!(request.starts_with("POST /api/admin/pair "), "{request}");
        assert!(
            request.contains(&format!("origin: {ORIGIN}\r\n")),
            "{request}"
        );
        assert!(request.contains("primula-protocol: 1\r\n"), "{request}");
        assert!(request.contains(r#""pin":"123456""#), "{request}");

        let (base, _) = answer_once("403 Forbidden", "Pairing failed");
        assert_eq!(
            pair(&base, ORIGIN, "000000", "PC").err().unwrap(),
            "relay_pairing_failed"
        );
    }

    #[test]
    fn commands_send_the_credential_and_failures_become_codes() {
        let (base, request) = answer_once("200 OK", r#"{"devices":[]}"#);
        assert_eq!(
            send(
                &base,
                ORIGIN,
                Some("secret"),
                "/api/admin",
                &json!({ "action": "list" })
            ),
            Ok(json!({ "devices": [] }))
        );
        assert!(
            request
                .recv()
                .unwrap()
                .contains("authorization: Bearer secret\r\n")
        );
        for (status, body, code) in [
            ("401 Unauthorized", "Not authenticated", "relay_rejected"),
            (
                "409 Conflict",
                r#"{"error":"protocol_mismatch","protocol":2}"#,
                "relay_protocol_mismatch",
            ),
            (
                "409 Conflict",
                r#"{"error":"peer_unreachable"}"#,
                "peer_unreachable",
            ),
            ("502 Bad Gateway", "", "relay_unavailable"),
            ("404 Not Found", "", "relay_not_relay"),
            // A command that the relay is too old to know.
            (
                "422 Unprocessable Entity",
                "Invalid command",
                "relay_invalid_response",
            ),
            ("500 Internal Server Error", "", "relay_invalid_response"),
        ] {
            let (base, _) = answer_once(status, body);
            assert_eq!(
                send(&base, ORIGIN, Some("secret"), "/api/admin", &json!({})),
                Err(code.to_owned()),
                "{status}"
            );
        }
        // Nothing listens on a port just released.
        let base = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        assert_eq!(
            send(&base, ORIGIN, None, "/api/admin", &json!({})),
            Err("relay_unreachable".to_owned())
        );
    }

    #[test]
    fn the_managed_relay_is_saved_and_read_back() {
        let directory =
            std::env::temp_dir().join(format!("primula-relay-admin-{}", uuid::Uuid::new_v4()));
        let path = directory.join("app").join(RELAY_FILE);
        assert!(load(&path).unwrap().is_none());
        save(
            &path,
            &ManagedRelay {
                origin: ORIGIN.to_owned(),
                device_id: "id".to_owned(),
                token: "secret".to_owned(),
            },
        )
        .unwrap();
        let relay = load(&path).unwrap().unwrap();
        assert_eq!(
            (relay.origin.as_str(), relay.token.as_str()),
            (ORIGIN, "secret")
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}
