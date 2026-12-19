//! Snapshots of Sandboxie boxes, to bring a box back to an earlier state such as just after a
//! game was installed. A snapshot belongs to a box, so restoring one affects every game launched
//! in that box. Snapshots are kept in the folder the player chooses, on this PC or one shared
//! with other PCs, which may then retrieve the boxes. None are taken until it is chosen.

pub(crate) mod auto_save;
mod store;
pub(crate) mod sync;

use std::collections::HashSet;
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
pub(crate) use sync::sync_before_launch;

/// The folder in the app data folder that kept the snapshots before they were kept in the folder
/// the player chooses, and that keeps what auto-saving needs.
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

    /// Holds every operation while snapshots move to another folder. Games may still start.
    fn begin_moving(&self) -> Result<Operation<'_>, String> {
        self.begin("")
    }

    pub(crate) fn begin(&self, box_name: &str) -> Result<Operation<'_>, String> {
        let mut operation = self.operation.lock().map_err(|_| "box_snapshot_error")?;
        if operation.is_some() {
            return Err("box_snapshot_busy".to_owned());
        }
        *operation = Some(box_name.to_owned());
        Ok(Operation(self))
    }
}

pub(crate) struct Operation<'a>(&'a BoxSnapshots);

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
    locked: bool,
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
            locked: manifest.locked,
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

/// Switches a box to one of its snapshots. What the box has now is saved first if it has changed,
/// except when it is brought back to the snapshot it is at, which is to discard the changes.
/// Returns whether it was saved.
#[tauri::command]
pub(crate) async fn restore_box_snapshot(
    app: tauri::AppHandle,
    game_id: String,
    snapshot_id: String,
) -> Result<bool, String> {
    blocking(move || {
        let box_name = crate::games::sandboxie_box(&app, &game_id)?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&box_name)?;
        let store = open_store(&app)?;
        let manifest = read(&store, &box_name, &snapshot_id)?;
        let current = head(&app, &store, &box_name, &list(&store, &box_name)?)?
            .map(|manifest| manifest.id.clone());
        let sandbox = prepare_box(&app, &box_name)?;
        let saved = current.as_ref() != Some(&manifest.id)
            && save_if_changed(
                &app,
                &store,
                &sandbox,
                &box_name,
                auto_save::LABEL_BEFORE_SWITCH,
            )?;
        store
            .restore(&manifest, &sandbox.folder, &mut progress(&app, &box_name))
            .map_err(|error| file_error("restore", &box_name, &error))?;
        set_head(&app, &store, &box_name, Some(&manifest.id))?;
        crate::running_games::request_refresh(&app);
        Ok(saved)
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_box_snapshot(
    app: tauri::AppHandle,
    snapshot_id: String,
) -> Result<(), String> {
    blocking(move || {
        let store = open_store(&app)?;
        let manifest = store.read(&snapshot_id).map_err(|error| {
            eprintln!("Failed to read a box snapshot: {error}");
            "snapshot_not_found".to_owned()
        })?;
        if manifest.locked {
            return Err("snapshot_locked".to_owned());
        }
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&manifest.box_name)?;
        store.delete(&snapshot_id).map_err(|error| {
            eprintln!("Failed to delete a box snapshot: {error}");
            "box_snapshot_error".to_owned()
        })
    })
    .await
}

/// Takes a game's box off this PC, keeping it in the snapshot folder: a snapshot of it is taken
/// unless it is as the last one, and then the box is deleted. The games of the box stay in the
/// list, marked as archived, to be retrieved here or on another PC.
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
        let store = open_store(&app)?;
        let sandbox = prepare_box(&app, &box_name)?;
        let manifest = capture(&app, &store, &sandbox, &box_name, label, false)?;
        keep_if_changed(&store, &manifest)?;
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
        // The box is gone, so the next one of this name here starts a tree of its own.
        set_head(&app, &store, &box_name, None)?;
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
    /// Games in the snapshot folder that are not launched in a box here, from their latest
    /// snapshot.
    archived_games: Vec<BoxGame>,
    /// Why the snapshot folder could not be read, as when it is not set.
    archive_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BoxGame {
    game_id: String,
    box_name: String,
    /// The title of a game not registered here.
    title: Option<String>,
    /// What else such a game is called, to find it by.
    other_titles: Vec<String>,
    /// Whether the box is saved when its games end: it has a snapshot, or its first one is
    /// planned.
    saved: bool,
}

/// The games whose boxes can be saved, and those in the archive, for choosing one.
#[tauri::command]
pub(crate) async fn list_box_archive(app: tauri::AppHandle) -> Result<BoxArchive, String> {
    blocking(move || {
        let (archived, archive_error) = match open_store(&app).and_then(|store| all(&store)) {
            Ok(archived) => (archived, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let mut saved = auto_save::first_versions(&app)?;
        saved.extend(
            archived
                .iter()
                .map(|manifest| manifest.box_name.to_ascii_lowercase()),
        );
        let games: Vec<BoxGame> = crate::games::games_in_own_sandboxie_boxes(&app)?
            .into_iter()
            .map(|(game_id, box_name)| BoxGame {
                game_id,
                saved: saved.contains(&box_name.trim().to_ascii_lowercase()),
                box_name,
                title: None,
                other_titles: Vec::new(),
            })
            .collect();
        let mut found: Vec<(&Manifest, &GameRecord)> = Vec::new();
        for manifest in archived.iter().rev() {
            for game in &manifest.games {
                let known = games.iter().any(|known| known.game_id == game.game_id)
                    || found.iter().any(|(_, known)| known.game_id == game.game_id);
                if !known {
                    found.push((manifest, game));
                }
            }
        }
        let records: Vec<&GameRecord> = found.iter().map(|(_, game)| *game).collect();
        let archived_games = found
            .iter()
            .zip(titles(&app, &records))
            .map(|((manifest, game), mut titles)| BoxGame {
                game_id: game.game_id.clone(),
                box_name: manifest.box_name.clone(),
                title: Some(titles.remove(0)),
                other_titles: titles,
                saved: true,
            })
            .collect();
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
    /// The snapshot the box here was last saved as or restored from.
    current: Option<String>,
    /// Whether the box here has changed since that snapshot, if it could be told.
    changed: Option<bool>,
    /// The snapshots of the box, newest first.
    snapshots: Vec<BoxSnapshot>,
}

/// The snapshots of a box, as one tree.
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
        let install_dir = sandboxie_install_dir(&app)?;
        let present = crate::sandboxie::boxes::settings(&install_dir, &box_name)
            .map_err(sandboxie_error)?
            .is_some();
        let store = open_store(&app)?;
        let manifests = list(&store, &box_name)?;
        let current = if present {
            head(&app, &store, &box_name, &manifests)?
        } else {
            None
        };
        let changed = match current {
            Some(current) => {
                let folder = crate::sandboxie::box_path(install_dir.to_str(), &box_name)
                    .map_err(sandboxie_error)?;
                store::matches(current, &folder)
                    .inspect_err(|error| {
                        eprintln!("Failed to compare the box {box_name} with its version: {error}");
                    })
                    .ok()
                    .map(|matches| !matches)
            }
            None => None,
        };
        let current = current.map(|manifest| manifest.id.clone());
        let mut snapshots: Vec<BoxSnapshot> = manifests.iter().map(BoxSnapshot::from).collect();
        snapshots.sort_by(|a, b| (&b.created_at, &b.id).cmp(&(&a.created_at, &a.id)));
        Ok(BoxVersions {
            box_name,
            game_ids,
            present,
            current,
            changed,
            snapshots,
        })
    })
    .await
}

/// What each of the games is called, the title to show first: the one the player gave it, that of
/// the ErogameScape or VNDB entry it is linked to, if this PC has a copy of the list, or that of
/// its window.
fn titles(app: &tauri::AppHandle, games: &[&GameRecord]) -> Vec<Vec<String>> {
    let erogamescape_ids: Vec<i64> = games
        .iter()
        .filter_map(|game| game.erogamescape_game_id)
        .collect();
    let vndb_ids: Vec<&str> = games
        .iter()
        .filter_map(|game| game.vndb_id.as_deref())
        .collect();
    let erogamescape = crate::erogamescape::catalog::names(app, &erogamescape_ids)
        .inspect_err(|error| eprintln!("Failed to read ErogameScape titles: {error}"))
        .unwrap_or_default();
    let vndb = crate::vndb::catalog::names(app, &vndb_ids)
        .inspect_err(|error| eprintln!("Failed to read VNDB titles: {error}"))
        .unwrap_or_default();
    games
        .iter()
        .map(|game| {
            let erogamescape = game
                .erogamescape_game_id
                .and_then(|id| erogamescape.get(&id));
            let vndb = game.vndb_id.as_ref().and_then(|id| vndb.get(id));
            titles_of(game, erogamescape, vndb.map_or(&[], Vec::as_slice))
        })
        .collect()
}

fn titles_of(game: &GameRecord, erogamescape: Option<&String>, vndb: &[String]) -> Vec<String> {
    let mut titles: Vec<String> = Vec::new();
    for title in game
        .user_title
        .iter()
        .chain(erogamescape)
        .chain(vndb)
        .chain([&game.registered_window_title])
    {
        if !titles.contains(title) {
            titles.push(title.clone());
        }
    }
    titles
}

fn title(game: &GameRecord) -> String {
    game.user_title
        .clone()
        .unwrap_or_else(|| game.registered_window_title.clone())
}

/// All snapshots, newest first.
#[tauri::command]
pub(crate) async fn list_archived_snapshots(
    app: tauri::AppHandle,
) -> Result<Vec<ArchivedSnapshot>, String> {
    blocking(move || {
        let manifests = all(&open_store(&app)?)?;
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

/// Brings a box back from the snapshot folder: the box is added to Sandboxie with its settings,
/// its files are restored, and its games are registered and linked again. A box that Sandboxie
/// already has is left alone.
#[tauri::command]
pub(crate) async fn retrieve_archived_snapshot(
    app: tauri::AppHandle,
    snapshot_id: String,
) -> Result<Retrieved, String> {
    blocking(move || {
        let store = open_store(&app)?;
        let manifest = store.read(&snapshot_id).map_err(|error| {
            eprintln!("Failed to read an archived snapshot: {error}");
            "snapshot_not_found".to_owned()
        })?;
        let box_name = manifest.box_name.clone();
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&box_name)?;
        let archived = all(&store)?;
        let install_dir = sandboxie_install_dir(&app)?;
        let existing =
            crate::sandboxie::boxes::settings(&install_dir, &box_name).map_err(sandboxie_error)?;
        if existing.is_some() {
            return Err("box_exists".to_owned());
        }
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
                store
                    .restore(&manifest, &folder, &mut progress(&app, &box_name))
                    .map_err(|error| file_error("retrieve", &box_name, &error))?;
                let games = latest_records(&manifest, &archived);
                crate::games::restore_archived_games(&app, &folder, &box_name, &games)
            });
        let pending = match restored.and_then(|pending| {
            set_head(&app, &store, &box_name, Some(&snapshot_id))?;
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

/// Whether a game is launched in a Sandboxie box of its own, whose versions can be kept.
#[tauri::command]
pub(crate) async fn has_own_sandboxie_box(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<bool, String> {
    blocking(move || {
        Ok(crate::games::games_in_own_sandboxie_boxes(&app)?
            .iter()
            .any(|(id, _)| *id == game_id))
    })
    .await
}

/// Names a snapshot again.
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
        let store = open_store(&app)?;
        let manifest = store.read(&snapshot_id).map_err(|_| "snapshot_not_found")?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&manifest.box_name)?;
        store.rename(&snapshot_id, &label).map_err(|error| {
            eprintln!("Failed to rename a box snapshot: {error}");
            "box_snapshot_error".to_owned()
        })
    })
    .await
}

/// Locks a snapshot against deletion or unlocks it.
#[tauri::command]
pub(crate) async fn set_box_snapshot_locked(
    app: tauri::AppHandle,
    snapshot_id: String,
    locked: bool,
) -> Result<(), String> {
    blocking(move || {
        let store = open_store(&app)?;
        let manifest = store.read(&snapshot_id).map_err(|_| "snapshot_not_found")?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&manifest.box_name)?;
        store.set_locked(&snapshot_id, locked).map_err(|error| {
            eprintln!("Failed to lock or unlock a box snapshot: {error}");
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

pub(crate) async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| {
            eprintln!("Box snapshot task failed: {error}");
            "box_snapshot_error".to_owned()
        })?
}

fn local_folder(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| {
            eprintln!("Failed to locate the app data folder: {error}");
            "box_snapshot_error".to_owned()
        })?
        .join(STORE_FOLDER))
}

/// The store in the folder the player chose for snapshots, which other PCs may use too.
fn open_store(app: &tauri::AppHandle) -> Result<Store, String> {
    let folder = app
        .state::<crate::settings::SettingsState>()
        .get()?
        .sandboxie
        .archive_folder
        .ok_or("archive_folder_not_set")?;
    Store::open_shared(Path::new(&folder)).map_err(|error| {
        eprintln!("Failed to open the snapshot folder: {error}");
        "archive_unavailable".to_owned()
    })
}

/// Moves the snapshots kept in the app data folder, before they were kept in the folder the
/// player chooses, there. They stay until that folder is chosen.
pub(crate) fn move_local_snapshots(app: &tauri::AppHandle) {
    let result = (|| {
        let root = local_folder(app)?;
        if !Store::exists(&root) {
            return Ok(());
        }
        let store = match open_store(app) {
            Err(error) if error == "archive_folder_not_set" => return Ok(()),
            result => result?,
        };
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin_moving()?;
        let local = Store::open(&root).map_err(io_error)?;
        copy_store(
            &local,
            &store,
            &crate::pc::pc_id(app)?,
            &mut progress(app, ""),
        )?;
        drop(local);
        Store::remove(&root).map_err(io_error)?;
        versions_changed(app, &store);
        Ok::<_, String>(())
    })();
    if let Err(error) = result {
        eprintln!("Failed to move the box snapshots to the snapshot folder: {error}");
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MovedFolder {
    /// Whether the old folder keeps what was moved, as other PCs use it too.
    old_kept: bool,
}

/// Moves the snapshots, and what PCs share with them, from the snapshot folder to `folder`, and
/// makes it the snapshot folder once all is there. The old folder is emptied unless other PCs
/// use it, which still look there until they are set to the new one.
#[tauri::command]
pub(crate) async fn move_snapshot_folder(
    app: tauri::AppHandle,
    folder: String,
) -> Result<MovedFolder, String> {
    blocking(move || {
        let settings = app.state::<crate::settings::SettingsState>();
        let current = settings.get()?.sandboxie;
        let folder = folder.trim().to_owned();
        crate::settings::SandboxieSettings {
            archive_folder: Some(folder.clone()),
            ..current.clone()
        }
        .validate()?;
        let old = current.archive_folder.ok_or("archive_folder_not_set")?;
        if old.eq_ignore_ascii_case(&folder) {
            return Ok(MovedFolder { old_kept: false });
        }
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin_moving()?;
        let unavailable = |error: std::io::Error| {
            eprintln!("Failed to open a snapshot folder: {error}");
            "archive_unavailable".to_owned()
        };
        let from = Store::open_shared(Path::new(&old)).map_err(unavailable)?;
        let to = Store::open_shared(Path::new(&folder)).map_err(unavailable)?;
        let pc_id = crate::pc::pc_id(&app)?;
        copy_store(&from, &to, &pc_id, &mut progress(&app, ""))?;
        for shared in [
            crate::playtime_sharing::FOLDER,
            crate::erogamescape::thumbnail::archived::FOLDER,
        ] {
            copy_missing_files(
                &Path::new(&old).join(shared),
                &Path::new(&folder).join(shared),
            )
            .map_err(|error| file_error("move the shared files of", &old, &error))?;
        }
        let old_kept = used_by_other_pcs(&from, Path::new(&old), &pc_id)?;
        settings.update(|settings| {
            settings.sandboxie.archive_folder = Some(folder.clone());
            Ok(())
        })?;
        if !old_kept {
            drop(from);
            let removed = Store::remove(Path::new(&old)).and_then(|()| {
                for shared in [
                    crate::playtime_sharing::FOLDER,
                    crate::erogamescape::thumbnail::archived::FOLDER,
                ] {
                    match std::fs::remove_dir_all(Path::new(&old).join(shared)) {
                        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                            return Err(error);
                        }
                        _ => {}
                    }
                }
                Ok(())
            });
            // Everything is in the new folder already.
            if let Err(error) = removed {
                eprintln!("Failed to empty the old snapshot folder: {error}");
            }
        }
        versions_changed(&app, &to);
        Ok(MovedFolder { old_kept })
    })
    .await
}

/// Copies the snapshots of one store to another, with which snapshot each box is at on each PC
/// unless the other store tells that already. The boxes of a store only this PC used are taken
/// to be this PC's.
fn copy_store(
    from: &Store,
    to: &Store,
    pc_id: &str,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    for manifest in all(from)? {
        from.copy_to(to, &manifest.id, progress)
            .map_err(|error| file_error("move the snapshots of", &manifest.box_name, &error))?;
    }
    let mut heads = vec![(pc_id.to_owned(), from.legacy_heads().map_err(io_error)?)];
    for pc_id in from.pcs_with_heads().map_err(io_error)? {
        let pc_heads = from.heads(&pc_id).map_err(io_error)?;
        heads.push((pc_id, pc_heads));
    }
    for (pc_id, pc_heads) in heads {
        for (box_name, id) in pc_heads {
            if to.head(&pc_id, &box_name).map_err(io_error)?.is_none() {
                to.set_head(&pc_id, &box_name, Some(&id))
                    .map_err(io_error)?;
            }
        }
    }
    Ok(())
}

/// Copies the files of `from` that `to` lacks.
fn copy_missing_files(from: &Path, to: &Path) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(from) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    std::fs::create_dir_all(to)?;
    for entry in entries {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_file() && !target.exists() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Whether PCs other than this one keep files in a snapshot folder.
fn used_by_other_pcs(store: &Store, folder: &Path, pc_id: &str) -> Result<bool, String> {
    let mut pcs = store.pcs_with_heads().map_err(io_error)?;
    if let Ok(entries) = std::fs::read_dir(folder.join(crate::playtime_sharing::FOLDER)) {
        pcs.extend(entries.filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            Some(name.strip_suffix(".json")?.to_owned())
        }));
    }
    Ok(pcs.iter().any(|id| !id.eq_ignore_ascii_case(pc_id)))
}

/// Tells the pages of the boxes in a store that their versions may have changed.
fn versions_changed(app: &tauri::AppHandle, store: &Store) {
    let boxes: std::collections::BTreeSet<String> = all(store)
        .unwrap_or_default()
        .into_iter()
        .map(|manifest| manifest.box_name)
        .collect();
    for box_name in boxes {
        if let Err(error) = app.emit(auto_save::VERSIONS_CHANGED_EVENT, box_name) {
            eprintln!("Failed to report moved box snapshots: {error}");
        }
    }
}

/// Every snapshot, oldest first.
fn all(store: &Store) -> Result<Vec<Manifest>, String> {
    store.list().map_err(|error| {
        eprintln!("Failed to list box snapshots: {error}");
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
    let parent = head(app, store, box_name, &snapshots)?;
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
    set_head(app, store, box_name, Some(&manifest.id))?;
    Ok(manifest)
}

/// Saves a prepared box as an automatic version unless it is as the snapshot it is at. Returns
/// whether a version was added.
fn save_if_changed(
    app: &tauri::AppHandle,
    store: &Store,
    sandbox: &PreparedBox,
    box_name: &str,
    label: &str,
) -> Result<bool, String> {
    let manifest = capture(app, store, sandbox, box_name, label.to_owned(), true)?;
    keep_if_changed(store, &manifest)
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

/// The snapshot the box here was last saved as or restored from.
fn head<'a>(
    app: &tauri::AppHandle,
    store: &Store,
    box_name: &str,
    snapshots: &'a [Manifest],
) -> Result<Option<&'a Manifest>, String> {
    let id = store
        .head(&crate::pc::pc_id(app)?, box_name)
        .map_err(|error| {
            eprintln!("Failed to read the current box snapshot: {error}");
            "box_snapshot_error".to_owned()
        })?;
    Ok(id.and_then(|id| snapshots.iter().find(|manifest| manifest.id == id)))
}

fn set_head(
    app: &tauri::AppHandle,
    store: &Store,
    box_name: &str,
    id: Option<&str>,
) -> Result<(), String> {
    store
        .set_head(&crate::pc::pc_id(app)?, box_name, id)
        .map_err(|error| {
            eprintln!("Failed to keep the current box snapshot: {error}");
            "box_snapshot_error".to_owned()
        })
}

/// The snapshots of a box, oldest first.
fn list(store: &Store, box_name: &str) -> Result<Vec<Manifest>, String> {
    Ok(all(store)?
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

pub(crate) struct PreparedBox {
    /// Sandboxie's installation folder.
    pub(crate) install_dir: PathBuf,
    /// The folder of the box's files.
    pub(crate) folder: PathBuf,
}

pub(crate) fn sandboxie_error(error: impl std::fmt::Display) -> String {
    eprintln!("Failed to operate Sandboxie: {error}");
    "sandboxie_error".to_owned()
}

pub(crate) fn sandboxie_install_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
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

/// The names, in lower case, of the boxes with saved versions, on whichever PC they were saved.
/// Empty when they cannot be read, as without a snapshot folder.
pub(crate) fn saved_box_names(app: &tauri::AppHandle) -> HashSet<String> {
    open_store(app)
        .and_then(|store| all(&store))
        .unwrap_or_default()
        .into_iter()
        .map(|manifest| manifest.box_name.to_ascii_lowercase())
        .collect()
}

/// Ends the programs in a box, whose files are open while they run.
pub(crate) fn prepare_box(app: &tauri::AppHandle, box_name: &str) -> Result<PreparedBox, String> {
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
pub(crate) fn box_process_count(start: &Path, box_name: &str) -> Result<usize, String> {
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
pub(crate) fn progress<'a>(
    app: &'a tauri::AppHandle,
    box_name: &'a str,
) -> impl FnMut(u64, u64) + 'a {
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
    fn moves_snapshots_and_where_each_pc_is_to_another_folder() {
        const PC_A: &str = "00000000-0000-4000-8000-00000000000a";
        const PC_B: &str = "00000000-0000-4000-8000-00000000000b";
        let root = std::env::temp_dir().join(format!("primula-move-{}", uuid::Uuid::new_v4()));
        let source = root.join("box");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("save.dat"), "1").unwrap();
        let from = Store::open_shared(&root.join("old")).unwrap();
        let take = |store: &Store, box_name: &str| {
            store
                .capture(
                    &source,
                    store::Details {
                        label: box_name.to_owned(),
                        box_name: box_name.to_owned(),
                        ..store::Details::default()
                    },
                    None,
                    &mut |_, _| {},
                )
                .unwrap()
                .id
        };
        let a = take(&from, "BoxA");
        let b = take(&from, "BoxB");
        from.set_head(PC_A, "BoxA", Some(&a)).unwrap();
        from.set_head(PC_A, "BoxB", Some(&b)).unwrap();
        // The new folder is used already, where this PC's BoxB is elsewhere.
        let to = Store::open_shared(&root.join("new")).unwrap();
        let other = take(&to, "BoxB");
        to.set_head(PC_A, "BoxB", Some(&other)).unwrap();
        assert!(!used_by_other_pcs(&from, &root.join("old"), PC_A).unwrap());

        copy_store(&from, &to, PC_A, &mut |_, _| {}).unwrap();
        let mut ids: Vec<String> = to.list().unwrap().into_iter().map(|m| m.id).collect();
        ids.sort();
        let mut expected = vec![a.clone(), b.clone(), other.clone()];
        expected.sort();
        let head_a = to.head(PC_A, "BoxA").unwrap();
        let head_b = to.head(PC_A, "BoxB").unwrap();

        // A folder another PC uses is not emptied.
        from.set_head(PC_B, "BoxA", Some(&a)).unwrap();
        let shared = used_by_other_pcs(&from, &root.join("old"), PC_A).unwrap();
        std::fs::create_dir_all(root.join("old").join("thumbnails")).unwrap();
        std::fs::write(root.join("old").join("thumbnails").join("game.json"), "{}").unwrap();
        copy_missing_files(
            &root.join("old").join("thumbnails"),
            &root.join("new").join("thumbnails"),
        )
        .unwrap();
        let copied = root
            .join("new")
            .join("thumbnails")
            .join("game.json")
            .is_file();
        copy_missing_files(
            &root.join("old").join("missing"),
            &root.join("new").join("missing"),
        )
        .unwrap();
        drop((from, to));
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(ids, expected);
        assert_eq!(head_a, Some(a));
        assert_eq!(head_b, Some(other));
        assert!(shared);
        assert!(copied);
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
            store
                .set_head(
                    "00000000-0000-4000-8000-00000000000a",
                    "BoxA",
                    Some(&manifest.id),
                )
                .unwrap();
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
    fn names_an_archived_game_by_its_entry_before_its_window() {
        let mut game: GameRecord = serde_json::from_value(serde_json::json!({
            "gameId": "game",
            "userTitle": null,
            "registeredWindowTitle": "GAME A Ver1.0",
            "executable": "drive/C/game.exe",
            "virtualExecutablePath": r"C:\game.exe",
            "erogamescapeGameId": 1,
            "vndbId": "v1",
        }))
        .unwrap();
        let erogamescape = "ゲームA".to_owned();
        let vndb = ["ゲームA".to_owned(), "Game A".to_owned()];
        assert_eq!(
            titles_of(&game, Some(&erogamescape), &vndb),
            ["ゲームA", "Game A", "GAME A Ver1.0"]
        );
        assert_eq!(titles_of(&game, None, &[]), ["GAME A Ver1.0"]);
        game.user_title = Some("タイトル".to_owned());
        assert_eq!(
            titles_of(&game, Some(&erogamescape), &[]),
            ["タイトル", "ゲームA", "GAME A Ver1.0"]
        );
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
            locked: false,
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
