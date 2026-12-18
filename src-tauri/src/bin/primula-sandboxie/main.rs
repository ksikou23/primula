//! Sandboxie helper. SbieDll.dll is loaded only in this short-lived process, so
//! a fault in the DLL or a DLL replaced by a Sandboxie update cannot stop
//! Primula. Primula starts this helper for each request.

#[cfg(windows)]
mod native;
#[path = "../../sandboxie/protocol.rs"]
mod protocol;

#[cfg(windows)]
fn main() {
    use std::io::{Read, Write};

    use protocol::{Request, Response};

    const MAX_REQUEST: u64 = 1 << 20;

    let mut input = Vec::new();
    let response = match std::io::stdin()
        .take(MAX_REQUEST + 1)
        .read_to_end(&mut input)
    {
        Err(error) => Response::Failed {
            error: format!("Failed to read the helper request: {error}"),
        },
        Ok(_) if input.len() as u64 > MAX_REQUEST => Response::Failed {
            error: "The helper request is too large".into(),
        },
        Ok(_) => match serde_json::from_slice::<Request>(&input) {
            Ok(request) => handle(request),
            Err(error) => Response::Failed {
                error: format!("Invalid helper request: {error}"),
            },
        },
    };
    let mut stdout = std::io::stdout().lock();
    let written = serde_json::to_writer(&mut stdout, &response)
        .map_err(std::io::Error::from)
        .and_then(|()| stdout.flush());
    if let Err(error) = written {
        eprintln!("Failed to write the helper response: {error}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn handle(request: protocol::Request) -> protocol::Response {
    use protocol::{Operation, Response};

    let api = match native::Sandboxie::connect(request.install_dir.as_deref()) {
        Ok(api) => api,
        Err(error) => return Response::Unavailable { error },
    };
    match request.operation {
        Operation::Locate => match api.start_exe() {
            Ok(path) => match path.into_os_string().into_string() {
                Ok(start_exe) => Response::Located { start_exe },
                Err(_) => Response::Failed {
                    error: "Start.exe path is not valid Unicode".into(),
                },
            },
            Err(error) => Response::Failed { error },
        },
        Operation::Inspect { processes } => Response::Inspected {
            results: processes
                .iter()
                .map(|process| api.inspect_process(process.pid, &process.executable_path))
                .collect(),
        },
        Operation::BoxPath { box_name } => match api.box_path(&box_name) {
            Ok(file_path) => Response::BoxPath { file_path },
            Err(error) => Response::Failed { error },
        },
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The Sandboxie helper is only supported on Windows");
    std::process::exit(1);
}
