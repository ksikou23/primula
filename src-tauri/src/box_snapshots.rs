//! Snapshots of Sandboxie boxes, to bring a box back to an earlier state such as just after a
//! game was installed. A snapshot belongs to a box, so restoring one affects every game launched
//! in that box.

mod auto_save;
mod store;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

pub(crate) use auto_save::{AutoSave, expect_first_version, running_games_changed};
pub(crate) use store::{BrandRecord, GameHistory, GameRecord};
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
pub(crate) struct BoxSnapshot {
    id: String,
    label: String,
    created_at: String,
    size: u64,
    parent: Option<String>,
    computer: Option<String>,
    automatic: bool,
}

impl From<&Manifest> for BoxSnapshot {
    fn from(manifest: &Manifest) -> Self {
        Self {
            id: manifest.id.clone(),
            label: manifest.label.clone(),
            created_at: manifest.created_at.clone(),
            size: manifest.size(),
            parent: manifest.parent.clone(),
            computer: manifest.computer.clone(),
            automatic: manifest.automatic,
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
        let sandbox = prepare_box(&app, &box_name)?;
        let manifest = capture(&app, &open_store(&app)?, &sandbox, &box_name, label, false)?;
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
        // A snapshot only in the archive, as one taken on another PC, is copied here first.
        if store.read(&snapshot_id).is_err() {
            let archive = open_archive(&app)?;
            read(&archive, &box_name, &snapshot_id)?;
            archive
                .copy_to(&store, &snapshot_id, &mut progress(&app, &box_name))
                .map_err(|error| file_error("retrieve", &box_name, &error))?;
        }
        let manifest = read(&store, &box_name, &snapshot_id)?;
        let sandbox = prepare_box(&app, &box_name)?;
        store
            .restore(&manifest, &sandbox.folder, &mut progress(&app, &box_name))
            .map_err(|error| file_error("restore", &box_name, &error))?;
        set_head(&store, &box_name, Some(&manifest.id))?;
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

/// Moves a game's box to the archive: a snapshot of it is taken, every snapshot of the box is
/// copied to the archive folder, and only then are the box and its snapshots here deleted. The
/// games of the box stay in the list, marked as archived.
#[tauri::command]
pub(crate) async fn archive_box(
    app: tauri::AppHandle,
    game_id: String,
    label: String,
) -> Result<(), String> {
    let label = label.trim().to_owned();
    if label.is_empty() || label.chars().count() > MAX_LABEL_LENGTH {
        return Err("invalid_label".to_owned());
    }
    blocking(move || {
        let box_name = crate::games::sandboxie_box(&app, &game_id)?;
        // Sandboxie uses the default box for programs started without a box, so it is kept.
        let default_box = app
            .state::<crate::settings::SettingsState>()
            .get()?
            .sandboxie
            .default_box;
        if box_name.eq_ignore_ascii_case(&default_box)
            || box_name.eq_ignore_ascii_case("DefaultBox")
        {
            return Err("default_box".to_owned());
        }
        let game_ids = crate::games::games_in_sandboxie_box(&app, &box_name)?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&box_name)?;
        let archive = open_archive(&app)?;
        let local = open_store(&app)?;
        let sandbox = prepare_box(&app, &box_name)?;
        let manifest = capture(&app, &local, &sandbox, &box_name, label, false)?;
        keep_if_changed(&local, &manifest)?;
        let snapshots = list(&local, &box_name)?;
        for snapshot in &snapshots {
            local
                .copy_to(&archive, &snapshot.id, &mut progress(&app, &box_name))
                .map_err(|error| file_error("archive", &box_name, &error))?;
        }
        // While the executables are there, for their icons.
        if let Err(error) = crate::erogamescape::thumbnail::archived::share(&app, &game_ids, false)
        {
            eprintln!("Failed to put the thumbnails of an archived box in the archive: {error}");
        }
        crate::sandboxie::boxes::delete_contents(&sandbox.install_dir, &box_name, &sandbox.folder)
            .and_then(|()| crate::sandboxie::boxes::unregister(&sandbox.install_dir, &box_name))
            .map_err(|error| {
                eprintln!("Failed to remove an archived box: {error}");
                "box_not_removed".to_owned()
            })?;
        crate::games::mark_games_archived(&app, &game_ids)?;
        for manifest in snapshots {
            if let Err(error) = local.delete(&manifest.id) {
                eprintln!("Failed to delete an archived snapshot here: {error}");
            }
        }
        // The box is gone, so the next one of this name starts a tree of its own.
        set_head(&local, &box_name, None)?;
        Ok(())
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ArchivedSnapshot {
    #[serde(flatten)]
    snapshot: BoxSnapshot,
    box_name: String,
    games: Vec<ArchivedGame>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ArchivedGame {
    game_id: String,
    title: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BoxArchive {
    /// Games launched in boxes of their own here, with their box.
    games: Vec<BoxGame>,
    /// Games in the archive that are not launched in a box here, from their latest snapshot.
    archived_games: Vec<BoxGame>,
    /// Why the archive folder could not be read, if it is set.
    archive_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BoxGame {
    game_id: String,
    box_name: String,
    /// The title in the snapshot, for a game not registered here.
    title: Option<String>,
}

/// The games whose boxes can be saved, and those in the archive, for choosing one.
#[tauri::command]
pub(crate) async fn list_box_archive(app: tauri::AppHandle) -> Result<BoxArchive, String> {
    blocking(move || {
        let games: Vec<BoxGame> = crate::games::games_in_own_sandboxie_boxes(&app)?
            .into_iter()
            .map(|(game_id, box_name)| BoxGame {
                game_id,
                box_name,
                title: None,
            })
            .collect();
        let (archived, archive_error) = archived_manifests(&app);
        let mut archived_games: Vec<BoxGame> = Vec::new();
        for manifest in archived.iter().rev() {
            for game in &manifest.games {
                let known = games
                    .iter()
                    .chain(&archived_games)
                    .any(|known| known.game_id == game.game_id);
                if !known {
                    archived_games.push(BoxGame {
                        game_id: game.game_id.clone(),
                        box_name: manifest.box_name.clone(),
                        title: Some(title(game)),
                    });
                }
            }
        }
        Ok(BoxArchive {
            games,
            archived_games,
            archive_error,
        })
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BoxVersions {
    box_name: String,
    /// The games launched in the box here.
    game_ids: Vec<String>,
    /// Whether Sandboxie has the box here, which a snapshot can then be restored to.
    present: bool,
    /// The snapshot the box was last saved as or restored from.
    current: Option<String>,
    /// The snapshots here and in the archive, newest first.
    snapshots: Vec<BoxVersion>,
    archive_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BoxVersion {
    #[serde(flatten)]
    snapshot: BoxSnapshot,
    /// Whether the snapshot is on this PC.
    local: bool,
    /// Whether the snapshot is in the archive folder.
    archived: bool,
}

/// The snapshots of a box here and in the archive, as one tree.
#[tauri::command]
pub(crate) async fn list_box_versions(
    app: tauri::AppHandle,
    box_name: String,
) -> Result<BoxVersions, String> {
    blocking(move || {
        if !crate::settings::valid_sandboxie_box_name(&box_name) {
            return Err("box_not_found".to_owned());
        }
        let game_ids = crate::games::games_in_sandboxie_box(&app, &box_name)?;
        let present = crate::sandboxie::boxes::settings(&sandboxie_install_dir(&app)?, &box_name)
            .map_err(sandboxie_error)?
            .is_some();
        let store = open_store(&app)?;
        let local = list(&store, &box_name)?;
        let current = head(&store, &box_name, &local)?.map(|manifest| manifest.id.clone());
        let (archived, archive_error) = archived_manifests(&app);
        let mut snapshots: Vec<BoxVersion> = local
            .iter()
            .map(|manifest| BoxVersion {
                snapshot: BoxSnapshot::from(manifest),
                local: true,
                archived: false,
            })
            .collect();
        for manifest in archived
            .iter()
            .filter(|manifest| manifest.box_name.eq_ignore_ascii_case(&box_name))
        {
            match snapshots
                .iter_mut()
                .find(|version| version.snapshot.id == manifest.id)
            {
                Some(version) => version.archived = true,
                None => snapshots.push(BoxVersion {
                    snapshot: BoxSnapshot::from(manifest),
                    local: false,
                    archived: true,
                }),
            }
        }
        snapshots.sort_by(|a, b| {
            (&b.snapshot.created_at, &b.snapshot.id).cmp(&(&a.snapshot.created_at, &a.snapshot.id))
        });
        Ok(BoxVersions {
            box_name,
            game_ids,
            present,
            current: present.then_some(current).flatten(),
            snapshots,
            archive_error,
        })
    })
    .await
}

/// The snapshots in the archive folder, oldest first, or why they could not be read. No archive
/// folder means no snapshots.
fn archived_manifests(app: &tauri::AppHandle) -> (Vec<Manifest>, Option<String>) {
    let archive = match open_archive(app) {
        Ok(archive) => archive,
        Err(error) if error == "archive_folder_not_set" => return (Vec::new(), None),
        Err(error) => return (Vec::new(), Some(error)),
    };
    match archive.list() {
        Ok(manifests) => (manifests, None),
        Err(error) => {
            eprintln!("Failed to list archived snapshots: {error}");
            (Vec::new(), Some("archive_unavailable".to_owned()))
        }
    }
}

fn title(game: &GameRecord) -> String {
    game.user_title
        .clone()
        .unwrap_or_else(|| game.registered_window_title.clone())
}

/// The snapshots in the archive folder, newest first.
#[tauri::command]
pub(crate) async fn list_archived_snapshots(
    app: tauri::AppHandle,
) -> Result<Vec<ArchivedSnapshot>, String> {
    blocking(move || {
        let manifests = open_archive(&app)?.list().map_err(|error| {
            eprintln!("Failed to list archived snapshots: {error}");
            "archive_unavailable".to_owned()
        })?;
        Ok(manifests
            .iter()
            .rev()
            .map(|manifest| ArchivedSnapshot {
                snapshot: BoxSnapshot::from(manifest),
                box_name: manifest.box_name.clone(),
                games: manifest
                    .games
                    .iter()
                    .map(|game| ArchivedGame {
                        game_id: game.game_id.clone(),
                        title: title(game),
                    })
                    .collect(),
            })
            .collect())
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Retrieved {
    /// Games that are registered but could not be linked to their ErogameScape or VNDB entries.
    unlinked_game_ids: Vec<String>,
}

/// Brings a box back from the archive folder: the snapshot is copied here, the box is added to
/// Sandboxie with its settings, its files are restored, and its games are registered and linked
/// again. A box that Sandboxie already has is left alone.
#[tauri::command]
pub(crate) async fn retrieve_archived_snapshot(
    app: tauri::AppHandle,
    snapshot_id: String,
) -> Result<Retrieved, String> {
    blocking(move || {
        let archive = open_archive(&app)?;
        let manifest = archive.read(&snapshot_id).map_err(|error| {
            eprintln!("Failed to read an archived snapshot: {error}");
            "snapshot_not_found".to_owned()
        })?;
        let box_name = manifest.box_name.clone();
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&box_name)?;
        let archived = archive.list().map_err(|error| {
            eprintln!("Failed to list archived snapshots: {error}");
            "archive_unavailable".to_owned()
        })?;
        let install_dir = sandboxie_install_dir(&app)?;
        let existing =
            crate::sandboxie::boxes::settings(&install_dir, &box_name).map_err(sandboxie_error)?;
        if existing.is_some() {
            return Err("box_exists".to_owned());
        }
        let local = open_store(&app)?;
        archive
            .copy_to(&local, &snapshot_id, &mut progress(&app, &box_name))
            .map_err(|error| file_error("retrieve", &box_name, &error))?;
        let settings: Vec<(String, String)> = manifest
            .box_settings
            .iter()
            .map(|setting| (setting.name.clone(), setting.value.clone()))
            .collect();
        crate::sandboxie::boxes::register(&install_dir, &box_name, &settings)
            .map_err(sandboxie_error)?;
        let restored = crate::sandboxie::box_path(install_dir.to_str(), &box_name)
            .map_err(|error| sandboxie_error(error.to_string()))
            .and_then(|folder| {
                local
                    .restore(&manifest, &folder, &mut progress(&app, &box_name))
                    .map_err(|error| file_error("retrieve", &box_name, &error))?;
                let games = latest_records(&manifest, &archived);
                crate::games::restore_archived_games(&app, &folder, &box_name, &games)
            });
        let pending = match restored.and_then(|pending| {
            set_head(&local, &box_name, Some(&snapshot_id))?;
            Ok(pending)
        }) {
            Ok(pending) => pending,
            Err(error) => {
                // A box with part of its files would look retrieved.
                let removed = crate::sandboxie::box_path(install_dir.to_str(), &box_name)
                    .map_err(|error| error.to_string())
                    .and_then(|folder| {
                        crate::sandboxie::boxes::delete_contents(&install_dir, &box_name, &folder)
                    })
                    .and_then(|()| crate::sandboxie::boxes::unregister(&install_dir, &box_name));
                if let Err(removal) = removed {
                    eprintln!("Failed to remove a partly retrieved box: {removal}");
                }
                return Err(error);
            }
        };
        Ok(Retrieved {
            unlinked_game_ids: crate::games::link_restored_games(&app, pending),
        })
    })
    .await
}

/// Names a snapshot again, both here and in the archive.
#[tauri::command]
pub(crate) async fn rename_box_snapshot(
    app: tauri::AppHandle,
    snapshot_id: String,
    label: String,
) -> Result<(), String> {
    let label = label.trim().to_owned();
    if label.is_empty() || label.chars().count() > MAX_LABEL_LENGTH {
        return Err("invalid_label".to_owned());
    }
    blocking(move || {
        let local = open_store(&app)?;
        let archive = match open_archive(&app) {
            Ok(archive) => Some(archive),
            Err(error) if error == "archive_folder_not_set" => None,
            Err(error) => return Err(error),
        };
        let stores: Vec<&Store> = std::iter::once(&local)
            .chain(archive.as_ref())
            .filter(|store| store.read(&snapshot_id).is_ok())
            .collect();
        let manifest = stores
            .first()
            .ok_or("snapshot_not_found")?
            .read(&snapshot_id)
            .map_err(|_| "snapshot_not_found")?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&manifest.box_name)?;
        for store in stores {
            store.rename(&snapshot_id, &label).map_err(|error| {
                eprintln!("Failed to rename a box snapshot: {error}");
                "box_snapshot_error".to_owned()
            })?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_archived_snapshot(
    app: tauri::AppHandle,
    snapshot_id: String,
) -> Result<(), String> {
    blocking(move || {
        let archive = open_archive(&app)?;
        let manifest = archive.read(&snapshot_id).map_err(|error| {
            eprintln!("Failed to read an archived snapshot: {error}");
            "snapshot_not_found".to_owned()
        })?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&manifest.box_name)?;
        archive.delete(&snapshot_id).map_err(|error| {
            eprintln!("Failed to delete an archived snapshot: {error}");
            "box_snapshot_error".to_owned()
        })
    })
    .await
}

/// Tells the user how an operation on a box ended, which the frontend asks for when Primula is not
/// in front, with the text in the user's language.
#[tauri::command]
pub(crate) fn notify_box_operation(app: tauri::AppHandle, title: String, body: String) {
    if let Err(error) = app.notification().builder().title(title).body(body).show() {
        eprintln!("Failed to show a box operation notification: {error}");
    }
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

/// Clears what snapshot operations left when the app ended during one. Called as the app starts,
/// before any operation.
pub(crate) fn clear_leftovers(app: &tauri::AppHandle) {
    if let Ok(path) = store_path(app)
        && let Err(error) = Store::clear_leftovers(&path)
    {
        eprintln!("Failed to clear what box snapshot operations left: {error}");
    }
}

fn store_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| {
            eprintln!("Failed to locate the app data folder: {error}");
            "box_snapshot_error".to_owned()
        })?
        .join(STORE_FOLDER))
}

fn open_store(app: &tauri::AppHandle) -> Result<Store, String> {
    Store::open(&store_path(app)?).map_err(|error| {
        eprintln!("Failed to open the box snapshot store: {error}");
        "box_snapshot_error".to_owned()
    })
}

fn open_archive(app: &tauri::AppHandle) -> Result<Store, String> {
    let folder = app
        .state::<crate::settings::SettingsState>()
        .get()?
        .sandboxie
        .archive_folder
        .ok_or("archive_folder_not_set")?;
    Store::open_shared(Path::new(&folder)).map_err(|error| {
        eprintln!("Failed to open the archive folder: {error}");
        "archive_unavailable".to_owned()
    })
}

/// Takes a snapshot of a prepared box, with its settings and games.
fn capture(
    app: &tauri::AppHandle,
    store: &Store,
    sandbox: &PreparedBox,
    box_name: &str,
    label: String,
    automatic: bool,
) -> Result<Manifest, String> {
    let box_settings = crate::sandboxie::boxes::settings(&sandbox.install_dir, box_name)
        .map_err(sandboxie_error)?
        .ok_or("box_not_found")?
        .into_iter()
        .map(|(name, value)| store::BoxSetting { name, value })
        .collect();
    let games = crate::games::archive_records(app, box_name, &sandbox.folder)?;
    let snapshots = list(store, box_name)?;
    let parent = head(store, box_name, &snapshots)?;
    let manifest = store
        .capture(
            &sandbox.folder,
            store::Details {
                label,
                box_name: box_name.to_owned(),
                parent: parent.map(|manifest| manifest.id.clone()),
                computer: std::env::var("COMPUTERNAME").ok(),
                automatic,
                box_settings,
                games,
            },
            parent,
            &mut progress(app, box_name),
        )
        .map_err(|error| file_error("take a snapshot of", box_name, &error))?;
    set_head(store, box_name, Some(&manifest.id))?;
    Ok(manifest)
}

/// Keeps a snapshot just taken only if the box's files differ from the snapshot it follows.
/// Otherwise it is deleted, and the one it follows, which the box is at again, takes its games
/// and box settings, which may have changed, such as the playtime. Returns whether it was kept.
fn keep_if_changed(store: &Store, manifest: &Manifest) -> Result<bool, String> {
    let Some(parent) = manifest.parent.as_ref().and_then(|id| store.read(id).ok()) else {
        return Ok(true);
    };
    if parent.files != manifest.files || parent.directories != manifest.directories {
        return Ok(true);
    }
    store
        .update_details(&parent.id, &manifest.box_settings, &manifest.games)
        .and_then(|()| store.delete(&manifest.id))
        .map_err(io_error)?;
    Ok(false)
}

/// The games of a snapshot as the latest snapshot of the same box that has each tells of them,
/// so that an older snapshot brings back the files it had but not the titles, links or settings
/// of then. Where each game's executable is stays as in the chosen snapshot.
fn latest_records(chosen: &Manifest, snapshots: &[Manifest]) -> Vec<GameRecord> {
    chosen
        .games
        .iter()
        .map(|game| {
            // The snapshots are listed oldest first.
            let latest = snapshots
                .iter()
                .rev()
                .filter(|snapshot| snapshot.box_name.eq_ignore_ascii_case(&chosen.box_name))
                .find_map(|snapshot| {
                    snapshot
                        .games
                        .iter()
                        .find(|record| record.game_id == game.game_id)
                })
                .unwrap_or(game);
            GameRecord {
                executable: game.executable.clone(),
                virtual_executable_path: game.virtual_executable_path.clone(),
                ..latest.clone()
            }
        })
        .collect()
}

fn io_error(error: std::io::Error) -> String {
    eprintln!("Failed to change the box snapshots: {error}");
    "box_snapshot_error".to_owned()
}

/// The snapshot the box was last saved as or restored from. A box whose snapshots were taken
/// before that was kept is taken to be at its latest one.
fn head<'a>(
    store: &Store,
    box_name: &str,
    snapshots: &'a [Manifest],
) -> Result<Option<&'a Manifest>, String> {
    let id = store.head(box_name).map_err(|error| {
        eprintln!("Failed to read the current box snapshot: {error}");
        "box_snapshot_error".to_owned()
    })?;
    Ok(match id {
        Some(id) => snapshots.iter().find(|manifest| manifest.id == id),
        None => snapshots.last(),
    })
}

fn set_head(store: &Store, box_name: &str, id: Option<&str>) -> Result<(), String> {
    store.set_head(box_name, id).map_err(|error| {
        eprintln!("Failed to keep the current box snapshot: {error}");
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

struct PreparedBox {
    /// Sandboxie's installation folder.
    install_dir: PathBuf,
    /// The folder of the box's files.
    folder: PathBuf,
}

fn sandboxie_error(error: impl std::fmt::Display) -> String {
    eprintln!("Failed to operate Sandboxie: {error}");
    "sandboxie_error".to_owned()
}

fn sandboxie_install_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let configured = app
        .state::<crate::settings::SettingsState>()
        .get()?
        .sandboxie
        .install_dir;
    let start = crate::sandboxie::start_exe(configured.as_deref()).map_err(sandboxie_error)?;
    start
        .parent()
        .map(Path::to_owned)
        .ok_or_else(|| sandboxie_error("Start.exe has no folder"))
}

/// Ends the programs in a box, whose files are open while they run.
fn prepare_box(app: &tauri::AppHandle, box_name: &str) -> Result<PreparedBox, String> {
    let install_dir = sandboxie_install_dir(app)?;
    let folder =
        crate::sandboxie::box_path(install_dir.to_str(), box_name).map_err(sandboxie_error)?;
    stop_box(&install_dir.join("Start.exe"), box_name)?;
    crate::running_games::request_refresh(app);
    Ok(PreparedBox {
        install_dir,
        folder,
    })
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
            .capture(
                &folder,
                store::Details {
                    label: "Test".to_owned(),
                    box_name: box_name.clone(),
                    ..store::Details::default()
                },
                None,
                &mut |_, _| {},
            )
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

    /// Moves the box named by `PRIMULA_SNAPSHOT_TEST_BOX` to an archive in the temporary folder,
    /// removing it from Sandboxie, and brings it back with its settings and files.
    #[test]
    #[ignore = "requires an installed, running Sandboxie and a box that may be changed"]
    fn archive_and_retrieve_a_live_box() {
        use crate::sandboxie::boxes;

        let box_name = std::env::var("PRIMULA_SNAPSHOT_TEST_BOX").unwrap();
        let start = crate::sandboxie::start_exe(None).unwrap();
        let install_dir = start.parent().unwrap().to_owned();
        let folder = crate::sandboxie::box_path(install_dir.to_str(), &box_name).unwrap();
        let status = Command::new(&start)
            .arg(format!("/box:{box_name}"))
            .arg("/wait")
            .args([
                "cmd.exe",
                "/c",
                r"echo kept> %USERPROFILE%\primula-archive-test.txt",
            ])
            .status()
            .unwrap();
        assert!(status.success());
        stop_box(&start, &box_name).unwrap();
        let settings = boxes::settings(&install_dir, &box_name).unwrap().unwrap();

        let root =
            std::env::temp_dir().join(format!("primula-live-archive-{}", uuid::Uuid::new_v4()));
        let local = Store::open(&root.join("local")).unwrap();
        let archive = Store::open_shared(&root.join("archive")).unwrap();
        let manifest = local
            .capture(
                &folder,
                store::Details {
                    label: "Archived".to_owned(),
                    box_name: box_name.clone(),
                    box_settings: settings
                        .iter()
                        .map(|(name, value)| store::BoxSetting {
                            name: name.clone(),
                            value: value.clone(),
                        })
                        .collect(),
                    ..store::Details::default()
                },
                None,
                &mut |_, _| {},
            )
            .unwrap();
        local
            .copy_to(&archive, &manifest.id, &mut |_, _| {})
            .unwrap();
        local.delete(&manifest.id).unwrap();
        boxes::delete_contents(&install_dir, &box_name, &folder).unwrap();
        boxes::unregister(&install_dir, &box_name).unwrap();
        assert!(!folder.exists());
        assert!(boxes::settings(&install_dir, &box_name).unwrap().is_none());

        let manifest = archive.read(&manifest.id).unwrap();
        archive
            .copy_to(&local, &manifest.id, &mut |_, _| {})
            .unwrap();
        let settings: Vec<_> = manifest
            .box_settings
            .iter()
            .map(|setting| (setting.name.clone(), setting.value.clone()))
            .collect();
        boxes::register(&install_dir, &box_name, &settings).unwrap();
        let folder = crate::sandboxie::box_path(install_dir.to_str(), &box_name).unwrap();
        local.restore(&manifest, &folder, &mut |_, _| {}).unwrap();
        assert_eq!(
            boxes::settings(&install_dir, &box_name).unwrap().unwrap(),
            settings
        );
        let file = folder.join(r"user\current\primula-archive-test.txt");
        assert_eq!(std::fs::read_to_string(file).unwrap().trim(), "kept");
        drop((local, archive));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_snapshot_of_an_unchanged_box_only_refreshes_the_one_it_follows() {
        let root =
            std::env::temp_dir().join(format!("primula-keep-changed-{}", uuid::Uuid::new_v4()));
        let source = root.join("box");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("save.dat"), "1").unwrap();
        let store = Store::open(&root.join("store")).unwrap();
        let game = |title: &str| GameRecord {
            game_id: "game".to_owned(),
            user_title: Some(title.to_owned()),
            registered_window_title: "Title".to_owned(),
            executable: "drive/C/Games/Title/game.exe".to_owned(),
            virtual_executable_path: r"C:\Games\Title\game.exe".to_owned(),
            erogamescape_game_id: None,
            vndb_id: None,
            history: GameHistory::default(),
        };
        let take = |parent: Option<&str>, title: &str| {
            let manifest = store
                .capture(
                    &source,
                    store::Details {
                        label: title.to_owned(),
                        box_name: "BoxA".to_owned(),
                        parent: parent.map(str::to_owned),
                        games: vec![game(title)],
                        ..store::Details::default()
                    },
                    None,
                    &mut |_, _| {},
                )
                .unwrap();
            store.set_head("BoxA", Some(&manifest.id)).unwrap();
            manifest
        };
        let first = take(None, "First");
        let same = take(Some(&first.id), "Same");
        let kept = keep_if_changed(&store, &same);
        std::fs::write(source.join("save.dat"), "2").unwrap();
        let changed = take(Some(&first.id), "Changed");
        let kept_changed = keep_if_changed(&store, &changed);
        let listed: Vec<String> = list(&store, "BoxA")
            .unwrap()
            .into_iter()
            .map(|manifest| manifest.label)
            .collect();
        let refreshed = store.read(&first.id).unwrap();
        drop(store);
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(kept, Ok(false));
        assert_eq!(kept_changed, Ok(true));
        assert_eq!(listed, ["First", "Changed"]);
        assert_eq!(refreshed.games, [game("Same")]);
    }

    #[test]
    fn retrieves_the_games_of_an_older_snapshot_as_the_latest_one_tells_of_them() {
        let record = |title: &str, executable: &str| GameRecord {
            game_id: "game".to_owned(),
            user_title: Some(title.to_owned()),
            registered_window_title: "Title".to_owned(),
            executable: executable.to_owned(),
            virtual_executable_path: format!(r"C:\{executable}"),
            erogamescape_game_id: None,
            vndb_id: None,
            history: GameHistory::default(),
        };
        let snapshot = |box_name: &str, created_at: &str, games: Vec<GameRecord>| Manifest {
            format: 1,
            id: uuid::Uuid::new_v4().to_string(),
            label: created_at.to_owned(),
            created_at: created_at.to_owned(),
            box_name: box_name.to_owned(),
            parent: None,
            computer: None,
            automatic: false,
            box_settings: Vec::new(),
            games,
            files: Vec::new(),
            directories: Vec::new(),
        };
        let mut other = record("Other", "other.exe");
        other.game_id = "other".to_owned();
        let old = snapshot(
            "BoxA",
            "2026-01-01T00:00:00Z",
            vec![record("Old", "old.exe"), other.clone()],
        );
        let snapshots = [
            old.clone(),
            snapshot(
                "BoxA",
                "2026-02-01T00:00:00Z",
                vec![record("New", "new.exe")],
            ),
            snapshot(
                "BoxB",
                "2026-03-01T00:00:00Z",
                vec![record("Elsewhere", "b.exe")],
            ),
        ];
        let games = latest_records(&old, &snapshots);
        assert_eq!(games[0].user_title.as_deref(), Some("New"));
        assert_eq!(games[0].executable, "old.exe");
        assert_eq!(games[0].virtual_executable_path, r"C:\old.exe");
        // A game the later snapshots do not have is as the chosen one tells of it.
        assert_eq!(games[1], other);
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
