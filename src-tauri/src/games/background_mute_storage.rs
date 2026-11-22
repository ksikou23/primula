use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use super::GameBackgroundMuteOverride;
use super::GameResult as StorageResult;
use super::storage::{database_path, open_existing_database};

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

pub(super) fn overrides(app: &tauri::AppHandle) -> StorageResult<Vec<GameBackgroundMuteOverride>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let (connection, _) = open_existing_database(&path)?;
    read_overrides(&connection)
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
        db.execute_batch("CREATE TABLE games (game_id TEXT PRIMARY KEY NOT NULL);")
            .unwrap();
        db.execute_batch(BACKGROUND_MUTE_OVERRIDE_SCHEMA).unwrap();
        db.execute_batch("INSERT INTO games VALUES ('game'), ('other');")
            .unwrap();
        db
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
    fn game_deletion_cascades_to_both_overrides() {
        let mut db = override_database();
        set_enabled_override_in_database(&mut db, "game", Some(false)).unwrap();
        set_delay_override_in_database(&mut db, "game", Some(10)).unwrap();
        db.execute("DELETE FROM games WHERE game_id = 'game'", [])
            .unwrap();
        assert_eq!(read_overrides(&db).unwrap().len(), 1);
    }
}
