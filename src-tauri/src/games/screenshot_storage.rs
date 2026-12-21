//! The folder each game's screenshots are saved in. It is chosen from the title at the first
//! screenshot and kept, so that the screenshots stay with the game when its title changes.

use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, params};

use super::GameResult;

pub(crate) const SCREENSHOT_SCHEMA: &str = "
CREATE TABLE game_screenshot_folders (
    game_id TEXT PRIMARY KEY NOT NULL,
    folder TEXT NOT NULL COLLATE WINDOWS_PATH UNIQUE,
    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
);";

pub(super) fn folder(connection: &Connection, game_id: &str) -> GameResult<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT folder FROM game_screenshot_folders WHERE game_id = ?1",
            [game_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// Every game's folder, by game ID.
pub(super) fn folders(
    connection: &Connection,
) -> GameResult<std::collections::HashMap<String, String>> {
    let mut statement =
        connection.prepare("SELECT game_id, folder FROM game_screenshot_folders")?;
    let folders = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(folders)
}

/// Returns the game's folder, or records the first of `candidates` that no other game uses.
pub(super) fn assign_folder(
    connection: &mut Connection,
    game_id: &str,
    candidates: impl IntoIterator<Item = String>,
) -> GameResult<String> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(folder) = folder(&transaction, game_id)? {
        return Ok(folder);
    }
    for candidate in candidates {
        match transaction.execute(
            "INSERT INTO game_screenshot_folders (game_id, folder) VALUES (?1, ?2)",
            params![game_id, candidate],
        ) {
            Ok(_) => {
                transaction.commit()?;
                return Ok(candidate);
            }
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == ErrorCode::ConstraintViolation
                    && error.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE => {}
            Err(error) => return Err(error.into()),
        }
    }
    Err("No screenshot folder is free".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::storage::prepare_connection;

    fn database() -> Connection {
        let (db, _) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
        db.execute_batch(
            "INSERT INTO games (game_id, executable_path, registered_window_title)
             VALUES ('a', 'C:\\Games\\A\\game.exe', 'Title'),
                    ('b', 'C:\\Games\\B\\game.exe', 'Title');",
        )
        .unwrap();
        db
    }

    fn candidates(base: &str) -> impl Iterator<Item = String> {
        let base = base.to_owned();
        std::iter::once(base.clone()).chain((2..).map(move |n| format!("{base} ({n})")))
    }

    #[test]
    fn keeps_the_first_folder_and_gives_other_games_another() {
        let mut db = database();
        let a = assign_folder(&mut db, "a", candidates(r"C:\Pictures\Primula\Title")).unwrap();
        assert_eq!(a, r"C:\Pictures\Primula\Title");
        // Another title later does not move the folder.
        let again = assign_folder(&mut db, "a", candidates(r"C:\Pictures\Primula\New")).unwrap();
        assert_eq!(again, a);
        // Paths are compared as Windows compares them.
        let b = assign_folder(&mut db, "b", candidates(r"c:\pictures\primula\TITLE")).unwrap();
        assert_eq!(b, r"c:\pictures\primula\TITLE (2)");
        assert_eq!(folder(&db, "b").unwrap().as_deref(), Some(b.as_str()));
        assert_eq!(
            folders(&db).unwrap(),
            std::collections::HashMap::from([("a".to_owned(), a), ("b".to_owned(), b)])
        );
    }

    #[test]
    fn forgets_the_folder_of_a_deleted_game() {
        let mut db = database();
        assign_folder(&mut db, "a", candidates(r"C:\Pictures\Primula\Title")).unwrap();
        db.execute("DELETE FROM games WHERE game_id = 'a'", [])
            .unwrap();
        assert_eq!(folder(&db, "a").unwrap(), None);
        let b = assign_folder(&mut db, "b", candidates(r"C:\Pictures\Primula\Title")).unwrap();
        assert_eq!(b, r"C:\Pictures\Primula\Title");
    }
}
