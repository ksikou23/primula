//! Finds games the user plays that are not registered, and registers them provisionally until the
//! user confirms them.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use tauri::{Emitter, Manager, State};
use tauri_plugin_notification::NotificationExt;

use super::engine::{self, Engine};
use super::install_hints::{self, InstallHints, without_version};
use super::paths::{normalize_path, path_in_directory};
use super::provisional_storage::{self as storage, Detection, ProvisionalGame, TitleMatch};
use super::{GameResult, games_registered_or_deleted, inspect_sandboxie};
use crate::game_catalogs;
use crate::running_games::RunningGamesState;

/// When a program that came to the front is looked at. Those only passed by are not, and the
/// window may be named after the engine at first, or show the title only after the logos.
const CHECKS: [Duration; 5] = [
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// The check from which a window is expected to have its lasting title.
const SETTLED_CHECK: usize = 3;

/// Sent when provisional games are added or removed.
const PROVISIONAL_GAMES_CHANGED_EVENT: &str = "provisional-games-changed";

/// Shown until the frontend sets the text in the user's language.
const DEFAULT_NOTIFICATION_TEXT: &str =
    "Found a game and is recording its playtime. Confirm it on the home screen.";

/// The notification text in the user's language, set by the frontend like the tray menu text.
#[derive(Default)]
pub(crate) struct DetectionNotificationText(Mutex<Option<String>>);

pub(super) fn notify_changed(app: &tauri::AppHandle) {
    if let Err(error) = app.emit(PROVISIONAL_GAMES_CHANGED_EVENT, ()) {
        eprintln!("Failed to notify provisional game changes: {error}");
    }
}

/// Wakes the detection whenever another program comes to the front.
pub(crate) struct DetectionWorker(mpsc::Sender<()>);

pub(crate) fn setup(app: &tauri::App) -> std::io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    let handle = app.handle().clone();
    std::thread::Builder::new()
        .name("game-detection".to_owned())
        .spawn(move || run(&handle, &receiver))?;
    app.manage(DetectionWorker(sender));
    Ok(())
}

pub(crate) fn foreground_changed(app: &tauri::AppHandle) {
    if let Some(worker) = app.try_state::<DetectionWorker>()
        && let Err(error) = worker.0.send(())
    {
        eprintln!("Failed to report a foreground change to the game detection: {error}");
    }
}

/// Waits without waking up until a program comes to the front or is due to be looked at.
fn run(app: &tauri::AppHandle, receiver: &mpsc::Receiver<()>) {
    let mut detector = Detector::default();
    // Changes were not reported before now.
    detector.foreground_changed();
    loop {
        let due = detector.watches.iter().filter_map(Watch::due).min();
        let message = match due {
            Some(due) => receiver.recv_timeout(due.saturating_duration_since(Instant::now())),
            None => receiver
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        match message {
            Ok(()) => detector.foreground_changed(),
            Err(mpsc::RecvTimeoutError::Timeout) => detector.check_due(app),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// A process that came to the front.
struct Watch {
    process_id: u32,
    created_at: u64,
    path: String,
    since: Instant,
    /// The next of `CHECKS`.
    check: usize,
    /// Whether the executable may be a game that is not known yet.
    eligible: bool,
    /// The game registered provisionally, while its title is not certain.
    game: Option<UntitledGame>,
}

struct UntitledGame {
    game_id: String,
    title: String,
    notified: bool,
}

impl Watch {
    fn due(&self) -> Option<Instant> {
        CHECKS.get(self.check).map(|&after| self.since + after)
    }
}

/// What was found out about an executable, kept while the same process runs, so that switching
/// between programs does not read it again, but an updated game is read anew.
struct Evidence {
    created_at: u64,
    engine: Option<Engine>,
    /// Read only when the window titles do not name a game, as it takes much longer.
    hints: Option<InstallHints>,
    /// The window titles that named no game.
    titles: Option<Vec<String>>,
}

#[derive(Default)]
struct Detector {
    watches: Vec<Watch>,
    evidence: HashMap<String, Evidence>,
}

impl Detector {
    fn foreground_changed(&mut self) {
        let front = crate::windows::foreground_process_id()
            .ok()
            .flatten()
            .filter(|&id| id != std::process::id());
        // The title of a game registered already is still looked for in the background.
        self.watches
            .retain(|watch| watch.game.is_some() || Some(watch.process_id) == front);
        // Programs whose executable cannot be read cannot be registered either.
        let Some(process_id) = front else { return };
        let Some(created_at) = crate::windows::process_creation_time(process_id) else {
            return;
        };
        if self
            .watches
            .iter()
            .any(|watch| watch.process_id == process_id && watch.created_at == created_at)
        {
            return;
        }
        if let Ok(path) = crate::windows::executable_path(process_id)
            && let Ok(path) = normalize_path(&path)
        {
            self.watches.push(Watch {
                process_id,
                created_at,
                path,
                since: Instant::now(),
                check: 0,
                eligible: false,
                game: None,
            });
        }
    }

    fn check_due(&mut self, app: &tauri::AppHandle) {
        let now = Instant::now();
        for mut watch in std::mem::take(&mut self.watches) {
            if watch.due().is_some_and(|due| due <= now) {
                let settled = watch.check >= SETTLED_CHECK;
                watch.check += 1;
                match self.check(app, &mut watch, settled) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(error) => eprintln!("Failed to look for a game in front: {error}"),
                }
            }
            if watch.due().is_some() {
                self.watches.push(watch);
            }
        }
    }

    /// Looks at a process, and registers it provisionally when it is a game. Returns whether
    /// nothing is left to find out.
    fn check(
        &mut self,
        app: &tauri::AppHandle,
        watch: &mut Watch,
        settled: bool,
    ) -> GameResult<bool> {
        let process_id = watch.process_id;
        if let Some(game) = &watch.game {
            if crate::windows::process_creation_time(process_id) != Some(watch.created_at) {
                // The game was closed before its title was found.
                if !game.notified && storage::set_title(app, &game.game_id, &game.title, None)? {
                    show_notification(app, &game.title);
                }
                return Ok(true);
            }
        } else {
            let settings = app.state::<crate::settings::SettingsState>().get()?;
            if !settings.detect_games()
                || crate::windows::foreground_process_id()? != Some(process_id)
            {
                return Ok(true);
            }
            if !watch.eligible {
                if is_other_program(&watch.path, settings.hidden_executables())?
                    || started_by_game(app, watch)?
                    || storage::known(app, &watch.path)?
                {
                    return Ok(true);
                }
                watch.eligible = true;
            }
        }

        let titles: Vec<String> = crate::windows::enumerate_windows()?
            .into_iter()
            .filter(|window| window.process_id == process_id)
            .map(|window| window.title)
            .collect();
        if self
            .evidence
            .get(&watch.path)
            .is_none_or(|evidence| evidence.created_at != watch.created_at)
        {
            let evidence = Evidence {
                created_at: watch.created_at,
                engine: engine::detect(Path::new(&watch.path)),
                hints: None,
                titles: None,
            };
            self.evidence.insert(watch.path.clone(), evidence);
        }
        let evidence = self
            .evidence
            .get_mut(&watch.path)
            .ok_or("Missing evidence")?;
        let certain = evidence
            .engine
            .as_ref()
            .is_some_and(|engine| engine.certain);
        let pending = match &watch.game {
            Some(game) => settled && !game.notified,
            None => certain,
        };
        if !pending && evidence.titles.as_ref() == Some(&titles) {
            return Ok(false);
        }

        let names = window_names(&titles);
        let any_engine = evidence.engine.is_some();
        let mut matched = game_catalogs::exact_title(app, &names, any_engine)?
            .map(|index| (names[index].clone(), TitleMatch::Window));
        if matched.is_none() && watch.game.is_none() {
            let hints = evidence
                .hints
                .get_or_insert_with(|| install_hints::read(&watch.path));
            matched = game_catalogs::exact_title(app, &hints.titles, any_engine)?
                .map(|index| (hints.titles[index].clone(), TitleMatch::Installation));
        }
        if matched.is_none() && !certain {
            evidence.titles = Some(titles);
            return Ok(false);
        }
        let (title, title_match) = match matched {
            Some((title, source)) => (title, Some(source)),
            None => {
                let hints = evidence
                    .hints
                    .get_or_insert_with(|| install_hints::read(&watch.path));
                (guess_title(app, &names, hints, settled, &watch.path), None)
            }
        };

        let game = match watch.game.take() {
            Some(game) => {
                // Confirmed or dismissed meanwhile.
                if !storage::set_title(app, &game.game_id, &title, title_match)? {
                    return Ok(true);
                }
                UntitledGame { title, ..game }
            }
            None => {
                let detection = Detection {
                    executable_path: watch.path.clone(),
                    title,
                    engine: evidence.engine.as_ref().map(|engine| engine.name),
                    title_match,
                    sandboxie: inspect_sandboxie(app, Some(process_id), &watch.path).inspect_err(
                        |error| eprintln!("Failed to inspect Sandboxie window: {error}"),
                    ),
                };
                // The player is choosing which executable to register.
                if let Ok(Some(sandboxie)) = &detection.sandboxie
                    && let Some(box_name) = &sandboxie.box_name
                    && app
                        .state::<super::box_install::BoxInstall>()
                        .is_for(box_name)
                {
                    return Ok(true);
                }
                let Some(game_id) = storage::add(app, &detection)? else {
                    return Ok(true);
                };
                // Its playtime is counted from the next look at the running games on.
                crate::running_games::request_refresh(app);
                UntitledGame {
                    game_id,
                    title: detection.title,
                    notified: false,
                }
            }
        };
        notify_changed(app);
        let notify = title_match.is_some() || settled;
        if notify && !game.notified {
            show_notification(app, &game.title);
        }
        watch.game = Some(UntitledGame {
            notified: game.notified || notify,
            ..game
        });
        evidence.titles = Some(titles);
        Ok(title_match.is_some())
    }
}

/// Whether a running game started the process, which then belongs to that game.
fn started_by_game(app: &tauri::AppHandle, watch: &Watch) -> Result<bool, String> {
    let state = app
        .state::<crate::running_games::RunningGamesMonitor>()
        .snapshot()?;
    Ok(match state {
        RunningGamesState::Loaded { result, .. } => result
            .launched_processes
            .game_id(watch.process_id, || Some(watch.created_at))
            .is_some(),
        _ => false,
    })
}

/// The names of a program's windows, without what is added to titles.
fn window_names(titles: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for title in titles {
        let name = clean_title(title);
        if !name.is_empty() && !names.iter().any(|existing| existing == name) {
            names.push(name.to_owned());
        }
    }
    names
}

/// Titles for a game whose name is not in the list, the most reliable first. A window may be
/// named after the engine until it has settled.
fn title_candidates(windows: &[String], installation: &[String], settled: bool) -> Vec<String> {
    if settled {
        [windows, installation].concat()
    } else {
        [installation, windows].concat()
    }
}

/// The title the game is registered under unless the list names it exactly, which is never empty.
fn guess_title(
    app: &tauri::AppHandle,
    windows: &[String],
    hints: &InstallHints,
    settled: bool,
    path: &str,
) -> String {
    let candidates = title_candidates(windows, &hints.titles, settled);
    match game_catalogs::suggested_title(app, &candidates, &hints.dlsite_ids) {
        Ok(Some(title)) if !title.trim().is_empty() => return title.trim().to_owned(),
        Ok(_) => {}
        Err(error) => eprintln!("Failed to suggest a title from the game list: {error}"),
    }
    candidates.into_iter().next().unwrap_or_else(|| {
        Path::new(path)
            .file_stem()
            .map_or_else(|| path.to_owned(), |stem| stem.to_string_lossy().into())
    })
}

/// A window title without Sandboxie's markers and the versions some engines add to it.
pub(super) fn clean_title(title: &str) -> &str {
    let mut title = super::storage::registered_title(title);
    loop {
        let before = title;
        if let Some((name, last)) = title.rsplit_once(" - ")
            && (is_version(last) || last.trim().to_lowercase().starts_with("light.vn"))
        {
            title = name.trim();
        }
        for (open, close) in [('[', ']'), ('(', ')'), ('（', '）'), ('【', '】')] {
            if let Some((name, inside)) = title
                .strip_suffix(close)
                .and_then(|rest| rest.rsplit_once(open))
                && is_version(inside)
            {
                title = name.trim();
            }
        }
        title = without_version(title);
        if title == before {
            return title;
        }
    }
}

/// Whether the text tells a version, as `data ver1.00` does.
fn is_version(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_digit())
        && text.to_lowercase().split_whitespace().any(|word| {
            word.strip_prefix("version")
                .or_else(|| word.strip_prefix("ver"))
                .is_some_and(|rest| !rest.starts_with(char::is_alphabetic))
        })
}

/// Whether the executable is part of Windows, a tool that comes with games, or a program the user
/// hides from the windows to register.
fn is_other_program(path: &str, hidden: &[String]) -> GameResult<bool> {
    if let Ok(windows) = std::env::var("SystemRoot")
        && path_in_directory(path, &windows)?
    {
        return Ok(true);
    }
    let name = path.rsplit('\\').next().unwrap_or(path).to_lowercase();
    Ok(hidden.iter().any(|hidden| hidden.to_lowercase() == name)
        || is_tool(name.strip_suffix(".exe").unwrap_or(&name)))
}

/// Whether the name, in lower case and without its extension, is that of a tool.
fn is_tool(name: &str) -> bool {
    const NAMES: [&str; 24] = [
        "launcher",
        "config",
        "configtool",
        "configure",
        "configuration",
        "envsetting",
        "syscfg",
        "setting",
        "settings",
        "setup",
        "inst",
        "install",
        "installer",
        "update",
        "updater",
        "autoupdate",
        "crashreport",
        "crashreporter",
        "crashhandler",
        "unitycrashhandler",
        "language",
        "menu",
        "startuptool",
        "filechk",
    ];
    const PARTS: [&str; 4] = ["設定", "インストー", "アップデート", "チェックツール"];
    let bare = ["x64", "x86", "64", "32"]
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .unwrap_or(name)
        .trim_end_matches(['_', '-', ' ']);
    NAMES.contains(&bare)
        || name.starts_with("unins")
        || PARTS.iter().any(|part| name.contains(part))
}

fn show_notification(app: &tauri::AppHandle, title: &str) {
    let body = app
        .state::<DetectionNotificationText>()
        .0
        .lock()
        .ok()
        .and_then(|text| text.clone())
        .unwrap_or_else(|| DEFAULT_NOTIFICATION_TEXT.to_owned());
    if let Err(error) = app.notification().builder().title(title).body(body).show() {
        eprintln!("Failed to show a game detection notification: {error}");
    }
}

#[tauri::command]
pub(crate) fn set_detection_notification_text(
    state: State<'_, DetectionNotificationText>,
    text: String,
) -> Result<(), String> {
    *state.0.lock().map_err(|error| error.to_string())? = Some(text);
    Ok(())
}

fn database_error(error: Box<dyn std::error::Error>) -> String {
    eprintln!("Failed to access provisional games: {error}");
    "database_error".to_owned()
}

#[tauri::command]
pub(crate) async fn list_provisional_games(
    app: tauri::AppHandle,
) -> Result<Vec<ProvisionalGame>, String> {
    storage::list(&app).map_err(database_error)
}

#[tauri::command]
pub(crate) async fn confirm_provisional_game(
    app: tauri::AppHandle,
    game_id: String,
    title: String,
    allow_unverified: bool,
) -> Result<String, String> {
    let state = app.state::<crate::erogamescape::ErogamescapeState>();
    let _operation = state.coordinator.begin_operation()?;
    let id = storage::confirm(&app, &game_id, &title, allow_unverified)?;
    games_registered_or_deleted(&app);
    crate::box_snapshots::expect_first_version(&app, &id);
    Ok(id)
}

#[tauri::command]
pub(crate) async fn dismiss_provisional_game(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<(), String> {
    if !storage::dismiss(&app, &game_id).map_err(database_error)? {
        return Err("not_found".to_owned());
    }
    notify_changed(&app);
    crate::running_games::request_refresh(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn list_detection_exclusions(
    app: tauri::AppHandle,
) -> Result<Vec<String>, String> {
    storage::exclusions(&app).map_err(database_error)
}

#[tauri::command]
pub(crate) async fn remove_detection_exclusion(
    app: tauri::AppHandle,
    path: String,
) -> Result<(), String> {
    storage::remove_exclusion(&app, &path).map_err(database_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_removed_from_window_titles() {
        for (title, expected) in [
            ("タイトル", "タイトル"),
            ("[#] タイトル [#]", "タイトル"),
            ("タイトル ver1.02", "タイトル"),
            ("タイトル Ver1.00＋α", "タイトル"),
            ("タイトル Version: 1.02", "タイトル"),
            ("タイトル [data ver1.00 / exe ver2.00]", "タイトル"),
            ("タイトル（Ver 1.1）", "タイトル"),
            ("タイトル - Light.vn 1.2.3", "タイトル"),
            ("タイトル - ver 1.0 [ver2.0]", "タイトル"),
            ("タイトル - 第2章", "タイトル - 第2章"),
            ("タイトル (overtime 2)", "タイトル (overtime 2)"),
            ("タイトル [vertical 2]", "タイトル [vertical 2]"),
            ("タイトル2", "タイトル2"),
        ] {
            assert_eq!(clean_title(title), expected, "{title}");
        }
    }

    #[test]
    fn window_titles_are_trusted_once_settled() {
        let windows = window_names(&["Engine ver1.0".to_owned(), "Engine".to_owned()]);
        assert_eq!(windows, ["Engine"]);
        let installation = ["フォルダー".to_owned()];
        assert_eq!(
            title_candidates(&windows, &installation, false),
            ["フォルダー", "Engine"]
        );
        assert_eq!(
            title_candidates(&windows, &installation, true),
            ["Engine", "フォルダー"]
        );
    }

    #[test]
    fn a_process_is_looked_at_a_limited_number_of_times() {
        let since = Instant::now();
        let mut watch = Watch {
            process_id: 1,
            created_at: 1,
            path: String::new(),
            since,
            check: 0,
            eligible: false,
            game: None,
        };
        assert_eq!(watch.due(), Some(since + Duration::from_secs(5)));
        watch.check = SETTLED_CHECK;
        assert_eq!(watch.due(), Some(since + Duration::from_secs(30)));
        watch.check = CHECKS.len();
        assert_eq!(watch.due(), None);
    }

    #[test]
    fn tools_and_hidden_programs_are_left_out() {
        for name in [
            "config",
            "setup",
            "unins000",
            "uninstall",
            "unitycrashhandler64",
            "launcher_x64",
            "エンジン設定",
            "アンインストール",
        ] {
            assert!(is_tool(name), "{name}");
        }
        for name in ["game", "game64", "configuring hearts", "menulis"] {
            assert!(!is_tool(name), "{name}");
        }
        let hidden = ["Browser.exe".to_owned()];
        assert!(is_other_program(r"C:\Apps\BROWSER.EXE", &hidden).unwrap());
        assert!(!is_other_program(r"C:\Games\Title\game.exe", &hidden).unwrap());
        let windows = std::env::var("SystemRoot").unwrap();
        assert!(is_other_program(&format!(r"{windows}\System32\tool.exe"), &[]).unwrap());
    }
}
