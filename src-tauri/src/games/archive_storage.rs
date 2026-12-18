//! Games whose Sandboxie box has been moved to the archive: they stay in the list and come back
//! when the box is retrieved, here or on another PC.

use std::path::{Component, Path};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use super::GameResult;
use super::launcher_storage::{SandboxieConfiguration, insert_sandboxie};
use super::paths::normalize_path;
use crate::box_snapshots::{BrandRecord, DailyPlaytime, GameHistory, GameRecord, IdlePeriodRecord};

pub(crate) const ARCHIVE_SCHEMA: &str = "
CREATE TABLE game_archives (
    game_id TEXT PRIMARY KEY NOT NULL,
    archived_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
);";

/// What it takes to register the games again where their box is restored. A game whose
/// executable is not in the box's folder, as one installed outside the box, is left out.
pub(super) fn records(
    connection: &Connection,
    game_ids: &[String],
    box_folder: &Path,
) -> GameResult<Vec<GameRecord>> {
    let mut statement = connection.prepare(
        "SELECT g.user_title, g.registered_window_title, g.executable_path,
                s.virtual_executable_path, l.erogamescape_game_id, d.vndb_id
         FROM games g
         JOIN game_sandboxie_settings s ON s.game_id = g.game_id
         LEFT JOIN game_erogamescape_links l ON l.game_id = g.game_id
         LEFT JOIN game_vndb_links d ON d.game_id = g.game_id
         WHERE g.game_id = ?1",
    )?;
    let mut records = Vec::new();
    for game_id in game_ids {
        let Some((
            user_title,
            registered_window_title,
            executable_path,
            virtual_path,
            erogamescape_game_id,
            vndb_id,
        )) = statement
            .query_row([game_id], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            })
            .optional()?
        else {
            continue;
        };
        let Some(executable) = relative_to(Path::new(&executable_path), box_folder) else {
            eprintln!("Not keeping a game whose executable is outside its box: {game_id}");
            continue;
        };
        records.push(GameRecord {
            game_id: game_id.clone(),
            user_title,
            registered_window_title,
            executable,
            virtual_executable_path: virtual_path,
            erogamescape_game_id,
            vndb_id,
            history: history(connection, game_id)?,
        });
    }
    Ok(records)
}

fn history(connection: &Connection, game_id: &str) -> GameResult<GameHistory> {
    let (registered_at, last_played_at) = connection.query_row(
        "SELECT registered_at, last_played_at FROM games WHERE game_id = ?1",
        [game_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let daily_playtimes = connection
        .prepare(
            "SELECT local_date, playtime_seconds, activity_minutes FROM daily_playtimes
             WHERE game_id = ?1 ORDER BY local_date",
        )?
        .query_map([game_id], |row| {
            Ok(DailyPlaytime {
                local_date: row.get(0)?,
                playtime_seconds: row.get(1)?,
                activity_minutes: BASE64.encode(row.get::<_, Vec<u8>>(2)?),
            })
        })?
        .collect::<Result<_, _>>()?;
    // An open period belongs to a game that is still running, which it is not once its box is
    // saved; one left open by a crash is closed when the app starts.
    let idle_periods = connection
        .prepare(
            "SELECT last_input_at, started_at, ended_at, handling, review_required,
                    suggested_minutes, status, slot_milliseconds, applied_milliseconds,
                    kept_minutes
             FROM idle_periods WHERE game_id = ?1 AND status != 'open' ORDER BY started_at",
        )?
        .query_map([game_id], |row| {
            Ok(IdlePeriodRecord {
                last_input_at: row.get(0)?,
                started_at: row.get(1)?,
                ended_at: row.get(2)?,
                handling: row.get(3)?,
                review_required: row.get(4)?,
                suggested_minutes: row.get(5)?,
                status: row.get(6)?,
                slot_milliseconds: BASE64.encode(row.get::<_, Vec<u8>>(7)?),
                applied_milliseconds: BASE64.encode(row.get::<_, Vec<u8>>(8)?),
                kept_minutes: row.get(9)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let brand = connection
        .query_row(
            "SELECT l.name, l.furigana, o.erogamescape_brand_id, b.brand_name, b.furigana, b.kind
             FROM game_brand_overrides o
             LEFT JOIN local_brands l ON l.brand_id = o.local_brand_id
             LEFT JOIN erogamescape_brands b
                 ON b.erogamescape_brand_id = o.erogamescape_brand_id
             WHERE o.game_id = ?1",
            [game_id],
            |row| {
                Ok(match row.get::<_, Option<i64>>(2)? {
                    Some(id) => BrandRecord::Erogamescape {
                        id,
                        brand_name: row.get(3)?,
                        furigana: row.get(4)?,
                        brand_kind: row.get(5)?,
                    },
                    None => BrandRecord::Local {
                        name: row.get(0)?,
                        furigana: row.get(1)?,
                    },
                })
            },
        )
        .optional()?;
    Ok(GameHistory {
        registered_at,
        last_played_at,
        daily_playtimes,
        idle_periods,
        playtime_mode: setting(
            connection,
            game_id,
            "SELECT mode FROM game_playtime_mode_overrides WHERE game_id = ?1",
        )?,
        background_mute_enabled: setting(
            connection,
            game_id,
            "SELECT enabled FROM game_background_mute_enabled_overrides WHERE game_id = ?1",
        )?,
        background_mute_delay_seconds: setting(
            connection,
            game_id,
            "SELECT delay_seconds FROM game_background_mute_delay_overrides WHERE game_id = ?1",
        )?,
        brand,
    })
}

fn setting<T: rusqlite::types::FromSql>(
    connection: &Connection,
    game_id: &str,
    sql: &str,
) -> GameResult<Option<T>> {
    Ok(connection
        .query_row(sql, [game_id], |row| row.get(0))
        .optional()?)
}

/// Adds the playtime a game was given elsewhere. Of a day both PCs have, the longer one is kept:
/// a game whose box is in the archive is not played where it was archived, so the longer one
/// holds the other, and an older snapshot does not take away what was played since.
fn merge_playtime(
    transaction: &Transaction,
    game_id: &str,
    history: &GameHistory,
) -> GameResult<()> {
    for day in &history.daily_playtimes {
        transaction.execute(
            "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds, activity_minutes)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (game_id, local_date) DO UPDATE SET
                 playtime_seconds = excluded.playtime_seconds,
                 activity_minutes = excluded.activity_minutes
             WHERE excluded.playtime_seconds > daily_playtimes.playtime_seconds",
            params![
                game_id,
                day.local_date,
                day.playtime_seconds,
                BASE64.decode(&day.activity_minutes)?
            ],
        )?;
    }
    for period in &history.idle_periods {
        transaction.execute(
            "INSERT INTO idle_periods (game_id, last_input_at, started_at, ended_at, handling,
                 review_required, suggested_minutes, status, slot_milliseconds,
                 applied_milliseconds, kept_minutes)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11
             WHERE NOT EXISTS (SELECT 1 FROM idle_periods WHERE game_id = ?1 AND started_at = ?3)",
            params![
                game_id,
                period.last_input_at,
                period.started_at,
                period.ended_at,
                period.handling,
                period.review_required,
                period.suggested_minutes,
                period.status,
                BASE64.decode(&period.slot_milliseconds)?,
                BASE64.decode(&period.applied_milliseconds)?,
                period.kept_minutes
            ],
        )?;
    }
    transaction.execute(
        "UPDATE games SET last_played_at = ?2
         WHERE game_id = ?1 AND (last_played_at IS NULL OR last_played_at < ?2)",
        params![game_id, history.last_played_at],
    )?;
    Ok(())
}

/// Sets what the player chose for a game newly registered from another PC.
fn insert_settings(
    transaction: &Transaction,
    game_id: &str,
    history: &GameHistory,
) -> GameResult<()> {
    if let Some(registered_at) = &history.registered_at {
        transaction.execute(
            "UPDATE games SET registered_at = ?2 WHERE game_id = ?1",
            params![game_id, registered_at],
        )?;
    }
    if let Some(mode) = &history.playtime_mode {
        transaction.execute(
            "INSERT INTO game_playtime_mode_overrides (game_id, mode) VALUES (?1, ?2)",
            params![game_id, mode],
        )?;
    }
    if let Some(enabled) = history.background_mute_enabled {
        transaction.execute(
            "INSERT INTO game_background_mute_enabled_overrides (game_id, enabled)
             VALUES (?1, ?2)",
            params![game_id, enabled],
        )?;
    }
    if let Some(delay) = history.background_mute_delay_seconds {
        transaction.execute(
            "INSERT INTO game_background_mute_delay_overrides (game_id, delay_seconds)
             VALUES (?1, ?2)",
            params![game_id, delay],
        )?;
    }
    match &history.brand {
        None => {}
        Some(BrandRecord::Local { name, furigana }) => {
            let key = name.to_ascii_lowercase();
            transaction.execute(
                "INSERT INTO local_brands (brand_id, name, name_key, furigana)
                 VALUES (?1, ?2, ?3, ?4) ON CONFLICT (name_key) DO NOTHING",
                params![uuid::Uuid::new_v4().to_string(), name, key, furigana],
            )?;
            transaction.execute(
                "INSERT INTO game_brand_overrides (game_id, local_brand_id)
                 SELECT ?1, brand_id FROM local_brands WHERE name_key = ?2",
                params![game_id, key],
            )?;
        }
        Some(BrandRecord::Erogamescape {
            id,
            brand_name,
            furigana,
            brand_kind,
        }) => {
            // The brand is updated from ErogameScape with the rest of its entries.
            transaction.execute(
                "INSERT INTO erogamescape_brands (erogamescape_brand_id, brand_name, furigana, kind)
                 VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
                params![id, brand_name, furigana, brand_kind],
            )?;
            transaction.execute(
                "INSERT INTO game_brand_overrides (game_id, erogamescape_brand_id) VALUES (?1, ?2)",
                params![game_id, id],
            )?;
        }
    }
    Ok(())
}

pub(super) fn mark_archived(connection: &mut Connection, game_ids: &[String]) -> GameResult<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for game_id in game_ids {
        transaction.execute(
            "INSERT OR IGNORE INTO game_archives (game_id) VALUES (?1)",
            [game_id],
        )?;
    }
    transaction.commit()?;
    Ok(())
}

pub(super) fn is_archived(connection: &Connection, game_id: &str) -> GameResult<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM game_archives WHERE game_id = ?1)",
        [game_id],
        |row| row.get(0),
    )?)
}

/// A link of a game registered from another PC to an entry this PC does not have yet, which has
/// to be fetched before the game is linked to it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PendingLink {
    pub(crate) game_id: String,
    pub(crate) erogamescape_game_id: Option<i64>,
    pub(crate) vndb_id: Option<String>,
}

/// Registers the games of a box restored in `box_folder`: a game that is already registered, as
/// one archived on this PC, points to its executable there again; another is added with the
/// player's settings, linked to the ErogameScape and VNDB entries this PC knows. Either is
/// launched in the box and gets the playtime it was given elsewhere. Returns the links to entries
/// this PC does not know.
pub(super) fn restore(
    connection: &mut Connection,
    box_folder: &Path,
    box_name: &str,
    records: &[GameRecord],
) -> GameResult<Vec<PendingLink>> {
    // Sandboxie may name the folder through a link, but the games in it run from where it
    // leads, which is how they are recognized when they start.
    let box_folder = std::fs::canonicalize(box_folder).unwrap_or_else(|_| box_folder.to_owned());
    let mut pending = Vec::new();
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for record in records {
        let path = record
            .executable
            .split('/')
            .fold(box_folder.clone(), |path, part| path.join(part));
        let path = normalize_path(path.to_str().ok_or("The box folder is not valid Unicode")?)?;
        let registered = transaction
            .query_row(
                "SELECT 1 FROM games WHERE game_id = ?1",
                [&record.game_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if registered {
            transaction.execute(
                "UPDATE games SET executable_path = ?2 WHERE game_id = ?1",
                params![record.game_id, path],
            )?;
        } else {
            transaction.execute(
                "INSERT INTO games (game_id, executable_path, user_title, registered_window_title)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    record.game_id,
                    path,
                    record.user_title,
                    record.registered_window_title
                ],
            )?;
            let erogamescape_linked = transaction.execute(
                "INSERT INTO game_erogamescape_links (game_id, erogamescape_game_id)
                 SELECT ?1, erogamescape_game_id FROM erogamescape_games
                 WHERE erogamescape_game_id = ?2",
                params![record.game_id, record.erogamescape_game_id],
            )? > 0;
            let vndb_linked = transaction.execute(
                "INSERT INTO game_vndb_links (game_id, vndb_id)
                 SELECT ?1, id FROM vndb_vn WHERE id = ?2",
                params![record.game_id, record.vndb_id],
            )? > 0;
            let link = PendingLink {
                game_id: record.game_id.clone(),
                erogamescape_game_id: record.erogamescape_game_id.filter(|_| !erogamescape_linked),
                vndb_id: record.vndb_id.clone().filter(|_| !vndb_linked),
            };
            if link.erogamescape_game_id.is_some() || link.vndb_id.is_some() {
                pending.push(link);
            }
            insert_settings(&transaction, &record.game_id, &record.history)?;
        }
        merge_playtime(&transaction, &record.game_id, &record.history)?;
        insert_sandboxie(
            &transaction,
            &record.game_id,
            &SandboxieConfiguration {
                box_name: Some(box_name.to_owned()),
                virtual_executable_path: record.virtual_executable_path.clone(),
            },
        )?;
        transaction.execute(
            "DELETE FROM game_archives WHERE game_id = ?1",
            [&record.game_id],
        )?;
    }
    transaction.commit()?;
    Ok(pending)
}

/// The path of `path` below `folder`, separated by `/`, comparing names as Windows does. Both
/// are resolved first, since a box's folder may be reached through a link.
fn relative_to(path: &Path, folder: &Path) -> Option<String> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let folder = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_owned());
    let mut parts = path.components();
    for expected in folder.components() {
        let part = parts.next()?;
        if part.as_os_str().to_str()?.to_lowercase()
            != expected.as_os_str().to_str()?.to_lowercase()
        {
            return None;
        }
    }
    let relative = parts
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    (!relative.is_empty()).then(|| relative.join("/"))
}

#[cfg(test)]
mod tests {
    use super::super::storage::prepare_connection;
    use super::*;

    fn database() -> Connection {
        let (connection, _) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
        connection
    }

    fn record(game_id: &str, executable: &str) -> GameRecord {
        GameRecord {
            game_id: game_id.to_owned(),
            user_title: Some("User title".to_owned()),
            registered_window_title: "Window title".to_owned(),
            executable: executable.to_owned(),
            virtual_executable_path: r"C:\Games\Title\game.exe".to_owned(),
            erogamescape_game_id: Some(10),
            vndb_id: Some("v1".to_owned()),
            history: GameHistory::default(),
        }
    }

    #[test]
    fn keeps_the_executable_relative_to_the_box_folder() {
        assert_eq!(
            relative_to(
                Path::new(r"C:\Sandbox\User\BoxA\drive\C\Games\game.exe"),
                Path::new(r"c:\sandbox\user\boxa")
            )
            .as_deref(),
            Some("drive/C/Games/game.exe")
        );
        assert_eq!(
            relative_to(
                Path::new(r"C:\Games\game.exe"),
                Path::new(r"C:\Sandbox\User\BoxA")
            ),
            None
        );
        assert_eq!(
            relative_to(
                Path::new(r"C:\Sandbox\User\BoxA"),
                Path::new(r"C:\Sandbox\User\BoxA")
            ),
            None
        );
    }

    #[test]
    fn archives_and_restores_games_here_or_on_another_pc() {
        let mut connection = database();
        connection
            .execute_batch(
                r"INSERT INTO games (game_id, executable_path, user_title, registered_window_title)
                  VALUES ('here', 'C:\Sandbox\User\BoxA\drive\C\Games\Here\game.exe', NULL, 'Here');
                  INSERT INTO game_sandboxie_settings VALUES ('here', NULL, 'C:\Games\Here\game.exe');
                  INSERT INTO game_launcher_steps VALUES ('here', 0, 'sandboxie');
                  INSERT INTO erogamescape_games (erogamescape_game_id) VALUES (10);",
            )
            .unwrap();
        let records = records(
            &connection,
            &["here".to_owned(), "missing".to_owned()],
            Path::new(r"C:\Sandbox\User\BoxA"),
        )
        .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].executable, "drive/C/Games/Here/game.exe");
        assert_eq!(
            records[0].virtual_executable_path,
            r"C:\Games\Here\game.exe"
        );

        mark_archived(&mut connection, &["here".to_owned()]).unwrap();
        mark_archived(&mut connection, &["here".to_owned()]).unwrap();
        assert!(is_archived(&connection, "here").unwrap());

        let other = record("other", "drive/C/Games/Title/game.exe");
        let pending = restore(
            &mut connection,
            Path::new(r"C:\Sandbox\Someone\BoxB"),
            "BoxB",
            &[records[0].clone(), other],
        )
        .unwrap();
        // The VNDB entry is unknown here, so it is left to be fetched.
        assert_eq!(
            pending,
            [PendingLink {
                game_id: "other".to_owned(),
                erogamescape_game_id: None,
                vndb_id: Some("v1".to_owned()),
            }]
        );
        assert!(!is_archived(&connection, "here").unwrap());
        let games: Vec<(String, String, Option<String>, String, String)> = connection
            .prepare(
                "SELECT g.game_id, g.executable_path, s.box_name, s.virtual_executable_path,
                        l.launcher_type
                 FROM games g JOIN game_sandboxie_settings s ON s.game_id = g.game_id
                 JOIN game_launcher_steps l ON l.game_id = g.game_id ORDER BY g.game_id",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            games,
            [
                (
                    "here".to_owned(),
                    r"C:\Sandbox\Someone\BoxB\drive\C\Games\Here\game.exe".to_owned(),
                    Some("BoxB".to_owned()),
                    r"C:\Games\Here\game.exe".to_owned(),
                    "sandboxie".to_owned()
                ),
                (
                    "other".to_owned(),
                    r"C:\Sandbox\Someone\BoxB\drive\C\Games\Title\game.exe".to_owned(),
                    Some("BoxB".to_owned()),
                    r"C:\Games\Title\game.exe".to_owned(),
                    "sandboxie".to_owned()
                ),
            ]
        );
        let other: (Option<String>, String, Option<i64>, Option<String>) = connection
            .query_row(
                "SELECT g.user_title, g.registered_window_title, l.erogamescape_game_id, d.vndb_id
                 FROM games g
                 LEFT JOIN game_erogamescape_links l ON l.game_id = g.game_id
                 LEFT JOIN game_vndb_links d ON d.game_id = g.game_id
                 WHERE g.game_id = 'other'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            other,
            (
                Some("User title".to_owned()),
                "Window title".to_owned(),
                Some(10),
                None
            )
        );
    }

    #[test]
    fn a_game_at_the_place_of_another_is_not_restored_partly() {
        let mut connection = database();
        connection
            .execute_batch(
                r"INSERT INTO games (game_id, executable_path, registered_window_title)
                  VALUES ('existing', 'C:\Sandbox\User\BoxA\drive\C\Games\Title\game.exe', 'Existing');",
            )
            .unwrap();
        let result = restore(
            &mut connection,
            Path::new(r"C:\Sandbox\User\BoxA"),
            "BoxA",
            &[
                record("first", "drive/C/Games/First/game.exe"),
                record("second", "drive/C/Games/Title/game.exe"),
            ],
        );
        assert!(result.is_err());
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM games", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    /// A game in `BoxA`, played on two days with an idle period, with every setting the player
    /// can choose for it.
    fn played_game(connection: &Connection, brand: &str) {
        let minutes = format!("X'{}'", "00".repeat(180));
        connection
            .execute_batch(&format!(
                r"INSERT INTO games (game_id, executable_path, registered_window_title,
                                     registered_at, last_played_at)
                  VALUES ('played', 'C:\Sandbox\User\BoxA\drive\C\Games\Title\game.exe', 'Title',
                          '2026-01-01 00:00:00', '2026-01-03 10:00:00');
                  INSERT INTO game_sandboxie_settings VALUES ('played', 'BoxA', 'C:\Games\Title\game.exe');
                  INSERT INTO game_launcher_steps VALUES ('played', 0, 'sandboxie');
                  INSERT INTO daily_playtimes VALUES ('played', '2026-01-02', 600, {minutes});
                  INSERT INTO daily_playtimes VALUES ('played', '2026-01-03', 1200, {minutes});
                  INSERT INTO idle_periods (game_id, last_input_at, started_at, ended_at, handling,
                      review_required, suggested_minutes, status, slot_milliseconds,
                      applied_milliseconds, kept_minutes)
                  VALUES ('played', '2026-01-03 09:00:00', '2026-01-03 09:05:00',
                          '2026-01-03 09:20:00', 'exclude', 1, 5, 'unreviewed', X'1027', X'0000', 0);
                  INSERT INTO idle_periods (game_id, last_input_at, started_at, ended_at, handling,
                      review_required, suggested_minutes, status, slot_milliseconds,
                      applied_milliseconds, kept_minutes)
                  VALUES ('played', '2026-01-03 09:50:00', '2026-01-03 09:55:00',
                          '2026-01-03 10:00:00', 'exclude', 1, 5, 'open', X'1027', X'0000', 0);
                  INSERT INTO game_playtime_mode_overrides VALUES ('played', 'active');
                  INSERT INTO game_background_mute_enabled_overrides VALUES ('played', 0);
                  INSERT INTO game_background_mute_delay_overrides VALUES ('played', 15);
                  {brand}"
            ))
            .unwrap();
    }

    fn days(connection: &Connection) -> Vec<(String, i64)> {
        connection
            .prepare("SELECT local_date, playtime_seconds FROM daily_playtimes ORDER BY local_date")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn count(connection: &Connection, table: &str) -> i64 {
        connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    #[test]
    fn carries_the_playtime_and_settings_of_a_game_to_another_pc() {
        let source = database();
        played_game(
            &source,
            "INSERT INTO local_brands VALUES ('local-1', 'Brand', 'brand', 'ぶらんど');
             INSERT INTO game_brand_overrides VALUES ('played', 'local-1', NULL);",
        );
        let records = records(
            &source,
            &["played".to_owned()],
            Path::new(r"C:\Sandbox\User\BoxA"),
        )
        .unwrap();
        // A snapshot keeps the record as JSON.
        let records: Vec<GameRecord> =
            serde_json::from_str(&serde_json::to_string(&records).unwrap()).unwrap();
        assert_eq!(records[0].history.idle_periods.len(), 1);

        let mut target = database();
        restore(
            &mut target,
            Path::new(r"C:\Sandbox\Someone\BoxA"),
            "BoxA",
            &records,
        )
        .unwrap();
        assert_eq!(
            days(&target),
            [
                ("2026-01-02".to_owned(), 600),
                ("2026-01-03".to_owned(), 1200)
            ]
        );
        let (registered_at, last_played_at): (String, String) = target
            .query_row(
                "SELECT registered_at, last_played_at FROM games",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(registered_at, "2026-01-01 00:00:00");
        assert_eq!(last_played_at, "2026-01-03 10:00:00");
        let period: (String, Vec<u8>) = target
            .query_row(
                "SELECT status, slot_milliseconds FROM idle_periods",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(period, ("unreviewed".to_owned(), vec![0x10, 0x27]));
        let settings: (String, bool, i64, String) = target
            .query_row(
                "SELECT m.mode, e.enabled, d.delay_seconds, b.name
                 FROM game_playtime_mode_overrides m
                 JOIN game_background_mute_enabled_overrides e ON e.game_id = m.game_id
                 JOIN game_background_mute_delay_overrides d ON d.game_id = m.game_id
                 JOIN game_brand_overrides o ON o.game_id = m.game_id
                 JOIN local_brands b ON b.brand_id = o.local_brand_id",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            settings,
            ("active".to_owned(), false, 15, "Brand".to_owned())
        );
    }

    #[test]
    fn uses_the_brand_of_the_same_name_or_the_erogamescape_brand_on_another_pc() {
        let source = database();
        played_game(
            &source,
            "INSERT INTO local_brands VALUES ('local-1', 'Brand', 'brand', NULL);
             INSERT INTO game_brand_overrides VALUES ('played', 'local-1', NULL);",
        );
        let local = records(
            &source,
            &["played".to_owned()],
            Path::new(r"C:\Sandbox\User\BoxA"),
        )
        .unwrap();
        let mut target = database();
        target
            .execute_batch("INSERT INTO local_brands VALUES ('here', 'BRAND', 'brand', NULL);")
            .unwrap();
        restore(
            &mut target,
            Path::new(r"C:\Sandbox\User\BoxA"),
            "BoxA",
            &local,
        )
        .unwrap();
        let brand: String = target
            .query_row(
                "SELECT local_brand_id FROM game_brand_overrides",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(brand, "here");
        assert_eq!(count(&target, "local_brands"), 1);

        let source = database();
        played_game(
            &source,
            "INSERT INTO erogamescape_brands VALUES (7, 'Brand', 'ぶらんど', 'CORPORATION');
             INSERT INTO game_brand_overrides VALUES ('played', NULL, 7);",
        );
        let erogamescape = records(
            &source,
            &["played".to_owned()],
            Path::new(r"C:\Sandbox\User\BoxA"),
        )
        .unwrap();
        let mut target = database();
        restore(
            &mut target,
            Path::new(r"C:\Sandbox\User\BoxA"),
            "BoxA",
            &erogamescape,
        )
        .unwrap();
        let brand: (i64, String) = target
            .query_row(
                "SELECT o.erogamescape_brand_id, b.brand_name FROM game_brand_overrides o
                 JOIN erogamescape_brands b USING (erogamescape_brand_id)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(brand, (7, "Brand".to_owned()));
    }

    #[test]
    fn keeps_the_longer_playtime_of_each_day_when_a_game_comes_back() {
        let mut connection = database();
        played_game(&connection, "");
        let mut records = records(
            &connection,
            &["played".to_owned()],
            Path::new(r"C:\Sandbox\User\BoxA"),
        )
        .unwrap();
        // Played on another PC after the 3rd, and on this one only on the 2nd since then.
        let history = &mut records[0].history;
        history.daily_playtimes[0].playtime_seconds = 300;
        history.daily_playtimes[1].playtime_seconds = 1800;
        let mut later = history.daily_playtimes[1].clone();
        later.local_date = "2026-01-04".to_owned();
        history.daily_playtimes.push(later);
        history.last_played_at = Some("2026-01-04 10:00:00".to_owned());
        history.playtime_mode = Some("running".to_owned());
        connection
            .execute(
                "UPDATE daily_playtimes SET playtime_seconds = 900 WHERE local_date = '2026-01-02'",
                [],
            )
            .unwrap();
        mark_archived(&mut connection, &["played".to_owned()]).unwrap();

        restore(
            &mut connection,
            Path::new(r"C:\Sandbox\User\BoxA"),
            "BoxA",
            &records,
        )
        .unwrap();
        assert_eq!(
            days(&connection),
            [
                ("2026-01-02".to_owned(), 900),
                ("2026-01-03".to_owned(), 1800),
                ("2026-01-04".to_owned(), 1800)
            ]
        );
        let last_played_at: String = connection
            .query_row("SELECT last_played_at FROM games", [], |row| row.get(0))
            .unwrap();
        assert_eq!(last_played_at, "2026-01-04 10:00:00");
        // The idle period this PC has is not added again, and its settings stay.
        assert_eq!(count(&connection, "idle_periods"), 2);
        let mode: String = connection
            .query_row("SELECT mode FROM game_playtime_mode_overrides", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(mode, "active");
    }

    #[test]
    fn registers_a_game_where_a_linked_box_folder_leads() {
        let root = std::env::temp_dir().join(format!("primula-archive-{}", uuid::Uuid::new_v4()));
        let target = root.join("target");
        let link = root.join("link");
        std::fs::create_dir_all(target.join("BoxA")).unwrap();
        let created = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(&link)
            .arg(&target)
            .output()
            .unwrap();
        assert!(created.status.success(), "{created:?}");

        let mut connection = database();
        let result = restore(
            &mut connection,
            &link.join("BoxA"),
            "BoxA",
            &[record("game", "drive/C/Games/Title/game.exe")],
        );
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&root);
        result.unwrap();
        let path: String = connection
            .query_row("SELECT executable_path FROM games", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            path,
            normalize_path(
                target
                    .join(r"BoxA\drive\C\Games\Title\game.exe")
                    .to_str()
                    .unwrap()
            )
            .unwrap()
        );
    }
}
