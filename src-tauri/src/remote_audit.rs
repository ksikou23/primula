use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::Manager;

const PAGE_SIZE: usize = 200;

/// An event in the remote audit log, which the remote process writes, except for its own restarts.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteEvent {
    id: i64,
    /// Unix time in seconds.
    occurred_at: i64,
    severity: String,
    kind: String,
    device_id: Option<String>,
    /// The device's current name, or its name when the event happened if it has been removed.
    device_name: Option<String>,
    source: String,
    detail: Option<serde_json::Value>,
    count: i64,
}

/// Events newest first, and whether older ones remain.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteEventPage {
    events: Vec<RemoteEvent>,
    more: bool,
}

fn database_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Failed to resolve application data directory: {error}"))?
        .join(crate::remote_process::DEVICE_DATABASE))
}

/// Opens the log without creating it, since only the remote process creates it. Opened even while
/// the remote feature is off, so that the log can be reviewed afterwards.
fn open(path: &Path) -> Result<Option<Connection>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| format!("Failed to open remote audit log: {error}"))?;
    let exists = db
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'device_events'",
            [],
            |_| Ok(()),
        )
        .optional()
        .map_err(|error| error.to_string())?
        .is_some();
    Ok(exists.then_some(db))
}

/// Lists a page of events, starting below `before_id` when continuing an earlier page.
fn list_events(
    path: &Path,
    warnings_only: bool,
    before_id: Option<i64>,
) -> Result<RemoteEventPage, String> {
    let Some(db) = open(path)? else {
        return Ok(RemoteEventPage::default());
    };
    let mut query = db
        .prepare(
            "SELECT e.id, e.occurred_at, e.severity, e.kind, e.device_id,
                    COALESCE(d.name, e.device_name), e.source, e.detail, e.count
             FROM device_events e LEFT JOIN paired_devices d ON d.id = e.device_id
             WHERE (NOT ?1 OR e.severity = 'warning') AND (?2 IS NULL OR e.id < ?2)
             ORDER BY e.id DESC LIMIT ?3",
        )
        .map_err(|error| error.to_string())?;
    // One more than a page tells whether older events remain.
    let limit = PAGE_SIZE as i64 + 1;
    let mut events = query
        .query_map(rusqlite::params![warnings_only, before_id, limit], |row| {
            let detail: Option<String> = row.get(7)?;
            Ok(RemoteEvent {
                id: row.get(0)?,
                occurred_at: row.get(1)?,
                severity: row.get(2)?,
                kind: row.get(3)?,
                device_id: row.get(4)?,
                device_name: row.get(5)?,
                source: row.get(6)?,
                detail: detail.and_then(|detail| serde_json::from_str(&detail).ok()),
                count: row.get(8)?,
            })
        })
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let more = events.len() > PAGE_SIZE;
    events.truncate(PAGE_SIZE);
    Ok(RemoteEventPage { events, more })
}

fn insert_restart(path: &Path) -> Result<(), String> {
    let Some(db) = open(path)? else {
        return Ok(());
    };
    db.execute(
        "INSERT INTO device_events (occurred_at, severity, kind, source)
         VALUES (CAST(strftime('%s', 'now') AS INTEGER), 'warning', 'service_restarted', 'pc')",
        [],
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

/// Records that Primula started the remote again after it exited by itself.
pub(crate) fn record_restart(app: &tauri::AppHandle) -> Result<(), String> {
    insert_restart(&database_path(app)?)
}

fn last_connected(path: &Path) -> Result<HashMap<String, i64>, String> {
    let Some(db) = open(path)? else {
        return Ok(HashMap::new());
    };
    let mut query = db
        .prepare(
            "SELECT device_id, max(occurred_at) FROM device_events
             WHERE kind IN ('paired', 'connected') AND device_id IS NOT NULL
             GROUP BY device_id",
        )
        .map_err(|error| error.to_string())?;
    query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|error| error.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn list_remote_events(
    app: tauri::AppHandle,
    warnings_only: bool,
    before_id: Option<i64>,
    relay: bool,
) -> Result<RemoteEventPage, String> {
    // A relay keeps its log itself, so it is asked for it.
    if relay {
        return tauri::async_runtime::spawn_blocking(move || {
            crate::relay_admin::request(
                &app,
                serde_json::json!({
                    "action": "list_events", "warnings_only": warnings_only, "before_id": before_id,
                }),
            )
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    let path = database_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || list_events(&path, warnings_only, before_id))
        .await
        .map_err(|error| error.to_string())?
}

/// When each device last connected, by device ID. Pairing counts, since the visit that pairs a
/// device is not recorded as a connection.
#[tauri::command]
pub(crate) async fn get_remote_last_connected(
    app: tauri::AppHandle,
    relay: bool,
) -> Result<HashMap<String, i64>, String> {
    if relay {
        return tauri::async_runtime::spawn_blocking(move || {
            crate::relay_admin::request(&app, serde_json::json!({ "action": "last_connected" }))
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    let path = database_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || last_connected(&path))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary directory, removed when dropped.
    struct Directory(PathBuf);

    impl Directory {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("primula-remote-audit-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn database() -> (Directory, PathBuf) {
        let directory = Directory::new();
        let path = directory.0.join("devices.sqlite3");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE paired_devices (id TEXT PRIMARY KEY, name TEXT NOT NULL);
             CREATE TABLE device_events (
                id INTEGER PRIMARY KEY, occurred_at INTEGER NOT NULL, severity TEXT NOT NULL,
                kind TEXT NOT NULL, device_id TEXT, device_name TEXT, source TEXT NOT NULL,
                detail TEXT, count INTEGER NOT NULL DEFAULT 1
             );
             INSERT INTO paired_devices VALUES ('a', 'Renamed phone');
             INSERT INTO device_events
                (occurred_at, severity, kind, device_id, device_name, source, detail, count)
             VALUES
                (5, 'info', 'paired', 'c', 'Laptop', '100.64.0.7', NULL, 1),
                (10, 'info', 'connected', 'a', 'Phone', '100.64.0.5', NULL, 1),
                (20, 'warning', 'invalid_credential', NULL, NULL, '100.64.0.6', NULL, 3),
                (30, 'info', 'connected', 'a', 'Phone', '100.64.0.5', NULL, 1),
                (40, 'info', 'revoked', 'b', 'Tablet', 'pc', NULL, 1),
                (50, 'info', 'operation', 'a', 'Phone', '100.64.0.5',
                    '{\"action\":\"launch\",\"game_id\":\"g\",\"result\":\"ok\"}', 1);",
        )
        .unwrap();
        (directory, path)
    }

    #[test]
    fn events_are_listed_newest_first_with_current_device_names() {
        let (_directory, path) = database();
        let page = list_events(&path, false, None).unwrap();
        assert!(!page.more);
        let events = page.events;
        let summary: Vec<(i64, &str, Option<&str>)> = events
            .iter()
            .map(|event| {
                (
                    event.occurred_at,
                    event.kind.as_str(),
                    event.device_name.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                (50, "operation", Some("Renamed phone")),
                (40, "revoked", Some("Tablet")),
                (30, "connected", Some("Renamed phone")),
                (20, "invalid_credential", None),
                (10, "connected", Some("Renamed phone")),
                (5, "paired", Some("Laptop")),
            ]
        );
        assert_eq!(
            events[0].detail,
            Some(serde_json::json!({ "action": "launch", "game_id": "g", "result": "ok" }))
        );
        let warnings = list_events(&path, true, None).unwrap().events;
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].count, 3);
    }

    #[test]
    fn restarts_are_recorded_as_warnings_of_the_pc() {
        let (_directory, path) = database();
        insert_restart(&path).unwrap();
        let events = list_events(&path, true, None).unwrap().events;
        assert_eq!(events[0].kind, "service_restarted");
        assert_eq!(events[0].source, "pc");
        assert!(events[0].occurred_at > 50);
        assert_eq!(events[0].count, 1);
    }

    #[test]
    fn last_connection_is_reported_per_device() {
        let (_directory, path) = database();
        assert_eq!(
            last_connected(&path).unwrap(),
            HashMap::from([("a".to_owned(), 30), ("c".to_owned(), 5)])
        );
    }

    #[test]
    fn a_missing_log_is_empty_and_is_not_created() {
        let directory = Directory::new();
        let path = directory.0.join("devices.sqlite3");
        assert!(list_events(&path, false, None).unwrap().events.is_empty());
        assert!(last_connected(&path).unwrap().is_empty());
        assert!(!path.exists());
        Connection::open(&path).unwrap();
        assert!(list_events(&path, false, None).unwrap().events.is_empty());
    }

    #[test]
    fn older_events_are_listed_page_by_page() {
        let (_directory, path) = database();
        Connection::open(&path)
            .unwrap()
            .execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                 INSERT INTO device_events (occurred_at, severity, kind, source)
                 SELECT 100 + i, 'info', 'connected', 'pc' FROM n",
                [PAGE_SIZE as i64],
            )
            .unwrap();
        let first = list_events(&path, false, None).unwrap();
        assert_eq!(first.events.len(), PAGE_SIZE);
        assert!(first.more);
        let oldest = first.events.last().unwrap().id;
        let second = list_events(&path, false, Some(oldest)).unwrap();
        assert!(!second.more);
        let ids: Vec<i64> = second.events.iter().map(|event| event.id).collect();
        let expected: Vec<i64> = (1..oldest).rev().collect();
        assert_eq!(ids, expected);
        // Warnings are paged on their own.
        let warnings = list_events(&path, true, Some(oldest)).unwrap();
        assert_eq!(warnings.events.len(), 1);
        assert!(!warnings.more);
    }
}
