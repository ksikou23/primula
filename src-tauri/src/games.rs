#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Game {
    pub(crate) game_id: String,
    pub(crate) title: String,
    pub(crate) executable_path: String,
    registered_at: String,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunningGames {
    pub(crate) games: Vec<Game>,
    pub(crate) incomplete: bool,
    title_update_failed: bool,
    #[serde(skip)]
    pub(crate) uncertain_game_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlaytimeMode {
    Inherit,
    Running,
    Active,
}

impl PlaytimeMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Running => "running",
            Self::Active => "active",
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

pub(crate) struct PlaytimeUpdate {
    pub(crate) game_id: String,
    pub(crate) local_date: String,
    pub(crate) seconds: i64,
}

pub(crate) struct LastPlayedUpdate {
    pub(crate) game_id: String,
    pub(crate) timestamp: String,
}

#[cfg(target_os = "windows")]
mod storage {
    use std::cmp::Ordering;
    use std::error::Error;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    use std::time::Duration;

    use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
    use tauri::Manager;
    use windows_sys::Win32::Globalization::{
        CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringOrdinal,
    };

    use super::{Game, LastPlayedUpdate, PlaytimeGame, PlaytimeMode, PlaytimeUpdate, RunningGames};
    use crate::windows::{
        ExecutablePathError, WindowInfo, enumerate_windows, executable_path, processes,
    };

    type StorageResult<T> = Result<T, Box<dyn Error>>;
    const DATABASE_NAME: &str = "primula.sqlite3";
    const SCHEMA_VERSION: i64 = 3;

    fn database_path(app: &tauri::AppHandle) -> StorageResult<PathBuf> {
        Ok(app.path().app_data_dir()?.join(DATABASE_NAME))
    }

    fn compare_paths(left: &str, right: &str, failed: &AtomicBool) -> Ordering {
        if left.is_empty() || right.is_empty() {
            return left.cmp(right);
        }
        let left_wide: Vec<u16> = left.encode_utf16().collect();
        let right_wide: Vec<u16> = right.encode_utf16().collect();
        let result = unsafe {
            CompareStringOrdinal(
                left_wide.as_ptr(),
                left_wide.len() as i32,
                right_wide.as_ptr(),
                right_wide.len() as i32,
                1,
            )
        };
        match result {
            CSTR_LESS_THAN => Ordering::Less,
            CSTR_EQUAL => Ordering::Equal,
            CSTR_GREATER_THAN => Ordering::Greater,
            _ => {
                // SQLite collations cannot return an error; roll back the transaction afterwards.
                failed.store(true, AtomicOrdering::Relaxed);
                left.cmp(right)
            }
        }
    }

    fn prepare_connection(
        mut connection: Connection,
    ) -> StorageResult<(Connection, Arc<AtomicBool>)> {
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        let comparison_failed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&comparison_failed);
        connection.create_collation("WINDOWS_PATH", move |left, right| {
            compare_paths(left, right, &flag)
        })?;

        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 =
            transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => transaction.execute_batch(
                "CREATE TABLE games (
                    game_id TEXT PRIMARY KEY NOT NULL,
                    executable_path TEXT NOT NULL COLLATE WINDOWS_PATH UNIQUE,
                    user_title TEXT,
                    registered_window_title TEXT NOT NULL,
                    latest_window_title TEXT,
                    registered_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                    last_played_at TEXT,
                    playtime_mode TEXT NOT NULL DEFAULT 'inherit'
                        CHECK (playtime_mode IN ('inherit', 'running', 'active'))
                );",
            )?,
            2 => transaction.execute_batch(
                "ALTER TABLE games ADD COLUMN last_played_at TEXT;
                ALTER TABLE games ADD COLUMN playtime_mode TEXT NOT NULL DEFAULT 'inherit'
                    CHECK (playtime_mode IN ('inherit', 'running', 'active'));",
            )?,
            SCHEMA_VERSION => {}
            _ => return Err(format!("Unsupported game database schema version: {version}").into()),
        }
        if version != SCHEMA_VERSION {
            transaction.execute_batch(
                "CREATE TABLE daily_playtimes (
                    game_id TEXT NOT NULL,
                    local_date TEXT NOT NULL,
                    playtime_seconds INTEGER NOT NULL DEFAULT 0
                        CHECK (playtime_seconds >= 0),
                    PRIMARY KEY (game_id, local_date),
                    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
                );
                PRAGMA user_version = 3;",
            )?;
        }
        transaction.commit()?;
        Ok((connection, comparison_failed))
    }

    fn open_database(path: &Path) -> StorageResult<(Connection, Arc<AtomicBool>)> {
        prepare_connection(Connection::open(path)?)
    }

    fn open_existing_database(path: &Path) -> StorageResult<(Connection, Arc<AtomicBool>)> {
        prepare_connection(Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?)
    }

    pub(super) fn database_exists(app: &tauri::AppHandle) -> StorageResult<bool> {
        Ok(database_path(app)?.try_exists()?)
    }

    fn normalize_path(path: &str) -> StorageResult<String> {
        if path.contains('\0') {
            return Err("Executable path contains a null character".into());
        }
        let path = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else if let Some(dos) = path.strip_prefix(r"\\?\") {
            dos.to_owned()
        } else {
            path.to_owned()
        };
        if !Path::new(&path).is_absolute() {
            return Err("Executable path must be absolute".into());
        }
        let normalized = std::path::absolute(path)?;
        Ok(normalized
            .to_str()
            .ok_or("Executable path is not valid Unicode")?
            .to_owned())
    }

    fn check_comparison(flag: &AtomicBool) -> StorageResult<()> {
        if flag.load(AtomicOrdering::Relaxed) {
            return Err("Windows path comparison failed".into());
        }
        Ok(())
    }

    fn insert_game(
        connection: &mut Connection,
        comparison_failed: &AtomicBool,
        path: &str,
        title: &str,
    ) -> StorageResult<bool> {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let duplicate: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM games WHERE executable_path = ?1)",
            [path],
            |row| row.get(0),
        )?;
        check_comparison(comparison_failed)?;
        if duplicate {
            return Ok(false);
        }
        transaction.execute(
            "INSERT INTO games (game_id, executable_path, registered_window_title, latest_window_title)
             VALUES (?1, ?2, ?3, ?3)",
            params![uuid::Uuid::new_v4().to_string(), path, title],
        )?;
        check_comparison(comparison_failed)?;
        transaction.commit()?;
        Ok(true)
    }

    pub(super) fn register(app: &tauri::AppHandle, path: &str, title: &str) -> Result<(), String> {
        if title.trim().is_empty() {
            return Err("invalid_title".to_owned());
        }
        let path = normalize_path(path).map_err(|error| {
            eprintln!("Invalid executable path: {error}");
            "invalid_path".to_owned()
        })?;
        let result = (|| -> StorageResult<bool> {
            let database = database_path(app)?;
            std::fs::create_dir_all(database.parent().ok_or("Missing database directory")?)?;
            let (mut connection, comparison_failed) = open_database(&database)?;
            insert_game(&mut connection, &comparison_failed, &path, title)
        })();
        match result {
            Ok(true) => Ok(()),
            Ok(false) => Err("duplicate".to_owned()),
            Err(error) => {
                eprintln!("Failed to register game: {error}");
                Err("database_error".to_owned())
            }
        }
    }

    fn read_games(connection: &Connection) -> StorageResult<Vec<Game>> {
        let mut statement = connection.prepare(
            "SELECT game_id, user_title, registered_window_title, latest_window_title,
                    executable_path, registered_at
             FROM games ORDER BY registered_at DESC, rowid DESC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;
        let mut games = Vec::new();
        for row in rows {
            let (
                game_id,
                user_title,
                registered_title,
                latest_title,
                executable_path,
                registered_at,
            ) = row?;
            let title = [
                user_title.as_deref(),
                Some(&registered_title),
                latest_title.as_deref(),
            ]
            .into_iter()
            .flatten()
            .find(|title| !title.trim().is_empty())
            .ok_or("Game has no title")?
            .to_owned();
            games.push(Game {
                game_id,
                title,
                executable_path,
                registered_at,
            });
        }
        Ok(games)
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

    pub(super) fn playtime_games(app: &tauri::AppHandle) -> StorageResult<Vec<PlaytimeGame>> {
        let path = database_path(app)?;
        if !path.try_exists()? {
            return Ok(Vec::new());
        }
        let (connection, _) = open_existing_database(&path)?;
        let mut statement = connection.prepare(
            "SELECT game_id, executable_path, playtime_mode,
                    COALESCE((SELECT SUM(playtime_seconds) FROM daily_playtimes
                              WHERE daily_playtimes.game_id = games.game_id), 0)
             FROM games",
        )?;
        let rows = statement.query_map([], |row| {
            let mode: String = row.get(2)?;
            let mode = match mode.as_str() {
                "inherit" => PlaytimeMode::Inherit,
                "running" => PlaytimeMode::Running,
                "active" => PlaytimeMode::Active,
                _ => {
                    return Err(rusqlite::Error::InvalidColumnType(
                        2,
                        "playtime_mode".to_owned(),
                        rusqlite::types::Type::Text,
                    ));
                }
            };
            let seconds: i64 = row.get(3)?;
            Ok(PlaytimeGame {
                game_id: row.get(0)?,
                executable_path: row.get(1)?,
                mode,
                total_seconds: u64::try_from(seconds)
                    .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(3, seconds))?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    fn write_playtime(
        connection: &mut Connection,
        updates: &[PlaytimeUpdate],
        last_played: &[LastPlayedUpdate],
    ) -> StorageResult<()> {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for update in updates {
            transaction.execute(
                "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds)
                 SELECT game_id, ?2, ?3 FROM games WHERE game_id = ?1
                 ON CONFLICT(game_id, local_date) DO UPDATE SET
                    playtime_seconds = daily_playtimes.playtime_seconds + excluded.playtime_seconds",
                params![update.game_id, update.local_date, update.seconds],
            )?;
        }
        for update in last_played {
            transaction.execute(
                "UPDATE games SET last_played_at = ?2
                 WHERE game_id = ?1 AND (last_played_at IS NULL OR last_played_at < ?2)",
                params![update.game_id, update.timestamp],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub(super) fn save_playtime(
        app: &tauri::AppHandle,
        updates: &[PlaytimeUpdate],
        last_played: &[LastPlayedUpdate],
    ) -> StorageResult<()> {
        if updates.is_empty() && last_played.is_empty() {
            return Ok(());
        }
        let path = database_path(app)?;
        let (mut connection, _) = open_existing_database(&path)?;
        write_playtime(&mut connection, updates, last_played)
    }

    pub(super) fn set_playtime_mode(
        app: &tauri::AppHandle,
        game_id: &str,
        mode: PlaytimeMode,
    ) -> StorageResult<bool> {
        let path = database_path(app)?;
        if !path.try_exists()? {
            return Ok(false);
        }
        let (connection, _) = open_existing_database(&path)?;
        Ok(connection.execute(
            "UPDATE games SET playtime_mode = ?2 WHERE game_id = ?1",
            params![game_id, mode.as_str()],
        )? > 0)
    }

    pub(super) fn same_executable(left: &str, right: &str) -> StorageResult<bool> {
        let failed = AtomicBool::new(false);
        let left = normalize_path(left)?;
        let right = normalize_path(right)?;
        let equal = compare_paths(&left, &right, &failed) == Ordering::Equal;
        check_comparison(&failed)?;
        Ok(equal)
    }

    fn find_running_games(
        games: Vec<Game>,
        processes: &[processes::ProcessInfo],
        mut process_path: impl FnMut(u32) -> Result<String, ExecutablePathError>,
    ) -> StorageResult<RunningGames> {
        let comparison_failed = AtomicBool::new(false);
        let names = games
            .iter()
            .map(|game| {
                Path::new(&game.executable_path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or("Registered executable path has no valid file name")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut running = vec![false; games.len()];
        let mut uncertain = vec![false; games.len()];
        for process in processes {
            let candidates: Vec<usize> = names
                .iter()
                .enumerate()
                .filter_map(|(index, name)| {
                    (!running[index]
                        && compare_paths(name, &process.name, &comparison_failed)
                            == Ordering::Equal)
                        .then_some(index)
                })
                .collect();
            check_comparison(&comparison_failed)?;
            if candidates.is_empty() {
                continue;
            }
            let path = match process_path(process.id) {
                Ok(path) => normalize_path(&path)?,
                Err(ExecutablePathError::ProcessUnavailable) => continue,
                Err(error) => {
                    eprintln!("Failed to inspect process {}: {error:?}", process.id);
                    for index in candidates {
                        uncertain[index] = true;
                    }
                    continue;
                }
            };
            for index in candidates {
                if compare_paths(&games[index].executable_path, &path, &comparison_failed)
                    == Ordering::Equal
                {
                    running[index] = true;
                }
            }
            check_comparison(&comparison_failed)?;
        }
        let uncertain_game_ids = games
            .iter()
            .zip(uncertain.iter().zip(&running))
            .filter_map(|(game, (unknown, running))| {
                (*unknown && !running).then(|| game.game_id.clone())
            })
            .collect::<Vec<_>>();
        let incomplete = uncertain
            .iter()
            .zip(&running)
            .any(|(unknown, running)| *unknown && !running);
        Ok(RunningGames {
            games: games
                .into_iter()
                .zip(running)
                .filter_map(|(game, running)| running.then_some(game))
                .collect(),
            incomplete,
            title_update_failed: false,
            uncertain_game_ids,
        })
    }

    fn update_latest_titles(
        connection: &mut Connection,
        comparison_failed: &AtomicBool,
        games: &[Game],
        windows: &[WindowInfo],
        processes: &[processes::ProcessInfo],
    ) -> StorageResult<bool> {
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
                if matching.next().is_none() && !title.trim().is_empty() {
                    updates.push((game, title));
                }
            }
        }
        check_comparison(comparison_failed)?;
        if updates.is_empty() {
            return Ok(incomplete);
        }
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (game, title) in updates {
            transaction.execute(
                "UPDATE games SET latest_window_title = ?1
                 WHERE game_id = ?2 AND executable_path = ?3
                 AND (latest_window_title IS NULL OR latest_window_title != ?1)",
                params![title, game.game_id, game.executable_path],
            )?;
        }
        check_comparison(comparison_failed)?;
        transaction.commit()?;
        Ok(incomplete)
    }

    pub(super) fn list_running(app: &tauri::AppHandle) -> StorageResult<RunningGames> {
        list_running_at(&database_path(app)?)
    }

    fn list_running_at(path: &Path) -> StorageResult<RunningGames> {
        if !path.try_exists()? {
            return Ok(RunningGames {
                games: Vec::new(),
                incomplete: false,
                title_update_failed: false,
                uncertain_game_ids: Vec::new(),
            });
        }
        let (connection, comparison_failed) = open_existing_database(path)?;
        let games = read_games(&connection)?;
        check_comparison(&comparison_failed)?;
        drop(connection);
        if games.is_empty() {
            return Ok(RunningGames {
                games,
                incomplete: false,
                title_update_failed: false,
                uncertain_game_ids: Vec::new(),
            });
        }
        let processes = processes::list_processes()?;
        let mut running = find_running_games(games, &processes, executable_path)?;
        if !running.games.is_empty() {
            let result = (|| -> StorageResult<bool> {
                let windows = enumerate_windows().map_err(std::io::Error::other)?;
                let (mut connection, comparison_failed) = open_existing_database(path)?;
                update_latest_titles(
                    &mut connection,
                    &comparison_failed,
                    &running.games,
                    &windows,
                    &processes,
                )
            })();
            match result {
                Ok(true) => {
                    eprintln!("Could not inspect some windows for running games");
                    running.title_update_failed = true;
                }
                Ok(false) => {}
                Err(error) => {
                    eprintln!("Failed to update latest window titles: {error}");
                    running.title_update_failed = true;
                }
            }
        }
        Ok(running)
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
        use super::*;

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
                process_id: 1,
            }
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
            assert_eq!(read_games(&db).unwrap()[1].title, "Original");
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
            assert!(update_latest_titles(&mut db, &flag, &games, &windows, &processes).unwrap());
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
            assert!(!update_latest_titles(&mut db, &flag, &games, &windows, &processes).unwrap());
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
            assert_eq!(result.games[0].title, "Game");
            assert!(result.incomplete);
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
            assert_eq!(result.games[0].title, "Current process");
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
            let db = Connection::open_in_memory().unwrap();
            db.pragma_update(None, "user_version", 1).unwrap();
            let error = prepare_connection(db).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("Unsupported game database schema version: 1")
            );
        }

        #[test]
        fn migrates_version_two_without_losing_registered_games() {
            let db = Connection::open_in_memory().unwrap();
            let comparison_failed = Arc::new(AtomicBool::new(false));
            let comparison_flag = Arc::clone(&comparison_failed);
            db.create_collation("WINDOWS_PATH", move |left, right| {
                compare_paths(left, right, &comparison_flag)
            })
            .unwrap();
            db.execute_batch(
                "CREATE TABLE games (
                    game_id TEXT PRIMARY KEY NOT NULL,
                    executable_path TEXT NOT NULL COLLATE WINDOWS_PATH UNIQUE,
                    user_title TEXT,
                    registered_window_title TEXT NOT NULL,
                    latest_window_title TEXT,
                    registered_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
                );
                INSERT INTO games (
                    game_id, executable_path, user_title, registered_window_title,
                    latest_window_title, registered_at
                ) VALUES (
                    'existing-game', 'C:\\Games\\game.exe', 'Preferred', 'Original',
                    'Latest', '2026-01-02 03:04:05'
                );
                PRAGMA user_version = 2;",
            )
            .unwrap();

            let (mut db, flag) = prepare_connection(db).unwrap();
            let version: i64 = db
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(version, SCHEMA_VERSION);
            let games = read_games(&db).unwrap();
            assert_eq!(games.len(), 1);
            assert_eq!(games[0].game_id, "existing-game");
            assert_eq!(games[0].title, "Preferred");
            assert_eq!(games[0].executable_path, r"C:\Games\game.exe");
            assert_eq!(games[0].registered_at, "2026-01-02 03:04:05");
            let values: (String, String, String, Option<String>) = db
                .query_row(
                    "SELECT registered_window_title, latest_window_title, playtime_mode,
                            last_played_at FROM games",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .unwrap();
            assert_eq!(
                values,
                ("Original".into(), "Latest".into(), "inherit".into(), None)
            );
            assert!(!insert_game(&mut db, &flag, r"c:\games\GAME.exe", "Duplicate").unwrap());
            db.execute(
                "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds)
                 VALUES ('existing-game', '2026-11-21', 60)",
                [],
            )
            .unwrap();
            drop(flag);
            let (mut db, flag) = prepare_connection(db).unwrap();
            assert_eq!(read_games(&db).unwrap().len(), 1);
            let saved_seconds: i64 = db
                .query_row("SELECT playtime_seconds FROM daily_playtimes", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(saved_seconds, 60);
            assert!(remove_game(&mut db, &flag, "existing-game").unwrap());
            let remaining: i64 = db
                .query_row("SELECT COUNT(*) FROM daily_playtimes", [], |row| row.get(0))
                .unwrap();
            assert_eq!(remaining, 0);
            drop(flag);
            let (db, _) = prepare_connection(db).unwrap();
            assert!(read_games(&db).unwrap().is_empty());
        }

        #[test]
        fn failed_migration_rolls_back_schema_changes() {
            let path =
                std::env::temp_dir().join(format!("primula-test-{}.sqlite3", uuid::Uuid::new_v4()));
            let db = Connection::open(&path).unwrap();
            db.execute_batch(
                "CREATE TABLE games (
                    game_id TEXT PRIMARY KEY NOT NULL,
                    executable_path TEXT NOT NULL UNIQUE,
                    user_title TEXT,
                    registered_window_title TEXT NOT NULL,
                    latest_window_title TEXT,
                    registered_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE daily_playtimes (existing TEXT);
                PRAGMA user_version = 2;",
            )
            .unwrap();
            drop(db);

            assert!(open_database(&path).is_err());
            let db = Connection::open(&path).unwrap();
            let version: i64 = db
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            let added_columns: i64 = db
                .query_row(
                    "SELECT COUNT(*) FROM pragma_table_info('games')
                     WHERE name IN ('last_played_at', 'playtime_mode')",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(version, 2);
            assert_eq!(added_columns, 0);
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
        fn daily_playtimes_enforce_game_and_date_and_follow_game_deletion() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\one.exe", "One").unwrap();
            insert_game(&mut db, &flag, r"C:\Games\two.exe", "Two").unwrap();
            let games = read_games(&db).unwrap();
            let first = games.iter().find(|game| game.title == "One").unwrap();
            let second = games.iter().find(|game| game.title == "Two").unwrap();

            for (game_id, date, seconds) in [
                (&first.game_id, "2026-11-20", 30),
                (&first.game_id, "2026-11-21", 90),
                (&second.game_id, "2026-11-21", 60),
            ] {
                db.execute(
                    "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds)
                     VALUES (?1, ?2, ?3)",
                    params![game_id, date, seconds],
                )
                .unwrap();
            }
            assert!(
                db.execute(
                    "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds)
                     VALUES (?1, '2026-11-21', 1)",
                    [&first.game_id],
                )
                .is_err()
            );
            assert!(
                db.execute(
                    "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds)
                     VALUES ('missing', '2026-11-21', 1)",
                    [],
                )
                .is_err()
            );
            assert!(
                db.execute(
                    "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds)
                     VALUES (?1, '2026-11-22', -1)",
                    [&first.game_id],
                )
                .is_err()
            );

            assert!(remove_game(&mut db, &flag, &first.game_id).unwrap());
            let remaining: (String, i64) = db
                .query_row(
                    "SELECT game_id, playtime_seconds FROM daily_playtimes",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(remaining, (second.game_id.clone(), 60));
        }

        #[test]
        fn playtime_writes_are_atomic_and_increment_daily_totals() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game").unwrap();
            let id = read_games(&db).unwrap().remove(0).game_id;
            let update = |date: &str, seconds| PlaytimeUpdate {
                game_id: id.clone(),
                local_date: date.to_owned(),
                seconds,
            };
            let last = [LastPlayedUpdate {
                game_id: id.clone(),
                timestamp: "2026-01-02 03:04:05".to_owned(),
            }];
            assert!(
                write_playtime(
                    &mut db,
                    &[update("2026-01-01", 10), update("2026-01-02", -1)],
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

            write_playtime(&mut db, &[update("2026-01-01", 10)], &last).unwrap();
            write_playtime(&mut db, &[update("2026-01-01", 5)], &[]).unwrap();
            let seconds: i64 = db
                .query_row("SELECT playtime_seconds FROM daily_playtimes", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(seconds, 15);
            let stored: String = db
                .query_row("SELECT last_played_at FROM games", [], |row| row.get(0))
                .unwrap();
            assert_eq!(stored, "2026-01-02 03:04:05");
        }

        #[test]
        fn playtime_mode_defaults_to_inherit_and_rejects_invalid_values() {
            let (mut db, flag) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
            insert_game(&mut db, &flag, r"C:\Games\game.exe", "Game").unwrap();
            let (mode, last_played_at): (String, Option<String>) = db
                .query_row(
                    "SELECT playtime_mode, last_played_at FROM games",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(mode, "inherit");
            assert_eq!(last_played_at, None);
            assert!(
                db.execute("UPDATE games SET playtime_mode = 'invalid'", [])
                    .is_err()
            );
            for mode in ["running", "active", "inherit"] {
                db.execute("UPDATE games SET playtime_mode = ?1", [mode])
                    .unwrap();
            }
        }

        #[test]
        fn serializes_game_identifier_as_game_id() {
            let game = Game {
                game_id: "game-id".to_owned(),
                title: "Game".to_owned(),
                executable_path: r"C:\Games\game.exe".to_owned(),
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
            assert_eq!(games[0].title, "Second");
            assert_eq!(games[1].title, "Preferred");
            assert_eq!(games[1].executable_path, r"C:\Games\one.exe");
            assert!(!games[1].game_id.is_empty());
            assert!(!games[1].registered_at.is_empty());
            db.execute(
                "UPDATE games SET user_title = '  ' WHERE executable_path = ?1",
                [r"C:\Games\one.exe"],
            )
            .unwrap();
            assert_eq!(read_games(&db).unwrap()[1].title, "Original");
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
            let first = games.iter().find(|game| game.title == "One").unwrap();
            assert!(remove_game(&mut db, &flag, &first.game_id).unwrap());
            assert!(!remove_game(&mut db, &flag, &first.game_id).unwrap());
            assert_eq!(read_games(&db).unwrap().len(), 1);
            assert!(
                find_registered_paths(&db, &flag, &[path.to_owned()])
                    .unwrap()
                    .is_empty()
            );
            assert!(insert_game(&mut db, &flag, path, "One").unwrap());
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
            assert!(insert_game(&mut db, &flag, &path, "Original").unwrap());
            assert!(!insert_game(&mut db, &flag, &equivalent, "Duplicate").unwrap());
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
            assert_eq!(results.iter().filter(|&&inserted| inserted).count(), 1);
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
            assert_eq!(games[0].title, "Game");
            drop(db);
            std::fs::remove_file(path).unwrap();
        }
    }
}

pub(crate) fn list_running_games(app: &tauri::AppHandle) -> Result<RunningGames, String> {
    #[cfg(target_os = "windows")]
    {
        storage::list_running(app).map_err(|error| {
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

#[tauri::command]
pub(crate) async fn list_playtime_games(
    app: tauri::AppHandle,
) -> Result<Vec<PlaytimeGame>, String> {
    #[cfg(target_os = "windows")]
    {
        storage::playtime_games(&app).map_err(|error| {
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

pub(crate) fn playtime_games(app: &tauri::AppHandle) -> Result<Vec<PlaytimeGame>, String> {
    #[cfg(target_os = "windows")]
    {
        storage::playtime_games(app).map_err(|error| error.to_string())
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
        storage::save_playtime(app, updates, last_played).map_err(|error| error.to_string())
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
        match storage::set_playtime_mode(&app, &game_id, mode) {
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
pub(crate) async fn register_game(
    app: tauri::AppHandle,
    exe_path: String,
    title: String,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        storage::register(&app, &exe_path, &title)?;
        crate::running_games::request_refresh(&app);
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, exe_path, title);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn list_games(app: tauri::AppHandle) -> Result<Vec<Game>, String> {
    #[cfg(target_os = "windows")]
    {
        storage::list(&app).map_err(|error| {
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
        match storage::remove(&app, &game_id) {
            Ok(true) => {
                crate::running_games::request_refresh(&app);
                Ok(())
            }
            Ok(false) => Err("not_found".to_owned()),
            Err(error) => {
                eprintln!("Failed to delete game: {error}");
                Err("database_error".to_owned())
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id);
        Err("unsupported_platform".to_owned())
    }
}
