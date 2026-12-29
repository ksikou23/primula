use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::num::NonZeroU32;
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

/// Whether time without input counts as playtime until the user reviews it.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IdleHandling {
    /// Leave the time after the grace time out of playtime.
    #[default]
    Exclude,
    /// Keep all the time in playtime.
    Include,
}

impl IdleHandling {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Exclude => "exclude",
            Self::Include => "include",
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlaytimeSettings {
    active_only: bool,
    display_days: bool,
    display_format: DisplayFormat,
    /// Whether time without input stops being counted as playtime.
    #[serde(default)]
    idle_detection: bool,
    /// Minutes without a key press, click or scroll after which the user is found idle.
    /// Missing means the default, which the settings screen shows before the user picks one.
    #[serde(default)]
    idle_timeout_minutes: Option<NonZeroU32>,
    /// Minutes after the last input kept in playtime when time without input is excluded, and the
    /// range first offered when the user chooses what to keep.
    #[serde(default)]
    idle_grace_minutes: u32,
    #[serde(default)]
    idle_handling: IdleHandling,
    /// Whether each period without input waits for the user to choose what to keep.
    #[serde(default)]
    idle_review_required: bool,
    /// Whether moving the cursor counts as input.
    #[serde(default)]
    idle_count_mouse_movement: bool,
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
    /// Time since the last input, added once the user acts again.
    unconfirmed_seconds: u64,
    /// Time in the current period without input that is left out of playtime, or with
    /// `IdleHandling::Include` all of it.
    idle_seconds: u64,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlaytimeStatus {
    games: Vec<GameTime>,
    notices: Vec<Notice>,
    shutdown_failed: bool,
    input_idle: bool,
    /// The last input before the current period without input.
    idle_since: Option<String>,
    idle_handling: Option<IdleHandling>,
}

struct SharedState {
    status: PlaytimeStatus,
    next_notice_id: u64,
    discard_on_exit: bool,
}

pub(crate) struct PlaytimeShared(Mutex<SharedState>);

/// Sent whenever the playtime notices or the failed shutdown change, so the app reads them only then.
const PLAYTIME_NOTICES_CHANGED_EVENT: &str = "playtime-notices-changed";

/// Sent whenever counting stops or resumes for lack of input, and with each save while time waits
/// for input or a period without input goes on, since the home screen reads playtime only on events.
const PLAYTIME_IDLE_CHANGED_EVENT: &str = "playtime-idle-changed";

/// Sent whenever a stored period without input is added, ends or changes.
const IDLE_PERIODS_CHANGED_EVENT: &str = "idle-periods-changed";

fn notify_notices_changed(app: &tauri::AppHandle) {
    if let Err(error) = app.emit(PLAYTIME_NOTICES_CHANGED_EVENT, ()) {
        eprintln!("Failed to notify playtime notice changes: {error}");
    }
}

pub(crate) fn notify_idle_periods_changed(app: &tauri::AppHandle) {
    if let Err(error) = app.emit(IDLE_PERIODS_CHANGED_EVENT, ()) {
        eprintln!("Failed to notify idle period changes: {error}");
    }
}

impl PlaytimeShared {
    /// The playtime of a running game in this session and in total, in seconds.
    pub(crate) fn game_seconds(&self, game_id: &str) -> Result<Option<(u64, u64)>, String> {
        let state = self.0.lock().map_err(|error| error.to_string())?;
        Ok(state
            .status
            .games
            .iter()
            .find(|game| game.game_id == game_id)
            .map(|game| (game.session_seconds, game.total_seconds)))
    }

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

/// Playtime counted after the last user action, kept out of the totals until the user acts again
/// or, up to the grace time, until the user is found idle.
#[derive(Clone)]
struct TentativeInterval {
    game_id: String,
    start: DateTime<Utc>,
    duration: Duration,
    last_running: Option<DateTime<Utc>>,
    current_session: bool,
}

/// Matches `defaultIdleTimeoutMinutes` on the settings screen.
const DEFAULT_IDLE_TIMEOUT_MINUTES: u32 = 30;

/// How a period without input is kept, fixed when the user is found idle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct IdlePolicy {
    grace: Duration,
    handling: IdleHandling,
    review_required: bool,
}

#[derive(Clone, Copy)]
struct IdleConfig {
    timeout: Duration,
    count_mouse_movement: bool,
    policy: IdlePolicy,
}

impl IdleConfig {
    fn from_settings(settings: &PlaytimeSettings) -> Option<Self> {
        if !settings.idle_detection {
            return None;
        }
        let minutes = settings
            .idle_timeout_minutes
            .map_or(DEFAULT_IDLE_TIMEOUT_MINUTES, NonZeroU32::get);
        let timeout = Duration::from_secs(u64::from(minutes) * 60);
        Some(Self {
            timeout,
            count_mouse_movement: settings.idle_count_mouse_movement,
            policy: IdlePolicy {
                grace: Duration::from_secs(u64::from(settings.idle_grace_minutes) * 60)
                    .min(timeout),
                handling: settings.idle_handling,
                review_required: settings.idle_review_required,
            },
        })
    }
}

#[derive(Clone, Copy)]
struct Activity {
    /// The last key press, click or scroll, as time awake since boot.
    last_input: Duration,
    config: IdleConfig,
}

impl Activity {
    fn idle(&self, now: Clock) -> bool {
        now.awake.saturating_sub(self.last_input) >= self.config.timeout
    }

    fn last_input_wall(&self, now: Clock) -> DateTime<Utc> {
        now.wall
            - chrono::Duration::from_std(now.awake.saturating_sub(self.last_input))
                .unwrap_or_default()
    }
}

#[cfg(target_os = "windows")]
fn input_activity(app: &tauri::AppHandle, config: Option<IdleConfig>) -> Option<Activity> {
    let input = app.state::<crate::input_activity::InputActivity>();
    let Some(config) = config else {
        input.stop();
        return None;
    };
    // Without input activity, playtime is counted as though the user were active.
    input
        .last_input(config.count_mouse_movement)
        .ok()
        .map(|last_input| Activity { last_input, config })
}

#[cfg(not(target_os = "windows"))]
fn input_activity(_app: &tauri::AppHandle, _config: Option<IdleConfig>) -> Option<Activity> {
    None
}

/// The user has been found idle: time after `last_input` is recorded in periods without input.
#[derive(Clone, Copy)]
struct IdleState {
    last_input: DateTime<Utc>,
    policy: IdlePolicy,
}

/// A game's time without input, minute by minute, until it is stored once closed.
struct IdlePeriodRecord {
    period_id: Option<i64>,
    game_id: String,
    last_input_at: DateTime<Utc>,
    started_at: DateTime<Utc>,
    ended_at: DateTime<Utc>,
    policy: IdlePolicy,
    /// Counted time in each minute from the minute `started_at` falls in.
    slots: Vec<Duration>,
    closed: bool,
    dirty: bool,
}

impl IdlePeriodRecord {
    fn new(game_id: &str, idle: IdleState, start: DateTime<Utc>) -> Self {
        Self {
            period_id: None,
            game_id: game_id.to_owned(),
            last_input_at: idle.last_input,
            started_at: start,
            ended_at: start,
            policy: idle.policy,
            slots: Vec::new(),
            closed: false,
            dirty: true,
        }
    }

    /// The minutes that end nearest the grace time after the last input.
    fn suggested_minutes(&self) -> usize {
        let cut =
            self.last_input_at + chrono::Duration::from_std(self.policy.grace).unwrap_or_default();
        let seconds = (cut - self.base()).num_seconds().max(0);
        usize::try_from((seconds + 30) / 60).unwrap_or(usize::MAX)
    }

    /// The minutes kept in playtime until the user reviews the period.
    fn initial_kept_minutes(&self) -> usize {
        match self.policy.handling {
            IdleHandling::Exclude => self.suggested_minutes().min(self.slots.len()),
            IdleHandling::Include => self.slots.len(),
        }
    }

    /// The time kept in playtime until the user reviews the period.
    fn kept(&self) -> Duration {
        self.slots[..self.initial_kept_minutes()].iter().sum()
    }

    fn base(&self) -> DateTime<Utc> {
        let seconds = self.started_at.timestamp();
        Utc.timestamp_opt(seconds - seconds.rem_euclid(60), 0)
            .single()
            .expect("valid timestamp")
    }

    fn record(&mut self, start: DateTime<Utc>, duration: Duration) {
        let base = self.base();
        let mut offset = Duration::ZERO;
        while offset < duration {
            let current =
                start + chrono::Duration::from_std(offset).expect("interval is representable");
            let seconds = current.timestamp();
            let next_minute = Utc
                .timestamp_opt(seconds - seconds.rem_euclid(60) + 60, 0)
                .single()
                .expect("valid timestamp");
            let part =
                (duration - offset).min((next_minute - current).to_std().unwrap_or_default());
            if part.is_zero() {
                break;
            }
            if let Ok(index) = usize::try_from((current - base).num_minutes()) {
                if index >= self.slots.len() {
                    self.slots.resize(index + 1, Duration::ZERO);
                }
                self.slots[index] += part;
            }
            offset += part;
        }
        let end = start + chrono::Duration::from_std(duration).expect("interval is representable");
        self.ended_at = self.ended_at.max(end);
        self.dirty = true;
    }

    fn total(&self) -> Duration {
        self.slots.iter().sum()
    }

    fn write(&self) -> games::IdlePeriodWrite {
        games::IdlePeriodWrite {
            period_id: self.period_id,
            game_id: self.game_id.clone(),
            last_input_at: self.last_input_at,
            started_at: self.started_at,
            ended_at: self.ended_at,
            handling: self.policy.handling,
            review_required: self.policy.review_required,
            suggested_minutes: u32::try_from(self.suggested_minutes()).unwrap_or(u32::MAX),
            closed: self.closed,
            slot_milliseconds: self
                .slots
                .iter()
                .map(|slot| u16::try_from(slot.as_millis().min(60_000)).expect("at most a minute"))
                .collect(),
        }
    }
}

/// What saving the periods without input changed.
struct IdlePeriodFlush {
    dates: Vec<String>,
    periods_changed: bool,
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
    /// Games the user has not confirmed yet, for which periods without input are not stored.
    provisional: HashSet<String>,
    pending: BTreeMap<(String, String), PendingPlaytime>,
    tentative: Vec<TentativeInterval>,
    last_input_seen: Option<Duration>,
    idle: Option<IdleState>,
    /// Open periods and closed ones not yet stored.
    idle_periods: Vec<IdlePeriodRecord>,
    orphans_closed: bool,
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
            provisional: HashSet::new(),
            pending: BTreeMap::new(),
            tentative: Vec::new(),
            last_input_seen: None,
            idle: None,
            idle_periods: Vec::new(),
            orphans_closed: false,
            last_played: HashMap::new(),
            last_save: None,
            save_failures: Failures::default(),
            detection_failures: Failures::default(),
        }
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
            let watch_input = IdleConfig::from_settings(&settings).filter(|_| {
                !running.games.is_empty()
                    || !running.provisional.is_empty()
                    || !self.tentative.is_empty()
                    || self.idle_periods.iter().any(|period| !period.closed)
            });
            let activity = input_activity(app, watch_input);
            let active_needed = games.iter().any(|game| {
                let active = active_only(&settings, game.mode);
                active
                    && running
                        .games
                        .iter()
                        .chain(&running.provisional)
                        .any(|running| running.game_id == game.game_id)
            });
            let foreground = if active_needed {
                foreground_process()
            } else {
                Ok(None)
            };
            Ok((now, settings, games, running, foreground, activity))
        })();
        let (now, settings, games, running, foreground, activity) = match sample {
            Ok(sample) => sample,
            Err(error) => {
                eprintln!("Failed to sample playtime: {error}");
                self.last_clock = None;
                for session in self.sessions.values_mut() {
                    session.countable = None;
                }
                self.note_detection(app, true);
                if allow_save && let Ok(now) = clock() {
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
                return;
            }
        };

        let running_ids: HashSet<_> = running
            .games
            .iter()
            .chain(&running.provisional)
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
        self.provisional = games
            .iter()
            .filter(|game| game.provisional)
            .map(|game| game.game_id.clone())
            .collect();
        let (game_times, save_now) = self.advance(now, &observations, activity);
        self.note_detection(app, incomplete);
        let shared = app.state::<PlaytimeShared>();
        let idle = self.idle;
        let idle_changed = match shared.0.lock() {
            Ok(mut state) => {
                state.status.games = game_times;
                state.status.idle_since = idle.map(|idle| idle.last_input.to_rfc3339());
                state.status.idle_handling = idle.map(|idle| idle.policy.handling);
                std::mem::replace(&mut state.status.input_idle, idle.is_some()) != idle.is_some()
            }
            Err(error) => {
                eprintln!("Failed to update playtime display: {error}");
                false
            }
        };
        let due = self
            .last_save
            .is_none_or(|last| now.awake.saturating_sub(last) >= SAVE_INTERVAL);
        let saving = allow_save && (save_now || due);
        if saving {
            self.last_save = Some(now.awake);
            if let Err(error) = self.save(app) {
                eprintln!("Failed to save playtime: {error}");
            }
        }
        let waiting = !self.tentative.is_empty() || idle.is_some();
        if (idle_changed || (saving && waiting))
            && let Err(error) = app.emit(PLAYTIME_IDLE_CHANGED_EVENT, ())
        {
            eprintln!("Failed to notify playtime idle changes: {error}");
        }
    }

    fn advance(
        &mut self,
        now: Clock,
        observations: &[Observation],
        activity: Option<Activity>,
    ) -> (Vec<GameTime>, bool) {
        let elapsed = self.last_clock.and_then(|previous| {
            let awake = now.awake.checked_sub(previous.awake)?;
            let wall = (now.wall - previous.wall).to_std().ok()?;
            (wall.abs_diff(awake) <= Duration::from_secs(1)).then_some((previous.wall, awake))
        });
        // An interval in which the user acted is counted whole, along with the tentative time
        // before it. Watching input starts as though the user acted then.
        let last_input = activity.map(|activity| activity.last_input);
        let confirmed = match (last_input, self.last_input_seen) {
            (Some(last_input), Some(seen)) => last_input > seen,
            _ => true,
        };
        self.last_input_seen = last_input;
        let idle = activity.filter(|activity| activity.idle(now));
        let mut save_now = false;
        if confirmed || (idle.is_none() && self.idle.is_some()) {
            save_now |= self.close_idle_periods(None);
            self.idle = None;
        }
        if confirmed {
            self.confirm_tentative();
        }
        if let Some(activity) = idle
            && self.idle.is_none()
        {
            let state = IdleState {
                last_input: activity.last_input_wall(now),
                policy: activity.config.policy,
            };
            self.idle = Some(state);
            // The time waiting for input becomes the start of the period without input.
            for interval in std::mem::take(&mut self.tentative) {
                self.record_idle(&interval.game_id, state, interval.start, interval.duration);
            }
            save_now = true;
        }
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
            let mut stopped = false;
            if game.countable.is_some() {
                if game.running && !previous_running {
                    session.elapsed = Duration::ZERO;
                    for interval in &mut self.tentative {
                        if interval.game_id == game.game_id {
                            interval.current_session = false;
                        }
                    }
                    save_now = true;
                } else if !game.running && previous_running {
                    stopped = true;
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
                let last = if game.running && game.countable == Some(true) {
                    Some(now.wall)
                } else {
                    previous_last_running
                };
                if confirmed {
                    session.elapsed += duration;
                    if let Some(last) = last {
                        self.last_played.insert(game.game_id.clone(), last);
                    }
                    self.add_interval(&game.game_id, start, duration, &Local);
                } else if let Some(idle) = self.idle {
                    self.record_idle(&game.game_id, idle, start, duration);
                } else {
                    self.tentative.push(TentativeInterval {
                        game_id: game.game_id.clone(),
                        start,
                        duration,
                        last_running: last,
                        current_session: true,
                    });
                }
            }
            if stopped {
                save_now |= self.close_idle_periods(Some(&game.game_id));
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
            let unconfirmed: Duration = self
                .tentative
                .iter()
                .filter(|interval| interval.game_id == game.game_id)
                .map(|interval| interval.duration)
                .sum();
            // The kept part of a period counts as playtime once stored, and before.
            let (idle_time, kept_idle_time, open_kept) = self
                .idle_periods
                .iter()
                .filter(|period| period.game_id == game.game_id)
                .fold(
                    (Duration::ZERO, Duration::ZERO, Duration::ZERO),
                    |(idle, kept, open_kept), period| {
                        let period_kept = period.kept();
                        if period.closed {
                            return (idle, kept + period_kept, open_kept);
                        }
                        let shown = match period.policy.handling {
                            IdleHandling::Exclude => period.total() - period_kept,
                            IdleHandling::Include => period.total(),
                        };
                        (idle + shown, kept + period_kept, open_kept + period_kept)
                    },
                );
            if game.running {
                let session = &self.sessions[&game.game_id];
                game_times.push(GameTime {
                    game_id: game.game_id.clone(),
                    total_seconds: game.total_seconds + (pending + kept_idle_time).as_secs(),
                    session_seconds: (session.elapsed + open_kept).as_secs(),
                    unconfirmed_seconds: unconfirmed.as_secs(),
                    idle_seconds: idle_time.as_secs(),
                });
            }
        }
        self.sessions.retain(|id, _| present.contains(id));
        self.pending.retain(|(id, _), _| present.contains(id));
        self.tentative
            .retain(|interval| present.contains(&interval.game_id));
        self.idle_periods
            .retain(|period| present.contains(&period.game_id));
        self.last_played.retain(|id, _| present.contains(id));
        self.last_clock = Some(now);
        (game_times, save_now)
    }

    /// Counts a tentative interval as playtime.
    fn confirm_interval(&mut self, interval: TentativeInterval) {
        if interval.current_session
            && let Some(session) = self.sessions.get_mut(&interval.game_id)
        {
            session.elapsed += interval.duration;
        }
        if let Some(last) = interval.last_running {
            let latest = self
                .last_played
                .entry(interval.game_id.clone())
                .or_insert(last);
            *latest = (*latest).max(last);
        }
        self.add_interval(&interval.game_id, interval.start, interval.duration, &Local);
    }

    fn confirm_tentative(&mut self) {
        for interval in std::mem::take(&mut self.tentative) {
            self.confirm_interval(interval);
        }
    }

    fn record_idle(
        &mut self,
        game_id: &str,
        idle: IdleState,
        start: DateTime<Utc>,
        duration: Duration,
    ) {
        // Periods are reviewed in a game's history, which a provisional game does not have, so its
        // time is counted or left out for good.
        if self.provisional.contains(game_id) {
            if idle.policy.handling == IdleHandling::Include {
                self.add_interval(game_id, start, duration, &Local);
            }
            return;
        }
        let index = match self
            .idle_periods
            .iter()
            .position(|period| !period.closed && period.game_id == game_id)
        {
            Some(index) => index,
            None => {
                self.idle_periods
                    .push(IdlePeriodRecord::new(game_id, idle, start));
                self.idle_periods.len() - 1
            }
        };
        self.idle_periods[index].record(start, duration);
    }

    /// Ends the open periods without input, of one game or of all. Returns whether any ended.
    fn close_idle_periods(&mut self, game_id: Option<&str>) -> bool {
        let mut closed = false;
        for period in &mut self.idle_periods {
            if period.closed || game_id.is_some_and(|id| id != period.game_id) {
                continue;
            }
            period.closed = true;
            period.dirty = true;
            closed = true;
            // Time kept until reviewed joins the session it was counted in.
            if let Some(session) = self.sessions.get_mut(&period.game_id) {
                session.elapsed += period.kept();
            }
        }
        self.idle_periods.retain(|period| {
            !(period.closed && period.period_id.is_none() && period.total().is_zero())
        });
        closed
    }

    /// Ends periods without input and counts the time waiting for input, before the app exits.
    pub(crate) fn finish(&mut self) {
        self.close_idle_periods(None);
        self.idle = None;
        self.confirm_tentative();
    }

    pub(crate) fn save(&mut self, app: &tauri::AppHandle) -> Result<(), String> {
        let playtime =
            self.flush(|updates, last_played| games::save_playtime(app, updates, last_played));
        let periods = self.flush_idle_periods(|periods, close_orphans| {
            games::save_idle_periods(app, periods, close_orphans)
        });
        if matches!(playtime, Ok(None)) && matches!(periods, Ok(None)) {
            return Ok(());
        }
        let result = match (&playtime, &periods) {
            (Err(error), _) | (_, Err(error)) => Err(error.clone()),
            _ => Ok(()),
        };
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
        let mut dates = match &playtime {
            Ok(Some(dates)) => Some(dates.clone()),
            _ => None,
        };
        if let Ok(Some(flushed)) = &periods {
            if flushed.periods_changed {
                notify_idle_periods_changed(app);
            }
            if !flushed.dates.is_empty() {
                let all = dates.get_or_insert_with(Vec::new);
                all.extend(flushed.dates.iter().cloned());
                all.sort_unstable();
                all.dedup();
            }
        }
        if let Some(dates) = dates
            && let Err(error) = app.emit("playtime-saved", dates)
        {
            eprintln!("Failed to notify playtime save: {error}");
        }
        result
    }

    fn flush_idle_periods(
        &mut self,
        save: impl FnOnce(
            &[games::IdlePeriodWrite],
            bool,
        ) -> Result<games::IdlePeriodWriteResult, String>,
    ) -> Result<Option<IdlePeriodFlush>, String> {
        let indices: Vec<usize> = (0..self.idle_periods.len())
            .filter(|index| self.idle_periods[*index].dirty)
            .collect();
        if indices.is_empty() && self.orphans_closed {
            return Ok(None);
        }
        let writes: Vec<_> = indices
            .iter()
            .map(|index| self.idle_periods[*index].write())
            .collect();
        let close_orphans = !self.orphans_closed;
        let result = save(&writes, close_orphans)?;
        self.orphans_closed = true;
        let mut periods_changed = close_orphans && !result.dates.is_empty();
        let mut missing = Vec::new();
        for (index, period_id) in indices.into_iter().zip(result.period_ids) {
            let period = &mut self.idle_periods[index];
            period.dirty = false;
            if period.period_id.is_none() || period.closed {
                periods_changed = true;
            }
            match period_id {
                Some(period_id) => period.period_id = Some(period_id),
                None => missing.push(index),
            }
        }
        let mut index = 0;
        self.idle_periods.retain(|period| {
            let keep = !missing.contains(&index) && !(period.closed && !period.dirty);
            index += 1;
            keep
        });
        Ok(Some(IdlePeriodFlush {
            dates: result.dates,
            periods_changed,
        }))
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
        let (_, started) = tracker.advance(sample(0, 0), &inactive, None);
        assert!(started);
        assert_eq!(tracker.last_played["game"], sample(0, 0).wall);
        tracker.advance(sample(5, 5), &inactive, None);
        assert_eq!(tracker.last_played["game"], sample(0, 0).wall);
        assert!(tracker.pending.is_empty());

        let active = [observation("game", true, Some(true))];
        tracker.advance(sample(10, 10), &active, None);
        tracker.advance(sample(15, 15), &active, None);
        assert_eq!(tracker.last_played["game"], sample(15, 15).wall);
        tracker.advance(sample(20, 20), &inactive, None);
        tracker.advance(sample(25, 25), &inactive, None);
        assert_eq!(tracker.last_played["game"], sample(15, 15).wall);
    }

    #[test]
    fn records_confirmed_launches_independently_of_foreground_detection() {
        let mut tracker = Tracker::new();
        let unknown_foreground = [observation("game", true, None)];
        let mut unknown_process = observation("game", false, None);
        unknown_process.running_known = false;
        let (_, uncertain) = tracker.advance(sample(-5, 0), &[unknown_process], None);
        assert!(!uncertain);
        assert!(tracker.last_played.is_empty());

        let (_, started) = tracker.advance(sample(0, 0), &unknown_foreground, None);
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

        let (_, started_again) = tracker.advance(sample(5, 5), &unknown_foreground, None);
        assert!(!started_again);
        assert!(tracker.last_played.is_empty());

        let mut unknown_process = observation("game", false, None);
        unknown_process.running_known = false;
        tracker.advance(sample(10, 10), &[unknown_process], None);
        let (_, recovered) = tracker.advance(sample(15, 15), &unknown_foreground, None);
        assert!(!recovered);
        assert!(tracker.last_played.is_empty());

        tracker.advance(
            sample(20, 20),
            &[observation("game", true, Some(false))],
            None,
        );
        assert!(tracker.last_played.is_empty());
        tracker.advance(
            sample(25, 25),
            &[observation("game", false, Some(false))],
            None,
        );
        let (_, restarted) = tracker.advance(sample(30, 30), &unknown_foreground, None);
        assert!(restarted);
        assert_eq!(tracker.last_played["game"], sample(30, 30).wall);
        assert!(tracker.pending.is_empty());
    }

    #[test]
    fn last_played_uses_latest_confirmed_time_when_running_or_stopped() {
        let mut tracker = Tracker::new();
        let running = [observation("game", true, Some(true))];
        tracker.advance(sample(0, 0), &running, None);
        assert_eq!(tracker.last_played["game"], sample(0, 0).wall);
        tracker.advance(sample(5, 5), &running, None);
        assert_eq!(tracker.last_played["game"], sample(5, 5).wall);
        tracker.advance(sample(8, 8), &running, None);
        assert_eq!(tracker.last_played["game"], sample(8, 8).wall);
        tracker.advance(
            sample(10, 10),
            &[observation("game", false, Some(false))],
            None,
        );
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
            None,
        );
        assert!(started);
        assert_eq!(times[0].session_seconds, 0);
        let (times, _) = tracker.advance(
            sample(5, 5),
            &[
                observation("one", true, Some(false)),
                observation("two", true, Some(true)),
            ],
            None,
        );
        assert_eq!(times[0].session_seconds, 5);
        assert_eq!(times[1].session_seconds, 5);
        let (times, _) = tracker.advance(
            sample(10, 10),
            &[
                observation("one", true, Some(true)),
                observation("two", true, None),
            ],
            None,
        );
        assert_eq!(times[0].session_seconds, 5);
        assert_eq!(times[1].session_seconds, 5);
        let (times, _) = tracker.advance(
            sample(15, 15),
            &[
                observation("one", true, Some(true)),
                observation("two", true, Some(true)),
            ],
            None,
        );
        assert_eq!(times[0].session_seconds, 10);
        assert_eq!(times[1].session_seconds, 5);
        let (_, ended) = tracker.advance(
            sample(20, 20),
            &[
                observation("one", false, Some(false)),
                observation("two", true, Some(true)),
            ],
            None,
        );
        assert!(ended);
        assert_eq!(tracker.sessions["one"].elapsed, Duration::from_secs(15));
        let (times, restarted) = tracker.advance(
            sample(25, 25),
            &[
                observation("one", true, Some(true)),
                observation("two", true, Some(true)),
            ],
            None,
        );
        assert!(restarted);
        assert_eq!(times[0].session_seconds, 0);
        assert_eq!(times[1].session_seconds, 15);
    }

    fn idle_config(
        timeout_seconds: u64,
        grace_seconds: u64,
        handling: IdleHandling,
        review_required: bool,
    ) -> IdleConfig {
        IdleConfig {
            timeout: Duration::from_secs(timeout_seconds),
            count_mouse_movement: false,
            policy: IdlePolicy {
                grace: Duration::from_secs(grace_seconds),
                handling,
                review_required,
            },
        }
    }

    fn activity(last_input_seconds: u64) -> Option<Activity> {
        activity_with(
            last_input_seconds,
            idle_config(10, 0, IdleHandling::Exclude, false),
        )
    }

    fn activity_with(last_input_seconds: u64, config: IdleConfig) -> Option<Activity> {
        Some(Activity {
            last_input: Duration::from_secs(last_input_seconds),
            config,
        })
    }

    fn pending_total(tracker: &Tracker) -> Duration {
        tracker
            .pending
            .values()
            .map(|pending| pending.duration)
            .sum()
    }

    fn flushed_periods(tracker: &mut Tracker) -> Vec<games::IdlePeriodWrite> {
        let mut written = Vec::new();
        tracker
            .flush_idle_periods(|periods, _| {
                written = periods
                    .iter()
                    .map(|period| games::IdlePeriodWrite {
                        period_id: period.period_id,
                        game_id: period.game_id.clone(),
                        last_input_at: period.last_input_at,
                        started_at: period.started_at,
                        ended_at: period.ended_at,
                        handling: period.handling,
                        review_required: period.review_required,
                        suggested_minutes: period.suggested_minutes,
                        closed: period.closed,
                        slot_milliseconds: period.slot_milliseconds.clone(),
                    })
                    .collect();
                Ok(games::IdlePeriodWriteResult {
                    period_ids: (1..=periods.len() as i64).map(Some).collect(),
                    dates: Vec::new(),
                })
            })
            .unwrap();
        written
    }

    #[test]
    fn time_since_the_last_input_is_shown_apart_and_counted_on_input() {
        let mut tracker = Tracker::new();
        let game = [observation("game", true, Some(true))];
        tracker.advance(sample(0, 0), &game, activity(0));
        tracker.advance(sample(5, 5), &game, activity(2));
        assert_eq!(pending_total(&tracker), Duration::from_secs(5));

        let (times, _) = tracker.advance(sample(9, 9), &game, activity(2));
        assert_eq!(times[0].total_seconds, 5);
        assert_eq!(times[0].session_seconds, 5);
        assert_eq!(times[0].unconfirmed_seconds, 4);
        assert_eq!(pending_total(&tracker), Duration::from_secs(5));

        let (times, _) = tracker.advance(sample(11, 11), &game, activity(10));
        assert_eq!(times[0].total_seconds, 11);
        assert_eq!(times[0].session_seconds, 11);
        assert_eq!(times[0].unconfirmed_seconds, 0);
        assert_eq!(tracker.last_played["game"], sample(11, 11).wall);
    }

    #[test]
    fn idle_time_is_recorded_and_left_out_until_input_closes_the_period() {
        let mut tracker = Tracker::new();
        let game = [observation("game", true, Some(true))];
        tracker.advance(sample(0, 0), &game, activity(0));
        tracker.advance(sample(5, 5), &game, activity(2));
        tracker.advance(sample(10, 10), &game, activity(2));
        let (times, save_now) = tracker.advance(sample(12, 12), &game, activity(2));
        assert!(save_now);
        assert_eq!(tracker.idle.unwrap().last_input, sample(2, 2).wall);
        assert_eq!(times[0].total_seconds, 5);
        assert_eq!(times[0].unconfirmed_seconds, 0);
        assert_eq!(times[0].idle_seconds, 7);
        assert!(tracker.tentative.is_empty());

        let (times, _) = tracker.advance(sample(20, 20), &game, activity(2));
        assert_eq!(times[0].total_seconds, 5);
        assert_eq!(times[0].idle_seconds, 15);
        let open = flushed_periods(&mut tracker);
        assert_eq!(open.len(), 1);
        assert!(!open[0].closed);
        assert!(flushed_periods(&mut tracker).is_empty());

        let (times, save_now) = tracker.advance(sample(25, 25), &game, activity(22));
        assert!(save_now);
        assert!(tracker.idle.is_none());
        assert_eq!(times[0].total_seconds, 10);
        assert_eq!(times[0].idle_seconds, 0);
        assert_eq!(tracker.last_played["game"], sample(25, 25).wall);
        let closed = flushed_periods(&mut tracker);
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].period_id, Some(1));
        assert!(closed[0].closed);
        assert_eq!(closed[0].handling, IdleHandling::Exclude);
        assert!(!closed[0].review_required);
        assert_eq!(closed[0].suggested_minutes, 0);
        assert_eq!(closed[0].last_input_at, sample(2, 2).wall);
        assert_eq!(closed[0].started_at, sample(5, 5).wall);
        assert_eq!(closed[0].ended_at, sample(20, 20).wall);
        assert_eq!(closed[0].slot_milliseconds.iter().sum::<u16>(), 15_000);
        assert!(tracker.idle_periods.is_empty());
    }

    #[test]
    fn idle_time_of_provisional_games_is_counted_or_left_out_without_a_period() {
        for (handling, counted) in [(IdleHandling::Exclude, 5), (IdleHandling::Include, 20)] {
            let mut tracker = Tracker::new();
            tracker.provisional.insert("game".to_owned());
            let game = [observation("game", true, Some(true))];
            let config = idle_config(10, 0, handling, true);
            tracker.advance(sample(0, 0), &game, activity_with(0, config));
            tracker.advance(sample(5, 5), &game, activity_with(2, config));
            tracker.advance(sample(12, 12), &game, activity_with(2, config));
            tracker.advance(sample(20, 20), &game, activity_with(2, config));
            assert!(tracker.idle_periods.is_empty());
            assert_eq!(pending_total(&tracker), Duration::from_secs(counted));
        }
    }

    #[test]
    fn grace_time_is_kept_by_the_minute_when_excluding() {
        let mut tracker = Tracker::new();
        let game = [observation("game", true, Some(true))];
        let config = idle_config(600, 300, IdleHandling::Exclude, false);
        tracker.advance(sample(0, 0), &game, activity_with(0, config));
        tracker.advance(sample(60, 60), &game, activity_with(30, config));
        tracker.advance(sample(400, 400), &game, activity_with(30, config));
        let (times, _) = tracker.advance(sample(700, 700), &game, activity_with(30, config));
        // Sample times are 20 seconds past a minute. The period starts after the last input, in
        // the minute from 40 seconds, and the minutes ending nearest 330 seconds, at 340, are kept.
        assert_eq!(tracker.idle_periods[0].started_at, sample(60, 60).wall);
        assert_eq!(tracker.idle_periods[0].suggested_minutes(), 5);
        assert_eq!(pending_total(&tracker), Duration::from_secs(60));
        assert_eq!(times[0].total_seconds, 340);
        assert_eq!(times[0].session_seconds, 340);
        assert_eq!(times[0].idle_seconds, 360);

        tracker.advance(sample(710, 710), &game, activity_with(705, config));
        let closed = flushed_periods(&mut tracker);
        assert_eq!(closed[0].suggested_minutes, 5);
        assert_eq!(tracker.sessions["game"].elapsed, Duration::from_secs(350));
    }

    #[test]
    fn grace_time_is_only_suggested_when_including() {
        let mut tracker = Tracker::new();
        let game = [observation("game", true, Some(true))];
        let config = idle_config(600, 300, IdleHandling::Include, true);
        tracker.advance(sample(0, 0), &game, activity_with(0, config));
        tracker.advance(sample(60, 60), &game, activity_with(30, config));
        let (times, _) = tracker.advance(sample(700, 700), &game, activity_with(30, config));
        assert_eq!(times[0].total_seconds, 700);
        assert_eq!(times[0].idle_seconds, 640);
        assert_eq!(tracker.idle_periods[0].suggested_minutes(), 5);
    }

    #[test]
    fn idle_time_awaiting_confirmation_is_shown_as_playtime() {
        let mut tracker = Tracker::new();
        let game = [observation("game", true, Some(true))];
        let config = idle_config(10, 0, IdleHandling::Include, true);
        tracker.advance(sample(0, 0), &game, activity_with(0, config));
        tracker.advance(sample(5, 5), &game, activity_with(0, config));
        let (times, _) = tracker.advance(sample(12, 12), &game, activity_with(0, config));
        assert_eq!(times[0].total_seconds, 12);
        assert_eq!(times[0].session_seconds, 12);
        assert_eq!(times[0].idle_seconds, 12);
        assert_eq!(pending_total(&tracker), Duration::ZERO);

        let (times, _) = tracker.advance(sample(13, 13), &game, activity_with(13, config));
        assert_eq!(times[0].total_seconds, 13);
        assert_eq!(times[0].session_seconds, 13);
        assert_eq!(times[0].idle_seconds, 0);
        let closed = flushed_periods(&mut tracker);
        assert_eq!(closed[0].handling, IdleHandling::Include);
        assert!(closed[0].review_required);
        assert!(closed[0].closed);
    }

    #[test]
    fn a_game_stopping_closes_its_period_without_input() {
        let mut tracker = Tracker::new();
        let both = [
            observation("one", true, Some(true)),
            observation("two", true, Some(true)),
        ];
        tracker.advance(sample(0, 0), &both, activity(0));
        tracker.advance(sample(12, 12), &both, activity(0));
        tracker.advance(
            sample(15, 15),
            &[
                observation("one", false, Some(false)),
                observation("two", true, Some(true)),
            ],
            activity(0),
        );
        let closed: Vec<_> = tracker
            .idle_periods
            .iter()
            .map(|period| (period.game_id.as_str(), period.closed))
            .collect();
        assert_eq!(closed, [("one", true), ("two", false)]);
        assert!(tracker.idle.is_some());
    }

    #[test]
    fn input_during_a_failed_sample_still_confirms_tentative_time() {
        let mut tracker = Tracker::new();
        let game = [observation("game", true, Some(true))];
        tracker.advance(sample(0, 0), &game, activity(0));
        tracker.advance(sample(5, 5), &game, activity(0));
        tracker.last_clock = None;
        tracker.advance(sample(10, 10), &game, activity(7));
        assert!(tracker.tentative.is_empty());
        assert_eq!(pending_total(&tracker), Duration::from_secs(5));
    }

    #[test]
    fn turning_idle_detection_off_confirms_tentative_time_and_ends_periods() {
        let mut tracker = Tracker::new();
        let game = [observation("game", true, Some(true))];
        tracker.advance(sample(0, 0), &game, activity(0));
        tracker.advance(sample(5, 5), &game, activity(0));
        assert_eq!(pending_total(&tracker), Duration::ZERO);
        let (times, _) = tracker.advance(sample(8, 8), &game, None);
        assert_eq!(times[0].session_seconds, 8);
        assert_eq!(pending_total(&tracker), Duration::from_secs(8));

        tracker.advance(sample(9, 9), &game, activity(9));
        tracker.advance(sample(20, 20), &game, activity(9));
        assert!(tracker.idle.is_some());
        tracker.advance(sample(21, 21), &game, None);
        assert!(tracker.idle.is_none());
        assert!(tracker.idle_periods.iter().all(|period| period.closed));
    }

    #[test]
    fn finishing_counts_waiting_time_and_closes_periods() {
        let mut tracker = Tracker::new();
        let game = [observation("game", true, Some(true))];
        tracker.advance(sample(0, 0), &game, activity(0));
        tracker.advance(sample(5, 5), &game, activity(0));
        tracker.finish();
        assert_eq!(pending_total(&tracker), Duration::from_secs(5));

        tracker.advance(sample(20, 20), &game, activity(5));
        assert!(tracker.idle.is_some());
        tracker.finish();
        assert!(tracker.idle.is_none());
        assert!(tracker.idle_periods.iter().all(|period| period.closed));
    }

    #[test]
    fn tentative_time_from_a_previous_run_is_not_added_to_the_new_session() {
        let mut tracker = Tracker::new();
        tracker.advance(
            sample(0, 0),
            &[observation("game", true, Some(true))],
            activity(0),
        );
        tracker.advance(
            sample(5, 5),
            &[observation("game", false, Some(false))],
            activity(0),
        );
        tracker.advance(
            sample(8, 8),
            &[observation("game", true, Some(true))],
            activity(0),
        );
        let (times, _) = tracker.advance(
            sample(9, 9),
            &[observation("game", true, Some(true))],
            activity(9),
        );
        assert_eq!(times[0].session_seconds, 1);
        assert_eq!(pending_total(&tracker), Duration::from_secs(6));
    }

    #[test]
    fn idle_periods_record_time_by_minute_from_the_minute_they_start_in() {
        let start = Utc.with_ymd_and_hms(2026, 1, 2, 12, 0, 50).unwrap();
        let idle = IdleState {
            last_input: start,
            policy: idle_config(10, 0, IdleHandling::Exclude, false).policy,
        };
        let mut period = IdlePeriodRecord::new("game", idle, start);
        period.record(start, Duration::from_secs(20));
        period.record(
            start + chrono::Duration::seconds(130),
            Duration::from_secs(5),
        );
        assert_eq!(period.write().slot_milliseconds, [10_000, 10_000, 0, 5_000]);
        assert_eq!(period.ended_at, start + chrono::Duration::seconds(135));
    }

    #[test]
    fn stored_periods_left_open_are_closed_on_the_first_save() {
        let mut tracker = Tracker::new();
        let mut calls = Vec::new();
        tracker
            .flush_idle_periods(|periods, close_orphans| {
                calls.push((periods.len(), close_orphans));
                Ok(games::IdlePeriodWriteResult::default())
            })
            .unwrap();
        assert_eq!(calls, [(0, true)]);
        assert!(
            tracker
                .flush_idle_periods(|_, _| panic!("nothing to save"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn idle_settings_default_to_off_and_reject_zero() {
        let settings: PlaytimeSettings = serde_json::from_str(
            r#"{"activeOnly":false,"displayDays":false,"displayFormat":"colon"}"#,
        )
        .unwrap();
        assert!(!settings.idle_detection);
        assert_eq!(settings.idle_timeout_minutes, None);
        assert_eq!(settings.idle_grace_minutes, 0);
        assert_eq!(settings.idle_handling, IdleHandling::Exclude);
        assert!(!settings.idle_review_required);
        assert!(!settings.idle_count_mouse_movement);
        assert!(IdleConfig::from_settings(&settings).is_none());
        let settings: PlaytimeSettings = serde_json::from_str(
            r#"{"activeOnly":false,"displayDays":false,"displayFormat":"colon","idleDetection":true,"idleTimeoutMinutes":20,"idleGraceMinutes":60,"idleHandling":"include","idleReviewRequired":true,"idleCountMouseMovement":true}"#,
        )
        .unwrap();
        let config = IdleConfig::from_settings(&settings).unwrap();
        assert_eq!(config.timeout, Duration::from_secs(1200));
        assert!(config.count_mouse_movement);
        assert_eq!(
            config.policy,
            IdlePolicy {
                grace: Duration::from_secs(1200),
                handling: IdleHandling::Include,
                review_required: true,
            }
        );
        // Turning detection off keeps the chosen time for when it is turned on again.
        let off: PlaytimeSettings = serde_json::from_str(
            r#"{"activeOnly":false,"displayDays":false,"displayFormat":"colon","idleDetection":false,"idleTimeoutMinutes":20}"#,
        )
        .unwrap();
        assert!(IdleConfig::from_settings(&off).is_none());
        let unset: PlaytimeSettings = serde_json::from_str(
            r#"{"activeOnly":false,"displayDays":false,"displayFormat":"colon","idleDetection":true}"#,
        )
        .unwrap();
        assert_eq!(
            IdleConfig::from_settings(&unset).unwrap().timeout,
            Duration::from_secs(u64::from(DEFAULT_IDLE_TIMEOUT_MINUTES) * 60)
        );
        assert!(
            serde_json::from_str::<PlaytimeSettings>(
                r#"{"activeOnly":false,"displayDays":false,"displayFormat":"colon","idleTimeoutMinutes":0}"#
            )
            .is_err()
        );
    }

    #[test]
    fn sleep_gap_is_excluded_and_counting_resumes_afterward() {
        let mut tracker = Tracker::new();
        let game = [observation("game", true, Some(true))];
        tracker.advance(sample(0, 0), &game, None);
        tracker.advance(sample(3605, 5), &game, None);
        assert_eq!(tracker.sessions["game"].elapsed, Duration::ZERO);
        tracker.advance(sample(3610, 10), &game, None);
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
        tracker.advance(clock(0), &[observation("game", true, Some(true))], None);
        tracker.advance(clock(5), &[observation("game", true, Some(false))], None);
        tracker.advance(clock(10), &[observation("game", true, None)], None);
        tracker.advance(clock(15), &[observation("game", true, Some(true))], None);
        tracker.advance(clock(20), &[observation("game", true, Some(true))], None);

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
        let mut pending = PendingPlaytime {
            duration: Duration::from_millis(2500),
            ..Default::default()
        };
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
        let mut pending = PendingPlaytime {
            duration: Duration::from_millis(500),
            ..Default::default()
        };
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
