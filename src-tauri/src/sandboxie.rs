//! Sandboxie access through the helper process (primula-sandboxie.exe).
//! SbieDll.dll is never loaded into Primula: a fault in it only ends the
//! helper, and a new helper is started for every request, so a DLL replaced
//! by a Sandboxie update is picked up without restarting Primula.

pub(crate) mod boxes;
mod protocol;
pub(crate) mod reminder;

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub(crate) use protocol::SandboxedProcess;
use protocol::{Operation, ProcessQuery, Request, Response};

const HELPER_NAME: &str = "primula-sandboxie.exe";
const HELPER_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE: u64 = 4 << 20;

#[derive(Debug)]
pub(crate) enum Error {
    /// Sandboxie is not installed, not running, or could not be loaded.
    Unavailable(String),
    /// The request failed, including failures of the helper process itself.
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(error) => write!(f, "Sandboxie is unavailable: {error}"),
            Self::Failed(error) => f.write_str(error),
        }
    }
}

pub(crate) fn start_exe(install_dir: Option<&str>) -> Result<PathBuf, Error> {
    match call(install_dir, Operation::Locate)? {
        Response::Located { start_exe } => Ok(PathBuf::from(start_exe)),
        response => Err(unexpected(&response)),
    }
}

/// The folder of a box's files, whether or not it exists yet.
pub(crate) fn box_path(install_dir: Option<&str>, box_name: &str) -> Result<PathBuf, Error> {
    let operation = Operation::BoxPath {
        box_name: box_name.to_owned(),
    };
    match call(install_dir, operation)? {
        Response::BoxPath { file_path } => Ok(PathBuf::from(file_path)),
        response => Err(unexpected(&response)),
    }
}

/// Inspects processes given as (process ID, executable path). Returns one
/// result per process in the same order; `None` means not sandboxed.
pub(crate) fn inspect_processes(
    install_dir: Option<&str>,
    processes: &[(u32, &str)],
) -> Result<Vec<Result<Option<SandboxedProcess>, String>>, Error> {
    let processes = processes
        .iter()
        .map(|&(pid, path)| ProcessQuery {
            pid,
            executable_path: path.to_owned(),
        })
        .collect::<Vec<_>>();
    let count = processes.len();
    match call(install_dir, Operation::Inspect { processes })? {
        Response::Inspected { results } if results.len() == count => Ok(results),
        response => Err(unexpected(&response)),
    }
}

pub(crate) fn inspect_process(
    install_dir: Option<&str>,
    pid: u32,
    exe_path: &str,
) -> Result<Option<SandboxedProcess>, Error> {
    inspect_processes(install_dir, &[(pid, exe_path)])?
        .pop()
        .ok_or_else(|| Error::Failed("The Sandboxie helper returned no result".into()))?
        .map_err(Error::Failed)
}

fn unexpected(response: &Response) -> Error {
    Error::Failed(format!(
        "Unexpected response from the Sandboxie helper: {response:?}"
    ))
}

fn call(install_dir: Option<&str>, operation: Operation) -> Result<Response, Error> {
    let request = serde_json::to_vec(&Request {
        install_dir: install_dir.map(str::to_owned),
        operation,
    })
    .map_err(|error| Error::Failed(format!("Failed to encode the helper request: {error}")))?;
    let output = run_helper(&helper_path()?, request)?;
    match serde_json::from_slice(&output) {
        Ok(Response::Unavailable { error }) => Err(Error::Unavailable(error)),
        Ok(Response::Failed { error }) => Err(Error::Failed(error)),
        Ok(response) => Ok(response),
        Err(error) => Err(Error::Failed(format!(
            "Invalid response from the Sandboxie helper: {error}"
        ))),
    }
}

pub(crate) fn helper_path() -> Result<PathBuf, Error> {
    let executable = std::env::current_exe()
        .map_err(|error| Error::Failed(format!("Failed to locate Primula: {error}")))?;
    let directory = executable
        .parent()
        .ok_or_else(|| Error::Failed("Primula executable has no directory".into()))?;
    let helper = directory.join(HELPER_NAME);
    // Test executables are built in a directory below the helper.
    #[cfg(test)]
    if let Some(candidate) = directory
        .ancestors()
        .map(|directory| directory.join(HELPER_NAME))
        .find(|candidate| candidate.is_file())
    {
        return Ok(candidate);
    }
    if helper.is_file() {
        Ok(helper)
    } else {
        Err(Error::Failed(format!(
            "The Sandboxie helper is missing: {}",
            helper.display()
        )))
    }
}

fn run_helper(helper: &std::path::Path, request: Vec<u8>) -> Result<Vec<u8>, Error> {
    let deadline = Instant::now() + HELPER_TIMEOUT;
    let mut child = Command::new(helper)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| Error::Failed(format!("Failed to start the Sandboxie helper: {error}")))?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        stop(&mut child);
        return Err(Error::Failed(
            "The Sandboxie helper has no standard I/O".into(),
        ));
    };
    let (sender, receiver) = mpsc::channel();
    let io = std::thread::Builder::new()
        .name("sandboxie-helper-io".into())
        .spawn(move || {
            let result = stdin.write_all(&request).and_then(|()| {
                // Closing stdin signals the end of the request.
                drop(stdin);
                let mut output = Vec::new();
                stdout
                    .take(MAX_RESPONSE + 1)
                    .read_to_end(&mut output)
                    .map(|_| output)
            });
            let _ = sender.send(result);
        });
    if let Err(error) = io {
        stop(&mut child);
        return Err(Error::Failed(format!(
            "Failed to communicate with the Sandboxie helper: {error}"
        )));
    }
    let output = match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            stop(&mut child);
            return Err(Error::Failed(format!(
                "Failed to communicate with the Sandboxie helper: {error}"
            )));
        }
        Err(_) => {
            stop(&mut child);
            return Err(Error::Failed("The Sandboxie helper timed out".into()));
        }
    };
    let status = wait_until(&mut child, deadline)?;
    if !status.success() {
        return Err(Error::Failed(format!(
            "The Sandboxie helper exited abnormally: {status}"
        )));
    }
    if output.len() as u64 > MAX_RESPONSE {
        return Err(Error::Failed(
            "The Sandboxie helper response is too large".into(),
        ));
    }
    Ok(output)
}

fn wait_until(child: &mut Child, deadline: Instant) -> Result<ExitStatus, Error> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                stop(&mut *child);
                return Err(Error::Failed("The Sandboxie helper timed out".into()));
            }
            Err(error) => {
                stop(&mut *child);
                return Err(Error::Failed(format!(
                    "Failed to wait for the Sandboxie helper: {error}"
                )));
            }
        }
    }
}

fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires a built helper and an installed, running Sandboxie service and driver"]
    fn helper_round_trip() {
        assert!(super::start_exe(None).unwrap().is_file());
        let image = std::env::current_exe().unwrap();
        let image = image.to_str().unwrap();
        let pid = std::process::id();
        assert!(super::inspect_process(None, pid, image).unwrap().is_none());
        let results =
            super::inspect_processes(None, &[(pid, image), (pid, "C:\not-the-image.exe")]).unwrap();
        assert!(matches!(results[0], Ok(None)));
        assert!(results[1].is_err());
        assert!(matches!(
            super::inspect_processes(Some("C:\\"), &[]),
            Err(super::Error::Unavailable(_))
        ));
    }
}
