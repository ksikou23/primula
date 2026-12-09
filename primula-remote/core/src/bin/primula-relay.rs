//! Primula's hub for an always-on PC without Primula, such as a Linux server: it pairs devices and
//! relays them to the games of the PCs it is the hub of. It runs as a service with `serve`, and
//! its other commands manage the running service from the same machine.

use primula_remote_core::remote_server::{AuthServer, RelayControl};
use serde_json::{Value, json};
use std::{
    env,
    error::Error,
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
    time::Duration,
};

/// Where the relay keeps its devices, the PCs it is the hub of, and its control file.
const DEFAULT_DATA: &str = "/var/lib/primula-relay";
const DATABASE: &str = "remote-devices.sqlite3";
const CONTROL: &str = "control.json";

const USAGE: &str = "Usage:
  primula-relay serve <https-origin> <data-directory> <loopback-port> <client-assets-directory>
  primula-relay [--data <data-directory>] pin
  primula-relay [--data <data-directory>] admin-pin
  primula-relay [--data <data-directory>] devices
  primula-relay [--data <data-directory>] revoke <device-id>
  primula-relay [--data <data-directory>] pcs
  primula-relay [--data <data-directory>] add-pc <https-origin> <hub-pin>
  primula-relay [--data <data-directory>] remove-pc <pc-id>";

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
