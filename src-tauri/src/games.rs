#[cfg(target_os = "windows")]
pub(super) mod audio_restore_storage;
#[cfg(target_os = "windows")]
mod background_mute_storage;
#[cfg(target_os = "windows")]
mod launch;
#[cfg(target_os = "windows")]
pub(crate) use launch::{focus_remote_window, remote_game_window};
#[cfg(target_os = "windows")]
mod launcher_storage;
#[cfg(target_os = "windows")]
mod paths;
#[cfg(target_os = "windows")]
pub(crate) use paths::ExecutableIndex;
mod game_data;
#[cfg(target_os = "windows")]
mod playtime_storage;
#[cfg(target_os = "windows")]
mod running;
#[cfg(target_os = "windows")]
pub(crate) mod sandboxie_monitor;

#[cfg(target_os = "windows")]
type GameResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Game {
    pub(crate) game_id: String,
    pub(crate) title: Option<String>,
    pub(crate) executable_path: String,
    linked_id: Option<i64>,
    registered_at: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameListItem {
    game_id: String,
    title: Option<String>,
    executable_path: String,
    linked_id: Option<i64>,
    furigana: Option<String>,
    vndb_aliases: Vec<String>,
    release_date: Option<String>,
    last_played_at: Option<String>,
    total_playtime_seconds: u64,
}

// Remote responses are relayed through a 64 KiB stdio command limit.
#[cfg(target_os = "windows")]
const REMOTE_PAGE_BYTES: usize = 48 * 1024;
#[cfg(target_os = "windows")]
const REMOTE_STATUS_GAME_IDS: usize = 500;

#[cfg(target_os = "windows")]
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteGame {
    game_id: String,
    title: Option<String>,
    furigana: Option<String>,
    release_date: Option<String>,
    last_played_at: Option<String>,
    total_playtime_seconds: u64,
    running: Option<bool>,
}

#[cfg(target_os = "windows")]
fn remote_text(text: String) -> String {
    let mut chars = text.chars();
    let mut shortened: String = chars.by_ref().take(256).collect();
    if chars.next().is_some() {
        shortened.push('…');
    }
    shortened
}

#[cfg(target_os = "windows")]
fn remote_running(snapshot: &crate::running_games::RunningGamesState, game_id: &str) -> Option<bool> {
    match snapshot {
        crate::running_games::RunningGamesState::Loaded { result, .. } => {
            if result.games.iter().any(|running| running.game_id == game_id) {
                Some(true)
            } else if result.incomplete || result.uncertain_game_ids.iter().any(|id| id == game_id) {
                None
            } else {
                Some(false)
            }
        }
        _ => None,
    }
}

#[cfg(target_os = "windows")]
fn remote_game_page(
    games: Vec<GameListItem>,
    snapshot: &crate::running_games::RunningGamesState,
    offset: u32,
    stream_game_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    let total = games.len();
    let mut page = Vec::new();
    let mut bytes = 0;
    for game in games.into_iter().skip(offset as usize) {
        let running = remote_running(snapshot, &game.game_id);
        let item = RemoteGame {
            game_id: game.game_id,
            title: game.title.map(remote_text),
            furigana: game.furigana.map(remote_text),
            release_date: game.release_date,
            last_played_at: game.last_played_at,
            total_playtime_seconds: game.total_playtime_seconds,
            running,
        };
        let size = serde_json::to_vec(&item).map_err(|error| error.to_string())?.len() + 1;
        if !page.is_empty() && bytes + size > REMOTE_PAGE_BYTES {
            break;
        }
        bytes += size;
        page.push(item);
    }
    let more = (offset as usize).saturating_add(page.len()) < total;
    Ok(serde_json::json!({ "games": page, "more": more, "streamGameId": stream_game_id }))
}

#[cfg(target_os = "windows")]
pub(crate) fn remote_game_list(
    app: &tauri::AppHandle,
    offset: u32,
    stream_game_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    use tauri::Manager;
    let games = storage::list_for_display(app).map_err(|error| {
        eprintln!("Failed to retrieve remote game list: {error}");
        "database_error".to_owned()
    })?;
    let snapshot = app.state::<crate::running_games::RunningGamesMonitor>().snapshot()?;
    remote_game_page(games, &snapshot, offset, stream_game_id)
}

#[cfg(target_os = "windows")]
fn remote_status_value(
    snapshot: &crate::running_games::RunningGamesState,
    stream_game_id: Option<&str>,
) -> serde_json::Value {
    let (running, uncertain, incomplete) = match snapshot {
        crate::running_games::RunningGamesState::Loaded { result, .. } => {
            let running: Vec<&str> = result.games.iter().map(|game| game.game_id.as_str()).collect();
            let uncertain: Vec<&str> = result.uncertain_game_ids.iter().map(String::as_str).collect();
            let truncated = running.len() > REMOTE_STATUS_GAME_IDS || uncertain.len() > REMOTE_STATUS_GAME_IDS;
            (running, uncertain, result.incomplete || truncated)
        }
        _ => (Vec::new(), Vec::new(), true),
    };
    serde_json::json!({
        "runningGameIds": &running[..running.len().min(REMOTE_STATUS_GAME_IDS)],
        "uncertainGameIds": &uncertain[..uncertain.len().min(REMOTE_STATUS_GAME_IDS)],
        "incomplete": incomplete,
        "streamGameId": stream_game_id,
    })
}

#[cfg(target_os = "windows")]
pub(crate) fn remote_game_status(
    app: &tauri::AppHandle,
    stream_game_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    use tauri::Manager;
    let snapshot = app.state::<crate::running_games::RunningGamesMonitor>().snapshot()?;
    Ok(remote_status_value(&snapshot, stream_game_id))
}

#[cfg(target_os = "windows")]
pub(crate) fn remote_launch_game(app: &tauri::AppHandle, game_id: &str) -> Result<(), String> {
    launch::launch_remote_game(app, game_id)
}

#[cfg(target_os = "windows")]
pub(crate) fn remote_game_exists(app: &tauri::AppHandle, game_id: &str) -> Result<bool, String> {
    storage::list(app).map(|games| games.iter().any(|game| game.game_id == game_id)).map_err(|error| {
        eprintln!("Failed to retrieve remote game: {error}");
        "database_error".to_owned()
    })
}

#[cfg(target_os = "windows")]
pub(crate) fn remote_game_title(app: &tauri::AppHandle, game_id: &str) -> Result<Option<String>, String> {
    let games = storage::list_for_display(app).map_err(|error| {
        eprintln!("Failed to retrieve remote game title: {error}");
        "database_error".to_owned()
    })?;
    let game = games.into_iter().find(|game| game.game_id == game_id).ok_or("not_found")?;
    Ok(game.title.map(|title| title.chars().take(256).collect()))
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunningGames {
    pub(crate) games: Vec<Game>,
    pub(crate) incomplete: bool,
    title_update_failed: bool,
    #[serde(skip)]
    pub(crate) titles_changed: bool,
    pub(crate) uncertain_game_ids: Vec<String>,
}

#[cfg(test)]
mod running_games_serialization_tests {
    use super::RunningGames;

    #[test]
    fn exposes_uncertain_game_ids_in_snapshots() {
        let snapshot = RunningGames {
            games: vec![],
            incomplete: true,
            title_update_failed: false,
            titles_changed: false,
            uncertain_game_ids: vec!["game-a".to_owned()],
        };
        let serialized = serde_json::to_value(snapshot).unwrap();
        assert_eq!(
            serialized["uncertainGameIds"],
            serde_json::json!(["game-a"])
        );
    }
}

#[cfg(all(test, target_os = "windows"))]
mod remote_tests {
    use super::*;
    use crate::running_games::RunningGamesState;

    fn item(game_id: String, title: String) -> GameListItem {
        GameListItem {
            game_id,
            title: Some(title),
            executable_path: String::new(),
            linked_id: None,
            furigana: Some("ふりがな".repeat(100)),
            vndb_aliases: Vec::new(),
            release_date: Some("2024-01-02".to_owned()),
            last_played_at: None,
            total_playtime_seconds: 42,
        }
    }

    fn loaded(running: &[&str], uncertain: Vec<String>, incomplete: bool) -> RunningGamesState {
        RunningGamesState::Loaded {
            result: RunningGames {
                games: running.iter().map(|id| Game {
                    game_id: (*id).to_owned(),
                    title: None,
                    executable_path: String::new(),
                    linked_id: None,
                    registered_at: String::new(),
                }).collect(),
                incomplete,
                title_update_failed: false,
                titles_changed: false,
                uncertain_game_ids: uncertain,
            },
            foreground_tracking_failed: false,
        }
    }

    #[test]
    fn game_pages_stay_within_the_relay_limit_and_cover_every_game() {
        let games = (0..200).map(|index| item(format!("game-{index:03}"), "長".repeat(300))).collect::<Vec<_>>();
        let snapshot = loaded(&["game-001"], Vec::new(), false);
        let mut offset = 0;
        let mut seen = Vec::new();
        loop {
            let games = (0..200).map(|index| item(format!("game-{index:03}"), "長".repeat(300))).collect();
            let page = remote_game_page(games, &snapshot, offset, Some("game-001")).unwrap();
            assert!(serde_json::to_vec(&page).unwrap().len() < 60_000);
            let items = page["games"].as_array().unwrap();
            assert!(!items.is_empty());
            assert_eq!(items[0]["title"].as_str().unwrap().chars().count(), 257);
            seen.extend(items.iter().map(|game| game["gameId"].as_str().unwrap().to_owned()));
            offset += items.len() as u32;
            if !page["more"].as_bool().unwrap() {
                break;
            }
        }
        assert_eq!(seen, games.iter().map(|game| game.game_id.clone()).collect::<Vec<_>>());
    }

    #[test]
    fn status_marks_truncated_running_information_as_incomplete() {
        let uncertain = (0..=REMOTE_STATUS_GAME_IDS).map(|index| format!("game-{index}")).collect();
        let status = remote_status_value(&loaded(&["running"], uncertain, false), None);
        assert_eq!(status["runningGameIds"], serde_json::json!(["running"]));
        assert_eq!(status["uncertainGameIds"].as_array().unwrap().len(), REMOTE_STATUS_GAME_IDS);
        assert_eq!(status["incomplete"], true);
        assert_eq!(remote_status_value(&RunningGamesState::Loading, Some("game"))["incomplete"], true);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlaytimeMode {
    Inherit,
    Running,
    Active,
}

impl PlaytimeMode {
    fn override_as_str(self) -> Option<&'static str> {
        match self {
            Self::Inherit => None,
            Self::Running => Some("running"),
            Self::Active => Some("active"),
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlaytimeGame {
    pub(crate) game_id: String,
    pub(crate) executable_path: String,
    pub(crate) mode: PlaytimeMode,
    pub(crate) total_seconds: u64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameBackgroundMuteOverride {
    pub(crate) game_id: String,
    pub(crate) enabled: Option<bool>,
    pub(crate) delay_seconds: Option<u8>,
}

#[cfg(target_os = "windows")]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BackgroundMuteGame {
    pub(crate) game_id: String,
    pub(crate) executable_path: String,
    pub(crate) enabled: bool,
    pub(crate) delay_seconds: u8,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DailyActivity {
    game_id: String,
    title: Option<String>,
    playtime_seconds: u64,
    activity_minutes: Vec<u8>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlaytimeHistory {
    date: String,
    game: Option<HistoryGame>,
    activities: Vec<DailyActivity>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HistoryGame {
    title: Option<String>,
    total_seconds: u64,
}

pub(crate) const ACTIVITY_BITMAP_BYTES: usize = 180;

pub(crate) fn select_title(candidates: &[Option<&str>]) -> Option<String> {
    candidates
        .iter()
        .flatten()
        .map(|title| title.trim())
        .find(|title| !title.is_empty())
        .map(str::to_owned)
}

pub(crate) struct PlaytimeUpdate {
    pub(crate) game_id: String,
    pub(crate) local_date: String,
    pub(crate) seconds: i64,
    pub(crate) activity_minutes: [u8; ACTIVITY_BITMAP_BYTES],
}

pub(crate) struct LastPlayedUpdate {
    pub(crate) game_id: String,
    pub(crate) timestamp: String,
}

pub(crate) struct GameDatabaseInitialization(Result<(), String>);

pub(crate) fn setup_database(app: &mut tauri::App) {
    use tauri::Manager;
    #[cfg(target_os = "windows")]
    let result = storage::database_path(app.handle())
        .and_then(|path| storage::initialize_database_at(&path))
        .map_err(|error| {
            eprintln!("Failed to initialize game database: {error}");
            error.to_string()
        });
    #[cfg(not(target_os = "windows"))]
    let result = Ok(());
    app.manage(GameDatabaseInitialization(result));
}

#[tauri::command]
pub(crate) fn check_game_database(
    state: tauri::State<'_, GameDatabaseInitialization>,
) -> Result<(), String> {
    state.0.clone()
}

#[cfg(target_os = "windows")]
const BACKGROUND_MUTE_OVERRIDE_SCHEMA: &str = "
CREATE TABLE game_background_mute_enabled_overrides (
    game_id TEXT PRIMARY KEY NOT NULL,
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
);
CREATE TABLE game_background_mute_delay_overrides (
    game_id TEXT PRIMARY KEY NOT NULL,
    delay_seconds INTEGER NOT NULL CHECK (delay_seconds BETWEEN 0 AND 60),
    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
);";

#[cfg(target_os = "windows")]
pub(crate) mod storage {
    use std::cmp::Ordering;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
    use tauri::Manager;

    use super::GameResult as StorageResult;
    use super::paths::{check_comparison, compare_paths, normalize_path};
    use super::{BACKGROUND_MUTE_OVERRIDE_SCHEMA, Game, GameListItem};
    #[cfg(test)]
    use super::{LastPlayedUpdate, PlaytimeUpdate};
    use crate::windows::{ExecutablePathError, WindowInfo, processes};

    const DATABASE_NAME: &str = "primula.sqlite3";
    const SCHEMA_VERSION: i64 = 11;

    const LAUNCHER_SCHEMA: &str = "
CREATE TABLE game_launcher_steps (
    game_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (typeof(position) = 'integer' AND position >= 0),
    launcher_type TEXT NOT NULL CHECK (length(trim(launcher_type)) > 0),
    PRIMARY KEY (game_id, position),
    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX game_launcher_one_sandboxie
    ON game_launcher_steps (game_id)
    WHERE launcher_type = 'sandboxie';
CREATE TABLE game_sandboxie_settings (
    game_id TEXT PRIMARY KEY NOT NULL,
    box_name TEXT CHECK (box_name IS NULL OR length(trim(box_name)) > 0),
    virtual_executable_path TEXT NOT NULL CHECK (length(trim(virtual_executable_path)) > 0),
    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
);";

    pub(crate) const VNDB_SCHEMA: &str = "
CREATE TABLE vndb_vn (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    alttitle TEXT,
    aliases TEXT NOT NULL
);";

    const BRAND_SCHEMA: &str = "
CREATE TABLE local_brands (
    brand_id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    name_key TEXT NOT NULL UNIQUE,
    furigana TEXT
);
CREATE TABLE game_brand_overrides (
    game_id TEXT PRIMARY KEY NOT NULL,
    local_brand_id TEXT,
    erogamescape_brand_id INTEGER,
    CHECK ((local_brand_id IS NOT NULL) != (erogamescape_brand_id IS NOT NULL)),
    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE,
    FOREIGN KEY (local_brand_id) REFERENCES local_brands(brand_id) ON DELETE RESTRICT,
    FOREIGN KEY (erogamescape_brand_id) REFERENCES erogamescape_brands(erogamescape_brand_id) ON DELETE RESTRICT
);";

    pub(crate) const EROGAMESCAPE_SCHEMA: &str = "
CREATE TABLE erogamescape_brands (
    erogamescape_brand_id INTEGER PRIMARY KEY,
    brand_name TEXT,
    furigana TEXT,
    kind TEXT
);
CREATE TABLE erogamescape_games (
    erogamescape_game_id INTEGER PRIMARY KEY,
    erogamescape_brand_id INTEGER,
    game_name TEXT,
    furigana TEXT,
    release_date TEXT,
    dlsite_domain TEXT,
    dlsite_id TEXT,
    fanza_genre TEXT,
    fanza_subgenre TEXT,
    fanza_id TEXT,
    steam_id TEXT,
    booth_subdomain TEXT,
    booth_id TEXT,
    vndb_id TEXT,
    model TEXT,
    erogame INTEGER CHECK (erogame IN (0, 1)),
    FOREIGN KEY (erogamescape_brand_id) REFERENCES erogamescape_brands(erogamescape_brand_id)
);
CREATE TABLE game_erogamescape_links (
    game_id TEXT PRIMARY KEY NOT NULL,
    erogamescape_game_id INTEGER NOT NULL,
    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE,
    FOREIGN KEY (erogamescape_game_id) REFERENCES erogamescape_games(erogamescape_game_id)
);";

    pub(crate) fn database_path(app: &tauri::AppHandle) -> StorageResult<PathBuf> {
        Ok(app.path().app_data_dir()?.join(DATABASE_NAME))
    }

    pub(super) fn prepare_connection(connection: Connection) -> StorageResult<(Connection, Arc<AtomicBool>)> {
        prepare_connection_with_timeout(connection, Duration::from_secs(5))
    }

    fn prepare_connection_with_timeout(
        mut connection: Connection,
        timeout: Duration,
    ) -> StorageResult<(Connection, Arc<AtomicBool>)> {
        connection.busy_timeout(timeout)?;
        connection.pragma_update(None, "foreign_keys", true)?;
        let comparison_failed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&comparison_failed);
        connection.create_collation("WINDOWS_PATH", move |left, right| {
            compare_paths(left, right, &flag)
        })?;

        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == SCHEMA_VERSION {
            return Ok((connection, comparison_failed));
        }
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 =
            transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => {
                transaction.execute_batch(
                    "CREATE TABLE games (
                    game_id TEXT PRIMARY KEY NOT NULL,
                    executable_path TEXT NOT NULL COLLATE WINDOWS_PATH UNIQUE,
                    user_title TEXT,
                    registered_window_title TEXT NOT NULL,
                    latest_window_title TEXT,
                    registered_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                    last_played_at TEXT
                );
                CREATE TABLE game_playtime_mode_overrides (
                    game_id TEXT PRIMARY KEY NOT NULL,
                    mode TEXT NOT NULL CHECK (mode IN ('running', 'active')),
                    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
                );
                CREATE TABLE daily_playtimes (
                    game_id TEXT NOT NULL,
                    local_date TEXT NOT NULL,
                    playtime_seconds INTEGER NOT NULL DEFAULT 0
                        CHECK (playtime_seconds >= 0),
                    activity_minutes BLOB NOT NULL
                        CHECK (typeof(activity_minutes) = 'blob' AND length(activity_minutes) = 180),
                    PRIMARY KEY (game_id, local_date),
                    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
                );
                CREATE INDEX daily_playtimes_date ON daily_playtimes (local_date, game_id);",
                )?;
                transaction.execute_batch(BACKGROUND_MUTE_OVERRIDE_SCHEMA)?;
                transaction.execute_batch(EROGAMESCAPE_SCHEMA)?;
            }
            5 => {
                transaction.execute_batch(BACKGROUND_MUTE_OVERRIDE_SCHEMA)?;
                transaction.execute_batch(EROGAMESCAPE_SCHEMA)?;
            }
            6 => {
                transaction.execute_batch(EROGAMESCAPE_SCHEMA)?;
            }
            7 => {
                transaction.execute_batch(
                    "ALTER TABLE erogamescape_games ADD COLUMN model TEXT;
                     ALTER TABLE erogamescape_games ADD COLUMN erogame INTEGER CHECK (erogame IN (0, 1));",
                )?;
            }
            8 | 9 | 10 => {}
            SCHEMA_VERSION => {}
            _ => return Err(format!("Unsupported game database schema version: {version}").into()),
        }
        if version < 9 {
            transaction.execute_batch(BRAND_SCHEMA)?;
        }
        if version < 10 {
            transaction.execute_batch(VNDB_SCHEMA)?;
        }
        if version < 11 {
            transaction.execute_batch(LAUNCHER_SCHEMA)?;
            transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        transaction.commit()?;
        Ok((connection, comparison_failed))
    }

    fn open_database(path: &Path) -> StorageResult<(Connection, Arc<AtomicBool>)> {
        prepare_connection(Connection::open(path)?)
    }

    pub(super) fn initialize_database_at(path: &Path) -> StorageResult<()> {
        std::fs::create_dir_all(path.parent().ok_or("Missing database directory")?)?;
        open_database(path)?;
        Ok(())
    }

    pub(crate) fn open_existing_database(
        path: &Path,
    ) -> StorageResult<(Connection, Arc<AtomicBool>)> {
        prepare_connection(Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?)
    }

    pub(crate) fn open_existing_database_read_only(path: &Path) -> StorageResult<Connection> {
        let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version != SCHEMA_VERSION {
            drop(connection);
            let (migrated, _) = open_existing_database(path)?;
            drop(migrated);
            let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            connection.busy_timeout(Duration::from_secs(5))?;
            return Ok(connection);
        }
        Ok(connection)
    }

    pub(super) fn open_audio_database(path: &Path) -> StorageResult<(Connection, Arc<AtomicBool>)> {
        prepare_connection_with_timeout(
            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?,
            Duration::ZERO,
        )
    }

    pub(super) fn database_exists(app: &tauri::AppHandle) -> StorageResult<bool> {
        Ok(database_path(app)?.try_exists()?)
    }

    fn stored_window_title(title: &str) -> &str {
        let trimmed = title.trim();
        match trimmed
            .strip_prefix("[#]")
            .and_then(|title| title.strip_suffix("[#]"))
        {
            Some(title) => title.trim(),
            None => title,
        }
    }

    #[cfg(test)]
    fn insert_game(
        connection: &mut Connection,
        comparison_failed: &AtomicBool,
        path: &str,
        title: &str,
    ) -> StorageResult<Option<String>> {
        insert_game_with_sandboxie(connection, comparison_failed, path, title, None)
    }

    fn insert_game_with_sandboxie(
        connection: &mut Connection,
        comparison_failed: &AtomicBool,
        path: &str,
        title: &str,
        sandboxie: Option<&super::launcher_storage::SandboxieConfiguration>,
    ) -> StorageResult<Option<String>> {
        let title = stored_window_title(title);
        if title.trim().is_empty() {
            return Err("Window title is empty".into());
        }
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let duplicate: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM games WHERE executable_path = ?1)",
            [path],
            |row| row.get(0),
        )?;
        check_comparison(comparison_failed)?;
        if duplicate {
            return Ok(None);
        }
        let id = uuid::Uuid::new_v4().to_string();
        transaction.execute(
            "INSERT INTO games (game_id, executable_path, registered_window_title, latest_window_title)
             VALUES (?1, ?2, ?3, ?3)",
            params![id, path, title],
        )?;
        if let Some(settings) = sandboxie {
            super::launcher_storage::insert_sandboxie(&transaction, &id, settings)?;
        }
        check_comparison(comparison_failed)?;
        transaction.commit()?;
        Ok(Some(id))
    }

    pub(super) fn register(
        app: &tauri::AppHandle,
        path: &str,
        title: &str,
        sandboxie: Option<&super::launcher_storage::SandboxieConfiguration>,
    ) -> Result<String, String> {
        if stored_window_title(title).trim().is_empty() {
            return Err("invalid_title".to_owned());
        }
        let path = normalize_path(path).map_err(|error| {
            eprintln!("Invalid executable path: {error}");
            "invalid_path".to_owned()
        })?;
        let result = (|| -> StorageResult<Option<String>> {
            let database = database_path(app)?;
            let (mut connection, comparison_failed) = open_existing_database(&database)?;
            insert_game_with_sandboxie(&mut connection, &comparison_failed, &path, title, sandboxie)
        })();
        match result {
            Ok(Some(id)) => Ok(id),
            Ok(None) => Err("duplicate".to_owned()),
            Err(error) => {
                eprintln!("Failed to register game: {error}");
                Err("database_error".to_owned())
            }
        }
    }

    pub(super) fn read_games(connection: &Connection) -> StorageResult<Vec<Game>> {
        let mut statement = connection.prepare(
            "SELECT g.game_id, g.user_title, e.game_name, g.registered_window_title,
                    g.latest_window_title, g.executable_path, g.registered_at,
                    e.erogamescape_game_id
             FROM games g
             LEFT JOIN game_erogamescape_links l ON l.game_id = g.game_id
             LEFT JOIN erogamescape_games e ON e.erogamescape_game_id = l.erogamescape_game_id
             ORDER BY g.registered_at DESC, g.rowid DESC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, Option<i64>>(7)?,
            ))
        })?;
        let mut games = Vec::new();
        for row in rows {
            let (
                game_id,
                user_title,
                erogamescape_title,
                registered_title,
                latest_title,
                executable_path,
                registered_at,
                linked_id,
            ) = row?;
            let title = super::select_title(&[
                user_title.as_deref(),
                erogamescape_title.as_deref(),
                registered_title.as_deref(),
                latest_title.as_deref(),
            ]);
            games.push(Game {
                game_id,
                title,
                executable_path,
                linked_id,
                registered_at,
            });
        }
        Ok(games)
    }

    pub(super) fn read_games_for_display(
        connection: &mut Connection,
    ) -> StorageResult<Vec<GameListItem>> {
        let transaction = connection.transaction()?;
        let games = read_display_snapshot(&transaction)?;
        transaction.commit()?;
        Ok(games)
    }

    pub(super) fn read_display_snapshot(
        connection: &Connection,
    ) -> StorageResult<Vec<GameListItem>> {
        let games = read_games(connection)?;
        let mut sort_data = std::collections::HashMap::new();
        {
            let mut statement = connection.prepare(
                "SELECT g.game_id, g.last_played_at, e.furigana, e.release_date,
                        COALESCE((SELECT SUM(playtime_seconds) FROM daily_playtimes
                                  WHERE daily_playtimes.game_id = g.game_id), 0),
                        v.aliases
                 FROM games g
                 LEFT JOIN game_erogamescape_links l ON l.game_id = g.game_id
                 LEFT JOIN erogamescape_games e ON e.erogamescape_game_id = l.erogamescape_game_id
                 LEFT JOIN vndb_vn v ON v.id = e.vndb_id",
            )?;
            let rows = statement.query_map([], |row| {
                let aliases_json = row.get::<_, Option<String>>(5)?;
                let vndb_aliases = aliases_json
                    .map(|json| {
                        serde_json::from_str(&json).map_err(|error| {
                            rusqlite::Error::FromSqlConversionFailure(
                                5,
                                rusqlite::types::Type::Text,
                                Box::new(error),
                            )
                        })
                    })
                    .transpose()?
                    .unwrap_or_default();
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)?,
                    vndb_aliases,
                ))
            })?;
            for row in rows {
                let (
                    game_id,
                    last_played_at,
                    furigana,
                    release_date,
                    total_playtime_seconds,
                    vndb_aliases,
                ) = row?;
                sort_data.insert(
                    game_id,
                    (
                        last_played_at,
                        furigana,
                        release_date,
                        u64::try_from(total_playtime_seconds)?,
                        vndb_aliases,
                    ),
                );
            }
        }
        let display_games = games
            .into_iter()
            .map(|game| {
                let (
                    last_played_at,
                    furigana,
                    release_date,
                    total_playtime_seconds,
                    vndb_aliases,
                ) = sort_data
                    .remove(&game.game_id)
                    .ok_or("Missing game sort data")?;
                Ok(GameListItem {
                    game_id: game.game_id,
                    title: game.title,
                    executable_path: game.executable_path,
                    linked_id: game.linked_id,
                    furigana,
                    vndb_aliases,
                    release_date,
                    last_played_at,
                    total_playtime_seconds,
                })
            })
            .collect::<StorageResult<Vec<_>>>()?;
        Ok(display_games)
    }

    pub(super) fn list(app: &tauri::AppHandle) -> StorageResult<Vec<Game>> {
        let path = database_path(app)?;
        if !path.try_exists()? {
            return Ok(Vec::new());
        }
        let (connection, comparison_failed) = open_existing_database(&path)?;
        let games = read_games(&connection)?;
        check_comparison(&comparison_failed)?;
        Ok(games)
    }

    pub(super) fn list_for_display(app: &tauri::AppHandle) -> StorageResult<Vec<GameListItem>> {
        let path = database_path(app)?;
        if !path.try_exists()? {
            return Ok(Vec::new());
        }
        let (mut connection, comparison_failed) = open_existing_database(&path)?;
        let games = read_games_for_display(&mut connection)?;
        check_comparison(&comparison_failed)?;
        Ok(games)
    }

    pub(super) fn same_executable(left: &str, right: &str) -> StorageResult<bool> {
        let failed = AtomicBool::new(false);
        let left = normalize_path(left)?;
        let right = normalize_path(right)?;
        let equal = compare_paths(&left, &right, &failed) == Ordering::Equal;
        check_comparison(&failed)?;
        Ok(equal)
    }

    pub(super) fn update_latest_titles(
        connection: &mut Connection,
        comparison_failed: &AtomicBool,
        games: &[Game],
        windows: &[WindowInfo],
        processes: &[processes::ProcessInfo],
    ) -> StorageResult<(bool, bool)> {
        let paths = windows
            .iter()
            .filter_map(|window| window.exe_path.as_ref().map(|path| (path, &window.title)))
            .map(|(path, title)| Ok((normalize_path(path)?, title)))
            .collect::<StorageResult<Vec<_>>>()?;
        let mut updates = Vec::new();
        let mut incomplete = false;
        for game in games {
            let name = Path::new(&game.executable_path)
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("Registered executable path has no valid file name")?;
            let uncertain = windows.iter().any(|window| {
                if window.exe_path.is_some()
                    || matches!(
                        window.exe_path_error,
                        Some(ExecutablePathError::ProcessUnavailable)
                    )
                {
                    return false;
                }
                match processes
                    .iter()
                    .find(|process| process.id == window.process_id)
                {
                    Some(process) => {
                        compare_paths(name, &process.name, comparison_failed) == Ordering::Equal
                    }
                    None => true,
                }
            });
            if uncertain {
                incomplete = true;
                continue;
            }
            let mut matching = paths.iter().filter(|(path, _)| {
                compare_paths(path, &game.executable_path, comparison_failed) == Ordering::Equal
            });
            if let Some((_, title)) = matching.next() {
                let title = stored_window_title(title);
                if matching.next().is_none() && !title.trim().is_empty() {
                    updates.push((game, title));
                }
            }
        }
        check_comparison(comparison_failed)?;
        if updates.is_empty() {
            return Ok((incomplete, false));
        }
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut updated = false;
        for (game, title) in updates {
            updated |= transaction.execute(
                "UPDATE games SET latest_window_title = ?1
                 WHERE game_id = ?2 AND executable_path = ?3
                 AND (latest_window_title IS NULL OR latest_window_title != ?1)",
                params![title, game.game_id, game.executable_path],
            )? > 0;
        }
        check_comparison(comparison_failed)?;
        let titles_changed = if updated {
            let current: std::collections::HashMap<_, _> = read_games(&transaction)?
                .into_iter()
                .map(|game| (game.game_id, game.title))
                .collect();
            games.iter().any(|game| {
                current
                    .get(&game.game_id)
                    .is_some_and(|title| title != &game.title)
            })
        } else {
            false
        };
        transaction.commit()?;
        Ok((incomplete, titles_changed))
    }

    fn remove_game(
        connection: &mut Connection,
        comparison_failed: &AtomicBool,
        game_id: &str,
    ) -> StorageResult<bool> {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = transaction.execute("DELETE FROM games WHERE game_id = ?1", [game_id])? > 0;
        check_comparison(comparison_failed)?;
        transaction.commit()?;
        Ok(removed)
    }

    pub(super) fn remove(app: &tauri::AppHandle, game_id: &str) -> StorageResult<bool> {
        let path = database_path(app)?;
        if !path.try_exists()? {
            return Ok(false);
        }
        let (mut connection, comparison_failed) = open_existing_database(&path)?;
        remove_game(&mut connection, &comparison_failed, game_id)
    }

    fn find_registered_paths(
        connection: &Connection,
        comparison_failed: &AtomicBool,
        paths: &[String],
    ) -> StorageResult<Vec<String>> {
        let mut statement =
            connection.prepare("SELECT EXISTS(SELECT 1 FROM games WHERE executable_path = ?1)")?;
        let mut registered = Vec::new();
        for path in paths {
            let normalized = normalize_path(path)?;
            let exists: bool = statement.query_row([normalized], |row| row.get(0))?;
            check_comparison(comparison_failed)?;
            if exists {
                registered.push(path.clone());
            }
        }
        Ok(registered)
    }

    pub(super) fn registered_paths(
        app: &tauri::AppHandle,
        paths: &[String],
    ) -> StorageResult<Vec<String>> {
        let path = database_path(app)?;
        if !path.try_exists()? {
            return Ok(Vec::new());
        }
        let (connection, comparison_failed) = open_existing_database(&path)?;
        find_registered_paths(&connection, &comparison_failed, paths)
    }

    #[cfg(test)]
    mod tests {
        use super::super::playtime_storage::write_playtime;
        use super::super::running::{find_running_games, list_running_at};
        use super::*;
        use crate::games::ACTIVITY_BITMAP_BYTES;
        use crate::games::audio_restore_storage::{AudioRestoreJournal, AudioRestoreRecord};
        use crate::windows::executable_path;

        #[test]
        fn startup_initializes_game_database_and_preserves_existing_games() {
            let directory =
                std::env::temp_dir().join(format!("primula-startup-{}", uuid::Uuid::new_v4()));
            let path = directory.join("primula.sqlite3");
            initialize_database_at(&path).unwrap();
            let (mut connection, comparison_failed) = open_existing_database(&path).unwrap();
            let game_id = insert_game(
                &mut connection,
                &comparison_failed,
                r"C:\Games\game.exe",
                "Game",
            )
            .unwrap()
            .unwrap();
            drop(connection);
            initialize_database_at(&path).unwrap();
            let (connection, _) = open_existing_database(&path).unwrap();
            assert_eq!(read_games(&connection).unwrap()[0].game_id, game_id);
            drop(connection);
            std::fs::remove_file(path).unwrap();
            std::fs::remove_dir(directory).unwrap();
        }

        #[test]
        fn startup_reports_invalid_database_without_replacing_it() {
            let path = std::env::temp_dir()
                .join(format!("primula-invalid-{}.sqlite3", uuid::Uuid::new_v4()));
            let original = b"invalid database";
            std::fs::write(&path, original).unwrap();
            assert!(initialize_database_at(&path).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), original);
            std::fs::remove_file(path).unwrap();
        }

        #[test]
        fn launcher_schema_preserves_settings_and_enforces_game_relationships() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let game = insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game")
                .unwrap()
                .unwrap();
            db.execute(
                "INSERT INTO game_sandboxie_settings VALUES (?1, NULL, ?2)",
                params![game, r"C:\Games\game.exe"],
            )
            .unwrap();
            db.execute(
                "INSERT INTO game_launcher_steps VALUES (?1, 0, 'sandboxie')",
                [&game],
            )
            .unwrap();
            assert!(db
                .execute(
                    "INSERT INTO game_launcher_steps VALUES (?1, 1, 'sandboxie')",
                    [&game],
                )
                .is_err());
            assert!(db
                .execute(
                    "INSERT INTO game_launcher_steps VALUES (?1, 1.5, 'other')",
                    [&game],
                )
                .is_err());
            assert!(db
                .execute(
                    "UPDATE game_sandboxie_settings SET virtual_executable_path = '' WHERE game_id = ?1",
                    [&game],
                )
                .is_err());
            db.execute("DELETE FROM game_launcher_steps WHERE game_id = ?1", [&game])
                .unwrap();
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM game_sandboxie_settings", [], |row| row.get::<_, i64>(0))
                    .unwrap(),
                1
            );
            db.execute("DELETE FROM games WHERE game_id = ?1", [&game])
                .unwrap();
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM game_sandboxie_settings", [], |row| row.get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }

        #[test]
        fn sandboxie_registration_saves_game_and_launcher_atomically() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let invalid = super::super::launcher_storage::SandboxieConfiguration {
                box_name: Some(" ".into()),
                virtual_executable_path: r"C:\Games\game.exe".into(),
            };
            assert!(insert_game_with_sandboxie(&mut db, &flag, r"C:\Games\game.exe", "Game", Some(&invalid)).is_err());
            assert!(read_games(&db).unwrap().is_empty());
            let valid = super::super::launcher_storage::SandboxieConfiguration {
                box_name: Some("BoxA".into()),
                virtual_executable_path: r"C:\Games\game.exe".into(),
            };
            let id = insert_game_with_sandboxie(&mut db, &flag, r"C:\Games\game.exe", "Game", Some(&valid)).unwrap().unwrap();
            let saved: (String, String) = db.query_row(
                "SELECT s.box_name, s.virtual_executable_path
                 FROM game_sandboxie_settings s JOIN game_launcher_steps l ON l.game_id = s.game_id
                 WHERE s.game_id = ?1 AND l.launcher_type = 'sandboxie'",
                [&id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).unwrap();
            assert_eq!(saved, ("BoxA".into(), r"C:\Games\game.exe".into()));
        }

        #[test]
        #[ignore = "requires a running sandboxed process and expected values in the environment"]
        fn live_sandboxie_registration_and_running_detection() {
            let pid: u32 = std::env::var("PRIMULA_SANDBOX_TEST_PID").unwrap().parse().unwrap();
            let path = std::env::var("PRIMULA_SANDBOX_TEST_PATH").unwrap();
            let title = std::env::var("PRIMULA_SANDBOX_TEST_TITLE").unwrap();
            let expected_title = std::env::var("PRIMULA_SANDBOX_TEST_STORED_TITLE").unwrap();
            let expected_box = std::env::var("PRIMULA_SANDBOX_TEST_BOX").unwrap();
            let expected_path = std::env::var("PRIMULA_SANDBOX_TEST_VIRTUAL_PATH").unwrap();
            let detected = crate::sandboxie::Sandboxie::connect(None).unwrap()
                .inspect_process(pid, &path).unwrap().expect("process is not sandboxed");
            let config = super::super::launcher_storage::SandboxieConfiguration {
                box_name: Some(detected.box_name),
                virtual_executable_path: detected.virtual_executable_path,
            };
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let game_id = insert_game_with_sandboxie(&mut db, &flag, &path, &title, Some(&config)).unwrap().unwrap();
            let saved: (String, String, String, String) = db.query_row(
                "SELECT g.registered_window_title, s.box_name, s.virtual_executable_path, l.launcher_type
                 FROM games g JOIN game_sandboxie_settings s ON s.game_id = g.game_id
                 JOIN game_launcher_steps l ON l.game_id = g.game_id WHERE g.game_id = ?1",
                [&game_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            ).unwrap();
            assert_eq!(saved.0, expected_title);
            assert_eq!(saved.1, expected_box);
            assert!(super::super::same_executable(&saved.2, &expected_path).unwrap());
            assert_eq!(saved.3, "sandboxie");
            let processes = processes::list_processes().unwrap();
            let running = super::super::running::find_running_games(
                read_games(&db).unwrap(),
                &processes,
                crate::windows::executable_path,
            ).unwrap();
            assert!(running.games.iter().any(|game| game.game_id == game_id));
            db.execute("UPDATE games SET latest_window_title = 'before refresh' WHERE game_id = ?1", [&game_id]).unwrap();
            let windows = crate::windows::enumerate_windows().unwrap();
            update_latest_titles(&mut db, &flag, &running.games, &windows, &processes).unwrap();
            let latest: String = db.query_row(
                "SELECT latest_window_title FROM games WHERE game_id = ?1",
                [&game_id],
                |row| row.get(0),
            ).unwrap();
            assert_eq!(latest, expected_title);
        }

        #[test]
        fn migrates_schema_ten_preserving_games() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let game = insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game")
                .unwrap()
                .unwrap();
            db.execute_batch(
                "DROP TABLE game_sandboxie_settings;
                 DROP TABLE game_launcher_steps;
                 PRAGMA user_version = 10;",
            )
            .unwrap();
            let (db, _) = prepare_connection(db).unwrap();
            assert_eq!(read_games(&db).unwrap()[0].game_id, game);
            assert_eq!(
                db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                    .unwrap(),
                SCHEMA_VERSION
            );
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM game_launcher_steps", [], |row| row.get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }

        #[test]
        fn migrates_schema_eight_preserving_games_and_erogamescape_links() {
            let (db, _) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            db.execute_batch(
                "INSERT INTO games (game_id, executable_path, registered_window_title)
                    VALUES ('game', 'C:\\game.exe', 'Game');
                 INSERT INTO erogamescape_brands (erogamescape_brand_id, brand_name) VALUES (10, 'Brand');
                 INSERT INTO erogamescape_games (erogamescape_game_id, erogamescape_brand_id) VALUES (20, 10);
                 INSERT INTO game_erogamescape_links VALUES ('game', 20);
                 DROP TABLE game_brand_overrides;
                 DROP TABLE local_brands;
                 DROP TABLE vndb_vn;
                 DROP TABLE game_sandboxie_settings;
                 DROP TABLE game_launcher_steps;
                 PRAGMA user_version = 8;",
            ).unwrap();
            let (db, _) = prepare_connection(db).unwrap();
            assert_eq!(
                db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                    .unwrap(),
                SCHEMA_VERSION
            );
            assert_eq!(db.query_row("SELECT erogamescape_game_id FROM game_erogamescape_links WHERE game_id = 'game'", [], |row| row.get::<_, i64>(0)).unwrap(), 20);
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM local_brands", [], |row| row
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }

        #[test]
        fn migrates_schema_nine_preserving_brands_and_links() {
            let (db, _) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            db.execute_batch(
                "INSERT INTO games (game_id, executable_path, registered_window_title)
                    VALUES ('game', 'C:\\game.exe', 'Game');
                 INSERT INTO local_brands (brand_id, name, name_key) VALUES ('brand', 'Local', 'local');
                 INSERT INTO game_brand_overrides (game_id, local_brand_id) VALUES ('game', 'brand');
                 INSERT INTO erogamescape_games (erogamescape_game_id, vndb_id) VALUES (20, 'v17');
                 INSERT INTO game_erogamescape_links VALUES ('game', 20);
                 DROP TABLE vndb_vn;
                 DROP TABLE game_sandboxie_settings;
                 DROP TABLE game_launcher_steps;
                 PRAGMA user_version = 9;",
            ).unwrap();
            let (db, _) = prepare_connection(db).unwrap();
            assert_eq!(
                db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                    .unwrap(),
                SCHEMA_VERSION
            );
            assert_eq!(
                db.query_row(
                    "SELECT local_brand_id FROM game_brand_overrides WHERE game_id = 'game'",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
                "brand"
            );
            assert_eq!(
                db.query_row(
                    "SELECT vndb_id FROM erogamescape_games WHERE erogamescape_game_id = 20",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
                "v17"
            );
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM vndb_vn", [], |row| row
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }

        #[test]
        fn game_database_copy_preserves_settings_without_audio_restore_records() {
            let id = uuid::Uuid::new_v4();
            let game_path = std::env::temp_dir().join(format!("primula-games-{id}.sqlite3"));
            let copy_path = std::env::temp_dir().join(format!("primula-games-copy-{id}.sqlite3"));
            let journal_path = std::env::temp_dir().join(format!("primula-audio-{id}.sqlite3"));
            let copy_journal_path =
                std::env::temp_dir().join(format!("primula-audio-copy-{id}.sqlite3"));
            let (mut game_db, flag) = open_database(&game_path).unwrap();
            insert_game(&mut game_db, &flag, r"C:\Games\game.exe", "Game").unwrap();
            let game_id = read_games(&game_db).unwrap().remove(0).game_id;
            game_db.execute(
                "INSERT INTO game_background_mute_enabled_overrides (game_id, enabled) VALUES (?1, 0)",
                [&game_id],
            ).unwrap();
            game_db.execute(
                "INSERT INTO game_background_mute_delay_overrides (game_id, delay_seconds) VALUES (?1, 7)",
                [&game_id],
            ).unwrap();
            let record = AudioRestoreRecord {
                session_identifier: "session".into(),
                executable_path: r"C:\Games\game.exe".into(),
                game_id: Some(game_id.clone()),
                original_volume: 0.8,
                original_muted: false,
                last_volume: 0.8,
                last_muted: false,
                pending_volume: None,
                pending_muted: None,
                externally_modified: false,
                manual_review: false,
            };
            let mut journal = AudioRestoreJournal::open_at(&journal_path).unwrap();
            game_db.execute_batch("BEGIN IMMEDIATE").unwrap();
            journal.begin_change(&record, 0.4, false).unwrap();
            game_db.execute_batch("ROLLBACK").unwrap();
            let journal_lock = Connection::open(&journal_path).unwrap();
            journal_lock.execute_batch("BEGIN IMMEDIATE").unwrap();
            let (audio_game_db, _) = open_audio_database(&game_path).unwrap();
            assert_eq!(read_games(&audio_game_db).unwrap()[0].game_id, game_id);
            drop(audio_game_db);
            journal_lock.execute_batch("ROLLBACK").unwrap();
            drop(journal_lock);
            drop(journal);
            drop(game_db);

            std::fs::copy(&game_path, &copy_path).unwrap();
            let (copy, _) = open_existing_database(&copy_path).unwrap();
            let settings: (bool, u8) = copy
                .query_row(
                    "SELECT enabled.enabled, delay.delay_seconds
                 FROM game_background_mute_enabled_overrides enabled
                 JOIN game_background_mute_delay_overrides delay ON delay.game_id = enabled.game_id
                 WHERE enabled.game_id = ?1",
                    [&game_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(settings, (false, 7));
            let journal_exists: bool = copy.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'audio_restore_journal')",
                [],
                |row| row.get(0),
            ).unwrap();
            assert!(!journal_exists);
            assert_eq!(read_games(&copy).unwrap()[0].game_id, game_id);
            drop(copy);

            let journal = AudioRestoreJournal::open_at(&journal_path).unwrap();
            assert_eq!(journal.records().unwrap().len(), 1);
            drop(journal);
            let copy_journal = AudioRestoreJournal::open_at(&copy_journal_path).unwrap();
            assert!(copy_journal.records().unwrap().is_empty());
            drop(copy_journal);
            std::fs::remove_file(game_path).unwrap();
            std::fs::remove_file(copy_path).unwrap();
            std::fs::remove_file(journal_path).unwrap();
            std::fs::remove_file(copy_journal_path).unwrap();
        }

        #[test]
        fn audio_configuration_can_be_read_during_another_write() {
            let path = std::env::temp_dir().join(format!(
                "primula-audio-read-lock-{}.sqlite3",
                uuid::Uuid::new_v4()
            ));
            let (writer, _) = open_database(&path).unwrap();
            writer.execute_batch("BEGIN IMMEDIATE").unwrap();
            let result = open_audio_database(&path).and_then(|(connection, _)| {
                connection.query_row("SELECT COUNT(*) FROM games", [], |row| row.get::<_, i64>(0))
                    .map_err(Into::into)
            });
            writer.execute_batch("ROLLBACK").unwrap();
            drop(writer);
            std::fs::remove_file(path).unwrap();
            assert_eq!(result.unwrap(), 0);
        }

        #[test]
        fn audio_database_does_not_wait_for_another_writer() {
            let path = std::env::temp_dir().join(format!(
                "primula-audio-lock-{}.sqlite3",
                uuid::Uuid::new_v4()
            ));
            let (writer, _) = open_database(&path).unwrap();
            let (audio, _) = open_audio_database(&path).unwrap();
            writer.execute_batch("BEGIN IMMEDIATE").unwrap();
            let start = std::time::Instant::now();
            let result = audio.execute(
                "UPDATE game_background_mute_enabled_overrides SET enabled = 1",
                [],
            );
            let elapsed = start.elapsed();
            writer.execute_batch("ROLLBACK").unwrap();
            drop(audio);
            drop(writer);
            std::fs::remove_file(path).unwrap();
            assert!(result.is_err());
            assert!(
                elapsed < Duration::from_secs(1),
                "audio write waited {elapsed:?}"
            );
        }

        #[test]
        fn monitor_detects_registration_and_deletion_without_a_window() {
            let directory =
                std::env::temp_dir().join(format!("primula-monitor-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&directory).unwrap();
            let path = directory.join(DATABASE_NAME);
            let (mut db, flag) = open_database(&path).unwrap();
            let executable = std::env::current_exe().unwrap();
            let executable = normalize_path(executable.to_str().unwrap()).unwrap();

            let (sender, receiver) = std::sync::mpsc::channel();
            let (observed, results) = std::sync::mpsc::channel();
            let monitor_path = path.clone();
            let worker = std::thread::spawn(move || {
                crate::running_games::run_monitor(receiver, Duration::from_secs(60), || {
                    observed
                        .send(list_running_at(&monitor_path).unwrap())
                        .unwrap();
                });
            });

            assert!(
                results
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .games
                    .is_empty()
            );
            insert_game(&mut db, &flag, &executable, "Test game").unwrap();
            sender
                .send(crate::running_games::MonitorCommand::Refresh)
                .unwrap();
            let running = results.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(running.games.len(), 1);
            assert_eq!(running.games[0].executable_path, executable);
            remove_game(&mut db, &flag, &running.games[0].game_id).unwrap();
            sender
                .send(crate::running_games::MonitorCommand::Refresh)
                .unwrap();
            assert!(
                results
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .games
                    .is_empty()
            );

            drop(sender);
            worker.join().unwrap();
            drop(db);
            std::fs::remove_file(path).unwrap();
            std::fs::remove_dir(directory).unwrap();
        }

        fn window(title: &str, path: Option<&str>) -> WindowInfo {
            WindowInfo {
                title: title.to_owned(),
                exe_name: None,
                exe_path: path.map(str::to_owned),
                exe_path_error: None,
                last_active: None,
                process_id: 1,
                window_id: 0,
            }
        }

        #[test]
        fn saves_window_titles_without_paired_sandboxie_markers() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let path = r"C:\Games\game.exe";
            insert_game(&mut db, &flag, path, "[#] タイトル・サブタイトル [#]")
                .unwrap();
            let titles = || {
                db.query_row(
                    "SELECT registered_window_title, latest_window_title FROM games",
                    [],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .unwrap()
            };
            assert_eq!(
                titles(),
                ("タイトル・サブタイトル".into(), "タイトル・サブタイトル".into())
            );
            let games = read_games(&db).unwrap();
            update_latest_titles(
                &mut db,
                &flag,
                &games,
                &[window("[#] Chapter [#] One [#]", Some(path))],
                &[],
            )
            .unwrap();
            let latest: String = db
                .query_row("SELECT latest_window_title FROM games", [], |row| row.get(0))
                .unwrap();
            assert_eq!(latest, "Chapter [#] One");
            let games = read_games(&db).unwrap();
            update_latest_titles(
                &mut db,
                &flag,
                &games,
                &[window("[#]  [#]", Some(path))],
                &[],
            )
            .unwrap();
            assert_eq!(
                db.query_row("SELECT latest_window_title FROM games", [], |row| row.get::<_, String>(0))
                    .unwrap(),
                "Chapter [#] One"
            );
            assert!(insert_game(&mut db, &flag, r"C:\Games\empty.exe", "[#] [#]").is_err());
        }

        #[test]
        fn leaves_unpaired_and_unmarked_window_titles_unchanged() {
            assert_eq!(stored_window_title("  Normal title  "), "  Normal title  ");
            assert_eq!(stored_window_title("[#] Only prefix"), "[#] Only prefix");
            assert_eq!(stored_window_title("Only suffix [#]"), "Only suffix [#]");
            assert_eq!(stored_window_title("Game [#] title"), "Game [#] title");
        }

        #[test]
        fn updates_latest_title_only_for_a_single_running_window() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\Å\game.exe", "Original").unwrap();
            insert_game(&mut db, &flag, r"C:\Games\other.exe", "Other").unwrap();
            let processes = [
                processes::ProcessInfo {
                    id: 1,
                    name: "game.exe".into(),
                },
                processes::ProcessInfo {
                    id: 2,
                    name: "unrelated.exe".into(),
                },
            ];
            let running = find_running_games(read_games(&db).unwrap(), &processes, |_| {
                Ok(r"c:/games/å/game.exe".into())
            })
            .unwrap();
            let titles = |db: &Connection, path: &str| {
                db.query_row(
                    "SELECT registered_window_title, latest_window_title FROM games
                     WHERE executable_path = ?1",
                    [path],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .unwrap()
            };
            let path = r"C:\Games\Å\game.exe";
            update_latest_titles(
                &mut db,
                &flag,
                &running.games,
                &[
                    window("Latest", Some(r"c:/games/å/other/../GAME.exe")),
                    window("Not running", Some(r"C:\Games\other.exe")),
                    WindowInfo {
                        process_id: 2,
                        ..window("Unknown", None)
                    },
                ],
                &processes,
            )
            .unwrap();
            assert_eq!(titles(&db, path), ("Original".into(), "Latest".into()));
            assert_eq!(
                titles(&db, r"C:\Games\other.exe"),
                ("Other".into(), "Other".into())
            );
            for windows in [
                vec![],
                vec![window("  ", Some(path))],
                vec![window("One", Some(path)), window("Two", Some(path))],
                vec![window("One", Some(path)), window("  ", Some(path))],
            ] {
                update_latest_titles(&mut db, &flag, &running.games, &windows, &processes).unwrap();
                assert_eq!(titles(&db, path).1, "Latest");
            }
            assert_eq!(
                read_games(&db).unwrap()[1].title.as_deref(),
                Some("Original")
            );
        }

        #[test]
        fn invalid_window_path_does_not_save_partial_title_updates() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Original").unwrap();
            let games = read_games(&db).unwrap();
            let result = update_latest_titles(
                &mut db,
                &flag,
                &games,
                &[
                    window("Latest", Some(r"C:\Games\game.exe")),
                    window("Invalid", Some("relative.exe")),
                ],
                &[],
            );
            assert!(result.is_err());
            let latest: String = db
                .query_row("SELECT latest_window_title FROM games", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(latest, "Original");
        }

        #[test]
        fn latest_window_changes_report_only_effective_title_changes() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let id = insert_game(&mut db, &flag, r"C:\Games\game.exe", "Registered")
                .unwrap()
                .unwrap();
            let windows = [window("Latest", Some(r"C:\Games\game.exe"))];
            let games = read_games(&db).unwrap();
            assert!(
                !update_latest_titles(&mut db, &flag, &games, &windows, &[])
                    .unwrap()
                    .1
            );
            db.execute("UPDATE games SET registered_window_title = '　', latest_window_title = NULL WHERE game_id = ?1", [&id]).unwrap();
            let games = read_games(&db).unwrap();
            assert_eq!(games[0].title, None);
            assert!(
                update_latest_titles(&mut db, &flag, &games, &windows, &[])
                    .unwrap()
                    .1
            );
            assert_eq!(read_games(&db).unwrap()[0].title.as_deref(), Some("Latest"));
        }

        #[test]
        fn inaccessible_possible_window_preserves_only_the_affected_title() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Original").unwrap();
            insert_game(&mut db, &flag, r"C:\Games\other.exe", "Other").unwrap();
            let games = read_games(&db).unwrap();
            let processes = [
                processes::ProcessInfo {
                    id: 1,
                    name: "game.exe".into(),
                },
                processes::ProcessInfo {
                    id: 2,
                    name: "other.exe".into(),
                },
                processes::ProcessInfo {
                    id: 3,
                    name: "GAME.exe".into(),
                },
            ];
            let mut windows = [
                window("Latest", Some(r"C:\Games\game.exe")),
                window("Other latest", Some(r"C:\Games\other.exe")),
                WindowInfo {
                    process_id: 3,
                    exe_path_error: Some(ExecutablePathError::AccessDenied),
                    ..window("Unknown", None)
                },
            ];
            assert!(
                update_latest_titles(&mut db, &flag, &games, &windows, &processes)
                    .unwrap()
                    .0
            );
            let latest = |db: &Connection, path: &str| {
                db.query_row(
                    "SELECT latest_window_title FROM games WHERE executable_path = ?1",
                    [path],
                    |row| row.get::<_, String>(0),
                )
                .unwrap()
            };
            assert_eq!(latest(&db, r"C:\Games\game.exe"), "Original");
            assert_eq!(latest(&db, r"C:\Games\other.exe"), "Other latest");
            windows[2].exe_path_error = Some(ExecutablePathError::ProcessUnavailable);
            assert!(
                !update_latest_titles(&mut db, &flag, &games, &windows, &processes)
                    .unwrap()
                    .0
            );
            assert_eq!(latest(&db, r"C:\Games\game.exe"), "Latest");
        }

        #[test]
        fn running_games_use_full_normalized_paths_and_report_inaccessible_candidates() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\Å\game.exe", "Game").unwrap();
            insert_game(&mut db, &flag, r"C:\Other\game.exe", "Other").unwrap();
            let games = read_games(&db).unwrap();
            let processes = [
                processes::ProcessInfo {
                    id: 1,
                    name: "GAME.exe".into(),
                },
                processes::ProcessInfo {
                    id: 2,
                    name: "game.exe".into(),
                },
                processes::ProcessInfo {
                    id: 3,
                    name: "unrelated.exe".into(),
                },
                processes::ProcessInfo {
                    id: 4,
                    name: "game.exe".into(),
                },
            ];
            let result = find_running_games(games, &processes, |id| match id {
                1 => Ok(r"c:/games/å/other/../GAME.exe".into()),
                2 => Ok(r"C:\Unregistered\game.exe".into()),
                4 => Err(ExecutablePathError::AccessDenied),
                _ => panic!("Unrelated processes should not be opened"),
            })
            .unwrap();
            assert_eq!(result.games.len(), 1);
            assert_eq!(result.games[0].title.as_deref(), Some("Game"));
            assert!(result.incomplete);
        }

        #[test]
        fn running_game_paths_distinguish_sandbox_installs_but_share_host_installs() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let host = insert_game(&mut db, &flag, r"C:\Games\host.exe", "Host")
                .unwrap()
                .unwrap();
            let box_a = insert_game(
                &mut db,
                &flag,
                r"C:\Sandbox\User\BoxA\drive\C\Games\game.exe",
                "Box A",
            )
            .unwrap()
            .unwrap();
            let box_b = insert_game(
                &mut db,
                &flag,
                r"C:\Sandbox\User\BoxB\drive\C\Games\game.exe",
                "Box B",
            )
            .unwrap()
            .unwrap();
            let processes = [
                processes::ProcessInfo { id: 1, name: "host.exe".into() },
                processes::ProcessInfo { id: 2, name: "game.exe".into() },
            ];
            let result = find_running_games(read_games(&db).unwrap(), &processes, |id| {
                match id {
                    1 => Ok(r"C:\Games\host.exe".into()),
                    2 => Ok(r"C:\Sandbox\User\BoxA\drive\C\Games\game.exe".into()),
                    _ => unreachable!(),
                }
            })
            .unwrap();
            let running: Vec<_> = result.games.iter().map(|game| &game.game_id).collect();
            assert!(running.contains(&&host));
            assert!(running.contains(&&box_a));
            assert!(!running.contains(&&box_b));
            assert!(!result.incomplete);
        }

        #[test]
        fn exited_processes_do_not_make_results_incomplete() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game").unwrap();
            let processes = [processes::ProcessInfo {
                id: 1,
                name: "game.exe".into(),
            }];
            let result = find_running_games(read_games(&db).unwrap(), &processes, |_| {
                Err(ExecutablePathError::ProcessUnavailable)
            })
            .unwrap();
            assert!(result.games.is_empty());
            assert!(!result.incomplete);
        }

        #[test]
        fn confirmed_game_is_not_incomplete_or_duplicated() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game").unwrap();
            let processes = [
                processes::ProcessInfo {
                    id: 1,
                    name: "game.exe".into(),
                },
                processes::ProcessInfo {
                    id: 2,
                    name: "game.exe".into(),
                },
                processes::ProcessInfo {
                    id: 3,
                    name: "game.exe".into(),
                },
            ];
            let result = find_running_games(read_games(&db).unwrap(), &processes, |id| match id {
                1 => Err(ExecutablePathError::AccessDenied),
                2 => Ok(r"C:\Games\game.exe".into()),
                _ => panic!("Confirmed games should not be checked again"),
            })
            .unwrap();
            assert_eq!(result.games.len(), 1);
            assert!(!result.incomplete);
        }

        #[test]
        fn finds_current_process_without_requiring_a_window() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let executable =
                normalize_path(std::env::current_exe().unwrap().to_str().unwrap()).unwrap();
            insert_game(&mut db, &flag, &executable, "Current process").unwrap();
            let result = find_running_games(
                read_games(&db).unwrap(),
                &processes::list_processes().unwrap(),
                executable_path,
            )
            .unwrap();
            assert_eq!(result.games.len(), 1);
            assert_eq!(result.games[0].title.as_deref(), Some("Current process"));
        }

        #[test]
        fn registration_records_utc_timestamp() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let before: String = db
                .query_row("SELECT CURRENT_TIMESTAMP", [], |row| row.get(0))
                .unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game").unwrap();
            let after: String = db
                .query_row("SELECT CURRENT_TIMESTAMP", [], |row| row.get(0))
                .unwrap();
            let registered_at: String = db
                .query_row("SELECT registered_at FROM games", [], |row| row.get(0))
                .unwrap();
            assert!(before <= registered_at && registered_at <= after);
            let titles: (String, String) = db
                .query_row(
                    "SELECT registered_window_title, latest_window_title FROM games",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(titles, ("Game".into(), "Game".into()));
        }

        #[test]
        fn rejects_older_schema() {
            for version in [1, 2, 3, 4] {
                let db = Connection::open_in_memory().unwrap();
                db.pragma_update(None, "user_version", version).unwrap();
                let error = prepare_connection(db).unwrap_err();
                assert!(error.to_string().contains(&format!(
                    "Unsupported game database schema version: {version}"
                )));
            }
        }

        #[test]
        fn migrates_schema_five_without_losing_game_data() {
            let db = Connection::open_in_memory().unwrap();
            db.execute_batch(
                "CREATE TABLE games (game_id TEXT PRIMARY KEY NOT NULL);
                 CREATE TABLE daily_playtimes (game_id TEXT, playtime_seconds INTEGER);
                 INSERT INTO games VALUES ('game');
                 INSERT INTO daily_playtimes VALUES ('game', 123);
                 PRAGMA user_version = 5;",
            )
            .unwrap();

            let (db, _) = prepare_connection(db).unwrap();
            let version: i64 = db
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            let game_id: String = db
                .query_row("SELECT game_id FROM games", [], |row| row.get(0))
                .unwrap();
            let playtime_seconds: i64 = db
                .query_row("SELECT playtime_seconds FROM daily_playtimes", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(version, SCHEMA_VERSION);
            assert_eq!(game_id, "game");
            assert_eq!(playtime_seconds, 123);
            assert_eq!(
                db.query_row(
                    "SELECT COUNT(*) FROM sqlite_master
                     WHERE type = 'table'
                       AND name IN (
                         'game_background_mute_enabled_overrides',
                         'game_background_mute_delay_overrides'
                       )",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap(),
                2
            );
        }

        #[test]
        fn migrates_schema_six_without_losing_game_data() {
            let db = Connection::open_in_memory().unwrap();
            db.execute_batch(
                "CREATE TABLE games (game_id TEXT PRIMARY KEY NOT NULL);
                 CREATE TABLE daily_playtimes (game_id TEXT, playtime_seconds INTEGER);
                 INSERT INTO games VALUES ('game');
                 INSERT INTO daily_playtimes VALUES ('game', 123);
                 PRAGMA user_version = 6;",
            )
            .unwrap();
            let (db, _) = prepare_connection(db).unwrap();
            assert_eq!(
                db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                    .unwrap(),
                SCHEMA_VERSION
            );
            assert_eq!(
                db.query_row(
                    "SELECT playtime_seconds FROM daily_playtimes WHERE game_id = 'game'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
                123
            );
            assert_eq!(
                db.query_row(
                    "SELECT COUNT(*) FROM games WHERE game_id = 'game'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
                1
            );
            assert_eq!(
                db.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'
                     AND name IN ('erogamescape_games', 'erogamescape_brands', 'game_erogamescape_links')",
                    [], |row| row.get::<_, i64>(0)
                ).unwrap(),
                3
            );
        }

        #[test]
        fn migrates_schema_seven_and_preserves_games_history_and_links() {
            let db = Connection::open_in_memory().unwrap();
            db.execute_batch(
                "CREATE TABLE games (game_id TEXT PRIMARY KEY NOT NULL);
                 CREATE TABLE daily_playtimes (game_id TEXT, playtime_seconds INTEGER);
                 CREATE TABLE erogamescape_brands (erogamescape_brand_id INTEGER PRIMARY KEY, brand_name TEXT);
                 CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER PRIMARY KEY, game_name TEXT);
                 CREATE TABLE game_erogamescape_links (game_id TEXT, erogamescape_game_id INTEGER);
                 INSERT INTO games VALUES ('game');
                 INSERT INTO daily_playtimes VALUES ('game', 123);
                 INSERT INTO erogamescape_brands VALUES (2, 'Brand');
                 INSERT INTO erogamescape_games VALUES (5, 'Title');
                 INSERT INTO game_erogamescape_links VALUES ('game', 5);
                 PRAGMA user_version = 7;",
            )
            .unwrap();

            let (db, _) = prepare_connection(db).unwrap();
            assert_eq!(
                db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                    .unwrap(),
                SCHEMA_VERSION
            );
            let data: (String, i64, String, String, Option<String>, Option<bool>) = db
                .query_row(
                    "SELECT g.game_id, p.playtime_seconds, e.game_name, b.brand_name, e.model, e.erogame
                     FROM games g JOIN daily_playtimes p ON p.game_id = g.game_id
                     JOIN game_erogamescape_links l ON l.game_id = g.game_id
                     JOIN erogamescape_games e ON e.erogamescape_game_id = l.erogamescape_game_id
                     JOIN erogamescape_brands b ON b.erogamescape_brand_id = 2",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
                )
                .unwrap();
            assert_eq!(
                data,
                (
                    "game".into(),
                    123,
                    "Title".into(),
                    "Brand".into(),
                    None,
                    None
                )
            );
        }

        #[test]
        fn failed_schema_seven_migration_rolls_back() {
            let path =
                std::env::temp_dir().join(format!("primula-test-{}.sqlite3", uuid::Uuid::new_v4()));
            let db = Connection::open(&path).unwrap();
            db.execute_batch(
                "CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER PRIMARY KEY, erogame INTEGER);
                 INSERT INTO erogamescape_games VALUES (5, 1);
                 PRAGMA user_version = 7;",
            )
            .unwrap();
            assert!(prepare_connection(db).is_err());

            let db = Connection::open(&path).unwrap();
            assert_eq!(
                db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                    .unwrap(),
                7
            );
            assert_eq!(
                db.query_row(
                    "SELECT erogame FROM erogamescape_games WHERE erogamescape_game_id = 5",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
                1
            );
            assert!(db.prepare("SELECT model FROM erogamescape_games").is_err());
            drop(db);
            std::fs::remove_file(path).unwrap();
        }

        #[test]
        fn opening_missing_database_for_playtime_does_not_create_it() {
            let path =
                std::env::temp_dir().join(format!("primula-test-{}.sqlite3", uuid::Uuid::new_v4()));
            assert!(open_existing_database(&path).is_err());
            assert!(!path.exists());
        }

        #[test]
        fn read_only_connection_does_not_wait_for_an_uncommitted_writer() {
            let path =
                std::env::temp_dir().join(format!("primula-test-{}.sqlite3", uuid::Uuid::new_v4()));
            let (mut writer, flag) = open_database(&path).unwrap();
            insert_game(&mut writer, &flag, r"C:\Games\game.exe", "Game").unwrap();
            writer.execute_batch("BEGIN IMMEDIATE").unwrap();

            let reader = open_existing_database_read_only(&path).unwrap();
            assert_eq!(read_games(&reader).unwrap().len(), 1);
            assert!(reader.is_readonly("main").unwrap());

            drop(reader);
            writer.execute_batch("ROLLBACK").unwrap();
            drop(writer);
            std::fs::remove_file(path).unwrap();
        }

        #[test]
        fn read_only_connection_migrates_an_older_schema() {
            let path =
                std::env::temp_dir().join(format!("primula-test-{}.sqlite3", uuid::Uuid::new_v4()));
            let db = Connection::open(&path).unwrap();
            db.execute_batch(
                "CREATE TABLE games (game_id TEXT PRIMARY KEY NOT NULL);
                 CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER PRIMARY KEY);
                 INSERT INTO erogamescape_games VALUES (5);
                 PRAGMA user_version = 7;",
            )
            .unwrap();
            drop(db);

            let reader = open_existing_database_read_only(&path).unwrap();
            assert_eq!(
                reader
                    .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                    .unwrap(),
                SCHEMA_VERSION
            );
            assert!(reader.is_readonly("main").unwrap());
            let metadata: (Option<String>, Option<bool>) = reader
                .query_row(
                    "SELECT model, erogame FROM erogamescape_games WHERE erogamescape_game_id = 5",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(metadata, (None, None));
            drop(reader);
            std::fs::remove_file(path).unwrap();
        }

        #[test]
        fn daily_playtimes_enforce_game_and_date_and_follow_game_deletion() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\one.exe", "One").unwrap();
            insert_game(&mut db, &flag, r"C:\Games\two.exe", "Two").unwrap();
            let games = read_games(&db).unwrap();
            let first = games
                .iter()
                .find(|game| game.title.as_deref() == Some("One"))
                .unwrap();
            let second = games
                .iter()
                .find(|game| game.title.as_deref() == Some("Two"))
                .unwrap();

            db.execute(
                "INSERT INTO game_playtime_mode_overrides (game_id, mode)
                 VALUES (?1, 'active')",
                [&first.game_id],
            )
            .unwrap();
            for (game_id, date, seconds) in [
                (&first.game_id, "2026-11-20", 30),
                (&first.game_id, "2026-11-21", 90),
                (&second.game_id, "2026-11-21", 60),
            ] {
                db.execute(
                    "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds, activity_minutes)
                     VALUES (?1, ?2, ?3, zeroblob(180))",
                    params![game_id, date, seconds],
                )
                .unwrap();
            }
            assert!(
                db.execute(
                    "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds, activity_minutes)
                     VALUES (?1, '2026-11-21', 1, zeroblob(180))",
                    [&first.game_id],
                )
                .is_err()
            );
            assert!(
                db.execute(
                    "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds, activity_minutes)
                     VALUES ('missing', '2026-11-21', 1, zeroblob(180))",
                    [],
                )
                .is_err()
            );
            assert!(
                db.execute(
                    "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds, activity_minutes)
                     VALUES (?1, '2026-11-22', -1, zeroblob(180))",
                    [&first.game_id],
                )
                .is_err()
            );
            for activity in [
                "zeroblob(179)",
                "zeroblob(181)",
                "printf('%0180d', 0)",
                "NULL",
            ] {
                assert!(
                    db.execute(
                        &format!(
                            "INSERT INTO daily_playtimes (game_id, local_date, activity_minutes)
                             VALUES (?1, '2026-11-22', {activity})"
                        ),
                        [&first.game_id],
                    )
                    .is_err()
                );
            }

            assert!(remove_game(&mut db, &flag, &first.game_id).unwrap());
            let remaining: (String, i64) = db
                .query_row(
                    "SELECT game_id, playtime_seconds FROM daily_playtimes",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(remaining, (second.game_id.clone(), 60));
            let override_count: i64 = db
                .query_row(
                    "SELECT COUNT(*) FROM game_playtime_mode_overrides WHERE game_id = ?1",
                    [&first.game_id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(override_count, 0);
        }

        #[test]
        fn playtime_writes_are_atomic_and_increment_daily_totals() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game").unwrap();
            let id = read_games(&db).unwrap().remove(0).game_id;
            let update = |date: &str, seconds, minute: usize| {
                let mut activity_minutes = [0; 180];
                activity_minutes[minute / 8] |= 1 << (minute % 8);
                PlaytimeUpdate {
                    game_id: id.clone(),
                    local_date: date.to_owned(),
                    seconds,
                    activity_minutes,
                }
            };
            let last = [LastPlayedUpdate {
                game_id: id.clone(),
                timestamp: "2026-01-02 03:04:05".to_owned(),
            }];
            assert!(
                write_playtime(
                    &mut db,
                    &[update("2026-01-01", 10, 0), update("2026-01-02", -1, 1)],
                    &last,
                )
                .is_err()
            );
            let count: i64 = db
                .query_row("SELECT COUNT(*) FROM daily_playtimes", [], |row| row.get(0))
                .unwrap();
            assert_eq!(count, 0);
            let last_played: Option<String> = db
                .query_row("SELECT last_played_at FROM games", [], |row| row.get(0))
                .unwrap();
            assert_eq!(last_played, None);

            write_playtime(&mut db, &[update("2026-01-01", 10, 0)], &last).unwrap();
            assert!(
                write_playtime(
                    &mut db,
                    &[update("2026-01-01", 5, 1), update("2026-01-02", -1, 2)],
                    &[],
                )
                .is_err()
            );
            write_playtime(&mut db, &[update("2026-01-01", 5, 1439)], &[]).unwrap();
            let (seconds, activity): (i64, Vec<u8>) = db
                .query_row(
                    "SELECT playtime_seconds, activity_minutes FROM daily_playtimes",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(seconds, 15);
            assert_eq!(activity[0], 1);
            assert_eq!(activity[179], 128);
            assert!(activity[1..179].iter().all(|byte| *byte == 0));
            let stored: String = db
                .query_row("SELECT last_played_at FROM games", [], |row| row.get(0))
                .unwrap();
            assert_eq!(stored, "2026-01-02 03:04:05");
        }

        #[test]
        fn game_list_includes_executable_path_for_details() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game").unwrap();

            let game = read_games_for_display(&mut db).unwrap().remove(0);
            let json = serde_json::to_value(game).unwrap();
            assert_eq!(json["title"], "Game");
            assert_eq!(json["executablePath"], r"C:\Games\game.exe");
        }

        #[test]
        fn shared_snapshot_includes_linked_metadata_brands_totals_and_latest_history() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let id = insert_game(&mut db, &flag, r"C:\Games\one.exe", "Window title")
                .unwrap()
                .unwrap();
            let empty = insert_game(&mut db, &flag, r"C:\Games\empty.exe", "Empty")
                .unwrap()
                .unwrap();
            db.execute_batch(
                "INSERT INTO erogamescape_brands (erogamescape_brand_id, brand_name) VALUES (10, 'Brand');
                 INSERT INTO erogamescape_games (erogamescape_game_id, game_name, erogamescape_brand_id, vndb_id)
                 VALUES (123, 'Linked title', 10, 'v17');
                 INSERT INTO vndb_vn (id, title, alttitle, aliases)
                 VALUES ('v17', 'VN title', NULL, '[\"VN alias\", \"Another alias\"]');",
            ).unwrap();
            db.execute(
                "INSERT INTO game_erogamescape_links VALUES (?1, 123)",
                [&id],
            )
            .unwrap();
            for (date, seconds) in [("2026-01-30", 20), ("2026-02-01", 30)] {
                db.execute(
                    "INSERT INTO daily_playtimes VALUES (?1, ?2, ?3, ?4)",
                    params![id, date, seconds, vec![0u8; ACTIVITY_BITMAP_BYTES]],
                )
                .unwrap();
            }
            let snapshot = super::super::game_data::read_snapshot(
                &mut db,
                chrono::NaiveDate::from_ymd_opt(2026, 1, 31).unwrap(),
            )
            .unwrap();
            let json = serde_json::to_value(snapshot).unwrap();
            let game = json["games"]
                .as_array()
                .unwrap()
                .iter()
                .find(|game| game["gameId"] == id)
                .unwrap();
            assert_eq!(game["title"], "Linked title");
            assert_eq!(game["linkedId"], 123);
            assert_eq!(
                game["vndbAliases"],
                serde_json::json!(["VN alias", "Another alias"])
            );
            assert_eq!(game["totalPlaytimeSeconds"], 50);
            let brand = json["brands"]["games"]
                .as_array()
                .unwrap()
                .iter()
                .find(|game| game["gameId"] == id)
                .unwrap();
            assert_eq!(
                brand["effective"],
                serde_json::json!({"kind": "erogamescape", "id": "10"})
            );
            let history = json["latestHistory"].as_array().unwrap();
            assert_eq!(history.len(), 2);
            assert_eq!(
                history.iter().find(|game| game["gameId"] == id).unwrap()["record"],
                serde_json::json!({"date": "2026-01-30", "playtimeSeconds": 20,
                    "activityMinutes": vec![0u8; ACTIVITY_BITMAP_BYTES]})
            );
            assert!(
                history.iter().find(|game| game["gameId"] == empty).unwrap()["record"].is_null()
            );
        }

        #[test]
        fn game_and_list_include_linked_erogamescape_id() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let game_id = insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game")
                .unwrap()
                .unwrap();
            assert_eq!(
                serde_json::to_value(&read_games(&db).unwrap()[0]).unwrap()["linkedId"],
                serde_json::Value::Null
            );
            assert_eq!(
                serde_json::to_value(&read_games_for_display(&mut db).unwrap()[0]).unwrap()["linkedId"],
                serde_json::Value::Null
            );

            db.execute(
                "INSERT INTO erogamescape_games (erogamescape_game_id) VALUES (123)",
                [],
            )
            .unwrap();
            db.execute(
                "INSERT INTO game_erogamescape_links (game_id, erogamescape_game_id) VALUES (?1, 123)",
                [&game_id],
            )
            .unwrap();
            assert_eq!(
                serde_json::to_value(&read_games(&db).unwrap()[0]).unwrap()["linkedId"],
                123
            );
            assert_eq!(
                serde_json::to_value(&read_games_for_display(&mut db).unwrap()[0]).unwrap()["linkedId"],
                123
            );
        }

        #[test]
        fn saves_last_played_without_creating_playtime_history() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let id = insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game")
                .unwrap()
                .unwrap();
            write_playtime(
                &mut db,
                &[],
                &[LastPlayedUpdate {
                    game_id: id,
                    timestamp: "2026-01-02 03:04:05".to_owned(),
                }],
            )
            .unwrap();
            let game = read_games_for_display(&mut db).unwrap().remove(0);
            assert_eq!(game.last_played_at.as_deref(), Some("2026-01-02 03:04:05"));
            assert_eq!(game.total_playtime_seconds, 0);
            let count: i64 = db
                .query_row("SELECT COUNT(*) FROM daily_playtimes", [], |row| row.get(0))
                .unwrap();
            assert_eq!(count, 0);
        }

        #[test]
        fn activity_survives_reopening_and_merges_later_updates() {
            let path =
                std::env::temp_dir().join(format!("primula-test-{}.sqlite3", uuid::Uuid::new_v4()));
            let (mut db, flag) = open_database(&path).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game").unwrap();
            let id = read_games(&db).unwrap().remove(0).game_id;
            let mut first = [0; 180];
            first[0] = 0b0000_0001;
            write_playtime(
                &mut db,
                &[PlaytimeUpdate {
                    game_id: id.clone(),
                    local_date: "2026-01-01".into(),
                    seconds: 5,
                    activity_minutes: first,
                }],
                &[],
            )
            .unwrap();
            drop(db);

            let (mut db, _) = open_existing_database(&path).unwrap();
            let mut second = [0; 180];
            second[0] = 0b0000_0010;
            write_playtime(
                &mut db,
                &[PlaytimeUpdate {
                    game_id: id,
                    local_date: "2026-01-01".into(),
                    seconds: 10,
                    activity_minutes: second,
                }],
                &[],
            )
            .unwrap();
            drop(db);

            let (db, _) = open_existing_database(&path).unwrap();
            let (seconds, activity): (i64, Vec<u8>) = db
                .query_row(
                    "SELECT playtime_seconds, activity_minutes FROM daily_playtimes",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(seconds, 15);
            assert_eq!(activity[0], 0b0000_0011);
            drop(db);
            std::fs::remove_file(path).unwrap();
        }

        #[test]
        fn playtime_mode_override_is_absent_by_default_and_rejects_invalid_values() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game").unwrap();
            let (override_count, last_played_at): (i64, Option<String>) = db
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM game_playtime_mode_overrides), last_played_at
                     FROM games",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(override_count, 0);
            assert_eq!(last_played_at, None);
            assert!(
                db.execute(
                    "INSERT INTO game_playtime_mode_overrides (game_id, mode)
                     SELECT game_id, 'invalid' FROM games",
                    [],
                )
                .is_err()
            );
            for mode in ["running", "active"] {
                db.execute(
                    "INSERT INTO game_playtime_mode_overrides (game_id, mode)
                     SELECT game_id, ?1 FROM games",
                    [mode],
                )
                .unwrap();
                db.execute("DELETE FROM game_playtime_mode_overrides", [])
                    .unwrap();
            }
        }

        #[test]
        fn serializes_game_identifier_as_game_id() {
            let game = Game {
                game_id: "game-id".to_owned(),
                title: Some("Game".to_owned()),
                executable_path: r"C:\Games\game.exe".to_owned(),
                linked_id: None,
                registered_at: "2026-01-01 00:00:00".to_owned(),
            };
            let value = serde_json::to_value(game).unwrap();
            assert_eq!(value["gameId"], "game-id");
            assert!(value.get("id").is_none());
        }

        #[test]
        fn lists_registered_games_with_title_priority() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            assert!(read_games(&db).unwrap().is_empty());
            insert_game(&mut db, &flag, r"C:\Games\one.exe", "Original").unwrap();
            insert_game(&mut db, &flag, r"C:\Games\two.exe", "Second").unwrap();
            db.execute(
                "UPDATE games SET user_title = 'Preferred', latest_window_title = 'Latest'
                 WHERE executable_path = ?1",
                [r"C:\Games\one.exe"],
            )
            .unwrap();
            let games = read_games(&db).unwrap();
            assert_eq!(games.len(), 2);
            assert_eq!(games[0].title.as_deref(), Some("Second"));
            assert_eq!(games[1].title.as_deref(), Some("Preferred"));
            assert_eq!(games[1].executable_path, r"C:\Games\one.exe");
            assert!(!games[1].game_id.is_empty());
            assert!(!games[1].registered_at.is_empty());
            db.execute(
                "UPDATE games SET user_title = '  ' WHERE executable_path = ?1",
                [r"C:\Games\one.exe"],
            )
            .unwrap();
            assert_eq!(
                read_games(&db).unwrap()[1].title.as_deref(),
                Some("Original")
            );
        }

        #[test]
        fn linked_titles_are_trimmed_and_missing_titles_do_not_block_other_games() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let game_id = insert_game(&mut db, &flag, r"C:\Games\one.exe", " Registered ")
                .unwrap()
                .unwrap();
            let other_id = insert_game(&mut db, &flag, r"C:\Games\two.exe", "タイトル不明")
                .unwrap()
                .unwrap();
            db.execute("INSERT INTO erogamescape_games (erogamescape_game_id, game_name) VALUES (1, '　Linked　')", []).unwrap();
            db.execute(
                "INSERT INTO game_erogamescape_links VALUES (?1, 1)",
                [&game_id],
            )
            .unwrap();
            let title = |db: &Connection| {
                read_games(db)
                    .unwrap()
                    .into_iter()
                    .find(|game| game.game_id == game_id)
                    .unwrap()
                    .title
            };
            assert_eq!(title(&db).as_deref(), Some("Linked"));
            db.execute(
                "UPDATE games SET user_title = '  User  ' WHERE game_id = ?1",
                [&game_id],
            )
            .unwrap();
            assert_eq!(title(&db).as_deref(), Some("User"));
            db.execute("UPDATE games SET user_title = '　', registered_window_title = '　', latest_window_title = ' Latest ' WHERE game_id = ?1", [&game_id]).unwrap();
            db.execute(
                "UPDATE erogamescape_games SET game_name = '　' WHERE erogamescape_game_id = 1",
                [],
            )
            .unwrap();
            assert_eq!(title(&db).as_deref(), Some("Latest"));
            db.execute(
                "UPDATE games SET latest_window_title = '　' WHERE game_id = ?1",
                [&game_id],
            )
            .unwrap();
            let games = read_games(&db).unwrap();
            assert_eq!(
                games
                    .iter()
                    .find(|game| game.game_id == game_id)
                    .unwrap()
                    .title,
                None
            );
            assert_eq!(
                games
                    .iter()
                    .find(|game| game.game_id == other_id)
                    .unwrap()
                    .title
                    .as_deref(),
                Some("タイトル不明")
            );
            let running = find_running_games(
                games,
                &[processes::ProcessInfo {
                    id: 1,
                    name: "one.exe".into(),
                }],
                |_| Ok(r"C:\Games\one.exe".into()),
            )
            .unwrap();
            assert_eq!(running.games.len(), 1);
            assert_eq!(running.games[0].title, None);
        }

        #[test]
        fn lists_sort_metadata_for_playtime_and_erogamescape() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let game_id = insert_game(&mut db, &flag, r"C:\Games\one.exe", "Displayed title")
                .unwrap()
                .unwrap();
            db.execute(
                "INSERT INTO erogamescape_games (erogamescape_game_id, furigana, release_date)
                 VALUES (1, 'ふりがな', '2026-04-15')",
                [],
            )
            .unwrap();
            db.execute(
                "INSERT INTO game_erogamescape_links (game_id, erogamescape_game_id)
                 VALUES (?1, 1)",
                [&game_id],
            )
            .unwrap();
            db.execute(
                "UPDATE games SET last_played_at = '2026-03-01T12:00:00Z' WHERE game_id = ?1",
                [&game_id],
            )
            .unwrap();
            db.execute(
                "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds, activity_minutes)
                 VALUES (?1, '2026-03-01', 123, ?2)",
                params![game_id, vec![0u8; ACTIVITY_BITMAP_BYTES]],
            )
            .unwrap();

            let game = read_games_for_display(&mut db).unwrap().remove(0);
            assert_eq!(game.title.as_deref(), Some("Displayed title"));
            assert_eq!(game.furigana.as_deref(), Some("ふりがな"));
            assert_eq!(game.release_date.as_deref(), Some("2026-04-15"));
            assert_eq!(game.last_played_at.as_deref(), Some("2026-03-01T12:00:00Z"));
            assert_eq!(game.total_playtime_seconds, 123);
            assert_eq!(
                serde_json::to_value(game).unwrap()["releaseDate"],
                "2026-04-15"
            );

            db.execute(
                "UPDATE erogamescape_games SET release_date = NULL WHERE erogamescape_game_id = 1",
                [],
            )
            .unwrap();
            assert_eq!(
                read_games_for_display(&mut db).unwrap()[0].release_date,
                None
            );
            db.execute(
                "DELETE FROM game_erogamescape_links WHERE game_id = ?1",
                [&game_id],
            )
            .unwrap();
            assert_eq!(
                read_games_for_display(&mut db).unwrap()[0].release_date,
                None
            );
        }

        #[test]
        fn finds_registered_window_paths_using_registration_comparison() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\Å\game.exe", "Game").unwrap();
            let paths = vec![
                r"c:/games/å/other/../GAME.exe".to_owned(),
                r"C:\Other\game.exe".to_owned(),
                r"C:\Games\Å\game.exe".to_owned(),
            ];
            assert_eq!(
                find_registered_paths(&db, &flag, &paths).unwrap(),
                vec![paths[0].clone(), paths[2].clone()]
            );
        }

        #[test]
        fn deletes_only_selected_game_and_allows_reregistration() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let path = r"C:\Games\one.exe";
            insert_game(&mut db, &flag, path, "One").unwrap();
            insert_game(&mut db, &flag, r"C:\Games\two.exe", "Two").unwrap();
            let games = read_games(&db).unwrap();
            let first = games
                .iter()
                .find(|game| game.title.as_deref() == Some("One"))
                .unwrap();
            assert!(remove_game(&mut db, &flag, &first.game_id).unwrap());
            assert!(!remove_game(&mut db, &flag, &first.game_id).unwrap());
            assert_eq!(read_games(&db).unwrap().len(), 1);
            assert!(
                find_registered_paths(&db, &flag, &[path.to_owned()])
                    .unwrap()
                    .is_empty()
            );
            assert!(insert_game(&mut db, &flag, path, "One").unwrap().is_some());
        }

        #[test]
        fn deletion_persists_without_removing_executable() {
            let name = format!("primula-test-{}", uuid::Uuid::new_v4());
            let database = std::env::temp_dir().join(format!("{name}.sqlite3"));
            let executable = std::env::temp_dir().join(format!("{name}.exe"));
            std::fs::write(&executable, b"test").unwrap();
            let (mut db, flag) = open_database(&database).unwrap();
            insert_game(&mut db, &flag, executable.to_str().unwrap(), "Game").unwrap();
            let game_id = read_games(&db).unwrap().remove(0).game_id;
            assert!(remove_game(&mut db, &flag, &game_id).unwrap());
            drop(db);

            let (db, _) = open_database(&database).unwrap();
            assert!(read_games(&db).unwrap().is_empty());
            assert!(executable.exists());
            drop(db);
            std::fs::remove_file(database).unwrap();
            std::fs::remove_file(executable).unwrap();
        }

        #[test]
        fn registration_is_unique_using_windows_path_rules() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            let path = normalize_path(r"C:\Games\Å\game.exe").unwrap();
            let equivalent = normalize_path(r"c:/games/å/other/../GAME.exe").unwrap();
            assert!(
                insert_game(&mut db, &flag, &path, "Original")
                    .unwrap()
                    .is_some()
            );
            assert!(
                insert_game(&mut db, &flag, &equivalent, "Duplicate")
                    .unwrap()
                    .is_none()
            );
            assert!(db.execute(
                "INSERT INTO games (game_id, executable_path, registered_window_title) VALUES ('other', ?1, 'Other')",
                [&equivalent]
            ).is_err());
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM games", [], |row| row.get::<_, i32>(0))
                    .unwrap(),
                1
            );
            assert!(normalize_path(r"C:relative\game.exe").is_err());
            assert_eq!(
                normalize_path(r"\\?\C:\Games\game.exe").unwrap(),
                normalize_path(r"C:\Games\game.exe").unwrap()
            );
        }

        #[test]
        fn concurrent_registrations_persist_only_one_game() {
            let path =
                std::env::temp_dir().join(format!("primula-test-{}.sqlite3", uuid::Uuid::new_v4()));
            let barrier = Arc::new(std::sync::Barrier::new(2));
            let connections: Vec<_> = (0..2).map(|_| open_database(&path).unwrap()).collect();
            let results = std::thread::scope(|scope| {
                let workers: Vec<_> = connections
                    .into_iter()
                    .enumerate()
                    .map(|(index, (mut db, flag))| {
                        let barrier = Arc::clone(&barrier);
                        scope.spawn(move || {
                            barrier.wait();
                            let executable = if index == 0 {
                                r"C:\Games\game.exe"
                            } else {
                                r"c:\games\GAME.exe"
                            };
                            insert_game(&mut db, &flag, executable, "Game").unwrap()
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|worker| worker.join().unwrap())
                    .collect::<Vec<_>>()
            });
            assert_eq!(
                results.iter().filter(|inserted| inserted.is_some()).count(),
                1
            );
            let (db, _) = open_database(&path).unwrap();
            let (game_id, count): (String, i64) = db
                .query_row("SELECT game_id, COUNT(*) FROM games", [], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .unwrap();
            assert_eq!(count, 1);
            assert!(uuid::Uuid::parse_str(&game_id).is_ok());
            let games = read_games(&db).unwrap();
            assert_eq!(games.len(), 1);
            assert_eq!(games[0].game_id, game_id);
            assert_eq!(games[0].title.as_deref(), Some("Game"));
            drop(db);
            std::fs::remove_file(path).unwrap();
        }
    }
}

pub(crate) fn list_running_games(app: &tauri::AppHandle) -> Result<RunningGames, String> {
    #[cfg(target_os = "windows")]
    {
        running::list_running(app).map_err(|error| {
            eprintln!("Failed to retrieve running games: {error}");
            "running_games_error".to_owned()
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported_platform".to_owned())
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn background_mute_games(
    app: &tauri::AppHandle,
    global_enabled: bool,
    global_delay_seconds: u8,
) -> Result<Vec<BackgroundMuteGame>, String> {
    background_mute_storage::audio_games(app, global_enabled, global_delay_seconds).map_err(
        |error| {
            eprintln!("Failed to retrieve background mute settings: {error}");
            "database_error".to_owned()
        },
    )
}

#[cfg(target_os = "windows")]
pub(crate) fn audio_game_title(
    app: &tauri::AppHandle,
    game_id: &str,
) -> GameResult<Option<String>> {
    background_mute_storage::audio_game_title(app, game_id)
}

#[tauri::command]
pub(crate) async fn list_playtime_games(
    app: tauri::AppHandle,
) -> Result<Vec<PlaytimeGame>, String> {
    #[cfg(target_os = "windows")]
    {
        playtime_storage::playtime_games(&app).map_err(|error| {
            eprintln!("Failed to retrieve playtime games: {error}");
            "database_error".to_owned()
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn get_playtime_history_dates(
    app: tauri::AppHandle,
    game_id: Option<String>,
) -> Result<Vec<String>, String> {
    #[cfg(target_os = "windows")]
    {
        playtime_storage::history_dates(&app, game_id.as_deref()).map_err(|error| {
            eprintln!("Failed to retrieve playtime history dates: {error}");
            error.to_string()
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn get_playtime_history(
    app: tauri::AppHandle,
    game_id: Option<String>,
    date: Option<String>,
) -> Result<PlaytimeHistory, String> {
    #[cfg(target_os = "windows")]
    {
        playtime_storage::history(&app, game_id.as_deref(), date.as_deref()).map_err(|error| {
            eprintln!("Failed to retrieve playtime history: {error}");
            error.to_string()
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id, date);
        Err("unsupported_platform".to_owned())
    }
}

pub(crate) fn playtime_games(app: &tauri::AppHandle) -> Result<Vec<PlaytimeGame>, String> {
    #[cfg(target_os = "windows")]
    {
        playtime_storage::playtime_games(app).map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported_platform".to_owned())
    }
}

pub(crate) fn game_database_exists(app: &tauri::AppHandle) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        storage::database_exists(app).map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported_platform".to_owned())
    }
}

pub(crate) fn save_playtime(
    app: &tauri::AppHandle,
    updates: &[PlaytimeUpdate],
    last_played: &[LastPlayedUpdate],
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        playtime_storage::save_playtime(app, updates, last_played)
            .map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, updates, last_played);
        Err("unsupported_platform".to_owned())
    }
}

pub(crate) fn same_executable(left: &str, right: &str) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        storage::same_executable(left, right).map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (left, right);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn set_game_playtime_mode(
    app: tauri::AppHandle,
    game_id: String,
    mode: PlaytimeMode,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        match playtime_storage::set_playtime_mode(&app, &game_id, mode) {
            Ok(true) => {
                crate::running_games::request_refresh(&app);
                Ok(())
            }
            Ok(false) => Err("not_found".to_owned()),
            Err(error) => {
                eprintln!("Failed to update game playtime mode: {error}");
                Err("database_error".to_owned())
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id, mode);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn list_game_background_mute_overrides(
    app: tauri::AppHandle,
) -> Result<Vec<GameBackgroundMuteOverride>, String> {
    #[cfg(target_os = "windows")]
    {
        background_mute_storage::overrides(&app).map_err(|error| {
            eprintln!("Failed to retrieve game background mute settings: {error}");
            "database_error".to_owned()
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn set_game_background_mute_enabled_override(
    app: tauri::AppHandle,
    game_id: String,
    enabled: Option<bool>,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        match background_mute_storage::set_enabled_override(&app, &game_id, enabled) {
            Ok(true) => Ok(()),
            Ok(false) => Err("not_found".to_owned()),
            Err(error) => {
                eprintln!("Failed to update game background mute setting: {error}");
                Err("database_error".to_owned())
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id, enabled);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn set_game_background_mute_delay_override(
    app: tauri::AppHandle,
    game_id: String,
    delay_seconds: Option<u8>,
) -> Result<(), String> {
    if delay_seconds.is_some_and(|value| value > 60) {
        return Err("invalid_delay_seconds".to_owned());
    }
    #[cfg(target_os = "windows")]
    {
        match background_mute_storage::set_delay_override(&app, &game_id, delay_seconds) {
            Ok(true) => Ok(()),
            Ok(false) => Err("not_found".to_owned()),
            Err(error) => {
                eprintln!("Failed to update game background mute delay: {error}");
                Err("database_error".to_owned())
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id, delay_seconds);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn register_game(
    app: tauri::AppHandle,
    exe_path: String,
    title: String,
    process_id: Option<u32>,
    allow_unverified: Option<bool>,
) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        tauri::async_runtime::spawn_blocking(move || {
            use tauri::Manager;
            let state = app.state::<crate::erogamescape::ErogamescapeState>();
            let _operation = state.coordinator.begin_operation()?;
            let config = app.state::<crate::settings::SettingsState>().get()?.sandboxie;
            let sandboxie = if config.enabled {
                let detected = (|| -> Result<Option<launcher_storage::SandboxieConfiguration>, String> {
                    let pid = process_id.ok_or("Window process is unavailable")?;
                    let current = crate::windows::executable_path(pid)
                        .map_err(|error| format!("Failed to inspect window process: {error:?}"))?;
                    if !same_executable(&current, &exe_path)? {
                        return Err("Window process executable has changed".into());
                    }
                    let api = crate::sandboxie::Sandboxie::connect(config.install_dir.as_deref())?;
                    let result = api.inspect_process(pid, &current)?;
                    let current_after = crate::windows::executable_path(pid)
                        .map_err(|error| format!("Failed to recheck window process: {error:?}"))?;
                    if !same_executable(&current_after, &exe_path)? {
                        return Err("Window process executable has changed".into());
                    }
                    Ok(result.map(|process| launcher_storage::SandboxieConfiguration {
                        box_name: Some(process.box_name),
                        virtual_executable_path: process.virtual_executable_path,
                    }))
                })();
                match detected {
                    Ok(result) => result,
                    Err(error) => {
                        eprintln!("Failed to inspect Sandboxie window: {error}");
                        if allow_unverified.unwrap_or(false) {
                            None
                        } else {
                            return Err("sandboxie_detection_error".to_owned());
                        }
                    }
                }
            } else {
                None
            };
            let id = storage::register(&app, &exe_path, &title, sandboxie.as_ref())?;
            notify_game_data_changed(&app);
            crate::running_games::request_refresh(&app);
            Ok(id)
        })
        .await
        .map_err(|error| {
            eprintln!("Game registration task failed: {error}");
            "database_error".to_owned()
        })?
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, exe_path, title, process_id, allow_unverified);
        Err("unsupported_platform".to_owned())
    }
}

#[cfg(target_os = "windows")]
#[tauri::command]
pub(crate) async fn get_game_sandboxie_settings(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<launcher_storage::GameSandboxieSettings, String> {
    launcher_storage::get(&app, &game_id).map_err(|error| {
        eprintln!("Failed to load game Sandboxie settings: {error}");
        "database_error".to_owned()
    })?.ok_or_else(|| "not_found".to_owned())
}

#[cfg(target_os = "windows")]
#[tauri::command]
pub(crate) async fn set_game_sandboxie_settings(
    app: tauri::AppHandle,
    game_id: String,
    enabled: bool,
    box_name: Option<String>,
    virtual_executable_path: String,
    expected_enabled: bool,
) -> Result<(), String> {
    let settings = launcher_storage::SandboxieConfiguration { box_name, virtual_executable_path };
    match launcher_storage::set(&app, &game_id, enabled, &settings, expected_enabled) {
        Ok(launcher_storage::SetResult::Updated) => {
            crate::running_games::request_refresh(&app);
            Ok(())
        }
        Ok(launcher_storage::SetResult::NotFound) => Err("not_found".to_owned()),
        Ok(launcher_storage::SetResult::Changed) => Err("sandboxie_settings_changed".to_owned()),
        Err(error) => {
            eprintln!("Failed to save game Sandboxie settings: {error}");
            Err("sandboxie_settings_error".to_owned())
        }
    }
}

#[cfg(target_os = "windows")]
#[tauri::command]
pub(crate) async fn show_game_in_sandboxie(app: tauri::AppHandle, game_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || launch::show_game_in_sandboxie(&app, &game_id))
        .await
        .map_err(|error| {
            eprintln!("Sandboxie Explorer task failed: {error}");
            "sandboxie_launch_error".to_owned()
        })?
}

#[tauri::command]
pub(crate) async fn list_games(app: tauri::AppHandle) -> Result<Vec<GameListItem>, String> {
    #[cfg(target_os = "windows")]
    {
        storage::list_for_display(&app).map_err(|error| {
            eprintln!("Failed to retrieve games: {error}");
            "database_error".to_owned()
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported_platform".to_owned())
    }
}

pub(crate) fn notify_game_data_changed(app: &tauri::AppHandle) {
    use tauri::Emitter;
    if let Err(error) = app.emit("game-data-changed", ()) {
        eprintln!("Failed to notify game data changes: {error}");
    }
}

#[tauri::command]
pub(crate) async fn get_game_data_snapshot(
    app: tauri::AppHandle,
) -> Result<game_data::GameDataSnapshot, String> {
    #[cfg(target_os = "windows")]
    {
        tauri::async_runtime::spawn_blocking(move || {
            let path = storage::database_path(&app).map_err(|error| error.to_string())?;
            let (mut connection, _) =
                storage::open_existing_database(&path).map_err(|error| error.to_string())?;
            game_data::read_snapshot(&mut connection, chrono::Local::now().date_naive())
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| {
            eprintln!("Failed to load shared game data: {error}");
            error
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn get_game(app: tauri::AppHandle, game_id: String) -> Result<Game, String> {
    #[cfg(target_os = "windows")]
    {
        let games = storage::list(&app).map_err(|error| {
            eprintln!("Failed to retrieve game: {error}");
            "database_error".to_owned()
        })?;
        games
            .into_iter()
            .find(|game| game.game_id == game_id)
            .ok_or_else(|| "not_found".to_owned())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn launch_game(app: tauri::AppHandle, game_id: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        tauri::async_runtime::spawn_blocking(move || launch::launch_game(&app, &game_id))
            .await
            .map_err(|error| {
                eprintln!("Game launch task failed: {error}");
                "launch_error".to_owned()
            })?
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn show_running_game(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        tauri::async_runtime::spawn_blocking(move || launch::show_running_game(&app, &game_id))
            .await
            .map_err(|error| {
                eprintln!("Show running game task failed: {error}");
                "focus_error".to_owned()
            })?
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn get_game_total_playtime(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<u64, String> {
    #[cfg(target_os = "windows")]
    {
        playtime_storage::game_total(&app, &game_id)
            .map_err(|error| {
                eprintln!("Failed to retrieve total playtime: {error}");
                "database_error".to_owned()
            })?
            .ok_or_else(|| "not_found".to_owned())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn registered_window_paths(
    app: tauri::AppHandle,
    paths: Vec<String>,
) -> Result<Vec<String>, String> {
    #[cfg(target_os = "windows")]
    {
        storage::registered_paths(&app, &paths).map_err(|error| {
            eprintln!("Failed to check registered window paths: {error}");
            "database_error".to_owned()
        })
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, paths);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn delete_game(app: tauri::AppHandle, game_id: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use tauri::Manager;
        let state = app.state::<crate::erogamescape::ErogamescapeState>();
        let _operation = state.coordinator.begin_operation()?;
        crate::erogamescape::thumbnail::with_cache_changes(&app, |cache| {
            cache.remove(&game_id).map_err(|error| {
                eprintln!("Failed to remove game thumbnail: {error}");
                "database_error".to_owned()
            })?;
            match storage::remove(&app, &game_id) {
                Ok(true) => Ok(()),
                Ok(false) => Err("not_found".to_owned()),
                Err(error) => {
                    eprintln!("Failed to delete game: {error}");
                    Err("database_error".to_owned())
                }
            }
        })?;
        notify_game_data_changed(&app);
        crate::running_games::request_refresh(&app);
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id);
        Err("unsupported_platform".to_owned())
    }
}
