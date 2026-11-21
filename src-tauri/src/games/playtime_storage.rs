use rusqlite::{Connection, TransactionBehavior, params};

use super::GameResult as StorageResult;
use super::storage::{database_path, open_existing_database};
use super::{LastPlayedUpdate, PlaytimeGame, PlaytimeMode, PlaytimeUpdate};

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

pub(super) fn write_playtime(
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
