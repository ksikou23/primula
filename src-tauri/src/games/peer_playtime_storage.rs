//! The playtime of games on other PCs, which share a game by its ID once it has been retrieved
//! from the archive there. Each PC keeps its own playtime in `daily_playtimes` and the others'
//! here, and the two are read together through `combined_daily_playtimes`.

use rusqlite::functions::{Aggregate, Context, FunctionFlags};
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::{ACTIVITY_BITMAP_BYTES, GameResult};

pub(crate) const PEER_PLAYTIME_SCHEMA: &str = "
CREATE TABLE peer_daily_playtimes (
    pc_id TEXT NOT NULL,
    game_id TEXT NOT NULL,
    local_date TEXT NOT NULL,
    playtime_seconds INTEGER NOT NULL CHECK (playtime_seconds >= 0),
    activity_minutes BLOB NOT NULL
        CHECK (typeof(activity_minutes) = 'blob' AND length(activity_minutes) = 180),
    PRIMARY KEY (pc_id, game_id, local_date)
);
CREATE INDEX peer_daily_playtimes_game ON peer_daily_playtimes (game_id, local_date);
CREATE TABLE peer_last_played (
    pc_id TEXT NOT NULL,
    game_id TEXT NOT NULL,
    last_played_at TEXT NOT NULL,
    PRIMARY KEY (pc_id, game_id)
);
CREATE VIEW combined_daily_playtimes AS
SELECT game_id, local_date, SUM(playtime_seconds) AS playtime_seconds,
       ACTIVITY_OR(activity_minutes) AS activity_minutes
FROM (
    SELECT game_id, local_date, playtime_seconds, activity_minutes FROM daily_playtimes
    UNION ALL
    SELECT game_id, local_date, playtime_seconds, activity_minutes FROM peer_daily_playtimes
)
GROUP BY game_id, local_date;";

/// The latest time a game was played here or on another PC, for a query whose games are `g`.
pub(crate) const COMBINED_LAST_PLAYED: &str = "(SELECT MAX(played) FROM (
    SELECT g.last_played_at AS played
    UNION ALL
    SELECT last_played_at FROM peer_last_played WHERE game_id = g.game_id))";

/// Combines the minutes played of the rows of a day: a minute is played if it is in any of them.
struct ActivityOr;

impl Aggregate<Vec<u8>, Option<Vec<u8>>> for ActivityOr {
    fn init(&self, _: &mut Context<'_>) -> rusqlite::Result<Vec<u8>> {
        Ok(vec![0; ACTIVITY_BITMAP_BYTES])
    }

    fn step(&self, context: &mut Context<'_>, minutes: &mut Vec<u8>) -> rusqlite::Result<()> {
        let row: Option<Vec<u8>> = context.get(0)?;
        for (minute, played) in minutes.iter_mut().zip(row.unwrap_or_default()) {
            *minute |= played;
        }
        Ok(())
    }

    fn finalize(
        &self,
        _: &mut Context<'_>,
        minutes: Option<Vec<u8>>,
    ) -> rusqlite::Result<Option<Vec<u8>>> {
        Ok(minutes)
    }
}

pub(crate) fn register_functions(connection: &Connection) -> rusqlite::Result<()> {
    connection.create_aggregate_function(
        "ACTIVITY_OR",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        ActivityOr,
    )
}

/// Adds what reads the playtime of all PCs to a database a test made by hand.
#[cfg(test)]
pub(crate) fn add_to_test_database(connection: &Connection) {
    register_functions(connection).unwrap();
    connection.execute_batch(PEER_PLAYTIME_SCHEMA).unwrap();
}

/// The playtime of a game on one PC, as PCs share it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SharedGame {
    pub(crate) game_id: String,
    pub(crate) last_played_at: Option<String>,
    pub(crate) days: Vec<SharedDay>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SharedDay {
    pub(crate) date: String,
    pub(crate) seconds: i64,
    /// One bit for each minute of the day, as `daily_playtimes` keeps it, in Base64.
    #[serde(with = "base64_bytes")]
    pub(crate) minutes: Vec<u8>,
}

mod base64_bytes {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(String::deserialize(deserializer)?)
            .map_err(serde::de::Error::custom)
    }
}

/// The playtime of games on this PC, to share with the others.
pub(crate) fn export(connection: &Connection, game_ids: &[String]) -> GameResult<Vec<SharedGame>> {
    let mut last_played =
        connection.prepare("SELECT last_played_at FROM games WHERE game_id = ?1")?;
    let mut days = connection.prepare(
        "SELECT local_date, playtime_seconds, activity_minutes FROM daily_playtimes
         WHERE game_id = ?1 ORDER BY local_date",
    )?;
    let mut games = Vec::new();
    for game_id in game_ids {
        let last_played_at: Option<String> = last_played.query_row([game_id], |row| row.get(0))?;
        let days = days
            .query_map([game_id], |row| {
                Ok(SharedDay {
                    date: row.get(0)?,
                    seconds: row.get(1)?,
                    minutes: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        games.push(SharedGame {
            game_id: game_id.clone(),
            last_played_at,
            days,
        });
    }
    Ok(games)
}

/// Replaces the playtime known of another PC. A day this PC has exactly as the other does was
/// copied from one to the other when a game was moved before playtime was shared; of the two,
/// the PC whose ID sorts first keeps it, so that it is counted once.
pub(crate) fn import(
    connection: &mut Connection,
    own_pc_id: &str,
    pc_id: &str,
    games: &[SharedGame],
) -> GameResult<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute("DELETE FROM peer_daily_playtimes WHERE pc_id = ?1", [pc_id])?;
    transaction.execute("DELETE FROM peer_last_played WHERE pc_id = ?1", [pc_id])?;
    for game in games {
        if let Some(last_played_at) = &game.last_played_at {
            transaction.execute(
                "INSERT INTO peer_last_played (pc_id, game_id, last_played_at) VALUES (?1, ?2, ?3)",
                params![pc_id, game.game_id, last_played_at],
            )?;
        }
        for day in &game.days {
            if day.minutes.len() != ACTIVITY_BITMAP_BYTES
                || day.seconds < 0
                || chrono::NaiveDate::parse_from_str(&day.date, "%Y-%m-%d").is_err()
            {
                return Err(format!("Invalid shared playtime of {}", game.game_id).into());
            }
            transaction.execute(
                "INSERT INTO peer_daily_playtimes
                     (pc_id, game_id, local_date, playtime_seconds, activity_minutes)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![pc_id, game.game_id, day.date, day.seconds, day.minutes],
            )?;
            if pc_id < own_pc_id {
                transaction.execute(
                    "DELETE FROM daily_playtimes
                     WHERE game_id = ?1 AND local_date = ?2 AND playtime_seconds = ?3
                       AND activity_minutes = ?4",
                    params![game.game_id, day.date, day.seconds, day.minutes],
                )?;
            }
        }
    }
    transaction.commit()?;
    Ok(())
}

/// Forgets the playtime of PCs that no longer share theirs.
pub(crate) fn keep_only(connection: &mut Connection, pc_ids: &[String]) -> GameResult<bool> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let known: Vec<String> = transaction
        .prepare("SELECT pc_id FROM peer_daily_playtimes UNION SELECT pc_id FROM peer_last_played")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut changed = false;
    for pc_id in known.iter().filter(|known| !pc_ids.contains(known)) {
        transaction.execute("DELETE FROM peer_daily_playtimes WHERE pc_id = ?1", [pc_id])?;
        transaction.execute("DELETE FROM peer_last_played WHERE pc_id = ?1", [pc_id])?;
        changed = true;
    }
    transaction.commit()?;
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::super::storage::prepare_connection;
    use super::*;

    fn database() -> Connection {
        let (connection, _) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
        connection
            .execute_batch(
                r"INSERT INTO games (game_id, executable_path, registered_window_title, last_played_at)
                  VALUES ('game', 'C:\Games\Title\game.exe', 'Title', '2026-01-02 10:00:00');",
            )
            .unwrap();
        connection
    }

    fn minutes(first: usize) -> Vec<u8> {
        let mut minutes = vec![0; ACTIVITY_BITMAP_BYTES];
        minutes[first / 8] |= 1 << (first % 8);
        minutes
    }

    fn play(connection: &Connection, date: &str, seconds: i64, minute: usize) {
        connection
            .execute(
                "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds, activity_minutes)
                 VALUES ('game', ?1, ?2, ?3)",
                params![date, seconds, minutes(minute)],
            )
            .unwrap();
    }

    fn day(date: &str, seconds: i64, minute: usize) -> SharedDay {
        SharedDay {
            date: date.to_owned(),
            seconds,
            minutes: minutes(minute),
        }
    }

    fn combined(connection: &Connection) -> Vec<(String, i64, Vec<u8>)> {
        connection
            .prepare(
                "SELECT local_date, playtime_seconds, activity_minutes FROM combined_daily_playtimes
                 WHERE game_id = 'game' ORDER BY local_date",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn adds_up_the_playtime_of_all_pcs_and_takes_the_latest_play() {
        let mut connection = database();
        play(&connection, "2026-01-01", 600, 10);
        play(&connection, "2026-01-02", 300, 20);
        let exported = export(&connection, &["game".to_owned()]).unwrap();
        assert_eq!(exported[0].days.len(), 2);
        assert_eq!(
            exported[0].last_played_at.as_deref(),
            Some("2026-01-02 10:00:00")
        );

        let other = SharedGame {
            game_id: "game".to_owned(),
            last_played_at: Some("2026-01-03 09:00:00".to_owned()),
            days: vec![day("2026-01-02", 120, 30), day("2026-01-03", 60, 40)],
        };
        import(
            &mut connection,
            "pc-a",
            "pc-b",
            std::slice::from_ref(&other),
        )
        .unwrap();
        let mut both = minutes(20);
        both[30 / 8] |= 1 << (30 % 8);
        assert_eq!(
            combined(&connection),
            [
                ("2026-01-01".to_owned(), 600, minutes(10)),
                ("2026-01-02".to_owned(), 420, both),
                ("2026-01-03".to_owned(), 60, minutes(40)),
            ]
        );
        let last_played: String = connection
            .query_row(
                &format!("SELECT {COMBINED_LAST_PLAYED} FROM games g"),
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(last_played, "2026-01-03 09:00:00");

        // A new file of the PC replaces what was known of it.
        import(&mut connection, "pc-a", "pc-b", &[]).unwrap();
        assert_eq!(combined(&connection).len(), 2);
        import(&mut connection, "pc-a", "pc-b", &[other]).unwrap();
        assert!(keep_only(&mut connection, &[]).unwrap());
        assert!(!keep_only(&mut connection, &[]).unwrap());
        assert_eq!(combined(&connection).len(), 2);
    }

    #[test]
    fn counts_a_day_copied_between_pcs_once() {
        let copied = SharedGame {
            game_id: "game".to_owned(),
            last_played_at: None,
            days: vec![day("2026-01-01", 600, 10)],
        };
        // The PC whose ID sorts last lets the other keep the day.
        let mut later = database();
        play(&later, "2026-01-01", 600, 10);
        import(&mut later, "pc-b", "pc-a", std::slice::from_ref(&copied)).unwrap();
        assert_eq!(export(&later, &["game".to_owned()]).unwrap()[0].days, []);
        assert_eq!(combined(&later)[0].1, 600);

        let mut first = database();
        play(&first, "2026-01-01", 600, 10);
        import(&mut first, "pc-a", "pc-b", std::slice::from_ref(&copied)).unwrap();
        assert_eq!(
            export(&first, &["game".to_owned()]).unwrap()[0].days.len(),
            1
        );
        // Until the other PC shares again without the day, it is seen twice here.
        assert_eq!(combined(&first)[0].1, 1200);
        import(&mut first, "pc-a", "pc-b", &[]).unwrap();
        assert_eq!(combined(&first)[0].1, 600);

        // A day that differs was played on both.
        let mut both = database();
        play(&both, "2026-01-01", 300, 10);
        import(&mut both, "pc-b", "pc-a", &[copied]).unwrap();
        assert_eq!(combined(&both)[0].1, 900);
    }

    #[test]
    fn refuses_a_damaged_file_without_changing_anything() {
        let mut connection = database();
        let damaged = SharedGame {
            game_id: "game".to_owned(),
            last_played_at: None,
            days: vec![SharedDay {
                date: "2026-01-01".to_owned(),
                seconds: 60,
                minutes: vec![0; 3],
            }],
        };
        assert!(import(&mut connection, "pc-a", "pc-b", &[damaged]).is_err());
        assert!(combined(&connection).is_empty());
    }
}
