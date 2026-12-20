use chrono::Datelike;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use super::GameResult as StorageResult;
use super::storage::{database_path, open_existing_database, read_games};
use super::{
    ACTIVITY_BITMAP_BYTES, DailyActivity, HistoryGame, LastPlayedUpdate, PlaytimeDay, PlaytimeGame,
    PlaytimeHistory, PlaytimeMode, PlaytimeTotal, PlaytimeUpdate,
};

fn validate_date(date: Option<&str>, today: chrono::NaiveDate) -> StorageResult<Option<String>> {
    Ok(match date {
        Some(value) => {
            let parsed = chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")?;
            if parsed.format("%Y-%m-%d").to_string() != value || parsed > today || parsed.year() < 1
            {
                return Err("invalid_date".into());
            }
            Some(value.to_owned())
        }
        None => None,
    })
}

fn read_game_total(connection: &Connection, game_id: &str) -> StorageResult<Option<u64>> {
    let seconds: Option<i64> = connection
        .query_row(
            "SELECT COALESCE((SELECT SUM(playtime_seconds) FROM combined_daily_playtimes c
             WHERE c.game_id = games.game_id), 0)
             FROM games WHERE game_id = ?1",
            [game_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(seconds.map(u64::try_from).transpose()?)
}

/// The dates with records and the playtime of each, of one game or of all games together.
pub(super) fn read_playtime_days(
    connection: &Connection,
    game_id: Option<&str>,
    today: chrono::NaiveDate,
) -> StorageResult<Vec<PlaytimeDay>> {
    let mut statement = connection.prepare(
        "SELECT local_date, SUM(playtime_seconds) FROM combined_daily_playtimes
         WHERE local_date <= ?1 AND (?2 IS NULL OR game_id = ?2)
         GROUP BY local_date
         ORDER BY local_date",
    )?;
    let rows = statement.query_map(
        params![today.format("%Y-%m-%d").to_string(), game_id],
        |row| Ok((row.get(0)?, row.get::<_, i64>(1)?)),
    )?;
    let mut days = Vec::new();
    for row in rows {
        let (date, seconds) = row?;
        days.push(PlaytimeDay {
            date,
            playtime_seconds: u64::try_from(seconds)?,
        });
    }
    Ok(days)
}

pub(super) fn playtime_days(
    app: &tauri::AppHandle,
    game_id: Option<&str>,
) -> StorageResult<Vec<PlaytimeDay>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let (connection, _) = open_existing_database(&path)?;
    read_playtime_days(&connection, game_id, chrono::Local::now().date_naive())
}

/// The playtime of each game played from one day to another, both included, the longest first.
fn read_playtime_totals(
    connection: &Connection,
    from: &str,
    to: &str,
) -> StorageResult<Vec<PlaytimeTotal>> {
    for date in [from, to] {
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| "invalid_date")?;
    }
    let games = read_games(connection)?;
    let mut statement = connection.prepare(
        "SELECT game_id, SUM(playtime_seconds), COUNT(*) FROM combined_daily_playtimes
         WHERE local_date BETWEEN ?1 AND ?2 AND playtime_seconds > 0
         GROUP BY game_id",
    )?;
    let rows = statement.query_map([from, to], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, u32>(2)?,
        ))
    })?;
    let mut totals = Vec::new();
    for row in rows {
        let (game_id, seconds, days) = row?;
        let game = games
            .iter()
            .find(|game| game.game_id == game_id)
            .ok_or("Game not found for playtime total")?;
        totals.push(PlaytimeTotal {
            game_id,
            title: game.title.clone(),
            playtime_seconds: u64::try_from(seconds)?,
            days,
        });
    }
    totals.sort_by(|left, right| {
        right
            .playtime_seconds
            .cmp(&left.playtime_seconds)
            .then(left.title.cmp(&right.title))
            .then(left.game_id.cmp(&right.game_id))
    });
    Ok(totals)
}

pub(super) fn playtime_totals(
    app: &tauri::AppHandle,
    from: &str,
    to: &str,
) -> StorageResult<Vec<PlaytimeTotal>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let (connection, _) = open_existing_database(&path)?;
    read_playtime_totals(&connection, from, to)
}

pub(super) fn read_history(
    connection: &mut Connection,
    game_id: Option<&str>,
    date: Option<&str>,
    today: chrono::NaiveDate,
) -> StorageResult<PlaytimeHistory> {
    let selected_date = validate_date(date, today)?;
    let transaction = connection.transaction()?;
    let games = read_games(&transaction)?;
    let game = match game_id {
        Some(id) => {
            let game = games
                .iter()
                .find(|game| game.game_id == id)
                .ok_or("not_found")?;
            let seconds = read_game_total(&transaction, id)?.ok_or("not_found")?;
            Some(HistoryGame {
                title: game.title.clone(),
                total_seconds: seconds,
            })
        }
        None => None,
    };
    let today = today.format("%Y-%m-%d").to_string();
    let date = match selected_date {
        Some(date) => date,
        None => transaction
            .query_row(
                "SELECT MAX(local_date) FROM combined_daily_playtimes
             WHERE local_date <= ?1 AND (?2 IS NULL OR game_id = ?2)",
                params![today, game_id],
                |row| row.get::<_, Option<String>>(0),
            )?
            .unwrap_or(today),
    };
    let mut statement = transaction.prepare(
        "SELECT game_id, playtime_seconds, activity_minutes FROM combined_daily_playtimes
         WHERE local_date = ?1 AND (?2 IS NULL OR game_id = ?2)",
    )?;
    let rows = statement.query_map(params![date, game_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, Vec<u8>>(2)?,
        ))
    })?;
    let mut activities = Vec::new();
    for row in rows {
        let (id, seconds, activity_minutes) = row?;
        if activity_minutes.len() != ACTIVITY_BITMAP_BYTES {
            return Err("Invalid daily activity bitmap length".into());
        }
        let game = games
            .iter()
            .find(|game| game.game_id == id)
            .ok_or("Game not found for daily activity")?;
        activities.push(DailyActivity {
            game_id: id,
            title: game.title.clone(),
            playtime_seconds: u64::try_from(seconds)?,
            activity_minutes,
        });
    }
    activities.sort_by(|left, right| {
        right
            .playtime_seconds
            .cmp(&left.playtime_seconds)
            .then(left.title.cmp(&right.title))
            .then(left.game_id.cmp(&right.game_id))
    });
    drop(statement);
    transaction.commit()?;
    Ok(PlaytimeHistory {
        date,
        game,
        activities,
    })
}

pub(super) fn history(
    app: &tauri::AppHandle,
    game_id: Option<&str>,
    date: Option<&str>,
) -> StorageResult<PlaytimeHistory> {
    let today = chrono::Local::now().date_naive();
    let path = database_path(app)?;
    if !path.try_exists()? {
        if game_id.is_some() {
            return Err("not_found".into());
        }
        return Ok(PlaytimeHistory {
            date: validate_date(date, today)?
                .unwrap_or_else(|| today.format("%Y-%m-%d").to_string()),
            game: None,
            activities: Vec::new(),
        });
    }
    let (mut connection, _) = open_existing_database(&path)?;
    read_history(&mut connection, game_id, date, today)
}

pub(super) fn game_total(app: &tauri::AppHandle, game_id: &str) -> StorageResult<Option<u64>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(None);
    }
    let (connection, _) = open_existing_database(&path)?;
    read_game_total(&connection, game_id)
}

fn read_playtime_games(connection: &Connection) -> StorageResult<Vec<PlaytimeGame>> {
    let mut statement = connection.prepare(
        "SELECT games.game_id, games.executable_path, game_playtime_mode_overrides.mode,
                COALESCE((SELECT SUM(playtime_seconds) FROM combined_daily_playtimes c
                          WHERE c.game_id = games.game_id), 0)
         FROM games
         LEFT JOIN game_playtime_mode_overrides
           ON game_playtime_mode_overrides.game_id = games.game_id",
    )?;
    let rows = statement.query_map([], |row| {
        let mode: Option<String> = row.get(2)?;
        let mode = match mode.as_deref() {
            None => PlaytimeMode::Inherit,
            Some("running") => PlaytimeMode::Running,
            Some("active") => PlaytimeMode::Active,
            _ => {
                return Err(rusqlite::Error::InvalidColumnType(
                    2,
                    "game_playtime_mode_overrides.mode".to_owned(),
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
            provisional: false,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub(super) fn playtime_games(app: &tauri::AppHandle) -> StorageResult<Vec<PlaytimeGame>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let (connection, _) = open_existing_database(&path)?;
    read_playtime_games(&connection)
}

/// The registered and the provisional games.
pub(super) fn tracked_games(app: &tauri::AppHandle) -> StorageResult<Vec<PlaytimeGame>> {
    let path = database_path(app)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let (connection, _) = open_existing_database(&path)?;
    let mut games = read_playtime_games(&connection)?;
    games.extend(super::provisional_storage::read_playtime_games(
        &connection,
    )?);
    Ok(games)
}

pub(super) fn write_playtime(
    connection: &mut Connection,
    updates: &[PlaytimeUpdate],
    last_played: &[LastPlayedUpdate],
) -> StorageResult<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    add_playtime(&transaction, updates, last_played)?;
    transaction.commit()?;
    Ok(())
}

pub(super) fn add_playtime(
    transaction: &Transaction<'_>,
    updates: &[PlaytimeUpdate],
    last_played: &[LastPlayedUpdate],
) -> StorageResult<()> {
    // Each game is in one of the tables, and the statements for the other change nothing. A game
    // confirmed since its playtime was counted has moved along with its ID.
    for (playtimes, games) in [
        ("daily_playtimes", "games"),
        ("provisional_daily_playtimes", "provisional_games"),
    ] {
        for update in updates {
            let stored: Option<Vec<u8>> = transaction
            .query_row(
                &format!(
                    "SELECT activity_minutes FROM {playtimes} WHERE game_id = ?1 AND local_date = ?2"
                ),
                params![update.game_id, update.local_date],
                |row| row.get(0),
            )
            .optional()?;
            let mut activity = match stored {
                Some(bytes) => <[u8; ACTIVITY_BITMAP_BYTES]>::try_from(bytes)
                    .map_err(|_| "Invalid daily activity bitmap length")?,
                None => [0; ACTIVITY_BITMAP_BYTES],
            };
            for (byte, new_bits) in activity.iter_mut().zip(update.activity_minutes) {
                *byte |= new_bits;
            }
            transaction.execute(
                &format!(
                "INSERT INTO {playtimes} (game_id, local_date, playtime_seconds, activity_minutes)
                 SELECT game_id, ?2, ?3, ?4 FROM {games} WHERE game_id = ?1
                 ON CONFLICT(game_id, local_date) DO UPDATE SET
                    playtime_seconds = {playtimes}.playtime_seconds + excluded.playtime_seconds,
                    activity_minutes = excluded.activity_minutes"
            ),
                params![
                    update.game_id,
                    update.local_date,
                    update.seconds,
                    &activity[..]
                ],
            )?;
        }
        for update in last_played {
            transaction.execute(
                &format!(
                    "UPDATE {games} SET last_played_at = ?2
                 WHERE game_id = ?1 AND (last_played_at IS NULL OR last_played_at < ?2)"
                ),
                params![update.game_id, update.timestamp],
            )?;
        }
    }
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
    let (mut connection, _) = open_existing_database(&path)?;
    set_playtime_mode_in_database(&mut connection, game_id, mode)
}

fn set_playtime_mode_in_database(
    connection: &mut Connection,
    game_id: &str,
    mode: PlaytimeMode,
) -> StorageResult<bool> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let game_exists = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM games WHERE game_id = ?1)",
        [game_id],
        |row| row.get::<_, bool>(0),
    )?;
    if !game_exists {
        return Ok(false);
    }

    if let Some(mode) = mode.override_as_str() {
        transaction.execute(
            "INSERT INTO game_playtime_mode_overrides (game_id, mode)
             VALUES (?1, ?2)
             ON CONFLICT(game_id) DO UPDATE SET mode = excluded.mode",
            params![game_id, mode],
        )?;
    } else {
        transaction.execute(
            "DELETE FROM game_playtime_mode_overrides WHERE game_id = ?1",
            [game_id],
        )?;
    }
    transaction.commit()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playtime_mode_database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.pragma_update(None, "foreign_keys", true).unwrap();
        db.execute_batch(
            "CREATE TABLE games (
                 game_id TEXT PRIMARY KEY,
                 executable_path TEXT NOT NULL
             );
             CREATE TABLE game_playtime_mode_overrides (
                 game_id TEXT PRIMARY KEY NOT NULL,
                 mode TEXT NOT NULL CHECK (mode IN ('running', 'active')),
                 FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
             );
             CREATE TABLE daily_playtimes (game_id TEXT, local_date TEXT, playtime_seconds INTEGER, activity_minutes BLOB);
             INSERT INTO games VALUES ('game', 'game.exe');",
        )
        .unwrap();
        super::super::peer_playtime_storage::add_to_test_database(&db);
        db
    }

    #[test]
    fn missing_playtime_mode_override_resolves_to_inherit() {
        let db = playtime_mode_database();
        let games = read_playtime_games(&db).unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].mode, PlaytimeMode::Inherit);
    }

    #[test]
    fn setting_inherit_deletes_override_and_unknown_games_are_rejected() {
        let mut db = playtime_mode_database();
        assert!(set_playtime_mode_in_database(&mut db, "game", PlaytimeMode::Running).unwrap());
        assert_eq!(
            db.query_row(
                "SELECT mode FROM game_playtime_mode_overrides WHERE game_id = 'game'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
            "running"
        );
        assert!(set_playtime_mode_in_database(&mut db, "game", PlaytimeMode::Active).unwrap());
        assert_eq!(
            db.query_row(
                "SELECT mode FROM game_playtime_mode_overrides WHERE game_id = 'game'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
            "active"
        );
        assert!(set_playtime_mode_in_database(&mut db, "game", PlaytimeMode::Inherit).unwrap());
        let override_count: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM game_playtime_mode_overrides",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(override_count, 0);
        assert!(!set_playtime_mode_in_database(&mut db, "missing", PlaytimeMode::Active).unwrap());
    }

    #[test]
    fn playtime_days_add_up_games_and_exclude_future_records() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE daily_playtimes (game_id TEXT, local_date TEXT, playtime_seconds INTEGER, activity_minutes BLOB);
             INSERT INTO daily_playtimes VALUES
               ('a', '2026-01-01', 5, x''), ('b', '2026-01-01', 10, x''),
               ('b', '2026-01-02', 20, x''), ('a', '2026-01-04', 30, x'');",
        ).unwrap();
        super::super::peer_playtime_storage::add_to_test_database(&db);
        let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 3).unwrap();
        let days = |game_id| {
            read_playtime_days(&db, game_id, today)
                .unwrap()
                .into_iter()
                .map(|day| (day.date, day.playtime_seconds))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            days(None),
            [("2026-01-01".to_owned(), 15), ("2026-01-02".to_owned(), 20)]
        );
        assert_eq!(days(Some("a")), [("2026-01-01".to_owned(), 5)]);
        assert!(days(Some("missing")).is_empty());
    }

    #[test]
    fn game_total_uses_saved_seconds_without_reading_activity() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE games (game_id TEXT);
             CREATE TABLE daily_playtimes (game_id TEXT, local_date TEXT, playtime_seconds INTEGER, activity_minutes BLOB);
             INSERT INTO games VALUES ('a'), ('empty');
             INSERT INTO daily_playtimes VALUES ('a', '2026-01-01', 10, x'00'), ('a', '2026-01-02', 20, x'01');",
        ).unwrap();
        super::super::peer_playtime_storage::add_to_test_database(&db);
        assert_eq!(read_game_total(&db, "a").unwrap(), Some(30));
        assert_eq!(read_game_total(&db, "empty").unwrap(), Some(0));
        assert_eq!(read_game_total(&db, "missing").unwrap(), None);
    }

    #[test]
    fn playtime_totals_add_up_the_days_of_each_game() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE games (game_id TEXT, user_title TEXT, registered_window_title TEXT,
             latest_window_title TEXT, executable_path TEXT, registered_at TEXT);
             CREATE TABLE game_erogamescape_links (game_id TEXT, erogamescape_game_id INTEGER);
             CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER, game_name TEXT, vndb_id TEXT);
             CREATE TABLE game_vndb_links (game_id TEXT, vndb_id TEXT);
             CREATE TABLE vndb_vn (id TEXT, title TEXT, alttitle TEXT);
             CREATE TABLE daily_playtimes (game_id TEXT, local_date TEXT, playtime_seconds INTEGER, activity_minutes BLOB);
             INSERT INTO games VALUES ('a', NULL, 'Alpha', NULL, 'a.exe', '2026-01-01');
             INSERT INTO games VALUES ('b', NULL, 'Beta', NULL, 'b.exe', '2026-01-01');
             INSERT INTO games VALUES ('c', NULL, 'Gamma', NULL, 'c.exe', '2026-01-01');
             INSERT INTO daily_playtimes VALUES
               ('a', '2025-12-31', 900, x''), ('a', '2026-01-01', 10, x''),
               ('b', '2026-01-01', 20, x''), ('b', '2026-01-31', 30, x''),
               ('b', '2026-01-15', 0, x''), ('c', '2026-02-01', 900, x'');",
        )
        .unwrap();
        super::super::peer_playtime_storage::add_to_test_database(&db);
        db.execute_batch(
            "INSERT INTO peer_daily_playtimes (pc_id, game_id, local_date, playtime_seconds, activity_minutes)
             VALUES ('pc', 'b', '2026-01-31', 5, zeroblob(180));",
        )
        .unwrap();
        let totals = read_playtime_totals(&db, "2026-01-01", "2026-01-31")
            .unwrap()
            .into_iter()
            .map(|total| (total.title.unwrap(), total.playtime_seconds, total.days))
            .collect::<Vec<_>>();
        assert_eq!(
            totals,
            [("Beta".to_owned(), 55, 2), ("Alpha".to_owned(), 10, 1)]
        );
        assert!(read_playtime_totals(&db, "2026-01-01", "x").is_err());
    }

    #[test]
    fn daily_history_sorts_by_daily_seconds_then_title_and_id() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE games (game_id TEXT, user_title TEXT, registered_window_title TEXT,
             latest_window_title TEXT, executable_path TEXT, registered_at TEXT);
             CREATE TABLE game_erogamescape_links (game_id TEXT, erogamescape_game_id INTEGER);
             CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER, game_name TEXT, vndb_id TEXT);
             CREATE TABLE game_vndb_links (game_id TEXT, vndb_id TEXT);
             CREATE TABLE vndb_vn (id TEXT, title TEXT, alttitle TEXT);
             CREATE TABLE daily_playtimes (game_id TEXT, local_date TEXT, playtime_seconds INTEGER, activity_minutes BLOB);
             INSERT INTO games VALUES ('a', NULL, 'Alpha', NULL, 'a.exe', '2026-01-01');
             INSERT INTO games VALUES ('z', NULL, 'Zeta', NULL, 'z.exe', '2026-01-01');
             INSERT INTO games VALUES ('t2', NULL, 'Twin', NULL, 't2.exe', '2026-01-01');
             INSERT INTO games VALUES ('t1', NULL, 'Twin', NULL, 't1.exe', '2026-01-01');
             INSERT INTO games VALUES ('b', NULL, 'Beta', NULL, 'b.exe', '2026-01-01');
             INSERT INTO daily_playtimes VALUES ('a', '2026-01-01', 1000, zeroblob(180));
             INSERT INTO daily_playtimes VALUES ('a', '2026-01-02', 10, zeroblob(180));
             INSERT INTO daily_playtimes VALUES ('z', '2026-01-02', 90, zeroblob(180));
             INSERT INTO daily_playtimes VALUES ('t2', '2026-01-02', 30, zeroblob(180));
             INSERT INTO daily_playtimes VALUES ('t1', '2026-01-02', 30, zeroblob(180));
             INSERT INTO daily_playtimes VALUES ('b', '2026-01-02', 30, zeroblob(180));",
        ).unwrap();
        super::super::peer_playtime_storage::add_to_test_database(&db);
        let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 3).unwrap();
        let history = read_history(&mut db, None, Some("2026-01-02"), today).unwrap();
        let ids: Vec<_> = history
            .activities
            .iter()
            .map(|activity| activity.game_id.as_str())
            .collect();
        assert_eq!(ids, ["z", "b", "t1", "t2", "a"]);
    }

    #[test]
    fn history_keeps_games_without_titles() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE games (game_id TEXT, user_title TEXT, registered_window_title TEXT,
             latest_window_title TEXT, executable_path TEXT, registered_at TEXT);
             CREATE TABLE game_erogamescape_links (game_id TEXT, erogamescape_game_id INTEGER);
             CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER, game_name TEXT, vndb_id TEXT);
             CREATE TABLE game_vndb_links (game_id TEXT, vndb_id TEXT);
             CREATE TABLE vndb_vn (id TEXT, title TEXT, alttitle TEXT);
             CREATE TABLE daily_playtimes (game_id TEXT, local_date TEXT, playtime_seconds INTEGER, activity_minutes BLOB);
             INSERT INTO games VALUES ('missing', NULL, '　', NULL, 'a.exe', '2026-01-01');
             INSERT INTO games VALUES ('other', NULL, 'Other', NULL, 'b.exe', '2026-01-01');
             INSERT INTO daily_playtimes VALUES ('missing', '2026-01-01', 10, zeroblob(180));
             INSERT INTO daily_playtimes VALUES ('other', '2026-01-01', 20, zeroblob(180));",
        ).unwrap();
        super::super::peer_playtime_storage::add_to_test_database(&db);
        let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let history = read_history(&mut db, None, None, today).unwrap();
        assert_eq!(history.activities.len(), 2);
        assert_eq!(history.activities[1].title, None);
        let history = read_history(&mut db, Some("missing"), None, today).unwrap();
        assert_eq!(history.game.unwrap().title, None);
        assert_eq!(history.activities[0].title, None);
    }

    #[test]
    fn history_uses_saved_records_for_latest_date_and_totals() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE games (game_id TEXT, user_title TEXT, registered_window_title TEXT,
             latest_window_title TEXT, executable_path TEXT, registered_at TEXT);
             CREATE TABLE game_erogamescape_links (game_id TEXT, erogamescape_game_id INTEGER);
             CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER, game_name TEXT, vndb_id TEXT);
             CREATE TABLE game_vndb_links (game_id TEXT, vndb_id TEXT);
             CREATE TABLE vndb_vn (id TEXT, title TEXT, alttitle TEXT);
             CREATE TABLE daily_playtimes (game_id TEXT, local_date TEXT, playtime_seconds INTEGER, activity_minutes BLOB);
             INSERT INTO games VALUES ('a', NULL, 'Alpha', NULL, 'a.exe', '2026-01-01');
             INSERT INTO games VALUES ('b', NULL, 'Beta', NULL, 'b.exe', '2026-01-01');
             INSERT INTO games VALUES ('c', NULL, 'Empty', NULL, 'c.exe', '2026-01-01');
             INSERT INTO daily_playtimes VALUES ('a', '2026-01-01', 10, zeroblob(180));
             INSERT INTO daily_playtimes VALUES ('a', '2026-01-02', 20, zeroblob(180));
             INSERT INTO daily_playtimes VALUES ('b', '2026-01-02', 15, zeroblob(180));
             INSERT INTO daily_playtimes VALUES ('b', '2026-01-03', 30, zeroblob(180));
             INSERT INTO daily_playtimes VALUES ('a', '2026-01-04', 40, zeroblob(180));",
        ).unwrap();
        super::super::peer_playtime_storage::add_to_test_database(&db);
        let mut bitmap = vec![0; ACTIVITY_BITMAP_BYTES];
        bitmap[0] = 1;
        bitmap[179] = 128;
        db.execute(
            "UPDATE daily_playtimes SET activity_minutes = ?1 WHERE game_id = 'a' AND local_date = '2026-01-02'",
            [&bitmap],
        ).unwrap();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 3).unwrap();
        let all = read_history(&mut db, None, None, today).unwrap();
        assert_eq!(all.date, "2026-01-03");
        assert_eq!(all.activities.len(), 1);
        assert_eq!(all.activities[0].title.as_deref(), Some("Beta"));
        let game = read_history(&mut db, Some("a"), None, today).unwrap();
        assert_eq!(game.date, "2026-01-02");
        assert_eq!(game.game.unwrap().total_seconds, 70);
        assert_eq!(game.activities[0].playtime_seconds, 20);
        assert_eq!(game.activities[0].activity_minutes, bitmap);
        let empty = read_history(&mut db, Some("c"), None, today).unwrap();
        assert_eq!(empty.date, "2026-01-03");
        assert!(empty.activities.is_empty());
        assert!(read_history(&mut db, Some("missing"), None, today).is_err());
        assert!(read_history(&mut db, None, Some("2026-01-04"), today).is_err());
        assert!(read_history(&mut db, None, Some("2026-02-30"), today).is_err());
        assert!(read_history(&mut db, None, Some("2026-1-2"), today).is_err());
        let past = read_history(&mut db, None, Some("2026-01-02"), today).unwrap();
        assert_eq!(past.activities.len(), 2);
        assert_eq!(past.activities[0].game_id, "a");
        assert_eq!(past.activities[1].game_id, "b");
    }
}
