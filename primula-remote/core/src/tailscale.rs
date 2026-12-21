use axum::http::{HeaderMap, header, uri::Authority};
use std::{
    collections::HashMap,
    error::Error,
    fmt,
    io::Read,
    net::IpAddr,
    path::PathBuf,
    process::{Command, ExitStatus, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use url::Url;

/// Overrides where the Tailscale CLI is, so that tests can stand in for it.
const CLI_VARIABLE: &str = "PRIMULA_TAILSCALE_CLI";
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
/// Lookups take about 0.1 seconds, so a node found for an address is reused for a while.
const CACHE_DURATION: Duration = Duration::from_secs(60);

/// Why the node that has an address is not known.
#[derive(Debug)]
pub(crate) enum LookupError {
    /// Tailscale answered that no node in the tailnet has the address.
    NotFound,
    /// Tailscale could not be asked, or did not answer in time.
    Failed(String),
}

impl fmt::Display for LookupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("Tailscale node not found"),
            Self::Failed(error) => f.write_str(error),
        }
    }
}

/// What the Tailscale CLI exited with and wrote.
struct CliOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl CliOutput {
    /// The output of a command that succeeded.
    fn stdout(self) -> Result<Vec<u8>, String> {
        if self.status.success() {
            Ok(self.stdout)
        } else {
            Err(format!(
                "Tailscale CLI failed ({}): {}",
                self.status,
                String::from_utf8_lossy(&self.stderr).trim()
            ))
        }
    }
}

/// Finds the Tailscale node that has an address, with `tailscale whois`.
pub(crate) struct NodeLookup {
    cli: PathBuf,
    cache: Mutex<HashMap<IpAddr, (String, Instant)>>,
    /// This PC's own node, which does not change while the server runs.
    own: Mutex<Option<String>>,
}

impl NodeLookup {
    pub(crate) fn new() -> Self {
        let cli = std::env::var_os(CLI_VARIABLE)
            .map(PathBuf::from)
            .or_else(|| {
                let installed = PathBuf::from(std::env::var_os("ProgramFiles")?)
                    .join("Tailscale")
                    .join("tailscale.exe");
                installed.is_file().then_some(installed)
            })
            .unwrap_or_else(|| PathBuf::from("tailscale"));
        Self {
            cli,
            cache: Mutex::default(),
            own: Mutex::default(),
        }
    }

    /// The stable ID of the node that has the address.
    pub(crate) fn stable_id(&self, address: IpAddr) -> Result<String, LookupError> {
        let poisoned = || LookupError::Failed("Node cache lock poisoned".to_owned());
        if let Some((id, found)) = self.cache.lock().map_err(|_| poisoned())?.get(&address)
            && found.elapsed() < CACHE_DURATION
        {
            return Ok(id.clone());
        }
        let id = self.whois(address)?;
        let mut cache = self.cache.lock().map_err(|_| poisoned())?;
        cache.retain(|_, (_, found)| found.elapsed() < CACHE_DURATION);
        cache.insert(address, (id.clone(), Instant::now()));
        Ok(id)
    }

    /// The stable ID of this PC's own node.
    pub(crate) fn own_stable_id(&self) -> Result<String, String> {
        let mut own = self.own.lock().map_err(|_| "Own node lock poisoned")?;
        if let Some(id) = own.as_ref() {
            return Ok(id.clone());
        }
        let output = self.run(&["status", "--json", "--peers=false"])?.stdout()?;
        let id = own_stable_id(&output).ok_or("Own Tailscale node not found")?;
        *own = Some(id.clone());
        Ok(id)
    }

    fn whois(&self, address: IpAddr) -> Result<String, LookupError> {
        let output = self
            .run(&["whois", "--json", &address.to_string()])
            .map_err(LookupError::Failed)?;
        // The CLI writes only this when tailscaled answers that no node has the address.
        if !output.status.success() && output.stderr.trim_ascii() == b"peer not found" {
            return Err(LookupError::NotFound);
        }
        let output = output.stdout().map_err(LookupError::Failed)?;
        stable_id(&output)
            .ok_or_else(|| LookupError::Failed("Unexpected Tailscale CLI output".to_owned()))
    }

    fn run(&self, args: &[&str]) -> Result<CliOutput, String> {
        let mut command = Command::new(&self.cli);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("Failed to run the Tailscale CLI: {error}"))?;
        fn read_all(
            pipe: impl Read + Send + 'static,
        ) -> thread::JoinHandle<std::io::Result<Vec<u8>>> {
            thread::spawn(move || {
                let mut output = Vec::new();
                pipe.take(1 << 20).read_to_end(&mut output).map(|_| output)
            })
        }
        fn joined(reader: thread::JoinHandle<std::io::Result<Vec<u8>>>) -> Result<Vec<u8>, String> {
            reader
                .join()
                .map_err(|_| "Tailscale CLI output reader panicked")?
                .map_err(|error| error.to_string())
        }
        let stdout = read_all(child.stdout.take().ok_or("Missing Tailscale CLI output")?);
        let stderr = read_all(child.stderr.take().ok_or("Missing Tailscale CLI errors")?);
        let deadline = Instant::now() + LOOKUP_TIMEOUT;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Tailscale CLI timed out".to_owned());
            }
            thread::sleep(Duration::from_millis(10));
        };
        Ok(CliOutput {
            status,
            stdout: joined(stdout)?,
            stderr: joined(stderr)?,
        })
    }
}

/// This PC's node's stable ID in the output of `tailscale status --json`, the same ID that
/// `tailscale whois` gives for it.
fn own_stable_id(output: &[u8]) -> Option<String> {
    let value = serde_json::from_slice::<serde_json::Value>(output).ok()?;
    let id = value.get("Self")?.get("ID")?.as_str()?;
    (!id.is_empty()).then(|| id.to_owned())
}

/// The node's stable ID in the output of `tailscale whois --json`.
fn stable_id(output: &[u8]) -> Option<String> {
    let value = serde_json::from_slice::<serde_json::Value>(output).ok()?;
    let id = value.get("Node")?.get("StableID")?.as_str()?;
    (!id.is_empty()).then(|| id.to_owned())
}

/// Whether an address is one Tailscale assigns to devices in a tailnet.
pub fn is_tailnet_address(address: IpAddr) -> bool {
    match address {
        // 100.64.0.0/10
        IpAddr::V4(address) => {
            let [first, second, ..] = address.octets();
            first == 100 && second & 0xc0 == 64
        }
        // fd7a:115c:a1e0::/48
        IpAddr::V6(address) => address.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// The HTTPS origin that Tailscale Serve exposes for the loopback remote server.
pub(crate) struct TailscaleOrigin {
    origin: String,
    host: String,
    port: u16,
}

impl TailscaleOrigin {
    pub(crate) fn parse(origin: &str) -> Result<Self, Box<dyn Error>> {
        let url = Url::parse(origin)?;
        let host = url.host_str().ok_or("HTTPS origin needs a hostname")?;
        if url.scheme() != "https"
            || !host.ends_with(".ts.net")
            || host == ".ts.net"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || url.port() == Some(0)
        {
            return Err("Expected a Tailscale HTTPS origin without a path".into());
        }
        Ok(Self {
            origin: url.origin().ascii_serialization(),
            host: host.to_owned(),
            port: url.port_or_known_default().ok_or("Missing HTTPS port")?,
        })
    }

    pub(crate) fn origin(&self) -> &str {
        &self.origin
    }

    pub(crate) fn host(&self) -> &str {
        &self.host
    }

    pub(crate) fn websocket_origin(&self) -> String {
        self.origin.replacen("https://", "wss://", 1)
    }

    /// Checks that a request arrived through Tailscale Serve for this origin.
    pub(crate) fn accepts_headers(&self, headers: &HeaderMap, require_origin: bool) -> bool {
        // These checks do not authenticate the proxy; only Serve should expose this loopback service.
        fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
            let mut values = headers.get_all(name).iter();
            let value = values.next()?.to_str().ok()?;
            if values.next().is_some() {
                return None;
            }
            Some(value)
        }
        let Some(host) = single(headers, "host")
            .filter(|value| !value.contains('@'))
            .and_then(|value| value.parse::<Authority>().ok())
        else {
            return false;
        };
        let port = match host.port() {
            Some(_) => match host.port_u16() {
                Some(port) => port,
                None => return false,
            },
            None => 443,
        };
        let origin = single(headers, "origin");
        let valid_origin = if require_origin {
            origin == Some(self.origin.as_str())
        } else {
            !headers.contains_key(header::ORIGIN) || origin == Some(self.origin.as_str())
        };
        host.host().eq_ignore_ascii_case(&self.host)
            && port == self.port
            && valid_origin
            && single(headers, "x-forwarded-proto") == Some("https")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn stable_id_is_read_from_whois_output() {
        assert_eq!(
            stable_id(br#"{"Node":{"ID":1,"StableID":"nAbC123CNTRL"},"UserProfile":{}}"#)
                .as_deref(),
            Some("nAbC123CNTRL")
        );
        for output in [
            &b"peer not found"[..],
            br#"{"Node":{"StableID":""}}"#,
            br#"{"Node":{}}"#,
            br#"{"Node":{"StableID":1}}"#,
        ] {
            assert_eq!(stable_id(output), None);
        }
    }

    #[test]
    fn own_stable_id_is_read_from_status_output() {
        assert_eq!(
            own_stable_id(br#"{"Self":{"ID":"nAbC123CNTRL","HostName":"pc"}}"#).as_deref(),
            Some("nAbC123CNTRL")
        );
        for output in [
            &b"not running"[..],
            br#"{"Self":{"ID":""}}"#,
            br#"{"Self":null}"#,
        ] {
            assert_eq!(own_stable_id(output), None);
        }
    }

    #[test]
    fn tailnet_addresses_are_only_tailscale_ranges() {
        for address in [
            "100.64.0.1",
            "100.127.255.254",
            "fd7a:115c:a1e0::1",
            "fd7a:115c:a1e0:ffff::1",
        ] {
            assert!(is_tailnet_address(address.parse().unwrap()), "{address}");
        }
        for address in [
            "100.63.255.255",
            "100.128.0.1",
            "192.0.2.1",
            "127.0.0.1",
            "fd7a:115c:a1e1::1",
            "2001:db8::1",
        ] {
            assert!(!is_tailnet_address(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn origin_must_be_https_and_have_no_extra_components() {
        for origin in [
            "http://host.example.ts.net",
            "https://example.com",
            "https://host.example.ts.net/path",
            "https://host.example.ts.net/?query=1",
            "https://name@host.example.ts.net",
            "https://host.example.ts.net:0",
        ] {
            assert!(TailscaleOrigin::parse(origin).is_err(), "{origin}");
        }
        let origin = TailscaleOrigin::parse("https://host.example.ts.net:8443").unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::HOST,
            HeaderValue::from_static("host.example.ts.net:8443"),
        );
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://host.example.ts.net:8443"),
        );
        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert!(origin.accepts_headers(&headers, true));
        headers.insert(
            header::HOST,
            HeaderValue::from_static("name@host.example.ts.net:8443"),
        );
        assert!(!origin.accepts_headers(&headers, true));
        headers.insert(
            header::HOST,
            HeaderValue::from_static("host.example.ts.net:999999"),
        );
        assert!(!origin.accepts_headers(&headers, true));
    }
}
