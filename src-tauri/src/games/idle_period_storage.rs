//! Stores periods in which a game was counted while the user pressed no key and did not click or
//! scroll, so the user can choose how much of that time counts as playtime.
//!
//! Each period keeps, minute by minute from the minute it starts in, the time that would have been
//! counted and the part of it currently included in `daily_playtimes`. Changing how much of the
//! period is kept adds or removes the difference, so it can be changed any number of times.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDateTime, TimeZone, Timelike, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use super::GameResult as StorageResult;
use super::storage::read_games;
use super::{
    ACTIVITY_BITMAP_BYTES, IdlePeriod, IdlePeriodQuery, IdlePeriodWrite, IdlePeriodWriteResult,
};
use crate::playtime::IdleHandling;

pub(crate) const IDLE_PERIOD_SCHEMA: &str = "
CREATE TABLE idle_periods (
    period_id INTEGER PRIMARY KEY,
    game_id TEXT NOT NULL,
    last_input_at TEXT NOT NULL,
    started_at TEXT NOT NULL,
    ended_at TEXT NOT NULL,
    handling TEXT NOT NULL CHECK (handling IN ('exclude', 'include')),
    review_required INTEGER NOT NULL CHECK (review_required IN (0, 1)),
    suggested_minutes INTEGER NOT NULL CHECK (suggested_minutes >= 0),
    status TEXT NOT NULL CHECK (status IN ('open', 'unreviewed', 'reviewed')),
    slot_milliseconds BLOB NOT NULL
        CHECK (typeof(slot_milliseconds) = 'blob' AND length(slot_milliseconds) % 2 = 0),
    applied_milliseconds BLOB NOT NULL
        CHECK (typeof(applied_milliseconds) = 'blob'
            AND length(applied_milliseconds) = length(slot_milliseconds)),
    kept_minutes INTEGER NOT NULL DEFAULT 0 CHECK (kept_minutes >= 0),
    FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE
);
CREATE INDEX idle_periods_status ON idle_periods (status);
CREATE INDEX idle_periods_time ON idle_periods (started_at, ended_at);";

const TIMESTAMP_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

fn format_timestamp(timestamp: DateTime<Utc>) -> String {
    timestamp.format(TIMESTAMP_FORMAT).to_string()
}

fn parse_timestamp(value: &str) -> StorageResult<DateTime<Utc>> {
    Ok(NaiveDateTime::parse_from_str(value, TIMESTAMP_FORMAT)?.and_utc())
}

fn encode(slots: &[u16]) -> Vec<u8> {
    slots.iter().flat_map(|slot| slot.to_le_bytes()).collect()
}

fn decode(bytes: &[u8]) -> Vec<u16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect()
}

fn parse_handling(value: &str) -> StorageResult<IdleHandling> {
    match value {
        "exclude" => Ok(IdleHandling::Exclude),
        "include" => Ok(IdleHandling::Include),
        _ => Err(format!("Invalid idle period handling: {value}").into()),
    }
}

fn parse_status(value: &str) -> StorageResult<&'static str> {
    match value {
        "open" => Ok("open"),
        "unreviewed" => Ok("unreviewed"),
        "reviewed" => Ok("reviewed"),
        _ => Err(format!("Invalid idle period status: {value}").into()),
    }
}

/// How much of a closed period is kept until the user decides.
fn initial_kept_minutes(handling: IdleHandling, suggested: i64, slots: usize) -> i64 {
    match handling {
        IdleHandling::Exclude => suggested.min(slots as i64),
        IdleHandling::Include => slots as i64,
    }
}

struct DayChange {
    target_milliseconds: u64,
    applied_milliseconds: u64,
    set: [u8; ACTIVITY_BITMAP_BYTES],
    clear: [u8; ACTIVITY_BITMAP_BYTES],
}

impl Default for DayChange {
    fn default() -> Self {
        Self {
            target_milliseconds: 0,
            applied_milliseconds: 0,
            set: [0; ACTIVITY_BITMAP_BYTES],
            clear: [0; ACTIVITY_BITMAP_BYTES],
        }
    }
}

/// Brings `daily_playtimes` in line with the kept part of the period and returns the changed dates.
///
/// A minute's activity mark is removed only for minutes inside the period, since the minutes at
/// either end may also hold counted time from before or after it.
fn apply(
    transaction: &Transaction,
    period_id: i64,
    timezone: &impl TimeZone,
) -> StorageResult<Vec<String>> {
    let (game_id, started_at, slots, applied, kept): (String, String, Vec<u8>, Vec<u8>, i64) =
        transaction.query_row(
            "SELECT game_id, started_at, slot_milliseconds, applied_milliseconds, kept_minutes
             FROM idle_periods WHERE period_id = ?1",
            [period_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )?;
    let slots = decode(&slots);
    let applied = decode(&applied);
    let kept = usize::try_from(kept)?.min(slots.len());
    let target: Vec<u16> = slots
        .iter()
        .enumerate()
        .map(|(index, slot)| if index < kept { *slot } else { 0 })
        .collect();
    let base = parse_timestamp(&started_at)?
        .with_second(0)
        .expect("zero seconds are valid");
    let last = slots.len().saturating_sub(1);
    let mut days: BTreeMap<String, DayChange> = BTreeMap::new();
    for (index, (target, applied)) in target.iter().zip(&applied).enumerate() {
        let local = (base + chrono::Duration::minutes(index as i64)).with_timezone(timezone);
        let date = local.date_naive().format("%Y-%m-%d").to_string();
        let minute = (local.hour() * 60 + local.minute()) as usize;
        let day = days.entry(date).or_default();
        day.target_milliseconds += u64::from(*target);
        day.applied_milliseconds += u64::from(*applied);
        if *target > 0 {
            day.set[minute / 8] |= 1 << (minute % 8);
        } else if *applied > 0 && index != 0 && index != last {
            day.clear[minute / 8] |= 1 << (minute % 8);
        }
    }
    let mut dates = Vec::new();
    for (date, day) in days {
        let delta = i64::try_from(day.target_milliseconds / 1000)?
            - i64::try_from(day.applied_milliseconds / 1000)?;
        let marks_changed = day.set.iter().chain(&day.clear).any(|byte| *byte != 0);
        if delta == 0 && !marks_changed {
            continue;
        }
        let stored: Option<(i64, Vec<u8>)> = transaction
            .query_row(
                "SELECT playtime_seconds, activity_minutes FROM daily_playtimes
                 WHERE game_id = ?1 AND local_date = ?2",
                params![game_id, date],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (seconds, mut activity) = match stored {
            Some((seconds, bytes)) => (
                seconds,
                <[u8; ACTIVITY_BITMAP_BYTES]>::try_from(bytes)
                    .map_err(|_| "Invalid daily activity bitmap length")?,
            ),
            None if delta > 0 || day.set.iter().any(|byte| *byte != 0) => {
                (0, [0; ACTIVITY_BITMAP_BYTES])
            }
            None => continue,
        };
        for ((byte, set), clear) in activity.iter_mut().zip(day.set).zip(day.clear) {
            *byte = (*byte & !clear) | set;
        }
        transaction.execute(
            "INSERT INTO daily_playtimes (game_id, local_date, playtime_seconds, activity_minutes)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(game_id, local_date) DO UPDATE SET
                playtime_seconds = excluded.playtime_seconds,
                activity_minutes = excluded.activity_minutes",
            params![game_id, date, (seconds + delta).max(0), &activity[..]],
        )?;
        dates.push(date);
    }
    transaction.execute(
        "UPDATE idle_periods SET applied_milliseconds = ?2 WHERE period_id = ?1",
        params![period_id, encode(&target)],
    )?;
    Ok(dates)
}

fn close(
    transaction: &Transaction,
    period_id: i64,
    timezone: &impl TimeZone,
) -> StorageResult<Vec<String>> {
    let (handling, review_required, suggested, slots): (String, bool, i64, Vec<u8>) = transaction
        .query_row(
        "SELECT handling, review_required, suggested_minutes, slot_milliseconds
             FROM idle_periods WHERE period_id = ?1",
        [period_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    let handling = parse_handling(&handling)?;
    let kept = initial_kept_minutes(handling, suggested, slots.len() / 2);
    // Only a period waiting for the user's choice gets a notice.
    let status = if review_required {
        "unreviewed"
    } else {
        "reviewed"
    };
    transaction.execute(
        "UPDATE idle_periods SET status = ?2, kept_minutes = ?3 WHERE period_id = ?1",
        params![period_id, status, kept],
    )?;
    apply(transaction, period_id, timezone)
}

pub(crate) fn write_idle_periods(
    connection: &mut Connection,
    periods: &[IdlePeriodWrite],
    timezone: &impl TimeZone,
) -> StorageResult<IdlePeriodWriteResult> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut result = IdlePeriodWriteResult::default();
    for period in periods {
        let slots = encode(&period.slot_milliseconds);
        let period_id = match period.period_id {
            Some(period_id) => {
                let updated = transaction.execute(
                    "UPDATE idle_periods SET ended_at = ?2, slot_milliseconds = ?3,
                        applied_milliseconds = CAST(zeroblob(length(?3)) AS BLOB),
                        suggested_minutes = ?4
                     WHERE period_id = ?1 AND status = 'open'",
                    params![
                        period_id,
                        format_timestamp(period.ended_at),
                        slots,
                        period.suggested_minutes
                    ],
                )?;
                (updated > 0).then_some(period_id)
            }
            None => {
                let inserted = transaction.execute(
                    "INSERT INTO idle_periods (game_id, last_input_at, started_at, ended_at,
                        handling, review_required, suggested_minutes, status, slot_milliseconds,
                        applied_milliseconds)
                     SELECT game_id, ?2, ?3, ?4, ?5, ?6, ?7, 'open', ?8,
                        CAST(zeroblob(length(?8)) AS BLOB)
                     FROM games WHERE game_id = ?1",
                    params![
                        period.game_id,
                        format_timestamp(period.last_input_at),
                        format_timestamp(period.started_at),
                        format_timestamp(period.ended_at),
                        period.handling.as_str(),
                        period.review_required,
                        period.suggested_minutes,
                        slots,
                    ],
                )?;
                (inserted > 0).then(|| transaction.last_insert_rowid())
            }
        };
        if period.closed
            && let Some(period_id) = period_id
        {
            result
                .dates
                .extend(close(&transaction, period_id, timezone)?);
        }
        result.period_ids.push(period_id);
    }
    transaction.commit()?;
    result.dates.sort_unstable();
    result.dates.dedup();
    Ok(result)
}

/// Closes the periods left open when the app last stopped and returns the changed dates.
pub(crate) fn close_orphaned_idle_periods(
    connection: &mut Connection,
    timezone: &impl TimeZone,
) -> StorageResult<Vec<String>> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let ids: Vec<i64> = transaction
        .prepare("SELECT period_id FROM idle_periods WHERE status = 'open'")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut dates = Vec::new();
    for period_id in ids {
        dates.extend(close(&transaction, period_id, timezone)?);
    }
    transaction.commit()?;
    dates.sort_unstable();
    dates.dedup();
    Ok(dates)
}

/// Keeps the first `kept_minutes` of a closed period, marks it reviewed and returns the changed
/// dates. Returns `None` when the period does not exist or is still open.
pub(crate) fn set_idle_period_kept(
    connection: &mut Connection,
    period_id: i64,
    kept_minutes: u32,
    timezone: &impl TimeZone,
) -> StorageResult<Option<Vec<String>>> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let updated = transaction.execute(
        "UPDATE idle_periods
         SET kept_minutes = MIN(?2, length(slot_milliseconds) / 2), status = 'reviewed'
         WHERE period_id = ?1 AND status != 'open'",
        params![period_id, kept_minutes],
    )?;
    if updated == 0 {
        return Ok(None);
    }
    let dates = apply(&transaction, period_id, timezone)?;
    transaction.commit()?;
    Ok(Some(dates))
}

/// Marks the given periods awaiting a notice as seen, whether or not they required a review, and
/// keeps what each currently keeps. Returns how many were marked.
pub(crate) fn acknowledge_idle_periods(
    connection: &mut Connection,
    period_ids: &[i64],
) -> StorageResult<usize> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut marked = 0;
    for period_id in period_ids {
        marked += transaction.execute(
            "UPDATE idle_periods SET status = 'reviewed'
             WHERE period_id = ?1 AND status = 'unreviewed'",
            [period_id],
        )?;
    }
    transaction.commit()?;
    Ok(marked)
}

pub(crate) fn read_idle_periods(
    connection: &mut Connection,
    query: IdlePeriodQuery<'_>,
    timezone: &impl TimeZone,
) -> StorageResult<Vec<IdlePeriod>> {
    let transaction = connection.transaction()?;
    let games = read_games(&transaction)?;
    const COLUMNS: &str =
        "SELECT period_id, game_id, last_input_at, started_at, ended_at, handling,
        review_required, suggested_minutes, status, slot_milliseconds, kept_minutes
        FROM idle_periods";
    let (filter, parameters): (&str, Vec<Option<String>>) = match query {
        IdlePeriodQuery::Unreviewed => {
            ("status = 'unreviewed' AND review_required = 1", Vec::new())
        }
        IdlePeriodQuery::Date {
            local_date,
            game_id,
        } => {
            let date = chrono::NaiveDate::parse_from_str(local_date, "%Y-%m-%d")?;
            let start_of = |date: chrono::NaiveDate| -> StorageResult<String> {
                let midnight = date.and_hms_opt(0, 0, 0).expect("midnight is valid");
                let local = timezone
                    .from_local_datetime(&midnight)
                    .earliest()
                    .ok_or("Local midnight does not exist")?;
                Ok(format_timestamp(local.with_timezone(&Utc)))
            };
            let next = date.succ_opt().ok_or("Date out of range")?;
            (
                "started_at < ?2 AND ended_at >= ?1 AND (?3 IS NULL OR game_id = ?3)",
                vec![
                    Some(start_of(date)?),
                    Some(start_of(next)?),
                    game_id.map(str::to_owned),
                ],
            )
        }
    };
    let mut statement = transaction.prepare(&format!(
        "{COLUMNS} WHERE {filter} ORDER BY started_at, period_id"
    ))?;
    let rows = statement.query_map(rusqlite::params_from_iter(parameters.iter()), |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, bool>(6)?,
            row.get::<_, i64>(7)?,
            row.get::<_, String>(8)?,
            row.get::<_, Vec<u8>>(9)?,
            row.get::<_, i64>(10)?,
        ))
    })?;
    let mut periods = Vec::new();
    for row in rows {
        let (
            period_id,
            game_id,
            last_input,
            started,
            ended,
            handling,
            review_required,
            suggested,
            status,
            slots,
            kept,
        ) = row?;
        let title = games
            .iter()
            .find(|game| game.game_id == game_id)
            .and_then(|game| game.title.clone());
        periods.push(IdlePeriod {
            period_id,
            game_id,
            title,
            last_input_at: parse_timestamp(&last_input)?.to_rfc3339(),
            started_at: parse_timestamp(&started)?.to_rfc3339(),
            ended_at: parse_timestamp(&ended)?.to_rfc3339(),
            handling: parse_handling(&handling)?,
            review_required,
            suggested_minutes: u32::try_from(suggested)?,
            status: parse_status(&status)?,
            slot_milliseconds: decode(&slots),
            kept_minutes: u32::try_from(kept)?,
        });
    }
    drop(statement);
    transaction.commit()?;
    Ok(periods)
}

fn open(app: &tauri::AppHandle) -> StorageResult<Option<Connection>> {
    let path = super::storage::database_path(app)?;
    if !path.try_exists()? {
        return Ok(None);
    }
    Ok(Some(super::storage::open_existing_database(&path)?.0))
}

pub(crate) fn save_idle_periods(
    app: &tauri::AppHandle,
    periods: &[IdlePeriodWrite],
    close_orphans: bool,
) -> StorageResult<IdlePeriodWriteResult> {
    let Some(mut connection) = open(app)? else {
        return Err("The game database is unavailable".into());
    };
    let mut result = IdlePeriodWriteResult::default();
    if close_orphans {
        result.dates = close_orphaned_idle_periods(&mut connection, &chrono::Local)?;
    }
    if !periods.is_empty() {
        let written = write_idle_periods(&mut connection, periods, &chrono::Local)?;
        result.period_ids = written.period_ids;
        result.dates.extend(written.dates);
        result.dates.sort_unstable();
        result.dates.dedup();
    }
    Ok(result)
}

pub(crate) fn idle_periods(
    app: &tauri::AppHandle,
    query: IdlePeriodQuery<'_>,
) -> StorageResult<Vec<IdlePeriod>> {
    match open(app)? {
        Some(mut connection) => read_idle_periods(&mut connection, query, &chrono::Local),
        None => Ok(Vec::new()),
    }
}

pub(crate) fn keep_idle_period_minutes(
    app: &tauri::AppHandle,
    period_id: i64,
    kept_minutes: u32,
) -> StorageResult<Option<Vec<String>>> {
    match open(app)? {
        Some(mut connection) => {
            set_idle_period_kept(&mut connection, period_id, kept_minutes, &chrono::Local)
        }
        None => Ok(None),
    }
}

pub(crate) fn acknowledge_all(app: &tauri::AppHandle, period_ids: &[i64]) -> StorageResult<usize> {
    match open(app)? {
        Some(mut connection) => acknowledge_idle_periods(&mut connection, period_ids),
        None => Ok(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::storage::prepare_connection;

    fn database() -> Connection {
        let (db, _) = prepare_connection(Connection::open_in_memory().unwrap()).unwrap();
        db.execute_batch(
            "INSERT INTO games (game_id, executable_path, registered_window_title)
             VALUES ('game', 'C:\\Games\\game.exe', 'Game');",
        )
        .unwrap();
        db
    }

    fn at(hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 1, 2, hour, minute, second)
            .unwrap()
    }

    /// Excluded automatically, without a required review.
    const AUTOMATIC: (IdleHandling, bool) = (IdleHandling::Exclude, false);
    /// Kept in playtime until the user reviews it.
    const CONFIRM: (IdleHandling, bool) = (IdleHandling::Include, true);

    fn period(
        (handling, review_required): (IdleHandling, bool),
        closed: bool,
        slots: Vec<u16>,
    ) -> IdlePeriodWrite {
        IdlePeriodWrite {
            period_id: None,
            game_id: "game".to_owned(),
            last_input_at: at(11, 50, 0),
            started_at: at(11, 59, 30),
            ended_at: at(12, 2, 0),
            handling,
            review_required,
            suggested_minutes: 0,
            closed,
            slot_milliseconds: slots,
        }
    }

    fn daily(db: &Connection) -> Vec<(String, i64, Vec<u8>)> {
        db.prepare(
            "SELECT local_date, playtime_seconds, activity_minutes FROM daily_playtimes
             ORDER BY local_date",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    fn read_on(db: &mut Connection, local_date: &str) -> Vec<IdlePeriod> {
        read_idle_periods(
            db,
            IdlePeriodQuery::Date {
                local_date,
                game_id: None,
            },
            &Utc,
        )
        .unwrap()
    }

    fn bit(activity: &[u8], minute: usize) -> bool {
        activity[minute / 8] & (1 << (minute % 8)) != 0
    }

    #[test]
    fn automatic_periods_are_left_out_and_can_be_kept_partly_or_whole() {
        let mut db = database();
        let result = write_idle_periods(
            &mut db,
            &[period(AUTOMATIC, true, vec![30_000, 60_000, 60_000])],
            &Utc,
        )
        .unwrap();
        let id = result.period_ids[0].unwrap();
        assert!(result.dates.is_empty());
        assert!(daily(&db).is_empty());
        // Nothing awaits the user, so no notice is shown.
        assert!(
            read_idle_periods(&mut db, IdlePeriodQuery::Unreviewed, &Utc)
                .unwrap()
                .is_empty()
        );
        let stored = read_on(&mut db, "2026-01-02");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].title.as_deref(), Some("Game"));
        assert_eq!(stored[0].status, "reviewed");
        assert_eq!(stored[0].kept_minutes, 0);

        assert_eq!(
            set_idle_period_kept(&mut db, id, 2, &Utc).unwrap(),
            Some(vec!["2026-01-02".to_owned()])
        );
        let rows = daily(&db);
        assert_eq!(rows[0].1, 90);
        assert!(bit(&rows[0].2, 11 * 60 + 59));
        assert!(bit(&rows[0].2, 12 * 60));
        assert!(!bit(&rows[0].2, 12 * 60 + 1));
        assert!(
            read_idle_periods(&mut db, IdlePeriodQuery::Unreviewed, &Utc)
                .unwrap()
                .is_empty()
        );

        set_idle_period_kept(&mut db, id, 10, &Utc).unwrap();
        assert_eq!(daily(&db)[0].1, 150);
        set_idle_period_kept(&mut db, id, 1, &Utc).unwrap();
        let rows = daily(&db);
        assert_eq!(rows[0].1, 30);
        assert!(bit(&rows[0].2, 11 * 60 + 59));
        assert!(!bit(&rows[0].2, 12 * 60));
        set_idle_period_kept(&mut db, id, 0, &Utc).unwrap();
        assert_eq!(daily(&db)[0].1, 0);
    }

    #[test]
    fn confirmed_periods_are_counted_until_excluded_and_keep_marks_at_the_ends() {
        let mut db = database();
        db.execute(
            "INSERT INTO daily_playtimes VALUES ('game', '2026-01-02', 100, ?1)",
            [{
                let mut activity = vec![0_u8; ACTIVITY_BITMAP_BYTES];
                let minute = 11 * 60 + 59;
                activity[minute / 8] |= 1 << (minute % 8);
                activity
            }],
        )
        .unwrap();
        let result = write_idle_periods(
            &mut db,
            &[period(CONFIRM, true, vec![30_000, 60_000, 500])],
            &Utc,
        )
        .unwrap();
        assert_eq!(result.dates, ["2026-01-02"]);
        assert_eq!(daily(&db)[0].1, 190);
        let id = result.period_ids[0].unwrap();
        set_idle_period_kept(&mut db, id, 0, &Utc).unwrap();
        let rows = daily(&db);
        assert_eq!(rows[0].1, 100);
        assert!(bit(&rows[0].2, 11 * 60 + 59));
        assert!(!bit(&rows[0].2, 12 * 60));
        assert!(bit(&rows[0].2, 12 * 60 + 1));
    }

    #[test]
    fn splits_kept_time_across_local_dates() {
        let mut db = database();
        let mut write = period(CONFIRM, true, vec![60_000, 60_000]);
        write.started_at = Utc.with_ymd_and_hms(2026, 1, 1, 23, 59, 0).unwrap();
        write_idle_periods(&mut db, &[write], &Utc).unwrap();
        let rows = daily(&db);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].0.as_str(), rows[0].1), ("2026-01-01", 60));
        assert!(bit(&rows[0].2, 1439));
        assert_eq!((rows[1].0.as_str(), rows[1].1), ("2026-01-02", 60));
        assert!(bit(&rows[1].2, 0));
    }

    #[test]
    fn open_periods_are_updated_closed_later_and_orphans_closed_on_start() {
        let mut db = database();
        let ids = write_idle_periods(&mut db, &[period(AUTOMATIC, false, vec![1_000])], &Utc)
            .unwrap()
            .period_ids;
        assert!(
            set_idle_period_kept(&mut db, ids[0].unwrap(), 1, &Utc)
                .unwrap()
                .is_none()
        );
        let mut update = period(AUTOMATIC, false, vec![60_000, 2_000]);
        update.period_id = ids[0];
        write_idle_periods(&mut db, &[update], &Utc).unwrap();
        let mut confirm = period(CONFIRM, false, vec![4_000]);
        confirm.game_id = "game".to_owned();
        write_idle_periods(&mut db, &[confirm], &Utc).unwrap();

        assert_eq!(
            close_orphaned_idle_periods(&mut db, &Utc).unwrap(),
            ["2026-01-02"]
        );
        assert_eq!(daily(&db)[0].1, 4);
        let periods = read_on(&mut db, "2026-01-02");
        assert_eq!(periods.len(), 2);
        assert_eq!(periods[0].slot_milliseconds, [60_000, 2_000]);
        assert_eq!(periods[0].kept_minutes, 0);
        assert_eq!(periods[1].kept_minutes, 1);
        let unreviewed = read_idle_periods(&mut db, IdlePeriodQuery::Unreviewed, &Utc).unwrap();
        assert_eq!(unreviewed.len(), 1);
        assert_eq!(unreviewed[0].period_id, periods[1].period_id);
    }

    #[test]
    fn suggested_minutes_are_kept_when_excluding_and_only_required_reviews_get_notices() {
        let mut db = database();
        let mut excluded = period(AUTOMATIC, true, vec![30_000, 60_000, 60_000]);
        excluded.suggested_minutes = 2;
        let mut required = period(
            (IdleHandling::Exclude, true),
            true,
            vec![30_000, 60_000, 60_000],
        );
        required.suggested_minutes = 5;
        let recorded = period((IdleHandling::Include, false), true, vec![10_000]);
        write_idle_periods(&mut db, &[excluded, required, recorded], &Utc).unwrap();
        assert_eq!(daily(&db)[0].1, 90 + 150 + 10);
        let stored = read_on(&mut db, "2026-01-02");
        assert_eq!(stored[0].kept_minutes, 2);
        let unreviewed = read_idle_periods(&mut db, IdlePeriodQuery::Unreviewed, &Utc).unwrap();
        assert_eq!(unreviewed.len(), 1);
        assert_eq!(unreviewed[0].kept_minutes, 3);
        assert_eq!(unreviewed[0].suggested_minutes, 5);
    }

    #[test]
    fn listed_periods_are_marked_seen_even_when_a_review_was_required() {
        let mut db = database();
        let ids = write_idle_periods(
            &mut db,
            &[
                period((IdleHandling::Exclude, true), true, vec![1_000]),
                period(CONFIRM, true, vec![1_000]),
                period(CONFIRM, true, vec![1_000]),
            ],
            &Utc,
        )
        .unwrap()
        .period_ids;
        let listed = [ids[0].unwrap(), ids[1].unwrap()];
        assert_eq!(acknowledge_idle_periods(&mut db, &listed).unwrap(), 2);
        assert_eq!(acknowledge_idle_periods(&mut db, &listed).unwrap(), 0);
        let unreviewed = read_idle_periods(&mut db, IdlePeriodQuery::Unreviewed, &Utc).unwrap();
        assert_eq!(unreviewed.len(), 1);
        assert_eq!(Some(unreviewed[0].period_id), ids[2]);
        // What the period kept until then stays in playtime.
        assert_eq!(daily(&db)[0].1, 2);
    }

    #[test]
    fn periods_of_missing_games_are_not_stored() {
        let mut db = database();
        let mut write = period(AUTOMATIC, true, vec![1_000]);
        write.game_id = "missing".to_owned();
        let result = write_idle_periods(&mut db, &[write], &Utc).unwrap();
        assert_eq!(result.period_ids, [None]);
    }

    #[test]
    fn reads_periods_overlapping_a_local_date() {
        let mut db = database();
        write_idle_periods(&mut db, &[period(AUTOMATIC, true, vec![1_000])], &Utc).unwrap();
        let mut read = |date| {
            read_idle_periods(
                &mut db,
                IdlePeriodQuery::Date {
                    local_date: date,
                    game_id: None,
                },
                &Utc,
            )
            .unwrap()
            .len()
        };
        assert_eq!(read("2026-01-01"), 0);
        assert_eq!(read("2026-01-02"), 1);
        assert_eq!(read("2026-01-03"), 0);
        let other_game = read_idle_periods(
            &mut db,
            IdlePeriodQuery::Date {
                local_date: "2026-01-02",
                game_id: Some("other"),
            },
            &Utc,
        )
        .unwrap();
        assert!(other_game.is_empty());
    }
}
