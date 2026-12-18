#[cfg(target_os = "windows")]
use rusqlite::Connection;
use serde::Serialize;

#[cfg(target_os = "windows")]
use super::ACTIVITY_BITMAP_BYTES;
use super::{GameListItem, PlaytimeDay};
use crate::brands::{Brand, BrandSnapshot};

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

/// The days with playtime sent to another PC, the latest ones: what it is sent has to fit in the
/// 64 KiB of a command to the remote.
#[cfg(target_os = "windows")]
const REMOTE_DETAIL_DAYS: usize = 1000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RemoteActivity {
    playtime_seconds: u64,
    activity_minutes: Vec<u8>,
}

/// What a game's details show besides what the list already has, for another PC.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RemoteGameDetails {
    linked_id: Option<i64>,
    vndb_id: Option<String>,
    brand: Option<Brand>,
    /// The brand for people who do not read Japanese, when it is another.
    romanized_brand: Option<Brand>,
    total_playtime_seconds: u64,
    typical_playtime_minutes: Option<u32>,
    days: Vec<PlaytimeDay>,
    /// The day `activity` is of.
    date: String,
    activity: Option<RemoteActivity>,
}

#[cfg(target_os = "windows")]
pub(super) fn read_remote_details(
    connection: &mut Connection,
    game_id: &str,
    date: Option<&str>,
    today: chrono::NaiveDate,
) -> super::GameResult<RemoteGameDetails> {
    let game = super::storage::read_display_snapshot(connection)?
        .into_iter()
        .find(|game| game.game_id == game_id)
        .ok_or("not_found")?;
    let (brand, romanized_brand) =
        crate::brands::storage::read_snapshot(connection)?.into_game_brands(game_id);
    let mut days = super::playtime_storage::read_playtime_days(connection, Some(game_id), today)?;
    days.drain(..days.len().saturating_sub(REMOTE_DETAIL_DAYS));
    let history = super::playtime_storage::read_history(connection, Some(game_id), date, today)?;
    Ok(RemoteGameDetails {
        linked_id: game.linked_id,
        vndb_id: game.vndb_id,
        brand,
        romanized_brand,
        total_playtime_seconds: game.total_playtime_seconds,
        typical_playtime_minutes: game.typical_playtime_minutes,
        days,
        date: history.date,
        activity: history
            .activities
            .into_iter()
            .next()
            .map(|activity| RemoteActivity {
                playtime_seconds: activity.playtime_seconds,
                activity_minutes: activity.activity_minutes,
            }),
    })
}

#[cfg(target_os = "windows")]
fn read_latest_history(connection: &Connection, today: &str) -> Result<Vec<LatestHistory>, String> {
    let mut statement = connection
        .prepare(
            "SELECT g.game_id, d.local_date, d.playtime_seconds, d.activity_minutes
         FROM games g
         LEFT JOIN combined_daily_playtimes d
           ON d.game_id = g.game_id
          AND d.local_date = (
            SELECT MAX(local_date) FROM combined_daily_playtimes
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
        super::super::peer_playtime_storage::add_to_test_database(&db);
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
