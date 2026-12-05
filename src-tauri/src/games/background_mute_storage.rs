use std::collections::HashSet;
use std::path::Path;

use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use super::GameResult as StorageResult;
use super::storage::{database_path, open_audio_database, open_existing_database, read_games};
use super::{BackgroundMuteGame, GameBackgroundMuteOverride};

fn read_overrides(connection: &Connection) -> StorageResult<Vec<GameBackgroundMuteOverride>> {
    let mut statement = connection.prepare(
        "SELECT games.game_id, enabled.enabled, delay.delay_seconds
         FROM games
         LEFT JOIN game_background_mute_enabled_overrides AS enabled
           ON enabled.game_id = games.game_id
         LEFT JOIN game_background_mute_delay_overrides AS delay
           ON delay.game_id = games.game_id
         ORDER BY games.game_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(GameBackgroundMuteOverride {
            game_id: row.get(0)?,
            enabled: row.get(1)?,
            delay_seconds: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn read_audio_games(
    connection: &Connection,
    global_enabled: bool,
    global_delay_seconds: u8,
) -> StorageResult<Vec<BackgroundMuteGame>> {
    let mut statement = connection.prepare(
        "SELECT games.game_id, games.executable_path,
                COALESCE(enabled.enabled, ?1), COALESCE(delay.delay_seconds, ?2)
         FROM games
         LEFT JOIN game_background_mute_enabled_overrides AS enabled
           ON enabled.game_id = games.game_id
         LEFT JOIN game_background_mute_delay_overrides AS delay
           ON delay.game_id = games.game_id
         ORDER BY games.game_id",
    )?;
    let rows = statement.query_map(params![global_enabled, global_delay_seconds], |row| {
        Ok(BackgroundMuteGame {
            game_id: row.get(0)?,
            executable_path: row.get(1)?,
            enabled: row.get(2)?,
            delay_seconds: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub(super) fn overrides(app: &tauri::AppHandle) -> StorageResult<Vec<GameBackgroundMuteOverride>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let (connection, _) = open_existing_database(&path)?;
    read_overrides(&connection)
}

pub(super) fn audio_games(
    app: &tauri::AppHandle,
    global_enabled: bool,
    global_delay_seconds: u8,
) -> StorageResult<Vec<BackgroundMuteGame>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let (connection, _) = open_audio_database(&path)?;
    read_audio_games(&connection, global_enabled, global_delay_seconds)
}

/// Games launched in Sandboxie, whose volume Windows does not remember between launches.
pub(super) fn sandboxed_game_ids(app: &tauri::AppHandle) -> StorageResult<HashSet<String>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(HashSet::new());
    }
    let (connection, _) = open_audio_database(&path)?;
    read_sandboxed_game_ids(&connection)
}

fn read_sandboxed_game_ids(connection: &Connection) -> StorageResult<HashSet<String>> {
    // Databases created before Sandboxie support have no such table.
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'game_sandboxie_settings')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(HashSet::new());
    }
    let mut statement = connection.prepare("SELECT game_id FROM game_sandboxie_settings")?;
    let rows = statement.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<Result<HashSet<String>, _>>()?)
}

pub(super) fn audio_game_title(
    app: &tauri::AppHandle,
    game_id: &str,
) -> StorageResult<Option<String>> {
    audio_game_title_at(&database_path(app)?, game_id)
}

fn audio_game_title_at(path: &Path, game_id: &str) -> StorageResult<Option<String>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let (connection, _) = open_audio_database(path)?;
    Ok(read_games(&connection)?
        .into_iter()
        .find(|game| game.game_id == game_id)
        .and_then(|game| game.title))
}

fn game_exists(transaction: &Transaction<'_>, game_id: &str) -> StorageResult<bool> {
    Ok(transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM games WHERE game_id = ?1)",
        [game_id],
        |row| row.get(0),
    )?)
}

pub(super) fn set_enabled_override(
    app: &tauri::AppHandle,
    game_id: &str,
    enabled: Option<bool>,
) -> StorageResult<bool> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(false);
    }
    let (mut connection, _) = open_existing_database(&path)?;
    set_enabled_override_in_database(&mut connection, game_id, enabled)
}

fn set_enabled_override_in_database(
    connection: &mut Connection,
    game_id: &str,
    enabled: Option<bool>,
) -> StorageResult<bool> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !game_exists(&transaction, game_id)? {
        return Ok(false);
    }
    if let Some(enabled) = enabled {
        transaction.execute(
            "INSERT INTO game_background_mute_enabled_overrides (game_id, enabled)
             VALUES (?1, ?2)
             ON CONFLICT(game_id) DO UPDATE SET enabled = excluded.enabled",
            params![game_id, enabled],
        )?;
    } else {
        transaction.execute(
            "DELETE FROM game_background_mute_enabled_overrides WHERE game_id = ?1",
            [game_id],
        )?;
    }
    transaction.commit()?;
    Ok(true)
}

pub(super) fn set_delay_override(
    app: &tauri::AppHandle,
    game_id: &str,
    delay_seconds: Option<u8>,
) -> StorageResult<bool> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(false);
    }
    let (mut connection, _) = open_existing_database(&path)?;
    set_delay_override_in_database(&mut connection, game_id, delay_seconds)
}

fn set_delay_override_in_database(
    connection: &mut Connection,
    game_id: &str,
    delay_seconds: Option<u8>,
) -> StorageResult<bool> {
    if delay_seconds.is_some_and(|value| value > 60) {
        return Err("invalid_delay_seconds".into());
    }
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !game_exists(&transaction, game_id)? {
        return Ok(false);
    }
    if let Some(delay_seconds) = delay_seconds {
        transaction.execute(
            "INSERT INTO game_background_mute_delay_overrides (game_id, delay_seconds)
             VALUES (?1, ?2)
             ON CONFLICT(game_id) DO UPDATE SET delay_seconds = excluded.delay_seconds",
            params![game_id, delay_seconds],
        )?;
    } else {
        transaction.execute(
            "DELETE FROM game_background_mute_delay_overrides WHERE game_id = ?1",
            [game_id],
        )?;
    }
    transaction.commit()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::BACKGROUND_MUTE_OVERRIDE_SCHEMA;
    use super::*;

    fn override_database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.pragma_update(None, "foreign_keys", true).unwrap();
        db.execute_batch(
            "CREATE TABLE games (
                game_id TEXT PRIMARY KEY NOT NULL,
                executable_path TEXT NOT NULL
             );",
        )
        .unwrap();
        db.execute_batch(BACKGROUND_MUTE_OVERRIDE_SCHEMA).unwrap();
        db.execute_batch(
            "INSERT INTO games VALUES
                ('game', 'C:\\Games\\game.exe'),
                ('other', 'C:\\Games\\other.exe');",
        )
        .unwrap();
        db
    }

    #[test]
    fn lists_sandboxed_games_and_tolerates_a_missing_table() {
        let db = override_database();
        assert!(read_sandboxed_game_ids(&db).unwrap().is_empty());
        db.execute_batch(
            "CREATE TABLE game_sandboxie_settings (game_id TEXT PRIMARY KEY NOT NULL);
             INSERT INTO game_sandboxie_settings VALUES ('other');",
        )
        .unwrap();
        assert_eq!(
            read_sandboxed_game_ids(&db).unwrap(),
            HashSet::from(["other".to_owned()])
        );
    }

    #[test]
    fn missing_game_database_has_no_titles_and_is_not_created() {
        let path =
            std::env::temp_dir().join(format!("primula-games-{}.sqlite3", uuid::Uuid::new_v4()));
        assert!(audio_game_title_at(&path, "game").unwrap().is_none());
        assert!(!path.exists());
    }

    #[test]
    fn audio_game_title_reflects_link_changes_and_missing_titles() {
        let path =
            std::env::temp_dir().join(format!("primula-games-{}.sqlite3", uuid::Uuid::new_v4()));
        drop(Connection::open(&path).unwrap());
        let (db, _) = open_audio_database(&path).unwrap();
        db.execute_batch(
            "INSERT INTO games (game_id, executable_path, registered_window_title)
             VALUES ('game', 'C:\\Games\\game.exe', 'Registered');
             INSERT INTO erogamescape_games (erogamescape_game_id, game_name) VALUES (1, 'Linked');",
        ).unwrap();
        assert_eq!(
            audio_game_title_at(&path, "game").unwrap().as_deref(),
            Some("Registered")
        );
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert_eq!(
            audio_game_title_at(&path, "game").unwrap().as_deref(),
            Some("Registered")
        );
        db.execute_batch("ROLLBACK").unwrap();
        db.execute("INSERT INTO game_erogamescape_links VALUES ('game', 1)", [])
            .unwrap();
        assert_eq!(
            audio_game_title_at(&path, "game").unwrap().as_deref(),
            Some("Linked")
        );
        db.execute(
            "UPDATE erogamescape_games SET game_name = 'Updated' WHERE erogamescape_game_id = 1",
            [],
        )
        .unwrap();
        assert_eq!(
            audio_game_title_at(&path, "game").unwrap().as_deref(),
            Some("Updated")
        );
        db.execute(
            "DELETE FROM game_erogamescape_links WHERE game_id = 'game'",
            [],
        )
        .unwrap();
        assert_eq!(
            audio_game_title_at(&path, "game").unwrap().as_deref(),
            Some("Registered")
        );
        db.execute(
            "UPDATE games SET registered_window_title = '　' WHERE game_id = 'game'",
            [],
        )
        .unwrap();
        assert_eq!(audio_game_title_at(&path, "game").unwrap(), None);
        assert_eq!(audio_game_title_at(&path, "missing").unwrap(), None);
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn missing_overrides_are_inherited_and_settings_are_independent() {
        let mut db = override_database();
        let initial = read_overrides(&db).unwrap();
        assert_eq!(initial.len(), 2);
        assert_eq!(initial[0].enabled, None);
        assert_eq!(initial[0].delay_seconds, None);

        assert!(set_enabled_override_in_database(&mut db, "game", Some(false)).unwrap());
        assert_eq!(read_overrides(&db).unwrap()[0].enabled, Some(false));
        assert!(set_enabled_override_in_database(&mut db, "game", Some(true)).unwrap());
        assert!(set_delay_override_in_database(&mut db, "game", Some(0)).unwrap());
        assert_eq!(read_overrides(&db).unwrap()[0].delay_seconds, Some(0));
        assert!(set_delay_override_in_database(&mut db, "game", Some(60)).unwrap());
        let stored = read_overrides(&db).unwrap();
        assert_eq!(stored[0].enabled, Some(true));
        assert_eq!(stored[0].delay_seconds, Some(60));

        assert!(set_enabled_override_in_database(&mut db, "game", None).unwrap());
        let reset_enabled = read_overrides(&db).unwrap();
        assert_eq!(reset_enabled[0].enabled, None);
        assert_eq!(reset_enabled[0].delay_seconds, Some(60));

        assert!(set_delay_override_in_database(&mut db, "game", None).unwrap());
        let reset_both = read_overrides(&db).unwrap();
        assert_eq!(reset_both[0].enabled, None);
        assert_eq!(reset_both[0].delay_seconds, None);
    }

    #[test]
    fn rejects_unknown_games_and_invalid_delays() {
        let mut db = override_database();
        assert!(!set_enabled_override_in_database(&mut db, "missing", Some(true)).unwrap());
        assert!(!set_delay_override_in_database(&mut db, "missing", Some(1)).unwrap());
        assert!(
            set_delay_override_in_database(&mut db, "game", Some(61))
                .unwrap_err()
                .to_string()
                .contains("invalid_delay_seconds")
        );
        assert!(read_overrides(&db).unwrap()[0].delay_seconds.is_none());
    }

    #[test]
    fn audio_settings_inherit_each_global_value_independently() {
        let db = override_database();
        db.execute(
            "INSERT INTO game_background_mute_enabled_overrides (game_id, enabled)
             VALUES ('game', 1)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO game_background_mute_delay_overrides (game_id, delay_seconds)
             VALUES ('other', 0)",
            [],
        )
        .unwrap();

        let settings = read_audio_games(&db, false, 5).unwrap();
        assert_eq!(
            settings,
            vec![
                BackgroundMuteGame {
                    game_id: "game".into(),
                    executable_path: r"C:\Games\game.exe".into(),
                    enabled: true,
                    delay_seconds: 5,
                },
                BackgroundMuteGame {
                    game_id: "other".into(),
                    executable_path: r"C:\Games\other.exe".into(),
                    enabled: false,
                    delay_seconds: 0,
                },
            ]
        );
    }

    #[test]
    fn game_deletion_cascades_to_both_overrides() {
        let mut db = override_database();
        set_enabled_override_in_database(&mut db, "game", Some(false)).unwrap();
        set_delay_override_in_database(&mut db, "game", Some(10)).unwrap();
        db.execute("DELETE FROM games WHERE game_id = 'game'", [])
            .unwrap();
        assert_eq!(read_overrides(&db).unwrap().len(), 1);
    }
}
