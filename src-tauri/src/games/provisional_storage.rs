//! Games found while running that the user has not confirmed yet, and the executables found to be
//! no games. Provisional games are kept apart from the registered ones, so that nothing but
//! playtime treats them as games, and take their ID and playtime along once registered.

use std::cmp::Ordering;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use super::launcher_storage::SandboxieConfiguration;
use super::paths::{check_comparison, compare_paths};
use super::playtime_storage::add_playtime;
use super::storage::{database_path, insert_game, open_existing_database, registered_title};
use super::{Game, GameResult, LastPlayedUpdate, PlaytimeGame, PlaytimeMode, PlaytimeUpdate};

pub(super) const PROVISIONAL_SCHEMA: &str = "
CREATE TABLE provisional_games (
    game_id TEXT PRIMARY KEY NOT NULL,
    executable_path TEXT NOT NULL COLLATE WINDOWS_PATH UNIQUE,
    title TEXT NOT NULL,
    engine TEXT,
    title_match TEXT CHECK (title_match IN ('window', 'installation')),
    detected_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_played_at TEXT,
    sandboxie_box_name TEXT,
    sandboxie_executable_path TEXT,
    sandboxie_unverified INTEGER NOT NULL DEFAULT 0 CHECK (sandboxie_unverified IN (0, 1))
);
CREATE TABLE provisional_daily_playtimes (
    game_id TEXT NOT NULL,
    local_date TEXT NOT NULL,
    playtime_seconds INTEGER NOT NULL DEFAULT 0 CHECK (playtime_seconds >= 0),
    activity_minutes BLOB NOT NULL
        CHECK (typeof(activity_minutes) = 'blob' AND length(activity_minutes) = 180),
    PRIMARY KEY (game_id, local_date),
    FOREIGN KEY (game_id) REFERENCES provisional_games(game_id) ON DELETE CASCADE
);
CREATE TABLE detection_exclusions (
    executable_path TEXT PRIMARY KEY NOT NULL COLLATE WINDOWS_PATH,
    excluded_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);";

/// What named the game as one in the game list searched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TitleMatch {
    Window,
    Installation,
}

impl TitleMatch {
    fn as_str(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Installation => "installation",
        }
    }
}

pub(super) struct Detection {
    /// As `normalize_path` returns it.
    pub(super) executable_path: String,
    pub(super) title: String,
    pub(super) engine: Option<&'static str>,
    pub(super) title_match: Option<TitleMatch>,
    /// The sandbox the game ran in, or an error when that could not be found out.
    pub(super) sandboxie: Result<Option<SandboxieConfiguration>, String>,
}

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProvisionalGame {
    game_id: String,
    title: String,
    executable_path: String,
    engine: Option<String>,
    title_match: Option<String>,
    total_seconds: u64,
}

fn folder(path: &str) -> Option<&str> {
    Path::new(path).parent()?.to_str()
}

/// Whether the executable needs no detection: it is registered, found already or no game, or a
/// game in the same folder is registered or found, which the executable then belongs to.
fn is_known(
    connection: &Connection,
    comparison_failed: &AtomicBool,
    path: &str,
) -> GameResult<bool> {
    let excluded: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM detection_exclusions WHERE executable_path = ?1)",
        [path],
        |row| row.get(0),
    )?;
    check_comparison(comparison_failed)?;
    if excluded {
        return Ok(true);
    }
    let own = folder(path).ok_or("Executable path has no folder")?;
    let mut statement = connection.prepare(
        "SELECT executable_path FROM games UNION ALL SELECT executable_path FROM provisional_games",
    )?;
    let paths = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let known = paths.iter().any(|path| {
        folder(path)
            .is_some_and(|folder| compare_paths(folder, own, comparison_failed) == Ordering::Equal)
    });
    check_comparison(comparison_failed)?;
    Ok(known)
}

pub(super) fn known(app: &tauri::AppHandle, path: &str) -> GameResult<bool> {
    let (connection, comparison_failed) = open_existing_database(&database_path(app)?)?;
    is_known(&connection, &comparison_failed, path)
}

/// Adds the game and returns its ID, unless the executable has become known since it was looked
/// at.
fn insert_provisional(
    connection: &mut Connection,
    comparison_failed: &AtomicBool,
    detection: &Detection,
) -> GameResult<Option<String>> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if is_known(&transaction, comparison_failed, &detection.executable_path)? {
        return Ok(None);
    }
    let id = uuid::Uuid::new_v4().to_string();
    let sandboxie = detection.sandboxie.as_ref().ok().and_then(Option::as_ref);
    transaction.execute(
        "INSERT INTO provisional_games (game_id, executable_path, title, engine, title_match,
             sandboxie_box_name, sandboxie_executable_path, sandboxie_unverified)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            detection.executable_path,
            detection.title,
            detection.engine,
            detection.title_match.map(TitleMatch::as_str),
            sandboxie.and_then(|settings| settings.box_name.as_deref()),
            sandboxie.map(|settings| settings.virtual_executable_path.as_str()),
            detection.sandboxie.is_err(),
        ],
    )?;
    check_comparison(comparison_failed)?;
    transaction.commit()?;
    Ok(Some(id))
}

pub(super) fn add(app: &tauri::AppHandle, detection: &Detection) -> GameResult<Option<String>> {
    let (mut connection, comparison_failed) = open_existing_database(&database_path(app)?)?;
    insert_provisional(&mut connection, &comparison_failed, detection)
}

fn read(connection: &Connection) -> GameResult<Vec<ProvisionalGame>> {
    let mut statement = connection.prepare(
        "SELECT game_id, title, executable_path, engine, title_match,
                COALESCE((SELECT SUM(playtime_seconds) FROM provisional_daily_playtimes p
                          WHERE p.game_id = g.game_id), 0)
         FROM provisional_games g ORDER BY detected_at DESC, rowid DESC",
    )?;
    let rows = statement.query_map([], |row| {
        let seconds: i64 = row.get(5)?;
        Ok(ProvisionalGame {
            game_id: row.get(0)?,
            title: row.get(1)?,
            executable_path: row.get(2)?,
            engine: row.get(3)?,
            title_match: row.get(4)?,
            total_seconds: u64::try_from(seconds)
                .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(5, seconds))?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub(super) fn list(app: &tauri::AppHandle) -> GameResult<Vec<ProvisionalGame>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    read(&open_existing_database(&path)?.0)
}

/// The games as the monitor looks for them among the running processes.
pub(super) fn read_for_monitor(connection: &Connection) -> GameResult<Vec<Game>> {
    Ok(read(connection)?
        .into_iter()
        .map(|game| Game {
            game_id: game.game_id,
            title: Some(game.title),
            executable_path: game.executable_path,
            linked_id: None,
            registered_at: String::new(),
        })
        .collect())
}

/// The games as their playtime is counted.
pub(super) fn read_playtime_games(connection: &Connection) -> GameResult<Vec<PlaytimeGame>> {
    Ok(read(connection)?
        .into_iter()
        .map(|game| PlaytimeGame {
            game_id: game.game_id,
            executable_path: game.executable_path,
            mode: PlaytimeMode::Inherit,
            total_seconds: game.total_seconds,
            provisional: true,
        })
        .collect())
}

/// Changes the title, unless the user has confirmed or dismissed the game. Returns whether the
/// game is still there.
fn update_title(
    connection: &Connection,
    game_id: &str,
    title: &str,
    title_match: Option<TitleMatch>,
) -> GameResult<bool> {
    let updated = connection.execute(
        "UPDATE provisional_games SET title = ?2, title_match = ?3 WHERE game_id = ?1",
        params![game_id, title, title_match.map(TitleMatch::as_str)],
    )?;
    Ok(updated > 0)
}

pub(super) fn set_title(
    app: &tauri::AppHandle,
    game_id: &str,
    title: &str,
    title_match: Option<TitleMatch>,
) -> GameResult<bool> {
    let (connection, _) = open_existing_database(&database_path(app)?)?;
    update_title(&connection, game_id, title, title_match)
}

enum Confirmation {
    Registered(String),
    /// Whether the game runs in a sandbox is unknown, and the user has not accepted that.
    SandboxieUnverified,
    Duplicate,
    NotFound,
}

fn confirm_in(
    connection: &mut Connection,
    comparison_failed: &AtomicBool,
    game_id: &str,
    title: &str,
    allow_unverified: bool,
) -> GameResult<Confirmation> {
    let game: Option<(String, Option<String>, Option<String>, bool)> = connection
        .query_row(
            "SELECT executable_path, sandboxie_box_name, sandboxie_executable_path,
                    sandboxie_unverified
             FROM provisional_games WHERE game_id = ?1",
            [game_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((path, box_name, virtual_path, unverified)) = game else {
        return Ok(Confirmation::NotFound);
    };
    if unverified && !allow_unverified {
        return Ok(Confirmation::SandboxieUnverified);
    }
    let sandboxie = virtual_path.map(|virtual_executable_path| SandboxieConfiguration {
        box_name,
        virtual_executable_path,
    });
    let id = insert_game(
        connection,
        comparison_failed,
        &path,
        title,
        sandboxie.as_ref(),
    )?;
    Ok(id.map_or(Confirmation::Duplicate, Confirmation::Registered))
}

/// Registers the game under the title.
pub(super) fn confirm(
    app: &tauri::AppHandle,
    game_id: &str,
    title: &str,
    allow_unverified: bool,
) -> Result<String, String> {
    if registered_title(title).is_empty() {
        return Err("invalid_title".to_owned());
    }
    let result = (|| {
        let (mut connection, comparison_failed) = open_existing_database(&database_path(app)?)?;
        confirm_in(
            &mut connection,
            &comparison_failed,
            game_id,
            title,
            allow_unverified,
        )
    })();
    match result {
        Ok(Confirmation::Registered(id)) => Ok(id),
        Ok(Confirmation::SandboxieUnverified) => Err("sandboxie_detection_error".to_owned()),
        Ok(Confirmation::Duplicate) => Err("duplicate".to_owned()),
        Ok(Confirmation::NotFound) => Err("not_found".to_owned()),
        Err(error) => {
            eprintln!("Failed to register a provisional game: {error}");
            Err("database_error".to_owned())
        }
    }
}

/// The ID the executable is provisionally registered with.
pub(super) fn id_at(transaction: &Transaction<'_>, path: &str) -> GameResult<Option<String>> {
    Ok(transaction
        .query_row(
            "SELECT game_id FROM provisional_games WHERE executable_path = ?1",
            [path],
            |row| row.get(0),
        )
        .optional()?)
}

/// Moves the playtime to the game now registered with the same ID, and forgets that the
/// executable was no game.
pub(super) fn complete_registration(
    transaction: &Transaction<'_>,
    game_id: &str,
    path: &str,
) -> GameResult<()> {
    transaction.execute(
        "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds, activity_minutes)
         SELECT game_id, local_date, playtime_seconds, activity_minutes
         FROM provisional_daily_playtimes WHERE game_id = ?1",
        [game_id],
    )?;
    transaction.execute(
        "UPDATE games SET last_played_at =
             (SELECT last_played_at FROM provisional_games WHERE game_id = ?1)
         WHERE game_id = ?1",
        [game_id],
    )?;
    transaction.execute(
        "DELETE FROM provisional_games WHERE game_id = ?1",
        [game_id],
    )?;
    transaction.execute(
        "DELETE FROM detection_exclusions WHERE executable_path = ?1",
        [path],
    )?;
    Ok(())
}

/// Adds the playtime of what is provisionally registered at the path, if anything, to a game that
/// takes the executable over, and forgets that the executable was no game.
pub(super) fn hand_over(
    transaction: &Transaction<'_>,
    path: &str,
    game_id: &str,
) -> GameResult<()> {
    if let Some(id) = id_at(transaction, path)? {
        let updates = transaction
            .prepare(
                "SELECT local_date, playtime_seconds, activity_minutes
                 FROM provisional_daily_playtimes WHERE game_id = ?1",
            )?
            .query_map([&id], |row| {
                Ok(PlaytimeUpdate {
                    game_id: game_id.to_owned(),
                    local_date: row.get(0)?,
                    seconds: row.get(1)?,
                    activity_minutes: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let timestamp: Option<String> = transaction.query_row(
            "SELECT last_played_at FROM provisional_games WHERE game_id = ?1",
            [&id],
            |row| row.get(0),
        )?;
        let last_played: Vec<_> = timestamp
            .map(|timestamp| LastPlayedUpdate {
                game_id: game_id.to_owned(),
                timestamp,
            })
            .into_iter()
            .collect();
        add_playtime(transaction, &updates, &last_played)?;
        transaction.execute("DELETE FROM provisional_games WHERE game_id = ?1", [&id])?;
    }
    transaction.execute(
        "DELETE FROM detection_exclusions WHERE executable_path = ?1",
        [path],
    )?;
    Ok(())
}

/// Keeps a registered game that is about to be deleted from being found again.
pub(super) fn exclude_registered(transaction: &Transaction<'_>, game_id: &str) -> GameResult<()> {
    transaction.execute(
        "INSERT OR IGNORE INTO detection_exclusions (executable_path)
         SELECT executable_path FROM games WHERE game_id = ?1",
        [game_id],
    )?;
    Ok(())
}

fn dismiss_in(
    connection: &mut Connection,
    comparison_failed: &AtomicBool,
    game_id: &str,
) -> GameResult<bool> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute(
        "INSERT OR IGNORE INTO detection_exclusions (executable_path)
         SELECT executable_path FROM provisional_games WHERE game_id = ?1",
        [game_id],
    )?;
    let removed = transaction.execute(
        "DELETE FROM provisional_games WHERE game_id = ?1",
        [game_id],
    )? > 0;
    check_comparison(comparison_failed)?;
    transaction.commit()?;
    Ok(removed)
}

/// Deletes the game with its playtime, and keeps its executable from being found again.
pub(super) fn dismiss(app: &tauri::AppHandle, game_id: &str) -> GameResult<bool> {
    let (mut connection, comparison_failed) = open_existing_database(&database_path(app)?)?;
    dismiss_in(&mut connection, &comparison_failed, game_id)
}

fn read_exclusions(connection: &Connection) -> GameResult<Vec<String>> {
    let mut statement = connection.prepare(
        "SELECT executable_path FROM detection_exclusions ORDER BY excluded_at DESC, rowid DESC",
    )?;
    let paths = statement.query_map([], |row| row.get(0))?;
    Ok(paths.collect::<Result<Vec<_>, _>>()?)
}

pub(super) fn exclusions(app: &tauri::AppHandle) -> GameResult<Vec<String>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    read_exclusions(&open_existing_database(&path)?.0)
}

pub(super) fn remove_exclusion(app: &tauri::AppHandle, path: &str) -> GameResult<()> {
    let (connection, comparison_failed) = open_existing_database(&database_path(app)?)?;
    connection.execute(
        "DELETE FROM detection_exclusions WHERE executable_path = ?1",
        [path],
    )?;
    check_comparison(&comparison_failed)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::playtime_storage::write_playtime;
    use super::super::storage::{prepare_connection, read_games, remove_game};
    use super::super::{ACTIVITY_BITMAP_BYTES, LastPlayedUpdate, PlaytimeUpdate};
    use super::*;

    const PATH: &str = r"C:\Games\Title\game.exe";

    fn database() -> (Connection, Arc<AtomicBool>) {
        prepare_connection(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn detection(path: &str) -> Detection {
        Detection {
            executable_path: path.to_owned(),
            title: "タイトル".to_owned(),
            engine: Some("Engine"),
            title_match: Some(TitleMatch::Window),
            sandboxie: Ok(None),
        }
    }

    fn play(connection: &mut Connection, game_id: &str, seconds: i64) {
        write_playtime(
            connection,
            &[PlaytimeUpdate {
                game_id: game_id.to_owned(),
                local_date: "2026-01-02".to_owned(),
                seconds,
                activity_minutes: [1; ACTIVITY_BITMAP_BYTES],
            }],
            &[LastPlayedUpdate {
                game_id: game_id.to_owned(),
                timestamp: "2026-01-02T03:04:05Z".to_owned(),
            }],
        )
        .unwrap();
    }

    fn recorded(connection: &Connection) -> (String, i64, Option<String>) {
        connection
            .query_row(
                "SELECT g.game_id, p.playtime_seconds, g.last_played_at
                 FROM games g JOIN daily_playtimes p ON p.game_id = g.game_id",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    }

    fn rows(connection: &Connection, table: &str) -> i64 {
        connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    #[test]
    fn confirming_takes_the_id_and_playtime_along() {
        let (mut db, failed) = database();
        let id = insert_provisional(&mut db, &failed, &detection(PATH))
            .unwrap()
            .unwrap();
        play(&mut db, &id, 90);
        play(&mut db, &id, 30);
        assert_eq!(read(&db).unwrap()[0].total_seconds, 120);
        assert!(read_games(&db).unwrap().is_empty());
        let Confirmation::Registered(registered) =
            confirm_in(&mut db, &failed, &id, "正しいタイトル", false).unwrap()
        else {
            panic!("not registered");
        };
        assert_eq!(registered, id);
        let games = read_games(&db).unwrap();
        assert_eq!(games[0].title.as_deref(), Some("正しいタイトル"));
        assert_eq!(
            recorded(&db),
            (id.clone(), 120, Some("2026-01-02T03:04:05Z".to_owned()))
        );
        assert_eq!(rows(&db, "provisional_games"), 0);
        assert_eq!(rows(&db, "provisional_daily_playtimes"), 0);
        // Playtime still to be saved goes to the registered game.
        play(&mut db, &id, 5);
        assert_eq!(recorded(&db).1, 125);
        assert!(matches!(
            confirm_in(&mut db, &failed, &id, "タイトル", false).unwrap(),
            Confirmation::NotFound
        ));
    }

    #[test]
    fn titles_found_later_do_not_change_confirmed_games() {
        let (mut db, failed) = database();
        let id = insert_provisional(&mut db, &failed, &detection(PATH))
            .unwrap()
            .unwrap();
        assert!(update_title(&db, &id, "後の名前", None).unwrap());
        let games = read(&db).unwrap();
        assert_eq!(games[0].title, "後の名前");
        assert_eq!(games[0].title_match, None);
        confirm_in(&mut db, &failed, &id, "入力した名前", false).unwrap();
        assert!(!update_title(&db, &id, "さらに後の名前", None).unwrap());
        assert_eq!(
            read_games(&db).unwrap()[0].title.as_deref(),
            Some("入力した名前")
        );
    }

    #[test]
    fn registering_another_way_takes_over_the_provisional_game() {
        let (mut db, failed) = database();
        insert_provisional(&mut db, &failed, &detection(PATH)).unwrap();
        let id = read(&db).unwrap()[0].game_id.clone();
        play(&mut db, &id, 60);
        let registered = insert_game(&mut db, &failed, &PATH.to_uppercase(), "タイトル", None)
            .unwrap()
            .unwrap();
        assert_eq!(registered, id);
        assert_eq!(recorded(&db).1, 60);
        assert!(read(&db).unwrap().is_empty());
    }

    #[test]
    fn changing_the_executable_keeps_the_game_and_takes_over_what_was_found_there() {
        use super::super::launcher_storage::{
            ChangeResult, SandboxieConfiguration, change_executable_in, read as get_in,
        };

        const RIGHT: &str = r"C:\Box\drive\C\Games\Title\game.exe";
        const VIRTUAL: &str = r"C:\Games\Title\game.exe";
        let (mut db, failed) = database();
        let found = insert_provisional(&mut db, &failed, &detection(RIGHT))
            .unwrap()
            .unwrap();
        play(&mut db, &found, 60);
        let configuration = |path: &str| SandboxieConfiguration {
            box_name: Some("BoxA".to_owned()),
            virtual_executable_path: path.to_owned(),
        };
        let wrong = r"C:\Box\drive\C\Games\Title\config.exe";
        let id = insert_game(
            &mut db,
            &failed,
            wrong,
            "Game",
            Some(&configuration(r"C:\Games\Title\config.exe")),
        )
        .unwrap()
        .unwrap();
        play(&mut db, &id, 30);

        assert_eq!(
            change_executable_in(&mut db, &failed, &id, RIGHT, VIRTUAL).unwrap(),
            ChangeResult::Changed
        );
        assert_eq!(
            recorded(&db),
            (id.clone(), 90, Some("2026-01-02T03:04:05Z".to_owned()))
        );
        assert_eq!(rows(&db, "provisional_games"), 0);
        let path: String = db
            .query_row("SELECT executable_path FROM games", [], |row| row.get(0))
            .unwrap();
        assert_eq!(path, RIGHT);
        let settings = get_in(&db, &id).unwrap().unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.box_name.as_deref(), Some("BoxA"));
        assert_eq!(settings.virtual_executable_path, VIRTUAL);

        // An executable another game has is refused, and nothing changes.
        insert_game(&mut db, &failed, wrong, "Other", None)
            .unwrap()
            .unwrap();
        assert_eq!(
            change_executable_in(&mut db, &failed, &id, wrong, "C:\\x.exe").unwrap(),
            ChangeResult::Duplicate
        );
        assert_eq!(
            get_in(&db, &id).unwrap().unwrap().virtual_executable_path,
            VIRTUAL
        );
    }

    #[test]
    fn dismissed_and_deleted_games_are_not_found_again_until_allowed() {
        let (mut db, failed) = database();
        insert_provisional(&mut db, &failed, &detection(PATH)).unwrap();
        let id = read(&db).unwrap()[0].game_id.clone();
        play(&mut db, &id, 60);
        assert!(dismiss_in(&mut db, &failed, &id).unwrap());
        assert!(!dismiss_in(&mut db, &failed, &id).unwrap());
        assert_eq!(rows(&db, "provisional_daily_playtimes"), 0);
        assert_eq!(read_exclusions(&db).unwrap(), [PATH]);
        assert_eq!(
            insert_provisional(&mut db, &failed, &detection(&PATH.to_lowercase())).unwrap(),
            None
        );
        // Registering by hand allows the executable again, and deleting excludes it.
        let registered = insert_game(&mut db, &failed, PATH, "タイトル", None)
            .unwrap()
            .unwrap();
        assert!(read_exclusions(&db).unwrap().is_empty());
        assert!(remove_game(&mut db, &failed, &registered).unwrap());
        assert_eq!(read_exclusions(&db).unwrap(), [PATH]);
        assert!(is_known(&db, &failed, PATH).unwrap());
    }

    #[test]
    fn executables_beside_a_game_belong_to_it() {
        let (mut db, failed) = database();
        insert_provisional(&mut db, &failed, &detection(PATH)).unwrap();
        assert!(is_known(&db, &failed, r"c:\games\title\other.exe").unwrap());
        assert!(!is_known(&db, &failed, r"C:\Games\Title2\game.exe").unwrap());
        let id = read(&db).unwrap()[0].game_id.clone();
        dismiss_in(&mut db, &failed, &id).unwrap();
        assert!(!is_known(&db, &failed, r"C:\Games\Title\other.exe").unwrap());
    }

    #[test]
    fn the_sandbox_is_kept_and_must_be_accepted_when_unknown() {
        let (mut db, failed) = database();
        let mut found = detection(PATH);
        found.sandboxie = Ok(Some(SandboxieConfiguration {
            box_name: Some("BoxA".into()),
            virtual_executable_path: PATH.to_owned(),
        }));
        insert_provisional(&mut db, &failed, &found).unwrap();
        let mut unknown = detection(r"C:\Games\Other\game.exe");
        unknown.sandboxie = Err("failed".to_owned());
        insert_provisional(&mut db, &failed, &unknown).unwrap();
        let games = read(&db).unwrap();
        let id = |path: &str| {
            let game = games.iter().find(|game| game.executable_path == path);
            game.unwrap().game_id.clone()
        };
        confirm_in(&mut db, &failed, &id(PATH), "タイトル", false).unwrap();
        let box_name: String = db
            .query_row("SELECT box_name FROM game_sandboxie_settings", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(box_name, "BoxA");
        let other = id(&unknown.executable_path);
        assert!(matches!(
            confirm_in(&mut db, &failed, &other, "タイトル", false).unwrap(),
            Confirmation::SandboxieUnverified
        ));
        assert!(matches!(
            confirm_in(&mut db, &failed, &other, "タイトル", true).unwrap(),
            Confirmation::Registered(_)
        ));
        assert_eq!(rows(&db, "game_sandboxie_settings"), 1);
    }
}
