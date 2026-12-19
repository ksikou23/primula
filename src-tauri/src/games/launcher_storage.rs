use std::sync::atomic::AtomicBool;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use super::paths::{check_comparison, normalize_path};
use super::storage::{database_path, open_existing_database};
use super::{GameResult, provisional_storage};

#[derive(Clone, Debug)]
pub(super) struct SandboxieConfiguration {
    pub(super) box_name: Option<String>,
    pub(super) virtual_executable_path: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameSandboxieSettings {
    pub(crate) enabled: bool,
    pub(crate) box_name: Option<String>,
    pub(crate) virtual_executable_path: String,
}

fn validate(settings: &SandboxieConfiguration) -> GameResult<SandboxieConfiguration> {
    let box_name = match &settings.box_name {
        Some(name) => {
            let name = name.trim();
            if !crate::settings::valid_sandboxie_box_name(name) {
                return Err("Invalid Sandboxie box name".into());
            }
            Some(name.to_owned())
        }
        None => None,
    };
    Ok(SandboxieConfiguration {
        box_name,
        virtual_executable_path: normalize_path(&settings.virtual_executable_path)?,
    })
}

fn save_configuration(
    transaction: &Transaction<'_>,
    game_id: &str,
    settings: &SandboxieConfiguration,
) -> GameResult<()> {
    let settings = validate(settings)?;
    transaction.execute(
        "INSERT INTO game_sandboxie_settings (game_id, box_name, virtual_executable_path)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(game_id) DO UPDATE SET box_name = excluded.box_name,
             virtual_executable_path = excluded.virtual_executable_path",
        params![game_id, settings.box_name, settings.virtual_executable_path],
    )?;
    Ok(())
}

pub(super) fn insert_sandboxie(
    transaction: &Transaction<'_>,
    game_id: &str,
    settings: &SandboxieConfiguration,
) -> GameResult<()> {
    save_configuration(transaction, game_id, settings)?;
    transaction.execute(
        "INSERT INTO game_launcher_steps (game_id, position, launcher_type)
         SELECT ?1, COALESCE(MAX(position), -1) + 1, 'sandboxie'
         FROM game_launcher_steps WHERE game_id = ?1
         HAVING NOT EXISTS (
             SELECT 1 FROM game_launcher_steps WHERE game_id = ?1 AND launcher_type = 'sandboxie'
         )",
        [game_id],
    )?;
    Ok(())
}

#[derive(Debug, PartialEq)]
pub(super) enum ChangeResult {
    Changed,
    NotFound,
    /// Another game has the executable.
    Duplicate,
}

pub(super) fn change_executable_in(
    connection: &mut Connection,
    comparison_failed: &AtomicBool,
    game_id: &str,
    path: &str,
    virtual_path: &str,
) -> GameResult<ChangeResult> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(current) = read(&transaction, game_id)? else {
        return Ok(ChangeResult::NotFound);
    };
    let duplicate: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM games WHERE executable_path = ?1 AND game_id <> ?2)",
        [path, game_id],
        |row| row.get(0),
    )?;
    if duplicate {
        return Ok(ChangeResult::Duplicate);
    }
    transaction.execute(
        "UPDATE games SET executable_path = ?2 WHERE game_id = ?1",
        [game_id, path],
    )?;
    let settings = SandboxieConfiguration {
        box_name: current.box_name,
        virtual_executable_path: virtual_path.to_owned(),
    };
    save_configuration(&transaction, game_id, &settings)?;
    provisional_storage::hand_over(&transaction, path, game_id)?;
    check_comparison(comparison_failed)?;
    transaction.commit()?;
    Ok(ChangeResult::Changed)
}

/// Makes a game in a box another executable of the box, keeping all else about it.
pub(super) fn change_executable(
    app: &tauri::AppHandle,
    game_id: &str,
    path: &str,
    virtual_path: &str,
) -> GameResult<ChangeResult> {
    let (mut connection, comparison_failed) = open_existing_database(&database_path(app)?)?;
    change_executable_in(
        &mut connection,
        &comparison_failed,
        game_id,
        path,
        virtual_path,
    )
}

pub(super) fn read(
    connection: &Connection,
    game_id: &str,
) -> GameResult<Option<GameSandboxieSettings>> {
    let result = connection
        .query_row(
            "SELECT g.executable_path, s.box_name, s.virtual_executable_path,
                EXISTS(SELECT 1 FROM game_launcher_steps l
                       WHERE l.game_id = g.game_id AND l.launcher_type = 'sandboxie')
         FROM games g
         LEFT JOIN game_sandboxie_settings s ON s.game_id = g.game_id
         WHERE g.game_id = ?1",
            [game_id],
            |row| {
                let path: String = row.get(0)?;
                let box_name: Option<String> = row.get(1)?;
                let virtual_path: Option<String> = row.get(2)?;
                let enabled: bool = row.get(3)?;
                Ok((path, box_name, virtual_path, enabled))
            },
        )
        .optional()?;
    let Some((path, box_name, virtual_path, enabled)) = result else {
        return Ok(None);
    };
    if enabled && virtual_path.is_none() {
        return Err("Sandboxie launcher settings are missing".into());
    }
    let settings = validate(&SandboxieConfiguration {
        box_name,
        virtual_executable_path: virtual_path.unwrap_or(path),
    })?;
    Ok(Some(GameSandboxieSettings {
        enabled,
        box_name: settings.box_name,
        virtual_executable_path: settings.virtual_executable_path,
    }))
}

pub(super) fn get(
    app: &tauri::AppHandle,
    game_id: &str,
) -> GameResult<Option<GameSandboxieSettings>> {
    let (connection, _) = open_existing_database(&database_path(app)?)?;
    read(&connection, game_id)
}

pub(super) fn steps(app: &tauri::AppHandle, game_id: &str) -> GameResult<Vec<String>> {
    let (connection, _) = open_existing_database(&database_path(app)?)?;
    let mut statement = connection.prepare(
        "SELECT launcher_type FROM game_launcher_steps WHERE game_id = ?1 ORDER BY position",
    )?;
    let steps = statement
        .query_map([game_id], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    Ok(steps)
}

/// The games launched in Sandboxie, with the box each names, or `None` for the default box.
pub(super) fn sandboxie_games(app: &tauri::AppHandle) -> GameResult<Vec<(String, Option<String>)>> {
    let (connection, _) = open_existing_database(&database_path(app)?)?;
    let mut statement = connection.prepare(
        "SELECT s.game_id, s.box_name FROM game_sandboxie_settings s
         JOIN game_launcher_steps l ON l.game_id = s.game_id AND l.launcher_type = 'sandboxie'
         ORDER BY s.game_id",
    )?;
    let games = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(games)
}

#[derive(Debug, PartialEq)]
pub(super) enum SetResult {
    Updated,
    NotFound,
    Changed,
}

fn set_in_database(
    connection: &mut Connection,
    game_id: &str,
    enabled: bool,
    settings: &SandboxieConfiguration,
    expected_enabled: bool,
) -> GameResult<SetResult> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(current) = read(&transaction, game_id)? else {
        return Ok(SetResult::NotFound);
    };
    if current.enabled != expected_enabled {
        return Ok(SetResult::Changed);
    }
    if enabled {
        insert_sandboxie(&transaction, game_id, settings)?;
    } else {
        save_configuration(&transaction, game_id, settings)?;
        transaction.execute(
            "DELETE FROM game_launcher_steps WHERE game_id = ?1 AND launcher_type = 'sandboxie'",
            [game_id],
        )?;
    }
    transaction.commit()?;
    Ok(SetResult::Updated)
}

pub(super) fn set(
    app: &tauri::AppHandle,
    game_id: &str,
    enabled: bool,
    settings: &SandboxieConfiguration,
    expected_enabled: bool,
) -> GameResult<SetResult> {
    let (mut connection, _) = open_existing_database(&database_path(app)?)?;
    set_in_database(
        &mut connection,
        game_id,
        enabled,
        settings,
        expected_enabled,
    )
}

pub(super) fn enable_if_disabled(
    app: &tauri::AppHandle,
    game_id: &str,
    settings: &SandboxieConfiguration,
) -> GameResult<bool> {
    let (mut connection, _) = open_existing_database(&database_path(app)?)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(current) = read(&transaction, game_id)? else {
        return Ok(false);
    };
    if current.enabled {
        return Ok(false);
    }
    insert_sandboxie(&transaction, game_id, settings)?;
    transaction.commit()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::storage::prepare_connection;
    use super::*;

    fn database() -> Connection {
        let (db, _) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
        db.execute(
            "INSERT INTO games (game_id, executable_path, registered_window_title)
             VALUES ('game', 'C:\\Games\\game.exe', 'Game')",
            [],
        )
        .unwrap();
        db
    }

    #[test]
    fn disabling_keeps_settings_and_enabling_does_not_duplicate_steps() {
        let mut db = database();
        let settings = SandboxieConfiguration {
            box_name: Some(" BoxA ".into()),
            virtual_executable_path: r"C:\Games\game.exe".into(),
        };
        assert_eq!(
            set_in_database(&mut db, "game", true, &settings, false).unwrap(),
            SetResult::Updated
        );
        assert_eq!(
            set_in_database(&mut db, "game", true, &settings, true).unwrap(),
            SetResult::Updated
        );
        let active = read(&db, "game").unwrap().unwrap();
        assert!(active.enabled);
        assert_eq!(active.box_name.as_deref(), Some("BoxA"));
        assert_eq!(
            set_in_database(&mut db, "game", false, &settings, true).unwrap(),
            SetResult::Updated
        );
        let inactive = read(&db, "game").unwrap().unwrap();
        assert!(!inactive.enabled);
        assert_eq!(inactive.box_name.as_deref(), Some("BoxA"));
        assert_eq!(inactive.virtual_executable_path, r"C:\Games\game.exe");
    }

    #[test]
    fn invalid_configuration_does_not_change_existing_settings() {
        let mut db = database();
        let settings = SandboxieConfiguration {
            box_name: None,
            virtual_executable_path: r"C:\Games\game.exe".into(),
        };
        set_in_database(&mut db, "game", true, &settings, false).unwrap();
        let invalid = SandboxieConfiguration {
            box_name: Some(" ".into()),
            virtual_executable_path: "relative.exe".into(),
        };
        assert!(set_in_database(&mut db, "game", true, &invalid, true).is_err());
        let current = read(&db, "game").unwrap().unwrap();
        assert!(current.enabled);
        assert_eq!(current.box_name, None);
        assert_eq!(
            set_in_database(&mut db, "missing", false, &settings, false).unwrap(),
            SetResult::NotFound
        );
    }

    #[test]
    fn editing_disabled_settings_keeps_launcher_disabled() {
        let mut db = database();
        let settings = SandboxieConfiguration {
            box_name: Some("OtherBox".into()),
            virtual_executable_path: r"C:\Games\other.exe".into(),
        };
        assert_eq!(
            set_in_database(&mut db, "game", false, &settings, false).unwrap(),
            SetResult::Updated
        );
        let saved = read(&db, "game").unwrap().unwrap();
        assert!(!saved.enabled);
        assert_eq!(saved.box_name.as_deref(), Some("OtherBox"));
        assert_eq!(saved.virtual_executable_path, r"C:\Games\other.exe");
        let invalid = SandboxieConfiguration {
            box_name: Some(" ".into()),
            virtual_executable_path: r"C:\Games\game.exe".into(),
        };
        assert!(set_in_database(&mut db, "game", false, &invalid, false).is_err());
        assert_eq!(
            read(&db, "game").unwrap().unwrap().box_name.as_deref(),
            Some("OtherBox")
        );
    }

    #[test]
    fn stale_disabled_edit_cannot_disable_a_newly_enabled_launcher() {
        let mut db = database();
        let settings = SandboxieConfiguration {
            box_name: Some("BoxA".into()),
            virtual_executable_path: r"C:\Games\game.exe".into(),
        };
        assert_eq!(
            set_in_database(&mut db, "game", true, &settings, false).unwrap(),
            SetResult::Updated
        );
        let stale = SandboxieConfiguration {
            box_name: Some("OldBox".into()),
            virtual_executable_path: r"C:\Games\old.exe".into(),
        };
        assert_eq!(
            set_in_database(&mut db, "game", false, &stale, false).unwrap(),
            SetResult::Changed
        );
        let saved = read(&db, "game").unwrap().unwrap();
        assert!(saved.enabled);
        assert_eq!(saved.box_name.as_deref(), Some("BoxA"));
    }

    #[test]
    fn missing_sandboxie_settings_is_not_a_normal_launch() {
        let db = database();
        db.execute(
            "INSERT INTO game_launcher_steps VALUES ('game', 0, 'sandboxie')",
            [],
        )
        .unwrap();
        assert!(read(&db, "game").is_err());
    }
}
