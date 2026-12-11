//! Primula's hub for an always-on PC without Primula, such as a Linux server: it pairs devices and
//! relays them to the games of the PCs it is the hub of. It runs as a service with `serve`, `setup`
//! makes it one, and its other commands manage the running service from the same machine.

use primula_remote_core::remote_server::{AuthServer, RelayControl};
use serde_json::{Value, json};
use std::{
    env,
    error::Error,
    ffi::OsString,
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    thread,
    time::Duration,
};

/// Where the relay keeps its devices, the PCs it is the hub of, and its control file.
const DEFAULT_DATA: &str = "/var/lib/primula-relay";
const DATABASE: &str = "remote-devices.sqlite3";
const CONTROL: &str = "control.json";
/// Where `setup` keeps the service's settings, which its systemd unit reads.
const ENVIRONMENT_FILE: &str = "/etc/primula-relay/relay.env";
const SERVICE: &str = "primula-relay";
/// The loopback port that Tailscale Serve forwards to, unless `setup` is given another.
const DEFAULT_PORT: u16 = 10039;
const DEFAULT_HTTPS_PORT: u16 = 443;

const USAGE: &str = "Usage:
  primula-relay setup [--https-port <port>] [--port <loopback-port>]
  primula-relay serve <https-origin> <data-directory> <loopback-port> <client-assets-directory>
  primula-relay [--data <data-directory>] pin
  primula-relay [--data <data-directory>] admin-pin
  primula-relay [--data <data-directory>] devices
  primula-relay [--data <data-directory>] revoke <device-id>
  primula-relay [--data <data-directory>] pcs
  primula-relay [--data <data-directory>] add-pc <https-origin> <hub-pin>
  primula-relay [--data <data-directory>] remove-pc <pc-id>
  primula-relay --version";

fn serve(origin: &str, data: &Path, port: u16, assets: &Path) -> Result<(), Box<dyn Error>> {
    let server = AuthServer::start_relay(
        origin,
        &data.join(DATABASE),
        port,
        assets,
        &data.join(CONTROL),
    )?;
    while !server.check()? {
        thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

/// Sends a command to the running relay and returns its result.
fn send(data: &Path, command: Value) -> Result<Value, Box<dyn Error>> {
    let control = std::fs::read(data.join(CONTROL)).map_err(|error| {
        format!(
            "Cannot read the relay's control file in {}; is the relay running, and may this user read it? ({error})",
            data.display()
        )
    })?;
    let control: RelayControl = serde_json::from_slice(&control)?;
    let stream = TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, control.port))
        .map_err(|error| format!("Cannot reach the relay; is it running? ({error})"))?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut output = &stream;
    writeln!(output, "{}", control.token)?;
    writeln!(output, "{command}")?;
    output.flush()?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let response: Value = serde_json::from_str(&line)
        .map_err(|_| "The relay closed the connection; check its log")?;
    if response["ok"] == true {
        Ok(response["data"].clone())
    } else {
        Err(response["error"].as_str().unwrap_or("Unknown error").into())
    }
}

/// The Tailscale CLI, which tests replace.
fn tailscale() -> OsString {
    env::var_os("PRIMULA_TAILSCALE_CLI").unwrap_or_else(|| "tailscale".into())
}

/// The relay's address in the tailnet, from the output of `tailscale status --json`.
fn tailnet_origin(status: &[u8], https_port: u16) -> Result<String, Box<dyn Error>> {
    let status: Value = serde_json::from_slice(status)?;
    let name = status["Self"]["DNSName"]
        .as_str()
        .map(|name| name.trim_end_matches('.'))
        .filter(|name| name.ends_with(".ts.net"))
        .ok_or(
            "This machine has no Tailscale address ending in .ts.net; check that it is logged in to Tailscale and that MagicDNS is on",
        )?;
    Ok(if https_port == DEFAULT_HTTPS_PORT {
        format!("https://{name}")
    } else {
        format!("https://{name}:{https_port}")
    })
}

fn environment(origin: &str, port: u16) -> String {
    format!("PRIMULA_RELAY_ORIGIN={origin}\nPRIMULA_RELAY_PORT={port}\n")
}

/// Runs a command that `setup` needs, letting it talk to the user, such as Tailscale asking to
/// enable HTTPS for the tailnet.
fn run_step(program: impl Into<OsString>, args: &[&str]) -> Result<(), Box<dyn Error>> {
    let program = program.into();
    let status = Command::new(&program)
        .args(args)
        .status()
        .map_err(|error| format!("Cannot run {}: {error}", program.to_string_lossy()))?;
    if !status.success() {
        return Err(format!("{} {} failed", program.to_string_lossy(), args.join(" ")).into());
    }
    Ok(())
}

/// Makes this machine a relay: points Tailscale Serve at the relay, starts the relay as a
/// service, and issues an admin PIN for the first PC that manages it.
fn setup(data: &Path, https_port: u16, port: u16) -> Result<(), Box<dyn Error>> {
    let status = Command::new(tailscale())
        .args(["status", "--json"])
        .output()
        .map_err(|error| format!("Cannot run tailscale; is Tailscale installed? ({error})"))?;
    if !status.status.success() {
        return Err("Tailscale is not running; start it and log in first".into());
    }
    let origin = tailnet_origin(&status.stdout, https_port)?;
    let file = Path::new(ENVIRONMENT_FILE);
    std::fs::create_dir_all(file.parent().expect("the file is in a directory"))
        .and_then(|()| std::fs::write(file, environment(&origin, port)))
        .map_err(|error| {
            format!("Cannot write {ENVIRONMENT_FILE}; run setup with sudo ({error})")
        })?;
    run_step(
        tailscale(),
        &[
            "serve",
            "--bg",
            &format!("--https={https_port}"),
            &format!("http://127.0.0.1:{port}"),
        ],
    )?;
    run_step("systemctl", &["enable", SERVICE])?;
    run_step("systemctl", &["restart", SERVICE])?;
    // The relay writes its control file once it listens.
    let mut attempts = 0;
    let pin = loop {
        match send(data, json!({ "action": "begin", "kind": "admin" })) {
            Ok(pin) => break pin,
            Err(_) if attempts < 60 => {
                attempts += 1;
                thread::sleep(Duration::from_millis(500));
            }
            Err(error) => {
                return Err(format!(
                    "The relay did not start; see journalctl -u {SERVICE} ({error})"
                )
                .into());
            }
        }
    };
    println!("The relay is running at {origin}");
    println!(
        "Admin PIN: {} (valid for {} seconds)",
        text(&pin["pin"]),
        pin["expires_in_seconds"]
    );
    println!(
        "In Primula on the PC that manages the relay, open Linux hub in the side menu and enter the address and this PIN."
    );
    println!("For a new PIN later, run: sudo primula-relay admin-pin");
    Ok(())
}

/// The value of `--name <value>` among `args`, or `default`.
fn port_option(args: &[&str], name: &str, default: u16) -> Result<u16, Box<dyn Error>> {
    match args.iter().position(|arg| *arg == name) {
        Some(index) => Ok(args
            .get(index + 1)
            .ok_or(USAGE)?
            .parse()
            .map_err(|_| format!("{name} needs a port number"))?),
        None => Ok(default),
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let (data, args) = match args {
        [option, data, rest @ ..] if option == "--data" => (PathBuf::from(data), rest),
        _ => (PathBuf::from(DEFAULT_DATA), args),
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["setup", options @ ..]
            if options
                .chunks(2)
                .all(|pair| matches!(pair, ["--https-port" | "--port", _])) =>
        {
            setup(
                &data,
                port_option(options, "--https-port", DEFAULT_HTTPS_PORT)?,
                port_option(options, "--port", DEFAULT_PORT)?,
            )
        }
        ["serve", origin, data, port, assets] => {
            serve(origin, Path::new(data), port.parse()?, Path::new(assets))
        }
        ["pin"] => {
            let pin = send(&data, json!({ "action": "begin", "kind": "device" }))?;
            println!(
                "PIN: {} (valid for {} seconds)",
                text(&pin["pin"]),
                pin["expires_in_seconds"]
            );
            println!("Open the relay's address on the device and enter this PIN.");
            Ok(())
        }
        ["admin-pin"] => {
            let pin = send(&data, json!({ "action": "begin", "kind": "admin" }))?;
            println!(
                "Admin PIN: {} (valid for {} seconds)",
                text(&pin["pin"]),
                pin["expires_in_seconds"]
            );
            println!(
                "Enter the relay's address and this PIN in Primula on the PC that manages it."
            );
            Ok(())
        }
        ["devices"] => {
            let devices = send(&data, json!({ "action": "list" }))?;
            for device in devices["devices"].as_array().into_iter().flatten() {
                println!(
                    "{}\t{}\t{}",
                    text(&device["id"]),
                    text(&device["kind"]),
                    text(&device["name"])
                );
            }
            Ok(())
        }
        ["revoke", id] => {
            send(&data, json!({ "action": "revoke", "id": id }))?;
            println!("Removed the device.");
            Ok(())
        }
        ["pcs"] => {
            let pcs = send(&data, json!({ "action": "list_peers" }))?;
            for pc in pcs["peers"].as_array().into_iter().flatten() {
                println!(
                    "{}\t{}\t{}\t{}",
                    text(&pc["id"]),
                    text(&pc["name"]),
                    text(&pc["origin"]),
                    text(&pc["status"])
                );
            }
            Ok(())
        }
        ["add-pc", origin, pin] => {
            let added = send(
                &data,
                json!({ "action": "add_peer", "origin": origin, "pin": pin }),
            )?;
            println!("Added {}.", text(&added["peer"]["name"]));
            Ok(())
        }
        ["remove-pc", id] => {
            send(&data, json!({ "action": "remove_peer", "id": id }))?;
            println!("Removed the PC.");
            Ok(())
        }
        ["--version"] => {
            println!("primula-relay {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_takes_the_address_from_tailscale() {
        let status = br#"{"Self":{"DNSName":"relay.tailnet.ts.net.","HostName":"relay"}}"#;
        assert_eq!(
            tailnet_origin(status, 443).unwrap(),
            "https://relay.tailnet.ts.net"
        );
        assert_eq!(
            tailnet_origin(status, 8443).unwrap(),
            "https://relay.tailnet.ts.net:8443"
        );
        assert!(tailnet_origin(br#"{"Self":{"DNSName":""}}"#, 443).is_err());
        assert_eq!(
            environment("https://relay.tailnet.ts.net", 10039),
            "PRIMULA_RELAY_ORIGIN=https://relay.tailnet.ts.net\nPRIMULA_RELAY_PORT=10039\n"
        );
        let options = ["--port", "10100"];
        assert_eq!(port_option(&options, "--port", 1).unwrap(), 10100);
        assert_eq!(port_option(&options, "--https-port", 443).unwrap(), 443);
        assert!(port_option(&["--port", "x"], "--port", 1).is_err());
    }
}
