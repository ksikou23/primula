//! Saves a version of a box by itself once the games in it have ended, like a save synced when a
//! game is closed. Boxes that already have a version are saved, and so is a box whose game was
//! just set up, to keep its first version.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use tauri::{Emitter, Manager};

use super::{
    BoxSnapshots, Manifest, boxes, io_error, list, open_store, prepare_box, sandboxie_install_dir,
    save_if_changed,
};

/// How long after a game ends its box is saved, for the game's other programs to end too.
const DELAY: Duration = Duration::from_secs(10);
/// How often a box that is still in use is checked again, and for how long.
const RETRY_INTERVAL: Duration = Duration::from_secs(30);
const RETRY_LIMIT: Duration = Duration::from_secs(10 * 60);
/// The versions saved by themselves that a box keeps; older ones are deleted.
const KEPT_AUTOMATIC: usize = 10;
/// The boxes whose first version is to be saved, by lowercase name.
const FIRST_VERSIONS_FILE: &str = "first-versions.json";
pub(super) const VERSIONS_CHANGED_EVENT: &str = "box-versions-changed";
const LABEL: &str = "Auto-save";
/// The label of the state a box had before it was switched to another version. The frontend shows
/// both in the app's language.
pub(super) const LABEL_BEFORE_SWITCH: &str = "Auto-save before switching";

/// Hands the running games to the thread that saves boxes.
pub(crate) struct AutoSave(Mutex<mpsc::Sender<Vec<String>>>);

impl AutoSave {
    pub(crate) fn start(app: &tauri::AppHandle) -> Self {
        let (sender, receiver) = mpsc::channel();
        let app = app.clone();
        std::thread::spawn(move || run(&app, &receiver));
        Self(Mutex::new(sender))
    }
}

/// Tells which games run now, so that boxes whose games have ended are saved.
pub(crate) fn running_games_changed(app: &tauri::AppHandle, game_ids: Vec<String>) {
    if let Some(state) = app.try_state::<AutoSave>()
        && let Ok(sender) = state.0.lock()
    {
        let _ = sender.send(game_ids);
    }
}

/// Plans the first version of a newly registered game's box, if every new game is to be saved.
pub(crate) fn expect_first_version(app: &tauri::AppHandle, game_id: &str) {
    let result = (|| {
        if !snapshot_new_games(app)? {
            return Ok(());
        }
        plan(app, game_id)
    })();
    if let Err(error) = result {
        eprintln!("Failed to plan the first version of a box: {error}");
    }
}

/// The box of a newly registered game to ask about saving, when new games are not all saved:
/// a box of its own that has no version yet.
#[tauri::command]
pub(crate) async fn first_version_question(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<Option<String>, String> {
    super::blocking(move || {
        if snapshot_new_games(&app)? {
            return Ok(None);
        }
        box_without_versions(&app, &game_id)
    })
    .await
}

/// Saves a game's box from when the game first ends, as the player chose.
#[tauri::command]
pub(crate) async fn plan_first_version(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<(), String> {
    super::blocking(move || plan(&app, &game_id)).await
}

/// Keeps the first version of a game's box once the game has first ended, for a box of its own
/// that has no version yet.
fn plan(app: &tauri::AppHandle, game_id: &str) -> Result<(), String> {
    let Some(box_name) = box_without_versions(app, game_id)? else {
        return Ok(());
    };
    let mut boxes = first_versions(app)?;
    if boxes.insert(box_name.to_ascii_lowercase()) {
        save_first_versions(app, &boxes)?;
    }
    Ok(())
}

fn box_without_versions(app: &tauri::AppHandle, game_id: &str) -> Result<Option<String>, String> {
    let Some(box_name) = crate::games::games_in_own_sandboxie_boxes(app)?
        .into_iter()
        .find(|(id, _)| id == game_id)
        .map(|(_, box_name)| box_name)
    else {
        return Ok(None);
    };
    // A box already saved is saved anyway. The snapshot folder may be out of reach now.
    let saved = open_store(app).and_then(|store| has_versions(app, &store, &box_name));
    match saved {
        Ok(true) => Ok(None),
        Err(error) if error == "archive_folder_not_set" => Ok(None),
        _ => Ok(Some(box_name)),
    }
}

fn has_versions(
    app: &tauri::AppHandle,
    store: &super::Store,
    box_name: &str,
) -> Result<bool, String> {
    match boxes(app, store)?.id_of(box_name) {
        Some(id) => Ok(!list(store, id)?.is_empty()),
        None => Ok(false),
    }
}

/// A box to save, from when it may be saved until when it is given up.
struct Pending {
    box_name: String,
    due: Instant,
    until: Instant,
}

/// Which boxes are in use and which are to be saved, keyed by lowercase box name.
#[derive(Default)]
struct Schedule {
    running: HashMap<String, String>,
    pending: HashMap<String, Pending>,
}

impl Schedule {
    /// Takes the boxes games run in now: a box no game runs in any longer is to be saved after a
    /// while, and a box a game runs in again is not.
    fn running_now(&mut self, boxes: HashMap<String, String>, now: Instant) {
        for (key, box_name) in self.running.drain() {
            if !boxes.contains_key(&key) {
                self.pending.insert(
                    key,
                    Pending {
                        box_name,
                        due: now + DELAY,
                        until: now + RETRY_LIMIT,
                    },
                );
            }
        }
        for key in boxes.keys() {
            self.pending.remove(key);
        }
        self.running = boxes;
    }

    fn wait(&self, now: Instant) -> Duration {
        self.pending
            .values()
            .map(|pending| pending.due.saturating_duration_since(now))
            .min()
            .unwrap_or(Duration::from_secs(60 * 60))
    }

    /// The boxes to save now, by key and name.
    fn due(&self, now: Instant) -> Vec<(String, String)> {
        self.pending
            .iter()
            .filter(|(_, pending)| pending.due <= now)
            .map(|(key, pending)| (key.clone(), pending.box_name.clone()))
            .collect()
    }

    fn done(&mut self, key: &str) {
        self.pending.remove(key);
    }

    /// Tries a box that is still in use again later, until it is given up. Returns whether it
    /// will be tried again.
    fn retry(&mut self, key: &str, now: Instant) -> bool {
        let Some(pending) = self.pending.get_mut(key) else {
            return false;
        };
        if now + RETRY_INTERVAL < pending.until {
            pending.due = now + RETRY_INTERVAL;
            true
        } else {
            self.pending.remove(key);
            false
        }
    }
}

fn run(app: &tauri::AppHandle, receiver: &mpsc::Receiver<Vec<String>>) {
    let mut schedule = Schedule::default();
    loop {
        match receiver.recv_timeout(schedule.wait(Instant::now())) {
            Ok(game_ids) => match boxes_of(app, &game_ids) {
                Ok(boxes) => schedule.running_now(boxes, Instant::now()),
                Err(error) => eprintln!("Failed to find the boxes of running games: {error}"),
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        for (key, box_name) in schedule.due(Instant::now()) {
            match save(app, &box_name) {
                Ok(true) => schedule.done(&key),
                Ok(false) => {
                    if !schedule.retry(&key, Instant::now()) {
                        eprintln!(
                            "Gave up saving the box {box_name} that stays in use or unreachable"
                        );
                    }
                }
                Err(error) => {
                    eprintln!("Failed to save the box {box_name} by itself: {error}");
                    schedule.done(&key);
                }
            }
        }
    }
}

/// The boxes of their own that the games run in, by lowercase name.
fn boxes_of(
    app: &tauri::AppHandle,
    game_ids: &[String],
) -> Result<HashMap<String, String>, String> {
    Ok(crate::games::games_in_own_sandboxie_boxes(app)?
        .into_iter()
        .filter(|(game_id, _)| game_ids.contains(game_id))
        .map(|(_, box_name)| (box_name.to_ascii_lowercase(), box_name))
        .collect())
}

/// Saves a box whose games have ended, if it is to be saved. Returns false for a box that is
/// still in use, or while the snapshot folder is out of reach, to be tried again later.
fn save(app: &tauri::AppHandle, box_name: &str) -> Result<bool, String> {
    let store = match open_store(app) {
        Err(error) if error == "archive_folder_not_set" => return Ok(true),
        Err(error) if error == "archive_unavailable" => return Ok(false),
        result => result?,
    };
    let key = box_name.to_ascii_lowercase();
    let mut first = first_versions(app)?;
    if !first.contains(&key) && !has_versions(app, &store, box_name)? {
        return Ok(true);
    }
    let start = sandboxie_install_dir(app)?.join("Start.exe");
    if super::box_process_count(&start, box_name)? > 0 {
        return Ok(false);
    }
    let state = app.state::<BoxSnapshots>();
    let Ok(_operation) = state.begin(box_name) else {
        return Ok(false);
    };
    let sandbox = prepare_box(app, box_name)?;
    if save_if_changed(app, &store, &sandbox, box_name, LABEL)?
        && let Some(box_id) = boxes(app, &store)?.id_of(box_name)
    {
        prune(&store, box_id)?;
    }
    if first.remove(&key) {
        save_first_versions(app, &first)?;
    }
    if let Err(error) = app.emit(VERSIONS_CHANGED_EVENT, box_name) {
        eprintln!("Failed to report a saved box: {error}");
    }
    Ok(true)
}

/// Deletes the oldest versions saved by themselves beyond those a box keeps, except those the box
/// is at on any PC, locked ones, the first one, which is often the box as the game was installed
/// in it, and those where branches part or end, so that no branch is lost.
fn prune(store: &super::Store, box_id: &str) -> Result<(), String> {
    let heads = store.heads_of_box(box_id).map_err(io_error)?;
    let versions = list(store, box_id)?;
    let children = |id: &str| {
        versions
            .iter()
            .filter(|version| version.parent.as_deref() == Some(id))
            .count()
    };
    // Deleting a version with one child hands that child to its parent, so the branches stay as
    // counted here.
    let automatic: Vec<&Manifest> = versions
        .iter()
        .filter(|manifest| {
            manifest.automatic
                && !manifest.locked
                && manifest.parent.is_some()
                && !heads.contains(&manifest.id)
                && children(&manifest.id) == 1
        })
        .collect();
    let excess = (automatic.len() + 1).saturating_sub(KEPT_AUTOMATIC);
    for manifest in automatic.iter().take(excess) {
        store.delete(&manifest.id).map_err(io_error)?;
    }
    Ok(())
}

fn snapshot_new_games(app: &tauri::AppHandle) -> Result<bool, String> {
    Ok(app
        .state::<crate::settings::SettingsState>()
        .get()?
        .sandboxie
        .snapshot_new_games)
}

fn first_versions_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join(super::STORE_FOLDER)
        .join(FIRST_VERSIONS_FILE))
}

/// The boxes, in lower case, whose first version is to be saved once their game ends.
pub(super) fn first_versions(app: &tauri::AppHandle) -> Result<BTreeSet<String>, String> {
    match std::fs::read(first_versions_path(app)?) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// Goes on expecting the first version of a box that was renamed.
pub(super) fn box_renamed(app: &tauri::AppHandle, from: &str, to: &str) -> Result<(), String> {
    let mut boxes = first_versions(app)?;
    if boxes.remove(&from.to_ascii_lowercase()) {
        boxes.insert(to.to_ascii_lowercase());
        save_first_versions(app, &boxes)?;
    }
    Ok(())
}

fn save_first_versions(app: &tauri::AppHandle, boxes: &BTreeSet<String>) -> Result<(), String> {
    let path = first_versions_path(app)?;
    let temporary = path.with_extension("json.tmp");
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    std::fs::write(
        &temporary,
        serde_json::to_vec(boxes).map_err(|error| error.to_string())?,
    )
    .and_then(|()| std::fs::rename(&temporary, &path))
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes(names: &[&str]) -> HashMap<String, String> {
        names
            .iter()
            .map(|name| (name.to_ascii_lowercase(), (*name).to_owned()))
            .collect()
    }

    #[test]
    fn saves_a_box_a_while_after_its_games_end_unless_one_starts_again() {
        let start = Instant::now();
        let mut schedule = Schedule::default();
        schedule.running_now(boxes(&["BoxA", "BoxB"]), start);
        assert!(schedule.due(start + DELAY).is_empty());

        schedule.running_now(boxes(&["BoxB"]), start);
        assert_eq!(schedule.wait(start), DELAY);
        assert!(schedule.due(start).is_empty());
        assert_eq!(
            schedule.due(start + DELAY),
            [("boxa".to_owned(), "BoxA".to_owned())]
        );

        // A game started again in the box puts the save off until it ends again.
        schedule.running_now(boxes(&["BoxA", "BoxB"]), start + Duration::from_secs(5));
        assert!(schedule.due(start + DELAY).is_empty());
        let later = start + Duration::from_secs(60);
        schedule.running_now(boxes(&[]), later);
        let mut due = schedule.due(later + DELAY);
        due.sort();
        assert_eq!(due.len(), 2);
        schedule.done("boxa");
        assert_eq!(schedule.due(later + DELAY).len(), 1);
    }

    #[test]
    fn tries_a_box_in_use_again_until_it_is_given_up() {
        let start = Instant::now();
        let mut schedule = Schedule::default();
        schedule.running_now(boxes(&["BoxA"]), start);
        schedule.running_now(boxes(&[]), start);
        let mut now = start + DELAY;
        let mut tries = 0;
        while schedule.retry("boxa", now) {
            assert!(schedule.due(now).is_empty());
            now += RETRY_INTERVAL;
            assert_eq!(schedule.due(now).len(), 1);
            tries += 1;
        }
        assert!(tries > 0 && now <= start + RETRY_LIMIT + RETRY_INTERVAL);
        assert!(schedule.due(now + RETRY_LIMIT).is_empty());
        assert_eq!(schedule.wait(now), Duration::from_secs(60 * 60));
    }

    #[test]
    fn keeps_the_latest_automatic_versions_and_those_not_to_be_lost() {
        let root = std::env::temp_dir().join(format!("primula-auto-save-{}", uuid::Uuid::new_v4()));
        let store = super::super::Store::open(&root).unwrap();
        let source = root.join("missing");
        let box_id = store.add_box("BoxA").unwrap();
        let count = KEPT_AUTOMATIC + 9;
        let mut ids: Vec<String> = Vec::new();
        for index in 0..count {
            let manifest = store
                .capture(
                    &source,
                    super::super::store::Details {
                        label: format!("{index}"),
                        box_id: box_id.clone(),
                        // 5 and 6 are a branch that parts from 4, and 7 goes on from 4 as well.
                        parent: if index == 7 {
                            Some(ids[4].clone())
                        } else {
                            ids.last().cloned()
                        },
                        automatic: index != 1,
                        ..Default::default()
                    },
                    None,
                    &mut |_, _| {},
                )
                .unwrap();
            ids.push(manifest.id);
        }
        // One PC is at the latest one, and another at an older one.
        for (pc_id, id) in [
            ("00000000-0000-4000-8000-00000000000a", &ids[count - 1]),
            ("00000000-0000-4000-8000-00000000000b", &ids[7]),
        ] {
            store.set_head(pc_id, &box_id, "BoxA", id).unwrap();
        }
        store.set_locked(&ids[2], true).unwrap();
        prune(&store, &box_id).unwrap();
        let kept: Vec<String> = list(&store, &box_id)
            .unwrap()
            .into_iter()
            .map(|manifest| manifest.label)
            .collect();
        drop(store);
        let _ = std::fs::remove_dir_all(&root);
        // The first, the one saved by hand, the locked one, where the branches part, the end of the
        // branch and the older current one stay, with the latest others.
        let expected: Vec<String> = [0, 1, 2, 4, 6, 7]
            .into_iter()
            .chain(count - KEPT_AUTOMATIC..count)
            .map(|index| index.to_string())
            .collect();
        assert_eq!(kept, expected);
    }
}
