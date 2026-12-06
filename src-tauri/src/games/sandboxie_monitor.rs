use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use tauri::{Emitter, Manager, State};

use super::{Game, launcher_storage};
use crate::windows::{ExecutablePathError, executable_path, processes};

/// Sent whenever the notices shown to the user change, so the app reads them only then.
const SANDBOXIE_NOTICES_CHANGED_EVENT: &str = "sandboxie-notices-changed";

#[derive(Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SandboxieNotice {
    key: String,
    kind: &'static str,
    game_id: String,
    title: String,
    boxes: Vec<String>,
}

struct Observation {
    notice: SandboxieNotice,
    settings: Option<launcher_storage::SandboxieConfiguration>,
}

#[derive(Default)]
struct NoticeState {
    observations: Vec<Observation>,
    dismissed: HashSet<String>,
    failed: bool,
    unavailable: bool,
}

#[derive(Default)]
pub(crate) struct SandboxieNotices {
    state: Mutex<NoticeState>,
    scanning: AtomicBool,
    generation: AtomicU64,
    app: OnceLock<tauri::AppHandle>,
}

impl SandboxieNotices {
    pub(crate) fn new(app: tauri::AppHandle) -> Self {
        let notices = Self::default();
        let _ = notices.app.set(app);
        notices
    }

    pub(crate) fn settings_changed(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.update(|state| state.observations.clear());
    }

    /// Changes the state, and tells the app when the notices shown to the user changed.
    fn update(&self, change: impl FnOnce(&mut NoticeState)) {
        let changed = match self.state.lock() {
            Ok(mut state) => {
                let before = snapshot(&state);
                change(&mut state);
                snapshot(&state) != before
            }
            Err(error) => {
                eprintln!("Failed to lock Sandboxie notices: {error}");
                return;
            }
        };
        if changed
            && let Some(app) = self.app.get()
            && let Err(error) = app.emit(SANDBOXIE_NOTICES_CHANGED_EVENT, ())
        {
            eprintln!("Failed to notify Sandboxie notice changes: {error}");
        }
    }
}

enum ScanError {
    Unavailable(String),
    Inspection(String),
}

impl From<String> for ScanError {
    fn from(error: String) -> Self {
        Self::Inspection(error)
    }
}

impl From<&str> for ScanError {
    fn from(error: &str) -> Self {
        Self::Inspection(error.to_owned())
    }
}

fn scan(app: &tauri::AppHandle, games: &[Game]) -> Result<Vec<Observation>, ScanError> {
    let global = app
        .state::<crate::settings::SettingsState>()
        .get()?
        .sandboxie;
    if !global.enabled {
        return Ok(Vec::new());
    }
    let install_dir = global.install_dir.as_deref();
    let processes = if games.is_empty() {
        Vec::new()
    } else {
        processes::list_processes().map_err(|error| error.to_string())?
    };
    let index = super::ExecutableIndex::new(games.iter().map(|game| game.executable_path.as_str()))
        .map_err(|error| error.to_string())?;
    let mut candidates = Vec::new();
    for process in processes {
        let names = index
            .names(&process.name)
            .map_err(|error| error.to_string())?;
        if names.is_empty() {
            continue;
        }
        let path = match executable_path(process.id) {
            Ok(path) => path,
            Err(ExecutablePathError::ProcessUnavailable) => continue,
            Err(error) => {
                return Err(format!("Failed to inspect process {}: {error:?}", process.id).into());
            }
        };
        let matching = index.paths(&path).map_err(|error| error.to_string())?;
        if matching.is_empty() {
            continue;
        }
        candidates.push((process.id, path, matching));
    }
    // The helper is also called without candidates to report availability.
    let queries: Vec<_> = candidates
        .iter()
        .map(|(pid, path, _)| (*pid, path.as_str()))
        .collect();
    let results =
        crate::sandboxie::inspect_processes(install_dir, &queries).map_err(
            |error| match error {
                crate::sandboxie::Error::Unavailable(error) => ScanError::Unavailable(error),
                crate::sandboxie::Error::Failed(error) => ScanError::Inspection(error),
            },
        )?;
    let mut boxes: HashMap<usize, Vec<launcher_storage::SandboxieConfiguration>> = HashMap::new();
    for ((pid, path, matching), result) in candidates.into_iter().zip(results) {
        let Some(sandboxed) = result? else {
            continue;
        };
        let current = executable_path(pid)
            .map_err(|error| format!("Failed to recheck process {pid}: {error:?}"))?;
        if !super::same_executable(&current, &path)? {
            return Err(ScanError::Inspection(
                "Process executable changed during Sandboxie inspection".into(),
            ));
        }
        for game_index in matching {
            let entries = boxes.entry(game_index).or_default();
            if !entries.iter().any(|entry| {
                entry
                    .box_name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(&sandboxed.box_name))
            }) {
                entries.push(launcher_storage::SandboxieConfiguration {
                    box_name: Some(sandboxed.box_name.clone()),
                    virtual_executable_path: sandboxed.virtual_executable_path.clone(),
                });
            }
        }
    }
    let mut observations = Vec::new();
    for (index, entries) in boxes {
        let game = &games[index];
        let enabled = if entries.len() == 1 {
            let current = launcher_storage::get(app, &game.game_id)
                .map_err(|error| error.to_string())?
                .ok_or("Game no longer exists")?;
            current.enabled
        } else {
            false
        };
        if let Some(observation) = make_observation(game, entries, enabled) {
            observations.push(observation);
        }
    }
    observations.sort_by(|a, b| a.notice.key.cmp(&b.notice.key));
    Ok(observations)
}

fn make_observation(
    game: &Game,
    mut entries: Vec<launcher_storage::SandboxieConfiguration>,
    enabled: bool,
) -> Option<Observation> {
    if entries.is_empty() || (entries.len() == 1 && enabled) {
        return None;
    }
    entries.sort_by(|a, b| a.box_name.cmp(&b.box_name));
    let names: Vec<String> = entries
        .iter()
        .filter_map(|entry| entry.box_name.clone())
        .collect();
    let kind = if names.len() > 1 {
        "multipleBoxes"
    } else {
        "switch"
    };
    Some(Observation {
        notice: SandboxieNotice {
            key: format!("{}:{kind}:{names:?}", game.game_id),
            kind,
            game_id: game.game_id.clone(),
            title: game
                .title
                .clone()
                .unwrap_or_else(|| game.executable_path.clone()),
            boxes: names,
        },
        settings: (kind == "switch").then(|| entries.remove(0)),
    })
}

pub(crate) fn refresh(app: &tauri::AppHandle, games: &[Game]) {
    let notices = app.state::<SandboxieNotices>();
    if let Ok(settings) = app.state::<crate::settings::SettingsState>().get() {
        if !settings.sandboxie.enabled {
            notices.generation.fetch_add(1, Ordering::AcqRel);
            notices.update(|state| {
                state.observations.clear();
                state.dismissed.clear();
                state.failed = false;
                state.unavailable = false;
            });
            return;
        }
    }
    if notices
        .scanning
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let handle = app.clone();
    let games = games.to_vec();
    let generation = notices.generation.load(Ordering::Acquire);
    if let Err(error) = std::thread::Builder::new()
        .name("sandboxie-monitor".into())
        .spawn(move || {
            struct ScanGuard(tauri::AppHandle);
            impl Drop for ScanGuard {
                fn drop(&mut self) {
                    self.0
                        .state::<SandboxieNotices>()
                        .scanning
                        .store(false, Ordering::Release);
                }
            }
            let _guard = ScanGuard(handle.clone());
            refresh_worker(&handle, &games, generation);
        })
    {
        eprintln!("Failed to start Sandboxie inspection: {error}");
        notices.scanning.store(false, Ordering::Release);
        notices.update(|state| state.failed = true);
    }
}

fn refresh_worker(app: &tauri::AppHandle, games: &[Game], generation: u64) {
    let result = scan(app, games);
    let notices = app.state::<SandboxieNotices>();
    notices.update(|state| {
        // Checked under the lock, so a settings change during the scan discards its result.
        if notices.generation.load(Ordering::Acquire) == generation {
            apply_scan(state, result);
        }
    });
}

fn apply_scan(state: &mut NoticeState, result: Result<Vec<Observation>, ScanError>) {
    match result {
        Ok(observations) => {
            let keys: HashSet<_> = observations
                .iter()
                .map(|item| item.notice.key.clone())
                .collect();
            state.dismissed.retain(|key| keys.contains(key));
            state.observations = observations;
            state.failed = false;
            state.unavailable = false;
        }
        Err(ScanError::Unavailable(error)) => {
            eprintln!("Sandboxie is unavailable: {error}");
            state.observations.clear();
            state.failed = false;
            state.unavailable = true;
        }
        Err(ScanError::Inspection(error)) => {
            eprintln!("Failed to inspect running Sandboxie games: {error}");
            state.failed = true;
            state.unavailable = false;
        }
    }
}

#[derive(PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SandboxieNoticeSnapshot {
    notices: Vec<SandboxieNotice>,
    failed: bool,
    unavailable: bool,
}

/// What the user is shown: the notices not dismissed, and whether inspection works.
fn snapshot(state: &NoticeState) -> SandboxieNoticeSnapshot {
    SandboxieNoticeSnapshot {
        notices: state
            .observations
            .iter()
            .filter(|item| !state.dismissed.contains(&item.notice.key))
            .map(|item| item.notice.clone())
            .collect(),
        failed: state.failed,
        unavailable: state.unavailable,
    }
}

#[tauri::command]
pub(crate) fn get_sandboxie_notices(
    state: State<'_, SandboxieNotices>,
) -> Result<SandboxieNoticeSnapshot, String> {
    let state = state.state.lock().map_err(|error| error.to_string())?;
    Ok(snapshot(&state))
}

#[tauri::command]
pub(crate) fn dismiss_sandboxie_notice(
    state: State<'_, SandboxieNotices>,
    key: String,
) -> Result<(), String> {
    state.update(|state| {
        if state.observations.iter().any(|item| item.notice.key == key) {
            state.dismissed.insert(key);
        }
    });
    Ok(())
}

#[tauri::command]
pub(crate) async fn accept_sandboxie_notice(
    app: tauri::AppHandle,
    key: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || accept_notice(&app, &key))
        .await
        .map_err(|error| {
            eprintln!("Sandboxie notice task failed: {error}");
            "sandboxie_detection_error".to_owned()
        })?
}

fn accept_notice(app: &tauri::AppHandle, key: &str) -> Result<(), String> {
    let running = super::list_running_games(app)?;
    let mut observations = scan(app, &running.games).map_err(|error| {
        match error {
            ScanError::Unavailable(error) | ScanError::Inspection(error) => {
                eprintln!("Failed to recheck Sandboxie notice: {error}");
            }
        }
        "sandboxie_detection_error".to_owned()
    })?;
    let observation = observations
        .iter_mut()
        .find(|item| item.notice.key == key)
        .ok_or("sandboxie_detection_error")?;
    let settings = observation
        .settings
        .as_ref()
        .ok_or("sandboxie_detection_error")?;
    if !launcher_storage::enable_if_disabled(app, &observation.notice.game_id, settings)
        .map_err(|error| error.to_string())?
    {
        return Err("sandboxie_settings_changed".into());
    }

    crate::running_games::request_refresh(app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> Game {
        Game {
            game_id: "id".into(),
            title: Some("Game".into()),
            executable_path: r"C:\Game.exe".into(),
            linked_id: None,
            registered_at: String::new(),
        }
    }

    fn box_entry(name: &str) -> launcher_storage::SandboxieConfiguration {
        launcher_storage::SandboxieConfiguration {
            box_name: Some(name.into()),
            virtual_executable_path: r"C:\Game.exe".into(),
        }
    }

    #[test]
    fn single_box_proposes_switch_only_for_normal_games() {
        let proposal = make_observation(&game(), vec![box_entry("A")], false).unwrap();
        assert_eq!(proposal.notice.kind, "switch");
        assert_eq!(proposal.settings.unwrap().box_name.as_deref(), Some("A"));
        assert!(make_observation(&game(), vec![box_entry("A")], true).is_none());
    }

    #[test]
    fn multiple_boxes_warn_without_proposing_a_setting() {
        let warning =
            make_observation(&game(), vec![box_entry("B"), box_entry("A")], true).unwrap();
        assert_eq!(warning.notice.kind, "multipleBoxes");
        assert_eq!(warning.notice.boxes, ["A", "B"]);
        assert!(warning.settings.is_none());
    }

    #[test]
    fn settings_change_keeps_dismissed_notices() {
        let notices = SandboxieNotices::default();
        let observation = make_observation(&game(), vec![box_entry("A")], false).unwrap();
        let key = observation.notice.key.clone();
        {
            let mut state = notices.state.lock().unwrap();
            state.observations.push(observation);
            state.dismissed.insert(key.clone());
        }

        notices.settings_changed();

        let state = notices.state.lock().unwrap();
        assert!(state.observations.is_empty());
        assert!(state.dismissed.contains(&key));
        assert_eq!(notices.generation.load(Ordering::Acquire), 1);
    }
}
