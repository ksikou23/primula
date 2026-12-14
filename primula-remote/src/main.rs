mod capture;
#[cfg(windows)]
mod data_input;
#[cfg(windows)]
mod dialog_capture;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod menu_bar;
#[cfg(windows)]
mod power_request;
mod server;
#[cfg(windows)]
mod timer_resolution;
mod webrtc;
#[cfg(windows)]
mod window_placement;

use gstreamer as gst;
use primula_remote_core::{
    audit, client_requests, pairing, remote_server, signalling, signalling_proxy, tailscale,
};
use serde::Serialize;
use std::{env, error::Error, process::ExitCode};

const REQUIRED_ELEMENTS: &[&str] = &[
    "webrtcsink",
    "d3d11screencapturesrc",
    "d3d11convert",
    "d3d11download",
    "wasapi2src",
    "imagefreeze",
    "queue",
    "videoconvert",
    "audioconvert",
    "volume",
    "audioresample",
    "opusenc",
];
const H264_ENCODERS: &[&str] = &["nvh264enc", "qsvh264enc", "amfh264enc", "mfh264enc"];

#[derive(Serialize)]
struct ElementAvailability {
    name: &'static str,
    present: bool,
}

#[derive(Serialize)]
struct Probe {
    gstreamer_version: String,
    required_elements: Vec<ElementAvailability>,
    h264_encoders: Vec<ElementAvailability>,
}

fn availability(
    names: &[&'static str],
    is_present: impl Fn(&str) -> bool,
) -> Vec<ElementAvailability> {
    names
        .iter()
        .map(|&name| ElementAvailability {
            name,
            present: is_present(name),
        })
        .collect()
}

fn probe() -> Result<Probe, Box<dyn Error>> {
    gst::init()?;
    let is_present = |name: &str| gst::ElementFactory::find(name).is_some();
    Ok(Probe {
        gstreamer_version: gst::version_string().to_string(),
        required_elements: availability(REQUIRED_ELEMENTS, is_present),
        h264_encoders: availability(H264_ENCODERS, is_present),
    })
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [arg] if arg == "--probe" => println!("{}", serde_json::to_string(&probe()?)?),
        [arg, path] if arg == "--pairing-stdio" => {
            pairing::run(std::path::Path::new(path))?;
        }
        [arg, origin, path, port] if arg == "--tailscale-auth-check" => {
            server::run(origin, std::path::Path::new(path), port.parse::<u16>()?)?;
        }
        [arg, origin, path, port] if arg == "--tailscale-managed-synthetic-check" => {
            server::serve_synthetic_diagnostic(origin, std::path::Path::new(path), port.parse()?)?;
        }
        [arg, origin, path, port, assets] if arg == "--tailscale-pairing-server" => {
            server::serve(
                origin,
                std::path::Path::new(path),
                port.parse()?,
                Some(std::path::Path::new(assets)),
                remote_server::Lifetime::Managed,
            )?;
        }
        [arg, origin, path, port, assets] if arg == "--tailscale-pairing-synthetic-check" => {
            server::serve_synthetic_pairing(
                origin,
                std::path::Path::new(path),
                port.parse()?,
                std::path::Path::new(assets),
            )?;
        }
        [arg, origin, path, port, assets @ ..]
            if arg == "--tailscale-synthetic-check" && assets.len() <= 1 =>
        {
            webrtc::run(
                capture::CaptureSource::Synthetic,
                0,
                webrtc::InputMode::None,
                Some(webrtc::AuthConfig {
                    origin,
                    database: std::path::Path::new(path),
                    port: port.parse()?,
                    assets: assets.first().map(std::path::Path::new),
                }),
            )?;
        }
        #[cfg(windows)]
        [arg, origin, path, port, hwnd, pid, assets @ ..]
            if arg == "--tailscale-window-data-check" && assets.len() <= 1 =>
        {
            let (hwnd, pid) = window_target(hwnd, pid)?;
            webrtc::run(
                capture::CaptureSource::Window { hwnd, pid },
                0,
                webrtc::InputMode::DataChannel,
                Some(webrtc::AuthConfig {
                    origin,
                    database: std::path::Path::new(path),
                    port: port.parse()?,
                    assets: assets.first().map(std::path::Path::new),
                }),
            )?;
        }
        #[cfg(windows)]
        [arg, origin, path, port, hwnd, pid, assets] if arg == "--tailscale-window-server" => {
            let (hwnd, pid) = window_target(hwnd, pid)?;
            webrtc::serve_window(
                hwnd,
                pid,
                webrtc::AuthConfig {
                    origin,
                    database: std::path::Path::new(path),
                    port: port.parse()?,
                    assets: Some(std::path::Path::new(assets)),
                },
            )?;
        }
        [arg, mode] if arg == "--capture-check" && mode == "--synthetic" => {
            let result = capture::check(capture::CaptureSource::Synthetic)?;
            println!("{}", serde_json::to_string(&result)?);
        }
        [arg, port] if arg == "--webrtc-synthetic" => {
            let port = port.parse::<u16>()?;
            webrtc::run(
                capture::CaptureSource::Synthetic,
                port,
                webrtc::InputMode::None,
                None,
            )?;
        }
        [arg, port, hwnd, pid] if arg == "--webrtc-window-check" => {
            let port = port.parse::<u16>()?;
            let (hwnd, pid) = window_target(hwnd, pid)?;
            webrtc::run(
                capture::CaptureSource::Window { hwnd, pid },
                port,
                webrtc::InputMode::None,
                None,
            )?;
        }
        #[cfg(windows)]
        [arg, port, hwnd, pid] if arg == "--webrtc-window-input-check" => {
            let port = port.parse::<u16>()?;
            let (hwnd, pid) = window_target(hwnd, pid)?;
            webrtc::run(
                capture::CaptureSource::Window { hwnd, pid },
                port,
                webrtc::InputMode::Parent,
                None,
            )?;
        }
        #[cfg(windows)]
        [arg, port, hwnd, pid] if arg == "--webrtc-window-data-check" => {
            let port = port.parse::<u16>()?;
            let (hwnd, pid) = window_target(hwnd, pid)?;
            webrtc::run(
                capture::CaptureSource::Window { hwnd, pid },
                port,
                webrtc::InputMode::DataChannel,
                None,
            )?;
        }
        [arg, hwnd, pid] if arg == "--capture-check" => {
            let (hwnd, pid) = window_target(hwnd, pid)?;
            let result = capture::check(capture::CaptureSource::Window { hwnd, pid })?;
            println!("{}", serde_json::to_string(&result)?);
        }
        #[cfg(windows)]
        [arg, hwnd, pid] if arg == "--input-stdio" => {
            let (hwnd, pid) = window_target(hwnd, pid)?;
            input::run(hwnd, pid)?;
        }
        _ => {
            return Err(
                "Usage: primula-remote --probe | --pairing-stdio <database-path> | --tailscale-auth-check <https-origin> <database-path> <loopback-port> | --tailscale-managed-synthetic-check <https-origin> <database-path> <loopback-port> | --tailscale-pairing-server <https-origin> <database-path> <loopback-port> <client-assets-directory> | --tailscale-pairing-synthetic-check <https-origin> <database-path> <loopback-port> <client-assets-directory> | --tailscale-synthetic-check <https-origin> <database-path> <loopback-port> [client-assets-directory] | --tailscale-window-data-check <https-origin> <database-path> <loopback-port> <window-handle> <process-id> [client-assets-directory] | --tailscale-window-server <https-origin> <database-path> <loopback-port> <window-handle> <process-id> <client-assets-directory> | --capture-check --synthetic | --capture-check <window-handle> <process-id> | --input-stdio <window-handle> <process-id> | --webrtc-synthetic <loopback-port> | --webrtc-window-check <loopback-port> <window-handle> <process-id> | --webrtc-window-input-check <loopback-port> <window-handle> <process-id> | --webrtc-window-data-check <loopback-port> <window-handle> <process-id>"
                    .into(),
            );
        }
    }
    Ok(())
}

/// The window handle and process ID given on the command line, which must both be nonzero.
fn window_target(hwnd: &str, pid: &str) -> Result<(usize, u32), Box<dyn Error>> {
    let hwnd = hwnd.parse::<usize>()?;
    let pid = pid.parse::<u32>()?;
    if hwnd == 0 || pid == 0 {
        return Err("Window handle and process ID must be nonzero".into());
    }
    Ok((hwnd, pid))
}

fn main() -> ExitCode {
    match run() {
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
    fn availability_reports_present_and_missing_elements() {
        let result = availability(&["present", "missing"], |name| name == "present");
        let json = serde_json::to_value(result).unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                { "name": "present", "present": true },
                { "name": "missing", "present": false }
            ])
        );
    }
}
