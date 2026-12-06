use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use tauri::Manager;

use super::GameResult as StorageResult;
use super::paths::{check_comparison, compare_paths};
use super::storage::database_path;

const DATABASE_NAME: &str = "audio-restore.sqlite3";
const SCHEMA_VERSION: i64 = 1;
const AUDIO_RESTORE_JOURNAL_SCHEMA: &str = "
CREATE TABLE audio_restore_journal (
    session_identifier TEXT NOT NULL,
    executable_path TEXT NOT NULL COLLATE WINDOWS_PATH,
    game_id TEXT,
    original_volume REAL NOT NULL
        CHECK (original_volume BETWEEN 0.0 AND 1.0),
    original_muted INTEGER NOT NULL
        CHECK (original_muted IN (0, 1)),
    last_volume REAL NOT NULL
        CHECK (last_volume BETWEEN 0.0 AND 1.0),
    last_muted INTEGER NOT NULL
        CHECK (last_muted IN (0, 1)),
    pending_volume REAL
        CHECK (pending_volume IS NULL OR pending_volume BETWEEN 0.0 AND 1.0),
    pending_muted INTEGER
        CHECK (pending_muted IS NULL OR pending_muted IN (0, 1)),
    externally_modified INTEGER NOT NULL DEFAULT 0
        CHECK (externally_modified IN (0, 1)),
    manual_review INTEGER NOT NULL DEFAULT 0
        CHECK (manual_review IN (0, 1)),
    recorded_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (session_identifier, executable_path),
    CHECK ((pending_volume IS NULL) = (pending_muted IS NULL))
);";

#[derive(Clone, Debug)]
pub(crate) struct AudioRestoreRecord {
    pub(crate) session_identifier: String,
    pub(crate) executable_path: String,
    pub(crate) game_id: Option<String>,
    pub(crate) original_volume: f32,
    pub(crate) original_muted: bool,
    pub(crate) last_volume: f32,
    pub(crate) last_muted: bool,
    pub(crate) pending_volume: Option<f32>,
    pub(crate) pending_muted: Option<bool>,
    pub(crate) externally_modified: bool,
    pub(crate) manual_review: bool,
}

pub(crate) struct AudioRestoreJournal {
    connection: Connection,
    comparison_failed: Arc<AtomicBool>,
}

impl AudioRestoreJournal {
    #[cfg(test)]
    pub(crate) fn in_memory() -> Self {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .create_collation("WINDOWS_PATH", |left, right| left.cmp(right))
            .unwrap();
        connection
            .execute_batch(AUDIO_RESTORE_JOURNAL_SCHEMA)
            .unwrap();
        Self {
            connection,
            comparison_failed: Arc::new(AtomicBool::new(false)),
        }
    }

    #[cfg(test)]
    pub(crate) fn execute_batch(&self, sql: &str) {
        self.connection.execute_batch(sql).unwrap();
    }

    pub(crate) fn open(app: &tauri::AppHandle) -> StorageResult<Option<Self>> {
        let path = app.path().app_data_dir()?.join(DATABASE_NAME);
        Self::open_paths(&path, &database_path(app)?)
    }

    fn open_paths(path: &Path, game_path: &Path) -> StorageResult<Option<Self>> {
        if !path.try_exists()? && !game_path.try_exists()? {
            return Ok(None);
        }
        Ok(Some(Self::open_at(path)?))
    }

    pub(super) fn open_at(path: &Path) -> StorageResult<Self> {
        let mut connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        connection.busy_timeout(Duration::ZERO)?;
        let comparison_failed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&comparison_failed);
        connection.create_collation("WINDOWS_PATH", move |left, right| {
            compare_paths(left, right, &flag)
        })?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let version: i64 =
                transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
            match version {
                0 => {
                    transaction.execute_batch(AUDIO_RESTORE_JOURNAL_SCHEMA)?;
                    transaction.execute_batch("PRAGMA user_version = 1;")?;
                }
                SCHEMA_VERSION => {}
                _ => {
                    return Err(format!(
                        "Unsupported audio restore database schema version: {version}"
                    )
                    .into());
                }
            }
            transaction.commit()?;
        } else if version != SCHEMA_VERSION {
            return Err(
                format!("Unsupported audio restore database schema version: {version}").into(),
            );
        }
        Ok(Self {
            connection,
            comparison_failed,
        })
    }

    pub(crate) fn records(&self) -> StorageResult<Vec<AudioRestoreRecord>> {
        read_records(&self.connection)
    }

    fn write(
        &mut self,
        operation: impl FnOnce(&Connection) -> StorageResult<()>,
    ) -> StorageResult<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        operation(&transaction)?;
        check_comparison(&self.comparison_failed)?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn mark_manual_review(
        &mut self,
        session_identifier: &str,
        executable_path: &str,
    ) -> StorageResult<()> {
        self.write(|connection| {
            connection.execute(
                "UPDATE audio_restore_journal SET manual_review = 1
                 WHERE session_identifier = ?1 AND executable_path = ?2",
                params![session_identifier, executable_path],
            )?;
            Ok(())
        })
    }

    /// Lets automatic control resume on a reviewed record whose session has Primula's volume again.
    pub(crate) fn clear_manual_review(
        &mut self,
        session_identifier: &str,
        executable_path: &str,
    ) -> StorageResult<()> {
        self.write(|connection| {
            let changed = connection.execute(
                "UPDATE audio_restore_journal SET manual_review = 0
                 WHERE session_identifier = ?1 AND executable_path = ?2
                   AND externally_modified = 0 AND manual_review = 1",
                params![session_identifier, executable_path],
            )?;
            if changed != 1 {
                return Err("Audio review record is unavailable".into());
            }
            Ok(())
        })
    }

    pub(crate) fn begin_change(
        &mut self,
        record: &AudioRestoreRecord,
        target_volume: f32,
        target_muted: bool,
    ) -> StorageResult<()> {
        self.write(|connection| begin_change(connection, record, target_volume, target_muted))
    }

    pub(crate) fn complete_change(
        &mut self,
        session_identifier: &str,
        executable_path: &str,
        volume: f32,
        muted: bool,
    ) -> StorageResult<()> {
        self.write(|connection| {
            complete_change(
                connection,
                session_identifier,
                executable_path,
                volume,
                muted,
            )
        })
    }

    pub(crate) fn mark_external(
        &mut self,
        session_identifier: &str,
        executable_path: &str,
    ) -> StorageResult<()> {
        self.write(|connection| mark_external(connection, session_identifier, executable_path))
    }

    pub(crate) fn delete(
        &mut self,
        session_identifier: &str,
        executable_path: &str,
    ) -> StorageResult<()> {
        self.write(|connection| delete(connection, session_identifier, executable_path))
    }
}

fn read_records(connection: &Connection) -> StorageResult<Vec<AudioRestoreRecord>> {
    let mut statement = connection.prepare(
        "SELECT session_identifier, executable_path, game_id,
                original_volume, original_muted, last_volume, last_muted,
                pending_volume, pending_muted, externally_modified, manual_review
         FROM audio_restore_journal",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(AudioRestoreRecord {
            session_identifier: row.get(0)?,
            executable_path: row.get(1)?,
            game_id: row.get(2)?,
            original_volume: row.get(3)?,
            original_muted: row.get(4)?,
            last_volume: row.get(5)?,
            last_muted: row.get(6)?,
            pending_volume: row.get(7)?,
            pending_muted: row.get(8)?,
            externally_modified: row.get(9)?,
            manual_review: row.get(10)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn begin_change(
    connection: &Connection,
    record: &AudioRestoreRecord,
    target_volume: f32,
    target_muted: bool,
) -> StorageResult<()> {
    let changed = connection.execute(
        "INSERT INTO audio_restore_journal (
            session_identifier, executable_path, game_id,
            original_volume, original_muted, last_volume, last_muted,
            pending_volume, pending_muted
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(session_identifier, executable_path) DO UPDATE SET
            pending_volume = excluded.pending_volume,
            pending_muted = excluded.pending_muted
         WHERE audio_restore_journal.externally_modified = 0
           AND audio_restore_journal.manual_review = 0",
        params![
            record.session_identifier,
            record.executable_path,
            record.game_id,
            record.original_volume,
            record.original_muted,
            record.last_volume,
            record.last_muted,
            target_volume,
            target_muted,
        ],
    )?;
    if changed != 1 {
        return Err("Audio restore record is externally modified".into());
    }
    Ok(())
}

fn complete_change(
    connection: &Connection,
    session_identifier: &str,
    executable_path: &str,
    volume: f32,
    muted: bool,
) -> StorageResult<()> {
    let changed = connection.execute(
        "UPDATE audio_restore_journal
         SET last_volume = ?3, last_muted = ?4,
             pending_volume = NULL, pending_muted = NULL
         WHERE session_identifier = ?1 AND executable_path = ?2
           AND externally_modified = 0 AND manual_review = 0",
        params![session_identifier, executable_path, volume, muted],
    )?;
    if changed != 1 {
        return Err("Audio restore record is unavailable".into());
    }
    Ok(())
}

fn mark_external(
    connection: &Connection,
    session_identifier: &str,
    executable_path: &str,
) -> StorageResult<()> {
    connection.execute(
        "UPDATE audio_restore_journal
         SET externally_modified = 1, pending_volume = NULL, pending_muted = NULL
         WHERE session_identifier = ?1 AND executable_path = ?2",
        params![session_identifier, executable_path],
    )?;
    Ok(())
}

fn delete(
    connection: &Connection,
    session_identifier: &str,
    executable_path: &str,
) -> StorageResult<()> {
    connection.execute(
        "DELETE FROM audio_restore_journal
         WHERE session_identifier = ?1 AND executable_path = ?2",
        params![session_identifier, executable_path],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal_database() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .create_collation("WINDOWS_PATH", |left, right| left.cmp(right))
            .unwrap();
        connection
            .execute_batch(AUDIO_RESTORE_JOURNAL_SCHEMA)
            .unwrap();
        connection
    }

    fn record() -> AudioRestoreRecord {
        AudioRestoreRecord {
            session_identifier: "session".to_owned(),
            executable_path: r"C:\Games\game.exe".to_owned(),
            game_id: Some("game".to_owned()),
            original_volume: 0.8,
            original_muted: false,
            last_volume: 0.8,
            last_muted: false,
            pending_volume: None,
            pending_muted: None,
            externally_modified: false,
            manual_review: false,
        }
    }

    #[test]
    fn existing_journal_is_recovered_without_a_game_database() {
        let id = uuid::Uuid::new_v4();
        let journal_path = std::env::temp_dir().join(format!("primula-audio-{id}.sqlite3"));
        let game_path = std::env::temp_dir().join(format!("primula-games-{id}.sqlite3"));
        assert!(
            AudioRestoreJournal::open_paths(&journal_path, &game_path)
                .unwrap()
                .is_none()
        );
        assert!(!journal_path.exists());

        let mut journal = AudioRestoreJournal::open_at(&journal_path).unwrap();
        journal.begin_change(&record(), 0.4, false).unwrap();
        journal
            .mark_manual_review("session", r"C:\Games\game.exe")
            .unwrap();
        drop(journal);

        let journal = AudioRestoreJournal::open_paths(&journal_path, &game_path)
            .unwrap()
            .unwrap();
        let records = journal.records().unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0].manual_review);
        assert!(!game_path.exists());
        drop(journal);
        std::fs::remove_file(journal_path).unwrap();
    }

    #[test]
    fn game_database_triggers_creation_of_an_empty_journal() {
        let id = uuid::Uuid::new_v4();
        let journal_path = std::env::temp_dir().join(format!("primula-audio-{id}.sqlite3"));
        let game_path = std::env::temp_dir().join(format!("primula-games-{id}.sqlite3"));
        drop(Connection::open(&game_path).unwrap());
        let journal = AudioRestoreJournal::open_paths(&journal_path, &game_path)
            .unwrap()
            .unwrap();
        assert!(journal.records().unwrap().is_empty());
        drop(journal);
        std::fs::remove_file(game_path).unwrap();
        std::fs::remove_file(journal_path).unwrap();
    }

    #[test]
    fn journal_fails_promptly_when_locked_and_uses_windows_path_collation() {
        let path =
            std::env::temp_dir().join(format!("primula-audio-{}.sqlite3", uuid::Uuid::new_v4()));
        let mut journal = AudioRestoreJournal::open_at(&path).unwrap();
        journal.begin_change(&record(), 0.4, false).unwrap();
        let lock = Connection::open(&path).unwrap();
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        let start = std::time::Instant::now();
        assert!(journal.begin_change(&record(), 0.2, false).is_err());
        assert!(start.elapsed() < Duration::from_secs(2));
        lock.execute_batch("ROLLBACK").unwrap();
        drop(lock);
        journal.delete("session", r"c:\games\GAME.exe").unwrap();
        assert!(journal.records().unwrap().is_empty());
        drop(journal);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn unsupported_journal_schema_is_rejected_without_changes() {
        let path =
            std::env::temp_dir().join(format!("primula-audio-{}.sqlite3", uuid::Uuid::new_v4()));
        let connection = Connection::open(&path).unwrap();
        connection.pragma_update(None, "user_version", 42).unwrap();
        drop(connection);
        assert!(AudioRestoreJournal::open_at(&path).is_err());
        let connection = Connection::open(&path).unwrap();
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 42);
        drop(connection);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn failed_path_comparison_rolls_back_journal_write() {
        let mut journal = AudioRestoreJournal::in_memory();
        journal
            .comparison_failed
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(journal.begin_change(&record(), 0.4, false).is_err());
        assert!(journal.records().unwrap().is_empty());
    }

    #[test]
    fn journal_tracks_pending_and_completed_changes_without_replacing_baseline() {
        let connection = journal_database();
        let original = record();

        begin_change(&connection, &original, 0.4, false).unwrap();
        let pending = read_records(&connection).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].original_volume, 0.8);
        assert_eq!(pending[0].pending_volume, Some(0.4));
        assert_eq!(pending[0].pending_muted, Some(false));

        complete_change(&connection, "session", r"C:\Games\game.exe", 0.4, false).unwrap();
        let completed = read_records(&connection).unwrap();
        assert_eq!(completed[0].last_volume, 0.4);
        assert_eq!(completed[0].pending_volume, None);

        begin_change(&connection, &completed[0], 0.2, false).unwrap();
        let next = read_records(&connection).unwrap();
        assert_eq!(next[0].original_volume, 0.8);
        assert_eq!(next[0].last_volume, 0.4);
        assert_eq!(next[0].pending_volume, Some(0.2));
    }

    #[test]
    fn external_change_marks_record_and_prevents_further_automation() {
        let connection = journal_database();
        let original = record();
        begin_change(&connection, &original, 0.4, false).unwrap();
        mark_external(&connection, "session", r"C:\Games\game.exe").unwrap();

        let externally_modified = read_records(&connection).unwrap().remove(0);
        assert!(externally_modified.externally_modified);
        assert_eq!(externally_modified.pending_volume, None);
        assert!(begin_change(&connection, &externally_modified, 0.2, false).is_err());
    }

    #[test]
    fn manual_review_persists_and_blocks_new_changes_until_deleted() {
        let mut journal = AudioRestoreJournal::in_memory();
        let original = record();
        journal.begin_change(&original, 0.4, false).unwrap();
        journal
            .complete_change("session", r"C:\Games\game.exe", 0.4, false)
            .unwrap();
        journal
            .mark_manual_review("session", r"C:\Games\game.exe")
            .unwrap();

        let saved = journal.records().unwrap().remove(0);
        assert!(saved.manual_review);
        assert!(journal.begin_change(&original, 0.2, false).is_err());
        assert!(
            journal
                .complete_change("session", r"C:\Games\game.exe", 0.2, false)
                .is_err()
        );
        journal.delete("session", r"C:\Games\game.exe").unwrap();
        assert!(journal.records().unwrap().is_empty());
        journal.begin_change(&original, 0.2, false).unwrap();
    }

    #[test]
    fn cleared_review_accepts_changes_again() {
        let mut journal = AudioRestoreJournal::in_memory();
        let original = record();
        journal.begin_change(&original, 0.4, false).unwrap();
        journal
            .complete_change("session", r"C:\Games\game.exe", 0.4, false)
            .unwrap();
        journal
            .mark_manual_review("session", r"C:\Games\game.exe")
            .unwrap();

        journal
            .clear_manual_review("session", r"C:\Games\game.exe")
            .unwrap();
        assert!(!journal.records().unwrap()[0].manual_review);
        journal
            .clear_manual_review("session", r"C:\Games\game.exe")
            .unwrap_err();
        journal.begin_change(&original, 0.2, false).unwrap();
    }

    #[test]
    fn delete_removes_only_the_matching_session_and_executable() {
        let connection = journal_database();
        let original = record();
        begin_change(&connection, &original, 0.4, false).unwrap();

        delete(&connection, "different-session", r"C:\Games\game.exe").unwrap();
        assert_eq!(read_records(&connection).unwrap().len(), 1);
        delete(&connection, "session", r"C:\Games\game.exe").unwrap();
        assert!(read_records(&connection).unwrap().is_empty());
    }
}
