//! Games whose Sandboxie box has been moved to the archive: they stay in the list and come back
//! when the box is retrieved, here or on another PC.

use std::path::{Component, Path};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::GameResult;
use super::launcher_storage::{SandboxieConfiguration, insert_sandboxie};
use super::paths::normalize_path;
use crate::box_snapshots::GameRecord;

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
        });
    }
    Ok(records)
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
/// one archived on this PC, points to its executable there again; another is added, linked to
/// the ErogameScape and VNDB entries this PC knows. Either is launched in the box. Returns the
/// links to entries this PC does not know.
pub(super) fn restore(
    connection: &mut Connection,
    box_folder: &Path,
    box_name: &str,
    records: &[GameRecord],
) -> GameResult<Vec<PendingLink>> {
    let mut pending = Vec::new();
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for record in records {
        let path = record
            .executable
            .split('/')
            .fold(box_folder.to_owned(), |path, part| path.join(part));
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
        }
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
}
