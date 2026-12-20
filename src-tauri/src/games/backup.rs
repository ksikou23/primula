//! Copies of the game database, kept in a folder next to it: one for each of the last days the
//! database changed, and one from before each change of its schema, as the database then no longer
//! opens in the version of Primula that wrote it.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::NaiveDate;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};

use super::GameResult;

const FOLDER: &str = "backups";
const DAILY_PREFIX: &str = "primula-";
const KEPT_DAYS: usize = 14;
const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);
const BUSY_RETRIES: u32 = 50;
const BUSY_WAIT: Duration = Duration::from_millis(100);

fn folder(database: &Path) -> GameResult<PathBuf> {
    Ok(database
        .parent()
        .ok_or("Missing database directory")?
        .join(FOLDER))
}

/// Keeps the database as it is before its schema changes from an older one to `schema_version`.
pub(super) fn before_migration(database: &Path, schema_version: i64) -> GameResult<()> {
    if !database.try_exists()? {
        return Ok(());
    }
    let version: i64 =
        open(database)?.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version == 0 || version >= schema_version {
        return Ok(());
    }
    let folder = folder(database)?;
    fs::create_dir_all(&folder)?;
    let copy = copy(database, &folder)?;
    fs::rename(
        copy,
        folder.join(format!("before-schema-{schema_version}.sqlite3")),
    )?;
    Ok(())
}

/// Backs the database up now and then once a day for as long as Primula runs.
pub(super) fn start(database: PathBuf) {
    let backups = std::thread::Builder::new()
        .name("database backup".to_owned())
        .spawn(move || {
            loop {
                if let Err(error) = daily(&database, chrono::Local::now().date_naive()) {
                    eprintln!("Failed to back up the game database: {error}");
                }
                std::thread::sleep(CHECK_INTERVAL);
            }
        });
    if let Err(error) = backups {
        eprintln!("Failed to start backing up the game database: {error}");
    }
}

fn daily(database: &Path, today: NaiveDate) -> GameResult<()> {
    let folder = folder(database)?;
    fs::create_dir_all(&folder)?;
    let name = format!("{DAILY_PREFIX}{}.sqlite3", today.format("%Y-%m-%d"));
    let mut days = daily_backups(&folder)?;
    if days.contains(&name) {
        return Ok(());
    }
    let copy = copy(database, &folder)?;
    // Days without a change would push the older backups out.
    if let Some(last) = days.last()
        && fs::read(folder.join(last))? == fs::read(&copy)?
    {
        fs::remove_file(copy)?;
        return Ok(());
    }
    fs::rename(copy, folder.join(&name))?;
    days.push(name);
    for old in &days[..days.len().saturating_sub(KEPT_DAYS)] {
        fs::remove_file(folder.join(old))?;
    }
    Ok(())
}

/// The names of the daily backups, oldest first. Other files in the folder are left alone.
fn daily_backups(folder: &Path) -> GameResult<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(folder)? {
        let Ok(name) = entry?.file_name().into_string() else {
            continue;
        };
        let date = name
            .strip_prefix(DAILY_PREFIX)
            .and_then(|name| name.strip_suffix(".sqlite3"));
        if date.is_some_and(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()) {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// Copies the database to a temporary file in the folder, as it is between two changes. A damaged
/// database is not copied, so it does not replace a good backup.
fn copy(database: &Path, folder: &Path) -> GameResult<PathBuf> {
    let path = folder.join("unfinished.tmp");
    if path.try_exists()? {
        fs::remove_file(&path)?;
    }
    let source = open(database)?;
    let mut target = Connection::open(&path)?;
    copy_pages(&source, &mut target)?;
    super::storage::add_path_collation(&target)?;
    let state: String = target.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    if state != "ok" {
        drop(target);
        fs::remove_file(&path)?;
        return Err(format!("The database is damaged: {state}").into());
    }
    Ok(path)
}

fn copy_pages(source: &Connection, target: &mut Connection) -> GameResult<()> {
    let backup = Backup::new(source, target)?;
    for _ in 0..BUSY_RETRIES {
        if backup.step(-1)? == StepResult::Done {
            return Ok(());
        }
        std::thread::sleep(BUSY_WAIT);
    }
    Err("The database stayed in use".into())
}

fn open(database: &Path) -> GameResult<Connection> {
    Ok(Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::storage;

    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("primula-backup-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn database(&self) -> PathBuf {
            self.0.join("primula.sqlite3")
        }

        fn backup(&self, name: &str) -> PathBuf {
            self.0.join(FOLDER).join(name)
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(self.0.join(FOLDER))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn add_game(database: &Path, id: u32) {
        let (connection, _) = storage::open_existing_database(database).unwrap();
        connection
            .execute(
                "INSERT INTO games (game_id, executable_path, registered_window_title)
                 VALUES (?1, ?2, 'Game')",
                rusqlite::params![id.to_string(), format!(r"C:\Games\{id}\game.exe")],
            )
            .unwrap();
    }

    fn game_count(connection: &Connection) -> i64 {
        connection
            .query_row("SELECT COUNT(*) FROM games", [], |row| row.get(0))
            .unwrap()
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
    }

    #[test]
    fn days_with_changes_are_backed_up_and_the_oldest_are_removed() {
        let folder = TestFolder::new();
        let database = folder.database();
        storage::initialize_database_at(&database).unwrap();
        add_game(&database, 1);
        daily(&database, date(1)).unwrap();
        assert_eq!(folder.names(), ["primula-2026-01-01.sqlite3"]);

        // The first copy of a day stays, and a day without a change adds none.
        add_game(&database, 2);
        daily(&database, date(1)).unwrap();
        let first = folder.backup("primula-2026-01-01.sqlite3");
        let (connection, _) = storage::open_existing_database(&first).unwrap();
        assert_eq!(game_count(&connection), 1);
        drop(connection);
        daily(&database, date(2)).unwrap();
        daily(&database, date(3)).unwrap();
        assert_eq!(
            folder.names(),
            ["primula-2026-01-01.sqlite3", "primula-2026-01-02.sqlite3"]
        );

        fs::write(folder.backup("primula-own copy.sqlite3"), "kept").unwrap();
        for day in 4..=20 {
            add_game(&database, day);
            daily(&database, date(day)).unwrap();
        }
        let names = folder.names();
        assert_eq!(names.len(), KEPT_DAYS + 1);
        assert_eq!(names[0], "primula-2026-01-07.sqlite3");
        assert_eq!(names[KEPT_DAYS], "primula-own copy.sqlite3");

        // A backup opens as a database of its own.
        let last = folder.backup("primula-2026-01-20.sqlite3");
        let (connection, _) = storage::open_existing_database(&last).unwrap();
        assert_eq!(game_count(&connection), 19);
        drop(connection);
    }

    #[test]
    fn the_database_is_kept_before_its_schema_changes() {
        let folder = TestFolder::new();
        let database = folder.database();
        before_migration(&database, 2).unwrap();
        assert!(!folder.0.join(FOLDER).exists());

        let connection = Connection::open(&database).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE games (game_id TEXT); INSERT INTO games VALUES ('game');
                 PRAGMA user_version = 2;",
            )
            .unwrap();
        drop(connection);
        before_migration(&database, 2).unwrap();
        assert!(!folder.0.join(FOLDER).exists());

        before_migration(&database, 3).unwrap();
        assert_eq!(folder.names(), ["before-schema-3.sqlite3"]);
        let copy = open(&folder.backup("before-schema-3.sqlite3")).unwrap();
        assert_eq!(game_count(&copy), 1);
        drop(copy);
    }

    #[test]
    fn a_damaged_database_is_not_backed_up() {
        let folder = TestFolder::new();
        let database = folder.database();
        storage::initialize_database_at(&database).unwrap();
        for id in 0..200 {
            add_game(&database, id);
        }
        let mut bytes = fs::read(&database).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle..].fill(0x5a);
        fs::write(&database, bytes).unwrap();
        let error = daily(&database, date(1)).unwrap_err().to_string();
        assert!(!error.contains("collation"), "{error}");
        assert!(daily_backups(&folder.0.join(FOLDER)).unwrap().is_empty());
    }
}
