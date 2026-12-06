use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Local, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};

use crate::games::{
    self, ACTIVITY_BITMAP_BYTES, LastPlayedUpdate, PlaytimeMode, PlaytimeUpdate, RunningGames,
};
use crate::settings::SettingsState;

const SAVE_INTERVAL: Duration = Duration::from_secs(60);
const FAILURE_THRESHOLD: u32 = 4;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum DisplayFormat {
    #[default]
    Language,
    Japanese,
    English,
    Colon,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlaytimeSettings {
    active_only: bool,
    display_days: bool,
    display_format: DisplayFormat,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Notice {
    id: u64,
    kind: &'static str,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GameTime {
    game_id: String,
    total_seconds: u64,
    session_seconds: u64,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlaytimeStatus {
    games: Vec<GameTime>,
    notices: Vec<Notice>,
    shutdown_failed: bool,
}

struct SharedState {
    status: PlaytimeStatus,
    next_notice_id: u64,
    discard_on_exit: bool,
}

pub(crate) struct PlaytimeShared(Mutex<SharedState>);

/// Sent whenever the playtime notices or the failed shutdown change, so the app reads them only then.
const PLAYTIME_NOTICES_CHANGED_EVENT: &str = "playtime-notices-changed";

fn notify_notices_changed(app: &tauri::AppHandle) {
    if let Err(error) = app.emit(PLAYTIME_NOTICES_CHANGED_EVENT, ()) {
        eprintln!("Failed to notify playtime notice changes: {error}");
    }
}

impl PlaytimeShared {
    fn notice(state: &mut SharedState, kind: &'static str) {
        state.next_notice_id += 1;
        state.status.notices.push(Notice {
            id: state.next_notice_id,
            kind,
        });
    }
}

pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(PlaytimeShared(Mutex::new(SharedState {
        status: PlaytimeStatus::default(),
        next_notice_id: 0,
        discard_on_exit: false,
    })));
    Ok(())
}

#[tauri::command]
pub(crate) fn get_playtime_settings(
    state: State<'_, SettingsState>,
) -> Result<PlaytimeSettings, String> {
    Ok(state.get()?.playtime)
}

#[tauri::command]
pub(crate) async fn set_playtime_settings(
    app: tauri::AppHandle,
    state: State<'_, SettingsState>,
    settings: PlaytimeSettings,
) -> Result<(), String> {
    state.update(|current| {
        current.playtime = settings;
        Ok(())
    })?;
    crate::running_games::request_refresh(&app);
    Ok(())
}

#[tauri::command]
pub(crate) fn get_playtime_status(
    state: State<'_, PlaytimeShared>,
) -> Result<PlaytimeStatus, String> {
    state
        .0
        .lock()
        .map(|state| state.status.clone())
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn dismiss_playtime_notice(
    app: tauri::AppHandle,
    state: State<'_, PlaytimeShared>,
    id: u64,
) -> Result<(), String> {
    let mut state = state.0.lock().map_err(|error| error.to_string())?;
    let count = state.status.notices.len();
    state.status.notices.retain(|notice| notice.id != id);
    let changed = state.status.notices.len() != count;
    drop(state);
    if changed {
        notify_notices_changed(&app);
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn resolve_playtime_shutdown(
    app: tauri::AppHandle,
    state: State<'_, PlaytimeShared>,
    discard: bool,
) -> Result<(), String> {
    let mut state = state.0.lock().map_err(|error| error.to_string())?;
    if !state.status.shutdown_failed {
        return Err("No failed shutdown is awaiting a decision".to_owned());
    }
    state.status.shutdown_failed = false;
    state.discard_on_exit = discard;
    drop(state);
    app.exit(0);
    Ok(())
}

pub(crate) fn take_discard_on_exit(app: &tauri::AppHandle) -> Result<bool, String> {
    let state = app.state::<PlaytimeShared>();
    let mut state = state.0.lock().map_err(|error| error.to_string())?;
    Ok(std::mem::take(&mut state.discard_on_exit))
}

pub(crate) fn shutdown_failed(app: &tauri::AppHandle) {
    let shared = app.state::<PlaytimeShared>();
    match shared.0.lock() {
        Ok(mut state) => state.status.shutdown_failed = true,
        Err(error) => eprintln!("Failed to report playtime shutdown error: {error}"),
    }
    notify_notices_changed(app);
    crate::tray::show_window(app);
}

#[derive(Default)]
struct Failures {
    count: u32,
    notified: bool,
}

/// Each method returns whether it added a notice.
impl Failures {
    fn failed(&mut self, state: &mut SharedState, kind: &'static str) -> bool {
        self.count = self.count.saturating_add(1);
        if self.count >= FAILURE_THRESHOLD && !self.notified {
            PlaytimeShared::notice(state, kind);
            self.notified = true;
            return true;
        }
        false
    }

    fn succeeded(&mut self, state: &mut SharedState, kind: &'static str) -> bool {
        let notify = self.notified;
        if notify {
            PlaytimeShared::notice(state, kind);
        }
        self.count = 0;
        self.notified = false;
        notify
    }
}

#[derive(Clone, Copy)]
struct Clock {
    wall: DateTime<Utc>,
    awake: Duration,
}

#[cfg(target_os = "windows")]
fn clock() -> Result<Clock, String> {
    use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
    let mut ticks = 0_u64;
    if unsafe { QueryUnbiasedInterruptTime(&mut ticks) } == 0 {
        return Err(io::Error::last_os_error().to_string());
    }
    Ok(Clock {
        wall: Utc::now(),
        awake: Duration::from_nanos(ticks.saturating_mul(100)),
    })
}

#[cfg(not(target_os = "windows"))]
fn clock() -> Result<Clock, String> {
    Err("unsupported_platform".to_owned())
}

struct ForegroundProcess {
    id: u32,
    path: String,
    created_at: Option<u64>,
}

#[cfg(target_os = "windows")]
fn foreground_process() -> Result<Option<ForegroundProcess>, String> {
    let Some(id) = crate::windows::foreground_process_id()? else {
        return Ok(None);
    };
    let path = crate::windows::executable_path(id)
        .map_err(|error| format!("Failed to inspect foreground process: {error:?}"))?;
    Ok(Some(ForegroundProcess {
        id,
        path,
        created_at: crate::windows::process_creation_time(id),
    }))
}

#[cfg(not(target_os = "windows"))]
fn foreground_process() -> Result<Option<ForegroundProcess>, String> {
    Err("unsupported_platform".to_owned())
}

/// Whether the foreground process belongs to the game, including a process its launcher started.
fn foreground_belongs_to(
    foreground: &ForegroundProcess,
    game_id: &str,
    executable_path: &str,
    launched: &games::LaunchedProcesses,
) -> Result<bool, String> {
    Ok(games::same_executable(&foreground.path, executable_path)?
        || launched.game_id(foreground.id, || foreground.created_at) == Some(game_id))
}

#[derive(Default)]
struct GameSession {
    running: bool,
    last_confirmed_running: bool,
    countable: Option<bool>,
    elapsed: Duration,
    last_running: Option<DateTime<Utc>>,
}

struct Observation {
    game_id: String,
    total_seconds: u64,
    running: bool,
    running_known: bool,
    countable: Option<bool>,
}

struct PendingPlaytime {
    duration: Duration,
    // Bits represent local minutes, starting with the least significant bit of the first byte.
    activity_minutes: [u8; ACTIVITY_BITMAP_BYTES],
}

impl Default for PendingPlaytime {
    fn default() -> Self {
        Self {
            duration: Duration::ZERO,
            activity_minutes: [0; ACTIVITY_BITMAP_BYTES],
        }
    }
}

fn active_only(settings: &PlaytimeSettings, mode: PlaytimeMode) -> bool {
    match mode {
        PlaytimeMode::Inherit => settings.active_only,
        PlaytimeMode::Running => false,
        PlaytimeMode::Active => true,
    }
}

pub(crate) struct Tracker {
    last_clock: Option<Clock>,
    sessions: HashMap<String, GameSession>,
    pending: BTreeMap<(String, String), PendingPlaytime>,
    last_played: HashMap<String, DateTime<Utc>>,
    last_save: Option<Duration>,
    save_failures: Failures,
    detection_failures: Failures,
}

impl Tracker {
    pub(crate) fn new() -> Self {
        Self {
            last_clock: None,
            sessions: HashMap::new(),
            pending: BTreeMap::new(),
            last_played: HashMap::new(),
            last_save: None,
            save_failures: Failures::default(),
            detection_failures: Failures::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(id: &str, running: bool, countable: Option<bool>) -> Observation {
        Observation {
            game_id: id.to_owned(),
            total_seconds: 0,
            running,
            running_known: true,
            countable,
        }
    }

    fn sample(seconds: i64, awake_seconds: u64) -> Clock {
        Clock {
            wall: Utc.timestamp_opt(1_700_000_000 + seconds, 0).unwrap(),
            awake: Duration::from_secs(awake_seconds),
        }
    }

    #[test]
    fn individual_mode_overrides_global_mode() {
        let mut settings = PlaytimeSettings::default();
        assert!(!active_only(&settings, PlaytimeMode::Inherit));
        assert!(!active_only(&settings, PlaytimeMode::Running));
        assert!(active_only(&settings, PlaytimeMode::Active));

        settings.active_only = true;
        assert!(active_only(&settings, PlaytimeMode::Inherit));
        assert!(!active_only(&settings, PlaytimeMode::Running));
        assert!(active_only(&settings, PlaytimeMode::Active));
    }

    #[test]
    fn foreground_process_started_by_the_games_launcher_is_active() {
        let launched = games::LaunchedProcesses::new([(20, "game", 200)]);
        let foreground = |id, path: &str, created_at| ForegroundProcess {
            id,
            path: path.to_owned(),
            created_at,
        };
        let belongs = |process: &ForegroundProcess, game_id| {
            foreground_belongs_to(process, game_id, r"C:\Games\launcher.exe", &launched).unwrap()
        };
        assert!(belongs(
            &foreground(10, r"c:\games\LAUNCHER.exe", None),
            "game"
        ));
        let shipping = r"C:\Games\Binaries\game-Shipping.exe";
        assert!(belongs(&foreground(20, shipping, Some(200)), "game"));
        assert!(!belongs(&foreground(20, shipping, Some(201)), "game"));
        assert!(!belongs(&foreground(20, shipping, Some(200)), "other"));
        assert!(!belongs(&foreground(30, shipping, Some(200)), "game"));
    }

    #[test]
    fn playtime_settings_serialize_display_formats_and_reject_invalid_values() {
        for format in [
            DisplayFormat::Language,
            DisplayFormat::Japanese,
            DisplayFormat::English,
            DisplayFormat::Colon,
        ] {
            let settings = PlaytimeSettings {
                display_format: format,
                ..PlaytimeSettings::default()
            };
            let bytes = serde_json::to_vec(&settings).unwrap();
            let loaded: PlaytimeSettings = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(loaded.display_format, format);
        }
        assert!(
            serde_json::from_str::<PlaytimeSettings>(
                r#"{"activeOnly":false,"displayDays":false,"displayFormat":"invalid"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn last_played_does_not_advance_for_an_inactive_game() {
        let mut tracker = Tracker::new();
        let inactive = [observation("game", true, Some(false))];
        let (_, started) = tracker.advance(sample(0, 0), &inactive);
        assert!(started);
        assert_eq!(tracker.last_played["game"], sample(0, 0).wall);
        tracker.advance(sample(5, 5), &inactive);
        assert_eq!(tracker.last_played["game"], sample(0, 0).wall);
        assert!(tracker.pending.is_empty());

        let active = [observation("game", true, Some(true))];
        tracker.advance(sample(10, 10), &active);
        tracker.advance(sample(15, 15), &active);
        assert_eq!(tracker.last_played["game"], sample(15, 15).wall);
        tracker.advance(sample(20, 20), &inactive);
        tracker.advance(sample(25, 25), &inactive);
        assert_eq!(tracker.last_played["game"], sample(15, 15).wall);
    }

    #[test]
    fn records_confirmed_launches_independently_of_foreground_detection() {
        let mut tracker = Tracker::new();
        let unknown_foreground = [observation("game", true, None)];
        let mut unknown_process = observation("game", false, None);
        unknown_process.running_known = false;
        let (_, uncertain) = tracker.advance(sample(-5, 0), &[unknown_process]);
        assert!(!uncertain);
        assert!(tracker.last_played.is_empty());

        let (_, started) = tracker.advance(sample(0, 0), &unknown_foreground);
        assert!(started);
        assert_eq!(tracker.last_played["game"], sample(0, 0).wall);
        assert!(tracker.pending.is_empty());
        assert!(tracker.flush(|_, _| Err("write failed".into())).is_err());
        assert_eq!(tracker.last_played["game"], sample(0, 0).wall);
        tracker
            .flush(|updates, last_played| {
                assert!(updates.is_empty());
                assert_eq!(last_played.len(), 1);
                assert_eq!(
                    last_played[0].timestamp,
                    sample(0, 0).wall.format("%Y-%m-%d %H:%M:%S").to_string()
                );
                Ok(())
            })
            .unwrap();

        let (_, started_again) = tracker.advance(sample(5, 5), &unknown_foreground);
        assert!(!started_again);
        assert!(tracker.last_played.is_empty());

        let mut unknown_process = observation("game", false, None);
        unknown_process.running_known = false;
        tracker.advance(sample(10, 10), &[unknown_process]);
        let (_, recovered) = tracker.advance(sample(15, 15), &unknown_foreground);
        assert!(!recovered);
        assert!(tracker.last_played.is_empty());

        tracker.advance(sample(20, 20), &[observation("game", true, Some(false))]);
        assert!(tracker.last_played.is_empty());
        tracker.advance(sample(25, 25), &[observation("game", false, Some(false))]);
        let (_, restarted) = tracker.advance(sample(30, 30), &unknown_foreground);
        assert!(restarted);
        assert_eq!(tracker.last_played["game"], sample(30, 30).wall);
        assert!(tracker.pending.is_empty());
    }

    #[test]
    fn last_played_uses_latest_confirmed_time_when_running_or_stopped() {
        let mut tracker = Tracker::new();
        let running = [observation("game", true, Some(true))];
        tracker.advance(sample(0, 0), &running);
        assert_eq!(tracker.last_played["game"], sample(0, 0).wall);
        tracker.advance(sample(5, 5), &running);
        assert_eq!(tracker.last_played["game"], sample(5, 5).wall);
        tracker.advance(sample(8, 8), &running);
        assert_eq!(tracker.last_played["game"], sample(8, 8).wall);
        tracker.advance(sample(10, 10), &[observation("game", false, Some(false))]);
        assert_eq!(tracker.last_played["game"], sample(8, 8).wall);
    }

    #[test]
    fn tracks_games_independently_and_excludes_unknown_intervals() {
        let mut tracker = Tracker::new();
        let (times, started) = tracker.advance(
            sample(0, 0),
            &[
                observation("one", true, Some(true)),
                observation("two", true, Some(true)),
            ],
        );
        assert!(started);
        assert_eq!(times[0].session_seconds, 0);
        let (times, _) = tracker.advance(
            sample(5, 5),
            &[
                observation("one", true, Some(false)),
                observation("two", true, Some(true)),
            ],
        );
        assert_eq!(times[0].session_seconds, 5);
        assert_eq!(times[1].session_seconds, 5);
        let (times, _) = tracker.advance(
            sample(10, 10),
            &[
                observation("one", true, Some(true)),
                observation("two", true, None),
            ],
        );
        assert_eq!(times[0].session_seconds, 5);
        assert_eq!(times[1].session_seconds, 5);
        let (times, _) = tracker.advance(
            sample(15, 15),
            &[
                observation("one", true, Some(true)),
                observation("two", true, Some(true)),
            ],
        );
        assert_eq!(times[0].session_seconds, 10);
        assert_eq!(times[1].session_seconds, 5);
        let (_, ended) = tracker.advance(
            sample(20, 20),
            &[
                observation("one", false, Some(false)),
                observation("two", true, Some(true)),
            ],
        );
        assert!(ended);
        assert_eq!(tracker.sessions["one"].elapsed, Duration::from_secs(15));
        let (times, restarted) = tracker.advance(
            sample(25, 25),
            &[
                observation("one", true, Some(true)),
                observation("two", true, Some(true)),
            ],
        );
        assert!(restarted);
        assert_eq!(times[0].session_seconds, 0);
        assert_eq!(times[1].session_seconds, 15);
    }

    #[test]
    fn sleep_gap_is_excluded_and_counting_resumes_afterward() {
        let mut tracker = Tracker::new();
        let game = [observation("game", true, Some(true))];
        tracker.advance(sample(0, 0), &game);
        tracker.advance(sample(3605, 5), &game);
        assert_eq!(tracker.sessions["game"].elapsed, Duration::ZERO);
        tracker.advance(sample(3610, 10), &game);
        assert_eq!(tracker.sessions["game"].elapsed, Duration::from_secs(5));
    }

    #[test]
    fn splits_interval_at_local_midnight() {
        let midnight = Local
            .with_ymd_and_hms(2026, 1, 2, 0, 0, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let mut tracker = Tracker::new();
        tracker.add_interval(
            "game",
            midnight - chrono::Duration::seconds(2),
            Duration::from_secs(5),
            &Local,
        );
        assert_eq!(
            tracker.pending[&("game".into(), "2026-01-01".into())].duration,
            Duration::from_secs(2)
        );
        assert_eq!(
            tracker.pending[&("game".into(), "2026-01-02".into())].duration,
            Duration::from_secs(3)
        );
        assert_eq!(
            tracker.pending[&("game".into(), "2026-01-01".into())].activity_minutes[179],
            0x80
        );
        assert_eq!(
            tracker.pending[&("game".into(), "2026-01-02".into())].activity_minutes[0],
            0x01
        );
    }

    #[test]
    fn folds_repeated_local_minutes_and_leaves_skipped_minutes_empty() {
        let before_fall = chrono::FixedOffset::west_opt(4 * 3600).unwrap();
        let after_fall = chrono::FixedOffset::west_opt(5 * 3600).unwrap();
        let mut tracker = Tracker::new();
        tracker.add_interval(
            "game",
            Utc.with_ymd_and_hms(2026, 11, 1, 5, 30, 0).unwrap(),
            Duration::from_secs(5),
            &before_fall,
        );
        tracker.add_interval(
            "game",
            Utc.with_ymd_and_hms(2026, 11, 1, 6, 30, 0).unwrap(),
            Duration::from_secs(5),
            &after_fall,
        );
        let fall = &tracker.pending[&("game".into(), "2026-11-01".into())];
        assert_eq!(fall.duration, Duration::from_secs(10));
        assert_eq!(fall.activity_minutes[90 / 8], 1 << (90 % 8));
        assert_eq!(
            fall.activity_minutes
                .iter()
                .filter(|byte| **byte != 0)
                .count(),
            1
        );

        tracker.add_interval(
            "game",
            Utc.with_ymd_and_hms(2026, 3, 8, 6, 59, 59).unwrap(),
            Duration::from_secs(1),
            &after_fall,
        );
        tracker.add_interval(
            "game",
            Utc.with_ymd_and_hms(2026, 3, 8, 7, 0, 0).unwrap(),
            Duration::from_secs(1),
            &before_fall,
        );
        let spring = &tracker.pending[&("game".into(), "2026-03-08".into())];
        assert_eq!(
            spring.activity_minutes[119 / 8] & (1 << (119 % 8)),
            1 << (119 % 8)
        );
        assert_eq!(
            spring.activity_minutes[180 / 8] & (1 << (180 % 8)),
            1 << (180 % 8)
        );
        assert!(
            (120..180).all(|minute| spring.activity_minutes[minute / 8] & (1 << (minute % 8)) == 0)
        );
    }

    #[test]
    fn records_only_counted_intervals_across_minute_boundaries() {
        let start = Local
            .with_ymd_and_hms(2026, 1, 2, 12, 0, 58)
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let clock = |seconds| Clock {
            wall: start + chrono::Duration::seconds(seconds),
            awake: Duration::from_secs(seconds as u64),
        };
        let mut tracker = Tracker::new();
        tracker.advance(clock(0), &[observation("game", true, Some(true))]);
        tracker.advance(clock(5), &[observation("game", true, Some(false))]);
        tracker.advance(clock(10), &[observation("game", true, None)]);
        tracker.advance(clock(15), &[observation("game", true, Some(true))]);
        tracker.advance(clock(20), &[observation("game", true, Some(true))]);

        let pending = &tracker.pending[&("game".into(), "2026-01-02".into())];
        assert_eq!(pending.duration, Duration::from_secs(10));
        assert_eq!(pending.activity_minutes[90], 0b0000_0011);
        assert_eq!(
            pending
                .activity_minutes
                .iter()
                .filter(|byte| **byte != 0)
                .count(),
            1
        );
    }

    #[test]
    fn records_partial_minutes_without_marking_an_exclusive_end() {
        let start = Utc.with_ymd_and_hms(2026, 1, 2, 0, 0, 59).unwrap()
            + chrono::Duration::milliseconds(999);
        let mut tracker = Tracker::new();
        tracker.add_interval("game", start, Duration::from_millis(1), &Utc);
        let pending = &tracker.pending[&("game".into(), "2026-01-02".into())];
        assert_eq!(pending.activity_minutes[0], 0b0000_0001);

        tracker.add_interval(
            "game",
            start + chrono::Duration::milliseconds(1),
            Duration::from_millis(1),
            &Utc,
        );
        let pending = &tracker.pending[&("game".into(), "2026-01-02".into())];
        assert_eq!(pending.activity_minutes[0], 0b0000_0011);
        assert_eq!(pending.duration, Duration::from_millis(2));
    }

    #[test]
    fn failed_save_keeps_data_and_success_keeps_fractional_seconds() {
        let mut tracker = Tracker::new();
        let key = ("game".to_owned(), "2026-01-01".to_owned());
        let mut pending = PendingPlaytime::default();
        pending.duration = Duration::from_millis(2500);
        pending.activity_minutes[0] = 1;
        tracker.pending.insert(key.clone(), pending);
        tracker
            .last_played
            .insert("game".to_owned(), sample(0, 0).wall);
        assert!(tracker.flush(|_, _| Err("write failed".into())).is_err());
        assert_eq!(tracker.pending[&key].duration, Duration::from_millis(2500));
        assert_eq!(tracker.pending[&key].activity_minutes[0], 1);
        assert_eq!(tracker.last_played.len(), 1);
        assert_eq!(
            tracker
                .flush(|updates, last| {
                    assert_eq!(updates[0].seconds, 2);
                    assert_eq!(updates[0].activity_minutes[0], 1);
                    assert_eq!(last.len(), 1);
                    Ok(())
                })
                .unwrap(),
            Some(vec!["2026-01-01".to_owned()])
        );
        assert_eq!(tracker.pending[&key].duration, Duration::from_millis(500));
        assert_eq!(tracker.pending[&key].activity_minutes[0], 0);
        assert!(tracker.last_played.is_empty());
        assert_eq!(
            tracker
                .flush(|_, _| panic!("fractional time should be retained"))
                .unwrap(),
            None
        );
    }

    #[test]
    fn saves_activity_even_when_less_than_a_second_is_pending() {
        let mut tracker = Tracker::new();
        let key = ("game".to_owned(), "2026-01-01".to_owned());
        let mut pending = PendingPlaytime::default();
        pending.duration = Duration::from_millis(500);
        pending.activity_minutes[0] = 1;
        tracker.pending.insert(key.clone(), pending);

        assert_eq!(
            tracker
                .flush(|updates, _| {
                    assert_eq!(updates[0].seconds, 0);
                    assert_eq!(updates[0].activity_minutes[0], 1);
                    Ok(())
                })
                .unwrap(),
            Some(vec!["2026-01-01".to_owned()])
        );
        assert_eq!(tracker.pending[&key].duration, Duration::from_millis(500));
        assert_eq!(tracker.pending[&key].activity_minutes[0], 0);
        assert_eq!(
            tracker.flush(|_, _| panic!("nothing new to save")).unwrap(),
            None
        );
    }

    #[test]
    fn flush_reports_distinct_saved_dates_and_last_played_only() {
        let mut tracker = Tracker::new();
        for (game, date) in [
            ("a", "2026-01-01"),
            ("b", "2026-01-01"),
            ("a", "2026-01-02"),
        ] {
            tracker.pending.insert(
                (game.to_owned(), date.to_owned()),
                PendingPlaytime {
                    duration: Duration::from_secs(1),
                    ..Default::default()
                },
            );
        }
        assert_eq!(
            tracker.flush(|_, _| Ok(())).unwrap(),
            Some(vec!["2026-01-01".to_owned(), "2026-01-02".to_owned()])
        );
        tracker
            .last_played
            .insert("a".to_owned(), sample(0, 0).wall);
        assert_eq!(tracker.flush(|_, _| Ok(())).unwrap(), Some(vec![]));
    }

    #[test]
    fn failure_notifications_are_once_per_outage_and_recovery() {
        let mut failures = Failures::default();
        let mut state = SharedState {
            status: PlaytimeStatus::default(),
            next_notice_id: 0,
            discard_on_exit: false,
        };
        for _ in 0..3 {
            failures.failed(&mut state, "failed");
        }
        failures.succeeded(&mut state, "recovered");
        assert!(state.status.notices.is_empty());
        for _ in 0..6 {
            failures.failed(&mut state, "failed");
        }
        failures.succeeded(&mut state, "recovered");
        assert_eq!(
            state
                .status
                .notices
                .iter()
                .map(|notice| notice.kind)
                .collect::<Vec<_>>(),
            ["failed", "recovered"]
        );
    }
}

impl Tracker {
    fn add_interval(
        &mut self,
        game_id: &str,
        start: DateTime<Utc>,
        duration: Duration,
        timezone: &impl TimeZone,
    ) {
        let mut offset = Duration::ZERO;
        while offset < duration {
            let current =
                start + chrono::Duration::from_std(offset).expect("interval is representable");
            let next_second = Utc
                .timestamp_opt(current.timestamp() + 1, 0)
                .single()
                .expect("valid timestamp");
            let to_boundary = (next_second - current).to_std().expect("future timestamp");
            let part = (duration - offset).min(to_boundary);
            let local = current.with_timezone(timezone);
            let date = local.date_naive().format("%Y-%m-%d").to_string();
            let minute = (local.hour() * 60 + local.minute()) as usize;
            let pending = self.pending.entry((game_id.to_owned(), date)).or_default();
            pending.duration += part;
            pending.activity_minutes[minute / 8] |= 1 << (minute % 8);
            offset += part;
        }
    }

    fn note_detection(&mut self, app: &tauri::AppHandle, failed: bool) {
        let shared = app.state::<PlaytimeShared>();
        let added = match shared.0.lock() {
            Ok(mut state) => {
                if failed {
                    self.detection_failures
                        .failed(&mut state, "detection_failed")
                } else {
                    self.detection_failures
                        .succeeded(&mut state, "detection_recovered")
                }
            }
            Err(error) => {
                eprintln!("Failed to update playtime detection status: {error}");
                false
            }
        };
        if added {
            notify_notices_changed(app);
        }
    }

    pub(crate) fn refresh(
        &mut self,
        app: &tauri::AppHandle,
        running: &Result<RunningGames, String>,
        allow_save: bool,
    ) {
        let sample = (|| -> Result<_, String> {
            let now = clock()?;
            let settings = app.state::<SettingsState>().get()?.playtime;
            let games = games::playtime_games(app)?;
            if (!self.sessions.is_empty()
                || !self.pending.is_empty()
                || !self.last_played.is_empty())
                && !games::game_database_exists(app)?
            {
                return Err("The game database is unavailable".to_owned());
            }
            let running = running.as_ref().map_err(Clone::clone)?;
            let active_needed = games.iter().any(|game| {
                let active = active_only(&settings, game.mode);
                active
                    && running
                        .games
                        .iter()
                        .any(|running| running.game_id == game.game_id)
            });
            let foreground = if active_needed {
                foreground_process()
            } else {
                Ok(None)
            };
            Ok((now, settings, games, running, foreground))
        })();
        let (now, settings, games, running, foreground) = match sample {
            Ok(sample) => sample,
            Err(error) => {
                eprintln!("Failed to sample playtime: {error}");
                self.last_clock = None;
                for session in self.sessions.values_mut() {
                    session.countable = None;
                }
                self.note_detection(app, true);
                if allow_save {
                    if let Ok(now) = clock() {
                        let due = self
                            .last_save
                            .is_none_or(|last| now.awake.saturating_sub(last) >= SAVE_INTERVAL);
                        if due {
                            self.last_save = Some(now.awake);
                            if let Err(error) = self.save(app) {
                                eprintln!("Failed to save playtime: {error}");
                            }
                        }
                    }
                }
                return;
            }
        };

        let running_ids: HashSet<_> = running
            .games
            .iter()
            .map(|game| game.game_id.as_str())
            .collect();
        let uncertain: HashSet<_> = running
            .uncertain_game_ids
            .iter()
            .map(String::as_str)
            .collect();
        let mut incomplete = !uncertain.is_empty();
        let mut observations = Vec::new();
        for game in &games {
            let is_running = running_ids.contains(game.game_id.as_str());
            let countable = if uncertain.contains(game.game_id.as_str()) {
                None
            } else if !is_running {
                Some(false)
            } else {
                if active_only(&settings, game.mode) {
                    match &foreground {
                        Ok(Some(foreground)) => match foreground_belongs_to(
                            foreground,
                            &game.game_id,
                            &game.executable_path,
                            &running.launched_processes,
                        ) {
                            Ok(active) => Some(active),
                            Err(error) => {
                                eprintln!("Failed to compare foreground executable: {error}");
                                None
                            }
                        },
                        Ok(None) => Some(false),
                        Err(error) => {
                            eprintln!("Failed to determine foreground executable: {error}");
                            None
                        }
                    }
                } else {
                    Some(true)
                }
            };
            if countable.is_none() {
                incomplete = true;
            }
            observations.push(Observation {
                game_id: game.game_id.clone(),
                total_seconds: game.total_seconds,
                running: is_running,
                running_known: !uncertain.contains(game.game_id.as_str()),
                countable,
            });
        }
        let (game_times, save_now) = self.advance(now, &observations);
        self.note_detection(app, incomplete);
        let shared = app.state::<PlaytimeShared>();
        match shared.0.lock() {
            Ok(mut state) => state.status.games = game_times,
            Err(error) => eprintln!("Failed to update playtime display: {error}"),
        }
        let due = self
            .last_save
            .is_none_or(|last| now.awake.saturating_sub(last) >= SAVE_INTERVAL);
        if allow_save && (save_now || due) {
            self.last_save = Some(now.awake);
            if let Err(error) = self.save(app) {
                eprintln!("Failed to save playtime: {error}");
            }
        }
    }

    fn advance(&mut self, now: Clock, observations: &[Observation]) -> (Vec<GameTime>, bool) {
        let elapsed = self.last_clock.and_then(|previous| {
            let awake = now.awake.checked_sub(previous.awake)?;
            let wall = (now.wall - previous.wall).to_std().ok()?;
            (wall.abs_diff(awake) <= Duration::from_secs(1)).then_some((previous.wall, awake))
        });
        let mut save_now = false;
        let mut game_times = Vec::new();
        let mut present = HashSet::new();
        for game in observations {
            present.insert(game.game_id.clone());
            let session = self.sessions.entry(game.game_id.clone()).or_default();
            let previous_running = session.running;
            let previous_countable = session.countable;
            let previous_last_running = session.last_running;
            if game.running_known {
                if game.running && !session.last_confirmed_running {
                    self.last_played.insert(game.game_id.clone(), now.wall);
                    save_now = true;
                }
                session.last_confirmed_running = game.running;
            }
            if game.countable.is_some() {
                if game.running && !previous_running {
                    session.elapsed = Duration::ZERO;
                    save_now = true;
                } else if !game.running && previous_running {
                    save_now = true;
                }
                session.running = game.running;
                if game.running {
                    session.last_running = Some(now.wall);
                }
            }
            if let (Some((start, duration)), Some(true), Some(_)) =
                (elapsed, previous_countable, game.countable)
            {
                session.elapsed += duration;
                let last = if game.running && game.countable == Some(true) {
                    Some(now.wall)
                } else {
                    previous_last_running
                };
                if let Some(last) = last {
                    self.last_played.insert(game.game_id.clone(), last);
                }
                self.add_interval(&game.game_id, start, duration, &Local);
            }
            let session = self
                .sessions
                .get_mut(&game.game_id)
                .expect("session exists");
            session.countable = game.countable;
            let pending = self
                .pending
                .iter()
                .filter(|((id, _), _)| id == &game.game_id)
                .fold(Duration::ZERO, |sum, (_, pending)| sum + pending.duration);
            if game.running {
                game_times.push(GameTime {
                    game_id: game.game_id.clone(),
                    total_seconds: game.total_seconds + pending.as_secs(),
                    session_seconds: session.elapsed.as_secs(),
                });
            }
        }
        self.sessions.retain(|id, _| present.contains(id));
        self.pending.retain(|(id, _), _| present.contains(id));
        self.last_played.retain(|id, _| present.contains(id));
        self.last_clock = Some(now);
        (game_times, save_now)
    }

    pub(crate) fn save(&mut self, app: &tauri::AppHandle) -> Result<(), String> {
        let result =
            self.flush(|updates, last_played| games::save_playtime(app, updates, last_played));
        if matches!(result, Ok(None)) {
            return Ok(());
        }
        let shared = app.state::<PlaytimeShared>();
        let added = match shared.0.lock() {
            Ok(mut state) => {
                if result.is_ok() {
                    self.save_failures.succeeded(&mut state, "save_recovered")
                } else {
                    self.save_failures.failed(&mut state, "save_failed")
                }
            }
            Err(error) => {
                eprintln!("Failed to update playtime save status: {error}");
                false
            }
        };
        if added {
            notify_notices_changed(app);
        }
        if let Ok(Some(ref dates)) = result {
            if let Err(error) = app.emit("playtime-saved", dates) {
                eprintln!("Failed to notify playtime save: {error}");
            }
        }
        result.map(|_| ())
    }

    fn flush(
        &mut self,
        save: impl FnOnce(&[PlaytimeUpdate], &[LastPlayedUpdate]) -> Result<(), String>,
    ) -> Result<Option<Vec<String>>, String> {
        let updates: Vec<_> = self
            .pending
            .iter()
            .filter_map(|((game_id, local_date), pending)| {
                let seconds = pending.duration.as_secs();
                (seconds > 0 || pending.activity_minutes.iter().any(|byte| *byte != 0)).then(|| {
                    PlaytimeUpdate {
                        game_id: game_id.clone(),
                        local_date: local_date.clone(),
                        seconds: i64::try_from(seconds).expect("playtime fits in SQLite integer"),
                        activity_minutes: pending.activity_minutes,
                    }
                })
            })
            .collect();
        let last_played: Vec<_> = self
            .last_played
            .iter()
            .map(|(game_id, timestamp)| LastPlayedUpdate {
                game_id: game_id.clone(),
                timestamp: timestamp.format("%Y-%m-%d %H:%M:%S").to_string(),
            })
            .collect();
        if updates.is_empty() && last_played.is_empty() {
            return Ok(None);
        }
        save(&updates, &last_played)?;
        let mut dates: Vec<_> = updates
            .iter()
            .map(|update| update.local_date.clone())
            .collect();
        dates.sort_unstable();
        dates.dedup();
        for update in updates {
            let key = (update.game_id, update.local_date);
            if let Some(pending) = self.pending.get_mut(&key) {
                pending.duration -= Duration::from_secs(update.seconds as u64);
                pending.activity_minutes = [0; ACTIVITY_BITMAP_BYTES];
            }
        }
        self.pending
            .retain(|_, pending| !pending.duration.is_zero());
        self.last_played.clear();
        Ok(Some(dates))
    }
}
