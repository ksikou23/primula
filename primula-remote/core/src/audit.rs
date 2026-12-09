use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    error::Error,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const INFO_RETENTION_SECONDS: i64 = 90 * 24 * 60 * 60;
const WARNING_RETENTION_SECONDS: i64 = 365 * 24 * 60 * 60;
/// Beyond this, the oldest events are removed, informational ones first.
const MAX_EVENTS: i64 = 20_000;
const PRUNE_INTERVAL_SECONDS: i64 = 24 * 60 * 60;
/// Repeated warnings of the same kind and detail from the same source within this window share
/// one row. A different detail, such as another reason for a failure, gets a row of its own.
const AGGREGATE_WINDOW_SECONDS: i64 = 60;
/// How long a device must be away before it counts as connecting again.
const RECONNECT_INTERVAL_SECONDS: i64 = 10 * 60;
/// How many events a page of the log holds, as in Primula's own view of it.
const EVENT_PAGE: i64 = 200;

/// A request that reached the server without passing through Tailscale Serve.
pub(crate) const LOCAL_SOURCE: &str = "local";
/// An action taken in Primula on the PC.
pub const PC_SOURCE: &str = "pc";
/// A stream whose route could not be read from webrtcbin's statistics.
pub const UNKNOWN_SOURCE: &str = "unknown";
/// A message on the stream's input data channel, whose route is recorded when the stream connects.
pub const DATA_CHANNEL_SOURCE: &str = "webrtc";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
}

impl Severity {
    fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
        }
    }
}

pub struct Event<'a> {
    pub severity: Severity,
    pub kind: &'static str,
    pub device_id: Option<&'a str>,
    pub device_name: Option<&'a str>,
    pub source: &'a str,
    pub detail: Option<Value>,
}

struct State {
    db: Connection,
    pruned_at: Option<i64>,
}

/// A simple audit log of remote access, kept in the device database.
pub struct AuditLog(Mutex<State>);

pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

impl AuditLog {
    pub fn new(db: Connection) -> Result<Self, Box<dyn Error>> {
        db.busy_timeout(Duration::from_secs(5))?;
        // Primula reads the log while this process writes it.
        db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS device_events (
                id INTEGER PRIMARY KEY,
                occurred_at INTEGER NOT NULL,
                severity TEXT NOT NULL CHECK (severity IN ('info', 'warning')),
                kind TEXT NOT NULL,
                device_id TEXT,
                device_name TEXT,
                source TEXT NOT NULL,
                detail TEXT,
                count INTEGER NOT NULL DEFAULT 1
            ) STRICT;
            CREATE INDEX IF NOT EXISTS device_events_occurred_at
                ON device_events (occurred_at);",
        )?;
        Ok(Self(Mutex::new(State {
            db,
            pruned_at: None,
        })))
    }

    pub(crate) fn record(&self, event: Event<'_>, now: i64) -> Result<(), Box<dyn Error>> {
        let mut state = self.0.lock().map_err(|_| "Audit log lock poisoned")?;
        let detail = event.detail.map(|detail| detail.to_string());
        let aggregated = event.severity == Severity::Warning
            && state.db.execute(
                "UPDATE device_events SET count = count + 1 WHERE id = (
                    SELECT id FROM device_events
                    WHERE severity = 'warning' AND kind = ?1 AND source = ?2
                        AND device_id IS ?3 AND detail IS ?4 AND occurred_at >= ?5
                    ORDER BY id DESC LIMIT 1
                )",
                params![
                    event.kind,
                    event.source,
                    event.device_id,
                    detail,
                    now - AGGREGATE_WINDOW_SECONDS
                ],
            )? == 1;
        if !aggregated {
            state.db.execute(
                "INSERT INTO device_events
                    (occurred_at, severity, kind, device_id, device_name, source, detail)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    now,
                    event.severity.as_str(),
                    event.kind,
                    event.device_id,
                    event.device_name,
                    event.source,
                    detail,
                ],
            )?;
        }
        if state
            .pruned_at
            .is_none_or(|pruned| now - pruned >= PRUNE_INTERVAL_SECONDS)
        {
            prune(&state.db, now)?;
            state.pruned_at = Some(now);
        }
        Ok(())
    }

    /// A page of events newest first, starting below `before_id` when continuing an earlier page,
    /// in the form Primula shows its own log in.
    pub(crate) fn events(
        &self,
        warnings_only: bool,
        before_id: Option<i64>,
    ) -> Result<Value, Box<dyn Error>> {
        let state = self.0.lock().map_err(|_| "Audit log lock poisoned")?;
        let mut query = state.db.prepare(
            "SELECT e.id, e.occurred_at, e.severity, e.kind, e.device_id,
                    COALESCE(d.name, e.device_name), e.source, e.detail, e.count
             FROM device_events e LEFT JOIN paired_devices d ON d.id = e.device_id
             WHERE (NOT ?1 OR e.severity = 'warning') AND (?2 IS NULL OR e.id < ?2)
             ORDER BY e.id DESC LIMIT ?3",
        )?;
        // One more than a page tells whether older events remain.
        let mut events = query
            .query_map(params![warnings_only, before_id, EVENT_PAGE + 1], |row| {
                let detail: Option<String> = row.get(7)?;
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "occurredAt": row.get::<_, i64>(1)?,
                    "severity": row.get::<_, String>(2)?,
                    "kind": row.get::<_, String>(3)?,
                    "deviceId": row.get::<_, Option<String>>(4)?,
                    "deviceName": row.get::<_, Option<String>>(5)?,
                    "source": row.get::<_, String>(6)?,
                    "detail": detail.and_then(|detail| serde_json::from_str::<Value>(&detail).ok()),
                    "count": row.get::<_, i64>(8)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let more = events.len() > EVENT_PAGE as usize;
        events.truncate(EVENT_PAGE as usize);
        Ok(json!({ "events": events, "more": more }))
    }

    /// When each device last connected, by device ID. Pairing counts, since the visit that pairs
    /// a device is not recorded as a connection.
    pub(crate) fn last_connected(&self) -> Result<Value, Box<dyn Error>> {
        let state = self.0.lock().map_err(|_| "Audit log lock poisoned")?;
        let mut query = state.db.prepare(
            "SELECT device_id, max(occurred_at) FROM device_events
             WHERE kind IN ('paired', 'connected') AND device_id IS NOT NULL
             GROUP BY device_id",
        )?;
        let times = query
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, Value::from(row.get::<_, i64>(1)?)))
            })?
            .collect::<Result<serde_json::Map<_, _>, _>>()?;
        Ok(Value::Object(times))
    }

    /// Records an event now. A failure is logged rather than failing the action being recorded.
    pub fn record_now(&self, event: Event<'_>) {
        if let Err(error) = self.record(event, unix_now()) {
            eprintln!("Failed to record audit event: {error}");
        }
    }
}

fn prune(db: &Connection, now: i64) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM device_events
         WHERE (severity = 'info' AND occurred_at < ?1)
            OR (severity = 'warning' AND occurred_at < ?2)",
        params![
            now - INFO_RETENTION_SECONDS,
            now - WARNING_RETENTION_SECONDS
        ],
    )?;
    db.execute(
        "DELETE FROM device_events WHERE id IN (
            SELECT id FROM device_events
            ORDER BY severity = 'warning', id
            LIMIT max(0, (SELECT count(*) FROM device_events) - ?1)
        )",
        [MAX_EVENTS],
    )?;
    Ok(())
}

impl AuditLog {
    /// The details of the recorded events of a kind, oldest first. Tests of the streaming side
    /// use it as well, so it is not limited to this crate's tests.
    pub fn details(&self, kind: &str) -> Vec<Option<Value>> {
        let state = self.0.lock().unwrap();
        let mut query = state
            .db
            .prepare("SELECT detail FROM device_events WHERE kind = ?1 ORDER BY id")
            .unwrap();
        query
            .query_map([kind], |row| row.get::<_, Option<String>>(0))
            .unwrap()
            .map(|detail| {
                detail
                    .unwrap()
                    .map(|detail| serde_json::from_str(&detail).unwrap())
            })
            .collect()
    }
}

/// When each device was last seen, to tell a new connection from requests during one visit.
#[derive(Default)]
pub(crate) struct RecentDevices(Mutex<HashMap<String, i64>>);

impl RecentDevices {
    /// Records that the device was seen at `now`, returning whether this starts a new connection.
    pub(crate) fn seen(&self, device_id: &str, now: i64) -> bool {
        let Ok(mut seen) = self.0.lock() else {
            return false;
        };
        let previous = seen.insert(device_id.to_owned(), now);
        previous.is_none_or(|previous| now - previous >= RECONNECT_INTERVAL_SECONDS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(severity: Severity, kind: &'static str, source: &'static str) -> Event<'static> {
        Event {
            severity,
            kind,
            device_id: None,
            device_name: None,
            source,
            detail: None,
        }
    }

    fn rows(log: &AuditLog) -> Vec<(i64, String, String, i64)> {
        let state = log.0.lock().unwrap();
        let mut query = state
            .db
            .prepare("SELECT occurred_at, severity, kind, count FROM device_events ORDER BY id")
            .unwrap();
        query
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn repeated_warnings_from_one_source_share_a_row_for_a_minute() {
        let log = AuditLog::new(Connection::open_in_memory().unwrap()).unwrap();
        let failed = || event(Severity::Warning, "invalid_credential", "100.64.0.1");
        log.record(failed(), 1_000).unwrap();
        log.record(failed(), 1_030).unwrap();
        log.record(
            event(Severity::Warning, "invalid_credential", "100.64.0.2"),
            1_030,
        )
        .unwrap();
        log.record(failed(), 1_061).unwrap();
        log.record(event(Severity::Info, "connected", "100.64.0.1"), 1_062)
            .unwrap();
        log.record(event(Severity::Info, "connected", "100.64.0.1"), 1_063)
            .unwrap();
        let counts: Vec<i64> = rows(&log).into_iter().map(|row| row.3).collect();
        assert_eq!(counts, [2, 1, 1, 1, 1]);
    }

    #[test]
    fn warnings_with_different_details_keep_their_own_rows() {
        let log = AuditLog::new(Connection::open_in_memory().unwrap()).unwrap();
        let failed = |reason: &str| Event {
            detail: Some(serde_json::json!({ "reason": reason })),
            ..event(Severity::Warning, "pair_failed", "100.64.0.1")
        };
        log.record(failed("not_active"), 1_000).unwrap();
        log.record(failed("not_active"), 1_010).unwrap();
        log.record(failed("incorrect_pin"), 1_020).unwrap();
        log.record(failed("incorrect_pin"), 1_030).unwrap();
        log.record(failed("incorrect_pin"), 1_040).unwrap();
        let counts: Vec<i64> = rows(&log).into_iter().map(|row| row.3).collect();
        assert_eq!(counts, [2, 3]);
    }

    #[test]
    fn old_events_are_removed_by_severity_once_a_day() {
        let log = AuditLog::new(Connection::open_in_memory().unwrap()).unwrap();
        log.record(event(Severity::Info, "connected", "pc"), 0)
            .unwrap();
        log.record(event(Severity::Warning, "pair_failed", "pc"), 0)
            .unwrap();
        let after_info = INFO_RETENTION_SECONDS + 1;
        log.record(event(Severity::Info, "pin_issued", "pc"), after_info)
            .unwrap();
        assert_eq!(rows(&log).len(), 2);
        // Within a day of the last pruning, nothing is removed.
        let after_warning = WARNING_RETENTION_SECONDS + 1;
        log.record(
            event(Severity::Info, "pin_issued", "pc"),
            after_info + PRUNE_INTERVAL_SECONDS - 1,
        )
        .unwrap();
        assert_eq!(rows(&log).len(), 3);
        assert!(rows(&log).iter().any(|row| row.2 == "pair_failed"));
        log.record(event(Severity::Info, "pin_issued", "pc"), after_warning)
            .unwrap();
        let remaining: Vec<(i64, String)> =
            rows(&log).into_iter().map(|row| (row.0, row.2)).collect();
        assert_eq!(remaining, [(after_warning, "pin_issued".to_owned())]);
    }

    #[test]
    fn the_oldest_informational_events_go_first_beyond_the_limit() {
        let log = AuditLog::new(Connection::open_in_memory().unwrap()).unwrap();
        {
            let state = log.0.lock().unwrap();
            state
                .db
                .execute(
                    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                     INSERT INTO device_events (occurred_at, severity, kind, source)
                     SELECT 10, 'info', 'connected', 'pc' FROM n",
                    [MAX_EVENTS - 1],
                )
                .unwrap();
        }
        log.record(event(Severity::Warning, "pair_failed", "pc"), 5)
            .unwrap();
        log.record(
            event(Severity::Info, "pin_issued", "pc"),
            5 + PRUNE_INTERVAL_SECONDS,
        )
        .unwrap();
        let rows = rows(&log);
        assert_eq!(rows.len() as i64, MAX_EVENTS);
        let connected = rows.iter().filter(|row| row.2 == "connected").count() as i64;
        assert_eq!(connected, MAX_EVENTS - 2);
        assert!(rows.iter().any(|row| row.2 == "pair_failed"));
        assert_eq!(rows.last().unwrap().2, "pin_issued");
    }

    #[test]
    fn devices_count_as_connecting_again_only_after_being_away() {
        let recent = RecentDevices::default();
        assert!(recent.seen("a", 1_000));
        assert!(!recent.seen("a", 1_000 + RECONNECT_INTERVAL_SECONDS - 1));
        assert!(!recent.seen("a", 1_000 + 2 * RECONNECT_INTERVAL_SECONDS - 2));
        assert!(recent.seen("b", 1_000));
        assert!(recent.seen("a", 1_000 + 3 * RECONNECT_INTERVAL_SECONDS));
    }
}
