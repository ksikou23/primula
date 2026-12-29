use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    ffi::{OsStr, OsString},
    io::{BufRead, BufReader, Read, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
#[cfg(not(debug_assertions))]
use tauri::path::BaseDirectory;
use tauri::{Emitter, Manager};
use windows_sys::Win32::{
    Foundation::{CompareObjectHandles, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    },
    UI::WindowsAndMessaging::{
        GetSystemMetrics, GetWindowThreadProcessId, PostMessageW, SM_MOUSEWHEELPRESENT, WM_CLOSE,
    },
};

/// Large enough for a part of a screenshot that the remote asks for (see `screenshots`).
const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
/// How long after the remote exits by itself, or fails to start with Primula, it is started again.
/// The wait doubles each time, up to the limit, until the remote has stayed up for `STABLE_UPTIME`.
const RESTART_DELAY: Duration = Duration::from_secs(5);
const MAX_RESTART_DELAY: Duration = Duration::from_secs(300);
const STABLE_UPTIME: Duration = Duration::from_secs(600);

fn gstreamer_search_path(root: &Path, current: Option<&OsStr>) -> Result<OsString, String> {
    let bin = root.join("bin");
    if !root.is_absolute() || !bin.join("gstreamer-1.0-0.dll").is_file() {
        return Err("remote_gstreamer_path_invalid".to_owned());
    }
    let paths = std::iter::once(bin).chain(current.into_iter().flat_map(std::env::split_paths));
    std::env::join_paths(paths).map_err(|error| format!("Invalid GStreamer search path: {error}"))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairingPin {
    pub pin: String,
    pub expires_in_seconds: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub unlock: UnlockMethod,
    /// How long the device may stay in the background before it locks.
    pub background_lock_seconds: u32,
}

/// What a paired device is: one that a person uses the remote from, another PC's Primula that
/// shows this PC's games among its own, or, on a relay, a PC that manages the relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Device,
    Hub,
    Admin,
}

/// What a device needs before it may use the remote.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnlockMethod {
    None,
    Passkey,
}

/// A passkey registered for unlocking devices, with its times in Unix seconds.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Passkey {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasskeyList {
    passkeys: Vec<Passkey>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasskeyRegistration {
    pub expires_in_seconds: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StreamEndedEvent {
    #[allow(dead_code)]
    event: String,
    /// No device had used the stream for the time set on this PC.
    #[serde(default)]
    idle: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceConnectedEvent {
    #[allow(dead_code)]
    event: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceList {
    devices: Vec<Device>,
}

/// Another PC whose games this PC shows among its own, as their hub.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub origin: String,
}

/// A paired PC and whether it answered when checked: `ok`, or the code of the failure.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeerStatus {
    pub id: String,
    pub name: String,
    pub origin: String,
    pub status: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddedPeer {
    peer: Peer,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PeerList {
    peers: Vec<PeerStatus>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimedClient {
    device_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StreamStatus {
    active: bool,
    error: Option<String>,
    #[serde(default)]
    quality: Option<StreamQuality>,
}

/// The stream quality a remote device asks for. The remote service applies its limits.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum StreamQuality {
    Standard,
    Saver,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ready {
    event: String,
    port: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    ok: bool,
    data: Option<serde_json::Value>,
    error: Option<String>,
}

enum RequestError {
    Remote(String),
    Transport(String),
}

struct WriteRequest {
    message: Vec<u8>,
    reply: mpsc::Sender<Result<(), String>>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum ClientAction {
    Games {
        offset: u32,
    },
    GameStatus {},
    Thumbnail {
        game_id: String,
        version: Option<String>,
    },
    GameDetails {
        game_id: String,
        date: Option<String>,
    },
    Launch {
        game_id: String,
    },
    GameIcon {
        game_id: String,
    },
    TerminateGame {
        game_id: String,
    },
    PrepareStream {
        game_id: String,
        confirmation: Option<String>,
        /// Restarts the game's active stream when its quality differs.
        quality: Option<StreamQuality>,
    },
    StartStream {
        game_id: String,
        quality: StreamQuality,
    },
    StopStream {},
    CurrentGame {},
    PrepareTerminate {},
    Terminate {
        target_id: String,
    },
    CloseGame {
        target_id: String,
    },
    GameVolume {},
    SetGameVolume {
        percent: Option<u8>,
        muted: Option<bool>,
    },
    ResetCaptureVolume {},
    SetGameIsolation {
        enabled: bool,
    },
    TakeScreenshot {},
    ScreenshotList {
        game_id: String,
    },
    ScreenshotImage {
        game_id: String,
        name: String,
        preview: bool,
    },
    ScreenshotFile {
        game_id: String,
        name: String,
        offset: u64,
    },
    SandboxieReminder {},
    ContinueSandboxieReminder {},
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientEvent {
    event: String,
    id: u64,
    request: ClientAction,
}

struct RemoteProcess {
    child: Child,
    input: Option<mpsc::SyncSender<WriteRequest>>,
    output: mpsc::Receiver<Result<Vec<u8>, String>>,
    timeout: Duration,
    stop_timeout: Duration,
    session: Option<RemoteSession>,
    instance: uuid::Uuid,
    client_requests: Option<mpsc::Receiver<ClientEvent>>,
}

#[derive(Debug)]
struct TerminationTarget {
    id: uuid::Uuid,
    handle: OwnedHandle,
    hwnd: usize,
    pid: u32,
}

impl TerminationTarget {
    fn open(hwnd: usize, pid: u32) -> Result<Self, String> {
        if pid == 0 || pid == std::process::id() {
            return Err("Invalid game process".to_owned());
        }
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            return Err(format!(
                "Failed to open game process: {}",
                std::io::Error::last_os_error()
            ));
        }
        let target = Self {
            id: uuid::Uuid::new_v4(),
            handle: unsafe { OwnedHandle::from_raw_handle(handle) },
            hwnd,
            pid,
        };
        target.ensure_running()?;
        Ok(target)
    }

    fn capture(hwnd: usize, pid: u32, sidecar_pid: u32) -> Result<Self, String> {
        if pid == sidecar_pid {
            return Err("The remote service cannot be the game process".to_owned());
        }
        let mut actual_pid = 0;
        if unsafe { GetWindowThreadProcessId(hwnd as _, &mut actual_pid) } == 0 || actual_pid != pid
        {
            return Err("Game window no longer belongs to the selected process".to_owned());
        }
        let target = Self::open(hwnd, pid)?;
        if unsafe { GetWindowThreadProcessId(hwnd as _, &mut actual_pid) } == 0 || actual_pid != pid
        {
            return Err("Game window changed while identifying its process".to_owned());
        }
        Ok(target)
    }

    fn ensure_running(&self) -> Result<(), String> {
        match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) } {
            WAIT_TIMEOUT => Ok(()),
            WAIT_OBJECT_0 => Err("game_not_running".to_owned()),
            _ => Err(format!(
                "Failed to check game process: {}",
                std::io::Error::last_os_error()
            )),
        }
    }

    fn terminate(&self) -> Result<(), String> {
        self.ensure_running()?;
        let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, self.pid) };
        if handle.is_null() {
            return Err(format!(
                "Failed to open game process for termination: {}",
                std::io::Error::last_os_error()
            ));
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        if unsafe { CompareObjectHandles(self.handle.as_raw_handle(), handle.as_raw_handle()) } == 0
        {
            return Err("game_target_changed".to_owned());
        }
        if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } == 0 {
            return Err(format!(
                "Failed to terminate game process: {}",
                std::io::Error::last_os_error()
            ));
        }
        match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 3000) } {
            WAIT_OBJECT_0 => Ok(()),
            WAIT_TIMEOUT => Err("game_terminate_timeout".to_owned()),
            _ => Err(format!(
                "Failed to wait for game process: {}",
                std::io::Error::last_os_error()
            )),
        }
    }

    fn close(&self) -> Result<(), String> {
        self.ensure_running()?;
        let mut actual_pid = 0;
        if unsafe { GetWindowThreadProcessId(self.hwnd as _, &mut actual_pid) } == 0
            || actual_pid != self.pid
        {
            return Err("game_window_changed".to_owned());
        }
        if unsafe { PostMessageW(self.hwnd as _, WM_CLOSE, 0, 0) } == 0 {
            return Err(format!(
                "Failed to request game close: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
}

fn capture_termination_target(
    hwnd: usize,
    pid: u32,
    sidecar_pid: u32,
) -> Option<Arc<TerminationTarget>> {
    match TerminationTarget::capture(hwnd, pid, sidecar_pid) {
        Ok(target) => Some(Arc::new(target)),
        Err(error) => {
            eprintln!("Game exit unavailable: {error}");
            None
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteSession {
    port: u16,
    game_id: Option<String>,
    origin: String,
    stream_error: Option<String>,
    focus_failed: bool,
    /// The remote runs without streaming, as a hub for other PCs' games: it is set to, or
    /// GStreamer is missing.
    hub_only: bool,
    #[serde(skip)]
    termination_target: Option<Arc<TerminationTarget>>,
    #[serde(skip)]
    stream_process_id: Option<u32>,
}

type FocusWindow =
    fn(usize, u32, &mut dyn FnMut(usize) -> Result<(), String>) -> Result<(), String>;

fn foreground_command(hwnd: usize, pid: u32) -> serde_json::Value {
    serde_json::json!({ "action": "foreground", "hwnd": hwnd, "pid": pid })
}

/// How long a stream may go without input from a device before it ends, as set on this PC; 0 never ends it.
fn idle_stop_minutes(app: &tauri::AppHandle) -> Result<u32, String> {
    let settings = app.state::<crate::settings::SettingsState>().get()?;
    Ok(settings.remote.idle_stop_minutes)
}

/// The remote process can bring the game to the foreground after Windows refuses this process.
fn try_focus_stream_window(
    hwnd: usize,
    pid: u32,
    focus: FocusWindow,
    mut request: impl FnMut(serde_json::Value) -> Result<(), String>,
) -> bool {
    match focus(hwnd, pid, &mut |target| {
        request(foreground_command(target, pid))
    }) {
        Ok(()) => false,
        Err(error) => {
            eprintln!("Failed to bring remote game to the foreground: {error}");
            true
        }
    }
}

impl RemoteProcess {
    #[cfg(test)]
    fn start(
        command: Command,
        timeout: Duration,
        stop_timeout: Duration,
    ) -> Result<(Self, u16), String> {
        Self::start_with_streaming(command, timeout, stop_timeout, Arc::default(), None)
    }

    fn start_with_streaming(
        mut command: Command,
        timeout: Duration,
        stop_timeout: Duration,
        streaming: Arc<StreamingGame>,
        app: Option<tauri::AppHandle>,
    ) -> Result<(Self, u16), String> {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            GetErrorMode, SEM_FAILCRITICALERRORS, SetErrorMode,
        };
        let instance = uuid::Uuid::new_v4();
        // The remote inherits this error mode, so that a DLL it cannot load, such as GStreamer's,
        // ends it with an exit code that Primula reports instead of a dialog on the PC.
        let error_mode = unsafe { GetErrorMode() };
        unsafe { SetErrorMode(error_mode | SEM_FAILCRITICALERRORS) };
        let spawned = command
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn();
        unsafe { SetErrorMode(error_mode) };
        let mut child =
            spawned.map_err(|error| format!("Failed to start remote process: {error}"))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let (sender, output) = mpsc::sync_channel(1);
        // Not bounded, since requests that expired while an earlier one took long still arrive
        // here. They are skipped when claimed, and the remote limits those that have not expired.
        let (client_sender, client_requests) = mpsc::channel();
        let started = Instant::now();
        if let Err(error) = thread::Builder::new()
            .name("remote-process-output".to_owned())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let mut line = Vec::new();
                    let result = (&mut reader)
                        .take(MAX_RESPONSE_BYTES + 1)
                        .read_until(b'\n', &mut line)
                        .map_err(|error| format!("Failed to read remote response: {error}"))
                        .and_then(|length| {
                            if length == 0 {
                                Err("Remote process closed its output".to_owned())
                            } else if length as u64 > MAX_RESPONSE_BYTES {
                                Err("Remote response exceeds size limit".to_owned())
                            } else if line.last() != Some(&b'\n') {
                                Err("Incomplete remote response".to_owned())
                            } else {
                                Ok(line)
                            }
                        });
                    let result = result.and_then(|line| {
                        let value: serde_json::Value = serde_json::from_slice(&line)
                            .map_err(|error| format!("Invalid remote response: {error}"))?;
                        if value.get("event").and_then(serde_json::Value::as_str)
                            == Some("stream_ended")
                        {
                            let event: StreamEndedEvent = serde_json::from_value(value)
                                .map_err(|error| format!("Invalid stream end event: {error}"))?;
                            streaming.end(instance, event.idle);
                            Ok(None)
                        } else if value.get("event").and_then(serde_json::Value::as_str)
                            == Some("peer_games_changed")
                        {
                            if value.as_object().is_none_or(|object| object.len() != 1) {
                                return Err("Invalid peer game change event".to_owned());
                            }
                            if let Some(app) = &app
                                && let Err(error) = app.emit("peer-games-changed", ())
                            {
                                eprintln!("Failed to report a change of other PCs' games: {error}");
                            }
                            Ok(None)
                        } else if value.get("event").and_then(serde_json::Value::as_str)
                            == Some("device_connected")
                        {
                            let event: DeviceConnectedEvent = serde_json::from_value(value)
                                .map_err(|error| {
                                    format!("Invalid device connection event: {error}")
                                })?;
                            if let Some(app) = &app {
                                crate::remote_notification::notify_device_connected(
                                    app,
                                    &event.name,
                                );
                            }
                            Ok(None)
                        } else if value.get("event").and_then(serde_json::Value::as_str)
                            == Some("client_request")
                        {
                            let event: ClientEvent = serde_json::from_value(value)
                                .map_err(|error| format!("Invalid client request: {error}"))?;
                            if event.event != "client_request" {
                                return Err("Invalid client request event".to_owned());
                            }
                            client_sender.send(event).map_err(|error| {
                                format!("Failed to queue client request: {error}")
                            })?;
                            Ok(None)
                        } else {
                            Ok(Some(line))
                        }
                    });
                    if matches!(result, Ok(None)) {
                        continue;
                    }
                    let result = result.map(|line| line.expect("non-event response"));
                    let finished = result.is_err();
                    if sender.send(result).is_err() || finished {
                        break;
                    }
                }
                streaming.end_process(instance);
                // Closed before waiting to restart, so that nothing waits for this remote.
                drop((reader, sender, client_sender));
                // Not left to the thread that handles the requests, which may be stuck in one.
                if let Some(app) = app {
                    restart_service(&app, instance, started.elapsed());
                }
            })
        {
            drop(stdin);
            match child.kill() {
                Ok(()) => {
                    if let Err(wait_error) = child.wait() {
                        eprintln!("Failed to wait for remote process: {wait_error}");
                    }
                }
                Err(kill_error) => eprintln!("Failed to terminate remote process: {kill_error}"),
            }
            return Err(format!("Failed to start remote output reader: {error}"));
        }
        let (input, commands) = mpsc::sync_channel::<WriteRequest>(1);
        if let Err(error) = thread::Builder::new()
            .name("remote-process-input".to_owned())
            .spawn(move || {
                while let Ok(request) = commands.recv() {
                    let result = stdin
                        .write_all(&request.message)
                        .and_then(|_| stdin.flush())
                        .map_err(|error| format!("Failed to send remote command: {error}"));
                    let failed = result.is_err();
                    if request.reply.send(result).is_err() || failed {
                        break;
                    }
                }
            })
        {
            match child.kill() {
                Ok(()) => {
                    if let Err(wait_error) = child.wait() {
                        eprintln!("Failed to wait for remote process: {wait_error}");
                    }
                }
                Err(kill_error) => eprintln!("Failed to terminate remote process: {kill_error}"),
            }
            return Err(format!("Failed to start remote input writer: {error}"));
        }
        let mut process = Self {
            child,
            input: Some(input),
            output,
            timeout,
            stop_timeout,
            session: None,
            instance,
            client_requests: Some(client_requests),
        };
        let ready: Ready = match process.read_response() {
            Ok(ready) => ready,
            Err(error) => return Err(process.startup_error(error)),
        };
        if ready.event != "ready" || ready.port == 0 {
            return Err("Invalid remote readiness response".to_owned());
        }
        Ok((process, ready.port))
    }

    fn startup_error(&mut self, error: String) -> String {
        if error != "Remote process closed its output" {
            return error;
        }
        match unsafe { WaitForSingleObject(self.child.as_raw_handle(), 1000) } {
            WAIT_OBJECT_0 => match self.child.try_wait() {
                Ok(Some(status)) if status.code() == Some(0xC0000135_u32 as i32) => {
                    eprintln!("Remote process failed to load a DLL: {status}");
                    "remote_dependency_missing".to_owned()
                }
                Ok(_) => error,
                Err(reason) => {
                    eprintln!("Failed to check remote process exit status: {reason}");
                    error
                }
            },
            WAIT_TIMEOUT => error,
            _ => {
                eprintln!(
                    "Failed to wait for remote process: {}",
                    std::io::Error::last_os_error()
                );
                error
            }
        }
    }

    fn read_response<T: DeserializeOwned>(&self) -> Result<T, String> {
        let line = self
            .output
            .recv_timeout(self.timeout)
            .map_err(|error| format!("Failed to receive remote response: {error}"))??;
        serde_json::from_slice(&line).map_err(|error| format!("Invalid remote response: {error}"))
    }

    fn request<T: DeserializeOwned>(
        &mut self,
        command: serde_json::Value,
    ) -> Result<T, RequestError> {
        let input = self
            .input
            .as_ref()
            .ok_or_else(|| RequestError::Transport("Remote process is stopping".to_owned()))?;
        let mut message = serde_json::to_vec(&command).map_err(|error| {
            RequestError::Transport(format!("Failed to encode remote command: {error}"))
        })?;
        message.push(b'\n');
        if message.len() as u64 > MAX_RESPONSE_BYTES {
            return Err(RequestError::Transport(
                "Remote command exceeds size limit".to_owned(),
            ));
        }
        let (reply, result) = mpsc::channel();
        input
            .try_send(WriteRequest { message, reply })
            .map_err(|error| {
                RequestError::Transport(format!("Failed to queue remote command: {error}"))
            })?;
        result
            .recv_timeout(self.timeout)
            .map_err(|error| {
                RequestError::Transport(format!("Remote command write failed: {error}"))
            })?
            .map_err(RequestError::Transport)?;
        let response: Response = self.read_response().map_err(RequestError::Transport)?;
        match (response.ok, response.data, response.error) {
            (true, Some(data), None) => serde_json::from_value(data).map_err(|error| {
                RequestError::Transport(format!("Invalid remote response data: {error}"))
            }),
            (false, None, Some(error)) if !error.is_empty() => Err(RequestError::Remote(error)),
            _ => Err(RequestError::Transport(
                "Invalid remote response envelope".to_owned(),
            )),
        }
    }

    fn stop(&mut self) -> Result<(), String> {
        drop(self.input.take());
        let deadline = Instant::now() + self.stop_timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(format!("Remote process exited with {status}"))
                    };
                }
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                Ok(None) => {
                    self.child
                        .kill()
                        .map_err(|error| format!("Failed to terminate remote process: {error}"))?;
                    self.child
                        .wait()
                        .map_err(|error| format!("Failed to wait for remote process: {error}"))?;
                    return Err("Remote process did not stop in time and was terminated; held input may not have been released".to_owned());
                }
                Err(error) => return Err(format!("Failed to check remote process: {error}")),
            }
        }
    }
}

impl Drop for RemoteProcess {
    fn drop(&mut self) {
        if self.input.is_some()
            && let Err(error) = self.stop()
        {
            eprintln!("Failed to stop remote process: {error}");
        }
        match self.child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                if let Err(error) = self.child.kill() {
                    eprintln!("Failed to terminate remote process: {error}");
                } else if let Err(error) = self.child.wait() {
                    eprintln!("Failed to wait for remote process: {error}");
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StreamedGame {
    pub(crate) game_id: String,
    /// The process owning the streamed window; audio is captured from its process tree.
    pub(crate) process_id: u32,
    /// The remote service, whose capture session carries the stream's audio.
    pub(crate) remote_process_id: u32,
}

/// How long a game whose stream is about to start is reported as streamed before it starts.
const PENDING_HOLD: Duration = Duration::from_secs(30);

#[derive(Default)]
struct StreamingState {
    game: Option<(uuid::Uuid, StreamedGame)>,
    /// A game whose stream is about to start, or to restart for another quality, reported as
    /// streamed until a stream starts or the deadline passes. Its audio is then isolated before the
    /// window is focused, which ends its background mute, and stays off the PC during a restart.
    pending: Option<(uuid::Uuid, StreamedGame, Instant)>,
    /// The game whose stream ended because no device used it, until the audio monitor takes it.
    idle_ended: Option<StreamedGame>,
    ends: u64,
}

/// Tracks the streamed game without locking the remote process, so frequent readers never wait on IPC.
#[derive(Default)]
pub(crate) struct StreamingGame(Mutex<StreamingState>);

impl StreamingGame {
    fn lock(&self) -> std::sync::MutexGuard<'_, StreamingState> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn ends(&self) -> u64 {
        self.lock().ends
    }

    /// Records a started stream unless it already ended after `ends_before` was read.
    fn start(&self, instance: uuid::Uuid, game: StreamedGame, ends_before: u64) {
        let mut state = self.lock();
        state.pending = None;
        if state.ends == ends_before {
            state.game = Some((instance, game));
        }
    }

    fn end(&self, instance: uuid::Uuid, idle: bool) {
        let mut state = self.lock();
        state.ends = state.ends.wrapping_add(1);
        if state
            .game
            .as_ref()
            .is_some_and(|(current, _)| *current == instance)
        {
            let ended = state.game.take().map(|(_, game)| game);
            state.idle_ended = ended.filter(|_| idle);
        }
    }

    /// Ends the stream of a remote service that has exited, which no stream start follows.
    fn end_process(&self, instance: uuid::Uuid) {
        self.end(instance, false);
        let mut state = self.lock();
        if state
            .pending
            .as_ref()
            .is_some_and(|(current, _, _)| *current == instance)
        {
            state.pending = None;
        }
    }

    /// Reports `game` as streamed until a stream starts or `PENDING_HOLD` from `now`.
    fn hold_pending(&self, instance: uuid::Uuid, game: StreamedGame, now: Instant) {
        self.lock().pending = Some((instance, game, now + PENDING_HOLD));
    }

    /// The game whose stream ended because no device used it, told once.
    fn take_idle_ended(&self) -> Option<StreamedGame> {
        self.lock().idle_ended.take()
    }

    fn cancel_pending(&self) {
        self.lock().pending = None;
    }

    pub(crate) fn game(&self) -> Option<StreamedGame> {
        let state = self.lock();
        state
            .game
            .as_ref()
            .map(|(_, game)| game)
            .or_else(|| {
                state
                    .pending
                    .as_ref()
                    .filter(|(_, _, until)| Instant::now() < *until)
                    .map(|(_, game, _)| game)
            })
            .cloned()
    }
}

#[derive(Default)]
pub struct RemoteSupervisor {
    process: Mutex<Option<RemoteProcess>>,
    streaming: Arc<StreamingGame>,
    lifecycle: Mutex<()>,
    startup: Mutex<StartupStatus>,
    restart: Mutex<RestartState>,
}

#[derive(Default)]
struct RestartState {
    /// The remote that should be running: the one last started, unless it was stopped on purpose.
    /// After a failed start with Primula, an ID that no remote has stands in for it.
    wanted: Option<uuid::Uuid>,
    /// Restarts since the remote was last stable.
    attempts: u32,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartupStatus {
    starting: bool,
    error: Option<String>,
}

#[derive(Clone, Copy)]
pub struct RemoteConfig<'a> {
    pub executable: &'a Path,
    pub origin: &'a str,
    pub database: &'a Path,
    pub assets: &'a Path,
    pub port: u16,
}

impl RemoteSupervisor {
    /// Only trusted application code may supply the executable and data paths.
    pub fn start_game(
        &self,
        app: &tauri::AppHandle,
        game_id: &str,
        config: RemoteConfig<'_>,
    ) -> Result<u16, String> {
        let (hwnd, pid) = crate::games::remote_game_window(app, game_id)?;
        self.start_window(config, hwnd, pid, game_id, Some(app))
    }

    fn start_window(
        &self,
        config: RemoteConfig<'_>,
        hwnd: usize,
        pid: u32,
        game_id: &str,
        app: Option<&tauri::AppHandle>,
    ) -> Result<u16, String> {
        if hwnd == 0 || pid == 0 {
            return Err("Window handle and process ID must be nonzero".to_owned());
        }
        let command = Self::server_command("--tailscale-pairing-server", &config)?;
        self.start_command_with_stream(
            command,
            RESPONSE_TIMEOUT,
            STOP_TIMEOUT,
            Some((Some(game_id), config.origin)),
            Some((hwnd, pid, crate::games::focus_remote_window)),
            app,
        )
    }

    fn start_pairing_server(
        &self,
        config: RemoteConfig<'_>,
        app: Option<&tauri::AppHandle>,
    ) -> Result<u16, String> {
        self.start_server("--tailscale-pairing-server", config, app)
    }

    /// Starts the remote of a PC set to be only a hub, which leaves this PC's games out.
    fn start_hub(
        &self,
        config: RemoteConfig<'_>,
        app: Option<&tauri::AppHandle>,
    ) -> Result<u16, String> {
        let port = self.start_server("--tailscale-hub-server", config, app)?;
        self.mark_hub_only()?;
        Ok(port)
    }

    fn mark_hub_only(&self) -> Result<(), String> {
        let mut process = self.process.lock().map_err(|error| error.to_string())?;
        if let Some(session) = process.as_mut().and_then(|child| child.session.as_mut()) {
            session.hub_only = true;
        }
        Ok(())
    }

    fn start_server(
        &self,
        mode: &str,
        config: RemoteConfig<'_>,
        app: Option<&tauri::AppHandle>,
    ) -> Result<u16, String> {
        let command = Self::server_command(mode, &config)?;
        self.start_command_with_stream(
            command,
            RESPONSE_TIMEOUT,
            STOP_TIMEOUT,
            Some((None, config.origin)),
            None,
            app,
        )
    }

    /// Starts the pairing server, or without GStreamer, the hub-only one at `hub`, which streams
    /// other PCs' games but not this PC's.
    fn start_pairing_server_or_hub(
        &self,
        config: RemoteConfig<'_>,
        hub: &Path,
        app: Option<&tauri::AppHandle>,
    ) -> Result<u16, String> {
        let hub_config = RemoteConfig {
            executable: hub,
            ..config
        };
        match self.start_pairing_server(config, app) {
            Err(error) if error == "remote_dependency_missing" => {
                let port = self.start_pairing_server(hub_config, app)?;
                self.mark_hub_only()?;
                Ok(port)
            }
            result => result,
        }
    }

    fn server_command(mode: &str, config: &RemoteConfig<'_>) -> Result<Command, String> {
        let mut command = Self::remote_command(config)?;
        command
            .arg(mode)
            .arg(config.origin)
            .arg(config.database)
            .arg(config.port.to_string())
            .arg(config.assets);
        Ok(command)
    }

    #[cfg(test)]
    fn start_command(
        &self,
        command: Command,
        timeout: Duration,
        stop_timeout: Duration,
    ) -> Result<u16, String> {
        self.start_command_with_session(command, timeout, stop_timeout, None)
    }

    #[cfg(test)]
    fn start_command_with_session(
        &self,
        command: Command,
        timeout: Duration,
        stop_timeout: Duration,
        session: Option<(Option<&str>, &str)>,
    ) -> Result<u16, String> {
        self.start_command_with_stream(command, timeout, stop_timeout, session, None, None)
    }

    fn start_command_with_stream(
        &self,
        command: Command,
        timeout: Duration,
        stop_timeout: Duration,
        session: Option<(Option<&str>, &str)>,
        initial_stream: Option<(usize, u32, FocusWindow)>,
        app: Option<&tauri::AppHandle>,
    ) -> Result<u16, String> {
        let mut process = self.process.lock().map_err(|error| error.to_string())?;
        if let Some(child) = process.as_mut() {
            match child.child.try_wait() {
                Ok(Some(_)) => {
                    process.take();
                }
                Ok(None) => return Err("Remote process is already started".to_owned()),
                Err(error) => return Err(format!("Failed to check remote process: {error}")),
            }
        }
        let ends_before = self.streaming.ends();
        let (mut child, port) = RemoteProcess::start_with_streaming(
            command,
            timeout,
            stop_timeout,
            Arc::clone(&self.streaming),
            app.cloned(),
        )?;
        let mut focus_failed = false;
        if let Some((hwnd, pid, focus)) = initial_stream {
            focus_failed = try_focus_stream_window(hwnd, pid, focus, |command| {
                child
                    .request::<Empty>(command)
                    .map(|_| ())
                    .map_err(|error| match error {
                        RequestError::Remote(error) | RequestError::Transport(error) => error,
                    })
            });
            let result: Result<Empty, RequestError> = child.request(serde_json::json!({
                "action": "start_stream", "hwnd": hwnd, "pid": pid,
                "idle_stop_minutes": app.map(idle_stop_minutes).transpose()?.unwrap_or(0),
            }));
            if let Err(error) = result {
                return Err(match error {
                    RequestError::Remote(error) | RequestError::Transport(error) => error,
                });
            }
        }
        child.session = session.map(|(game_id, origin)| RemoteSession {
            port,
            game_id: game_id.map(str::to_owned),
            origin: origin.to_owned(),
            stream_error: None,
            focus_failed,
            hub_only: false,
            termination_target: initial_stream
                .and_then(|(hwnd, pid, _)| capture_termination_target(hwnd, pid, child.child.id())),
            stream_process_id: initial_stream.map(|(_, pid, _)| pid),
        });
        if let Some(app) = app {
            Self::attach_client_handler(app, &mut child)?;
        }
        if let Some((_, pid, _)) = initial_stream
            && let Some(game_id) = session.and_then(|(game_id, _)| game_id)
        {
            self.streaming.start(
                child.instance,
                StreamedGame {
                    game_id: game_id.to_owned(),
                    process_id: pid,
                    remote_process_id: child.child.id(),
                },
                ends_before,
            );
        }
        self.restart
            .lock()
            .map_err(|error| error.to_string())?
            .wanted = Some(child.instance);
        *process = Some(child);
        Ok(port)
    }

    fn remote_command(config: &RemoteConfig<'_>) -> Result<Command, String> {
        let mut command = Command::new(config.executable);
        if let Some(root) = std::env::var_os("GSTREAMER_1_0_ROOT_MSVC_X86_64") {
            let current = std::env::var_os("PATH");
            let search_path = gstreamer_search_path(Path::new(&root), current.as_deref())?;
            command.env("PATH", search_path);
        }
        // The default location of GStreamer's plugin cache is among the temporary internet files,
        // which Windows may delete. Examining every plugin again takes several seconds.
        command.env(
            "GST_REGISTRY",
            config.database.with_file_name("gstreamer-registry.bin"),
        );
        Ok(command)
    }

    fn status(&self) -> Result<Option<RemoteSession>, String> {
        self.status_for(None)
    }

    fn status_for(&self, expected: Option<uuid::Uuid>) -> Result<Option<RemoteSession>, String> {
        let mut process = self.process.lock().map_err(|error| error.to_string())?;
        let Some(child) = process.as_mut() else {
            return Ok(None);
        };
        if expected.is_some_and(|instance| child.instance != instance) {
            return Err("Remote service was restarted".to_owned());
        }
        match child.child.try_wait() {
            Ok(None) => {}
            Ok(Some(status)) => {
                process.take();
                return Err(format!("Remote process exited unexpectedly: {status}"));
            }
            Err(error) => return Err(format!("Failed to check remote process: {error}")),
        }
        if child.session.is_none() {
            return Ok(None);
        }
        let status = Self::stream_status(&mut process)?;
        if status.active && status.error.is_some() {
            return Err("Invalid remote stream status".to_owned());
        }
        let session = process
            .as_mut()
            .and_then(|child| child.session.as_mut())
            .ok_or("Remote session is missing")?;
        if !status.active {
            session.game_id = None;
            session.focus_failed = false;
            session.termination_target = None;
            session.stream_process_id = None;
        }
        session.stream_error = status.error;
        Ok(Some(session.clone()))
    }

    fn request<T: DeserializeOwned>(&self, command: serde_json::Value) -> Result<T, String> {
        let mut process = self.process.lock().map_err(|error| error.to_string())?;
        Self::request_locked(&mut process, command)
    }

    /// Locks the remote process, provided it is still the instance a client request came through.
    fn lock_instance(
        &self,
        instance: uuid::Uuid,
    ) -> Result<std::sync::MutexGuard<'_, Option<RemoteProcess>>, String> {
        let process = self.process.lock().map_err(|error| error.to_string())?;
        if process
            .as_ref()
            .is_none_or(|child| child.instance != instance)
        {
            return Err("Remote service was restarted".to_owned());
        }
        Ok(process)
    }

    fn stream_status(process: &mut Option<RemoteProcess>) -> Result<StreamStatus, String> {
        Self::request_locked(process, serde_json::json!({ "action": "stream_status" }))
    }

    fn request_locked<T: DeserializeOwned>(
        process: &mut Option<RemoteProcess>,
        command: serde_json::Value,
    ) -> Result<T, String> {
        let child = process.as_mut().ok_or("Remote process is not running")?;
        match child.request(command) {
            Ok(data) => Ok(data),
            Err(RequestError::Remote(error)) => Err(error),
            Err(RequestError::Transport(error)) => {
                if let Some(mut child) = process.take()
                    && let Err(stop_error) = child.stop()
                {
                    eprintln!("Failed to stop remote process after IPC failure: {stop_error}");
                }
                Err(error)
            }
        }
    }

    fn start_stream_window(
        &self,
        hwnd: usize,
        pid: u32,
        game_id: &str,
        focus: FocusWindow,
        idle_stop_minutes: u32,
    ) -> Result<(), String> {
        if hwnd == 0 || pid == 0 {
            return Err("Window handle and process ID must be nonzero".to_owned());
        }
        self.start_stream(
            serde_json::json!({
                "action": "start_stream", "hwnd": hwnd, "pid": pid,
                "idle_stop_minutes": idle_stop_minutes,
            }),
            game_id,
            (hwnd, pid, focus),
            None,
        )
    }

    fn start_stream(
        &self,
        command: serde_json::Value,
        game_id: &str,
        (hwnd, pid, focus): (usize, u32, FocusWindow),
        expected: Option<uuid::Uuid>,
    ) -> Result<(), String> {
        let mut process = self.process.lock().map_err(|error| error.to_string())?;
        let child = process.as_ref().ok_or("Remote process is not running")?;
        if expected.is_some_and(|instance| child.instance != instance) {
            return Err("Remote service was restarted".to_owned());
        }
        if child.session.is_none() {
            return Err("Remote session is missing".to_owned());
        }
        let status = Self::stream_status(&mut process)?;
        if status.active {
            if expected.is_some()
                && process
                    .as_ref()
                    .and_then(|child| child.session.as_ref())
                    .and_then(|session| session.game_id.as_deref())
                    == Some(game_id)
            {
                return Ok(());
            }
            return Err("A stream is already running".to_owned());
        }
        let session = process
            .as_mut()
            .and_then(|child| child.session.as_mut())
            .ok_or("Remote session is missing")?;
        session.game_id = None;
        session.stream_error = status.error;
        session.termination_target = None;
        session.stream_process_id = None;
        let child = process.as_ref().ok_or("Remote process is not running")?;
        let (instance, remote_process_id) = (child.instance, child.child.id());
        let game = StreamedGame {
            game_id: game_id.to_owned(),
            process_id: pid,
            remote_process_id,
        };
        // Focusing ends the game's background mute, so its audio is isolated first. A failed start
        // keeps the hold until it expires, as the client may retry.
        self.streaming
            .hold_pending(instance, game.clone(), Instant::now());
        let focus_failed = try_focus_stream_window(hwnd, pid, focus, |command| {
            Self::request_locked::<Empty>(&mut process, command).map(|_| ())
        });
        let ends_before = self.streaming.ends();
        let _: Empty = Self::request_locked(&mut process, command)?;
        let termination_target = capture_termination_target(
            hwnd,
            pid,
            process
                .as_ref()
                .ok_or("Remote process is not running")?
                .child
                .id(),
        );
        let session = process
            .as_mut()
            .and_then(|child| child.session.as_mut())
            .ok_or("Remote session is missing")?;
        session.game_id = Some(game_id.to_owned());
        session.stream_error = None;
        session.focus_failed = focus_failed;
        session.termination_target = termination_target;
        session.stream_process_id = Some(pid);
        self.streaming.start(instance, game, ends_before);
        Ok(())
    }

    fn client_stream_already_running(
        &self,
        instance: uuid::Uuid,
        game_id: &str,
    ) -> Result<bool, String> {
        let mut process = self.lock_instance(instance)?;
        let status = Self::stream_status(&mut process)?;
        if !status.active {
            return Ok(false);
        }
        let session = process
            .as_ref()
            .and_then(|child| child.session.as_ref())
            .ok_or("Remote session is missing")?;
        if session.game_id.as_deref() != Some(game_id) {
            return Err("A stream is already running".to_owned());
        }
        Ok(true)
    }

    /// Returns the registered game being streamed with the stream's quality, or `None` when no
    /// stream is active or it has no game.
    fn client_stream_game(
        &self,
        instance: uuid::Uuid,
    ) -> Result<Option<(String, Option<StreamQuality>)>, String> {
        let mut process = self.lock_instance(instance)?;
        let status = Self::stream_status(&mut process)?;
        if !status.active {
            return Ok(None);
        }
        Ok(process
            .as_ref()
            .and_then(|child| child.session.as_ref())
            .and_then(|session| session.game_id.clone())
            .map(|game_id| (game_id, status.quality)))
    }

    /// Stops an active stream so that `game_id` can be started. The game's own stream is kept,
    /// unless `quality` is given and differs from the stream's, which restarts it.
    fn prepare_client_stream(
        &self,
        instance: uuid::Uuid,
        game_id: &str,
        device_id: &str,
        confirmation: Option<&str>,
        quality: Option<StreamQuality>,
    ) -> Result<serde_json::Value, String> {
        let mut process = self.lock_instance(instance)?;
        let status = Self::stream_status(&mut process)?;
        if status.active && status.error.is_some() {
            return Err("Invalid remote stream status".to_owned());
        }
        let session = process
            .as_ref()
            .and_then(|child| child.session.as_ref())
            .ok_or("Remote session is missing")?;
        if status.active
            && session.game_id.as_deref() == Some(game_id)
            && quality.is_none_or(|quality| status.quality == Some(quality))
        {
            return Ok(serde_json::json!({ "status": "active" }));
        }
        // Held before stopping, as the stream end event may arrive before the reply.
        let restarting = status.active && session.game_id.as_deref() == Some(game_id);
        if restarting && let Some(game) = self.streaming.game() {
            self.streaming.hold_pending(instance, game, Instant::now());
        }
        if status.active {
            let result = Self::request_locked::<serde_json::Value>(
                &mut process,
                serde_json::json!({
                    "action": "stop_stream_for_switch", "device_id": device_id, "confirmation": confirmation
                }),
            );
            let stopped = result.as_ref().is_ok_and(|result| {
                result.get("status").and_then(serde_json::Value::as_str) == Some("stopped")
            });
            if restarting && !stopped {
                self.streaming.cancel_pending();
            }
            let result = result?;
            match result.get("status").and_then(serde_json::Value::as_str) {
                Some("confirmation_required")
                    if result
                        .get("confirmation")
                        .and_then(serde_json::Value::as_str)
                        .is_some() =>
                {
                    return Ok(result);
                }
                Some("stopped") => {}
                _ => return Err("Invalid stream switch response".to_owned()),
            }
        }
        let session = process
            .as_mut()
            .and_then(|child| child.session.as_mut())
            .ok_or("Remote session is missing")?;
        session.game_id = None;
        session.stream_error = if status.active { None } else { status.error };
        session.focus_failed = false;
        session.termination_target = None;
        session.stream_process_id = None;
        Ok(serde_json::json!({ "status": if status.active { "stopped" } else { "inactive" } }))
    }

    fn stop_stream_for(&self, expected: Option<uuid::Uuid>) -> Result<(), String> {
        let mut process = self.process.lock().map_err(|error| error.to_string())?;
        if expected.is_some_and(|instance| {
            process
                .as_ref()
                .is_none_or(|child| child.instance != instance)
        }) {
            return Err("Remote service was restarted".to_owned());
        }
        let _: Empty =
            Self::request_locked(&mut process, serde_json::json!({ "action": "stop_stream" }))?;
        self.streaming.cancel_pending();
        let session = process
            .as_mut()
            .and_then(|child| child.session.as_mut())
            .ok_or("Remote session is missing")?;
        session.game_id = None;
        session.stream_error = None;
        session.focus_failed = false;
        session.termination_target = None;
        session.stream_process_id = None;
        Ok(())
    }

    fn stop_stream(&self) -> Result<(), String> {
        self.stop_stream_for(None)
    }

    /// Returns the streamed game's process ID and the remote service's own process ID.
    fn stream_processes(&self, instance: uuid::Uuid) -> Result<(u32, u32), String> {
        let mut process = self.lock_instance(instance)?;
        let status = Self::stream_status(&mut process)?;
        if !status.active {
            return Err("game_not_running".to_owned());
        }
        let child = process.as_ref().ok_or("Remote process is not running")?;
        let game = child
            .session
            .as_ref()
            .and_then(|session| session.stream_process_id)
            .ok_or("game_not_running")?;
        Ok((game, child.child.id()))
    }

    fn with_game_exit_target<T>(
        &self,
        instance: uuid::Uuid,
        target_id: Option<uuid::Uuid>,
        action: impl FnOnce(&TerminationTarget, &str) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut process = self.lock_instance(instance)?;
        let status = Self::stream_status(&mut process)?;
        if !status.active {
            return Err("game_not_running".to_owned());
        }
        let session = process
            .as_ref()
            .and_then(|child| child.session.as_ref())
            .ok_or("Remote session is missing")?;
        let target = session
            .termination_target
            .as_ref()
            .ok_or("game_exit_unavailable")?;
        if target_id.is_some_and(|id| id != target.id) {
            return Err("game_target_changed".to_owned());
        }
        target.ensure_running()?;
        action(
            target,
            session.game_id.as_deref().ok_or("Remote game is missing")?,
        )
    }

    fn client_command<T: DeserializeOwned>(
        &self,
        instance: uuid::Uuid,
        command: serde_json::Value,
    ) -> Result<T, String> {
        let mut process = self.lock_instance(instance)?;
        Self::request_locked(&mut process, command)
    }

    fn attach_client_handler(
        app: &tauri::AppHandle,
        child: &mut RemoteProcess,
    ) -> Result<(), String> {
        let requests = child
            .client_requests
            .take()
            .ok_or("Client handler already started")?;
        let instance = child.instance;
        let app = app.clone();
        thread::Builder::new().name("remote-client-requests".to_owned())
            .spawn(move || {
                for event in requests {
                    let supervisor = app.state::<RemoteSupervisor>();
                    let claim: Result<ClaimedClient, _> = supervisor.client_command(instance, serde_json::json!({
                        "action": "client_claim", "id": event.id
                    }));
                    let claim = match claim {
                        Ok(claim) => claim,
                        Err(error) => {
                            eprintln!("Remote client request was not claimed: {error}");
                            continue;
                        }
                    };
                    let result = run_client_action(&app, instance, &claim.device_id, event.request);
                    let command = match result {
                        Ok(data) => serde_json::json!({ "action": "client_complete", "id": event.id, "ok": true, "data": data }),
                        Err(error) => {
                            if error != "window_not_found" {
                                eprintln!("Remote client action failed: {error}");
                            }
                            let code = match error.as_str() {
                                "not_found" | "launch_in_progress" | "running_check_error" |
                                "focus_error" | "window_not_found" | "stream_start_failed" | "sandboxie_disabled" | "sandboxie_launch_error" |
                                "sandboxie_reminder" | "sandboxie_reminder_continue_unavailable" | "box_snapshot_busy" | "game_archived" |
                                "database_error" | "game_not_running" | "game_exit_unavailable" |
                                "game_target_changed" | "game_window_changed" | "game_terminate_timeout" | "game_terminate_denied" |
                                "invalid_volume" | "volume_unavailable" | "stream_unavailable" => error.as_str(),
                                "A stream is already running" => "stream_already_active",
                                _ => "remote_error",
                            };
                            serde_json::json!({ "action": "client_complete", "id": event.id, "ok": false, "error": code })
                        }
                    };
                    let response: Result<Empty, _> = supervisor.client_command(instance, command);
                    if let Err(error) = response {
                        eprintln!("Failed to complete remote client request: {error}");
                    }
                }
            }).map_err(|error| format!("Failed to start client request handler: {error}"))?;
        Ok(())
    }
}

/// Refuses IDs that are not of a game this PC has registered.
fn remote_game(app: &tauri::AppHandle, game_id: &str) -> Result<(), String> {
    uuid::Uuid::parse_str(game_id).map_err(|_| "not_found")?;
    if !crate::games::remote_game_exists(app, game_id)? {
        return Err("not_found".to_owned());
    }
    Ok(())
}

fn run_client_action(
    app: &tauri::AppHandle,
    instance: uuid::Uuid,
    device_id: &str,
    action: ClientAction,
) -> Result<serde_json::Value, String> {
    let supervisor = app.state::<RemoteSupervisor>();
    match action {
        ClientAction::Games { offset } => {
            let session = supervisor
                .status_for(Some(instance))?
                .ok_or("Remote session is missing")?;
            crate::games::remote_game_list(app, offset, session.game_id.as_deref())
        }
        ClientAction::GameStatus {} => {
            let session = supervisor
                .status_for(Some(instance))?
                .ok_or("Remote session is missing")?;
            crate::games::remote_game_status(app, session.game_id.as_deref())
        }
        ClientAction::Thumbnail { game_id, version } => {
            uuid::Uuid::parse_str(&game_id).map_err(|_| "not_found")?;
            if !crate::games::remote_game_exists(app, &game_id)? {
                return Err("not_found".to_owned());
            }
            let image = crate::erogamescape::thumbnail::remote_cached_thumbnail(app, &game_id)?;
            // The device already has this image, so it is not sent again.
            if version.is_some() && image.as_ref().map(|image| &image.version) == version.as_ref() {
                return Ok(serde_json::json!({ "unchanged": true }));
            }
            Ok(serde_json::json!({ "image": image }))
        }
        ClientAction::GameDetails { game_id, date } => {
            uuid::Uuid::parse_str(&game_id).map_err(|_| "not_found")?;
            crate::games::remote_game_details(app, &game_id, date.as_deref())
        }
        ClientAction::GameIcon { game_id } => {
            uuid::Uuid::parse_str(&game_id).map_err(|_| "not_found")?;
            let icon = crate::games::shortcut::remote_game_icon(app, &game_id)?;
            Ok(serde_json::json!({ "icon": icon }))
        }
        ClientAction::Launch { game_id } => {
            uuid::Uuid::parse_str(&game_id).map_err(|_| "not_found")?;
            crate::games::remote_launch_game(app, &game_id)?;
            Ok(serde_json::json!({}))
        }
        ClientAction::TerminateGame { game_id } => {
            uuid::Uuid::parse_str(&game_id).map_err(|_| "not_found")?;
            crate::games::remote_terminate_game(app, &game_id)?;
            Ok(serde_json::json!({}))
        }
        ClientAction::PrepareStream {
            game_id,
            confirmation,
            quality,
        } => {
            uuid::Uuid::parse_str(&game_id).map_err(|_| "not_found")?;
            if !crate::games::remote_game_exists(app, &game_id)? {
                return Err("not_found".to_owned());
            }
            let session = supervisor
                .status_for(Some(instance))?
                .ok_or("Remote session is missing")?;
            if session.hub_only {
                return Err("stream_unavailable".to_owned());
            }
            supervisor.prepare_client_stream(
                instance,
                &game_id,
                device_id,
                confirmation.as_deref(),
                quality,
            )
        }
        ClientAction::StartStream { game_id, quality } => {
            uuid::Uuid::parse_str(&game_id).map_err(|_| "not_found")?;
            if supervisor.client_stream_already_running(instance, &game_id)? {
                return Ok(serde_json::json!({}));
            }
            let (hwnd, pid) = crate::games::remote_game_window(app, &game_id).map_err(|error| {
                // A sandboxed game does not start while the support reminder is open.
                if error == "window_not_found" && crate::sandboxie::reminder::is_open() {
                    "sandboxie_reminder".to_owned()
                } else {
                    error
                }
            })?;
            supervisor.start_stream(
                serde_json::json!({
                    "action": "start_stream", "hwnd": hwnd, "pid": pid,
                    "owner_device_id": device_id, "quality": quality,
                    "idle_stop_minutes": idle_stop_minutes(app)?,
                }),
                &game_id,
                (hwnd, pid, crate::games::focus_remote_window),
                Some(instance),
            )?;
            Ok(serde_json::json!({}))
        }
        ClientAction::StopStream {} => {
            supervisor.stop_stream_for(Some(instance))?;
            Ok(serde_json::json!({}))
        }
        ClientAction::CurrentGame {} => {
            let Some((game_id, quality)) = supervisor.client_stream_game(instance)? else {
                return Ok(serde_json::json!({ "gameId": null, "title": null, "quality": null }));
            };
            let title = match crate::games::remote_game_title(app, &game_id) {
                Ok(title) => title,
                Err(error) if error == "not_found" => Default::default(),
                Err(error) => return Err(error),
            };
            let (session_seconds, total_seconds) = app
                .state::<crate::playtime::PlaytimeShared>()
                .game_seconds(&game_id)?
                .unzip();
            // Games may ignore the injected wheel input when no mouse with a wheel is connected.
            let mouse_wheel = unsafe { GetSystemMetrics(SM_MOUSEWHEELPRESENT) } != 0;
            Ok(serde_json::json!({
                "gameId": game_id,
                "title": title.title,
                "romanizedTitle": title.romanized_title,
                "quality": quality,
                "mouseWheel": mouse_wheel,
                "sessionPlaytimeSeconds": session_seconds,
                "totalPlaytimeSeconds": total_seconds,
            }))
        }
        ClientAction::PrepareTerminate {} => {
            let (target_id, game_id) =
                supervisor.with_game_exit_target(instance, None, |target, game_id| {
                    Ok((target.id, game_id.to_owned()))
                })?;
            let title = crate::games::remote_game_title(app, &game_id)?;
            Ok(serde_json::json!({
                "targetId": target_id.to_string(),
                "title": title.title,
                "romanizedTitle": title.romanized_title,
            }))
        }
        ClientAction::GameVolume {} => game_volume(
            app,
            supervisor.stream_processes(instance)?,
            None,
            None,
            None,
        ),
        ClientAction::ResetCaptureVolume {} => game_volume(
            app,
            supervisor.stream_processes(instance)?,
            None,
            Some(crate::audio::VolumeChange {
                percent: Some(100),
                muted: Some(false),
            }),
            None,
        ),
        ClientAction::SetGameIsolation { enabled } => game_volume(
            app,
            supervisor.stream_processes(instance)?,
            None,
            None,
            Some(enabled),
        ),
        ClientAction::TakeScreenshot {} => {
            let Some((game_id, _)) = supervisor.client_stream_game(instance)? else {
                return Err("not_viewing".to_owned());
            };
            crate::screenshots::take(app, &game_id)?;
            Ok(serde_json::json!({}))
        }
        ClientAction::ScreenshotList { game_id } => {
            remote_game(app, &game_id)?;
            crate::screenshots::remote_list(app, &game_id)
        }
        ClientAction::ScreenshotImage {
            game_id,
            name,
            preview,
        } => {
            remote_game(app, &game_id)?;
            crate::screenshots::remote_image(app, &game_id, &name, preview)
        }
        ClientAction::ScreenshotFile {
            game_id,
            name,
            offset,
        } => {
            remote_game(app, &game_id)?;
            crate::screenshots::remote_file_part(app, &game_id, &name, offset)
        }
        ClientAction::SandboxieReminder {} => {
            let reminder = crate::sandboxie::reminder::find()?;
            // The text is shown instead when the dialog cannot be captured.
            let image = reminder.as_ref().and_then(|reminder| {
                crate::sandboxie::reminder::capture(reminder)
                    .inspect_err(|error| eprintln!("{error}"))
                    .ok()
            });
            Ok(serde_json::json!({
                "open": reminder.is_some(),
                "image": image,
                "message": reminder.as_ref().map(|reminder| reminder.message.as_str()),
                "continuable": reminder.as_ref().is_some_and(|reminder| reminder.continuable),
            }))
        }
        ClientAction::ContinueSandboxieReminder {} => {
            match crate::sandboxie::reminder::continue_reminder()? {
                crate::sandboxie::reminder::ContinueOutcome::Closed => Ok(serde_json::json!({})),
                crate::sandboxie::reminder::ContinueOutcome::Unavailable => {
                    Err("sandboxie_reminder_continue_unavailable".to_owned())
                }
            }
        }
        ClientAction::SetGameVolume { percent, muted } => {
            if percent.is_some_and(|percent| percent > 100)
                || (percent.is_none() && muted.is_none())
            {
                return Err("invalid_volume".to_owned());
            }
            game_volume(
                app,
                supervisor.stream_processes(instance)?,
                Some(crate::audio::VolumeChange { percent, muted }),
                None,
                None,
            )
        }
        ClientAction::CloseGame { target_id } => exit_game(
            app,
            &supervisor,
            instance,
            &target_id,
            TerminationTarget::close,
        ),
        ClientAction::Terminate { target_id } => exit_game(
            app,
            &supervisor,
            instance,
            &target_id,
            TerminationTarget::terminate,
        ),
    }
}

/// Closes or terminates the game the client confirmed, provided it is still the one it was shown.
fn exit_game(
    app: &tauri::AppHandle,
    supervisor: &RemoteSupervisor,
    instance: uuid::Uuid,
    target_id: &str,
    exit: fn(&TerminationTarget) -> Result<(), String>,
) -> Result<serde_json::Value, String> {
    let target_id = uuid::Uuid::parse_str(target_id).map_err(|_| "game_target_changed")?;
    let game_id =
        supervisor.with_game_exit_target(instance, Some(target_id), |target, game_id| {
            exit(target)?;
            Ok(game_id.to_owned())
        })?;
    crate::running_games::request_refresh(app);
    // The remote process records which game was exited in its audit log.
    Ok(serde_json::json!({ "gameId": game_id }))
}

/// Reads or changes the game's volume, the remote service's capture volume, and whether the game is kept off the PC.
/// The capture session's volume applies only to the stream, so a lowered value silences the remote side alone.
fn game_volume(
    app: &tauri::AppHandle,
    (game_process_id, remote_process_id): (u32, u32),
    game_change: Option<crate::audio::VolumeChange>,
    capture_change: Option<crate::audio::VolumeChange>,
    isolation_change: Option<bool>,
) -> Result<serde_json::Value, String> {
    let isolation = crate::audio::stream_isolation(app, game_process_id, isolation_change)
        .map_err(|error| {
            eprintln!("Failed to control remote game audio isolation: {error}");
            "volume_unavailable".to_owned()
        })?;
    let control = |process_id, change: Option<crate::audio::VolumeChange>| {
        crate::audio::stream_volume(app, process_id, change.unwrap_or_default()).map_err(|error| {
            if error == "invalid_volume" {
                return error;
            }
            eprintln!("Failed to control remote game volume: {error}");
            "volume_unavailable".to_owned()
        })
    };
    let volume = control(game_process_id, game_change)?;
    let capture = control(remote_process_id, capture_change)?;
    // The volume mixer lists the capture session under the executable's file name.
    let capture_name = crate::windows::executable_path(remote_process_id)
        .ok()
        .and_then(|path| {
            Path::new(&path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        });
    Ok(serde_json::json!({
        "volume": volume,
        "capture": capture,
        "captureName": capture_name,
        "isolation": isolation,
    }))
}

/// The remote process keeps paired devices and the audit log here, in the app data directory.
pub(crate) const DEVICE_DATABASE: &str = "remote-devices.sqlite3";

/// The remote sidecar, the hub-only sidecar, the remote page and the device database.
fn bundled_paths(app: &tauri::AppHandle) -> Result<(PathBuf, PathBuf, PathBuf, PathBuf), String> {
    #[cfg(not(debug_assertions))]
    let executable = std::env::current_exe()
        .map_err(|error| format!("Failed to resolve application executable: {error}"))?;
    #[cfg(not(debug_assertions))]
    let directory = executable
        .parent()
        .ok_or("Application executable has no directory")?;
    #[cfg(not(debug_assertions))]
    let sidecar = directory.join("primula-remote.exe");
    #[cfg(not(debug_assertions))]
    let hub = directory.join("primula-hub.exe");
    #[cfg(not(debug_assertions))]
    let assets = app
        .path()
        .resolve("remote", BaseDirectory::Resource)
        .map_err(|error| format!("Failed to resolve remote assets: {error}"))?;
    #[cfg(debug_assertions)]
    let sidecar = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("binaries")
        .join("primula-remote-debug-x86_64-pc-windows-msvc.exe");
    #[cfg(debug_assertions)]
    let hub = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("binaries")
        .join("primula-hub-debug-x86_64-pc-windows-msvc.exe");
    #[cfg(debug_assertions)]
    if !sidecar.is_file() {
        return Err(
            "Remote development sidecar is missing; start Primula with pnpm dev:remote".to_owned(),
        );
    }
    #[cfg(debug_assertions)]
    let assets = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("primula-remote")
        .join("remote-dist");
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Failed to resolve application data directory: {error}"))?;
    std::fs::create_dir_all(&data_dir)
        .map_err(|error| format!("Failed to create application data directory: {error}"))?;
    Ok((sidecar, hub, assets, data_dir.join(DEVICE_DATABASE)))
}

pub(crate) fn validate_origin(origin: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(origin)
        .map_err(|_| "Expected a Tailscale HTTPS origin without a path")?;
    let host = url
        .host_str()
        .ok_or("Expected a Tailscale HTTPS origin without a path")?;
    if url.scheme() != "https"
        || !host.ends_with(".ts.net")
        || host == ".ts.net"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err("Expected a Tailscale HTTPS origin without a path".to_owned());
    }
    Ok(())
}

fn start_service(
    app: &tauri::AppHandle,
    game_id: Option<&str>,
    origin: &str,
) -> Result<u16, String> {
    validate_origin(origin)?;
    let (executable, hub, assets, database) = bundled_paths(app)?;
    let settings = app.state::<crate::settings::SettingsState>().get()?;
    let config = RemoteConfig {
        executable: &executable,
        origin,
        database: &database,
        assets: &assets,
        port: settings.remote_port.get(),
    };
    let supervisor = app.state::<RemoteSupervisor>();
    match game_id {
        Some(game_id) => supervisor.start_game(app, game_id, config),
        None if settings.remote.hub_only => supervisor.start_hub(
            RemoteConfig {
                executable: &hub,
                ..config
            },
            Some(app),
        ),
        None => supervisor.start_pairing_server_or_hub(config, &hub, Some(app)),
    }
}

/// Starts the remote again after `instance` exited or its output could no longer be read, unless it
/// was stopped on purpose or never finished starting.
fn restart_service(app: &tauri::AppHandle, instance: uuid::Uuid, uptime: Duration) {
    let restarted =
        app.state::<RemoteSupervisor>()
            .restart_after_exit(instance, uptime, thread::sleep, || {
                let settings = app.state::<crate::settings::SettingsState>().get()?;
                start_service(app, None, &settings.remote.origin).map(|_| ())
            });
    if restarted {
        eprintln!("Restarted the remote service after it exited");
        if let Err(error) = crate::remote_audit::record_restart(app) {
            eprintln!("Failed to record the restart of the remote service: {error}");
        }
    }
}

fn start_if_enabled(
    settings: &crate::settings::RemoteSettings,
    start: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    if settings.enabled {
        validate_origin(&settings.origin)?;
        start(&settings.origin)?;
    }
    Ok(())
}

pub(crate) fn start_on_launch(app: tauri::AppHandle) {
    let supervisor = app.state::<RemoteSupervisor>();
    match app.state::<crate::settings::SettingsState>().get() {
        Ok(settings) if !settings.remote.enabled => return,
        Ok(_) => {}
        Err(error) => {
            eprintln!("Failed to load remote startup settings: {error}");
            if let Ok(mut status) = supervisor.startup.lock() {
                status.error = Some(error);
            }
            return;
        }
    }
    match supervisor.startup.lock() {
        Ok(mut status) => status.starting = true,
        Err(error) => {
            eprintln!("Failed to update remote startup status: {error}");
            return;
        }
    }
    let task_app = app.clone();
    if let Err(error) = thread::Builder::new()
        .name("remote-startup".to_owned())
        .spawn(move || {
            let supervisor = task_app.state::<RemoteSupervisor>();
            let run = || {
                let settings = task_app.state::<crate::settings::SettingsState>().get()?;
                start_if_enabled(&settings.remote, |origin| {
                    start_service(&task_app, None, origin).map(|_| ())
                })
            };
            let finish = |result: Result<(), String>| {
                if let Err(error) = &result {
                    eprintln!("Failed to automatically start remote service: {error}");
                }
                match supervisor.startup.lock() {
                    Ok(mut status) => {
                        status.starting = false;
                        status.error = result.err();
                    }
                    Err(error) => eprintln!("Failed to update remote startup status: {error}"),
                };
            };
            let retry = match supervisor.lifecycle.lock() {
                Ok(_guard) => {
                    let result = run();
                    let retry = result.is_err().then(|| supervisor.want_start()).flatten();
                    finish(result);
                    retry
                }
                Err(error) => {
                    finish(Err(error.to_string()));
                    None
                }
            };
            if let Some(instance) = retry {
                supervisor.start_until_running(instance, thread::sleep, run);
            }
        })
    {
        let error = format!("Failed to start remote startup task: {error}");
        eprintln!("{error}");
        if let Ok(mut status) = supervisor.startup.lock() {
            status.starting = false;
            status.error = Some(error);
        }
    }
}

#[tauri::command]
pub(crate) fn get_remote_startup_status(
    supervisor: tauri::State<'_, RemoteSupervisor>,
) -> Result<StartupStatus, String> {
    Ok(supervisor
        .startup
        .lock()
        .map_err(|error| error.to_string())?
        .clone())
}

#[tauri::command]
pub(crate) fn set_remote_origin(
    state: tauri::State<'_, crate::settings::SettingsState>,
    origin: String,
) -> Result<(), String> {
    validate_origin(&origin)?;
    state.update(|settings| {
        settings.remote.origin = origin;
        Ok(())
    })
}

#[tauri::command]
pub(crate) async fn start_remote(
    app: tauri::AppHandle,
    game_id: Option<String>,
    origin: String,
) -> Result<u16, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let supervisor = app.state::<RemoteSupervisor>();
        let _guard = supervisor.lifecycle.lock().map_err(|error| error.to_string())?;
        let port = start_service(&app, game_id.as_deref(), &origin)?;
        if let Err(error) = app.state::<crate::settings::SettingsState>().update(|settings| {
            settings.remote.origin = origin;
            settings.remote.enabled = true;
            Ok(())
        }) {
            return match supervisor.stop_inner() {
                Ok(()) => Err(format!("Failed to save remote settings: {error}")),
                Err(stop_error) => Err(format!("Failed to save remote settings: {error}; failed to stop remote service: {stop_error}")),
            };
        }
        supervisor.startup.lock().map_err(|error| error.to_string())?.error = None;
        Ok(port)
    })
    .await
    .map_err(|error| format!("Remote start task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn get_remote_status(
    app: tauri::AppHandle,
) -> Result<Option<RemoteSession>, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<RemoteSupervisor>().status())
        .await
        .map_err(|error| format!("Remote status task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn stop_remote(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let supervisor = app.state::<RemoteSupervisor>();
        let _guard = supervisor.lifecycle.lock().map_err(|error| error.to_string())?;
        let saved = app.state::<crate::settings::SettingsState>().update(|settings| {
            settings.remote.enabled = false;
            Ok(())
        });
        let stopped = supervisor.stop_inner();
        match (saved, stopped) {
            (Ok(()), Ok(())) => {
                supervisor.startup.lock().map_err(|error| error.to_string())?.error = None;
                Ok(())
            }
            (Err(error), Ok(())) => Err(format!("Failed to disable remote startup: {error}")),
            (Ok(()), Err(error)) => Err(error),
            (Err(error), Err(stop_error)) => Err(format!("Failed to disable remote startup: {error}; failed to stop remote service: {stop_error}")),
        }
    })
        .await
        .map_err(|error| format!("Remote stop task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn start_remote_stream(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (hwnd, pid) = crate::games::remote_game_window(&app, &game_id)?;
        app.state::<RemoteSupervisor>().start_stream_window(
            hwnd,
            pid,
            &game_id,
            crate::games::focus_remote_window,
            idle_stop_minutes(&app)?,
        )
    })
    .await
    .map_err(|error| format!("Remote stream start task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn stop_remote_stream(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<RemoteSupervisor>().stop_stream())
        .await
        .map_err(|error| format!("Remote stream stop task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn begin_remote_pairing(
    app: tauri::AppHandle,
    relay: bool,
    kind: DeviceKind,
) -> Result<PairingPin, String> {
    tauri::async_runtime::spawn_blocking(move || Remote::new(&app, relay).begin_pairing(kind))
        .await
        .map_err(|error| format!("Remote pairing task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn list_remote_devices(
    app: tauri::AppHandle,
    relay: bool,
) -> Result<Vec<Device>, String> {
    tauri::async_runtime::spawn_blocking(move || Remote::new(&app, relay).list_devices())
        .await
        .map_err(|error| format!("Remote device list task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn set_remote_device_unlock(
    app: tauri::AppHandle,
    relay: bool,
    id: String,
    method: UnlockMethod,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        Remote::new(&app, relay).set_device_unlock(&id, method)
    })
    .await
    .map_err(|error| format!("Remote device unlock task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn set_remote_device_background_lock(
    app: tauri::AppHandle,
    relay: bool,
    id: String,
    seconds: u32,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        Remote::new(&app, relay).set_device_background_lock(&id, seconds)
    })
    .await
    .map_err(|error| format!("Remote device background lock task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn accept_remote_passkey(
    app: tauri::AppHandle,
    relay: bool,
) -> Result<PasskeyRegistration, String> {
    tauri::async_runtime::spawn_blocking(move || Remote::new(&app, relay).accept_passkey())
        .await
        .map_err(|error| format!("Remote passkey task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn list_remote_passkeys(
    app: tauri::AppHandle,
    relay: bool,
) -> Result<Vec<Passkey>, String> {
    tauri::async_runtime::spawn_blocking(move || Remote::new(&app, relay).list_passkeys())
        .await
        .map_err(|error| format!("Remote passkey list task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn delete_remote_passkey(
    app: tauri::AppHandle,
    relay: bool,
    id: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || Remote::new(&app, relay).delete_passkey(&id))
        .await
        .map_err(|error| format!("Remote passkey deletion task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn add_remote_peer(
    app: tauri::AppHandle,
    relay: bool,
    origin: String,
    pin: String,
) -> Result<Peer, String> {
    tauri::async_runtime::spawn_blocking(move || Remote::new(&app, relay).add_peer(&origin, &pin))
        .await
        .map_err(|error| format!("Remote peer pairing task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn list_remote_peers(
    app: tauri::AppHandle,
    relay: bool,
) -> Result<Vec<PeerStatus>, String> {
    tauri::async_runtime::spawn_blocking(move || Remote::new(&app, relay).list_peers())
        .await
        .map_err(|error| format!("Remote peer list task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn remove_remote_peer(
    app: tauri::AppHandle,
    relay: bool,
    id: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || Remote::new(&app, relay).remove_peer(&id))
        .await
        .map_err(|error| format!("Remote peer removal task failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn revoke_remote_device(
    app: tauri::AppHandle,
    relay: bool,
    id: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || Remote::new(&app, relay).revoke_device(&id))
        .await
        .map_err(|error| format!("Remote device revocation task failed: {error}"))?
}

fn validate_device_id(id: &str) -> Result<(), String> {
    if id.len() != 32
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("Invalid device ID".to_owned());
    }
    Ok(())
}

impl RemoteSupervisor {
    /// See `StreamingGame::take_idle_ended`.
    pub(crate) fn take_idle_ended_game(&self) -> Option<StreamedGame> {
        self.streaming.take_idle_ended()
    }

    pub(crate) fn streaming_game(&self) -> Option<StreamedGame> {
        self.streaming.game()
    }

    pub fn stop(&self) -> Result<(), String> {
        let _guard = self.lifecycle.lock().map_err(|error| error.to_string())?;
        self.stop_inner()
    }

    /// See `start_until_running`.
    fn restart_after_exit(
        &self,
        instance: uuid::Uuid,
        uptime: Duration,
        wait: impl FnMut(Duration),
        start: impl FnMut() -> Result<(), String>,
    ) -> bool {
        self.discard(instance);
        if uptime >= STABLE_UPTIME
            && let Ok(mut restart) = self.restart.lock()
        {
            restart.attempts = 0;
        }
        self.start_until_running(instance, wait, start)
    }

    /// Asks for a remote that failed to start, unless one was started in the meantime. Returns the
    /// ID that stands in for it.
    fn want_start(&self) -> Option<uuid::Uuid> {
        let mut restart = self.restart.lock().ok()?;
        if restart.wanted.is_some() {
            return None;
        }
        restart.wanted = Some(uuid::Uuid::new_v4());
        restart.wanted
    }

    /// Calls `start` until it succeeds, waiting longer each time. Returns false once `instance` is
    /// no longer the wanted one, since the remote was stopped or started by someone else.
    fn start_until_running(
        &self,
        instance: uuid::Uuid,
        mut wait: impl FnMut(Duration),
        mut start: impl FnMut() -> Result<(), String>,
    ) -> bool {
        while let Some(delay) = self.next_restart_delay(instance) {
            wait(delay);
            let Ok(_guard) = self.lifecycle.lock() else {
                return false;
            };
            if !self.wants(instance) {
                return false;
            }
            let result = start();
            if let Err(error) = &result {
                eprintln!("Failed to start the remote service again: {error}");
            }
            let restarted = result.is_ok();
            if let Ok(mut status) = self.startup.lock() {
                status.error = result.err();
            }
            if restarted {
                return true;
            }
        }
        false
    }

    /// Ends what is left of `instance`, which may still run when only its output failed.
    fn discard(&self, instance: uuid::Uuid) {
        let Ok(mut process) = self.process.lock() else {
            return;
        };
        if let Some(mut child) = process.take_if(|child| child.instance == instance)
            && let Err(error) = child.stop()
        {
            eprintln!("Remote service ended unexpectedly: {error}");
        }
    }

    fn wants(&self, instance: uuid::Uuid) -> bool {
        self.restart
            .lock()
            .is_ok_and(|restart| restart.wanted == Some(instance))
    }

    fn next_restart_delay(&self, instance: uuid::Uuid) -> Option<Duration> {
        let mut restart = self.restart.lock().ok()?;
        if restart.wanted != Some(instance) {
            return None;
        }
        let delay = RESTART_DELAY
            .saturating_mul(2_u32.saturating_pow(restart.attempts))
            .min(MAX_RESTART_DELAY);
        restart.attempts = restart.attempts.saturating_add(1);
        Some(delay)
    }

    fn stop_inner(&self) -> Result<(), String> {
        let mut process = self.process.lock().map_err(|error| error.to_string())?;
        // Cleared before the process ends, so that its exit is not taken for a failure.
        *self.restart.lock().map_err(|error| error.to_string())? = RestartState::default();
        match process.take() {
            Some(mut child) => child.stop(),
            None => Ok(()),
        }
    }
}

/// Tells the hubs that show this PC's games that one started or exited. It is sent from another
/// thread, so that the caller never waits on a remote that is busy starting a stream.
pub(crate) fn report_games_changed(app: &tauri::AppHandle) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("remote-games-changed".to_owned())
        .spawn(move || {
            let supervisor = app.state::<RemoteSupervisor>();
            let result = supervisor
                .request::<serde_json::Value>(serde_json::json!({ "action": "games_changed" }));
            // Without the remote, no hub listens.
            if let Err(error) = result
                && error != "Remote process is not running"
            {
                eprintln!("Failed to report a change of running games to hubs: {error}");
            }
        });
    if let Err(error) = spawned {
        eprintln!("Failed to report a change of running games to hubs: {error}");
    }
}

/// Where management commands go: this PC's own remote, or the relay that this PC manages, which
/// takes the same commands.
pub(crate) enum Remote<'a> {
    Local(&'a RemoteSupervisor),
    Relay(&'a tauri::AppHandle),
}

impl<'a> Remote<'a> {
    pub(crate) fn new(app: &'a tauri::AppHandle, relay: bool) -> Self {
        if relay {
            Self::Relay(app)
        } else {
            Self::Local(app.state::<RemoteSupervisor>().inner())
        }
    }

    pub(crate) fn request<T: DeserializeOwned>(
        &self,
        command: serde_json::Value,
    ) -> Result<T, String> {
        match self {
            Self::Local(supervisor) => supervisor.request(command),
            Self::Relay(app) => crate::relay_admin::request(app, command),
        }
    }

    pub fn begin_pairing(&self, kind: DeviceKind) -> Result<PairingPin, String> {
        self.request(serde_json::json!({ "action": "begin", "kind": kind }))
    }

    /// A one-time credential with which the window of the remote that Primula opens pairs.
    pub(crate) fn issue_ticket(&self) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Ticket {
            ticket: String,
        }
        let response: Ticket = self.request(serde_json::json!({ "action": "issue_ticket" }))?;
        Ok(response.ticket)
    }

    pub fn list_devices(&self) -> Result<Vec<Device>, String> {
        let response: DeviceList = self.request(serde_json::json!({ "action": "list" }))?;
        Ok(response.devices)
    }

    pub fn add_peer(&self, origin: &str, pin: &str) -> Result<Peer, String> {
        validate_origin(origin)?;
        let response: AddedPeer = self
            .request(serde_json::json!({ "action": "add_peer", "origin": origin, "pin": pin }))?;
        Ok(response.peer)
    }

    pub fn list_peers(&self) -> Result<Vec<PeerStatus>, String> {
        let response: PeerList = self.request(serde_json::json!({ "action": "list_peers" }))?;
        Ok(response.peers)
    }

    pub fn remove_peer(&self, id: &str) -> Result<(), String> {
        validate_device_id(id)?;
        let _: Empty = self.request(serde_json::json!({ "action": "remove_peer", "id": id }))?;
        Ok(())
    }

    pub fn revoke_device(&self, id: &str) -> Result<(), String> {
        validate_device_id(id)?;
        let _: Empty = self.request(serde_json::json!({ "action": "revoke", "id": id }))?;
        Ok(())
    }

    pub fn set_device_unlock(&self, id: &str, method: UnlockMethod) -> Result<(), String> {
        validate_device_id(id)?;
        let _: Empty = self.request(serde_json::json!({
            "action": "set_unlock", "id": id, "method": method,
        }))?;
        Ok(())
    }

    /// Sets the device's background lock time; the remote accepts only its own choices.
    pub fn set_device_background_lock(&self, id: &str, seconds: u32) -> Result<(), String> {
        validate_device_id(id)?;
        let _: Empty = self.request(serde_json::json!({
            "action": "set_background_lock", "id": id, "seconds": seconds,
        }))?;
        Ok(())
    }

    pub fn accept_passkey(&self) -> Result<PasskeyRegistration, String> {
        self.request(serde_json::json!({ "action": "accept_passkey" }))
    }

    pub fn list_passkeys(&self) -> Result<Vec<Passkey>, String> {
        let response: PasskeyList =
            self.request(serde_json::json!({ "action": "list_passkeys" }))?;
        Ok(response.passkeys)
    }

    pub fn delete_passkey(&self, id: &str) -> Result<(), String> {
        if id.is_empty()
            || id.len() > 1400
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return Err("Invalid passkey ID".to_owned());
        }
        let _: Empty = self.request(serde_json::json!({ "action": "delete_passkey", "id": id }))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestChild(Child);

    impl Drop for TestChild {
        fn drop(&mut self) {
            if matches!(self.0.try_wait(), Ok(None)) {
                self.0.kill().expect("stop test child");
                self.0.wait().expect("wait for test child");
            }
        }
    }

    #[test]
    fn game_exit_posts_a_normal_window_close() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW,
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, std::process::id()) };
        assert!(!handle.is_null());
        let target = TerminationTarget {
            id: uuid::Uuid::new_v4(),
            handle: unsafe { OwnedHandle::from_raw_handle(handle) },
            hwnd: hwnd as usize,
            pid: std::process::id(),
        };
        target.close().unwrap();
        let mut message = MSG::default();
        assert_ne!(
            unsafe { PeekMessageW(&mut message, hwnd, WM_CLOSE, WM_CLOSE, PM_REMOVE) },
            0
        );
        assert_eq!(message.message, WM_CLOSE);
        assert_ne!(unsafe { DestroyWindow(hwnd) }, 0);
    }

    #[test]
    fn game_exit_checks_process_identity_before_force_termination() {
        let mut first = TestChild(powershell("Start-Sleep -Seconds 30").spawn().unwrap());
        let mut second = TestChild(powershell("Start-Sleep -Seconds 30").spawn().unwrap());
        let mut target = TerminationTarget::open(0, first.0.id()).unwrap();
        assert_eq!(target.close().unwrap_err(), "game_window_changed");
        target.pid = second.0.id();
        assert_eq!(target.terminate().unwrap_err(), "game_target_changed");
        assert!(first.0.try_wait().unwrap().is_none());
        assert!(second.0.try_wait().unwrap().is_none());
        target.pid = first.0.id();
        target.terminate().unwrap();
        assert!(first.0.try_wait().unwrap().is_some());
        assert!(second.0.try_wait().unwrap().is_none());
        assert_eq!(target.terminate().unwrap_err(), "game_not_running");
    }

    #[test]
    fn game_exit_rejects_stale_confirmation() {
        let game = TestChild(powershell("Start-Sleep -Seconds 30").spawn().unwrap());
        let target = Arc::new(TerminationTarget::open(0, game.0.id()).unwrap());
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            while ($null -ne ($line = [Console]::ReadLine())) {
                [Console]::WriteLine('{"ok":true,"data":{"active":true,"error":null}}')
            }
        "#,
        );
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor
            .start_command_with_session(
                command,
                timeout,
                timeout,
                Some((Some("game"), "https://example.ts.net")),
            )
            .unwrap();
        let instance = {
            let mut process = supervisor.process.lock().unwrap();
            let child = process.as_mut().unwrap();
            child.session.as_mut().unwrap().termination_target = Some(Arc::clone(&target));
            child.instance
        };
        assert_eq!(
            supervisor
                .with_game_exit_target(
                    instance,
                    Some(uuid::Uuid::new_v4()),
                    |_, _| -> Result<(), String> { panic!("stale target executed") }
                )
                .unwrap_err(),
            "game_target_changed"
        );
        assert_eq!(
            supervisor
                .with_game_exit_target(instance, Some(target.id), |_, game_id| Ok(
                    game_id.to_owned()
                ))
                .unwrap(),
            "game"
        );
        supervisor.stop().unwrap();
    }

    #[test]
    fn validates_tailscale_origin_before_starting() {
        for origin in [
            "https://device.tailnet.ts.net",
            "https://device.tailnet.ts.net:8443/",
        ] {
            assert!(validate_origin(origin).is_ok(), "{origin}");
        }
        for origin in [
            "http://device.tailnet.ts.net",
            "https://example.com",
            "https://device.tailnet.ts.net/path",
            "https://user@device.tailnet.ts.net",
            "https://device.tailnet.ts.net?query",
            "https://device.tailnet.ts.net:0",
        ] {
            assert!(validate_origin(origin).is_err(), "{origin}");
        }
    }

    #[test]
    fn automatic_start_respects_enabled_settings_and_reports_failures() {
        let mut settings = crate::settings::RemoteSettings::default();
        let supervisor = RemoteSupervisor::default();
        start_if_enabled(&settings, |_| panic!("disabled service must not start")).unwrap();
        assert!(supervisor.status().unwrap().is_none());

        settings.enabled = true;
        assert!(start_if_enabled(&settings, |_| panic!("invalid origin must not start")).is_err());
        settings.origin = "https://device.tailnet.ts.net".to_owned();
        start_if_enabled(&settings, |origin| {
            supervisor
                .start_command_with_session(
                    responsive_child(),
                    CHILD_TIMEOUT,
                    CHILD_TIMEOUT,
                    Some((None, origin)),
                )
                .map(|_| ())
        })
        .unwrap();
        let session = supervisor.status().unwrap().unwrap();
        assert_eq!(session.origin, settings.origin);
        assert!(session.game_id.is_none());
        supervisor.stop().unwrap();
        assert_eq!(
            start_if_enabled(&settings, |_| Err("port in use".to_owned())).unwrap_err(),
            "port in use"
        );
    }

    #[test]
    fn configured_gstreamer_runtime_is_added_to_child_search_path() {
        let directory =
            std::env::temp_dir().join(format!("primula-gstreamer-{}", uuid::Uuid::new_v4()));
        let bin = directory.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let dll = bin.join("gstreamer-1.0-0.dll");
        assert_eq!(
            gstreamer_search_path(&directory, None).unwrap_err(),
            "remote_gstreamer_path_invalid"
        );
        std::fs::write(&dll, []).unwrap();
        let existing = std::env::join_paths([Path::new(r"C:\Windows\System32")]).unwrap();
        let path = gstreamer_search_path(&directory, Some(&existing)).unwrap();
        assert_eq!(
            std::env::split_paths(&path).collect::<Vec<_>>(),
            vec![bin.clone(), Path::new(r"C:\Windows\System32").to_path_buf()]
        );
        std::fs::remove_file(dll).unwrap();
        std::fs::remove_dir(bin).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn gstreamer_plugin_cache_is_kept_beside_the_device_database() {
        let command = RemoteSupervisor::remote_command(&RemoteConfig {
            executable: Path::new("primula-remote.exe"),
            origin: "https://primula.example.ts.net",
            database: Path::new(r"C:\Data\remote-devices.sqlite3"),
            assets: Path::new("assets"),
            port: 0,
        })
        .unwrap();
        let registry = command
            .get_envs()
            .find(|(name, _)| *name == "GST_REGISTRY")
            .and_then(|(_, value)| value);
        assert_eq!(
            registry,
            Some(OsStr::new(r"C:\Data\gstreamer-registry.bin"))
        );
    }

    /// PowerShell can take well over 5 seconds to start the first time, as on a CI runner.
    const CHILD_TIMEOUT: Duration = Duration::from_secs(30);

    fn powershell(script: &str) -> Command {
        let system_root = std::env::var_os("SystemRoot").expect("SystemRoot");
        let mut command = Command::new(
            Path::new(&system_root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        );
        command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        command
    }

    #[test]
    fn identifies_missing_dll_on_startup_without_misclassifying_other_exits() {
        let timeout = CHILD_TIMEOUT;
        for (code, expected) in [
            ("-1073741515", "remote_dependency_missing"),
            ("7", "Remote process closed its output"),
        ] {
            let command = powershell(&format!("exit {code}"));
            match RemoteProcess::start(command, timeout, timeout) {
                Err(error) => assert_eq!(error, expected),
                Ok(_) => panic!("Expected startup to fail"),
            }
        }
    }

    #[test]
    fn falls_back_to_the_hub_only_remote_when_the_remote_lacks_a_dll() {
        let directory =
            std::env::temp_dir().join(format!("primula-sidecars-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        // Batch files stand in for the sidecars: one that Windows cannot load, and one that
        // starts and answers commands as a remote with no stream.
        let missing = directory.join("missing.cmd");
        std::fs::write(&missing, "@exit /b -1073741515\r\n").unwrap();
        let running = directory.join("running.cmd");
        std::fs::write(
            &running,
            "@\"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"%~dp0running.ps1\"\r\n",
        )
        .unwrap();
        std::fs::write(
            directory.join("running.ps1"),
            r#"[Console]::WriteLine('{"event":"ready","port":1234}')
while ($null -ne ($line = [Console]::ReadLine())) {
    if (($line | ConvertFrom-Json).action -eq "stream_status") {
        [Console]::WriteLine('{"ok":true,"data":{"active":false,"error":null,"quality":null}}')
    } else {
        [Console]::WriteLine('{"ok":true,"data":{}}')
    }
}
"#,
        )
        .unwrap();
        let config = |executable| RemoteConfig {
            executable,
            origin: "https://primula.example.ts.net",
            database: Path::new(":memory:"),
            assets: Path::new("assets"),
            port: 0,
        };
        let supervisor = RemoteSupervisor::default();
        let fallback = supervisor.start_pairing_server_or_hub(config(&missing), &running, None);
        assert_eq!(fallback, Ok(1234));
        assert!(supervisor.status().unwrap().unwrap().hub_only);
        supervisor.stop().unwrap();
        let streaming = supervisor.start_pairing_server_or_hub(config(&running), &missing, None);
        assert_eq!(streaming, Ok(1234));
        assert!(!supervisor.status().unwrap().unwrap().hub_only);
        supervisor.stop().unwrap();
        // Set to be only a hub, it starts as one whether or not GStreamer is there.
        assert_eq!(supervisor.start_hub(config(&running), None), Ok(1234));
        assert!(supervisor.status().unwrap().unwrap().hub_only);
        supervisor.stop().unwrap();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    #[ignore = "requires a built remote sidecar"]
    fn detects_missing_dll_in_real_sidecar() {
        let executable = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(r"binaries\primula-remote-x86_64-pc-windows-msvc.exe");
        let system_root = std::env::var_os("SystemRoot").expect("SystemRoot");
        let search_path = std::env::join_paths([
            Path::new(&system_root).join("System32"),
            PathBuf::from(&system_root),
        ])
        .unwrap();
        let mut command = Command::new(executable);
        command
            .arg("--probe")
            .env("PATH", search_path)
            .env_remove("GSTREAMER_1_0_ROOT_MSVC_X86_64");
        match RemoteProcess::start(command, CHILD_TIMEOUT, CHILD_TIMEOUT) {
            Err(error) => assert_eq!(error, "remote_dependency_missing"),
            Ok(_) => panic!("Expected startup to fail without runtime DLLs"),
        }
    }

    fn responsive_child() -> Command {
        powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            while ($null -ne ($line = [Console]::ReadLine())) {
                $request = $line | ConvertFrom-Json
                switch ($request.action) {
                    "begin" { [Console]::WriteLine('{"ok":true,"data":{"pin":"123456","expires_in_seconds":300}}') }
                    "list" { [Console]::WriteLine('{"ok":true,"data":{"devices":[]}}') }
                    "revoke" { [Console]::WriteLine('{"ok":false,"error":"Device not found"}') }
                    "stream_status" { [Console]::WriteLine('{"ok":true,"data":{"active":true,"error":null}}') }
                    "add_peer" {
                        if ($request.pin -eq "123456") {
                            [Console]::WriteLine('{"ok":true,"data":{"peer":{"id":"0123456789abcdef0123456789abcdef","name":"pc-b","origin":"' + $request.origin + '"}}}')
                        } else {
                            [Console]::WriteLine('{"ok":false,"error":"peer_rejected"}')
                        }
                    }
                    "list_peers" { [Console]::WriteLine('{"ok":true,"data":{"peers":[{"id":"0123456789abcdef0123456789abcdef","name":"pc-b","origin":"https://pc-b.example.ts.net","status":"peer_unreachable"}]}}') }
                    "remove_peer" { [Console]::WriteLine('{"ok":true,"data":{}}') }
                }
            }
        "#,
        )
    }

    #[test]
    fn pairs_lists_and_removes_other_pcs() {
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor
            .start_command(responsive_child(), timeout, timeout)
            .unwrap();
        assert!(
            Remote::Local(&supervisor)
                .add_peer("http://pc-b.example.ts.net", "123456")
                .is_err()
        );
        assert_eq!(
            Remote::Local(&supervisor)
                .add_peer("https://pc-b.example.ts.net", "000000")
                .err()
                .as_deref(),
            Some("peer_rejected")
        );
        let peer = Remote::Local(&supervisor)
            .add_peer("https://pc-b.example.ts.net", "123456")
            .unwrap();
        assert_eq!(peer.name, "pc-b");
        assert_eq!(peer.origin, "https://pc-b.example.ts.net");
        let peers = Remote::Local(&supervisor).list_peers().unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].status, "peer_unreachable");
        assert!(Remote::Local(&supervisor).remove_peer("invalid").is_err());
        Remote::Local(&supervisor).remove_peer(&peer.id).unwrap();
        supervisor.stop().unwrap();
    }

    #[test]
    fn manages_one_child_and_serializes_pairing_commands() {
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        assert_eq!(
            supervisor
                .start_command(responsive_child(), timeout, timeout)
                .unwrap(),
            1234
        );
        assert!(
            supervisor
                .start_command(responsive_child(), timeout, timeout)
                .is_err()
        );
        assert_eq!(
            Remote::Local(&supervisor)
                .begin_pairing(DeviceKind::Device)
                .unwrap()
                .pin,
            "123456"
        );
        assert!(
            Remote::Local(&supervisor)
                .list_devices()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            Remote::Local(&supervisor)
                .revoke_device("00000000000000000000000000000000")
                .unwrap_err(),
            "Device not found"
        );
        assert!(Remote::Local(&supervisor).revoke_device("invalid").is_err());
        assert!(
            Remote::Local(&supervisor)
                .list_devices()
                .unwrap()
                .is_empty()
        );
        supervisor.stop().unwrap();
        assert!(
            Remote::Local(&supervisor)
                .begin_pairing(DeviceKind::Device)
                .is_err()
        );
        assert_eq!(
            supervisor
                .start_command(responsive_child(), timeout, timeout)
                .unwrap(),
            1234
        );
        supervisor.stop().unwrap();
    }

    #[test]
    fn restarts_an_exited_remote_with_growing_delays_until_it_starts() {
        let supervisor = RemoteSupervisor::default();
        let instance = uuid::Uuid::new_v4();
        supervisor.restart.lock().unwrap().wanted = Some(instance);
        let mut delays = Vec::new();
        let mut failures = 8;
        assert!(supervisor.restart_after_exit(
            instance,
            Duration::ZERO,
            |delay| delays.push(delay.as_secs()),
            || {
                if failures == 0 {
                    return Ok(());
                }
                failures -= 1;
                Err("port in use".to_owned())
            },
        ));
        assert_eq!(delays, [5, 10, 20, 40, 80, 160, 300, 300, 300]);
        assert_eq!(supervisor.startup.lock().unwrap().error, None);

        // A remote that exits soon after a restart keeps the long wait, and a stable one does not.
        for (uptime, expected) in [(Duration::from_secs(3), 300), (STABLE_UPTIME, 5)] {
            let mut delays = Vec::new();
            assert!(supervisor.restart_after_exit(
                instance,
                uptime,
                |delay| delays.push(delay.as_secs()),
                || Ok(()),
            ));
            assert_eq!(delays, [expected]);
        }
    }

    #[test]
    fn a_failed_restart_is_reported_until_the_remote_is_stopped() {
        let supervisor = RemoteSupervisor::default();
        let instance = uuid::Uuid::new_v4();
        supervisor.restart.lock().unwrap().wanted = Some(instance);
        let mut waits = 0;
        let mut starts = 0;
        assert!(!supervisor.restart_after_exit(
            instance,
            Duration::ZERO,
            |_| {
                waits += 1;
                if waits == 2 {
                    let status = supervisor.startup.lock().unwrap().clone();
                    assert_eq!(status.error.as_deref(), Some("port in use"));
                    supervisor.stop().unwrap();
                }
            },
            || {
                starts += 1;
                Err("port in use".to_owned())
            },
        ));
        assert_eq!((waits, starts), (2, 1));
    }

    #[test]
    fn a_failed_first_start_is_retried_until_the_remote_is_started_otherwise() {
        let timeout = CHILD_TIMEOUT;
        let supervisor = RemoteSupervisor::default();
        let instance = supervisor.want_start().unwrap();
        let mut delays = Vec::new();
        let mut starts = 0;
        assert!(!supervisor.start_until_running(
            instance,
            |delay| {
                delays.push(delay.as_secs());
                if delays.len() == 3 {
                    supervisor
                        .start_command(responsive_child(), timeout, timeout)
                        .unwrap();
                }
            },
            || {
                starts += 1;
                Err("Tailscale is not running".to_owned())
            },
        ));
        assert_eq!((delays, starts), (vec![5, 10, 20], 2));
        // The running remote is not replaced by a request for one that failed to start.
        assert_eq!(supervisor.want_start(), None);
        assert!(supervisor.process.lock().unwrap().is_some());
        supervisor.stop().unwrap();
    }

    #[test]
    fn a_remote_stopped_or_replaced_on_purpose_is_not_restarted() {
        let timeout = CHILD_TIMEOUT;
        let supervisor = RemoteSupervisor::default();
        let restart = |instance| {
            supervisor.restart_after_exit(
                instance,
                Duration::ZERO,
                |_| panic!("waited to restart"),
                || panic!("restarted"),
            )
        };
        supervisor
            .start_command(responsive_child(), timeout, timeout)
            .unwrap();
        let first = supervisor.restart.lock().unwrap().wanted.unwrap();
        supervisor.stop().unwrap();
        assert!(!restart(first));

        supervisor
            .start_command(responsive_child(), timeout, timeout)
            .unwrap();
        assert!(!restart(first));
        assert!(supervisor.process.lock().unwrap().is_some());
        supervisor.stop().unwrap();
    }

    #[test]
    fn requests_that_pile_up_do_not_end_the_remote() {
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            foreach ($id in 1..50) {
                [Console]::WriteLine('{"event":"client_request","id":' + $id + ',"request":{"action":"games","offset":0}}')
            }
            while ($null -ne ($line = [Console]::ReadLine())) {
                [Console]::WriteLine('{"ok":true,"data":{"pin":"123456","expires_in_seconds":300}}')
            }
        "#,
        );
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor.start_command(command, timeout, timeout).unwrap();
        // No request is handled in the meantime, as when an earlier one takes long.
        Remote::Local(&supervisor)
            .begin_pairing(DeviceKind::Device)
            .unwrap();
        let requests = supervisor
            .process
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .client_requests
            .take()
            .unwrap();
        assert_eq!(requests.try_iter().count(), 50);
        supervisor.stop().unwrap();
    }

    #[test]
    fn unsolicited_client_event_does_not_consume_a_parent_response() {
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            [Console]::WriteLine('{"event":"client_request","id":17,"request":{"action":"games","offset":20}}')
            while ($null -ne ($line = [Console]::ReadLine())) {
                [Console]::WriteLine('{"ok":true,"data":{"pin":"123456","expires_in_seconds":300}}')
            }
        "#,
        );
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor.start_command(command, timeout, timeout).unwrap();
        assert_eq!(
            Remote::Local(&supervisor)
                .begin_pairing(DeviceKind::Device)
                .unwrap()
                .pin,
            "123456"
        );
        let mut process = supervisor.process.lock().unwrap();
        let event = process
            .as_mut()
            .unwrap()
            .client_requests
            .take()
            .unwrap()
            .recv_timeout(timeout)
            .unwrap();
        assert_eq!(event.id, 17);
        assert!(matches!(event.request, ClientAction::Games { offset: 20 }));
        drop(process);
        supervisor.stop().unwrap();
    }

    #[test]
    fn starts_and_stops_stream_without_stopping_the_server() {
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            $active = $false
            while ($null -ne ($line = [Console]::ReadLine())) {
                $request = $line | ConvertFrom-Json
                switch ($request.action) {
                    "stream_status" {
                        if ($active) { [Console]::WriteLine('{"ok":true,"data":{"active":true,"error":null}}') }
                        else { [Console]::WriteLine('{"ok":true,"data":{"active":false,"error":null}}') }
                    }
                    "start_stream" { $active = $true; [Console]::WriteLine('{"ok":true,"data":{}}') }
                    "stop_stream" { $active = $false; [Console]::WriteLine('{"ok":true,"data":{}}') }
                    "stop_stream_for_switch" { $active = $false; [Console]::WriteLine('{"ok":true,"data":{"status":"stopped"}}') }
                }
            }
        "#,
        );
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor
            .start_command_with_session(
                command,
                timeout,
                timeout,
                Some((None, "https://example.ts.net")),
            )
            .unwrap();
        assert_eq!(supervisor.status().unwrap().unwrap().game_id, None);
        let instance = supervisor
            .process
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .instance;
        assert_eq!(
            supervisor
                .prepare_client_stream(instance, "game-1", "device-1", None, None)
                .unwrap()["status"],
            "inactive"
        );
        supervisor
            .start_stream_window(1, 2, "game-1", |_, _, _| Err("focus_error".into()), 0)
            .unwrap();
        let session = supervisor.status().unwrap().unwrap();
        assert_eq!(session.game_id.as_deref(), Some("game-1"));
        assert!(session.focus_failed);
        assert!(
            supervisor
                .client_stream_already_running(instance, "game-1")
                .unwrap()
        );
        assert_eq!(
            supervisor
                .prepare_client_stream(instance, "game-1", "device-1", None, None)
                .unwrap()["status"],
            "active"
        );
        assert!(
            supervisor
                .client_stream_already_running(instance, "game-2")
                .is_err()
        );
        supervisor
            .start_stream(
                serde_json::json!({ "action": "start_stream", "hwnd": 1, "pid": 2 }),
                "game-1",
                (1, 2, |_, _, _| Ok(())),
                Some(instance),
            )
            .unwrap();
        assert!(
            supervisor
                .start_stream_window(1, 2, "game-2", |_, _, _| Ok(()), 0)
                .is_err()
        );
        assert_eq!(
            supervisor
                .prepare_client_stream(instance, "game-2", "device-1", None, None)
                .unwrap()["status"],
            "stopped"
        );
        assert!(
            !supervisor
                .client_stream_already_running(instance, "game-1")
                .unwrap()
        );
        let session = supervisor.status().unwrap().unwrap();
        assert_eq!(session.game_id, None);
        assert_eq!(session.port, 1234);
        assert!(!session.focus_failed);
        supervisor
            .start_stream_window(3, 4, "game-2", |_, _, _| Ok(()), 0)
            .unwrap();
        let session = supervisor.status().unwrap().unwrap();
        assert_eq!(session.game_id.as_deref(), Some("game-2"));
        assert!(!session.focus_failed);
        supervisor.stop().unwrap();
    }

    #[test]
    fn restarts_the_same_game_only_for_a_different_quality() {
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            $active = $false
            while ($null -ne ($line = [Console]::ReadLine())) {
                $request = $line | ConvertFrom-Json
                switch ($request.action) {
                    "stream_status" {
                        if ($active) { [Console]::WriteLine('{"ok":true,"data":{"active":true,"error":null,"quality":"standard"}}') }
                        else { [Console]::WriteLine('{"ok":true,"data":{"active":false,"error":null,"quality":null}}') }
                    }
                    "start_stream" { $active = $true; [Console]::WriteLine('{"ok":true,"data":{}}') }
                    "stop_stream" { $active = $false; [Console]::WriteLine('{"ok":true,"data":{}}') }
                    "stop_stream_for_switch" { $active = $false; [Console]::WriteLine('{"ok":true,"data":{"status":"stopped"}}') }
                }
            }
        "#,
        );
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor
            .start_command_with_session(
                command,
                timeout,
                timeout,
                Some((None, "https://example.ts.net")),
            )
            .unwrap();
        let instance = supervisor
            .process
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .instance;
        supervisor
            .start_stream_window(1, 2, "game-1", |_, _, _| Ok(()), 0)
            .unwrap();
        let prepare = |quality| {
            supervisor
                .prepare_client_stream(instance, "game-1", "device-1", None, quality)
                .unwrap()["status"]
                .clone()
        };
        assert_eq!(prepare(None), "active");
        assert_eq!(prepare(Some(StreamQuality::Standard)), "active");
        assert_eq!(prepare(Some(StreamQuality::Saver)), "stopped");
        assert_eq!(supervisor.status().unwrap().unwrap().game_id, None);
        // The game stays streamed for audio isolation until the new stream starts.
        supervisor.streaming.end(instance, false);
        assert_eq!(
            supervisor
                .streaming_game()
                .map(|game| game.game_id)
                .as_deref(),
            Some("game-1")
        );
        supervisor.stop().unwrap();
    }

    #[test]
    fn parses_current_game_requests_from_the_remote_service() {
        assert!(matches!(
            serde_json::from_value::<ClientAction>(serde_json::json!({ "action": "current_game" })),
            Ok(ClientAction::CurrentGame {})
        ));
        assert!(
            serde_json::from_value::<ClientAction>(
                serde_json::json!({ "action": "current_game", "game_id": "game-1" })
            )
            .is_err()
        );
    }

    #[test]
    fn parses_the_requested_quality_of_a_remote_stream_start() {
        let parse = |quality: serde_json::Value| {
            serde_json::from_value::<ClientAction>(serde_json::json!({
                "action": "start_stream", "game_id": "game-1", "quality": quality,
            }))
        };
        assert!(matches!(
            parse(serde_json::json!("saver")),
            Ok(ClientAction::StartStream {
                quality: StreamQuality::Saver,
                ..
            })
        ));
        assert!(matches!(
            parse(serde_json::json!("standard")),
            Ok(ClientAction::StartStream {
                quality: StreamQuality::Standard,
                ..
            })
        ));
        assert!(parse(serde_json::json!("high")).is_err());
        assert!(parse(serde_json::Value::Null).is_err());
    }

    #[test]
    fn parses_game_volume_requests_from_the_remote_service() {
        let parse = |request: serde_json::Value| {
            serde_json::from_value::<ClientAction>(request).map(|action| match action {
                ClientAction::GameVolume {} => (None, None, true),
                ClientAction::SetGameVolume { percent, muted } => (percent, muted, false),
                ClientAction::ResetCaptureVolume {} => (Some(100), Some(false), true),
                ClientAction::SetGameIsolation { enabled } => (None, Some(enabled), false),
                _ => panic!("unexpected action"),
            })
        };
        assert_eq!(
            parse(serde_json::json!({ "action": "game_volume" })).unwrap(),
            (None, None, true)
        );
        assert_eq!(
            parse(serde_json::json!({ "action": "set_game_volume", "percent": 40, "muted": null }))
                .unwrap(),
            (Some(40), None, false)
        );
        assert!(parse(serde_json::json!({ "action": "set_game_volume", "percent": 256 })).is_err());
        assert_eq!(
            parse(serde_json::json!({ "action": "reset_capture_volume" })).unwrap(),
            (Some(100), Some(false), true)
        );
        assert_eq!(
            parse(serde_json::json!({ "action": "set_game_isolation", "enabled": false })).unwrap(),
            (None, Some(false), false)
        );
        assert!(parse(serde_json::json!({ "action": "set_game_isolation" })).is_err());
    }

    #[test]
    fn streaming_game_follows_stream_end_events() {
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            $active = $false
            while ($null -ne ($line = [Console]::ReadLine())) {
                $request = $line | ConvertFrom-Json
                switch ($request.action) {
                    "stream_status" {
                        if ($active) {
                            $active = $false
                            [Console]::WriteLine('{"event":"stream_ended"}')
                        }
                        [Console]::WriteLine('{"ok":true,"data":{"active":false,"error":null}}')
                    }
                    "start_stream" { $active = $true; [Console]::WriteLine('{"ok":true,"data":{}}') }
                    "stop_stream" {
                        $active = $false
                        [Console]::WriteLine('{"event":"stream_ended"}')
                        [Console]::WriteLine('{"ok":true,"data":{}}')
                    }
                }
            }
        "#,
        );
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor
            .start_command_with_session(
                command,
                timeout,
                timeout,
                Some((None, "https://example.ts.net")),
            )
            .unwrap();
        assert_eq!(supervisor.streaming_game(), None);

        supervisor
            .start_stream_window(1, 2, "game-1", |_, _, _| Ok(()), 0)
            .unwrap();
        assert_eq!(
            supervisor
                .streaming_game()
                .map(|game| game.game_id)
                .as_deref(),
            Some("game-1")
        );
        supervisor.stop_stream().unwrap();
        assert_eq!(supervisor.streaming_game(), None);

        supervisor
            .start_stream_window(1, 2, "game-2", |_, _, _| Ok(()), 0)
            .unwrap();
        assert_eq!(
            supervisor
                .streaming_game()
                .map(|game| game.game_id)
                .as_deref(),
            Some("game-2")
        );
        // The remote side ended the stream on its own, e.g. because the window closed.
        assert_eq!(supervisor.status().unwrap().unwrap().game_id, None);
        assert_eq!(supervisor.streaming_game(), None);

        supervisor
            .start_stream_window(1, 2, "game-3", |_, _, _| Ok(()), 0)
            .unwrap();
        supervisor.stop().unwrap();
        let deadline = Instant::now() + timeout;
        while supervisor.streaming_game().is_some() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(supervisor.streaming_game(), None);
    }

    #[test]
    fn streaming_game_ignores_stale_starts_and_other_instances() {
        let streaming = StreamingGame::default();
        let first = uuid::Uuid::new_v4();
        let second = uuid::Uuid::new_v4();

        let ends = streaming.ends();
        streaming.end(first, false);
        let game = |game_id: &str| StreamedGame {
            game_id: game_id.to_owned(),
            process_id: 1,
            remote_process_id: 2,
        };
        streaming.start(first, game("ended-before-recorded"), ends);
        assert_eq!(streaming.game(), None);

        streaming.start(second, game("game"), streaming.ends());
        streaming.end(first, false);
        assert_eq!(
            streaming.game().map(|game| game.game_id).as_deref(),
            Some("game")
        );
        streaming.end(second, false);
        assert_eq!(streaming.game(), None);
    }

    #[test]
    fn game_of_an_idle_stream_end_is_told_once() {
        let streaming = StreamingGame::default();
        let instance = uuid::Uuid::new_v4();
        let game = StreamedGame {
            game_id: "game".to_owned(),
            process_id: 1,
            remote_process_id: 2,
        };
        streaming.start(instance, game.clone(), streaming.ends());
        streaming.end(instance, false);
        assert_eq!(streaming.take_idle_ended(), None);

        streaming.start(instance, game.clone(), streaming.ends());
        streaming.end(uuid::Uuid::new_v4(), true);
        assert_eq!(streaming.take_idle_ended(), None);
        streaming.end(instance, true);
        assert_eq!(streaming.game(), None);
        assert_eq!(streaming.take_idle_ended(), Some(game));
        assert_eq!(streaming.take_idle_ended(), None);

        let event = |value| {
            serde_json::from_value::<StreamEndedEvent>(value)
                .unwrap()
                .idle
        };
        assert!(event(
            serde_json::json!({ "event": "stream_ended", "idle": true })
        ));
        assert!(!event(serde_json::json!({ "event": "stream_ended" })));
    }

    #[test]
    fn streaming_game_is_kept_while_its_stream_restarts() {
        let streaming = StreamingGame::default();
        let instance = uuid::Uuid::new_v4();
        let game = |game_id: &str| StreamedGame {
            game_id: game_id.to_owned(),
            process_id: 1,
            remote_process_id: 2,
        };
        let streamed = || streaming.game().map(|game| game.game_id);
        streaming.start(instance, game("game"), streaming.ends());

        // The hold covers the gap between the old stream's end and the new stream's start.
        streaming.hold_pending(instance, game("game"), Instant::now());
        streaming.end(instance, false);
        assert_eq!(streamed().as_deref(), Some("game"));
        streaming.start(instance, game("game"), streaming.ends());
        streaming.end(instance, false);
        assert_eq!(streamed(), None);

        // A hold ends when it expires, when the stream is stopped, or when the service exits.
        streaming.hold_pending(
            instance,
            game("game"),
            Instant::now().checked_sub(PENDING_HOLD).unwrap(),
        );
        assert_eq!(streamed(), None);
        streaming.hold_pending(instance, game("game"), Instant::now());
        streaming.cancel_pending();
        assert_eq!(streamed(), None);
        streaming.hold_pending(instance, game("game"), Instant::now());
        streaming.end_process(uuid::Uuid::new_v4());
        assert_eq!(streamed().as_deref(), Some("game"));
        streaming.end_process(instance);
        assert_eq!(streamed(), None);
    }

    #[test]
    fn failed_switch_keeps_the_existing_stream() {
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            while ($null -ne ($line = [Console]::ReadLine())) {
                $request = $line | ConvertFrom-Json
                switch ($request.action) {
                    "stream_status" { [Console]::WriteLine('{"ok":true,"data":{"active":true,"error":null}}') }
                    "stop_stream_for_switch" { [Console]::WriteLine('{"ok":false,"error":"stop failed"}') }
                }
            }
        "#,
        );
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor
            .start_command_with_session(
                command,
                timeout,
                timeout,
                Some((Some("game-1"), "https://example.ts.net")),
            )
            .unwrap();
        let instance = supervisor
            .process
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .instance;
        assert_eq!(
            supervisor
                .prepare_client_stream(instance, "game-2", "device-1", None, None)
                .unwrap_err(),
            "stop failed"
        );
        assert_eq!(
            supervisor.status().unwrap().unwrap().game_id.as_deref(),
            Some("game-1")
        );
        supervisor.stop().unwrap();
    }

    #[test]
    fn initial_stream_reports_focus_failure_without_stopping_service() {
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            while ($null -ne ($line = [Console]::ReadLine())) {
                $request = $line | ConvertFrom-Json
                if ($request.action -eq "start_stream") {
                    [Console]::WriteLine('{"ok":true,"data":{}}')
                } elseif ($request.action -eq "stream_status") {
                    [Console]::WriteLine('{"ok":true,"data":{"active":true,"error":null}}')
                }
            }
        "#,
        );
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor
            .start_command_with_stream(
                command,
                timeout,
                timeout,
                Some((Some("game-1"), "https://example.ts.net")),
                Some((123, 456, |hwnd, pid, _| {
                    assert_eq!((hwnd, pid), (123, 456));
                    Err("focus_error".into())
                })),
                None,
            )
            .unwrap();
        let session = supervisor.status().unwrap().unwrap();
        assert_eq!(session.game_id.as_deref(), Some("game-1"));
        assert!(session.focus_failed);
        supervisor.stop().unwrap();
    }

    #[test]
    fn reports_the_game_as_streamed_before_focusing_its_window() {
        thread_local! {
            // The supervisor's streamed game and what it was when the window was focused.
            static FOCUSED: std::cell::RefCell<Option<(Arc<StreamingGame>, Option<String>)>> =
                const { std::cell::RefCell::new(None) };
        }
        fn focus(
            _: usize,
            _: u32,
            _: &mut dyn FnMut(usize) -> Result<(), String>,
        ) -> Result<(), String> {
            FOCUSED.with_borrow_mut(|focused| {
                let (streaming, seen) = focused.as_mut().unwrap();
                *seen = streaming.game().map(|game| game.game_id);
            });
            Ok(())
        }
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            while ($null -ne ($line = [Console]::ReadLine())) {
                $request = $line | ConvertFrom-Json
                switch ($request.action) {
                    "stream_status" { [Console]::WriteLine('{"ok":true,"data":{"active":false,"error":null}}') }
                    "start_stream" { [Console]::WriteLine('{"ok":false,"error":"stream_start_failed"}') }
                    "stop_stream" { [Console]::WriteLine('{"ok":true,"data":{}}') }
                }
            }
        "#,
        );
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor
            .start_command_with_session(
                command,
                timeout,
                timeout,
                Some((None, "https://example.ts.net")),
            )
            .unwrap();
        FOCUSED.set(Some((Arc::clone(&supervisor.streaming), None)));
        assert!(
            supervisor
                .start_stream_window(1, 2, "game-1", focus, 0)
                .is_err()
        );
        let seen = FOCUSED.with_borrow(|focused| focused.as_ref().unwrap().1.clone());
        assert_eq!(seen.as_deref(), Some("game-1"));
        // A failed start stays held, as the client may retry, until the stream is stopped.
        assert_eq!(
            supervisor
                .streaming_game()
                .map(|game| game.game_id)
                .as_deref(),
            Some("game-1")
        );
        supervisor.stop_stream().unwrap();
        assert_eq!(supervisor.streaming_game(), None);
        supervisor.stop().unwrap();
    }

    #[test]
    fn reports_stream_failure_without_stopping_the_server() {
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            while ($null -ne ($line = [Console]::ReadLine())) {
                [Console]::WriteLine('{"ok":true,"data":{"active":false,"error":"Window unavailable"}}')
            }
        "#,
        );
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor
            .start_command_with_session(
                command,
                timeout,
                timeout,
                Some((Some("game-1"), "https://example.ts.net")),
            )
            .unwrap();
        let session = supervisor.status().unwrap().unwrap();
        assert_eq!(session.game_id, None);
        assert_eq!(session.stream_error.as_deref(), Some("Window unavailable"));
        assert_eq!(session.port, 1234);
        supervisor.stop().unwrap();
    }

    #[test]
    fn reports_running_session_and_unexpected_exit() {
        let supervisor = RemoteSupervisor::default();
        let timeout = CHILD_TIMEOUT;
        supervisor
            .start_command_with_session(
                responsive_child(),
                timeout,
                timeout,
                Some((Some("game-1"), "https://example.ts.net")),
            )
            .unwrap();
        let status = supervisor.status().unwrap().unwrap();
        assert_eq!(
            (
                status.port,
                status.game_id.as_deref(),
                status.origin.as_str()
            ),
            (1234, Some("game-1"), "https://example.ts.net")
        );
        {
            let mut process = supervisor.process.lock().unwrap();
            let child = &mut process.as_mut().unwrap().child;
            child.kill().unwrap();
            child.wait().unwrap();
        }
        assert!(
            supervisor
                .status()
                .unwrap_err()
                .contains("exited unexpectedly")
        );
        assert!(supervisor.status().unwrap().is_none());
    }

    #[test]
    fn closes_process_after_response_timeout() {
        let supervisor = RemoteSupervisor::default();
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            $null = [Console]::ReadLine()
            Start-Sleep -Seconds 10
        "#,
        );
        supervisor
            .start_command(command, CHILD_TIMEOUT, Duration::from_millis(100))
            .unwrap();
        {
            let mut process = supervisor.process.lock().unwrap();
            process.as_mut().unwrap().timeout = Duration::from_millis(100);
        }
        assert!(
            matches!(Remote::Local(&supervisor).begin_pairing(DeviceKind::Device), Err(error) if error.contains("timed out"))
        );
        assert!(supervisor.process.lock().unwrap().is_none());
    }

    #[test]
    fn times_out_and_terminates_when_child_does_not_read_commands() {
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            Start-Sleep -Seconds 10
        "#,
        );
        let (mut child, _) =
            RemoteProcess::start(command, CHILD_TIMEOUT, Duration::from_millis(100)).unwrap();
        child.timeout = Duration::from_millis(100);
        let started = Instant::now();
        let oversized: Result<Empty, RequestError> =
            child.request(serde_json::json!({ "message": "x".repeat(1_100_000) }));
        assert!(
            matches!(oversized, Err(RequestError::Transport(error)) if error.contains("size limit"))
        );
        let result: Result<Empty, RequestError> =
            child.request(serde_json::json!({ "message": "x".repeat(60_000) }));
        assert!(
            matches!(result, Err(RequestError::Transport(error)) if error.contains("timed out"))
        );
        assert!(child.stop().unwrap_err().contains("was terminated"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn rejects_oversized_and_malformed_responses() {
        let timeout = CHILD_TIMEOUT;
        for script in [
            r#"[Console]::WriteLine(('x' * 1048577)); $null = [Console]::ReadLine()"#,
            r#"[Console]::WriteLine('{"event":"ready","port":0}'); $null = [Console]::ReadLine()"#,
            r#"[Console]::WriteLine('{"event":"ready","port":1234,"token":"unexpected"}'); $null = [Console]::ReadLine()"#,
        ] {
            assert!(RemoteProcess::start(powershell(script), timeout, timeout).is_err());
        }
    }

    #[test]
    fn invalid_command_reply_closes_process() {
        let supervisor = RemoteSupervisor::default();
        let command = powershell(
            r#"
            [Console]::WriteLine('{"event":"ready","port":1234}')
            $null = [Console]::ReadLine()
            [Console]::WriteLine('{"ok":true,"data":{"pin":42}}')
            $null = [Console]::ReadLine()
        "#,
        );
        let timeout = CHILD_TIMEOUT;
        supervisor.start_command(command, timeout, timeout).unwrap();
        assert!(
            matches!(Remote::Local(&supervisor).begin_pairing(DeviceKind::Device), Err(error) if error.contains("Invalid remote response data"))
        );
        assert!(supervisor.process.lock().unwrap().is_none());
    }

    #[test]
    fn times_out_waiting_for_ready() {
        let started = Instant::now();
        let result = RemoteProcess::start(
            powershell("Start-Sleep -Seconds 10"),
            Duration::from_secs(2),
            Duration::from_millis(100),
        );
        assert!(matches!(result, Err(error) if error.contains("timed out")));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    #[ignore = "requires a built primula-remote binary and GStreamer"]
    fn controls_real_synthetic_remote_process() {
        let executable = std::env::var_os("PRIMULA_REMOTE_BINARY").expect("PRIMULA_REMOTE_BINARY");
        let mut command = Command::new(executable);
        command.args([
            "--tailscale-synthetic-check",
            "https://primula.example.ts.net",
            ":memory:",
            "0",
        ]);
        let supervisor = RemoteSupervisor::default();
        let timeout = Duration::from_secs(15);
        assert_ne!(
            supervisor.start_command(command, timeout, timeout).unwrap(),
            0
        );
        let pin = Remote::Local(&supervisor)
            .begin_pairing(DeviceKind::Device)
            .unwrap();
        assert_eq!(pin.pin.len(), 6);
        assert_eq!(pin.expires_in_seconds, 300);
        assert!(
            Remote::Local(&supervisor)
                .list_devices()
                .unwrap()
                .is_empty()
        );
        supervisor.stop().unwrap();
    }

    #[test]
    #[ignore = "requires a built remote binary and GStreamer runtime"]
    fn controls_real_managed_stream_without_restarting_server() {
        let executable = std::env::var_os("PRIMULA_REMOTE_BINARY").expect("PRIMULA_REMOTE_BINARY");
        let mut command = Command::new(executable);
        command.args([
            "--tailscale-managed-synthetic-check",
            "https://primula.example.ts.net",
            ":memory:",
            "0",
        ]);
        let supervisor = RemoteSupervisor::default();
        let timeout = Duration::from_secs(15);
        let port = supervisor
            .start_command_with_session(
                command,
                timeout,
                timeout,
                Some((None, "https://primula.example.ts.net")),
            )
            .unwrap();
        for game_id in ["first", "second"] {
            supervisor
                .start_stream(
                    serde_json::json!({ "action": "start_synthetic" }),
                    game_id,
                    (1, 1, |_, _, _| Ok(())),
                    None,
                )
                .unwrap();
            let session = supervisor.status().unwrap().unwrap();
            assert_eq!(session.game_id.as_deref(), Some(game_id));
            assert_eq!(session.port, port);
            supervisor.stop_stream().unwrap();
            assert_eq!(supervisor.status().unwrap().unwrap().game_id, None);
        }
        assert_eq!(
            Remote::Local(&supervisor)
                .begin_pairing(DeviceKind::Device)
                .unwrap()
                .pin
                .len(),
            6
        );
        supervisor.stop().unwrap();
    }

    #[test]
    #[ignore = "requires a built remote binary, assets, GStreamer and a visible test window"]
    fn controls_real_window_server() {
        let executable = std::env::var_os("PRIMULA_REMOTE_BINARY").expect("PRIMULA_REMOTE_BINARY");
        let assets = std::env::var_os("PRIMULA_REMOTE_ASSETS").expect("PRIMULA_REMOTE_ASSETS");
        let hwnd = std::env::var("PRIMULA_TEST_HWND").unwrap().parse().unwrap();
        let pid = std::env::var("PRIMULA_TEST_PID").unwrap().parse().unwrap();
        let supervisor = RemoteSupervisor::default();
        assert_ne!(
            supervisor
                .start_window(
                    RemoteConfig {
                        executable: Path::new(&executable),
                        origin: "https://primula.example.ts.net",
                        database: Path::new(":memory:"),
                        assets: Path::new(&assets),
                        port: 0,
                    },
                    hwnd,
                    pid,
                    "test-game",
                    None,
                )
                .unwrap(),
            0
        );
        assert_eq!(
            Remote::Local(&supervisor)
                .begin_pairing(DeviceKind::Device)
                .unwrap()
                .pin
                .len(),
            6
        );
        assert!(
            Remote::Local(&supervisor)
                .list_devices()
                .unwrap()
                .is_empty()
        );
        supervisor.stop().unwrap();
    }

    #[test]
    #[ignore = "requires a built remote binary, client assets and GStreamer runtime"]
    fn controls_real_pairing_server_without_a_game() {
        let executable = std::env::var_os("PRIMULA_REMOTE_BINARY").expect("PRIMULA_REMOTE_BINARY");
        let assets = std::env::var_os("PRIMULA_REMOTE_ASSETS").expect("PRIMULA_REMOTE_ASSETS");
        let supervisor = RemoteSupervisor::default();
        let port = supervisor
            .start_pairing_server(
                RemoteConfig {
                    executable: Path::new(&executable),
                    origin: "https://primula.example.ts.net",
                    database: Path::new(":memory:"),
                    assets: Path::new(&assets),
                    port: 0,
                },
                None,
            )
            .unwrap();
        assert_ne!(port, 0);
        let session = supervisor.status().unwrap().unwrap();
        assert_eq!(session.port, port);
        assert_eq!(session.game_id, None);
        assert_eq!(
            Remote::Local(&supervisor)
                .begin_pairing(DeviceKind::Device)
                .unwrap()
                .pin
                .len(),
            6
        );
        assert!(
            Remote::Local(&supervisor)
                .list_devices()
                .unwrap()
                .is_empty()
        );
        supervisor.stop().unwrap();
        assert!(supervisor.status().unwrap().is_none());
    }

    #[test]
    #[ignore = "requires a built remote binary, client assets and GStreamer runtime"]
    fn fixed_pairing_port_is_reused_and_conflicts_are_reported() {
        let executable = std::env::var_os("PRIMULA_REMOTE_BINARY").expect("PRIMULA_REMOTE_BINARY");
        let assets = std::env::var_os("PRIMULA_REMOTE_ASSETS").expect("PRIMULA_REMOTE_ASSETS");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = || RemoteConfig {
            executable: Path::new(&executable),
            origin: "https://primula.example.ts.net",
            database: Path::new(":memory:"),
            assets: Path::new(&assets),
            port,
        };
        let supervisor = RemoteSupervisor::default();
        assert!(supervisor.start_pairing_server(config(), None).is_err());
        drop(listener);
        for _ in 0..2 {
            assert_eq!(
                supervisor.start_pairing_server(config(), None).unwrap(),
                port
            );
            assert_eq!(supervisor.status().unwrap().unwrap().port, port);
            supervisor.stop().unwrap();
        }
    }

    #[test]
    #[ignore = "requires a built primula-remote binary and GStreamer"]
    fn real_remote_exits_when_parent_is_terminated() {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, WAIT_OBJECT_0},
            System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        };

        assert!(std::env::var_os("PRIMULA_REMOTE_BINARY").is_some());
        let mut command = powershell(
            r#"
            $info = New-Object System.Diagnostics.ProcessStartInfo
            $info.FileName = $env:PRIMULA_REMOTE_BINARY
            $info.Arguments = '--tailscale-synthetic-check https://primula.example.ts.net :memory: 0'
            $info.UseShellExecute = $false
            $info.CreateNoWindow = $true
            $info.RedirectStandardInput = $true
            $info.RedirectStandardOutput = $true
            $child = [System.Diagnostics.Process]::Start($info)
            $ready = $child.StandardOutput.ReadLine() | ConvertFrom-Json
            if ($ready.event -ne 'ready' -or $ready.port -eq 0) { exit 1 }
            [Console]::WriteLine($child.Id)
            $null = [Console]::ReadLine()
        "#,
        );
        let mut parent = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = parent.stdout.take().unwrap();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stdout).read_line(&mut line).map(|_| line);
            let _ = sender.send(result);
        });
        let line = receiver
            .recv_timeout(Duration::from_secs(20))
            .unwrap()
            .unwrap();
        let pid = line.trim().parse::<u32>().unwrap();
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        assert!(!handle.is_null());
        parent.kill().unwrap();
        parent.wait().unwrap();
        let result = unsafe { WaitForSingleObject(handle, 10_000) };
        unsafe { CloseHandle(handle) };
        assert_eq!(
            result, WAIT_OBJECT_0,
            "remote process did not exit after parent termination"
        );
    }
}
