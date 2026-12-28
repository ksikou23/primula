//! Runs the remote server for Primula and carries out the parent commands that need this
//! program: streaming and bringing a game to the foreground.

use crate::remote_server::{AuthServer, Lifetime, ParentCommand};
use std::{
    error::Error,
    io::{self, IsTerminal, Write},
    path::Path,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

/// Shorter than the time a device waits for a stream to start, and than the time Primula waits
/// before it stops this program.
const GSTREAMER_WAIT: Duration = Duration::from_secs(5);

/// `idle` tells that no device had used the stream, so that Primula keeps the game quiet on the PC.
fn emit_stream_ended(idle: bool) -> io::Result<()> {
    let mut output = io::stdout().lock();
    serde_json::to_writer(
        &mut output,
        &serde_json::json!({ "event": "stream_ended", "idle": idle }),
    )?;
    output.write_all(b"\n")?;
    output.flush()
}

/// Initializes GStreamer before a stream needs it. Without its plugin cache, it examines every
/// plugin, which can take longer than Primula waits for a stream to start.
fn prepare_gstreamer() -> io::Result<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("gstreamer-init".to_owned())
        .spawn(|| {
            // Starting a stream initializes it again and reports the error.
            if let Err(error) = gstreamer::init() {
                eprintln!("Failed to initialize GStreamer: {error}");
            }
        })
}

/// Returns whether the thread finished within the timeout.
fn wait_until_finished(task: &thread::JoinHandle<()>, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while !task.is_finished() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
    true
}

pub fn run(origin: &str, path: &Path, port: u16) -> Result<(), Box<dyn Error>> {
    serve(origin, path, port, None, Lifetime::Diagnostic)
}

pub fn serve(
    origin: &str,
    path: &Path,
    port: u16,
    assets: Option<&Path>,
    lifetime: Lifetime,
) -> Result<(), Box<dyn Error>> {
    serve_inner(origin, path, port, assets, lifetime, false)
}

pub fn serve_synthetic_diagnostic(
    origin: &str,
    path: &Path,
    port: u16,
) -> Result<(), Box<dyn Error>> {
    serve_inner(origin, path, port, None, Lifetime::Diagnostic, true)
}

/// A pairing server that also streams a test pattern, for tests of a hub that relays another PC's
/// game management and stream.
pub fn serve_synthetic_pairing(
    origin: &str,
    path: &Path,
    port: u16,
    assets: &Path,
) -> Result<(), Box<dyn Error>> {
    serve_inner(origin, path, port, Some(assets), Lifetime::Managed, true)
}

fn serve_inner(
    origin: &str,
    path: &Path,
    port: u16,
    assets: Option<&Path>,
    lifetime: Lifetime,
    allow_synthetic: bool,
) -> Result<(), Box<dyn Error>> {
    if io::stdout().is_terminal() {
        return Err("Remote server requires a trusted parent process".into());
    }
    let (commands_tx, commands_rx) = mpsc::channel();
    let server = AuthServer::start(
        origin,
        path,
        port,
        None,
        assets,
        lifetime,
        Some(commands_tx),
    )?;
    let gstreamer = prepare_gstreamer()?;
    let mut streams = crate::webrtc::StreamManager::new(
        Arc::clone(&server.upstream),
        Some(Arc::clone(&server.audit)),
    );
    while !server.check()? {
        while let Ok(request) = commands_rx.try_recv() {
            let was_active = streams.active();
            let result = match request.command {
                // Devices try again after this error.
                ParentCommand::StartStream { .. }
                    if !wait_until_finished(&gstreamer, GSTREAMER_WAIT) =>
                {
                    eprintln!("GStreamer is still being initialized");
                    Err("stream_start_failed".to_owned())
                }
                ParentCommand::StartStream {
                    hwnd,
                    pid,
                    owner_device_id,
                    quality,
                    idle_stop_minutes,
                } => {
                    #[cfg(windows)]
                    {
                        streams
                            .start_window(hwnd, pid, owner_device_id, quality, idle_stop_minutes)
                            .map(|()| serde_json::json!({}))
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = (hwnd, pid, owner_device_id, quality, idle_stop_minutes);
                        Err("Window streaming is only supported on Windows".to_owned())
                    }
                }
                ParentCommand::StopStream {} => streams.stop().map(|()| serde_json::json!({})),
                ParentCommand::StopStreamForSwitch {
                    device_id,
                    confirmation,
                } => streams.stop_for_switch(&device_id, confirmation.as_deref()),
                ParentCommand::StreamStatus {} => Ok(streams.status()),
                ParentCommand::StartSynthetic {} if allow_synthetic => {
                    streams.start_synthetic().map(|()| serde_json::json!({}))
                }
                ParentCommand::StartSynthetic {} => {
                    Err("Synthetic streaming is only available in diagnostic mode".to_owned())
                }
                ParentCommand::Foreground { hwnd, pid } => {
                    #[cfg(windows)]
                    {
                        crate::input::activate_window(hwnd, pid)
                            .map(|()| serde_json::json!({}))
                            .map_err(|error| error.to_string())
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = (hwnd, pid);
                        Err("Foreground activation is only supported on Windows".to_owned())
                    }
                }
                _ => Err("Invalid stream command".to_owned()),
            };
            // Report the end before the reply so the parent never sees a stale active stream.
            if was_active && !streams.active() {
                emit_stream_ended(streams.ended_idle()?)?;
            }
            if was_active != streams.active() {
                server.games_changed();
            }
            if request.reply.send(result).is_err() {
                return Err("Parent command response receiver stopped".into());
            }
        }
        let was_active = streams.active();
        let checked = streams.check();
        if was_active && !streams.active() {
            emit_stream_ended(streams.ended_idle()?)?;
            server.games_changed();
        }
        checked?;
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_a_thread_no_longer_than_the_timeout() {
        let (finish, finished) = mpsc::channel::<()>();
        let task = thread::spawn(move || {
            let _ = finished.recv();
        });
        assert!(!wait_until_finished(&task, Duration::from_millis(50)));
        drop(finish);
        assert!(wait_until_finished(&task, Duration::from_secs(5)));
    }
}
