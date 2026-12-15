use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tauri::{Emitter, Manager};
use windows::Win32::Media::Audio::{
    AUDCLNT_E_DEVICE_INVALIDATED, AudioSessionStateExpired, DEVICE_STATE_ACTIVE,
    IAudioSessionControl2, IAudioSessionEnumerator, IAudioSessionEvents, IAudioSessionEvents_Impl,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::core::{BOOL, GUID, Interface, PWSTR, implement};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

use crate::audio_notices::AudioNotices;
use crate::games::audio_restore_storage::{AudioRestoreJournal, AudioRestoreRecord};
use crate::games::{self, BackgroundMuteGame, ExecutableIndex, LaunchedProcesses};
use crate::remote_process::{RemoteSupervisor, StreamedGame};
use crate::running_games::{RunningGamesMonitor, RunningGamesState};
use crate::settings::{RemoteAudioSettings, SettingsState};
use crate::windows::{
    ExecutablePathError, enumerate_windows, executable_path, foreground_process_id,
    process_creation_time, processes,
};

mod change_watch;
mod game_audio;
mod isolation;
mod output_policy;
mod sandbox_volume;
mod stream_mute;
mod stream_volume;

pub(crate) use game_audio::{GameAudio, GameAudioChange};
pub(crate) use isolation::IsolationError;
pub(crate) use output_policy::OutputDevice;
pub(crate) use stream_volume::{StreamVolume, VolumeChange};

const STREAM_VOLUME_TIMEOUT: Duration = Duration::from_secs(5);
/// The step of a fade, and of keeping a remote stream's dedicated output muted.
const POLL_INTERVAL: Duration = Duration::from_millis(40);
/// The shortest time between two listings of the audio sessions and windows.
const SESSION_REFRESH_INTERVAL: Duration = Duration::from_millis(250);
/// How often the audio sessions and windows are listed without a change being reported, in case a
/// change was missed; it also picks up volume changes of sessions that are not watched. Changes of
/// the running games, and of the processes they started, are reported by the running games monitor.
const SESSION_FALLBACK_INTERVAL: Duration = Duration::from_secs(10);
/// The step while nothing fades; a change of the foreground window wakes the monitor at once.
const IDLE_POLL_INTERVAL: Duration = SESSION_REFRESH_INTERVAL;
const CONFIG_REFRESH_INTERVAL: Duration = Duration::from_secs(1);
/// How often the games' settings are read again without a change being reported, in case a change
/// was missed; reported changes are read at the next configuration refresh.
const GAMES_RELOAD_INTERVAL: Duration = Duration::from_secs(60);
const CLEANUP_RETRY_INTERVAL: Duration = Duration::from_secs(1);
const FADE_DURATION: Duration = Duration::from_secs(1);
const VOLUME_EPSILON: f32 = 0.0001;
/// Sent when background muting of a session starts, finishes, or is undone, so the home screen can
/// show the new volume without reading it often.
const BACKGROUND_AUDIO_CHANGED_EVENT: &str = "background-audio-changed";
const PRIMULA_AUDIO_EVENT_CONTEXT: GUID = GUID::from_u128(0x9b86a95c_0c8e_4d75_9371_21f2674e80d2);

enum AudioCommand {
    PrepareShutdown(mpsc::Sender<Result<(), String>>),
    /// The foreground window changed, so background muting is updated without waiting for the step.
    ForegroundChanged,
    /// Games or their background muting or Sandboxie settings changed, so they are read again.
    GamesChanged,
    Resume,
    Finish,
    AcknowledgeReview {
        identifier: String,
        executable_path: String,
        reply: mpsc::Sender<Result<(), String>>,
    },
    StreamVolume {
        process_id: u32,
        change: VolumeChange,
        reply: mpsc::Sender<Result<Option<StreamVolume>, String>>,
    },
    OutputDevices(mpsc::Sender<Result<Vec<OutputDevice>, String>>),
    GameAudio {
        process_ids: Vec<u32>,
        processes: Vec<processes::ProcessInfo>,
        change: GameAudioChange,
        reply: mpsc::Sender<Result<GameAudio, String>>,
    },
    ReadGamesAudio {
        games: Vec<Vec<u32>>,
        processes: Vec<processes::ProcessInfo>,
        reply: mpsc::Sender<Vec<Result<GameAudio, String>>>,
    },
    StreamIsolation {
        process_id: u32,
        enabled: Option<bool>,
        reply: mpsc::Sender<StreamIsolationState>,
    },
}

pub(crate) struct AudioMonitor {
    sender: mpsc::Sender<AudioCommand>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl AudioMonitor {
    fn start(app: tauri::AppHandle) -> std::io::Result<(Self, mpsc::Receiver<Result<(), String>>)> {
        let (sender, receiver) = mpsc::channel();
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("background-audio-monitor".to_owned())
            .spawn(move || run_worker(app, receiver, ready_sender))?;
        Ok((
            Self {
                sender,
                thread: Mutex::new(Some(thread)),
            },
            ready_receiver,
        ))
    }
}

pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let (monitor, ready) = AudioMonitor::start(app.handle().clone())?;
    match ready.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(())) => {}
        Ok(Err(error)) => eprintln!("Background audio monitoring is unavailable: {error}"),
        Err(error) => eprintln!("Timed out while starting background audio monitoring: {error}"),
    }
    // Lets the monitor step slowly while nothing fades, yet follow focus changes immediately.
    if let Some(foreground) = app.try_state::<crate::foreground::ForegroundMonitor>() {
        let sender = monitor.sender.clone();
        foreground.set_change_listener(move || {
            // Fails only after the monitor stopped, when there is nothing to update.
            let _ = sender.send(AudioCommand::ForegroundChanged);
        });
    }
    if let Some(foreground) = app.try_state::<crate::foreground::ForegroundMonitor>() {
        foreground.set_window_listener(change_watch::windows_changed);
    }
    app.manage(monitor);
    Ok(())
}

pub(crate) fn prepare_shutdown(app: &tauri::AppHandle) -> Result<(), String> {
    let monitor = app.state::<AudioMonitor>();
    let (reply, result) = mpsc::channel();
    monitor
        .sender
        .send(AudioCommand::PrepareShutdown(reply))
        .map_err(|error| error.to_string())?;
    result.recv().map_err(|error| error.to_string())?
}

pub(crate) fn resume(app: &tauri::AppHandle) -> Result<(), String> {
    app.state::<AudioMonitor>()
        .sender
        .send(AudioCommand::Resume)
        .map_err(|error| error.to_string())
}

pub(crate) fn finish(app: &tauri::AppHandle) -> Result<(), String> {
    let monitor = app.state::<AudioMonitor>();
    let send_result = monitor.sender.send(AudioCommand::Finish);
    if let Some(thread) = monitor
        .thread
        .lock()
        .map_err(|error| error.to_string())?
        .take()
    {
        thread
            .join()
            .map_err(|error| format!("Background audio monitor panicked: {error:?}"))?;
    }
    send_result.map_err(|error| error.to_string())
}

/// Reads or changes the volume of a streamed game's process tree on the audio worker,
/// so the write never races background muting.
pub(crate) fn stream_volume(
    app: &tauri::AppHandle,
    process_id: u32,
    change: VolumeChange,
) -> Result<Option<StreamVolume>, String> {
    let (reply, result) = mpsc::channel();
    app.state::<AudioMonitor>()
        .sender
        .send(AudioCommand::StreamVolume {
            process_id,
            change,
            reply,
        })
        .map_err(|error| error.to_string())?;
    result
        .recv_timeout(STREAM_VOLUME_TIMEOUT)
        .map_err(|error| error.to_string())?
}

/// Reads or changes, for the current stream only, whether the streamed game is kept off the PC.
pub(crate) fn stream_isolation(
    app: &tauri::AppHandle,
    process_id: u32,
    enabled: Option<bool>,
) -> Result<StreamIsolationState, String> {
    let (reply, result) = mpsc::channel();
    app.state::<AudioMonitor>()
        .sender
        .send(AudioCommand::StreamIsolation {
            process_id,
            enabled,
            reply,
        })
        .map_err(|error| error.to_string())?;
    result
        .recv_timeout(STREAM_VOLUME_TIMEOUT)
        .map_err(|error| error.to_string())
}

/// Reports that games were registered or deleted, or that their background muting or Sandboxie
/// settings changed, so background muting reads them again instead of reading them every second.
/// Lists the audio sessions and windows again at the next step, since which game a session or
/// window belongs to depends on the running games and the processes they started.
pub(crate) fn running_games_changed() {
    change_watch::sessions_changed();
    change_watch::windows_changed();
}

pub(crate) fn games_changed(app: &tauri::AppHandle) {
    let Some(monitor) = app.try_state::<AudioMonitor>() else {
        return;
    };
    if let Err(error) = monitor.sender.send(AudioCommand::GamesChanged) {
        eprintln!("Failed to report game changes to background muting: {error}");
    }
}

/// Reads or changes the volume, mute, and output routing of a running game's processes.
/// `processes` is a snapshot of the running processes, used to find the processes' descendants.
pub(crate) fn game_audio(
    app: &tauri::AppHandle,
    process_ids: Vec<u32>,
    processes: Vec<processes::ProcessInfo>,
    change: GameAudioChange,
) -> Result<GameAudio, String> {
    let (reply, result) = mpsc::channel();
    app.state::<AudioMonitor>()
        .sender
        .send(AudioCommand::GameAudio {
            process_ids,
            processes,
            change,
            reply,
        })
        .map_err(|error| error.to_string())?;
    result
        .recv_timeout(STREAM_VOLUME_TIMEOUT)
        .map_err(|error| error.to_string())?
}

/// Reads the audio of several running games, each given by its processes, in one request.
pub(crate) fn read_games_audio(
    app: &tauri::AppHandle,
    games: Vec<Vec<u32>>,
    processes: Vec<processes::ProcessInfo>,
) -> Result<Vec<Result<GameAudio, String>>, String> {
    let (reply, result) = mpsc::channel();
    app.state::<AudioMonitor>()
        .sender
        .send(AudioCommand::ReadGamesAudio {
            games,
            processes,
            reply,
        })
        .map_err(|error| error.to_string())?;
    result
        .recv_timeout(STREAM_VOLUME_TIMEOUT)
        .map_err(|error| error.to_string())
}

/// Lists active output devices for choosing the streamed game's dedicated output.
#[tauri::command]
pub(crate) async fn list_output_devices(
    app: tauri::AppHandle,
) -> Result<Vec<OutputDevice>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (reply, result) = mpsc::channel();
        app.state::<AudioMonitor>()
            .sender
            .send(AudioCommand::OutputDevices(reply))
            .map_err(|error| error.to_string())?;
        result
            .recv_timeout(STREAM_VOLUME_TIMEOUT)
            .map_err(|error| error.to_string())?
    })
    .await
    .map_err(|error| error.to_string())?
}

pub(crate) fn acknowledge_review(
    app: &tauri::AppHandle,
    identifier: String,
    executable_path: String,
) -> Result<(), String> {
    let (reply, result) = mpsc::channel();
    app.state::<AudioMonitor>()
        .sender
        .send(AudioCommand::AcknowledgeReview {
            identifier,
            executable_path,
            reply,
        })
        .map_err(|error| error.to_string())?;
    result.recv().map_err(|error| error.to_string())?
}

struct ComApartment;

impl ComApartment {
    fn initialize() -> windows::core::Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn run_worker(
    app: tauri::AppHandle,
    receiver: mpsc::Receiver<AudioCommand>,
    ready: mpsc::SyncSender<Result<(), String>>,
) {
    let _apartment = match ComApartment::initialize() {
        Ok(apartment) => apartment,
        Err(error) => {
            if let Err(send_error) = ready.send(Err(error.to_string())) {
                eprintln!("Failed to report audio monitor startup failure: {send_error}");
            }
            return;
        }
    };
    let mut isolation = StreamIsolation::new(app.clone());
    let mut game_audio = game_audio::GameAudioControl::default();
    let mut stream_mute = stream_mute::StreamMuteGuard::default();
    let stream = || streamed_game(&app).as_ref().map(mute_stream);
    let mut engine = AudioEngine::new(app.clone());
    engine.recover();
    if let Err(error) = ready.send(Ok(())) {
        eprintln!("Failed to report audio monitor readiness: {error}");
    }

    let mut shutdown_prepared = false;
    let mut next_step = Instant::now();
    loop {
        // Nothing steps while shutdown is prepared, so the wait must not depend on the next step.
        let wait = if shutdown_prepared {
            POLL_INTERVAL
        } else {
            next_step.saturating_duration_since(Instant::now())
        };
        let command = receiver.recv_timeout(wait);
        // Read after waiting, so an unmute the user makes meanwhile is not taken for one made by this step.
        let device = isolation.isolation.watch_device(&mut isolation.errors);
        match command {
            Ok(AudioCommand::PrepareShutdown(reply)) => {
                isolation.stop(&mut engine);
                let result = engine.restore_all();
                shutdown_prepared = result.is_ok();
                engine.report_notices();
                if let Err(error) = reply.send(result) {
                    eprintln!("Failed to report audio restoration result: {error}");
                }
            }
            Ok(AudioCommand::Resume) => shutdown_prepared = false,
            Ok(AudioCommand::ForegroundChanged) => next_step = Instant::now(),
            Ok(AudioCommand::GamesChanged) => {
                engine.games_stale = true;
                engine.next_config_refresh = Instant::now();
                next_step = Instant::now();
            }
            Ok(AudioCommand::Finish) => {
                isolation.stop(&mut engine);
                break;
            }
            Ok(AudioCommand::AcknowledgeReview {
                identifier,
                executable_path,
                reply,
            }) => {
                let result = engine.acknowledge_review(&identifier, &executable_path);
                if let Err(error) = reply.send(result) {
                    eprintln!("Failed to report audio review result: {error}");
                }
            }
            Ok(AudioCommand::StreamVolume {
                process_id,
                change,
                reply,
            }) => {
                let result = stream_volume::control(process_id, change);
                if result.is_ok()
                    && let Some(muted) = change.muted
                {
                    stream_mute.changed(stream(), &[process_id], muted, &mut isolation.errors);
                }
                if let Err(error) = reply.send(result) {
                    eprintln!("Failed to report stream volume result: {error:?}");
                }
            }
            Ok(AudioCommand::StreamIsolation {
                process_id,
                enabled,
                reply,
            }) => {
                let state = isolation.control(process_id, enabled, !shutdown_prepared, &mut engine);
                if let Err(error) = reply.send(state) {
                    eprintln!("Failed to report stream isolation state: {error:?}");
                }
            }
            Ok(AudioCommand::GameAudio {
                process_ids,
                processes,
                change,
                reply,
            }) => {
                let result = game_audio.control(
                    &process_ids,
                    &processes,
                    change,
                    isolation.isolation.active_process(),
                    &mut |process_id| engine.release_process(process_id),
                    &mut isolation.errors,
                );
                if result.is_ok()
                    && let GameAudioChange::Volume(VolumeChange {
                        muted: Some(muted), ..
                    }) = change
                {
                    stream_mute.changed(stream(), &process_ids, muted, &mut isolation.errors);
                }
                if let Err(error) = reply.send(result) {
                    eprintln!("Failed to report game audio result: {error:?}");
                }
            }
            Ok(AudioCommand::ReadGamesAudio {
                games,
                processes,
                reply,
            }) => {
                let result = game_audio.read_many(
                    &games,
                    &processes,
                    isolation.isolation.active_process(),
                    &mut isolation.errors,
                );
                if let Err(error) = reply.send(result) {
                    eprintln!("Failed to report game audio result: {error:?}");
                }
            }
            Ok(AudioCommand::OutputDevices(reply)) => {
                if let Err(error) = reply.send(output_policy::output_devices()) {
                    eprintln!("Failed to report output devices: {error:?}");
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                isolation.stop(&mut engine);
                if let Err(error) = engine.restore_all() {
                    eprintln!("Failed to restore audio after monitor disconnect: {error}");
                }
                engine.report_notices();
                break;
            }
        }
        if !shutdown_prepared && Instant::now() >= next_step {
            // Read once, so a stream starting during the step cannot end the game's background
            // mute before its audio is isolated.
            let streamed = streamed_game(&app);
            if streamed.is_none()
                && let Some(game) = app
                    .try_state::<RemoteSupervisor>()
                    .and_then(|supervisor| supervisor.take_idle_ended_game())
                && isolation.isolation.active_process() == Some(game.process_id)
            {
                engine.keep_unattended_quiet(game.game_id);
            }
            isolation.tick(&mut engine, streamed.as_ref());
            engine.tick(streamed.as_ref());
            stream_mute.tick(
                streamed.as_ref().map(mute_stream),
                Instant::now(),
                &|process_id| engine.controls_process(process_id),
                &mut isolation.errors,
            );
            let interval = if engine.fading() || isolation.isolation.active_process().is_some() {
                POLL_INTERVAL
            } else {
                IDLE_POLL_INTERVAL
            };
            next_step = Instant::now() + interval;
        }
        isolation
            .isolation
            .keep_device_muted(device, &mut isolation.errors);
    }
}

/// The game being streamed to the remote client, if any.
fn streamed_game(app: &tauri::AppHandle) -> Option<StreamedGame> {
    app.try_state::<RemoteSupervisor>()
        .and_then(|supervisor| supervisor.streaming_game())
}

fn mute_stream(game: &StreamedGame) -> stream_mute::Stream {
    stream_mute::Stream {
        game: game.process_id,
        remote: game.remote_process_id,
    }
}

/// Applies the remote audio isolation setting to the game being streamed.
struct StreamIsolation {
    app: tauri::AppHandle,
    isolation: isolation::OutputIsolation<isolation::SystemBackend>,
    settings: RemoteAudioSettings,
    /// The remote client's choice for the current stream's game process, overriding the setting.
    override_enabled: Option<(u32, bool)>,
    next_config_refresh: Instant,
    errors: ErrorLog,
}

/// Whether the streamed game is kept off the PC, as shown on the remote client.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StreamIsolationState {
    pub(crate) enabled: bool,
    pub(crate) device_configured: bool,
    pub(crate) active: bool,
    pub(crate) error: Option<IsolationError>,
}

impl StreamIsolation {
    fn new(app: tauri::AppHandle) -> Self {
        let mut errors = ErrorLog::default();
        let path = app
            .path()
            .app_data_dir()
            .map(|directory| directory.join("audio-isolation.json"))
            .map_err(|error| errors.log("locate-audio-isolation-journal", error))
            .ok();
        let isolation = isolation::OutputIsolation::load(
            isolation::SystemBackend::default(),
            path,
            &mut errors,
        );
        Self {
            app,
            isolation,
            settings: RemoteAudioSettings::default(),
            override_enabled: None,
            next_config_refresh: Instant::now(),
            errors,
        }
    }

    fn enabled(&self, process_id: u32) -> bool {
        match self.override_enabled {
            Some((overridden, enabled)) if overridden == process_id => enabled,
            _ => self.settings.isolate,
        }
    }

    /// `engine` restores a process's session volume before its output changes. `streamed` is read
    /// once per step by the caller, so isolation and background muting agree on the streamed game.
    fn tick(&mut self, engine: &mut AudioEngine, streamed: Option<&StreamedGame>) {
        let now = Instant::now();
        if now >= self.next_config_refresh {
            self.next_config_refresh = now + CONFIG_REFRESH_INTERVAL;
            match self.app.state::<SettingsState>().get() {
                Ok(settings) => self.settings = settings.remote_audio,
                Err(error) => self.errors.log("read-remote-audio-settings", error),
            }
        }
        if change_watch::take_sessions_created() {
            self.isolation.sessions_created();
        }
        let process_id = streamed.map(|game| game.process_id);
        // The remote client's choice lasts only for the stream it was made in.
        if self
            .override_enabled
            .is_some_and(|(overridden, _)| Some(overridden) != process_id)
        {
            self.override_enabled = None;
        }
        let target = process_id
            .filter(|&process_id| self.enabled(process_id))
            .zip(self.settings.device_id.clone())
            .map(|(process_id, endpoint_id)| isolation::Target {
                process_id,
                endpoint_id,
            });
        self.isolation.update(
            target,
            now,
            &mut |process_id| engine.release_process(process_id),
            &mut self.errors,
        );
    }

    /// Applies the remote client's choice for the streamed game of `process_id` and reports the result.
    fn control(
        &mut self,
        process_id: u32,
        enabled: Option<bool>,
        apply: bool,
        engine: &mut AudioEngine,
    ) -> StreamIsolationState {
        if let Some(enabled) = enabled {
            self.override_enabled = Some((process_id, enabled));
            // Shutdown already restored everything; the choice applies if the app resumes.
            if apply {
                self.tick(engine, streamed_game(&self.app).as_ref());
            }
        }
        let enabled = self.enabled(process_id);
        let device_configured = self.settings.device_id.is_some();
        let (active, error) = match self.isolation.status(process_id) {
            _ if !enabled => (false, None),
            _ if !device_configured => (false, Some(IsolationError::NoDevice)),
            isolation::IsolationStatus::Active => (true, None),
            isolation::IsolationStatus::Failed(error) => (false, Some(error)),
            // Not started yet, such as before the stream registered the game.
            isolation::IsolationStatus::Inactive => (false, None),
        };
        StreamIsolationState {
            enabled,
            device_configured,
            active,
            error,
        }
    }

    fn stop(&mut self, engine: &mut AudioEngine) {
        self.isolation.stop(
            &mut |process_id| engine.release_process(process_id),
            &mut self.errors,
        );
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct SessionKey {
    endpoint_id: String,
    identifier: String,
    executable_path: String,
    process_id: u32,
}

#[derive(Clone, Copy, Debug)]
struct AudioState {
    volume: f32,
    muted: bool,
}

impl AudioState {
    fn matches(self, other: Self) -> bool {
        (self.volume - other.volume).abs() <= VOLUME_EPSILON && self.muted == other.muted
    }
}

#[derive(Clone, Copy)]
struct Baseline {
    volume: f32,
    muted: bool,
}

#[derive(Clone, Copy)]
enum Phase {
    Unmanaged,
    FadingOut { started: Instant, from: f32 },
    Muted,
    FadingIn { started: Instant, from: f32 },
    ExternallyModified,
}

#[implement(IAudioSessionEvents)]
struct SessionEvents {
    external_change: Arc<AtomicBool>,
    disconnected: Arc<AtomicBool>,
    writing: Arc<AtomicBool>,
    collision: Arc<AtomicBool>,
}

impl IAudioSessionEvents_Impl for SessionEvents_Impl {
    fn OnDisplayNameChanged(
        &self,
        _newdisplayname: &windows::core::PCWSTR,
        _eventcontext: *const GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnIconPathChanged(
        &self,
        _newiconpath: &windows::core::PCWSTR,
        _eventcontext: *const GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnSimpleVolumeChanged(
        &self,
        _newvolume: f32,
        _newmute: BOOL,
        eventcontext: *const GUID,
    ) -> windows::core::Result<()> {
        let is_primula =
            !eventcontext.is_null() && unsafe { *eventcontext == PRIMULA_AUDIO_EVENT_CONTEXT };
        if !is_primula {
            // Also lets the volume the user chose for a sandboxed game be recorded promptly.
            change_watch::sessions_changed();
            self.external_change.store(true, Ordering::Release);
            if self.writing.load(Ordering::Acquire) {
                self.collision.store(true, Ordering::Release);
            }
        }
        Ok(())
    }

    fn OnChannelVolumeChanged(
        &self,
        _channelcount: u32,
        _newchannelvolumearray: *const f32,
        _changedchannel: u32,
        _eventcontext: *const GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnGroupingParamChanged(
        &self,
        _newgroupingparam: *const GUID,
        _eventcontext: *const GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnStateChanged(
        &self,
        newstate: windows::Win32::Media::Audio::AudioSessionState,
    ) -> windows::core::Result<()> {
        if newstate == AudioSessionStateExpired {
            change_watch::sessions_changed();
        }
        Ok(())
    }

    fn OnSessionDisconnected(
        &self,
        _disconnectreason: windows::Win32::Media::Audio::AudioSessionDisconnectReason,
    ) -> windows::core::Result<()> {
        self.disconnected.store(true, Ordering::Release);
        change_watch::sessions_changed();
        Ok(())
    }
}

struct ManagedSession {
    key: SessionKey,
    game_id: Option<String>,
    control: IAudioSessionControl2,
    volume: ISimpleAudioVolume,
    events: IAudioSessionEvents,
    external_change: Arc<AtomicBool>,
    disconnected: Arc<AtomicBool>,
    writing: Arc<AtomicBool>,
    collision: Arc<AtomicBool>,
    baseline: Option<Baseline>,
    resumed_from_journal: bool,
    cleanup_pending: bool,
    cleanup_notice: bool,
    restore_failed: bool,
    restore_notice: bool,
    information_paused: bool,
    phase: Phase,
    last_state: AudioState,
    pending_state: Option<AudioState>,
}

struct SessionUpdateContext<'a> {
    now: Instant,
    config: Option<&'a BackgroundMuteGame>,
    focused_game: Option<&'a str>,
    foreground_known: bool,
    game_window_present: bool,
    unfocused_since: Option<Instant>,
    /// Mutes at once without the delay or a fade, as the game's stream ended in the background.
    mute_now: bool,
}

struct AudioWriteGuard(Arc<AtomicBool>);

impl AudioWriteGuard {
    fn new(writing: Arc<AtomicBool>) -> Self {
        writing.store(true, Ordering::Release);
        Self(writing)
    }
}

impl Drop for AudioWriteGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl ManagedSession {
    fn new(
        snapshot: SessionSnapshot,
        game_id: Option<String>,
        recovery: Option<&AudioRestoreRecord>,
    ) -> windows::core::Result<Self> {
        let external_change = Arc::new(AtomicBool::new(false));
        let disconnected = Arc::new(AtomicBool::new(false));
        let writing = Arc::new(AtomicBool::new(false));
        let collision = Arc::new(AtomicBool::new(false));
        let events: IAudioSessionEvents = SessionEvents {
            external_change: Arc::clone(&external_change),
            disconnected: Arc::clone(&disconnected),
            writing: Arc::clone(&writing),
            collision: Arc::clone(&collision),
        }
        .into();
        unsafe {
            snapshot.control.RegisterAudioSessionNotification(&events)?;
        }

        let mut session = Self {
            key: snapshot.key,
            game_id,
            control: snapshot.control,
            volume: snapshot.volume,
            events,
            external_change,
            disconnected,
            writing,
            collision,
            baseline: None,
            resumed_from_journal: recovery.is_some(),
            cleanup_pending: false,
            cleanup_notice: false,
            restore_failed: false,
            restore_notice: false,
            information_paused: false,
            phase: Phase::Unmanaged,
            last_state: snapshot.state,
            pending_state: None,
        };
        if let Some(record) = recovery {
            session.baseline = Some(Baseline {
                volume: record.original_volume,
                muted: record.original_muted,
            });
            session.last_state = snapshot.state;
            session.phase = if snapshot.state.muted {
                Phase::Muted
            } else {
                Phase::FadingOut {
                    started: Instant::now(),
                    from: snapshot.state.volume,
                }
            };
        }
        Ok(session)
    }

    fn controlled(&self) -> bool {
        self.baseline.is_some() && !matches!(self.phase, Phase::ExternallyModified)
    }

    fn read_state(&self) -> windows::core::Result<AudioState> {
        self.mark_invalidated((|| unsafe {
            Ok(AudioState {
                volume: self.volume.GetMasterVolume()?,
                muted: self.volume.GetMute()?.0 != 0,
            })
        })())
    }

    fn mark_invalidated<T>(&self, result: windows::core::Result<T>) -> windows::core::Result<T> {
        if result
            .as_ref()
            .is_err_and(|error| error.code() == AUDCLNT_E_DEVICE_INVALIDATED)
        {
            self.disconnected.store(true, Ordering::Release);
        }
        result
    }

    fn expected_state_matches(&self, current: AudioState) -> bool {
        state_matches_any(current, self.last_state, self.pending_state)
    }

    fn check_before_write(&self, expected: AudioState) -> Result<(), String> {
        let current = self.read_state().map_err(|error| error.to_string())?;
        if !current.matches(expected) {
            self.external_change.store(true, Ordering::Release);
        }
        if self.external_change.load(Ordering::Acquire) {
            self.collision.store(true, Ordering::Release);
            return Err("external_change_detected".to_owned());
        }
        Ok(())
    }

    fn rebind(
        &mut self,
        snapshot: SessionSnapshot,
        journal: &mut Option<AudioRestoreJournal>,
        errors: &mut ErrorLog,
    ) -> windows::core::Result<Self> {
        let current = snapshot.state;
        let game_id = snapshot.game_id.clone();
        let mut replacement = Self::new(snapshot, game_id, None)?;
        if self.collision.swap(false, Ordering::AcqRel) {
            replacement.collision.store(true, Ordering::Release);
        }
        let notified = self.external_change.swap(false, Ordering::AcqRel);
        if self.controlled()
            && external_change_detected(notified, current, self.last_state, self.pending_state)
        {
            self.cancel_for_external_change(journal, errors);
        } else if notified {
            replacement.external_change.store(true, Ordering::Release);
        }
        replacement.baseline = self.baseline;
        replacement.pending_state = self.pending_state;
        replacement.last_state = self.last_state;
        replacement.phase = self.phase;
        replacement.resumed_from_journal = self.resumed_from_journal;
        replacement.cleanup_pending = self.cleanup_pending;
        replacement.cleanup_notice = self.cleanup_notice;
        replacement.restore_failed = self.restore_failed;
        replacement.restore_notice = self.restore_notice;
        replacement.information_paused = self.information_paused;
        Ok(replacement)
    }

    fn pause_for_information(
        &mut self,
        journal: &mut Option<AudioRestoreJournal>,
        errors: &mut ErrorLog,
    ) {
        self.information_paused = true;
        if self.controlled() {
            match self.read_state() {
                Ok(current) => {
                    self.detect_external_change(current, journal, errors);
                }
                Err(error) => errors.log(format!("read-audio-{}", self.key.identifier), error),
            }
        } else if self.external_change.swap(false, Ordering::AcqRel) {
            self.phase = Phase::ExternallyModified;
        }
    }

    fn cancel_for_external_change(
        &mut self,
        journal: &mut Option<AudioRestoreJournal>,
        errors: &mut ErrorLog,
    ) {
        self.baseline = None;
        self.pending_state = None;
        self.resumed_from_journal = false;
        self.restore_failed = false;
        self.phase = Phase::ExternallyModified;
        self.cleanup_pending = true;
        self.retry_external_cleanup(journal, errors);
        if self.cleanup_pending {
            self.cleanup_notice = true;
        }
    }

    fn retry_external_cleanup(
        &mut self,
        journal: &mut Option<AudioRestoreJournal>,
        errors: &mut ErrorLog,
    ) {
        if !self.cleanup_pending {
            return;
        }
        if let Some(journal) = journal.as_mut() {
            if let Err(error) =
                journal.mark_external(&self.key.identifier, &self.key.executable_path)
            {
                errors.log("journal-external", error);
            }
            match journal.delete(&self.key.identifier, &self.key.executable_path) {
                Ok(()) => self.cleanup_pending = false,
                Err(error) => errors.log("journal-delete-external", error),
            }
        } else {
            errors.log(
                "journal-external-unavailable",
                "Audio restore journal is unavailable",
            );
        }
    }

    fn detect_external_change(
        &mut self,
        current: AudioState,
        journal: &mut Option<AudioRestoreJournal>,
        errors: &mut ErrorLog,
    ) -> bool {
        if !self.controlled() {
            self.external_change.store(false, Ordering::Release);
            return false;
        }

        let notified = self.external_change.swap(false, Ordering::AcqRel);
        if external_change_detected(notified, current, self.last_state, self.pending_state) {
            self.cancel_for_external_change(journal, errors);
            true
        } else {
            false
        }
    }

    fn restore_error(&mut self, error: String, errors: &mut ErrorLog) {
        if error == "external_change_detected" {
            return;
        }
        errors.log(format!("restore-audio-{}", self.key.identifier), &error);
        if !self.restore_failed {
            self.restore_notice = true;
            self.restore_failed = true;
        }
    }

    fn record(&self) -> Result<AudioRestoreRecord, String> {
        let baseline = self
            .baseline
            .ok_or_else(|| "Audio session has no restore baseline".to_owned())?;
        Ok(AudioRestoreRecord {
            session_identifier: self.key.identifier.clone(),
            executable_path: self.key.executable_path.clone(),
            game_id: self.game_id.clone(),
            original_volume: baseline.volume,
            original_muted: baseline.muted,
            last_volume: self.last_state.volume,
            last_muted: self.last_state.muted,
            pending_volume: self.pending_state.map(|state| state.volume),
            pending_muted: self.pending_state.map(|state| state.muted),
            externally_modified: false,
            manual_review: false,
        })
    }

    fn apply_volume(
        &mut self,
        target: f32,
        journal: &mut Option<AudioRestoreJournal>,
    ) -> Result<(), String> {
        let current = self.read_state().map_err(|error| error.to_string())?;
        if !self.controlled() {
            return Ok(());
        }
        if !self.expected_state_matches(current) || self.external_change.load(Ordering::Acquire) {
            return Err("external_change_detected".to_owned());
        }
        self.reconcile_pending(current, journal)?;
        if (current.volume - target).abs() <= VOLUME_EPSILON {
            return Ok(());
        }
        let journal = journal
            .as_mut()
            .ok_or_else(|| "Audio restore journal is unavailable".to_owned())?;
        let target_state = AudioState {
            volume: target.clamp(0.0, 1.0),
            muted: current.muted,
        };
        let _writing = AudioWriteGuard::new(Arc::clone(&self.writing));
        journal
            .begin_change(&self.record()?, target_state.volume, target_state.muted)
            .map_err(|error| error.to_string())?;
        self.pending_state = Some(target_state);
        self.check_before_write(current)?;
        self.mark_invalidated(unsafe {
            self.volume
                .SetMasterVolume(target_state.volume, &PRIMULA_AUDIO_EVENT_CONTEXT)
        })
        .map_err(|error| error.to_string())?;
        journal
            .complete_change(
                &self.key.identifier,
                &self.key.executable_path,
                target_state.volume,
                target_state.muted,
            )
            .map_err(|error| error.to_string())?;
        self.last_state = target_state;
        self.pending_state = None;
        Ok(())
    }

    fn apply_mute(
        &mut self,
        target: bool,
        journal: &mut Option<AudioRestoreJournal>,
    ) -> Result<(), String> {
        let current = self.read_state().map_err(|error| error.to_string())?;
        if !self.controlled() {
            return Ok(());
        }
        if !self.expected_state_matches(current) || self.external_change.load(Ordering::Acquire) {
            return Err("external_change_detected".to_owned());
        }
        self.reconcile_pending(current, journal)?;
        if current.muted == target {
            return Ok(());
        }
        let journal = journal
            .as_mut()
            .ok_or_else(|| "Audio restore journal is unavailable".to_owned())?;
        let target_state = AudioState {
            volume: current.volume,
            muted: target,
        };
        let _writing = AudioWriteGuard::new(Arc::clone(&self.writing));
        journal
            .begin_change(&self.record()?, target_state.volume, target_state.muted)
            .map_err(|error| error.to_string())?;
        self.pending_state = Some(target_state);
        self.check_before_write(current)?;
        self.mark_invalidated(unsafe {
            self.volume
                .SetMute(target_state.muted, &PRIMULA_AUDIO_EVENT_CONTEXT)
        })
        .map_err(|error| error.to_string())?;
        journal
            .complete_change(
                &self.key.identifier,
                &self.key.executable_path,
                target_state.volume,
                target_state.muted,
            )
            .map_err(|error| error.to_string())?;
        self.last_state = target_state;
        self.pending_state = None;
        Ok(())
    }

    fn start_fade_out(&mut self, current: AudioState, now: Instant) {
        if self.baseline.is_none() {
            if !should_fade_out(current) {
                return;
            }
            self.baseline = Some(Baseline {
                volume: current.volume,
                muted: current.muted,
            });
            self.last_state = current;
        }
        self.phase = Phase::FadingOut {
            started: now,
            from: current.volume,
        };
    }

    /// Ends as a finished fade out does, with the volume at zero and muted, but without fading.
    fn mute_at_once(
        &mut self,
        current: AudioState,
        now: Instant,
        journal: &mut Option<AudioRestoreJournal>,
    ) -> Result<(), String> {
        self.start_fade_out(current, now);
        if !matches!(self.phase, Phase::FadingOut { .. }) {
            return Ok(());
        }
        self.apply_mute(true, journal)?;
        self.apply_volume(0.0, journal)?;
        self.phase = Phase::Muted;
        Ok(())
    }

    fn start_fade_in(
        &mut self,
        current: AudioState,
        now: Instant,
        journal: &mut Option<AudioRestoreJournal>,
    ) -> Result<(), String> {
        let Some(baseline) = self.baseline else {
            self.phase = Phase::Unmanaged;
            return Ok(());
        };
        if current.muted != baseline.muted {
            self.apply_mute(baseline.muted, journal)?;
        }
        let current = self.read_state().map_err(|error| error.to_string())?;
        if (current.volume - baseline.volume).abs() <= VOLUME_EPSILON {
            self.finish_restore(journal)?;
        } else {
            self.phase = Phase::FadingIn {
                started: now,
                from: current.volume,
            };
        }
        Ok(())
    }

    fn finish_restore(&mut self, journal: &mut Option<AudioRestoreJournal>) -> Result<(), String> {
        if let Some(baseline) = self.baseline {
            self.apply_volume(baseline.volume, journal)?;
            self.apply_mute(baseline.muted, journal)?;
            let journal = journal
                .as_mut()
                .ok_or_else(|| "Audio restore journal is unavailable".to_owned())?;
            journal
                .delete(&self.key.identifier, &self.key.executable_path)
                .map_err(|error| error.to_string())?;
        }
        self.baseline = None;
        self.pending_state = None;
        self.resumed_from_journal = false;
        self.restore_failed = false;
        self.phase = Phase::Unmanaged;
        Ok(())
    }

    fn reconcile_pending(
        &mut self,
        current: AudioState,
        journal: &mut Option<AudioRestoreJournal>,
    ) -> Result<(), String> {
        if self.pending_state.is_none() {
            return Ok(());
        }
        let journal = journal
            .as_mut()
            .ok_or_else(|| "Audio restore journal is unavailable".to_owned())?;
        journal
            .complete_change(
                &self.key.identifier,
                &self.key.executable_path,
                current.volume,
                current.muted,
            )
            .map_err(|error| error.to_string())?;
        self.last_state = current;
        self.pending_state = None;
        Ok(())
    }

    fn restore_step(
        &mut self,
        now: Instant,
        journal: &mut Option<AudioRestoreJournal>,
        errors: &mut ErrorLog,
    ) -> Result<(), String> {
        if !self.controlled() {
            return Ok(());
        }
        let current = self.read_state().map_err(|error| error.to_string())?;
        if self.detect_external_change(current, journal, errors) {
            return Ok(());
        }
        if !matches!(self.phase, Phase::FadingIn { .. }) {
            self.start_fade_in(current, now, journal)?;
        }
        let Some(baseline) = self.baseline else {
            return Ok(());
        };
        if let Phase::FadingIn { started, from } = self.phase {
            let volume = fade_value(
                from,
                baseline.volume,
                now.saturating_duration_since(started),
            );
            self.apply_volume(volume, journal)?;
            if now.saturating_duration_since(started) >= FADE_DURATION {
                self.finish_restore(journal)?;
            }
        }
        Ok(())
    }

    fn update(
        &mut self,
        context: SessionUpdateContext<'_>,
        journal: &mut Option<AudioRestoreJournal>,
        errors: &mut ErrorLog,
    ) {
        if self.cleanup_pending {
            return;
        }
        let SessionUpdateContext {
            now,
            config,
            focused_game,
            foreground_known,
            game_window_present,
            unfocused_since,
            mute_now,
        } = context;
        if !foreground_known {
            self.pause_for_information(journal, errors);
            return;
        }
        let focused = config.is_some_and(|config| {
            foreground_known && focused_game == Some(config.game_id.as_str())
        });
        let current = match self.read_state() {
            Ok(current) => current,
            Err(error) => {
                if self.controlled()
                    && (focused
                        || !game_window_present
                        || !foreground_known
                        || config.is_none_or(|config| !config.enabled)
                        || matches!(self.phase, Phase::FadingIn { .. }))
                {
                    self.restore_error(error.to_string(), errors);
                } else {
                    errors.log(format!("read-audio-{}", self.key.identifier), error);
                }
                return;
            }
        };
        if matches!(self.phase, Phase::ExternallyModified) {
            if focused && config.is_some_and(|config| config.enabled) {
                self.phase = Phase::Unmanaged;
            } else {
                self.external_change.store(false, Ordering::Release);
                return;
            }
        }
        let notified = self.external_change.swap(false, Ordering::AcqRel);
        if self.controlled()
            && external_change_detected(notified, current, self.last_state, self.pending_state)
        {
            self.cancel_for_external_change(journal, errors);
            return;
        }
        if should_suspend_after_external_change(notified, focused, foreground_known) {
            self.phase = Phase::ExternallyModified;
            return;
        }

        if std::mem::take(&mut self.information_paused) {
            self.phase = match self.phase {
                Phase::FadingOut { .. } => Phase::FadingOut {
                    started: now,
                    from: current.volume,
                },
                Phase::FadingIn { .. } => Phase::FadingIn {
                    started: now,
                    from: current.volume,
                },
                phase => phase,
            };
        }

        if self.restore_failed {
            let result = if game_window_present {
                self.restore_step(now, journal, errors)
            } else {
                self.finish_restore(journal)
            };
            if let Err(error) = result {
                self.restore_error(error, errors);
            }
            return;
        }

        if !game_window_present {
            if self.controlled()
                && let Err(error) = self.finish_restore(journal)
            {
                self.restore_error(error, errors);
            }
            return;
        }

        let Some(config) = config else {
            if !self.controlled() {
                return;
            }
            if let Err(error) = self.restore_step(now, journal, errors) {
                self.restore_error(error, errors);
            }
            return;
        };
        if !config.enabled {
            if self.controlled()
                && let Err(error) = self.restore_step(now, journal, errors)
            {
                self.restore_error(error, errors);
            }
            return;
        }

        let unfocused_long_enough =
            mute_now || delay_elapsed(unfocused_since, now, config.delay_seconds);
        if !focused && mute_now && matches!(self.phase, Phase::Unmanaged | Phase::FadingIn { .. }) {
            if let Err(error) = self.mute_at_once(current, now, journal) {
                errors.log(format!("mute-audio-{}", self.key.identifier), error);
            }
            return;
        }

        match self.phase {
            Phase::ExternallyModified => {}
            Phase::Unmanaged => {
                if !focused && unfocused_long_enough {
                    self.start_fade_out(current, now);
                }
            }
            Phase::FadingOut { started, from } => {
                if !focused {
                    let volume = fade_value(from, 0.0, now.saturating_duration_since(started));
                    if let Err(error) = self.apply_volume(volume, journal) {
                        errors.log(format!("fade-out-audio-{}", self.key.identifier), error);
                    } else if now.saturating_duration_since(started) >= FADE_DURATION {
                        if let Err(error) = self.apply_mute(true, journal) {
                            errors.log(format!("mute-audio-{}", self.key.identifier), error);
                        } else {
                            self.phase = Phase::Muted;
                        }
                    }
                } else if let Err(error) = self.start_fade_in(current, now, journal) {
                    self.restore_error(error, errors);
                }
            }
            Phase::Muted => {
                if focused && let Err(error) = self.start_fade_in(current, now, journal) {
                    self.restore_error(error, errors);
                }
            }
            Phase::FadingIn { started, from } => {
                if !focused && unfocused_long_enough {
                    self.start_fade_out(current, now);
                } else {
                    let target = self.baseline.map_or(from, |baseline| baseline.volume);
                    let volume = fade_value(from, target, now.saturating_duration_since(started));
                    if let Err(error) = self.apply_volume(volume, journal) {
                        self.restore_error(error, errors);
                    } else if now.saturating_duration_since(started) >= FADE_DURATION
                        && let Err(error) = self.finish_restore(journal)
                    {
                        self.restore_error(error, errors);
                    }
                }
            }
        }
    }
}

impl Drop for ManagedSession {
    fn drop(&mut self) {
        if let Err(error) = unsafe {
            self.control
                .UnregisterAudioSessionNotification(&self.events)
        } {
            eprintln!("Failed to unregister audio session notification: {error}");
        }
    }
}

struct SessionSnapshot {
    key: SessionKey,
    control: IAudioSessionControl2,
    volume: ISimpleAudioVolume,
    state: AudioState,
    game_id: Option<String>,
}

#[derive(Default)]
struct SessionEnumeration {
    snapshots: Vec<SessionSnapshot>,
    seen_sessions: HashSet<String>,
    complete_endpoints: HashSet<String>,
}

#[derive(Clone, Copy, Default)]
struct GameFocus {
    focused: bool,
    unfocused_since: Option<Instant>,
    /// Whether the game was streamed at the last update.
    streamed: bool,
    /// Whether the game lost focus when its stream ended, so it is muted at once instead of after
    /// the delay: nobody is playing it on the PC, and its audio comes back there from isolation.
    stream_ended: bool,
}

/// A streamed game counts as focused. When its stream ends in the background, it is muted at once.
fn update_game_focus(
    game_focus: &mut HashMap<String, GameFocus>,
    visible_games: &HashSet<String>,
    focused_game: Option<&str>,
    streamed_game: Option<&str>,
    now: Instant,
) {
    game_focus.retain(|game_id, _| visible_games.contains(game_id));
    for game_id in visible_games {
        let streamed = streamed_game == Some(game_id.as_str());
        let focused = focused_game == Some(game_id.as_str()) || streamed;
        game_focus
            .entry(game_id.clone())
            .and_modify(|state| {
                if state.focused != focused {
                    state.focused = focused;
                    state.unfocused_since = (!focused).then_some(now);
                    state.stream_ended = !focused && state.streamed;
                }
                state.streamed = streamed;
            })
            .or_insert(GameFocus {
                focused,
                unfocused_since: (!focused).then_some(now),
                streamed,
                stream_ended: false,
            });
    }
}

/// A game kept off the PC during a stream that ended because no device used it. Nobody is there, so it
/// is muted as its audio comes back to the PC, even in the foreground or without background muting,
/// until someone uses the PC or it is streamed again.
struct UnattendedGame {
    game_id: String,
    /// The PC's last input when the stream ended.
    input: u32,
}

/// When the PC last received input, in `GetTickCount` time.
fn last_input_tick() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    (unsafe { GetLastInputInfo(&mut info) } != 0).then_some(info.dwTime)
}

struct ForegroundProcessCache {
    process_id: u32,
    checked_at: Instant,
    name: Result<String, String>,
}

struct SessionsUpdateContext<'a> {
    now: Instant,
    configs: Option<&'a [BackgroundMuteGame]>,
    visible_games: Option<&'a HashSet<String>>,
    uncertain_games: &'a HashSet<String>,
    available_sessions: &'a HashSet<String>,
    focused_game: Option<&'a str>,
    streamed_game: Option<&'a str>,
    /// See `UnattendedGame`.
    unattended_game: Option<&'a str>,
    foreground_known: bool,
    game_focus: &'a HashMap<String, GameFocus>,
}

struct PendingReview {
    record: AudioRestoreRecord,
    marked: bool,
    /// Queued because the session could not be read, not because its volume was ambiguous.
    /// Reviews carried over from an earlier run are not settled automatically, as their reason is unknown.
    session_missing: bool,
    reported: bool,
    acknowledged: bool,
    next_title_retry: Option<Instant>,
}

impl PendingReview {
    fn report(
        &mut self,
        now: Instant,
        notices: &AudioNotices,
        load_title: impl FnOnce(&str) -> Result<Option<String>, String>,
        errors: &mut ErrorLog,
    ) {
        if self.acknowledged || (self.reported && self.next_title_retry.is_none()) {
            return;
        }
        let retry_due = self.next_title_retry.is_none_or(|retry| now >= retry);
        if self.reported && !retry_due {
            return;
        }
        let title = if retry_due {
            match self.record.game_id.as_deref() {
                Some(game_id) => match load_title(game_id) {
                    Ok(title) => {
                        self.next_title_retry = None;
                        title
                    }
                    Err(error) => {
                        errors.log("read-audio-game-titles", error);
                        self.next_title_retry = Some(now + CLEANUP_RETRY_INTERVAL);
                        None
                    }
                },
                None => None,
            }
        } else {
            None
        };
        if self.reported {
            if let Some(title) = title {
                if let Err(error) = notices.update_manual_review_title(
                    &self.record.executable_path,
                    &self.record.session_identifier,
                    &title,
                ) {
                    errors.log("update-audio-review-title", error);
                    self.next_title_retry = Some(now + CLEANUP_RETRY_INTERVAL);
                }
            }
        } else {
            match notices.report_manual_review(
                &self.record.executable_path,
                &self.record.session_identifier,
                title.as_deref(),
            ) {
                Ok(()) => self.reported = true,
                Err(error) => errors.log("report-audio-review", error),
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RecoveryDecision {
    Delete,
    ManualReview,
    Resume,
}

fn recovery_decision(record: &AudioRestoreRecord, current: Option<AudioState>) -> RecoveryDecision {
    if record.externally_modified {
        return RecoveryDecision::Delete;
    }
    if record.manual_review {
        return RecoveryDecision::ManualReview;
    }
    if record.pending_volume.is_some() != record.pending_muted.is_some() {
        return RecoveryDecision::ManualReview;
    }
    let Some(current) = current else {
        return RecoveryDecision::ManualReview;
    };
    if !record_matches_state(record, current) {
        return RecoveryDecision::ManualReview;
    }
    if current.matches(AudioState {
        volume: record.original_volume,
        muted: record.original_muted,
    }) {
        RecoveryDecision::Delete
    } else {
        RecoveryDecision::Resume
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReviewResolution {
    /// The session is back at its original volume.
    Restored,
    /// The session still has the volume Primula set, so Primula restores it as usual.
    Resume,
    /// The user changed the volume, which is kept like any other change of theirs.
    ChangedByUser,
}

/// Decides a reviewed record once its session can be read again, or `None` while the record is unreadable.
fn review_resolution(record: &AudioRestoreRecord, current: AudioState) -> Option<ReviewResolution> {
    if record.externally_modified
        || record.pending_volume.is_some() != record.pending_muted.is_some()
    {
        return None;
    }
    let original = AudioState {
        volume: record.original_volume,
        muted: record.original_muted,
    };
    let last = AudioState {
        volume: record.last_volume,
        muted: record.last_muted,
    };
    let pending = record
        .pending_volume
        .zip(record.pending_muted)
        .map(|(volume, muted)| AudioState { volume, muted });
    Some(if current.matches(original) {
        ReviewResolution::Restored
    } else if current.matches(last) {
        ReviewResolution::Resume
    } else if pending.is_some_and(|pending| current.matches(pending)) {
        // Like startup recovery, an unfinished change is not known to be Primula's.
        return None;
    } else {
        ReviewResolution::ChangedByUser
    })
}

fn update_sessions(
    sessions: &mut HashMap<String, ManagedSession>,
    context: SessionsUpdateContext<'_>,
    journal: &mut Option<AudioRestoreJournal>,
    errors: &mut ErrorLog,
) {
    for session in sessions.values_mut() {
        if session.cleanup_pending {
            continue;
        }
        if !context.available_sessions.contains(&session.key.identifier)
            || session.disconnected.load(Ordering::Acquire)
        {
            session.information_paused = true;
            continue;
        }
        let unattended = context.unattended_game.is_some()
            && session.game_id.as_deref() == context.unattended_game;
        // An unattended game is muted whatever is in the foreground, which a locked PC may not tell.
        let foreground_known = context.foreground_known || unattended;
        if context.configs.is_none() || context.visible_games.is_none() || !foreground_known {
            session.pause_for_information(journal, errors);
            continue;
        }
        if session
            .game_id
            .as_ref()
            .is_some_and(|game_id| context.uncertain_games.contains(game_id))
        {
            session.pause_for_information(journal, errors);
            continue;
        }
        let game_window_present = session.game_id.as_deref().is_some_and(|game_id| {
            context
                .visible_games
                .is_some_and(|games| games.contains(game_id))
        });
        let config = session.game_id.as_deref().and_then(|game_id| {
            context
                .configs
                .and_then(|configs| configs.iter().find(|config| config.game_id == game_id))
        });
        let muted_config = config
            .filter(|_| unattended)
            .map(|config| BackgroundMuteGame {
                enabled: true,
                ..config.clone()
            });
        let config = muted_config.as_ref().or(config);
        let focus = session
            .game_id
            .as_deref()
            .and_then(|game_id| context.game_focus.get(game_id));
        let unfocused_since = focus.and_then(|focus| focus.unfocused_since);
        let mute_now = unattended || focus.is_some_and(|focus| focus.stream_ended);
        let streamed =
            context.streamed_game.is_some() && session.game_id.as_deref() == context.streamed_game;
        session.update(
            SessionUpdateContext {
                now: context.now,
                config,
                focused_game: if unattended {
                    None
                } else if streamed {
                    context.streamed_game
                } else {
                    context.focused_game
                },
                foreground_known,
                game_window_present,
                unfocused_since,
                mute_now,
            },
            journal,
            errors,
        );
    }
}

#[derive(Default)]
struct AudioGames {
    games: Vec<BackgroundMuteGame>,
    index: ExecutableIndex,
}

impl AudioGames {
    fn new(games: Vec<BackgroundMuteGame>) -> Result<Self, String> {
        let index = ExecutableIndex::new(games.iter().map(|game| game.executable_path.as_str()))
            .map_err(|error| error.to_string())?;
        Ok(Self { games, index })
    }

    fn find_game(&self, path: &str) -> Result<Option<String>, String> {
        self.index
            .paths(path)
            .map(|matches| {
                matches
                    .first()
                    .map(|&index| self.games[index].game_id.clone())
            })
            .map_err(|error| error.to_string())
    }

    fn find_names(&self, name: &str) -> Result<Vec<usize>, String> {
        self.index.names(name).map_err(|error| error.to_string())
    }

    /// Returns the configured game whose launcher started the process, whose executable differs
    /// from the registered one.
    fn launched_game(&self, launched: &LaunchedProcesses, process_id: u32) -> Option<String> {
        launched
            .game_id(process_id, || process_creation_time(process_id))
            .filter(|game_id| self.games.iter().any(|game| game.game_id == *game_id))
            .map(str::to_owned)
    }
}

struct AudioEngine {
    app: tauri::AppHandle,
    journal: Option<AudioRestoreJournal>,
    sessions: HashMap<String, ManagedSession>,
    game_focus: HashMap<String, GameFocus>,
    unattended: Option<UnattendedGame>,
    foreground_process_cache: Option<ForegroundProcessCache>,
    configs: Option<Arc<AudioGames>>,
    skip_streaming_games: bool,
    sandbox_volumes: sandbox_volume::SandboxVolumes,
    sandboxed_games: HashSet<String>,
    keep_sandboxed_volume: bool,
    visible_games: Option<HashSet<String>>,
    uncertain_games: HashSet<String>,
    launched_processes: LaunchedProcesses,
    available_sessions: HashSet<String>,
    pending_reviews: HashMap<String, PendingReview>,
    pending_record_deletions: HashMap<String, AudioRestoreRecord>,
    reviewed_sessions: HashSet<String>,
    startup_recovery_complete: bool,
    information_failure_reported: bool,
    next_startup_retry: Instant,
    next_session_refresh: Instant,
    next_session_fallback: Instant,
    session_watch: change_watch::SessionWatch,
    next_config_refresh: Instant,
    next_cleanup_retry: Instant,
    /// The games' settings must be read again before they are used.
    games_stale: bool,
    /// The global background muting setting the games' settings were read with.
    loaded_global_mute: Option<(bool, u8)>,
    next_games_reload: Instant,
    /// The background muting phase of each session when it was last reported.
    reported_phases: HashMap<String, std::mem::Discriminant<Phase>>,
    errors: ErrorLog,
}

impl AudioEngine {
    fn new(app: tauri::AppHandle) -> Self {
        let mut errors = ErrorLog::default();
        let levels_path = app
            .path()
            .app_data_dir()
            .map(|directory| directory.join("sandboxie-audio-levels.json"))
            .map_err(|error| errors.log("locate-sandboxie-audio-levels", error))
            .ok();
        let sandbox_volumes = sandbox_volume::SandboxVolumes::load(levels_path, &mut errors);
        Self {
            app,
            journal: None,
            sessions: HashMap::new(),
            game_focus: HashMap::new(),
            unattended: None,
            foreground_process_cache: None,
            configs: None,
            skip_streaming_games: false,
            sandbox_volumes,
            sandboxed_games: HashSet::new(),
            keep_sandboxed_volume: false,
            visible_games: None,
            uncertain_games: HashSet::new(),
            launched_processes: LaunchedProcesses::default(),
            available_sessions: HashSet::new(),
            pending_reviews: HashMap::new(),
            pending_record_deletions: HashMap::new(),
            reviewed_sessions: HashSet::new(),
            startup_recovery_complete: false,
            information_failure_reported: false,
            next_startup_retry: Instant::now(),
            next_session_refresh: Instant::now(),
            next_session_fallback: Instant::now(),
            session_watch: change_watch::SessionWatch::default(),
            next_config_refresh: Instant::now(),
            next_cleanup_retry: Instant::now(),
            games_stale: true,
            loaded_global_mute: None,
            next_games_reload: Instant::now(),
            reported_phases: HashMap::new(),
            errors,
        }
    }

    /// Whether a session is fading, which needs the short step to change its volume smoothly.
    fn fading(&self) -> bool {
        self.sessions.values().any(|session| {
            matches!(
                session.phase,
                Phase::FadingOut { .. } | Phase::FadingIn { .. }
            ) || (session.restore_failed && session.controlled())
        })
    }

    /// Notifies the app once when any session changed its background muting phase, which happens
    /// only when muting starts or finishes, not at each step of a fade.
    fn report_phase_changes(&mut self) {
        let changed = self.sessions.len() != self.reported_phases.len()
            || self.sessions.iter().any(|(identifier, session)| {
                self.reported_phases.get(identifier)
                    != Some(&std::mem::discriminant(&session.phase))
            });
        if !changed {
            return;
        }
        self.reported_phases = self
            .sessions
            .iter()
            .map(|(identifier, session)| {
                (identifier.clone(), std::mem::discriminant(&session.phase))
            })
            .collect();
        if let Err(error) = self.app.emit(BACKGROUND_AUDIO_CHANGED_EVENT, ()) {
            self.errors.log("report-background-audio-change", error);
        }
    }

    fn ensure_journal(&mut self) {
        if self.journal.is_some() {
            return;
        }
        match AudioRestoreJournal::open(&self.app) {
            Ok(journal) => self.journal = journal,
            Err(error) => self.errors.log("open-audio-journal", error),
        }
    }

    fn report_notices(&mut self) {
        let notices = self.app.state::<AudioNotices>();
        for session in self.sessions.values_mut() {
            if session.collision.swap(false, Ordering::AcqRel)
                && let Err(error) = notices.report_collision(&session.key.executable_path)
            {
                session.collision.store(true, Ordering::Release);
                self.errors.log("report-audio-collision", error);
            }
            if session.cleanup_notice {
                match notices.report_cleanup_failure(&session.key.executable_path) {
                    Ok(()) => session.cleanup_notice = false,
                    Err(error) => self.errors.log("report-audio-cleanup-failure", error),
                }
            }
            if session.restore_notice {
                match notices.report_restore_failure(&session.key.executable_path) {
                    Ok(()) => session.restore_notice = false,
                    Err(error) => self.errors.log("report-audio-restore-failure", error),
                }
            }
        }
        let now = Instant::now();
        for review in self.pending_reviews.values_mut() {
            review.report(
                now,
                &notices,
                |game_id| games::audio_game_title(&self.app, game_id).map_err(|e| e.to_string()),
                &mut self.errors,
            );
        }
    }

    /// `session_missing` is set when the review is needed only because the session could not be read,
    /// so it may be settled once the session appears again.
    fn queue_manual_review(&mut self, record: AudioRestoreRecord, session_missing: bool) {
        let identifier = record.session_identifier.clone();
        if self.pending_reviews.contains_key(&identifier) {
            return;
        }
        let marked = if record.manual_review {
            true
        } else {
            match self.journal.as_mut().map(|journal| {
                journal.mark_manual_review(&record.session_identifier, &record.executable_path)
            }) {
                Some(Ok(())) => true,
                Some(Err(error)) => {
                    self.errors.log("mark-audio-review", error);
                    false
                }
                None => {
                    self.errors
                        .log("mark-audio-review", "Audio restore journal is unavailable");
                    false
                }
            }
        };
        if !marked
            && let Err(error) = self
                .app
                .state::<AudioNotices>()
                .report_cleanup_failure(&record.executable_path)
        {
            self.errors.log("report-audio-cleanup-failure", error);
        }
        self.pending_reviews.insert(
            identifier,
            PendingReview {
                marked,
                record,
                session_missing,
                reported: false,
                acknowledged: false,
                next_title_retry: None,
            },
        );
    }

    fn retry_pending_records(&mut self) {
        let Some(journal) = self.journal.as_mut() else {
            return;
        };
        for review in self
            .pending_reviews
            .values_mut()
            .filter(|review| !review.marked)
        {
            match journal.mark_manual_review(
                &review.record.session_identifier,
                &review.record.executable_path,
            ) {
                Ok(()) => review.marked = true,
                Err(error) => {
                    self.errors.log("mark-audio-review", error);
                    if let Err(error) = self
                        .app
                        .state::<AudioNotices>()
                        .report_cleanup_failure(&review.record.executable_path)
                    {
                        self.errors.log("report-audio-cleanup-failure", error);
                    }
                }
            }
        }
        let mut completed = Vec::new();
        for (identifier, review) in self
            .pending_reviews
            .iter()
            .filter(|(_, review)| review.acknowledged)
        {
            match journal.delete(identifier, &review.record.executable_path) {
                Ok(()) => {
                    completed.push((identifier.clone(), review.record.executable_path.clone()))
                }
                Err(error) => {
                    self.errors.log("delete-audio-review", error);
                    if let Err(error) = self
                        .app
                        .state::<AudioNotices>()
                        .report_cleanup_failure(&review.record.executable_path)
                    {
                        self.errors.log("report-audio-cleanup-failure", error);
                    }
                }
            }
        }
        for (identifier, path) in completed {
            if let Err(error) = self
                .app
                .state::<AudioNotices>()
                .clear_manual_review(&path, &identifier)
            {
                self.errors.log("clear-audio-review", error);
                continue;
            }
            self.reviewed_sessions.insert(identifier.clone());
            self.pending_reviews.remove(&identifier);
        }
        self.pending_record_deletions.retain(|_, record| {
            match journal.delete(&record.session_identifier, &record.executable_path) {
                Ok(()) => false,
                Err(error) => {
                    self.errors.log("delete-audio-record", error);
                    if let Err(error) = self
                        .app
                        .state::<AudioNotices>()
                        .report_cleanup_failure(&record.executable_path)
                    {
                        self.errors.log("report-audio-cleanup-failure", error);
                    }
                    true
                }
            }
        });
    }

    fn acknowledge_review(
        &mut self,
        identifier: &str,
        executable_path: &str,
    ) -> Result<(), String> {
        let review = self
            .pending_reviews
            .get_mut(identifier)
            .ok_or("Audio review is unavailable")?;
        if review.record.executable_path != executable_path {
            return Err("Audio review executable does not match".to_owned());
        }
        review.acknowledged = true;
        let journal = self
            .journal
            .as_mut()
            .ok_or("Audio restore journal is unavailable")?;
        journal
            .delete(identifier, executable_path)
            .map_err(|error| error.to_string())?;
        self.reviewed_sessions.insert(identifier.to_owned());
        self.pending_reviews.remove(identifier);
        Ok(())
    }

    /// Restores the volume of `process_id` at once before its output changes. Windows ends a session
    /// whose stream moves to another output, after which its volume can no longer be restored.
    fn release_process(&mut self, process_id: u32) -> bool {
        release_sessions(
            &mut self.sessions,
            process_id,
            &mut self.journal,
            &mut self.errors,
        )
    }

    /// Mutes the game from the next step, as described at `UnattendedGame`.
    fn keep_unattended_quiet(&mut self, game_id: String) {
        let Some(input) = last_input_tick() else {
            self.errors
                .log("read-last-input", std::io::Error::last_os_error());
            return;
        };
        self.unattended = Some(UnattendedGame { game_id, input });
        // Sessions of games without background muting are not managed until now.
        change_watch::sessions_changed();
        self.next_session_refresh = Instant::now();
    }

    /// Whether background muting controls a session of `process_id`, so others leave its mute alone.
    fn controls_process(&self, process_id: u32) -> bool {
        self.sessions.values().any(|session| {
            session.key.process_id == process_id
                && (session.controlled() || session.cleanup_pending)
        })
    }

    fn refresh_configuration(&mut self, now: Instant) {
        if now < self.next_config_refresh {
            return;
        }
        self.next_config_refresh = now + CONFIG_REFRESH_INTERVAL;
        let result = (|| {
            let settings = self
                .app
                .state::<SettingsState>()
                .get()
                .map_err(|error| error.to_string())?;
            let mute = settings.background_mute;
            self.skip_streaming_games = mute.skip_streaming_games();
            self.keep_sandboxed_volume = settings.sandboxie.keep_volume;
            let global = (mute.enabled(), mute.delay_seconds());
            // The settings are in memory, but the games' settings are read from the database only
            // when something changed.
            if !self.games_stale
                && self.loaded_global_mute == Some(global)
                && now < self.next_games_reload
            {
                return Ok(None);
            }
            self.games_stale = false;
            self.loaded_global_mute = None;
            self.next_games_reload = now + GAMES_RELOAD_INTERVAL;
            // Loaded even while disabled, so enabling it later leaves already running sessions alone.
            match games::sandboxed_game_ids(&self.app) {
                Ok(ids) => self.sandboxed_games = ids,
                Err(error) => {
                    self.games_stale = true;
                    self.errors.log("read-sandboxed-games", error);
                }
            }
            let configs = games::background_mute_games(&self.app, global.0, global.1)?;
            self.loaded_global_mute = Some(global);
            Ok(Some(configs))
        })();
        let result = match result {
            Ok(None) => return,
            Ok(Some(configs)) => Ok(configs),
            Err(error) => Err(error),
        };
        let result = result.and_then(|configs| {
            if let Some(existing) = &self.configs
                && existing.games == configs
            {
                return Ok(Arc::clone(existing));
            }
            AudioGames::new(configs).map(Arc::new)
        });
        match result {
            Ok(configs) => {
                if !self
                    .configs
                    .as_ref()
                    .is_some_and(|existing| Arc::ptr_eq(existing, &configs))
                {
                    self.next_session_refresh = now;
                    change_watch::sessions_changed();
                    change_watch::windows_changed();
                    self.visible_games = None;
                    self.uncertain_games.clear();
                }
                self.configs = Some(configs);
            }
            Err(error) => {
                self.configs = None;
                self.visible_games = None;
                self.uncertain_games.clear();
                self.errors.log("load-audio-configuration", error);
            }
        }
    }

    fn recover(&mut self) {
        if self.journal.is_none() {
            match AudioRestoreJournal::open(&self.app) {
                Ok(Some(journal)) => self.journal = Some(journal),
                Ok(None) => {
                    self.startup_recovery_complete = true;
                    return;
                }
                Err(error) => {
                    self.errors.log("open-audio-journal", error);
                    if let Err(error) = self.app.state::<AudioNotices>().report_journal_failure() {
                        self.errors.log("report-audio-journal-failure", error);
                    }
                    return;
                }
            }
        }
        let records = match self.journal.as_ref().map(AudioRestoreJournal::records) {
            Some(Ok(records)) => records,
            Some(Err(error)) => {
                self.errors.log("read-audio-journal", error);
                if let Err(error) = self.app.state::<AudioNotices>().report_journal_failure() {
                    self.errors.log("report-audio-journal-failure", error);
                }
                return;
            }
            None => return,
        };
        if records.is_empty() {
            self.startup_recovery_complete = true;
            return;
        }
        let enumeration = match enumerate_sessions(
            &AudioGames::default(),
            &LaunchedProcesses::default(),
            &mut self.errors,
        ) {
            Ok(sessions) => sessions,
            Err(error) => {
                self.errors.log("enumerate-audio-recovery", error);
                SessionEnumeration::default()
            }
        };
        let mut snapshots = enumeration
            .snapshots
            .into_iter()
            .map(|snapshot| (snapshot.key.identifier.clone(), snapshot))
            .collect::<HashMap<_, _>>();
        for record in records {
            if recovery_decision(&record, None) == RecoveryDecision::Delete {
                self.delete_record(&record);
                continue;
            }
            if record.manual_review {
                self.queue_manual_review(record, false);
                continue;
            }
            let Some(snapshot) = snapshots.remove(&record.session_identifier) else {
                self.queue_manual_review(record, true);
                continue;
            };
            match games::same_executable(&record.executable_path, &snapshot.key.executable_path) {
                Ok(true) => {}
                Ok(false) => {
                    self.queue_manual_review(record, false);
                    continue;
                }
                Err(error) => {
                    self.errors.log("match-audio-recovery", error);
                    self.queue_manual_review(record, false);
                    continue;
                }
            }
            match recovery_decision(&record, Some(snapshot.state)) {
                RecoveryDecision::Delete => {
                    self.delete_record(&record);
                    continue;
                }
                RecoveryDecision::ManualReview => {
                    self.queue_manual_review(record, false);
                    continue;
                }
                RecoveryDecision::Resume => {}
            }
            match ManagedSession::new(snapshot, record.game_id.clone(), Some(&record)) {
                Ok(session) => {
                    self.sessions
                        .insert(session.key.identifier.clone(), session);
                }
                Err(error) => {
                    self.errors.log("register-audio-recovery", error);
                    self.queue_manual_review(record, false);
                }
            }
        }
        self.startup_recovery_complete = true;
        self.report_notices();
    }

    /// `streamed` is the game being streamed, which is exempt from background muting when set to be.
    fn tick(&mut self, streamed: Option<&StreamedGame>) {
        let now = Instant::now();
        self.report_notices();
        if !self.startup_recovery_complete {
            if now >= self.next_startup_retry {
                self.next_startup_retry = now + CONFIG_REFRESH_INTERVAL;
                self.recover();
            }
            if !self.startup_recovery_complete {
                return;
            }
        }
        self.refresh_configuration(now);
        self.ensure_journal();
        if self.unattended.as_ref().is_some_and(|unattended| {
            streamed.is_some_and(|game| game.game_id == unattended.game_id)
                || last_input_tick() != Some(unattended.input)
        }) {
            self.unattended = None;
        }
        if now >= self.next_cleanup_retry {
            self.next_cleanup_retry = now + CLEANUP_RETRY_INTERVAL;
            for session in self.sessions.values_mut() {
                session.retry_external_cleanup(&mut self.journal, &mut self.errors);
            }
            self.retry_pending_records();
        }

        let config_available = self.configs.is_some();
        let configs = self.configs.clone().unwrap_or_default();
        let mut session_enumeration = None;
        self.session_watch.update(&mut self.errors);
        let (mut sessions_due, mut windows_due) = (false, false);
        if now >= self.next_session_refresh {
            let fallback = now >= self.next_session_fallback;
            // Without notifications, everything is listed at the shortest interval as before.
            let windows_unwatched = self
                .app
                .try_state::<crate::foreground::ForegroundMonitor>()
                .is_none_or(|monitor| !monitor.watches_windows());
            sessions_due =
                change_watch::take_sessions_changed() | fallback | !self.session_watch.active();
            windows_due = change_watch::take_windows_changed() | fallback | windows_unwatched;
        }
        if sessions_due || windows_due {
            self.next_session_refresh = now + SESSION_REFRESH_INTERVAL;
            if sessions_due && windows_due {
                self.next_session_fallback = now + SESSION_FALLBACK_INTERVAL;
            }
            self.launched_processes = self.read_launched_processes();
        }
        if sessions_due {
            match enumerate_sessions(&configs, &self.launched_processes, &mut self.errors) {
                Ok(mut enumeration) => {
                    self.available_sessions = enumeration
                        .snapshots
                        .iter()
                        .map(|snapshot| snapshot.key.identifier.clone())
                        .collect();
                    let sandboxed = self.restore_sandboxed_volumes(&mut enumeration.snapshots);
                    for snapshot in enumeration.snapshots {
                        self.sync_session(snapshot);
                    }
                    self.record_sandboxed_volumes(sandboxed);
                    session_enumeration =
                        Some((enumeration.complete_endpoints, enumeration.seen_sessions));
                }
                Err(error) => {
                    self.available_sessions.clear();
                    self.errors.log("enumerate-audio-sessions", error);
                    change_watch::sessions_changed();
                }
            }
        }
        if windows_due {
            self.visible_games = if config_available {
                match enumerate_windows().and_then(|windows| {
                    list_game_windows(&configs, &self.launched_processes, &windows)
                }) {
                    Ok(visibility) => {
                        self.uncertain_games = visibility.uncertain;
                        if !self.uncertain_games.is_empty() {
                            // Tried again soon, since muting of those games waits for it.
                            change_watch::windows_changed();
                            self.errors.log(
                                "identify-game-windows",
                                "Could not identify some game windows",
                            );
                        }
                        Some(visibility.visible)
                    }
                    Err(error) => {
                        self.uncertain_games.clear();
                        self.errors.log("enumerate-game-windows", error);
                        change_watch::windows_changed();
                        None
                    }
                }
            } else {
                self.uncertain_games.clear();
                None
            };
        }

        let foreground = if config_available {
            match foreground_game(
                &configs,
                &self.launched_processes,
                &mut self.foreground_process_cache,
                now,
            ) {
                Ok(game_id) => Some(game_id),
                Err(error) => {
                    self.errors.log("identify-foreground-game", error);
                    None
                }
            }
        } else {
            None
        };
        let foreground_known = config_available && foreground.is_some();
        let information_available = foreground_known && self.visible_games.is_some();
        let streamed_game = if self.skip_streaming_games {
            streamed.map(|game| game.game_id.clone())
        } else {
            None
        };
        if let (true, Some(visible_games)) = (foreground_known, self.visible_games.as_ref()) {
            // Visible game IDs were resolved against the current configuration.
            update_game_focus(
                &mut self.game_focus,
                visible_games,
                foreground.as_ref().and_then(Option::as_deref),
                streamed_game.as_deref(),
                now,
            );
        } else {
            self.game_focus.clear();
        }
        if information_available
            && let Some((complete_endpoints, seen_sessions)) = session_enumeration
        {
            let manual_records = remove_missing_sessions(
                &mut self.sessions,
                &complete_endpoints,
                &seen_sessions,
                &self.uncertain_games,
                &mut self.journal,
                &mut self.errors,
            );
            for record in manual_records {
                self.queue_manual_review(record, true);
            }
        }
        let notices = self.app.state::<AudioNotices>();
        let information_incomplete = !information_available || !self.uncertain_games.is_empty();
        if information_incomplete && !self.information_failure_reported {
            match notices.report_information_failure() {
                Ok(()) => self.information_failure_reported = true,
                Err(error) => self.errors.log("report-audio-information-failure", error),
            }
        } else if !information_incomplete && self.information_failure_reported {
            match notices.clear_information_failure() {
                Ok(()) => self.information_failure_reported = false,
                Err(error) => self.errors.log("clear-audio-information-failure", error),
            }
        }

        update_sessions(
            &mut self.sessions,
            SessionsUpdateContext {
                now,
                configs: self
                    .configs
                    .as_deref()
                    .map(|configs| configs.games.as_slice()),
                visible_games: self.visible_games.as_ref(),
                uncertain_games: &self.uncertain_games,
                available_sessions: &self.available_sessions,
                focused_game: foreground.as_ref().and_then(Option::as_deref),
                streamed_game: streamed_game.as_deref(),
                unattended_game: self.unattended.as_ref().map(|game| game.game_id.as_str()),
                foreground_known,
                game_focus: &self.game_focus,
            },
            &mut self.journal,
            &mut self.errors,
        );
        self.report_phase_changes();
        self.report_notices();
    }

    /// Applies the remembered volume to new sessions of sandboxed games, before background muting
    /// takes them over, and returns the sandboxed sessions to record changes from.
    fn restore_sandboxed_volumes(
        &mut self,
        snapshots: &mut [SessionSnapshot],
    ) -> Vec<sandbox_volume::ObservedSession> {
        let mut observed = Vec::new();
        let mut journaled: Option<HashSet<String>> = None;
        for snapshot in snapshots {
            let Some(game_id) = snapshot
                .game_id
                .as_ref()
                .filter(|game_id| self.sandboxed_games.contains(*game_id))
            else {
                continue;
            };
            let identifier = &snapshot.key.identifier;
            if self.keep_sandboxed_volume
                && !self.sessions.contains_key(identifier)
                && let Some(level) = self
                    .sandbox_volumes
                    .level_for_new_session(identifier, game_id)
                && !level.matches(snapshot.state)
            {
                // A session left muted by a crash is restored by background muting instead.
                let journaled = journaled.get_or_insert_with(|| match &self.journal {
                    Some(journal) => journal
                        .records()
                        .map(|records| {
                            records
                                .into_iter()
                                .map(|record| record.session_identifier)
                                .collect()
                        })
                        .unwrap_or_default(),
                    None => HashSet::new(),
                });
                if !journaled.contains(identifier) {
                    // Written without Primula's context, like the user's own change.
                    let result = unsafe {
                        snapshot
                            .volume
                            .SetMasterVolume(level.volume, std::ptr::null())
                            .and_then(|()| snapshot.volume.SetMute(level.muted, std::ptr::null()))
                    };
                    match result {
                        Ok(()) => snapshot.state = level,
                        Err(error) => self
                            .errors
                            .log(format!("restore-sandboxed-volume-{identifier}"), error),
                    }
                }
            }
            observed.push(sandbox_volume::ObservedSession {
                identifier: identifier.clone(),
                game_id: game_id.clone(),
                user_state: snapshot.state,
            });
        }
        observed
    }

    /// Records the level the user chose, using the level saved before background muting where it applies.
    fn record_sandboxed_volumes(&mut self, mut observed: Vec<sandbox_volume::ObservedSession>) {
        for session in &mut observed {
            if let Some(managed) = self.sessions.get(&session.identifier)
                && managed.controlled()
                && let Some(baseline) = &managed.baseline
            {
                session.user_state = AudioState {
                    volume: baseline.volume,
                    muted: baseline.muted,
                };
            }
        }
        self.sandbox_volumes
            .observe(observed, self.keep_sandboxed_volume, &mut self.errors);
    }

    /// Reads the processes that running games' launchers started from the latest running scan.
    fn read_launched_processes(&self) -> LaunchedProcesses {
        match self
            .app
            .try_state::<RunningGamesMonitor>()
            .map(|monitor| monitor.snapshot())
        {
            Some(Ok(RunningGamesState::Loaded { result, .. })) => result.launched_processes,
            _ => LaunchedProcesses::default(),
        }
    }

    fn sync_session(&mut self, mut snapshot: SessionSnapshot) {
        let identifier = snapshot.key.identifier.clone();
        if self.pending_reviews.contains_key(&identifier) {
            self.resolve_review(snapshot);
            return;
        }
        if self.pending_record_deletions.contains_key(&identifier) {
            return;
        }
        if let Some(existing) = self.sessions.get_mut(&identifier)
            && existing.key.executable_path == snapshot.key.executable_path
        {
            if self.configs.is_none() {
                snapshot.game_id = existing.game_id.clone();
            }
            if existing.disconnected.load(Ordering::Acquire) {
                match existing.rebind(snapshot, &mut self.journal, &mut self.errors) {
                    Ok(replacement) => {
                        self.sessions.insert(identifier, replacement);
                    }
                    Err(error) => self.errors.log("rebind-audio-session", error),
                }
            } else {
                existing.game_id = snapshot.game_id;
            }
            return;
        }
        if self
            .sessions
            .get(&identifier)
            .is_some_and(|session| session.cleanup_pending || session.cleanup_notice)
        {
            return;
        }
        self.sessions.remove(&identifier);

        let recovery = match self.journal.as_ref().map(AudioRestoreJournal::records) {
            Some(Ok(records)) => records
                .into_iter()
                .find(|record| record.session_identifier == identifier),
            Some(Err(error)) => {
                self.errors.log("read-audio-journal", error);
                return;
            }
            None => return,
        };
        if let Some(record) = recovery {
            if !record.externally_modified && !record.manual_review {
                match games::same_executable(&record.executable_path, &snapshot.key.executable_path)
                {
                    Ok(true) => {}
                    Ok(false) => {
                        self.queue_manual_review(record, false);
                        return;
                    }
                    Err(error) => {
                        self.errors.log("match-audio-recovery", error);
                        self.queue_manual_review(record, false);
                        return;
                    }
                }
            }
            match recovery_decision(&record, Some(snapshot.state)) {
                RecoveryDecision::Delete => {
                    self.delete_record(&record);
                    return;
                }
                RecoveryDecision::ManualReview => {
                    self.queue_manual_review(record, false);
                    return;
                }
                RecoveryDecision::Resume => {}
            }
            match ManagedSession::new(snapshot, record.game_id.clone(), Some(&record)) {
                Ok(session) => {
                    self.sessions.insert(identifier, session);
                }
                Err(error) => self.errors.log("register-audio-recovery", error),
            }
            return;
        }

        let eligible_game = snapshot.game_id.as_deref().and_then(|game_id| {
            self.configs
                .as_deref()
                .and_then(|configs| configs.games.iter().find(|game| game.game_id == game_id))
        });
        let unattended = self.unattended.as_ref().map(|game| game.game_id.as_str());
        if !eligible_game.is_some_and(|game| game.enabled || unattended == Some(&game.game_id)) {
            return;
        }
        let game_id = snapshot.game_id.clone();
        match ManagedSession::new(snapshot, game_id, None) {
            Ok(mut session) => {
                if self.reviewed_sessions.remove(&identifier) {
                    session.phase = Phase::ExternallyModified;
                }
                self.sessions.insert(identifier, session);
            }
            Err(error) => self.errors.log("register-audio-session", error),
        }
    }

    /// Settles a review without asking the user once its session can be read again,
    /// such as when a game is routed back to the output it was muted on.
    fn resolve_review(&mut self, snapshot: SessionSnapshot) {
        let identifier = snapshot.key.identifier.clone();
        let Some(review) = self.pending_reviews.get(&identifier) else {
            return;
        };
        if !review.session_missing || !review.marked || review.acknowledged {
            return;
        }
        let record = review.record.clone();
        match games::same_executable(&record.executable_path, &snapshot.key.executable_path) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                self.errors.log("match-audio-review", error);
                return;
            }
        }
        let Some(resolution) = review_resolution(&record, snapshot.state) else {
            return;
        };
        let Some(journal) = self.journal.as_mut() else {
            return;
        };
        let session = if resolution == ReviewResolution::Resume {
            if let Err(error) = journal.clear_manual_review(&identifier, &record.executable_path) {
                self.errors.log("resume-audio-review", error);
                return;
            }
            let record = AudioRestoreRecord {
                manual_review: false,
                ..record.clone()
            };
            match ManagedSession::new(snapshot, record.game_id.clone(), Some(&record)) {
                Ok(session) => Some(session),
                Err(error) => {
                    self.errors.log("register-audio-review", error);
                    if let Err(error) =
                        journal.mark_manual_review(&identifier, &record.executable_path)
                    {
                        self.errors.log("mark-audio-review", error);
                        if let Some(review) = self.pending_reviews.get_mut(&identifier) {
                            review.marked = false;
                        }
                    }
                    return;
                }
            }
        } else {
            if let Err(error) = journal.delete(&identifier, &record.executable_path) {
                self.errors.log("delete-audio-review", error);
                return;
            }
            None
        };
        if let Err(error) = self
            .app
            .state::<AudioNotices>()
            .clear_manual_review(&record.executable_path, &identifier)
        {
            self.errors.log("clear-audio-review", error);
            // A deleted record is cleared again as if it were confirmed. A resumed one keeps its record,
            // so it is not deleted with the notice.
            if session.is_none() {
                if let Some(review) = self.pending_reviews.get_mut(&identifier) {
                    review.acknowledged = true;
                }
                return;
            }
        }
        self.pending_reviews.remove(&identifier);
        match (resolution, session) {
            (ReviewResolution::ChangedByUser, _) => {
                self.reviewed_sessions.insert(identifier);
            }
            (_, Some(session)) => {
                self.sessions.insert(identifier, session);
            }
            _ => {}
        }
    }

    fn delete_record(&mut self, record: &AudioRestoreRecord) {
        let deleted = match self
            .journal
            .as_mut()
            .map(|journal| journal.delete(&record.session_identifier, &record.executable_path))
        {
            Some(Ok(())) => true,
            Some(Err(error)) => {
                self.errors.log("delete-audio-record", error);
                false
            }
            None => {
                self.errors.log(
                    "delete-audio-record",
                    "Audio restore journal is unavailable",
                );
                false
            }
        };
        if !deleted {
            self.pending_record_deletions
                .insert(record.session_identifier.clone(), record.clone());
            if let Err(error) = self
                .app
                .state::<AudioNotices>()
                .report_cleanup_failure(&record.executable_path)
            {
                self.errors.log("report-audio-cleanup-failure", error);
            }
        }
    }

    fn restore_all(&mut self) -> Result<(), String> {
        let start = Instant::now();
        let deadline = start + FADE_DURATION + POLL_INTERVAL * 3;
        let mut failures = HashMap::new();
        if !self.startup_recovery_complete {
            failures.insert(
                "journal".to_owned(),
                "Audio restore records could not be checked".to_owned(),
            );
        }
        self.retry_pending_records();
        for session in self.sessions.values_mut() {
            session.retry_external_cleanup(&mut self.journal, &mut self.errors);
            if session.cleanup_pending {
                failures.insert(
                    session.key.identifier.clone(),
                    "External audio change record could not be cleared".to_owned(),
                );
                continue;
            }
            let current = match session.read_state() {
                Ok(current) => current,
                Err(error) => {
                    if session.controlled() {
                        failures.insert(session.key.identifier.clone(), error.to_string());
                    }
                    continue;
                }
            };
            if session.detect_external_change(current, &mut self.journal, &mut self.errors) {
                continue;
            }
            if session.controlled()
                && let Err(error) = session.start_fade_in(current, start, &mut self.journal)
            {
                failures.insert(session.key.identifier.clone(), error);
            }
        }
        while Instant::now() < deadline
            && self.sessions.values().any(|session| session.controlled())
        {
            let now = Instant::now();
            for session in self.sessions.values_mut() {
                if session.controlled()
                    && let Err(error) =
                        session.restore_step(now, &mut self.journal, &mut self.errors)
                {
                    failures.insert(session.key.identifier.clone(), error);
                }
            }
            std::thread::sleep(POLL_INTERVAL);
        }
        failures.retain(|identifier, _| {
            identifier == "journal"
                || self
                    .sessions
                    .get(identifier)
                    .is_some_and(|session| session.controlled() || session.cleanup_pending)
        });
        for session in self
            .sessions
            .values()
            .filter(|session| session.controlled())
        {
            failures
                .entry(session.key.identifier.clone())
                .or_insert_with(|| "restore fade did not finish".to_owned());
        }
        for session in self
            .sessions
            .values()
            .filter(|session| session.cleanup_pending)
        {
            failures
                .entry(session.key.identifier.clone())
                .or_insert_with(|| "External audio change record could not be cleared".to_owned());
        }
        for (identifier, review) in &self.pending_reviews {
            if !review.marked || review.acknowledged {
                failures.insert(
                    identifier.clone(),
                    "Audio review record could not be saved or cleared".to_owned(),
                );
            }
        }
        for identifier in self.pending_record_deletions.keys() {
            failures.insert(
                identifier.clone(),
                "Audio restore record could not be cleared".to_owned(),
            );
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures
                .into_iter()
                .map(|(identifier, error)| format!("{identifier}: {error}"))
                .collect::<Vec<_>>()
                .join("; "))
        }
    }
}

#[derive(Default)]
struct ErrorLog {
    reported: HashSet<String>,
}

impl ErrorLog {
    fn log(&mut self, key: impl Into<String>, error: impl std::fmt::Display) {
        let key = key.into();
        if !self.reported.contains(&key) {
            eprintln!("Background audio control error ({key}): {error}");
            self.reported.insert(key);
        }
    }
}

/// Returns false when a readable session could not be restored, so the output change should wait.
/// A session that cannot be read is left to the usual review, as waiting would not restore it.
fn release_sessions(
    sessions: &mut HashMap<String, ManagedSession>,
    process_id: u32,
    journal: &mut Option<AudioRestoreJournal>,
    errors: &mut ErrorLog,
) -> bool {
    let mut released = true;
    for session in sessions
        .values_mut()
        .filter(|session| session.key.process_id == process_id && session.controlled())
    {
        let current = match session.read_state() {
            Ok(current) => current,
            Err(error) => {
                errors.log(format!("read-audio-{}", session.key.identifier), error);
                continue;
            }
        };
        if session.detect_external_change(current, journal, errors) {
            continue;
        }
        if let Err(error) = session.finish_restore(journal) {
            session.restore_error(error, errors);
            released &= !session.controlled();
        }
    }
    released
}

fn remove_missing_sessions(
    sessions: &mut HashMap<String, ManagedSession>,
    available_endpoints: &HashSet<String>,
    seen_sessions: &HashSet<String>,
    uncertain_games: &HashSet<String>,
    journal: &mut Option<AudioRestoreJournal>,
    errors: &mut ErrorLog,
) -> Vec<AudioRestoreRecord> {
    let mut manual_records = Vec::new();
    let missing: Vec<_> = sessions
        .iter()
        .filter(|(identifier, session)| {
            available_endpoints.contains(&session.key.endpoint_id)
                && !seen_sessions.contains(*identifier)
                && !session
                    .game_id
                    .as_ref()
                    .is_some_and(|game_id| uncertain_games.contains(game_id))
        })
        .map(|(identifier, _)| identifier.clone())
        .collect();
    for identifier in missing {
        if let Some(mut session) = sessions.remove(&identifier) {
            let mut needs_review = session.resumed_from_journal;
            if session.controlled() {
                match if needs_review {
                    Err("Audio recovery session is unavailable".to_owned())
                } else {
                    session.read_state().map_err(|error| error.to_string())
                } {
                    Ok(current) if session.detect_external_change(current, journal, errors) => {}
                    Ok(_) => {
                        if let Err(error) = session.finish_restore(journal) {
                            session.restore_error(error, errors);
                        }
                    }
                    Err(error) => {
                        errors.log(format!("read-audio-{identifier}"), error);
                        needs_review = true;
                    }
                }
            }
            if needs_review && session.controlled() {
                match journal.as_ref().map(AudioRestoreJournal::records) {
                    Some(Ok(records)) => {
                        if let Some(record) = records.into_iter().find(|record| {
                            record.session_identifier == identifier
                                && record.executable_path == session.key.executable_path
                        }) {
                            manual_records.push(record);
                        }
                        continue;
                    }
                    Some(Err(error)) => session.restore_error(error.to_string(), errors),
                    None => session
                        .restore_error("Audio restore journal is unavailable".to_owned(), errors),
                }
            }
            if session.controlled()
                || session.cleanup_pending
                || session.cleanup_notice
                || session.restore_notice
            {
                sessions.insert(identifier, session);
            }
        }
    }
    manual_records
}

fn enumerate_sessions(
    configs: &AudioGames,
    launched: &LaunchedProcesses,
    errors: &mut ErrorLog,
) -> windows::core::Result<SessionEnumeration> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let devices = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
    let count = unsafe { devices.GetCount()? };
    let mut result = SessionEnumeration::default();
    for index in 0..count {
        let device = match unsafe { devices.Item(index) } {
            Ok(device) => device,
            Err(error) => {
                errors.log(format!("audio-endpoint-{index}"), error);
                continue;
            }
        };
        if let Err(error) =
            enumerate_device_sessions(&device, configs, launched, errors, &mut result)
        {
            errors.log(format!("enumerate-audio-endpoint-{index}"), error);
        }
    }
    Ok(result)
}

fn enumerate_device_sessions(
    device: &IMMDevice,
    configs: &AudioGames,
    launched: &LaunchedProcesses,
    errors: &mut ErrorLog,
    result: &mut SessionEnumeration,
) -> windows::core::Result<()> {
    let endpoint_id = read_com_string(unsafe { device.GetId()? }).map_err(|error| {
        windows::core::Error::new(windows::core::HRESULT(0x80004005_u32 as i32), error)
    })?;
    let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None)? };
    let sessions: IAudioSessionEnumerator = unsafe { manager.GetSessionEnumerator()? };
    let count = unsafe { sessions.GetCount()? };
    let mut complete = true;
    let mut process_paths: HashMap<u32, String> = HashMap::new();
    for index in 0..count {
        let session = match unsafe { sessions.GetSession(index) } {
            Ok(session) => session,
            Err(error) => {
                complete = false;
                errors.log(format!("audio-session-{endpoint_id}-{index}"), error);
                continue;
            }
        };
        let control: IAudioSessionControl2 = match session.cast() {
            Ok(control) => control,
            Err(error) => {
                complete = false;
                errors.log(
                    format!("audio-session-control-{endpoint_id}-{index}"),
                    error,
                );
                continue;
            }
        };
        let state = match unsafe { control.GetState() } {
            Ok(state) => state,
            Err(error) => {
                complete = false;
                errors.log(format!("audio-session-state-{endpoint_id}-{index}"), error);
                continue;
            }
        };
        if state == AudioSessionStateExpired {
            continue;
        }
        let instance_id = match unsafe { control.GetSessionInstanceIdentifier() } {
            Ok(identifier) => match read_com_string(identifier) {
                Ok(identifier) if !identifier.is_empty() => identifier,
                Ok(_) => {
                    complete = false;
                    errors.log(
                        format!("audio-session-id-{endpoint_id}-{index}"),
                        "Windows returned an empty audio session identifier",
                    );
                    continue;
                }
                Err(error) => {
                    complete = false;
                    errors.log(format!("audio-session-id-{endpoint_id}-{index}"), error);
                    continue;
                }
            },
            Err(error) => {
                complete = false;
                errors.log(format!("audio-session-id-{endpoint_id}-{index}"), error);
                continue;
            }
        };
        let identifier = format!("{endpoint_id}::{instance_id}");
        result.seen_sessions.insert(identifier.clone());
        let process_id = match unsafe { control.GetProcessId() } {
            Ok(process_id) if process_id != 0 => process_id,
            Ok(_) => continue,
            Err(error) => {
                errors.log(format!("audio-session-process-{identifier}"), error);
                continue;
            }
        };
        let executable_path = match process_paths.get(&process_id) {
            Some(path) => path.clone(),
            None => match executable_path(process_id) {
                Ok(path) => {
                    process_paths.insert(process_id, path.clone());
                    path
                }
                Err(ExecutablePathError::ProcessUnavailable) => continue,
                Err(error) => {
                    errors.log(
                        format!("audio-process-path-{process_id}"),
                        format!("{error:?}"),
                    );
                    continue;
                }
            },
        };
        let game_id = match configs.find_game(&executable_path) {
            Ok(Some(game_id)) => Some(game_id),
            Ok(None) => configs.launched_game(launched, process_id),
            Err(error) => {
                errors.log(format!("match-audio-game-{process_id}"), error);
                continue;
            }
        };
        let volume: ISimpleAudioVolume = match control.cast() {
            Ok(volume) => volume,
            Err(error) => {
                errors.log(format!("audio-volume-interface-{identifier}"), error);
                continue;
            }
        };
        let audio_state = match unsafe {
            volume.GetMasterVolume().and_then(|level| {
                volume.GetMute().map(|muted| AudioState {
                    volume: level,
                    muted: muted.0 != 0,
                })
            })
        } {
            Ok(state) => state,
            Err(error) => {
                errors.log(format!("read-audio-state-{identifier}"), error);
                continue;
            }
        };
        result.snapshots.push(SessionSnapshot {
            key: SessionKey {
                endpoint_id: endpoint_id.clone(),
                identifier,
                executable_path,
                process_id,
            },
            control,
            volume,
            state: audio_state,
            game_id,
        });
    }
    if complete {
        result.complete_endpoints.insert(endpoint_id);
    }
    Ok(())
}

#[derive(Default)]
struct GameWindowVisibility {
    visible: HashSet<String>,
    uncertain: HashSet<String>,
}

fn list_game_windows(
    configs: &AudioGames,
    launched: &LaunchedProcesses,
    windows: &[crate::windows::WindowInfo],
) -> Result<GameWindowVisibility, String> {
    let needs_processes = !configs.games.is_empty()
        && windows.iter().any(|window| {
            window.exe_path.is_none()
                && !matches!(
                    window.exe_path_error,
                    Some(ExecutablePathError::ProcessUnavailable)
                )
        });
    let processes = if needs_processes {
        processes::list_processes().map_err(|error| error.to_string())?
    } else {
        Vec::new()
    };
    let mut visibility = game_window_visibility(configs, windows, &processes, executable_path)?;
    add_launched_windows(&mut visibility, windows, |process_id| {
        configs.launched_game(launched, process_id)
    });
    Ok(visibility)
}

/// Counts the windows of processes that games' launchers started, whose executables differ from
/// the registered ones.
fn add_launched_windows(
    visibility: &mut GameWindowVisibility,
    windows: &[crate::windows::WindowInfo],
    mut launched_game: impl FnMut(u32) -> Option<String>,
) {
    for window in windows {
        if let Some(game_id) = launched_game(window.process_id) {
            visibility.uncertain.remove(&game_id);
            visibility.visible.insert(game_id);
        }
    }
}

fn game_window_visibility(
    configs: &AudioGames,
    windows: &[crate::windows::WindowInfo],
    processes: &[processes::ProcessInfo],
    mut process_path: impl FnMut(u32) -> Result<String, ExecutablePathError>,
) -> Result<GameWindowVisibility, String> {
    let mut visibility = GameWindowVisibility::default();
    if configs.games.is_empty() {
        return Ok(visibility);
    }
    for window in windows {
        if let Some(path) = window.exe_path.as_deref() {
            if let Some(game_id) = configs.find_game(path)? {
                visibility.visible.insert(game_id);
            }
        } else if !matches!(
            window.exe_path_error,
            Some(ExecutablePathError::ProcessUnavailable)
        ) {
            match processes
                .iter()
                .find(|process| process.id == window.process_id)
            {
                Some(process) if !process.name.is_empty() => {
                    for index in configs.find_names(&process.name)? {
                        visibility
                            .uncertain
                            .insert(configs.games[index].game_id.clone());
                    }
                }
                _ => match process_path(window.process_id) {
                    Ok(path) => {
                        if let Some(game_id) = configs.find_game(&path)? {
                            visibility.visible.insert(game_id);
                        }
                    }
                    Err(ExecutablePathError::ProcessUnavailable) => {}
                    Err(error) => {
                        return Err(format!(
                            "Could not identify window process {}: {error:?}",
                            window.process_id
                        ));
                    }
                },
            }
        }
    }
    visibility
        .uncertain
        .retain(|game_id| !visibility.visible.contains(game_id));
    Ok(visibility)
}

fn foreground_game(
    configs: &AudioGames,
    launched: &LaunchedProcesses,
    cache: &mut Option<ForegroundProcessCache>,
    now: Instant,
) -> Result<Option<String>, String> {
    let process_id = match foreground_process_id() {
        Ok(Some(process_id)) => process_id,
        Ok(None) => {
            *cache = None;
            return Err("Foreground window is unavailable".to_owned());
        }
        Err(error) => {
            *cache = None;
            return Err(error);
        }
    };
    let path = executable_path(process_id);
    if path.is_ok()
        || matches!(path, Err(ExecutablePathError::ProcessUnavailable))
        || cache
            .as_ref()
            .is_some_and(|cached| cached.process_id != process_id)
    {
        *cache = None;
    }
    let game_id = identify_foreground_game(configs, path, || {
        cached_foreground_process_name(cache, process_id, now, || {
            processes::list_processes().map_err(|error| error.to_string())
        })
    })?;
    Ok(game_id.or_else(|| configs.launched_game(launched, process_id)))
}

fn cached_foreground_process_name(
    cache: &mut Option<ForegroundProcessCache>,
    process_id: u32,
    now: Instant,
    list_processes: impl FnOnce() -> Result<Vec<processes::ProcessInfo>, String>,
) -> Result<String, String> {
    if let Some(cached) = cache
        && cached.process_id == process_id
        && now.saturating_duration_since(cached.checked_at) < SESSION_REFRESH_INTERVAL
    {
        return cached.name.clone();
    }
    let name = list_processes().and_then(|processes| {
        processes
            .into_iter()
            .find(|process| process.id == process_id && !process.name.is_empty())
            .map(|process| process.name)
            .ok_or_else(|| format!("Could not identify foreground process {process_id}"))
    });
    *cache = Some(ForegroundProcessCache {
        process_id,
        checked_at: now,
        name: name.clone(),
    });
    name
}

fn identify_foreground_game(
    configs: &AudioGames,
    path: Result<String, ExecutablePathError>,
    process_name: impl FnOnce() -> Result<String, String>,
) -> Result<Option<String>, String> {
    match path {
        Ok(path) => configs.find_game(&path),
        Err(ExecutablePathError::ProcessUnavailable) => {
            Err("Foreground process is unavailable".to_owned())
        }
        Err(error) => {
            let name = process_name()?;
            if name.is_empty() {
                return Err("Foreground process name is unavailable".to_owned());
            }
            if !configs.find_names(&name)?.is_empty() {
                return Err(format!("Could not identify foreground game: {error:?}"));
            }
            Ok(None)
        }
    }
}

fn record_matches_state(record: &AudioRestoreRecord, current: AudioState) -> bool {
    current.matches(AudioState {
        volume: record.last_volume,
        muted: record.last_muted,
    })
}

struct ComString(PWSTR);

impl Drop for ComString {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(Some(self.0.0.cast()));
        }
    }
}

fn read_com_string(value: PWSTR) -> Result<String, String> {
    if value.0.is_null() {
        return Err("Windows returned an empty audio session identifier".to_owned());
    }
    let allocation = ComString(value);
    let mut length = 0;
    unsafe {
        while *allocation.0.0.add(length) != 0 {
            length += 1;
        }
        String::from_utf16(std::slice::from_raw_parts(allocation.0.0, length))
            .map_err(|error| error.to_string())
    }
}

fn fade_value(from: f32, to: f32, elapsed: Duration) -> f32 {
    let progress = (elapsed.as_secs_f32() / FADE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
    from + (to - from) * progress
}

fn state_matches_any(current: AudioState, last: AudioState, pending: Option<AudioState>) -> bool {
    current.matches(last) || pending.is_some_and(|pending| current.matches(pending))
}

fn external_change_detected(
    notified: bool,
    current: AudioState,
    last: AudioState,
    pending: Option<AudioState>,
) -> bool {
    notified || !state_matches_any(current, last, pending)
}

fn should_fade_out(current: AudioState) -> bool {
    !current.muted && current.volume > VOLUME_EPSILON
}

fn delay_elapsed(unfocused_since: Option<Instant>, now: Instant, delay_seconds: u8) -> bool {
    unfocused_since.is_some_and(|since| {
        now.saturating_duration_since(since) >= Duration::from_secs(delay_seconds.into())
    })
}

fn should_suspend_after_external_change(
    notified: bool,
    focused: bool,
    foreground_known: bool,
) -> bool {
    notified && (!foreground_known || !focused)
}

#[cfg(test)]
mod tests {
    use super::{
        AudioGames, AudioState, AudioWriteGuard, ErrorLog, FADE_DURATION, GameFocus,
        GameWindowVisibility, LaunchedProcesses, ManagedSession, PRIMULA_AUDIO_EVENT_CONTEXT,
        PendingReview, Phase, RecoveryDecision, ReviewResolution, SessionKey, SessionSnapshot,
        SessionUpdateContext, SessionsUpdateContext, add_launched_windows,
        cached_foreground_process_name, delay_elapsed, external_change_detected, fade_value,
        game_window_visibility, identify_foreground_game, process_creation_time, recovery_decision,
        release_sessions, remove_missing_sessions, review_resolution, should_fade_out,
        should_suspend_after_external_change, update_game_focus, update_sessions,
    };
    use crate::audio_notices::AudioNotices;
    use crate::games::BackgroundMuteGame;
    use crate::games::audio_restore_storage::{AudioRestoreJournal, AudioRestoreRecord};
    use crate::windows::{ExecutablePathError, WindowInfo, processes::ProcessInfo};
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::{
        AUDCLNT_E_DEVICE_INVALIDATED, AudioSessionState, DisconnectReasonDeviceRemoval,
        IAudioSessionControl_Impl, IAudioSessionControl2, IAudioSessionControl2_Impl,
        IAudioSessionEvents, ISimpleAudioVolume, ISimpleAudioVolume_Impl,
    };
    use windows::core::{BOOL, GUID, HRESULT, PCWSTR, PWSTR, Ref, implement};

    fn pending_review() -> PendingReview {
        PendingReview {
            record: AudioRestoreRecord {
                session_identifier: "endpoint::session".into(),
                executable_path: r"C:\Games\game.exe".into(),
                game_id: Some("game".into()),
                original_volume: 0.8,
                original_muted: false,
                last_volume: 0.8,
                last_muted: false,
                pending_volume: None,
                pending_muted: None,
                externally_modified: false,
                manual_review: true,
            },
            marked: true,
            session_missing: false,
            reported: false,
            acknowledged: false,
            next_title_retry: None,
        }
    }

    #[test]
    fn manual_review_retries_failed_title_without_replacing_the_notice() {
        let notices = AudioNotices::default();
        let mut review = pending_review();
        let mut errors = ErrorLog::default();
        let now = Instant::now();
        review.report(
            now,
            &notices,
            |_| Err("database locked".into()),
            &mut errors,
        );
        let initial = serde_json::to_value(notices.list().unwrap()).unwrap();
        assert_eq!(initial[0]["executableName"], "game.exe");
        review.report(now, &notices, |_| panic!("Retry is not due"), &mut errors);
        review.report(
            now + Duration::from_secs(1),
            &notices,
            |_| Ok(Some("Updated title".into())),
            &mut errors,
        );
        let updated = serde_json::to_value(notices.list().unwrap()).unwrap();
        assert_eq!(updated[0]["id"], initial[0]["id"]);
        assert_eq!(updated[0]["executableName"], "Updated title");
        review.report(
            now + Duration::from_secs(2),
            &notices,
            |_| panic!("Resolved titles are not refreshed"),
            &mut errors,
        );
    }

    #[test]
    fn manual_review_does_not_recreate_a_closed_notice_or_retry_unknown_titles() {
        let notices = AudioNotices::default();
        let mut review = pending_review();
        let mut errors = ErrorLog::default();
        let now = Instant::now();
        review.report(
            now,
            &notices,
            |_| Err("database locked".into()),
            &mut errors,
        );
        notices
            .clear_manual_review(
                &review.record.executable_path,
                &review.record.session_identifier,
            )
            .unwrap();
        review.acknowledged = true;
        review.report(
            now + Duration::from_secs(1),
            &notices,
            |_| panic!("Closed notice must not retry"),
            &mut errors,
        );
        assert!(notices.list().unwrap().is_empty());

        let mut unknown = pending_review();
        unknown.report(now, &notices, |_| Ok(None), &mut errors);
        unknown.report(
            now + Duration::from_secs(1),
            &notices,
            |_| panic!("Unknown title must not retry"),
            &mut errors,
        );
        assert_eq!(
            serde_json::to_value(notices.list().unwrap()).unwrap()[0]["executableName"],
            "game.exe"
        );
    }

    #[implement(IAudioSessionControl2, ISimpleAudioVolume)]
    struct TestSession {
        state: Arc<Mutex<AudioState>>,
        invalid: Arc<AtomicBool>,
        write_error: Option<HRESULT>,
        read_count: AtomicUsize,
        change_on_read: Option<(usize, AudioState)>,
    }

    impl ISimpleAudioVolume_Impl for TestSession_Impl {
        fn SetMasterVolume(&self, volume: f32, _: *const GUID) -> windows::core::Result<()> {
            if let Some(error) = self.write_error {
                return Err(error.into());
            }
            self.state.lock().unwrap().volume = volume;
            Ok(())
        }

        fn GetMasterVolume(&self) -> windows::core::Result<f32> {
            if self.invalid.load(Ordering::Acquire) {
                return Err(AUDCLNT_E_DEVICE_INVALIDATED.into());
            }
            let read_count = self.read_count.fetch_add(1, Ordering::AcqRel) + 1;
            let mut state = self.state.lock().unwrap();
            if let Some((change_at, changed)) = self.change_on_read
                && read_count == change_at
            {
                *state = changed;
            }
            Ok(state.volume)
        }

        fn SetMute(&self, muted: BOOL, _: *const GUID) -> windows::core::Result<()> {
            if let Some(error) = self.write_error {
                return Err(error.into());
            }
            self.state.lock().unwrap().muted = muted.0 != 0;
            Ok(())
        }

        fn GetMute(&self) -> windows::core::Result<BOOL> {
            Ok(BOOL(self.state.lock().unwrap().muted as i32))
        }
    }

    impl IAudioSessionControl_Impl for TestSession_Impl {
        fn GetState(&self) -> windows::core::Result<AudioSessionState> {
            unimplemented!()
        }
        fn GetDisplayName(&self) -> windows::core::Result<PWSTR> {
            unimplemented!()
        }
        fn SetDisplayName(&self, _: &PCWSTR, _: *const GUID) -> windows::core::Result<()> {
            unimplemented!()
        }
        fn GetIconPath(&self) -> windows::core::Result<PWSTR> {
            unimplemented!()
        }
        fn SetIconPath(&self, _: &PCWSTR, _: *const GUID) -> windows::core::Result<()> {
            unimplemented!()
        }
        fn GetGroupingParam(&self) -> windows::core::Result<GUID> {
            unimplemented!()
        }
        fn SetGroupingParam(&self, _: *const GUID, _: *const GUID) -> windows::core::Result<()> {
            unimplemented!()
        }
        fn RegisterAudioSessionNotification(
            &self,
            _: Ref<IAudioSessionEvents>,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn UnregisterAudioSessionNotification(
            &self,
            _: Ref<IAudioSessionEvents>,
        ) -> windows::core::Result<()> {
            Ok(())
        }
    }

    impl IAudioSessionControl2_Impl for TestSession_Impl {
        fn GetSessionIdentifier(&self) -> windows::core::Result<PWSTR> {
            unimplemented!()
        }
        fn GetSessionInstanceIdentifier(&self) -> windows::core::Result<PWSTR> {
            unimplemented!()
        }
        fn GetProcessId(&self) -> windows::core::Result<u32> {
            unimplemented!()
        }
        fn IsSystemSoundsSession(&self) -> HRESULT {
            unimplemented!()
        }
        fn SetDuckingPreference(&self, _: BOOL) -> windows::core::Result<()> {
            unimplemented!()
        }
    }

    fn test_snapshot(state: Arc<Mutex<AudioState>>, invalid: Arc<AtomicBool>) -> SessionSnapshot {
        test_snapshot_with_write_error(state, invalid, None)
    }

    fn test_snapshot_with_write_error(
        state: Arc<Mutex<AudioState>>,
        invalid: Arc<AtomicBool>,
        write_error: Option<HRESULT>,
    ) -> SessionSnapshot {
        test_snapshot_with_read_change(state, invalid, write_error, None)
    }

    fn test_snapshot_with_read_change(
        state: Arc<Mutex<AudioState>>,
        invalid: Arc<AtomicBool>,
        write_error: Option<HRESULT>,
        change_on_read: Option<(usize, AudioState)>,
    ) -> SessionSnapshot {
        let object = TestSession {
            state: Arc::clone(&state),
            invalid,
            write_error,
            read_count: AtomicUsize::new(0),
            change_on_read,
        };
        let volume: ISimpleAudioVolume = object.into();
        use windows::core::Interface;
        let control: IAudioSessionControl2 = volume.cast().unwrap();
        SessionSnapshot {
            key: SessionKey {
                endpoint_id: "endpoint".into(),
                identifier: "endpoint::session".into(),
                executable_path: r"C:\Games\game.exe".into(),
                process_id: 1,
            },
            control,
            volume,
            state: *state.lock().unwrap(),
            game_id: Some("game".into()),
        }
    }

    fn test_session() -> (ManagedSession, Arc<Mutex<AudioState>>) {
        let state = Arc::new(Mutex::new(AudioState {
            volume: 0.8,
            muted: false,
        }));
        let snapshot = test_snapshot(Arc::clone(&state), Arc::new(AtomicBool::new(false)));
        (
            ManagedSession::new(snapshot, Some("game".into()), None).unwrap(),
            state,
        )
    }

    fn resumed_session(
        muted: bool,
        journal: &mut Option<AudioRestoreJournal>,
    ) -> (ManagedSession, Arc<Mutex<AudioState>>) {
        let (mut original, state) = test_session();
        original.start_fade_out(*state.lock().unwrap(), Instant::now());
        original
            .apply_volume(if muted { 0.0 } else { 0.4 }, journal)
            .unwrap();
        if muted {
            original.apply_mute(true, journal).unwrap();
        }
        let record = journal.as_ref().unwrap().records().unwrap().remove(0);
        drop(original);
        let snapshot = test_snapshot(Arc::clone(&state), Arc::new(AtomicBool::new(false)));
        let resumed = ManagedSession::new(snapshot, Some("game".into()), Some(&record)).unwrap();
        (resumed, state)
    }

    #[test]
    fn resumed_session_stays_muted_in_background_and_restores_when_focused() {
        for initially_muted in [true, false] {
            let mut journal = Some(AudioRestoreJournal::in_memory());
            let (session, state) = resumed_session(initially_muted, &mut journal);
            let mut sessions = HashMap::from([(session.key.identifier.clone(), session)]);
            let configs = [BackgroundMuteGame {
                game_id: "game".into(),
                executable_path: r"C:\Games\game.exe".into(),
                enabled: true,
                delay_seconds: 30,
            }];
            let visible_games = HashSet::from(["game".to_owned()]);
            let available_sessions = HashSet::from(["endpoint::session".to_owned()]);
            let now = Instant::now();
            let game_focus = HashMap::from([(
                "game".to_owned(),
                GameFocus {
                    focused: false,
                    unfocused_since: Some(now),
                    ..Default::default()
                },
            )]);
            let mut errors = ErrorLog::default();
            for time in [now, now + FADE_DURATION, now + FADE_DURATION * 2] {
                update_sessions(
                    &mut sessions,
                    SessionsUpdateContext {
                        unattended_game: None,
                        now: time,
                        configs: Some(&configs),
                        visible_games: Some(&visible_games),
                        uncertain_games: &HashSet::new(),
                        available_sessions: &available_sessions,
                        focused_game: None,
                        foreground_known: true,
                        game_focus: &game_focus,
                        streamed_game: None,
                    },
                    &mut journal,
                    &mut errors,
                );
            }
            assert!(state.lock().unwrap().matches(AudioState {
                volume: 0.0,
                muted: true,
            }));
            assert!(sessions["endpoint::session"].controlled());
            assert_eq!(journal.as_ref().unwrap().records().unwrap().len(), 1);

            let focused_at = now + FADE_DURATION * 3;
            for time in [focused_at, focused_at + FADE_DURATION] {
                update_sessions(
                    &mut sessions,
                    SessionsUpdateContext {
                        unattended_game: None,
                        now: time,
                        configs: Some(&configs),
                        visible_games: Some(&visible_games),
                        uncertain_games: &HashSet::new(),
                        available_sessions: &available_sessions,
                        focused_game: Some("game"),
                        foreground_known: true,
                        game_focus: &game_focus,
                        streamed_game: None,
                    },
                    &mut journal,
                    &mut errors,
                );
            }
            assert!(state.lock().unwrap().matches(AudioState {
                volume: 0.8,
                muted: false,
            }));
            assert!(!sessions["endpoint::session"].controlled());
            assert!(journal.unwrap().records().unwrap().is_empty());
        }
    }

    #[test]
    fn resumed_session_restores_when_disabled_or_game_window_disappears() {
        for window_present in [true, false] {
            let mut journal = Some(AudioRestoreJournal::in_memory());
            let (mut session, state) = resumed_session(true, &mut journal);
            let config = BackgroundMuteGame {
                game_id: "game".into(),
                executable_path: r"C:\Games\game.exe".into(),
                enabled: !window_present,
                delay_seconds: 0,
            };
            let now = Instant::now();
            for time in [now, now + FADE_DURATION] {
                session.update(
                    SessionUpdateContext {
                        now: time,
                        config: Some(&config),
                        focused_game: None,
                        foreground_known: true,
                        game_window_present: window_present,
                        unfocused_since: Some(now),
                        mute_now: false,
                    },
                    &mut journal,
                    &mut ErrorLog::default(),
                );
            }
            assert!(state.lock().unwrap().matches(AudioState {
                volume: 0.8,
                muted: false,
            }));
            assert!(!session.controlled());
            assert!(journal.unwrap().records().unwrap().is_empty());
        }
    }

    #[test]
    fn resumed_partial_fade_reverses_immediately_for_focused_game() {
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let (mut session, state) = resumed_session(false, &mut journal);
        let config = BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 30,
        };
        let now = Instant::now();
        for time in [now, now + FADE_DURATION] {
            session.update(
                SessionUpdateContext {
                    now: time,
                    config: Some(&config),
                    focused_game: Some("game"),
                    foreground_known: true,
                    game_window_present: true,
                    unfocused_since: None,
                    mute_now: false,
                },
                &mut journal,
                &mut ErrorLog::default(),
            );
        }
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false,
        }));
        assert!(!session.controlled());
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn resumed_session_does_not_override_external_changes() {
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let (mut session, state) = resumed_session(true, &mut journal);
        let config = BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 0,
        };
        *state.lock().unwrap() = AudioState {
            volume: 0.5,
            muted: false,
        };
        session.update(
            SessionUpdateContext {
                now: Instant::now(),
                config: Some(&config),
                focused_game: None,
                foreground_known: true,
                game_window_present: true,
                unfocused_since: Some(Instant::now()),
                mute_now: false,
            },
            &mut journal,
            &mut ErrorLog::default(),
        );
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.5,
            muted: false,
        }));
        assert!(!session.controlled());
        assert!(matches!(session.phase, Phase::ExternallyModified));
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn unavailable_control_information_preserves_muted_session_until_recovery() {
        for unavailable in 0..3 {
            let mut journal = Some(AudioRestoreJournal::in_memory());
            let (session, state) = resumed_session(true, &mut journal);
            let mut sessions = HashMap::from([(session.key.identifier.clone(), session)]);
            let configs = [BackgroundMuteGame {
                game_id: "game".into(),
                executable_path: r"C:\Games\game.exe".into(),
                enabled: true,
                delay_seconds: 0,
            }];
            let visible = HashSet::from(["game".to_owned()]);
            let available = HashSet::from(["endpoint::session".to_owned()]);
            let focus = HashMap::new();
            let now = Instant::now();
            let mut errors = ErrorLog::default();
            for time in [now, now + FADE_DURATION * 2] {
                update_sessions(
                    &mut sessions,
                    SessionsUpdateContext {
                        unattended_game: None,
                        now: time,
                        configs: (unavailable != 0).then_some(&configs),
                        visible_games: (unavailable != 1).then_some(&visible),
                        uncertain_games: &HashSet::new(),
                        available_sessions: &available,
                        focused_game: None,
                        foreground_known: unavailable != 2,
                        game_focus: &focus,
                        streamed_game: None,
                    },
                    &mut journal,
                    &mut errors,
                );
            }
            assert!(state.lock().unwrap().matches(AudioState {
                volume: 0.0,
                muted: true,
            }));
            assert_eq!(journal.as_ref().unwrap().records().unwrap().len(), 1);
            for time in [now + FADE_DURATION * 3, now + FADE_DURATION * 4] {
                update_sessions(
                    &mut sessions,
                    SessionsUpdateContext {
                        unattended_game: None,
                        now: time,
                        configs: Some(&configs),
                        visible_games: Some(&visible),
                        uncertain_games: &HashSet::new(),
                        available_sessions: &available,
                        focused_game: Some("game"),
                        foreground_known: true,
                        game_focus: &focus,
                        streamed_game: None,
                    },
                    &mut journal,
                    &mut errors,
                );
            }
            assert!(state.lock().unwrap().matches(AudioState {
                volume: 0.8,
                muted: false,
            }));
            assert!(journal.unwrap().records().unwrap().is_empty());
        }
    }

    #[test]
    fn paused_fades_resume_from_current_volume_without_jumping() {
        for fading_in in [false, true] {
            let mut journal = Some(AudioRestoreJournal::in_memory());
            let (mut session, state) = resumed_session(false, &mut journal);
            let config = BackgroundMuteGame {
                game_id: "game".into(),
                executable_path: r"C:\Games\game.exe".into(),
                enabled: true,
                delay_seconds: 0,
            };
            let now = Instant::now();
            session.phase = if fading_in {
                Phase::FadingIn {
                    started: now - FADE_DURATION,
                    from: 0.0,
                }
            } else {
                Phase::FadingOut {
                    started: now - FADE_DURATION,
                    from: 0.8,
                }
            };
            session.pause_for_information(&mut journal, &mut ErrorLog::default());
            let resumed_at = now + FADE_DURATION * 2;
            session.update(
                SessionUpdateContext {
                    now: resumed_at,
                    config: Some(&config),
                    focused_game: fading_in.then_some("game"),
                    foreground_known: true,
                    game_window_present: true,
                    unfocused_since: Some(now),
                    mute_now: false,
                },
                &mut journal,
                &mut ErrorLog::default(),
            );
            assert!((state.lock().unwrap().volume - 0.4).abs() < 0.0001);
            session.update(
                SessionUpdateContext {
                    now: resumed_at + FADE_DURATION / 2,
                    config: Some(&config),
                    focused_game: fading_in.then_some("game"),
                    foreground_known: true,
                    game_window_present: true,
                    unfocused_since: Some(now),
                    mute_now: false,
                },
                &mut journal,
                &mut ErrorLog::default(),
            );
            let expected = if fading_in { 0.6 } else { 0.2 };
            assert!((state.lock().unwrap().volume - expected).abs() < 0.0001);
        }
    }

    #[test]
    fn external_change_is_respected_while_control_information_is_unavailable() {
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let (mut session, state) = resumed_session(true, &mut journal);
        *state.lock().unwrap() = AudioState {
            volume: 0.5,
            muted: false,
        };
        session.pause_for_information(&mut journal, &mut ErrorLog::default());
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.5,
            muted: false,
        }));
        assert!(matches!(session.phase, Phase::ExternallyModified));
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn release_restores_only_the_sessions_of_the_rerouted_process() {
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let (mut session, state) = test_session();
        session.start_fade_out(*state.lock().unwrap(), Instant::now());
        session.apply_volume(0.0, &mut journal).unwrap();
        session.apply_mute(true, &mut journal).unwrap();
        let mut sessions = HashMap::from([(session.key.identifier.clone(), session)]);
        let mut errors = ErrorLog::default();

        release_sessions(&mut sessions, 2, &mut journal, &mut errors);
        assert!(sessions["endpoint::session"].controlled());
        assert_eq!(journal.as_ref().unwrap().records().unwrap().len(), 1);

        release_sessions(&mut sessions, 1, &mut journal, &mut errors);
        assert!(!sessions["endpoint::session"].controlled());
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false,
        }));
        assert!(journal.as_ref().unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn review_settles_once_its_session_can_be_read_again() {
        let record = AudioRestoreRecord {
            session_identifier: "endpoint::session".into(),
            executable_path: r"C:\Games\game.exe".into(),
            game_id: Some("game".into()),
            original_volume: 0.8,
            original_muted: false,
            last_volume: 0.0,
            last_muted: true,
            pending_volume: None,
            pending_muted: None,
            externally_modified: false,
            manual_review: true,
        };
        let state = |volume, muted| AudioState { volume, muted };
        assert_eq!(
            review_resolution(&record, state(0.8, false)),
            Some(ReviewResolution::Restored)
        );
        assert_eq!(
            review_resolution(&record, state(0.0, true)),
            Some(ReviewResolution::Resume)
        );
        assert_eq!(
            review_resolution(&record, state(0.5, false)),
            Some(ReviewResolution::ChangedByUser)
        );
        let pending = AudioRestoreRecord {
            pending_volume: Some(0.3),
            pending_muted: Some(true),
            ..record.clone()
        };
        assert_eq!(review_resolution(&pending, state(0.3, true)), None);
        assert_eq!(
            review_resolution(&pending, state(0.0, true)),
            Some(ReviewResolution::Resume)
        );
        let incomplete = AudioRestoreRecord {
            pending_volume: Some(0.3),
            ..record
        };
        assert_eq!(review_resolution(&incomplete, state(0.8, false)), None);
    }

    #[test]
    fn recovery_uses_only_completed_state_and_preserves_manual_review() {
        let record = AudioRestoreRecord {
            session_identifier: "endpoint::session".into(),
            executable_path: r"C:\Games\game.exe".into(),
            game_id: Some("game".into()),
            original_volume: 0.8,
            original_muted: false,
            last_volume: 0.4,
            last_muted: false,
            pending_volume: Some(0.0),
            pending_muted: Some(true),
            externally_modified: false,
            manual_review: false,
        };
        assert_eq!(
            recovery_decision(
                &record,
                Some(AudioState {
                    volume: 0.4,
                    muted: false
                })
            ),
            RecoveryDecision::Resume
        );
        assert_eq!(
            recovery_decision(
                &record,
                Some(AudioState {
                    volume: 0.0,
                    muted: true
                })
            ),
            RecoveryDecision::ManualReview
        );
        assert_eq!(
            recovery_decision(&record, None),
            RecoveryDecision::ManualReview
        );
        let mut reviewed = record.clone();
        reviewed.manual_review = true;
        assert_eq!(
            recovery_decision(
                &reviewed,
                Some(AudioState {
                    volume: 0.4,
                    muted: false
                })
            ),
            RecoveryDecision::ManualReview
        );
        reviewed.externally_modified = true;
        assert_eq!(recovery_decision(&reviewed, None), RecoveryDecision::Delete);
        let mut incomplete = record.clone();
        incomplete.pending_muted = None;
        assert_eq!(
            recovery_decision(
                &incomplete,
                Some(AudioState {
                    volume: 0.4,
                    muted: false
                })
            ),
            RecoveryDecision::ManualReview
        );
        let mut restored = record;
        restored.last_volume = 0.8;
        assert_eq!(
            recovery_decision(
                &restored,
                Some(AudioState {
                    volume: 0.8,
                    muted: false
                })
            ),
            RecoveryDecision::Delete
        );
    }

    #[test]
    fn invalidated_audio_reads_require_rebinding() {
        let state = Arc::new(Mutex::new(AudioState {
            volume: 0.8,
            muted: false,
        }));
        let invalid = Arc::new(AtomicBool::new(false));
        let snapshot = test_snapshot(state, Arc::clone(&invalid));
        let session = ManagedSession::new(snapshot, Some("game".into()), None).unwrap();
        invalid.store(true, Ordering::Release);

        assert_eq!(
            session.read_state().unwrap_err().code(),
            AUDCLNT_E_DEVICE_INVALIDATED
        );
        assert!(session.disconnected.load(Ordering::Acquire));
    }

    #[test]
    fn invalidated_audio_writes_require_rebinding() {
        for mute in [false, true] {
            let state = Arc::new(Mutex::new(AudioState {
                volume: 0.8,
                muted: false,
            }));
            let snapshot = test_snapshot_with_write_error(
                Arc::clone(&state),
                Arc::new(AtomicBool::new(false)),
                Some(AUDCLNT_E_DEVICE_INVALIDATED),
            );
            let mut session = ManagedSession::new(snapshot, Some("game".into()), None).unwrap();
            let mut journal = Some(AudioRestoreJournal::in_memory());
            session.start_fade_out(*state.lock().unwrap(), Instant::now());

            let result = if mute {
                session.apply_mute(true, &mut journal)
            } else {
                session.apply_volume(0.4, &mut journal)
            };

            assert!(result.is_err());
            assert!(session.disconnected.load(Ordering::Acquire));
            assert!(session.controlled());
            assert_eq!(journal.unwrap().records().unwrap().len(), 1);
        }
    }

    #[test]
    fn external_change_during_journal_write_prevents_audio_write() {
        for mute in [false, true] {
            let state = Arc::new(Mutex::new(AudioState {
                volume: 0.8,
                muted: false,
            }));
            let changed = AudioState {
                volume: 0.6,
                muted: false,
            };
            let snapshot = test_snapshot_with_read_change(
                Arc::clone(&state),
                Arc::new(AtomicBool::new(false)),
                None,
                Some((2, changed)),
            );
            let mut session = ManagedSession::new(snapshot, Some("game".into()), None).unwrap();
            let mut journal = Some(AudioRestoreJournal::in_memory());
            session.start_fade_out(*state.lock().unwrap(), Instant::now());

            let result = if mute {
                session.apply_mute(true, &mut journal)
            } else {
                session.apply_volume(0.4, &mut journal)
            };

            assert!(result.is_err());
            assert!(state.lock().unwrap().matches(changed));
            assert!(session.collision.load(Ordering::Acquire));
            assert!(session.detect_external_change(
                changed,
                &mut journal,
                &mut ErrorLog::default()
            ));
            assert!(!session.controlled());
            assert!(journal.unwrap().records().unwrap().is_empty());
        }
    }

    #[test]
    fn failed_external_cleanup_suspends_only_affected_session_until_retry_succeeds() {
        let (mut session, state) = test_session();
        let (mut other, other_state) = test_session();
        other.key.identifier = "endpoint::other".into();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let mut errors = ErrorLog::default();
        session.start_fade_out(*state.lock().unwrap(), Instant::now());
        session.apply_volume(0.4, &mut journal).unwrap();
        journal.as_ref().unwrap().execute_batch(
            "CREATE TRIGGER fail_mark BEFORE UPDATE ON audio_restore_journal
             WHEN OLD.session_identifier = 'endpoint::session'
             BEGIN SELECT RAISE(FAIL, 'update failed'); END;
             CREATE TRIGGER fail_delete BEFORE DELETE ON audio_restore_journal
             WHEN OLD.session_identifier = 'endpoint::session'
             BEGIN SELECT RAISE(FAIL, 'delete failed'); END;",
        );
        *state.lock().unwrap() = AudioState {
            volume: 0.6,
            muted: false,
        };
        session.external_change.store(true, Ordering::Release);
        assert!(session.detect_external_change(*state.lock().unwrap(), &mut journal, &mut errors));
        assert!(session.cleanup_pending);
        assert!(session.cleanup_notice);
        assert!(!session.controlled());

        let config = BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 0,
        };
        let now = Instant::now();
        session.update(
            SessionUpdateContext {
                now,
                config: Some(&config),
                focused_game: Some("game"),
                foreground_known: true,
                game_window_present: true,
                unfocused_since: None,
                mute_now: false,
            },
            &mut journal,
            &mut errors,
        );
        assert!(matches!(session.phase, Phase::ExternallyModified));
        session.retry_external_cleanup(&mut journal, &mut errors);
        assert!(session.cleanup_pending);
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.6,
            muted: false,
        }));

        other.start_fade_out(*other_state.lock().unwrap(), now);
        other.apply_volume(0.3, &mut journal).unwrap();
        assert_eq!(other_state.lock().unwrap().volume, 0.3);

        journal
            .as_ref()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_mark; DROP TRIGGER fail_delete;");
        session.retry_external_cleanup(&mut journal, &mut errors);
        assert!(!session.cleanup_pending);
        let records = journal.as_ref().unwrap().records().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].session_identifier, "endpoint::other");

        session.update(
            SessionUpdateContext {
                now,
                config: Some(&config),
                focused_game: Some("game"),
                foreground_known: true,
                game_window_present: true,
                unfocused_since: None,
                mute_now: false,
            },
            &mut journal,
            &mut errors,
        );
        session.start_fade_out(*state.lock().unwrap(), now);
        session.apply_volume(0.2, &mut journal).unwrap();
        let records = journal.unwrap().records().unwrap();
        let new_record = records
            .iter()
            .find(|record| record.session_identifier == "endpoint::session")
            .unwrap();
        assert_eq!(new_record.original_volume, 0.6);
    }

    #[test]
    fn pending_external_cleanup_survives_rebind_and_missing_session() {
        let (mut session, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let mut errors = ErrorLog::default();
        session.start_fade_out(*state.lock().unwrap(), Instant::now());
        session.apply_volume(0.4, &mut journal).unwrap();
        journal.as_ref().unwrap().execute_batch(
            "CREATE TRIGGER fail_delete BEFORE DELETE ON audio_restore_journal
             BEGIN SELECT RAISE(FAIL, 'delete failed'); END;",
        );
        session.external_change.store(true, Ordering::Release);
        assert!(session.detect_external_change(*state.lock().unwrap(), &mut journal, &mut errors));
        assert!(journal.as_ref().unwrap().records().unwrap()[0].externally_modified);
        let replacement = session
            .rebind(
                test_snapshot(Arc::clone(&state), Arc::new(AtomicBool::new(false))),
                &mut journal,
                &mut errors,
            )
            .unwrap();
        assert!(replacement.cleanup_pending);
        assert!(replacement.cleanup_notice);
        let mut sessions = HashMap::from([(replacement.key.identifier.clone(), replacement)]);
        remove_missing_sessions(
            &mut sessions,
            &HashSet::from(["endpoint".to_owned()]),
            &HashSet::new(),
            &HashSet::new(),
            &mut journal,
            &mut errors,
        );
        assert!(sessions["endpoint::session"].cleanup_pending);
        journal
            .as_ref()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_delete;");
        let session = sessions.get_mut("endpoint::session").unwrap();
        session.retry_external_cleanup(&mut journal, &mut errors);
        assert!(!session.cleanup_pending);
        assert!(journal.as_ref().unwrap().records().unwrap().is_empty());
        session.cleanup_notice = false;
        remove_missing_sessions(
            &mut sessions,
            &HashSet::from(["endpoint".to_owned()]),
            &HashSet::new(),
            &HashSet::new(),
            &mut journal,
            &mut errors,
        );
        assert!(sessions.is_empty());
    }

    #[test]
    fn deletion_clears_external_record_even_if_marking_fails() {
        let (mut session, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        session.start_fade_out(*state.lock().unwrap(), Instant::now());
        session.apply_volume(0.4, &mut journal).unwrap();
        journal.as_ref().unwrap().execute_batch(
            "CREATE TRIGGER fail_mark BEFORE UPDATE ON audio_restore_journal
             BEGIN SELECT RAISE(FAIL, 'update failed'); END;",
        );
        session.external_change.store(true, Ordering::Release);
        assert!(session.detect_external_change(
            *state.lock().unwrap(),
            &mut journal,
            &mut ErrorLog::default()
        ));
        assert!(!session.cleanup_pending);
        assert!(!session.cleanup_notice);
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn missing_session_retains_failed_external_cleanup_for_retry() {
        let (mut session, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        session.start_fade_out(*state.lock().unwrap(), Instant::now());
        session.apply_volume(0.4, &mut journal).unwrap();
        journal.as_ref().unwrap().execute_batch(
            "CREATE TRIGGER fail_delete BEFORE DELETE ON audio_restore_journal
             BEGIN SELECT RAISE(FAIL, 'delete failed'); END;",
        );
        session.external_change.store(true, Ordering::Release);
        let mut sessions = HashMap::from([(session.key.identifier.clone(), session)]);
        remove_missing_sessions(
            &mut sessions,
            &HashSet::from(["endpoint".to_owned()]),
            &HashSet::new(),
            &HashSet::new(),
            &mut journal,
            &mut ErrorLog::default(),
        );
        assert!(sessions["endpoint::session"].cleanup_pending);
        assert!(sessions["endpoint::session"].cleanup_notice);
    }

    #[test]
    fn missing_recovery_session_requires_manual_review() {
        let (mut original, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        original.start_fade_out(*state.lock().unwrap(), Instant::now());
        original.apply_volume(0.4, &mut journal).unwrap();
        let record = journal.as_ref().unwrap().records().unwrap().remove(0);
        let snapshot = test_snapshot(Arc::clone(&state), Arc::new(AtomicBool::new(false)));
        let recovery = ManagedSession::new(snapshot, Some("game".into()), Some(&record)).unwrap();
        let mut sessions = HashMap::from([(recovery.key.identifier.clone(), recovery)]);

        let pending = remove_missing_sessions(
            &mut sessions,
            &HashSet::from(["endpoint".to_owned()]),
            &HashSet::new(),
            &HashSet::new(),
            &mut journal,
            &mut ErrorLog::default(),
        );
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].session_identifier, "endpoint::session");
        assert!(sessions.is_empty());
        assert_eq!(journal.unwrap().records().unwrap().len(), 1);
    }

    #[test]
    fn failed_restore_is_retried_before_new_background_mute() {
        let (mut session, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let mut errors = ErrorLog::default();
        let now = Instant::now();
        let config = BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 0,
        };
        session.start_fade_out(*state.lock().unwrap(), now);
        session.apply_volume(0.4, &mut journal).unwrap();
        session.phase = Phase::FadingIn {
            started: now,
            from: 0.4,
        };
        let saved_journal = journal.take().unwrap();
        session.update(
            SessionUpdateContext {
                now: now + Duration::from_millis(500),
                config: Some(&config),
                focused_game: Some("game"),
                foreground_known: true,
                game_window_present: true,
                unfocused_since: None,
                mute_now: false,
            },
            &mut journal,
            &mut errors,
        );
        assert!(session.restore_failed);
        assert!(session.restore_notice);
        journal = Some(saved_journal);
        session.update(
            SessionUpdateContext {
                now: now + Duration::from_millis(500),
                config: Some(&config),
                focused_game: None,
                foreground_known: true,
                game_window_present: true,
                unfocused_since: Some(now),
                mute_now: false,
            },
            &mut journal,
            &mut errors,
        );
        assert!(matches!(session.phase, Phase::FadingIn { .. }));
        assert!((state.lock().unwrap().volume - 0.6).abs() < 0.0001);
    }

    #[test]
    fn external_notifications_during_writes_report_collisions() {
        let (session, _) = test_session();
        unsafe {
            session
                .events
                .OnSimpleVolumeChanged(0.5, false, std::ptr::null())
                .unwrap();
        }
        assert!(session.external_change.swap(false, Ordering::AcqRel));
        assert!(!session.collision.load(Ordering::Acquire));

        {
            let _writing = AudioWriteGuard::new(Arc::clone(&session.writing));
            unsafe {
                session
                    .events
                    .OnSimpleVolumeChanged(0.5, false, &PRIMULA_AUDIO_EVENT_CONTEXT)
                    .unwrap();
            }
            assert!(!session.external_change.load(Ordering::Acquire));
            assert!(!session.collision.load(Ordering::Acquire));
            unsafe {
                session
                    .events
                    .OnSimpleVolumeChanged(0.5, false, std::ptr::null())
                    .unwrap();
            }
        }
        assert!(session.external_change.load(Ordering::Acquire));
        assert!(session.collision.load(Ordering::Acquire));
        assert!(!session.writing.load(Ordering::Acquire));
    }

    #[test]
    fn disconnected_session_rebinds_and_restores_using_new_interface() {
        let (mut session, old_state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        session.start_fade_out(*old_state.lock().unwrap(), Instant::now());
        session.apply_volume(0.0, &mut journal).unwrap();
        session.apply_mute(true, &mut journal).unwrap();
        unsafe {
            session
                .events
                .OnSessionDisconnected(DisconnectReasonDeviceRemoval)
                .unwrap();
        }
        assert!(session.disconnected.load(Ordering::Acquire));
        let new_state = Arc::new(Mutex::new(*old_state.lock().unwrap()));
        let snapshot = test_snapshot(Arc::clone(&new_state), Arc::new(AtomicBool::new(false)));

        let mut replacement = session
            .rebind(snapshot, &mut journal, &mut ErrorLog::default())
            .unwrap();
        assert!(!replacement.disconnected.load(Ordering::Acquire));
        assert!(replacement.controlled());
        replacement.finish_restore(&mut journal).unwrap();

        assert!(new_state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false
        }));
        assert!(old_state.lock().unwrap().matches(AudioState {
            volume: 0.0,
            muted: true
        }));
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn rebind_preserves_changed_audio_instead_of_restoring_stale_baseline() {
        let (mut session, old_state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        session.start_fade_out(*old_state.lock().unwrap(), Instant::now());
        session.apply_volume(0.0, &mut journal).unwrap();
        session.apply_mute(true, &mut journal).unwrap();
        let new_state = Arc::new(Mutex::new(AudioState {
            volume: 0.42,
            muted: false,
        }));
        let snapshot = test_snapshot(Arc::clone(&new_state), Arc::new(AtomicBool::new(false)));

        let mut replacement = session
            .rebind(snapshot, &mut journal, &mut ErrorLog::default())
            .unwrap();
        missing_window_update(&mut replacement, &mut journal);

        assert!(!replacement.controlled());
        assert!(new_state.lock().unwrap().matches(AudioState {
            volume: 0.42,
            muted: false
        }));
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn rebind_respects_external_notification_when_values_match() {
        let (mut session, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        session.start_fade_out(*state.lock().unwrap(), Instant::now());
        session.apply_volume(0.4, &mut journal).unwrap();
        session.external_change.store(true, Ordering::Release);
        let new_state = Arc::new(Mutex::new(*state.lock().unwrap()));
        let snapshot = test_snapshot(Arc::clone(&new_state), Arc::new(AtomicBool::new(false)));

        let replacement = session
            .rebind(snapshot, &mut journal, &mut ErrorLog::default())
            .unwrap();

        assert!(!replacement.controlled());
        assert!(new_state.lock().unwrap().matches(AudioState {
            volume: 0.4,
            muted: false
        }));
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    fn missing_window_update(
        session: &mut ManagedSession,
        journal: &mut Option<AudioRestoreJournal>,
    ) {
        let config = BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 5,
        };
        session.update(
            SessionUpdateContext {
                now: Instant::now(),
                config: Some(&config),
                focused_game: None,
                foreground_known: true,
                game_window_present: false,
                unfocused_since: Some(Instant::now() - Duration::from_secs(30)),
                mute_now: false,
            },
            journal,
            &mut ErrorLog::default(),
        );
    }

    #[test]
    fn failed_recovery_does_not_block_other_sessions() {
        let recovery_state = Arc::new(Mutex::new(AudioState {
            volume: 0.4,
            muted: false,
        }));
        let mut snapshot = test_snapshot_with_write_error(
            Arc::clone(&recovery_state),
            Arc::new(AtomicBool::new(false)),
            Some(HRESULT(0x80004005_u32 as i32)),
        );
        snapshot.key.identifier = "endpoint::recovering".into();
        snapshot.game_id = Some("recovering".into());
        let record = AudioRestoreRecord {
            session_identifier: snapshot.key.identifier.clone(),
            executable_path: snapshot.key.executable_path.clone(),
            game_id: snapshot.game_id.clone(),
            original_volume: 0.8,
            original_muted: false,
            last_volume: 0.4,
            last_muted: false,
            pending_volume: None,
            pending_muted: None,
            externally_modified: false,
            manual_review: false,
        };
        let mut recovery =
            ManagedSession::new(snapshot, Some("recovering".into()), Some(&record)).unwrap();
        let now = Instant::now();
        recovery.phase = Phase::FadingIn {
            started: now - FADE_DURATION,
            from: 0.4,
        };
        let (session, state) = test_session();
        let mut sessions = HashMap::from([
            (recovery.key.identifier.clone(), recovery),
            (session.key.identifier.clone(), session),
        ]);
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let configs = [BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 0,
        }];
        let visible_games = HashSet::from(["game".to_owned(), "recovering".to_owned()]);
        let available_sessions = HashSet::from([
            "endpoint::recovering".to_owned(),
            "endpoint::session".to_owned(),
        ]);
        let game_focus = HashMap::from([(
            "game".to_owned(),
            GameFocus {
                focused: false,
                unfocused_since: Some(now),
                ..Default::default()
            },
        )]);
        let mut errors = ErrorLog::default();

        let halfway = now + FADE_DURATION / 2;
        for time in [now, halfway, now + FADE_DURATION] {
            update_sessions(
                &mut sessions,
                SessionsUpdateContext {
                    unattended_game: None,
                    now: time,
                    configs: Some(&configs),
                    visible_games: Some(&visible_games),
                    uncertain_games: &HashSet::new(),
                    available_sessions: &available_sessions,
                    focused_game: None,
                    foreground_known: true,
                    game_focus: &game_focus,
                    streamed_game: None,
                },
                &mut journal,
                &mut errors,
            );
            if time == halfway {
                assert!(state.lock().unwrap().matches(AudioState {
                    volume: 0.4,
                    muted: false,
                }));
            }
        }

        assert!(sessions["endpoint::recovering"].resumed_from_journal);
        assert!(
            !sessions["endpoint::recovering"]
                .disconnected
                .load(Ordering::Acquire)
        );
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.0,
            muted: true,
        }));
        assert_eq!(journal.as_ref().unwrap().records().unwrap().len(), 2);

        let foreground = now + FADE_DURATION + Duration::from_millis(100);
        for time in [foreground, foreground + FADE_DURATION] {
            update_sessions(
                &mut sessions,
                SessionsUpdateContext {
                    unattended_game: None,
                    now: time,
                    configs: Some(&configs),
                    visible_games: Some(&visible_games),
                    uncertain_games: &HashSet::new(),
                    available_sessions: &available_sessions,
                    focused_game: Some("game"),
                    foreground_known: true,
                    game_focus: &game_focus,
                    streamed_game: None,
                },
                &mut journal,
                &mut errors,
            );
        }

        assert!(sessions["endpoint::recovering"].resumed_from_journal);
        assert!(!sessions["endpoint::session"].controlled());
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false,
        }));
        assert_eq!(journal.unwrap().records().unwrap().len(), 1);
    }

    #[test]
    fn incomplete_enumeration_updates_only_observed_sessions() {
        let (mut observed, observed_state) = test_session();
        let (mut unobserved, unobserved_state) = test_session();
        unobserved.key.identifier = "endpoint::unobserved".into();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        for (session, state) in [
            (&mut observed, &observed_state),
            (&mut unobserved, &unobserved_state),
        ] {
            session.start_fade_out(*state.lock().unwrap(), Instant::now());
            session.apply_volume(0.0, &mut journal).unwrap();
            session.apply_mute(true, &mut journal).unwrap();
            session.phase = Phase::Muted;
        }
        let mut sessions = HashMap::from([
            (observed.key.identifier.clone(), observed),
            (unobserved.key.identifier.clone(), unobserved),
        ]);
        let configs = [BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 0,
        }];
        let available_sessions = HashSet::from(["endpoint::session".to_owned()]);
        let visible_games = HashSet::from(["game".to_owned()]);
        let game_focus = HashMap::new();
        let mut errors = ErrorLog::default();
        let now = Instant::now();
        remove_missing_sessions(
            &mut sessions,
            &HashSet::new(),
            &available_sessions,
            &HashSet::new(),
            &mut journal,
            &mut errors,
        );
        for time in [now, now + FADE_DURATION] {
            update_sessions(
                &mut sessions,
                SessionsUpdateContext {
                    unattended_game: None,
                    now: time,
                    configs: Some(&configs),
                    visible_games: Some(&visible_games),
                    uncertain_games: &HashSet::new(),
                    available_sessions: &available_sessions,
                    focused_game: Some("game"),
                    foreground_known: true,
                    game_focus: &game_focus,
                    streamed_game: None,
                },
                &mut journal,
                &mut errors,
            );
        }

        assert!(observed_state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false,
        }));
        assert!(unobserved_state.lock().unwrap().matches(AudioState {
            volume: 0.0,
            muted: true,
        }));
        assert!(sessions.contains_key("endpoint::unobserved"));
        assert_eq!(journal.unwrap().records().unwrap().len(), 1);
    }

    #[test]
    fn external_change_in_background_remains_suspended() {
        let (mut session, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let config = BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 0,
        };
        let now = Instant::now();
        session.external_change.store(true, Ordering::Release);
        for time in [now, now + FADE_DURATION] {
            session.update(
                SessionUpdateContext {
                    now: time,
                    config: Some(&config),
                    focused_game: None,
                    foreground_known: true,
                    game_window_present: true,
                    unfocused_since: Some(now),
                    mute_now: false,
                },
                &mut journal,
                &mut ErrorLog::default(),
            );
        }

        assert!(matches!(session.phase, Phase::ExternallyModified));
        assert!(!session.controlled());
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false,
        }));
    }

    #[test]
    fn window_disappearance_restores_muted_session_immediately() {
        let (mut session, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        session.start_fade_out(*state.lock().unwrap(), Instant::now());
        session.apply_volume(0.0, &mut journal).unwrap();
        session.apply_mute(true, &mut journal).unwrap();

        missing_window_update(&mut session, &mut journal);

        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false
        }));
        assert!(!session.controlled());
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn window_disappearance_preserves_external_changes() {
        let (mut session, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        session.start_fade_out(*state.lock().unwrap(), Instant::now());
        session.apply_volume(0.4, &mut journal).unwrap();
        *state.lock().unwrap() = AudioState {
            volume: 0.6,
            muted: false,
        };
        session.external_change.store(true, Ordering::Release);

        missing_window_update(&mut session, &mut journal);

        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.6,
            muted: false
        }));
        assert!(!session.controlled());
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn window_disappearance_prevents_new_mute_after_delay() {
        let (mut session, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());

        missing_window_update(&mut session, &mut journal);

        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false
        }));
        assert!(!session.controlled());
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn window_disappearance_preserves_record_when_restoration_fails() {
        let (mut session, state) = test_session();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        session.start_fade_out(*state.lock().unwrap(), Instant::now());
        session.apply_volume(0.0, &mut journal).unwrap();
        session.apply_mute(true, &mut journal).unwrap();
        let saved_journal = journal.take().unwrap();

        missing_window_update(&mut session, &mut journal);

        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.0,
            muted: true
        }));
        assert!(session.controlled());
        assert_eq!(saved_journal.records().unwrap().len(), 1);
    }

    #[test]
    fn missing_sessions_are_restored_only_after_their_endpoint_is_enumerated() {
        let (mut first, first_state) = test_session();
        let (mut second, second_state) = test_session();
        first.key.endpoint_id = "first".into();
        first.key.identifier = "first::session".into();
        second.key.endpoint_id = "second".into();
        second.key.identifier = "second::session".into();
        let mut journal = Some(AudioRestoreJournal::in_memory());
        for (session, state) in [(&mut first, &first_state), (&mut second, &second_state)] {
            session.start_fade_out(*state.lock().unwrap(), Instant::now());
            session.apply_volume(0.0, &mut journal).unwrap();
            session.apply_mute(true, &mut journal).unwrap();
        }
        let mut sessions = HashMap::from([
            (first.key.identifier.clone(), first),
            (second.key.identifier.clone(), second),
        ]);
        let mut errors = ErrorLog::default();
        remove_missing_sessions(
            &mut sessions,
            &HashSet::from(["first".to_owned()]),
            &HashSet::new(),
            &HashSet::new(),
            &mut journal,
            &mut errors,
        );
        assert!(first_state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false
        }));
        assert!(second_state.lock().unwrap().matches(AudioState {
            volume: 0.0,
            muted: true
        }));
        assert!(sessions.contains_key("second::session"));
        assert_eq!(journal.as_ref().unwrap().records().unwrap().len(), 1);

        remove_missing_sessions(
            &mut sessions,
            &HashSet::from(["second".to_owned()]),
            &HashSet::from(["second::session".to_owned()]),
            &HashSet::new(),
            &mut journal,
            &mut errors,
        );
        assert!(sessions.contains_key("second::session"));

        remove_missing_sessions(
            &mut sessions,
            &HashSet::from(["second".to_owned()]),
            &HashSet::new(),
            &HashSet::new(),
            &mut journal,
            &mut errors,
        );
        assert!(second_state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false
        }));
        assert!(sessions.is_empty());
        assert!(journal.unwrap().records().unwrap().is_empty());
    }

    #[test]
    fn fade_reverses_from_the_current_volume() {
        let current = fade_value(0.8, 0.0, Duration::from_millis(400));
        assert!((current - 0.48).abs() < 0.0001);
        assert_eq!(fade_value(current, 0.8, Duration::ZERO), current);
        assert!((fade_value(current, 0.8, FADE_DURATION) - 0.8).abs() < 0.0001);
    }

    #[test]
    fn restore_state_matching_requires_volume_and_mute_to_match() {
        let expected = AudioState {
            volume: 0.5,
            muted: true,
        };
        assert!(expected.matches(AudioState {
            volume: 0.50001,
            muted: true,
        }));
        assert!(!expected.matches(AudioState {
            volume: 0.5,
            muted: false,
        }));
        assert!(!expected.matches(AudioState {
            volume: 0.51,
            muted: true,
        }));
    }

    #[test]
    fn pending_delay_only_expires_after_continuous_unfocused_time() {
        let unfocused_since = Instant::now();
        assert!(!delay_elapsed(
            None,
            unfocused_since + Duration::from_secs(10),
            5
        ));
        assert!(!delay_elapsed(
            Some(unfocused_since),
            unfocused_since + Duration::from_millis(4999),
            5
        ));
        assert!(delay_elapsed(
            Some(unfocused_since),
            unfocused_since + Duration::from_secs(5),
            5
        ));
    }

    #[test]
    fn focus_updates_preserve_independent_unfocused_times() {
        let now = Instant::now();
        let visible = HashSet::from(["first".to_owned(), "second".to_owned()]);
        let mut focus = HashMap::new();

        update_game_focus(&mut focus, &visible, Some("first"), None, now);
        assert!(focus["first"].focused);
        assert_eq!(focus["first"].unfocused_since, None);
        assert_eq!(focus["second"].unfocused_since, Some(now));

        let later = now + Duration::from_secs(2);
        update_game_focus(&mut focus, &visible, Some("first"), None, later);
        assert_eq!(focus["second"].unfocused_since, Some(now));

        update_game_focus(&mut focus, &visible, Some("second"), None, later);
        assert_eq!(focus["first"].unfocused_since, Some(later));
        assert!(focus["second"].focused);
        assert_eq!(focus["second"].unfocused_since, None);

        let last = later + Duration::from_secs(1);
        update_game_focus(&mut focus, &visible, None, None, last);
        assert_eq!(focus["first"].unfocused_since, Some(later));
        assert_eq!(focus["second"].unfocused_since, Some(last));
    }

    #[test]
    fn streamed_game_counts_as_focused_and_is_marked_when_its_stream_ends_in_the_background() {
        let now = Instant::now();
        let visible = HashSet::from(["streamed".to_owned(), "other".to_owned()]);
        let mut focus = HashMap::new();

        update_game_focus(&mut focus, &visible, Some("other"), None, now);
        assert_eq!(focus["streamed"].unfocused_since, Some(now));
        assert!(!focus["streamed"].stream_ended);

        let streaming = now + Duration::from_secs(10);
        update_game_focus(
            &mut focus,
            &visible,
            Some("other"),
            Some("streamed"),
            streaming,
        );
        assert!(focus["streamed"].focused);
        assert_eq!(focus["streamed"].unfocused_since, None);
        assert!(focus["other"].focused);

        let ended = streaming + Duration::from_secs(10);
        update_game_focus(&mut focus, &visible, Some("other"), None, ended);
        assert_eq!(focus["streamed"].unfocused_since, Some(ended));
        assert!(focus["streamed"].stream_ended);
        assert!(!focus["other"].stream_ended);

        // Focusing the game on the PC clears the mark, and losing focus later waits for the delay.
        let focused = ended + Duration::from_secs(1);
        update_game_focus(&mut focus, &visible, Some("streamed"), None, focused);
        update_game_focus(&mut focus, &visible, Some("other"), None, focused);
        assert!(!focus["streamed"].stream_ended);

        // A stream that ends while the game is in the foreground leaves it focused.
        update_game_focus(
            &mut focus,
            &visible,
            Some("streamed"),
            Some("streamed"),
            focused,
        );
        update_game_focus(&mut focus, &visible, Some("streamed"), None, focused);
        assert!(focus["streamed"].focused);
        assert!(!focus["streamed"].stream_ended);
    }

    #[test]
    fn streamed_game_is_restored_and_muted_at_once_when_its_stream_ends_in_the_background() {
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let (session, state) = resumed_session(true, &mut journal);
        let mut sessions = HashMap::from([(session.key.identifier.clone(), session)]);
        // Longer than the test, so only the stream end can mute the game.
        let configs = [BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 30,
        }];
        let visible_games = HashSet::from(["game".to_owned()]);
        let available_sessions = HashSet::from(["endpoint::session".to_owned()]);
        let now = Instant::now();
        let mut game_focus = HashMap::new();
        let mut errors = ErrorLog::default();
        let mut update = |time: Instant, streamed_game: Option<&str>| {
            update_game_focus(&mut game_focus, &visible_games, None, streamed_game, time);
            update_sessions(
                &mut sessions,
                SessionsUpdateContext {
                    unattended_game: None,
                    now: time,
                    configs: Some(&configs),
                    visible_games: Some(&visible_games),
                    uncertain_games: &HashSet::new(),
                    available_sessions: &available_sessions,
                    focused_game: None,
                    foreground_known: true,
                    game_focus: &game_focus,
                    streamed_game,
                },
                &mut journal,
                &mut errors,
            );
        };

        for time in [now, now + FADE_DURATION, now + FADE_DURATION * 3] {
            update(time, Some("game"));
        }
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false,
        }));

        // Muted in the same update, without fading.
        update(now + FADE_DURATION * 4, None);
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.0,
            muted: true,
        }));

        // Restored to the volume before background muting once streamed again.
        for time in [now + FADE_DURATION * 5, now + FADE_DURATION * 7] {
            update(time, Some("game"));
        }
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false,
        }));
    }

    #[test]
    fn unattended_game_is_muted_in_the_foreground_until_someone_uses_the_pc() {
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let (session, state) = resumed_session(true, &mut journal);
        let mut sessions = HashMap::from([(session.key.identifier.clone(), session)]);
        // Background muting is off, so only the unattended game's own rule can mute it.
        let configs = [BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: false,
            delay_seconds: 30,
        }];
        let visible_games = HashSet::from(["game".to_owned()]);
        let available_sessions = HashSet::from(["endpoint::session".to_owned()]);
        let now = Instant::now();
        let mut game_focus = HashMap::new();
        let mut errors = ErrorLog::default();
        let mut update = |seconds: u64, unattended_game: Option<&str>, foreground_known: bool| {
            let time = now + Duration::from_secs(seconds);
            update_game_focus(&mut game_focus, &visible_games, Some("game"), None, time);
            update_sessions(
                &mut sessions,
                SessionsUpdateContext {
                    now: time,
                    configs: Some(&configs),
                    visible_games: Some(&visible_games),
                    uncertain_games: &HashSet::new(),
                    available_sessions: &available_sessions,
                    focused_game: foreground_known.then_some("game"),
                    foreground_known,
                    game_focus: &game_focus,
                    streamed_game: None,
                    unattended_game,
                },
                &mut journal,
                &mut errors,
            );
        };
        let audible = AudioState {
            volume: 0.8,
            muted: false,
        };
        let silent = AudioState {
            volume: 0.0,
            muted: true,
        };
        for seconds in [0, 1, 3] {
            update(seconds, None, true);
        }
        assert!(state.lock().unwrap().matches(audible));

        // Muted in the same update, even where the foreground window cannot be read.
        update(4, Some("game"), false);
        assert!(state.lock().unwrap().matches(silent));
        update(60, Some("game"), true);
        assert!(state.lock().unwrap().matches(silent));

        for seconds in [61, 63] {
            update(seconds, None, true);
        }
        assert!(state.lock().unwrap().matches(audible));
    }

    #[test]
    fn focus_updates_forget_games_when_their_windows_disappear() {
        let now = Instant::now();
        let mut focus = HashMap::new();
        let mut visible = HashSet::from(["first".to_owned(), "second".to_owned()]);
        update_game_focus(&mut focus, &visible, None, None, now);

        visible.remove("first");
        let later = now + Duration::from_secs(1);
        update_game_focus(&mut focus, &visible, None, None, later);
        assert!(!focus.contains_key("first"));
        assert_eq!(focus["second"].unfocused_since, Some(now));

        visible.insert("first".to_owned());
        update_game_focus(&mut focus, &visible, None, None, later);
        assert_eq!(focus["first"].unfocused_since, Some(later));
    }

    #[test]
    fn muted_or_zero_volume_sessions_are_not_taken_over() {
        assert!(should_fade_out(AudioState {
            volume: 0.5,
            muted: false,
        }));
        assert!(!should_fade_out(AudioState {
            volume: 0.5,
            muted: true,
        }));
        assert!(!should_fade_out(AudioState {
            volume: 0.0,
            muted: false,
        }));
    }

    #[test]
    fn external_notifications_cancel_even_when_values_match() {
        let state = AudioState {
            volume: 0.5,
            muted: false,
        };
        assert!(external_change_detected(true, state, state, None));
        assert!(external_change_detected(
            false,
            AudioState {
                volume: 0.6,
                muted: false,
            },
            state,
            None
        ));
        assert!(!external_change_detected(false, state, state, None));
    }

    #[test]
    fn background_external_changes_suspend_until_the_game_is_foreground() {
        assert!(should_suspend_after_external_change(true, false, true));
        assert!(should_suspend_after_external_change(true, false, false));
        assert!(!should_suspend_after_external_change(true, true, true));
        assert!(!should_suspend_after_external_change(false, false, true));
    }

    #[test]
    fn inaccessible_foreground_is_known_only_when_its_name_excludes_registered_games() {
        let configs = [BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 0,
        }];
        let configs = AudioGames::new(configs.to_vec()).unwrap();
        assert_eq!(
            identify_foreground_game(&configs, Err(ExecutablePathError::AccessDenied), || {
                Ok("unrelated.exe".into())
            })
            .unwrap(),
            None
        );
        assert!(
            identify_foreground_game(&configs, Err(ExecutablePathError::AccessDenied), || {
                Ok("GAME.EXE".into())
            })
            .is_err()
        );
        assert!(
            identify_foreground_game(&configs, Err(ExecutablePathError::AccessDenied), || {
                Err("process snapshot failed".into())
            })
            .is_err()
        );
        assert!(
            identify_foreground_game(&configs, Err(ExecutablePathError::Unknown), || {
                Ok(String::new())
            })
            .is_err()
        );
        assert!(
            identify_foreground_game(
                &configs,
                Err(ExecutablePathError::ProcessUnavailable),
                || {
                    panic!("An exited process must not be identified by its potentially reused ID")
                }
            )
            .is_err()
        );
        assert_eq!(
            identify_foreground_game(&configs, Ok(r"c:\games\GAME.exe".into()), || {
                panic!("Known paths should not require process lookup")
            })
            .unwrap()
            .as_deref(),
            Some("game")
        );
    }

    #[test]
    fn foreground_process_name_lookup_is_bounded_and_retried() {
        let mut cache = None;
        let now = Instant::now();
        let processes = || {
            Ok(vec![ProcessInfo {
                id: 1,
                parent_id: 0,
                name: "unrelated.exe".into(),
            }])
        };
        assert_eq!(
            cached_foreground_process_name(&mut cache, 1, now, processes).unwrap(),
            "unrelated.exe"
        );
        assert_eq!(
            cached_foreground_process_name(&mut cache, 1, now, || {
                panic!("A fresh cached name should be reused")
            })
            .unwrap(),
            "unrelated.exe"
        );
        assert!(
            cached_foreground_process_name(&mut cache, 2, now, processes).is_err(),
            "A different or missing PID must not reuse the cached name"
        );
        assert!(
            cached_foreground_process_name(
                &mut cache,
                1,
                now + super::SESSION_REFRESH_INTERVAL,
                || { Err("process snapshot failed".into()) }
            )
            .is_err()
        );
        assert_eq!(
            cached_foreground_process_name(
                &mut cache,
                1,
                now + super::SESSION_REFRESH_INTERVAL * 2,
                processes
            )
            .unwrap(),
            "unrelated.exe"
        );
    }

    #[test]
    fn unrelated_inaccessible_foreground_does_not_suspend_background_muting() {
        let configs = [BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 0,
        }];
        let lookup = AudioGames::new(configs.to_vec()).unwrap();
        let (session, state) = test_session();
        let mut sessions = HashMap::from([(session.key.identifier.clone(), session)]);
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let mut errors = ErrorLog::default();
        let now = Instant::now();
        let visible = HashSet::from(["game".to_owned()]);
        let available = HashSet::from(["endpoint::session".to_owned()]);
        let focus = HashMap::from([(
            "game".to_owned(),
            GameFocus {
                focused: false,
                unfocused_since: Some(now),
                ..Default::default()
            },
        )]);
        let foreground =
            identify_foreground_game(&lookup, Err(ExecutablePathError::AccessDenied), || {
                Ok("unrelated.exe".into())
            });
        for time in [now, now + FADE_DURATION] {
            update_sessions(
                &mut sessions,
                SessionsUpdateContext {
                    unattended_game: None,
                    now: time,
                    configs: Some(&configs),
                    visible_games: Some(&visible),
                    uncertain_games: &HashSet::new(),
                    available_sessions: &available,
                    focused_game: foreground.as_ref().ok().and_then(Option::as_deref),
                    foreground_known: foreground.is_ok(),
                    game_focus: &focus,
                    streamed_game: None,
                },
                &mut journal,
                &mut errors,
            );
        }
        assert!(state.lock().unwrap().matches(AudioState {
            volume: 0.0,
            muted: true,
        }));
    }

    #[test]
    fn games_without_visible_windows_are_not_considered_open() {
        let configs = [
            BackgroundMuteGame {
                game_id: "game".to_owned(),
                executable_path: r"C:\Games\game.exe".to_owned(),
                enabled: true,
                delay_seconds: 5,
            },
            BackgroundMuteGame {
                game_id: "other".to_owned(),
                executable_path: r"C:\Games\other.exe".to_owned(),
                enabled: true,
                delay_seconds: 5,
            },
        ];
        let windows = [WindowInfo {
            title: "Game".to_owned(),
            exe_name: Some("game.exe".to_owned()),
            exe_path: Some(r"c:\games\GAME.exe".to_owned()),
            exe_path_error: None,
            last_active: None,
            process_id: 1,
            window_id: 1,
        }];

        let lookup = AudioGames::new(configs.to_vec()).unwrap();
        let visibility = game_window_visibility(&lookup, &windows, &[], |_| {
            panic!("Known paths should not require process lookup")
        })
        .unwrap();
        assert_eq!(visibility.visible, HashSet::from(["game".to_owned()]));
        assert!(visibility.uncertain.is_empty());
    }

    #[test]
    fn processes_started_by_a_configured_games_launcher_belong_to_it() {
        let configs = [BackgroundMuteGame {
            game_id: "game".to_owned(),
            executable_path: r"C:\Games\launcher.exe".to_owned(),
            enabled: true,
            delay_seconds: 5,
        }];
        let lookup = AudioGames::new(configs.to_vec()).unwrap();
        let current = std::process::id();
        let created = process_creation_time(current).unwrap();
        let launched = LaunchedProcesses::new([(current, "game", created)]);
        assert_eq!(
            lookup.launched_game(&launched, current),
            Some("game".to_owned())
        );
        let reused = LaunchedProcesses::new([(current, "game", created + 1)]);
        assert_eq!(lookup.launched_game(&reused, current), None);
        let unconfigured = LaunchedProcesses::new([(current, "other", created)]);
        assert_eq!(lookup.launched_game(&unconfigured, current), None);

        let window = |process_id: u32| WindowInfo {
            title: "Game".to_owned(),
            exe_name: Some("game-Shipping.exe".to_owned()),
            exe_path: Some(r"C:\Games\Binaries\game-Shipping.exe".to_owned()),
            exe_path_error: None,
            last_active: None,
            process_id,
            window_id: process_id as usize,
        };
        let mut visibility = GameWindowVisibility {
            visible: HashSet::new(),
            uncertain: HashSet::from(["game".to_owned()]),
        };
        add_launched_windows(&mut visibility, &[window(1), window(2)], |process_id| {
            (process_id == 2).then(|| "game".to_owned())
        });
        assert_eq!(visibility.visible, HashSet::from(["game".to_owned()]));
        assert!(visibility.uncertain.is_empty());
    }

    #[test]
    fn inaccessible_window_only_makes_matching_game_names_uncertain() {
        let configs = [
            BackgroundMuteGame {
                game_id: "game".into(),
                executable_path: r"C:\Games\game.exe".into(),
                enabled: true,
                delay_seconds: 0,
            },
            BackgroundMuteGame {
                game_id: "same-name".into(),
                executable_path: r"C:\Library\game.exe".into(),
                enabled: true,
                delay_seconds: 0,
            },
            BackgroundMuteGame {
                game_id: "other".into(),
                executable_path: r"C:\Games\other.exe".into(),
                enabled: true,
                delay_seconds: 0,
            },
        ];
        let windows = [
            WindowInfo {
                title: "Unknown".into(),
                exe_name: None,
                exe_path: None,
                exe_path_error: Some(ExecutablePathError::AccessDenied),
                last_active: None,
                process_id: 1,
                window_id: 1,
            },
            WindowInfo {
                title: "Other".into(),
                exe_name: Some("other.exe".into()),
                exe_path: Some(r"C:\Games\other.exe".into()),
                exe_path_error: None,
                last_active: None,
                process_id: 2,
                window_id: 2,
            },
            WindowInfo {
                title: "Unrelated".into(),
                exe_name: None,
                exe_path: None,
                exe_path_error: Some(ExecutablePathError::AccessDenied),
                last_active: None,
                process_id: 3,
                window_id: 3,
            },
        ];
        let processes = [
            ProcessInfo {
                id: 1,
                parent_id: 0,
                name: "GAME.EXE".into(),
            },
            ProcessInfo {
                id: 3,
                parent_id: 0,
                name: "unrelated.exe".into(),
            },
        ];
        let lookup = AudioGames::new(configs.to_vec()).unwrap();
        let visibility = game_window_visibility(&lookup, &windows, &processes, |_| {
            panic!("Known process names should not require another lookup")
        })
        .unwrap();
        assert_eq!(visibility.visible, HashSet::from(["other".to_owned()]));
        assert_eq!(
            visibility.uncertain,
            HashSet::from(["game".to_owned(), "same-name".to_owned()])
        );
    }

    #[test]
    fn unidentified_window_process_is_rechecked_before_assuming_it_is_absent() {
        let configs = [BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 0,
        }];
        let windows = [WindowInfo {
            title: "Unknown".into(),
            exe_name: None,
            exe_path: None,
            exe_path_error: Some(ExecutablePathError::AccessDenied),
            last_active: None,
            process_id: 1,
            window_id: 1,
        }];
        let lookup = AudioGames::new(configs.to_vec()).unwrap();
        let visibility =
            game_window_visibility(&lookup, &windows, &[], |_| Ok(r"c:\games\GAME.exe".into()))
                .unwrap();
        assert_eq!(visibility.visible, HashSet::from(["game".to_owned()]));
        assert!(visibility.uncertain.is_empty());

        let exited = game_window_visibility(&lookup, &windows, &[], |_| {
            Err(ExecutablePathError::ProcessUnavailable)
        })
        .unwrap();
        assert!(exited.visible.is_empty());
        assert!(exited.uncertain.is_empty());
        assert!(
            game_window_visibility(&lookup, &windows, &[], |_| {
                Err(ExecutablePathError::AccessDenied)
            })
            .is_err()
        );
    }

    #[test]
    fn confirmed_window_clears_uncertainty_for_the_same_game() {
        let configs = [BackgroundMuteGame {
            game_id: "game".into(),
            executable_path: r"C:\Games\game.exe".into(),
            enabled: true,
            delay_seconds: 0,
        }];
        let windows = [
            WindowInfo {
                title: "Unknown".into(),
                exe_name: None,
                exe_path: None,
                exe_path_error: Some(ExecutablePathError::AccessDenied),
                last_active: None,
                process_id: 1,
                window_id: 1,
            },
            WindowInfo {
                title: "Game".into(),
                exe_name: Some("game.exe".into()),
                exe_path: Some(r"C:\Games\game.exe".into()),
                exe_path_error: None,
                last_active: None,
                process_id: 2,
                window_id: 2,
            },
        ];
        let processes = [ProcessInfo {
            id: 1,
            parent_id: 0,
            name: "game.exe".into(),
        }];
        let lookup = AudioGames::new(configs.to_vec()).unwrap();
        let visibility = game_window_visibility(&lookup, &windows, &processes, |_| {
            panic!("Known process names should not require another lookup")
        })
        .unwrap();
        assert_eq!(visibility.visible, HashSet::from(["game".to_owned()]));
        assert!(visibility.uncertain.is_empty());
    }

    #[test]
    fn uncertain_game_stays_muted_without_blocking_another_game() {
        let mut journal = Some(AudioRestoreJournal::in_memory());
        let (affected, affected_state) = resumed_session(true, &mut journal);
        let (mut other, other_state) = test_session();
        other.key.identifier = "endpoint::other".into();
        other.game_id = Some("other".into());
        other.start_fade_out(*other_state.lock().unwrap(), Instant::now());
        other.apply_volume(0.0, &mut journal).unwrap();
        other.apply_mute(true, &mut journal).unwrap();
        other.phase = Phase::Muted;
        let mut sessions = HashMap::from([
            (affected.key.identifier.clone(), affected),
            (other.key.identifier.clone(), other),
        ]);
        let configs = [
            BackgroundMuteGame {
                game_id: "game".into(),
                executable_path: r"C:\Games\game.exe".into(),
                enabled: true,
                delay_seconds: 0,
            },
            BackgroundMuteGame {
                game_id: "other".into(),
                executable_path: r"C:\Games\other.exe".into(),
                enabled: true,
                delay_seconds: 0,
            },
        ];
        let uncertain = HashSet::from(["game".to_owned()]);
        let visible = HashSet::from(["other".to_owned()]);
        let available =
            HashSet::from(["endpoint::session".to_owned(), "endpoint::other".to_owned()]);
        let now = Instant::now();
        let mut errors = ErrorLog::default();
        let pending = remove_missing_sessions(
            &mut sessions,
            &HashSet::from(["endpoint".to_owned()]),
            &HashSet::from(["endpoint::other".to_owned()]),
            &uncertain,
            &mut journal,
            &mut errors,
        );
        assert!(pending.is_empty());
        assert!(sessions.contains_key("endpoint::session"));
        for time in [now, now + FADE_DURATION] {
            update_sessions(
                &mut sessions,
                SessionsUpdateContext {
                    unattended_game: None,
                    now: time,
                    configs: Some(&configs),
                    visible_games: Some(&visible),
                    uncertain_games: &uncertain,
                    available_sessions: &available,
                    focused_game: Some("other"),
                    foreground_known: true,
                    game_focus: &HashMap::new(),
                    streamed_game: None,
                },
                &mut journal,
                &mut errors,
            );
        }
        assert!(affected_state.lock().unwrap().matches(AudioState {
            volume: 0.0,
            muted: true,
        }));
        assert!(other_state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false,
        }));
        assert_eq!(journal.as_ref().unwrap().records().unwrap().len(), 1);
        let resolved = HashSet::from(["game".to_owned(), "other".to_owned()]);
        for time in [now + FADE_DURATION * 2, now + FADE_DURATION * 3] {
            update_sessions(
                &mut sessions,
                SessionsUpdateContext {
                    unattended_game: None,
                    now: time,
                    configs: Some(&configs),
                    visible_games: Some(&resolved),
                    uncertain_games: &HashSet::new(),
                    available_sessions: &available,
                    focused_game: Some("game"),
                    foreground_known: true,
                    game_focus: &HashMap::new(),
                    streamed_game: None,
                },
                &mut journal,
                &mut errors,
            );
        }
        assert!(affected_state.lock().unwrap().matches(AudioState {
            volume: 0.8,
            muted: false,
        }));
        assert!(journal.unwrap().records().unwrap().is_empty());
    }
}
