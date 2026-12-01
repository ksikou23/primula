#[cfg(target_os = "windows")]
use rusqlite::Connection;
use serde::Serialize;

#[cfg(target_os = "windows")]
use super::ACTIVITY_BITMAP_BYTES;
use super::GameListItem;
use crate::brands::BrandSnapshot;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LatestHistoryRecord {
    date: String,
    playtime_seconds: u64,
    activity_minutes: Vec<u8>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LatestHistory {
    game_id: String,
    record: Option<LatestHistoryRecord>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameDataSnapshot {
    games: Vec<GameListItem>,
    brands: BrandSnapshot,
    latest_history: Vec<LatestHistory>,
}

#[cfg(target_os = "windows")]
fn read_latest_history(connection: &Connection, today: &str) -> Result<Vec<LatestHistory>, String> {
    let mut statement = connection
        .prepare(
            "SELECT g.game_id, d.local_date, d.playtime_seconds, d.activity_minutes
         FROM games g
         LEFT JOIN daily_playtimes d
           ON d.game_id = g.game_id
          AND d.local_date = (
            SELECT MAX(local_date) FROM daily_playtimes
            WHERE game_id = g.game_id AND local_date <= ?1
          )",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([today], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<Vec<u8>>>(3)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    let mut latest = Vec::new();
    for row in rows {
        let (game_id, date, seconds, activity_minutes) = row.map_err(|error| error.to_string())?;
        let record = match (date, seconds, activity_minutes) {
            (None, None, None) => None,
            (Some(date), Some(seconds), Some(activity_minutes)) => {
                if activity_minutes.len() != ACTIVITY_BITMAP_BYTES {
                    return Err("Invalid daily activity bitmap length".into());
                }
                Some(LatestHistoryRecord {
                    date,
                    playtime_seconds: u64::try_from(seconds).map_err(|error| error.to_string())?,
                    activity_minutes,
                })
            }
            _ => return Err("Incomplete latest history record".into()),
        };
        latest.push(LatestHistory { game_id, record });
    }
    Ok(latest)
}

#[cfg(target_os = "windows")]
pub(super) fn read_snapshot(
    connection: &mut Connection,
    today: chrono::NaiveDate,
) -> Result<GameDataSnapshot, String> {
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    let games =
        super::storage::read_display_snapshot(&transaction).map_err(|error| error.to_string())?;
    let brands = crate::brands::storage::read_snapshot(&transaction)?;
    let latest_history = read_latest_history(&transaction, &today.format("%Y-%m-%d").to_string())?;
    transaction.commit().map_err(|error| error.to_string())?;
    Ok(GameDataSnapshot {
        games,
        brands,
        latest_history,
    })
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn latest_history_preserves_missing_games_and_excludes_future_records() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE games (game_id TEXT PRIMARY KEY);
             CREATE TABLE daily_playtimes (
                 game_id TEXT, local_date TEXT, playtime_seconds INTEGER, activity_minutes BLOB,
                 PRIMARY KEY (game_id, local_date));
             INSERT INTO games VALUES ('a'), ('b'), ('empty'), ('future-only');",
        )
        .unwrap();
        for (id, date, seconds) in [
            ("a", "2026-11-20", 10),
            ("a", "2026-11-25", 20),
            ("a", "2026-11-26", 30),
            ("b", "2026-11-21", 40),
            ("future-only", "2026-11-26", 50),
        ] {
            db.execute(
                "INSERT INTO daily_playtimes VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![id, date, seconds, vec![255u8; 180]],
            )
            .unwrap();
        }
        let latest = read_latest_history(&db, "2026-11-25").unwrap();
        assert_eq!(latest.len(), 4);
        let a = latest
            .iter()
            .find(|item| item.game_id == "a")
            .unwrap()
            .record
            .as_ref()
            .unwrap();
        assert_eq!(a.date, "2026-11-25");
        assert_eq!(a.playtime_seconds, 20);
        assert_eq!(a.activity_minutes, vec![255u8; 180]);
        assert_eq!(
            latest
                .iter()
                .find(|item| item.game_id == "b")
                .unwrap()
                .record
                .as_ref()
                .unwrap()
                .date,
            "2026-11-21"
        );
        for id in ["empty", "future-only"] {
            assert!(
                latest
                    .iter()
                    .find(|item| item.game_id == id)
                    .unwrap()
                    .record
                    .is_none()
            );
        }
    }
}
