//! Messages exchanged with the Sandboxie helper process. The helper reads one
//! JSON request from stdin, writes one JSON response to stdout and exits.
//! This file is shared by Primula and the helper binary.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Request {
    pub(crate) install_dir: Option<String>,
    pub(crate) operation: Operation,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(crate) enum Operation {
    /// Validates the installation and returns the path of Start.exe.
    Locate,
    /// Inspects each process in order.
    Inspect { processes: Vec<ProcessQuery> },
    /// Returns the folder that holds a box's files.
    BoxPath { box_name: String },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProcessQuery {
    pub(crate) pid: u32,
    pub(crate) executable_path: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SandboxedProcess {
    pub(crate) box_name: String,
    pub(crate) virtual_executable_path: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(crate) enum Response {
    /// Sandboxie is not installed, not running, or could not be loaded.
    Unavailable {
        error: String,
    },
    Failed {
        error: String,
    },
    Located {
        start_exe: String,
    },
    /// One result per requested process, in request order. `None` means the
    /// process is not sandboxed.
    Inspected {
        results: Vec<Result<Option<SandboxedProcess>, String>>,
    },
    BoxPath {
        file_path: String,
    },
}
