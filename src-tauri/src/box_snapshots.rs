//! Snapshots of Sandboxie boxes, to bring a box back to an earlier state such as just after a
//! game was installed. A snapshot belongs to a box, so restoring one affects every game launched
//! in that box.

mod store;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{Emitter, Manager};

use store::{Manifest, Store};

const STORE_FOLDER: &str = "box-snapshots";
const MAX_LABEL_LENGTH: usize = 100;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// How long the processes of a box may take to end once Sandboxie has been asked to end them.
const STOP_TIMEOUT: Duration = Duration::from_secs(15);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(250);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The box whose snapshot is being taken or restored. One operation runs at a time.
#[derive(Default)]
pub(crate) struct BoxSnapshots {
    operation: Mutex<Option<String>>,
}

impl BoxSnapshots {
    /// Whether a box is being snapshotted or restored, when nothing should start in it.
    pub(crate) fn is_busy(&self, box_name: &str) -> bool {
        self.operation
            .lock()
            .ok()
            .and_then(|operation| operation.clone())
            .is_some_and(|busy| busy.eq_ignore_ascii_case(box_name))
    }

    fn begin(&self, box_name: &str) -> Result<Operation<'_>, String> {
        let mut operation = self.operation.lock().map_err(|_| "box_snapshot_error")?;
        if operation.is_some() {
            return Err("box_snapshot_busy".to_owned());
        }
        *operation = Some(box_name.to_owned());
        Ok(Operation(self))
    }
}

struct Operation<'a>(&'a BoxSnapshots);

impl Drop for Operation<'_> {
    fn drop(&mut self) {
        if let Ok(mut operation) = self.0.operation.lock() {
            *operation = None;
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BoxSnapshotList {
    box_name: String,
    /// The games launched in the box, which a restore affects.
    game_ids: Vec<String>,
    /// Newest first.
    snapshots: Vec<BoxSnapshot>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BoxSnapshot {
    id: String,
    label: String,
    created_at: String,
    size: u64,
}

impl From<&Manifest> for BoxSnapshot {
    fn from(manifest: &Manifest) -> Self {
        Self {
            id: manifest.id.clone(),
            label: manifest.label.clone(),
            created_at: manifest.created_at.clone(),
            size: manifest.size(),
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent<'a> {
    box_name: &'a str,
    done: u64,
    total: u64,
}

#[tauri::command]
pub(crate) async fn list_box_snapshots(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<BoxSnapshotList, String> {
    blocking(move || {
        let box_name = crate::games::sandboxie_box(&app, &game_id)?;
        let game_ids = crate::games::games_in_sandboxie_box(&app, &box_name)?;
        let snapshots = list(&open_store(&app)?, &box_name)?
            .iter()
            .rev()
            .map(BoxSnapshot::from)
            .collect();
        Ok(BoxSnapshotList {
            box_name,
            game_ids,
            snapshots,
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn create_box_snapshot(
    app: tauri::AppHandle,
    game_id: String,
    label: String,
) -> Result<BoxSnapshot, String> {
    let label = label.trim().to_owned();
    if label.is_empty() || label.chars().count() > MAX_LABEL_LENGTH {
        return Err("invalid_label".to_owned());
    }
    blocking(move || {
        let box_name = crate::games::sandboxie_box(&app, &game_id)?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&box_name)?;
        let folder = prepare_box(&app, &box_name)?;
        let store = open_store(&app)?;
        let previous = list(&store, &box_name)?.pop();
        let manifest = store
            .capture(
                &folder,
                &label,
                &box_name,
                previous.as_ref(),
                &mut progress(&app, &box_name),
            )
            .map_err(|error| file_error("take a snapshot of", &box_name, &error))?;
        Ok(BoxSnapshot::from(&manifest))
    })
    .await
}

#[tauri::command]
pub(crate) async fn restore_box_snapshot(
    app: tauri::AppHandle,
    game_id: String,
    snapshot_id: String,
) -> Result<(), String> {
    blocking(move || {
        let box_name = crate::games::sandboxie_box(&app, &game_id)?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&box_name)?;
        let store = open_store(&app)?;
        let manifest = read(&store, &box_name, &snapshot_id)?;
        let folder = prepare_box(&app, &box_name)?;
        store
            .restore(&manifest, &folder, &mut progress(&app, &box_name))
            .map_err(|error| file_error("restore", &box_name, &error))?;
        crate::running_games::request_refresh(&app);
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_box_snapshot(
    app: tauri::AppHandle,
    game_id: String,
    snapshot_id: String,
) -> Result<(), String> {
    blocking(move || {
        let box_name = crate::games::sandboxie_box(&app, &game_id)?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&box_name)?;
        let store = open_store(&app)?;
        read(&store, &box_name, &snapshot_id)?;
        store.delete(&snapshot_id).map_err(|error| {
            eprintln!("Failed to delete a box snapshot: {error}");
            "box_snapshot_error".to_owned()
        })
    })
    .await
}

async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| {
            eprintln!("Box snapshot task failed: {error}");
            "box_snapshot_error".to_owned()
        })?
}

fn open_store(app: &tauri::AppHandle) -> Result<Store, String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|error| {
            eprintln!("Failed to locate the app data folder: {error}");
            "box_snapshot_error".to_owned()
        })?
        .join(STORE_FOLDER);
    Store::open(&path).map_err(|error| {
        eprintln!("Failed to open the box snapshot store: {error}");
        "box_snapshot_error".to_owned()
    })
}

/// The snapshots of a box, oldest first.
fn list(store: &Store, box_name: &str) -> Result<Vec<Manifest>, String> {
    Ok(store
        .list()
        .map_err(|error| {
            eprintln!("Failed to list box snapshots: {error}");
            "box_snapshot_error".to_owned()
        })?
        .into_iter()
        .filter(|manifest| manifest.box_name.eq_ignore_ascii_case(box_name))
        .collect())
}

/// A snapshot of the box, which a game's request may only name for its own box.
fn read(store: &Store, box_name: &str, snapshot_id: &str) -> Result<Manifest, String> {
    let manifest = store.read(snapshot_id).map_err(|error| {
        eprintln!("Failed to read a box snapshot: {error}");
        "snapshot_not_found".to_owned()
    })?;
    if manifest.box_name.eq_ignore_ascii_case(box_name) {
        Ok(manifest)
    } else {
        Err("snapshot_not_found".to_owned())
    }
}

/// Ends the programs in a box, whose files are open while they run, and returns the box's folder.
fn prepare_box(app: &tauri::AppHandle, box_name: &str) -> Result<PathBuf, String> {
    let install_dir = app
        .state::<crate::settings::SettingsState>()
        .get()?
        .sandboxie
        .install_dir;
    let sandboxie_error = |error: crate::sandboxie::Error| {
        eprintln!("Failed to prepare a Sandboxie box: {error}");
        "sandboxie_error".to_owned()
    };
    let start = crate::sandboxie::start_exe(install_dir.as_deref()).map_err(sandboxie_error)?;
    let folder =
        crate::sandboxie::box_path(install_dir.as_deref(), box_name).map_err(sandboxie_error)?;
    stop_box(&start, box_name)?;
    crate::running_games::request_refresh(app);
    Ok(folder)
}

fn stop_box(start: &Path, box_name: &str) -> Result<(), String> {
    let deadline = Instant::now() + STOP_TIMEOUT;
    if box_process_count(start, box_name)? == 0 {
        return Ok(());
    }
    run_start(start, box_name, "/terminate")?;
    while box_process_count(start, box_name)? > 0 {
        if Instant::now() >= deadline {
            return Err("box_in_use".to_owned());
        }
        std::thread::sleep(STOP_POLL_INTERVAL);
    }
    Ok(())
}

/// The number of processes in a box, which Start.exe writes before their IDs.
fn box_process_count(start: &Path, box_name: &str) -> Result<usize, String> {
    let output = run_start(start, box_name, "/listpids")?;
    parse_process_count(&output).ok_or_else(|| {
        eprintln!("Unexpected process list from Sandboxie: {output:?}");
        "sandboxie_error".to_owned()
    })
}

fn parse_process_count(output: &str) -> Option<usize> {
    output.split_whitespace().next()?.parse().ok()
}

fn run_start(start: &Path, box_name: &str, command: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;

    let output = Command::new(start)
        .arg(format!("/box:{box_name}"))
        .arg(command)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| {
            eprintln!("Failed to run Sandboxie Start.exe: {error}");
            "sandboxie_error".to_owned()
        })?;
    if !output.status.success() {
        eprintln!("Sandboxie Start.exe {command} failed: {}", output.status);
        return Err("sandboxie_error".to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Reports progress to the window, at most every `PROGRESS_INTERVAL` and at the end.
fn progress<'a>(app: &'a tauri::AppHandle, box_name: &'a str) -> impl FnMut(u64, u64) + 'a {
    let mut last: Option<Instant> = None;
    move |done, total| {
        if done < total && last.is_some_and(|last| last.elapsed() < PROGRESS_INTERVAL) {
            return;
        }
        last = Some(Instant::now());
        let event = ProgressEvent {
            box_name,
            done,
            total,
        };
        if let Err(error) = app.emit("box-snapshot-progress", event) {
            eprintln!("Failed to report box snapshot progress: {error}");
        }
    }
}

/// A file that another program holds open means that something still runs in the box.
fn file_error(action: &str, box_name: &str, error: &std::io::Error) -> String {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    eprintln!("Failed to {action} the Sandboxie box {box_name}: {error}");
    match error.raw_os_error() {
        Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION) => "box_in_use".to_owned(),
        _ if error.kind() == std::io::ErrorKind::StorageFull => "disk_full".to_owned(),
        _ => "box_snapshot_error".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_process_count_that_start_exe_lists_first() {
        assert_eq!(parse_process_count("0\r\n"), Some(0));
        assert_eq!(parse_process_count("3\r\n10\r\n20\r\n30\r\n"), Some(3));
        assert_eq!(parse_process_count(""), None);
        assert_eq!(parse_process_count("error"), None);
    }

    /// Runs a program in a box, ends it, takes a snapshot, changes the box from inside and
    /// restores the snapshot. The box named by `PRIMULA_SNAPSHOT_TEST_BOX` is changed and the
    /// snapshot store is made in the temporary folder.
    #[test]
    #[ignore = "requires an installed, running Sandboxie and a box that may be changed"]
    fn snapshot_and_restore_a_live_box() {
        let box_name = std::env::var("PRIMULA_SNAPSHOT_TEST_BOX").unwrap();
        let start = crate::sandboxie::start_exe(None).unwrap();
        let folder = crate::sandboxie::box_path(None, &box_name).unwrap();
        let run_in_box = |script: &str| {
            let status = Command::new(&start)
                .arg(format!("/box:{box_name}"))
                .arg("/wait")
                .args(["cmd.exe", "/c", script])
                .status()
                .unwrap();
            assert!(status.success());
        };
        run_in_box(r"echo before> %USERPROFILE%\primula-snapshot-test.txt");
        // A program started just as the last one in the box ends may not start.
        std::thread::sleep(Duration::from_secs(5));
        Command::new(&start)
            .arg(format!("/box:{box_name}"))
            .args(["/hide_window", "ping.exe", "-n", "60", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        // Sandboxie starts the program after Start.exe has returned.
        let deadline = Instant::now() + Duration::from_secs(15);
        while box_process_count(&start, &box_name).unwrap() == 0 {
            assert!(
                Instant::now() < deadline,
                "the program did not start in the box"
            );
            std::thread::sleep(STOP_POLL_INTERVAL);
        }
        stop_box(&start, &box_name).unwrap();
        assert_eq!(box_process_count(&start, &box_name).unwrap(), 0);

        let store_path =
            std::env::temp_dir().join(format!("primula-live-snapshot-{}", uuid::Uuid::new_v4()));
        let store = Store::open(&store_path).unwrap();
        let manifest = store
            .capture(&folder, "Test", &box_name, None, &mut |_, _| {})
            .unwrap();
        assert!(manifest.files.iter().any(|file| file.path == "RegHive"));

        run_in_box(
            r"echo after> %USERPROFILE%\primula-snapshot-test.txt && echo new> %USERPROFILE%\primula-snapshot-added.txt && reg add HKCU\Software\PrimulaSnapshotTest /f",
        );
        stop_box(&start, &box_name).unwrap();
        store.restore(&manifest, &folder, &mut |_, _| {}).unwrap();
        let file = folder.join(r"user\current\primula-snapshot-test.txt");
        assert_eq!(std::fs::read_to_string(file).unwrap().trim(), "before");
        assert!(
            !folder
                .join(r"user\current\primula-snapshot-added.txt")
                .exists()
        );
        // The registry of the box is back too: the key added after the snapshot is gone.
        let output = Command::new(&start)
            .arg(format!("/box:{box_name}"))
            .arg("/wait")
            .args(["reg.exe", "query", r"HKCU\Software\PrimulaSnapshotTest"])
            .status()
            .unwrap();
        assert!(!output.success());
        stop_box(&start, &box_name).unwrap();
        std::fs::remove_dir_all(store_path).unwrap();
    }

    #[test]
    fn one_operation_runs_at_a_time_and_marks_its_box_busy() {
        let snapshots = BoxSnapshots::default();
        let operation = snapshots.begin("BoxA").unwrap();
        assert!(snapshots.is_busy("boxa"));
        assert!(!snapshots.is_busy("BoxB"));
        assert_eq!(snapshots.begin("BoxB").err().unwrap(), "box_snapshot_busy");
        drop(operation);
        assert!(!snapshots.is_busy("BoxA"));
        assert!(snapshots.begin("BoxB").is_ok());
    }
}
