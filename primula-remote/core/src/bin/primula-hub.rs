//! Primula's remote for a PC that does not stream, such as one without GStreamer: it pairs
//! devices, and lists, launches and streams the games of the other PCs it is the hub of. Primula
//! starts it in place of `primula-remote`, with the same arguments and commands.

use primula_remote_core::remote_server::{AuthServer, HostRequest, Lifetime, ParentCommand};
use std::{
    env,
    error::Error,
    io::{self, IsTerminal},
    path::Path,
    process::ExitCode,
    sync::mpsc,
    thread,
    time::Duration,
};

/// Answers a command for this PC's stream as a PC whose stream never starts.
fn answer(command: ParentCommand) -> Result<serde_json::Value, String> {
    match command {
        ParentCommand::StopStream {} => Ok(serde_json::json!({})),
        ParentCommand::StreamStatus {} => {
            Ok(serde_json::json!({ "active": false, "error": null, "quality": null }))
        }
        ParentCommand::StopStreamForSwitch { .. } => Err("No active stream".to_owned()),
        _ => Err("stream_unavailable".to_owned()),
    }
}

fn serve(origin: &str, path: &Path, port: u16, assets: &Path) -> Result<(), Box<dyn Error>> {
    if io::stdout().is_terminal() {
        return Err("Remote server requires a trusted parent process".into());
    }
    let (commands_tx, commands_rx) = mpsc::channel::<HostRequest>();
    let server = AuthServer::start(
        origin,
        path,
        port,
        None,
        Some(assets),
        Lifetime::Managed,
        Some(commands_tx),
    )?;
    while !server.check()? {
        while let Ok(request) = commands_rx.try_recv() {
            if request.reply.send(answer(request.command)).is_err() {
                return Err("Parent command response receiver stopped".into());
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let result = match args.as_slice() {
        [arg, origin, path, port, assets] if arg == "--tailscale-pairing-server" => {
            match port.parse() {
                Ok(port) => serve(origin, Path::new(path), port, Path::new(assets)),
                Err(error) => Err(error.into()),
            }
        }
        _ => Err("Usage: primula-hub --tailscale-pairing-server <https-origin> <database-path> <loopback-port> <client-assets-directory>".into()),
    };
    match result {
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
    fn stream_commands_are_answered_as_with_no_stream() {
        assert_eq!(
            answer(ParentCommand::StopStream {}),
            Ok(serde_json::json!({}))
        );
        assert_eq!(
            answer(ParentCommand::StreamStatus {}),
            Ok(serde_json::json!({ "active": false, "error": null, "quality": null }))
        );
        assert_eq!(
            answer(ParentCommand::StopStreamForSwitch {
                device_id: "device".to_owned(),
                confirmation: None,
            }),
            Err("No active stream".to_owned())
        );
        assert_eq!(
            answer(ParentCommand::StartSynthetic {}),
            Err("stream_unavailable".to_owned())
        );
    }
}
