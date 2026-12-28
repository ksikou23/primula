use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tauri::Manager;
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, GetLastError, HWND, LPARAM, RECT};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOTOWNER, GW_HWNDNEXT, GW_OWNER, GWL_STYLE, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetLastActivePopup, GetTopWindow, GetWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, HWND_TOP, IsIconic, IsWindowVisible, PostMessageW,
    SW_RESTORE, SW_SHOWNORMAL, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SetForegroundWindow, SetWindowPos, ShowWindowAsync, WM_CLOSE, WS_CAPTION, WS_CHILD,
};
use windows_sys::core::BOOL;

use super::{ExecutableIndex, Game, launcher_storage, running, storage};
use crate::windows::{
    ExecutablePathError, TerminableProcess, WindowInfo, enumerate_windows, executable_path,
    process_creation_time, processes, to_wide,
};

static LAUNCHING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

struct LaunchGuard(String);

impl LaunchGuard {
    fn begin(game_id: &str) -> Result<Self, String> {
        let mut launching = LAUNCHING
            .get_or_init(Default::default)
            .lock()
            .map_err(|error| {
                eprintln!("Failed to lock game launch state: {error}");
                "launch_error".to_owned()
            })?;
        if !launching.insert(game_id.to_owned()) {
            return Err("launch_in_progress".to_owned());
        }
        Ok(Self(game_id.to_owned()))
    }
}

impl Drop for LaunchGuard {
    fn drop(&mut self) {
        match LAUNCHING.get_or_init(Default::default).lock() {
            Ok(mut launching) => {
                launching.remove(&self.0);
            }
            Err(error) => eprintln!("Failed to release game launch state: {error}"),
        }
    }
}

pub(super) fn launch_game(app: &tauri::AppHandle, game_id: &str) -> Result<(), String> {
    launch_game_with_window_error(app, game_id, "focus_error", true)
}

pub(super) fn launch_remote_game(app: &tauri::AppHandle, game_id: &str) -> Result<(), String> {
    launch_game_with_window_error(app, game_id, "window_not_found", false)
}

/// `ask_to_sync` refuses to start a game whose box has versions saved elsewhere to choose from;
/// otherwise the box is kept as it is.
fn launch_game_with_window_error(
    app: &tauri::AppHandle,
    game_id: &str,
    missing_window_error: &'static str,
    ask_to_sync: bool,
) -> Result<(), String> {
    let _guard = LaunchGuard::begin(game_id)?;
    let game = registered_game(app, game_id)?;

    let processes = processes::list_processes().map_err(|error| {
        eprintln!("Failed to inspect running processes: {error}");
        "running_check_error".to_owned()
    })?;
    let running = running::find_running_games(vec![game.clone()], &processes, executable_path)
        .map_err(|error| {
            eprintln!("Failed to determine whether game is running: {error}");
            "running_check_error".to_owned()
        })?;
    if !running.games.is_empty() {
        focus_game(app, &game, missing_window_error)
    } else if !running.uncertain_game_ids.is_empty() {
        Err("running_check_error".to_owned())
    } else {
        let steps = launcher_storage::steps(app, game_id).map_err(|error| {
            eprintln!("Failed to read launcher steps: {error}");
            "sandboxie_launch_error".to_owned()
        })?;
        match steps.as_slice() {
            [] => start_game(&game.executable_path)?,
            [step] if step == "sandboxie" => start_sandboxie(app, &game, false, ask_to_sync)?,
            _ => {
                eprintln!("Unsupported launcher sequence: {steps:?}");
                return Err("sandboxie_launch_error".to_owned());
            }
        }
        crate::running_games::request_refresh(app);
        Ok(())
    }
}

pub(super) fn show_game_in_sandboxie(app: &tauri::AppHandle, game_id: &str) -> Result<(), String> {
    let game = registered_game(app, game_id)?;
    let steps = launcher_storage::steps(app, game_id).map_err(|error| {
        eprintln!("Failed to read launcher steps: {error}");
        "sandboxie_launch_error".to_owned()
    })?;
    if steps.as_slice() != ["sandboxie"] {
        return Err("sandboxie_launch_error".to_owned());
    }
    start_sandboxie(app, &game, true, false)
}

fn start_sandboxie(
    app: &tauri::AppHandle,
    game: &Game,
    explorer: bool,
    ask_to_sync: bool,
) -> Result<(), String> {
    let global = app
        .state::<crate::settings::SettingsState>()
        .get()?
        .sandboxie;
    if !global.enabled {
        return Err("sandboxie_disabled".to_owned());
    }
    let settings = launcher_storage::get(app, &game.game_id)
        .map_err(|error| {
            eprintln!("Failed to read Sandboxie launcher configuration: {error}");
            "sandboxie_launch_error".to_owned()
        })?
        .ok_or("not_found")?;
    if !settings.enabled {
        eprintln!("Sandboxie launcher configuration is not enabled");
        return Err("sandboxie_launch_error".to_owned());
    }
    let box_name = resolve_box_name(settings.box_name.as_deref(), &global.default_box)?;
    if app
        .state::<crate::box_snapshots::BoxSnapshots>()
        .is_busy(box_name)
    {
        return Err("box_snapshot_busy".to_owned());
    }
    if super::is_archived(app, &game.game_id)? {
        return Err("game_archived".to_owned());
    }
    // The game starts with the save another PC made last, as it would from a synced folder.
    if !explorer {
        crate::box_snapshots::sync_before_launch(app, box_name, ask_to_sync)?;
    }
    // A sandboxed program does not start while the support reminder is open.
    reject_open_reminder()?;
    let start = crate::sandboxie::start_exe(global.install_dir.as_deref()).map_err(|error| {
        eprintln!("Failed to locate Sandboxie Start.exe: {error}");
        "sandboxie_launch_error".to_owned()
    })?;
    let directory = Path::new(&game.executable_path)
        .parent()
        .ok_or("sandboxie_launch_error")?;
    let mut command = if explorer {
        let folder = Path::new(&settings.virtual_executable_path)
            .parent()
            .ok_or("sandboxie_launch_error")?;
        // Explorer opens the folder it is given, so it runs from the Windows folder, which is
        // short enough for Start.exe.
        let windows = std::env::var_os("SystemRoot").ok_or("sandboxie_launch_error")?;
        sandboxie_command(
            &start,
            box_name,
            "explorer.exe",
            &[folder.as_os_str()],
            Path::new(&windows),
        )?
    } else {
        sandboxie_command(
            &start,
            box_name,
            &settings.virtual_executable_path,
            &[],
            directory,
        )?
    };
    // Explorer opening a folder is not waited for beyond Start.exe itself.
    let started = || {
        explorer
            || processes::list_processes().is_ok_and(|processes| {
                running::find_running_games(vec![game.clone()], &processes, executable_path)
                    .is_ok_and(|running| !running.games.is_empty())
            })
    };
    match run_sandboxie_start(
        &mut command,
        SANDBOXIE_START_TIMEOUT,
        started,
        crate::sandboxie::reminder::is_open,
    )? {
        SandboxieStart::Started => Ok(()),
        SandboxieStart::Reminder => reject_open_reminder(),
    }
}

/// Runs a file in a box with Start.exe. `directory` is the folder the file is in, as seen from
/// outside the box.
pub(super) fn start_file_in_box(
    app: &tauri::AppHandle,
    box_name: &str,
    path: &str,
    args: &[&str],
    directory: &Path,
) -> Result<(), String> {
    let global = app
        .state::<crate::settings::SettingsState>()
        .get()?
        .sandboxie;
    if !global.enabled {
        return Err("sandboxie_disabled".to_owned());
    }
    if app
        .state::<crate::box_snapshots::BoxSnapshots>()
        .is_busy(box_name)
    {
        return Err("box_snapshot_busy".to_owned());
    }
    reject_open_reminder()?;
    let start = crate::sandboxie::start_exe(global.install_dir.as_deref()).map_err(|error| {
        eprintln!("Failed to locate Sandboxie Start.exe: {error}");
        "sandboxie_launch_error".to_owned()
    })?;
    let args = args.iter().map(OsStr::new).collect::<Vec<_>>();
    let mut command = sandboxie_command(&start, box_name, path, &args, directory)?;
    let started = || {
        crate::box_snapshots::box_process_count(&start, box_name)
            .is_ok_and(|processes| processes > 0)
    };
    match run_sandboxie_start(
        &mut command,
        SANDBOXIE_START_TIMEOUT,
        started,
        crate::sandboxie::reminder::is_open,
    )? {
        SandboxieStart::Started => Ok(()),
        SandboxieStart::Reminder => reject_open_reminder(),
    }
}

/// The longest working folder Start.exe passes on to the box: it refuses an /env: value longer
/// than 128 characters, which here includes the quotes around the folder.
const START_EXE_MAX_DIRECTORY: usize = 126;

/// The Start.exe command that runs `program` in a box from `directory`, the folder as seen from
/// outside the box. For a folder too long for Start.exe, the helper runs in the box and starts
/// the program from the program's folder as the box sees it.
fn sandboxie_command(
    start: &Path,
    box_name: &str,
    program: &str,
    args: &[&OsStr],
    directory: &Path,
) -> Result<std::process::Command, String> {
    let mut command = std::process::Command::new(start);
    command.arg(format!("/box:{box_name}"));
    if directory.as_os_str().encode_wide().count() <= START_EXE_MAX_DIRECTORY {
        command.arg(program).args(args).current_dir(directory);
        return Ok(command);
    }
    let inside = Path::new(program)
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .ok_or("sandboxie_launch_error")?;
    let helper = crate::sandboxie::helper_path().map_err(|error| {
        eprintln!("Failed to locate the Sandboxie helper: {error}");
        "sandboxie_launch_error".to_owned()
    })?;
    // Start.exe runs from the Windows folder, which is short enough for it wherever Primula is.
    let windows = std::env::var_os("SystemRoot").ok_or("sandboxie_launch_error")?;
    command
        .arg(&helper)
        .arg("--run-in")
        .arg(inside)
        .arg(program)
        .args(args)
        .current_dir(windows);
    Ok(command)
}

/// Fails with `sandboxie_reminder` while the Sandboxie support reminder is
/// open, bringing it to the front so that it can be closed.
fn reject_open_reminder() -> Result<(), String> {
    match crate::sandboxie::reminder::find() {
        Ok(Some(reminder)) => {
            crate::sandboxie::reminder::bring_to_front(&reminder);
            Err("sandboxie_reminder".to_owned())
        }
        Ok(None) => Ok(()),
        Err(error) => {
            eprintln!("Failed to look for the Sandboxie support reminder: {error}");
            Ok(())
        }
    }
}

fn resolve_box_name<'a>(specific: Option<&'a str>, default: &'a str) -> Result<&'a str, String> {
    let name = specific.unwrap_or(default).trim();
    if !crate::settings::valid_sandboxie_box_name(name) {
        eprintln!("Sandboxie box name is empty or invalid");
        return Err("sandboxie_launch_error".to_owned());
    }
    Ok(name)
}

#[derive(Debug, PartialEq, Eq)]
enum SandboxieStart {
    /// Start.exe succeeded and the support reminder did not interrupt it.
    Started,
    /// The support reminder opened during the start, so the program is not
    /// going to start.
    Reminder,
}

/// How long after Start.exe has exited the support reminder may still open
/// for the program it started.
const SANDBOXIE_SETTLE_TIME: Duration = Duration::from_secs(5);
/// How long Start.exe may take, including a prompt that it shows on the PC. Without a limit, a
/// Start.exe that never exits would keep the remote from handling any other request.
const SANDBOXIE_START_TIMEOUT: Duration = Duration::from_secs(60);
const SANDBOXIE_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Runs Start.exe and watches until the program has started, the support
/// reminder has opened, or the settle time after Start.exe has passed. A Start.exe that does not
/// exit within `timeout` is ended, so that the program does not start later unexpectedly.
fn run_sandboxie_start(
    command: &mut std::process::Command,
    timeout: Duration,
    mut started: impl FnMut() -> bool,
    mut reminder_open: impl FnMut() -> bool,
) -> Result<SandboxieStart, String> {
    let mut child = command.spawn().map_err(|error| {
        eprintln!("Failed to start Sandboxie: {error}");
        "sandboxie_launch_error".to_owned()
    })?;
    let deadline = Instant::now() + timeout;
    let mut exited_at = None;
    loop {
        if exited_at.is_none() {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => exited_at = Some(Instant::now()),
                Ok(Some(status)) => {
                    eprintln!("Sandboxie Start.exe failed: {status}");
                    return Err("sandboxie_launch_error".to_owned());
                }
                Ok(None) => {}
                Err(error) => {
                    eprintln!("Failed to wait for Sandboxie Start.exe: {error}");
                    return Err("sandboxie_launch_error".to_owned());
                }
            }
        }
        if reminder_open() {
            return Ok(SandboxieStart::Reminder);
        }
        if let Some(exited_at) = exited_at
            && (started() || exited_at.elapsed() >= SANDBOXIE_SETTLE_TIME)
        {
            return Ok(SandboxieStart::Started);
        }
        if exited_at.is_none() && Instant::now() >= deadline {
            eprintln!("Sandboxie Start.exe did not exit in time");
            if let Err(error) = child.kill() {
                eprintln!("Failed to end Sandboxie Start.exe: {error}");
            }
            return Err("sandboxie_launch_error".to_owned());
        }
        std::thread::sleep(SANDBOXIE_POLL_INTERVAL);
    }
}

pub(super) fn show_running_game(app: &tauri::AppHandle, game_id: &str) -> Result<(), String> {
    let _guard = LaunchGuard::begin(game_id)?;
    let game = registered_game(app, game_id)?;
    focus_game(app, &game, "focus_error")
}

/// Asks the game's main window to close, as its close button would, so the game can save or ask first.
pub(super) fn close_game(app: &tauri::AppHandle, game_id: &str) -> Result<(), String> {
    let _guard = LaunchGuard::begin(game_id)?;
    let game = registered_game(app, game_id)?;
    let (window_id, _) = game_window(app, &game)
        .map_err(|_| "game_close_error".to_owned())?
        .ok_or("game_not_running")?;
    if unsafe { PostMessageW(window_id as HWND, WM_CLOSE, 0, 0) } == 0 {
        eprintln!(
            "Failed to request game close: {}",
            std::io::Error::last_os_error()
        );
        return Err("game_close_error".to_owned());
    }
    Ok(())
}

pub(super) fn terminate_game(app: &tauri::AppHandle, game_id: &str) -> Result<(), String> {
    let _guard = LaunchGuard::begin(game_id)?;
    let game = registered_game(app, game_id)?;
    let check_error = |error: &dyn std::fmt::Display| {
        eprintln!("Failed to find game processes to terminate: {error}");
        "running_check_error".to_owned()
    };
    let processes = processes::list_processes().map_err(|error| check_error(&error))?;
    let index = ExecutableIndex::new([game.executable_path.as_str()])
        .map_err(|error| check_error(&error))?;
    let current = std::process::id();
    let mut targets = Vec::new();
    let mut root_ids = Vec::new();
    let mut denied = false;
    for process in &processes {
        if process.id == current
            || index
                .names(&process.name)
                .map_err(|error| check_error(&error))?
                .is_empty()
        {
            continue;
        }
        match TerminableProcess::open(process.id) {
            Ok((target, path)) => {
                if super::same_executable(&path, &game.executable_path)
                    .map_err(|error| check_error(&error))?
                {
                    targets.push(target);
                    root_ids.push(process.id);
                }
            }
            Err(ExecutablePathError::ProcessUnavailable) => {}
            Err(error) => {
                // A same-named process at another path is not the game, so only count matches or unknown paths.
                let matches = match executable_path(process.id) {
                    Ok(path) => super::same_executable(&path, &game.executable_path)
                        .map_err(|error| check_error(&error))?,
                    Err(ExecutablePathError::ProcessUnavailable) => false,
                    Err(_) => true,
                };
                if matches {
                    eprintln!(
                        "Failed to open process {} for termination: {error:?}",
                        process.id
                    );
                    denied = true;
                }
            }
        }
    }
    // Launchers such as Unreal Engine's run the game as another executable in the game's folder.
    // Other processes the game started, such as a browser, are left running.
    let directory = Path::new(&game.executable_path)
        .parent()
        .and_then(|directory| directory.to_str())
        .ok_or_else(|| check_error(&"Registered executable path has no folder"))?;
    let in_game_folder = |path: &str| {
        super::paths::path_in_directory(path, directory).map_err(|error| check_error(&error))
    };
    for process_id in processes::launched_descendants(&root_ids, &processes, process_creation_time)
    {
        match TerminableProcess::open(process_id) {
            Ok((target, path)) => {
                if in_game_folder(&path)? {
                    targets.push(target);
                }
            }
            Err(ExecutablePathError::ProcessUnavailable) => {}
            Err(error) => {
                let matches = match executable_path(process_id) {
                    Ok(path) => in_game_folder(&path)?,
                    Err(ExecutablePathError::ProcessUnavailable) => false,
                    Err(_) => true,
                };
                if matches {
                    eprintln!("Failed to open process {process_id} for termination: {error:?}");
                    denied = true;
                }
            }
        }
    }
    if targets.is_empty() {
        return Err(if denied {
            "game_terminate_denied"
        } else {
            "game_not_running"
        }
        .to_owned());
    }
    for target in &targets {
        if let Err(error) = target.terminate() {
            eprintln!("Failed to terminate game process: {error}");
            denied = true;
        }
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut timed_out = false;
    for target in &targets {
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u32;
        match target.wait(remaining) {
            Ok(true) => {}
            Ok(false) => timed_out = true,
            Err(error) => {
                eprintln!("Failed to wait for game process termination: {error}");
                timed_out = true;
            }
        }
    }
    crate::running_games::request_refresh(app);
    if denied {
        Err("game_terminate_denied".to_owned())
    } else if timed_out {
        Err("game_terminate_timeout".to_owned())
    } else {
        Ok(())
    }
}

/// Finds the running processes of a registered game by executable path.
/// Finds the processes of a running game, and returns them with the snapshot they were found in.
pub(super) fn game_process_ids(
    app: &tauri::AppHandle,
    game_id: &str,
) -> Result<(Vec<u32>, Vec<processes::ProcessInfo>), String> {
    let game = registered_game(app, game_id)?;
    let processes = processes::list_processes().map_err(|error| process_check_error(&error))?;
    let process_ids = running_process_ids(&game, &processes)?;
    Ok((process_ids, processes))
}

/// Each game's processes, or why they could not be found, with the snapshot they were found in.
pub(super) type GamesProcessIds = (Vec<Result<Vec<u32>, String>>, Vec<processes::ProcessInfo>);

/// Finds the processes of each game from one read of the games and one process snapshot.
pub(super) fn games_process_ids(
    app: &tauri::AppHandle,
    game_ids: &[String],
) -> Result<GamesProcessIds, String> {
    let games = storage::list(app).map_err(|error| {
        eprintln!("Failed to retrieve games for running game audio: {error}");
        "launch_error".to_owned()
    })?;
    let processes = processes::list_processes().map_err(|error| process_check_error(&error))?;
    let results = game_ids
        .iter()
        .map(|game_id| {
            let game = games
                .iter()
                .find(|game| game.game_id == *game_id)
                .ok_or_else(|| "not_found".to_owned())?;
            running_process_ids(game, &processes)
        })
        .collect();
    Ok((results, processes))
}

fn process_check_error(error: &dyn std::fmt::Display) -> String {
    eprintln!("Failed to find game processes: {error}");
    "running_check_error".to_owned()
}

fn running_process_ids(
    game: &Game,
    processes: &[processes::ProcessInfo],
) -> Result<Vec<u32>, String> {
    let process_ids =
        matching_process_ids(game, processes).map_err(|error| process_check_error(&error))?;
    if process_ids.is_empty() {
        return Err("game_not_running".to_owned());
    }
    Ok(process_ids)
}

fn matching_process_ids(
    game: &Game,
    processes: &[processes::ProcessInfo],
) -> super::GameResult<Vec<u32>> {
    let index = ExecutableIndex::new([game.executable_path.as_str()])?;
    let current = std::process::id();
    let mut process_ids = Vec::new();
    for process in processes {
        if process.id == current || index.names(&process.name)?.is_empty() {
            continue;
        }
        if let Ok(path) = executable_path(process.id)
            && super::same_executable(&path, &game.executable_path)?
        {
            process_ids.push(process.id);
        }
    }
    Ok(process_ids)
}

fn registered_game(app: &tauri::AppHandle, game_id: &str) -> Result<Game, String> {
    storage::list(app)
        .map_err(|error| {
            eprintln!("Failed to retrieve game for launch: {error}");
            "launch_error".to_owned()
        })?
        .into_iter()
        .find(|game| game.game_id == game_id)
        .ok_or_else(|| "not_found".to_owned())
}

fn focus_game(
    app: &tauri::AppHandle,
    game: &Game,
    missing_window_error: &str,
) -> Result<(), String> {
    let (window_id, _) = game_window(app, game)?.ok_or(missing_window_error)?;
    focus_window(window_id as HWND)
}

fn focus_window(hwnd: HWND) -> Result<(), String> {
    if unsafe { IsIconic(hwnd) } != 0 && unsafe { ShowWindowAsync(hwnd, SW_RESTORE) } == 0 {
        return Err("focus_error".to_owned());
    }
    if unsafe { GetForegroundWindow() } == hwnd {
        // A game started in the background can activate itself while another window stays above
        // it, so the foreground window is still raised, without activating it again.
        if unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                // Does not wait for a game that is not responding, such as while it loads.
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
        } == 0
        {
            eprintln!(
                "Failed to raise the foreground game window: {}",
                std::io::Error::last_os_error()
            );
            return Err("focus_error".to_owned());
        }
    } else if unsafe { SetForegroundWindow(hwnd) } == 0 {
        return Err("focus_error".to_owned());
    }
    Ok(())
}

/// `activate` asks the remote process to bring the given window to the foreground, which it can do
/// after Windows refuses this process, such as when a game was launched with no user at the PC.
pub(crate) fn focus_remote_window(
    window_id: usize,
    pid: u32,
    activate: &mut dyn FnMut(usize) -> Result<(), String>,
) -> Result<(), String> {
    let game = window_id as HWND;
    let mut actual_pid = 0;
    if unsafe { GetWindowThreadProcessId(game, &mut actual_pid) } == 0 || actual_pid != pid {
        return Err("focus_error".to_owned());
    }
    // A Delphi modal form is owned by the application window that owns the game, not the game.
    let popup = unsafe { GetLastActivePopup(GetAncestor(game, GA_ROOTOWNER)) };
    let hwnd = remote_focus_target(game, popup, pid)?;
    if focus_window(hwnd).is_ok() && wait_for_remote_focus(window_id, hwnd, pid)? {
        return Ok(());
    }
    activate(hwnd as usize)?;
    focus_window(hwnd)?;
    if wait_for_remote_focus(window_id, hwnd, pid)? {
        Ok(())
    } else {
        Err("focus_error".to_owned())
    }
}

/// Waits for a focused window to become the foreground window, returning false on timeout.
fn wait_for_remote_focus(window_id: usize, hwnd: HWND, pid: u32) -> Result<bool, String> {
    let mut actual_pid = 0;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    loop {
        if unsafe { GetWindowThreadProcessId(hwnd, &mut actual_pid) } == 0 || actual_pid != pid {
            return Err("focus_error".to_owned());
        }
        if hwnd != window_id as HWND
            && capture_window(hwnd as usize, pid).map_err(|_| "focus_error".to_owned())?
                != window_id
        {
            return Err("focus_error".to_owned());
        }
        if unsafe { GetForegroundWindow() } == hwnd && unsafe { IsIconic(hwnd) } == 0 {
            return Ok(true);
        }
        if std::time::Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn remote_focus_target(game: HWND, popup: HWND, pid: u32) -> Result<HWND, String> {
    if unsafe { IsWindowEnabled(game) } == 0
        && popup != game
        && !popup.is_null()
        && unsafe { IsWindowVisible(popup) } != 0
        && unsafe { IsWindowEnabled(popup) } != 0
        && capture_window(popup as usize, pid).map_err(|_| "focus_error".to_owned())?
            == game as usize
    {
        Ok(popup)
    } else {
        Ok(game)
    }
}

pub(crate) fn remote_game_window(
    app: &tauri::AppHandle,
    game_id: &str,
) -> Result<(usize, u32), String> {
    let game = registered_game(app, game_id)?;
    let (mut hwnd, mut pid) = game_window(app, &game)?.ok_or("window_not_found")?;
    if unsafe { IsIconic(hwnd as HWND) } != 0 {
        // Frameworks such as Delphi's VCL hide the main form while minimized, leaving only the
        // application window to be found, so the window is looked up again once restored.
        if unsafe { ShowWindowAsync(hwnd as HWND, SW_RESTORE) } == 0 {
            return Err("window_not_found".to_owned());
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if let Some(window) = game_window(app, &game)?
                && unsafe { IsIconic(window.0 as HWND) } == 0
            {
                (hwnd, pid) = window;
                break;
            }
            if std::time::Instant::now() >= deadline {
                return Err("window_not_found".to_owned());
            }
        }
    }
    Ok((capture_window(hwnd, pid)?, pid))
}

fn capture_window(window_id: usize, pid: u32) -> Result<usize, String> {
    let mut hwnd = window_id as HWND;
    let mut actual_pid = 0;
    if unsafe { GetWindowThreadProcessId(hwnd, &mut actual_pid) } == 0
        || actual_pid != pid
        || unsafe { IsWindowVisible(hwnd) } == 0
    {
        return Err("window_not_found".to_owned());
    }
    if unsafe { IsWindowEnabled(hwnd) } == 0 {
        return Ok(window_id);
    }
    for _ in 0..16 {
        if unsafe { GetWindowThreadProcessId(hwnd, &mut actual_pid) } == 0
            || actual_pid != pid
            || unsafe { IsWindowVisible(hwnd) } == 0
        {
            return Err("window_not_found".to_owned());
        }
        let class = class_name(hwnd).ok_or("window_not_found")?;
        if class != "#32770" {
            if unsafe { IsWindowEnabled(hwnd) } != 0
                && let Some(form) = disabled_sibling_form(hwnd, pid)
            {
                return Ok(form as usize);
            }
            return Ok(hwnd as usize);
        }
        let owner = unsafe { GetWindow(hwnd, GW_OWNER) };
        if owner.is_null() {
            return Ok(hwnd as usize);
        }
        let mut owner_pid = 0;
        if unsafe { GetWindowThreadProcessId(owner, &mut owner_pid) } == 0 {
            return Err("window_not_found".to_owned());
        }
        if owner_pid != pid
            || unsafe { IsWindowVisible(owner) } == 0
            || unsafe { IsIconic(owner) } != 0
            || unsafe { IsWindowEnabled(owner) } != 0
        {
            return Ok(hwnd as usize);
        }
        hwnd = owner;
    }
    Err("window_not_found".to_owned())
}

fn class_name(hwnd: HWND) -> Option<String> {
    let mut class = [0u16; 256];
    let length = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    (length > 0).then(|| String::from_utf16_lossy(&class[..length as usize]))
}

struct SiblingSearch {
    owner: HWND,
    form: HWND,
    pid: u32,
    /// The class the main form must have, when the modal form has no caption to tell it apart.
    class: Option<String>,
    matches: Vec<HWND>,
}

unsafe extern "system" fn inspect_sibling(hwnd: HWND, data: LPARAM) -> BOOL {
    let search = unsafe { &mut *(data as *mut SiblingSearch) };
    let mut pid = 0;
    if hwnd != search.form
        && unsafe { GetWindow(hwnd, GW_OWNER) } == search.owner
        && unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } != 0
        && pid == search.pid
        && unsafe { IsWindowVisible(hwnd) } != 0
        && unsafe { IsIconic(hwnd) } == 0
        && unsafe { IsWindowEnabled(hwnd) } == 0
        && has_area(hwnd)
        && search
            .class
            .as_ref()
            .is_none_or(|class| class_name(hwnd).as_ref() == Some(class))
    {
        search.matches.push(hwnd);
    }
    1
}

fn has_area(hwnd: HWND) -> bool {
    let mut rect = RECT::default();
    let measured = unsafe { GetWindowRect(hwnd, &mut rect) } != 0;
    measured && rect.right > rect.left && rect.bottom > rect.top
}

/// Delphi's VCL owns the main form and its modal forms by a zero-sized application window, so a
/// modal form is a sibling of the main form, which is disabled while the modal form is shown.
/// Kirikiri's modal forms have no caption, but share the main form's class.
fn disabled_sibling_form(form: HWND, pid: u32) -> Option<HWND> {
    let style = unsafe { GetWindowLongPtrW(form, GWL_STYLE) } as u32;
    if style & WS_CHILD != 0 {
        return None;
    }
    let class = if style & WS_CAPTION == WS_CAPTION {
        None
    } else {
        Some(class_name(form)?)
    };
    let owner = unsafe { GetWindow(form, GW_OWNER) };
    let mut owner_pid = 0;
    if owner.is_null()
        || unsafe { GetWindowThreadProcessId(owner, &mut owner_pid) } == 0
        || owner_pid != pid
        || has_area(owner)
    {
        return None;
    }
    let mut search = SiblingSearch {
        owner,
        form,
        pid,
        class,
        matches: Vec::new(),
    };
    let enumerated = unsafe {
        EnumWindows(
            Some(inspect_sibling),
            &mut search as *mut SiblingSearch as LPARAM,
        )
    };
    if enumerated == 0 {
        return None;
    }
    match search.matches.as_slice() {
        [main] => Some(*main),
        _ => None,
    }
}

pub(super) fn game_window(
    app: &tauri::AppHandle,
    game: &Game,
) -> Result<Option<(usize, u32)>, String> {
    let mut windows = enumerate_windows().map_err(|error| {
        eprintln!("Failed to enumerate game windows: {error}");
        "focus_error".to_owned()
    })?;
    app.state::<crate::foreground::ForegroundMonitor>()
        .rank_windows(&mut windows)
        .map_err(|error| {
            eprintln!("Failed to rank game windows: {error}");
            "focus_error".to_owned()
        })?;
    let candidates = matching_game_windows(windows, &game.executable_path, || {
        let processes = processes::list_processes().map_err(|error| {
            eprintln!("Failed to inspect game processes: {error}");
            "focus_error".to_owned()
        })?;
        let roots = matching_process_ids(game, &processes).map_err(|error| {
            eprintln!("Failed to find game processes: {error}");
            "focus_error".to_owned()
        })?;
        Ok(processes::launched_descendants(
            &roots,
            &processes,
            process_creation_time,
        ))
    })?;
    let mut z_order = Vec::new();
    let mut hwnd = unsafe { GetTopWindow(std::ptr::null_mut()) };
    while !hwnd.is_null() {
        z_order.push(hwnd as usize);
        hwnd = unsafe { GetWindow(hwnd, GW_HWNDNEXT) };
    }
    Ok(select_window(&candidates, &z_order).map(|window| (window.window_id, window.process_id)))
}

/// Without a window of the registered executable, falls back to the windows of processes it
/// launched, since launchers such as Unreal Engine's run the game as a separate executable.
fn matching_game_windows(
    windows: Vec<WindowInfo>,
    executable_path: &str,
    launched_processes: impl FnOnce() -> Result<HashSet<u32>, String>,
) -> Result<Vec<WindowInfo>, String> {
    let mut candidates = Vec::new();
    let mut others = Vec::new();
    for window in windows {
        let matched = match &window.exe_path {
            Some(path) => super::same_executable(path, executable_path).map_err(|error| {
                eprintln!("Failed to compare game window executable: {error}");
                "focus_error".to_owned()
            })?,
            None => false,
        };
        if matched {
            candidates.push(window);
        } else {
            others.push(window);
        }
    }
    if candidates.is_empty() && !others.is_empty() {
        let launched = launched_processes()?;
        candidates = others
            .into_iter()
            .filter(|window| launched.contains(&window.process_id))
            .collect();
    }
    Ok(candidates)
}

fn select_window<'a>(windows: &'a [WindowInfo], z_order: &[usize]) -> Option<&'a WindowInfo> {
    if let Some(window) = windows
        .iter()
        .filter(|window| window.last_active.is_some())
        .max_by_key(|window| window.last_active)
    {
        return Some(window);
    }
    z_order
        .iter()
        .find_map(|id| windows.iter().find(|window| window.window_id == *id))
}

fn start_game(executable_path: &str) -> Result<(), String> {
    let directory = Path::new(executable_path).parent().ok_or("launch_error")?;
    let executable = to_wide(executable_path);
    let directory = to_wide(directory);
    let initialized = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    if initialized < 0 {
        eprintln!("Failed to initialize COM for game launch: {initialized:#x}");
        return Err("launch_error".to_owned());
    }
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: executable.as_ptr(),
        lpDirectory: directory.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    let result = unsafe { ShellExecuteExW(&mut info) };
    let error = if result == 0 {
        Some(unsafe { GetLastError() })
    } else {
        None
    };
    unsafe { CoUninitialize() };
    match error {
        None => Ok(()),
        Some(ERROR_CANCELLED) => Err("launch_cancelled".to_owned()),
        Some(error) => {
            eprintln!(
                "Failed to launch game executable: {}",
                std::io::Error::from_raw_os_error(error as i32)
            );
            Err("launch_error".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_focus_rejects_an_invalid_window() {
        assert_eq!(
            focus_remote_window(0, 0, &mut |_| panic!("activated an invalid window")),
            Err("focus_error".to_owned())
        );
    }

    #[test]
    fn remote_capture_uses_disabled_owner_of_standard_modal_dialog() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
            WS_VISIBLE,
        };

        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        fn create(class: &str, owner: HWND) -> TestWindow {
            let class: Vec<u16> = class.encode_utf16().chain(Some(0)).collect();
            let title: Vec<u16> = "Primula capture test"
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_POPUP | WS_VISIBLE,
                    -30000,
                    -30000,
                    300,
                    120,
                    owner,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null());
            TestWindow(hwnd)
        }

        let pid = std::process::id();
        let game = create("STATIC", std::ptr::null_mut());
        let dialog = create("#32770", game.0);
        assert_eq!(
            capture_window(dialog.0 as usize, pid).unwrap(),
            dialog.0 as usize
        );
        assert_eq!(remote_focus_target(game.0, dialog.0, pid).unwrap(), game.0);
        unsafe {
            EnableWindow(game.0, 0);
        }
        assert_eq!(
            capture_window(game.0 as usize, pid).unwrap(),
            game.0 as usize
        );
        assert_eq!(
            capture_window(dialog.0 as usize, pid).unwrap(),
            game.0 as usize
        );
        assert_eq!(
            remote_focus_target(game.0, dialog.0, pid).unwrap(),
            dialog.0
        );
        unsafe {
            EnableWindow(dialog.0, 0);
        }
        let nested = create("#32770", dialog.0);
        assert_eq!(
            capture_window(nested.0 as usize, pid).unwrap(),
            game.0 as usize
        );
        assert_eq!(
            remote_focus_target(game.0, nested.0, pid).unwrap(),
            nested.0
        );
        assert!(capture_window(nested.0 as usize, 0).is_err());
    }

    #[test]
    fn remote_capture_uses_disabled_main_form_of_delphi_modal_form() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
            WS_VISIBLE,
        };

        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        fn create(class: &str, style: u32, size: i32, owner: HWND) -> TestWindow {
            let class: Vec<u16> = class.encode_utf16().chain(Some(0)).collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    class.as_ptr(),
                    style | WS_POPUP | WS_VISIBLE,
                    -30000,
                    -30000,
                    size,
                    size,
                    owner,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null());
            TestWindow(hwnd)
        }

        // Delphi's VCL owns the main form and its modal forms by a zero-sized application window.
        let pid = std::process::id();
        let application = create("STATIC", 0, 0, std::ptr::null_mut());
        let game = create("STATIC", WS_CAPTION, 300, application.0);
        let dialog = create("STATIC", WS_CAPTION, 200, application.0);
        let popup = create("EDIT", 0, 200, application.0);
        // Kirikiri's modal forms have no caption, but share the main form's class.
        let form = create("STATIC", 0, 200, application.0);
        assert_eq!(
            capture_window(dialog.0 as usize, pid).unwrap(),
            dialog.0 as usize
        );
        unsafe {
            EnableWindow(game.0, 0);
            EnableWindow(application.0, 0);
        }
        assert_eq!(
            capture_window(dialog.0 as usize, pid).unwrap(),
            game.0 as usize
        );
        assert_eq!(
            remote_focus_target(game.0, dialog.0, pid).unwrap(),
            dialog.0
        );
        assert_eq!(
            capture_window(popup.0 as usize, pid).unwrap(),
            popup.0 as usize
        );
        assert_eq!(
            capture_window(form.0 as usize, pid).unwrap(),
            game.0 as usize
        );
        let other = create("STATIC", WS_CAPTION, 300, application.0);
        unsafe {
            EnableWindow(other.0, 0);
        }
        assert_eq!(
            capture_window(dialog.0 as usize, pid).unwrap(),
            dialog.0 as usize
        );
    }

    fn window(id: usize, last_active: Option<u64>) -> WindowInfo {
        WindowInfo {
            title: String::new(),
            exe_name: None,
            exe_path: None,
            exe_path_error: None,
            last_active,
            process_id: 1,
            window_id: id,
        }
    }

    #[test]
    fn prefers_most_recently_active_window_over_z_order() {
        let windows = [window(1, Some(4)), window(2, Some(7)), window(3, None)];
        assert_eq!(select_window(&windows, &[3, 1, 2]).unwrap().window_id, 2);
    }

    #[test]
    fn selects_frontmost_candidate_without_activation_history() {
        let windows = [window(1, None), window(2, None)];
        assert_eq!(select_window(&windows, &[3, 2, 1]).unwrap().window_id, 2);
        assert!(select_window(&windows, &[3]).is_none());
    }

    #[test]
    fn selects_only_matching_executable_using_existing_window_priority() {
        let mut unrelated = window(1, Some(99));
        unrelated.exe_path = Some(r"C:\Other\game.exe".to_owned());
        unrelated.process_id = 10;
        let mut older = window(2, Some(3));
        older.exe_path = Some(r"C:\Games\game.exe".to_owned());
        older.process_id = 20;
        let mut recent = window(3, Some(7));
        recent.exe_path = Some(r"\\?\C:\games\GAME.exe".to_owned());
        recent.process_id = 30;
        let unknown = window(4, Some(100));
        let matches = matching_game_windows(
            vec![unrelated, older, recent, unknown],
            r"C:\Games\game.exe",
            || panic!("launched processes are not needed when the executable matches"),
        )
        .unwrap();
        let selected = select_window(&matches, &[1, 2, 3, 4]).unwrap();
        assert_eq!((selected.window_id, selected.process_id), (3, 30));
    }

    #[test]
    fn rejects_missing_or_invalid_game_window_matches() {
        let mut other = window(1, None);
        other.exe_path = Some(r"C:\Other\game.exe".to_owned());
        let matches =
            matching_game_windows(vec![other], r"C:\Games\game.exe", || Ok(HashSet::new()))
                .unwrap();
        assert!(select_window(&matches, &[1]).is_none());
        let mut invalid = window(2, None);
        invalid.exe_path = Some("relative.exe".to_owned());
        assert!(matches!(
            matching_game_windows(vec![invalid], r"C:\Games\game.exe", || Ok(HashSet::new())),
            Err(error) if error == "focus_error"
        ));
    }

    #[test]
    fn falls_back_to_windows_of_launched_processes() {
        let mut unrelated = window(1, Some(99));
        unrelated.exe_path = Some(r"C:\Other\game.exe".to_owned());
        unrelated.process_id = 10;
        let mut launched = window(2, Some(3));
        launched.exe_path = Some(r"C:\Games\Binaries\game-Shipping.exe".to_owned());
        launched.process_id = 20;
        let mut unknown = window(3, Some(7));
        unknown.process_id = 30;
        let matches = matching_game_windows(
            vec![unrelated, launched, unknown],
            r"C:\Games\game.exe",
            || Ok(HashSet::from([20, 30])),
        )
        .unwrap();
        let selected = select_window(&matches, &[1, 2, 3]).unwrap();
        assert_eq!((selected.window_id, selected.process_id), (3, 30));
        assert_eq!(matches.len(), 2);
        assert!(matches!(
            matching_game_windows(vec![window(4, None)], r"C:\Games\game.exe", || Err(
                "focus_error".to_owned()
            )),
            Err(error) if error == "focus_error"
        ));
    }

    #[test]
    fn launches_executable_with_its_directory_as_working_directory() {
        let directory =
            std::env::temp_dir().join(format!("primula launch {}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let source = directory.join("fixture.rs");
        let executable = directory.join("fixture.exe");
        let result = directory.join("result.txt");
        std::fs::write(&source, r#"#![windows_subsystem = "windows"]
fn main() {
    std::fs::write("result.txt", std::env::current_dir().unwrap().to_string_lossy().as_bytes()).unwrap();
}"#).unwrap();
        let status = std::process::Command::new("rustc")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .status()
            .unwrap();
        assert!(status.success());

        start_game(executable.to_str().unwrap()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !result.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(
            std::fs::read_to_string(&result).unwrap(),
            directory.to_string_lossy()
        );
        std::fs::remove_file(result).unwrap();
        std::fs::remove_file(source).unwrap();
        while let Err(error) = std::fs::remove_file(&executable) {
            assert!(
                std::time::Instant::now() < deadline,
                "Failed to remove fixture: {error}"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let debug_symbols = directory.join("fixture.pdb");
        if debug_symbols.exists() {
            std::fs::remove_file(debug_symbols).unwrap();
        }
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn reports_missing_executable_as_launch_failure() {
        let missing =
            std::env::temp_dir().join(format!("primula-missing-{}.exe", uuid::Uuid::new_v4()));
        assert_eq!(
            start_game(missing.to_str().unwrap()),
            Err("launch_error".to_owned())
        );
    }

    #[test]
    fn sandboxie_start_failure_is_not_reported_as_success() {
        let command = std::env::var_os("COMSPEC").unwrap();
        let mut success = std::process::Command::new(&command);
        success.args(["/c", "exit", "0"]);
        assert_eq!(
            run_sandboxie_start(&mut success, SANDBOXIE_START_TIMEOUT, || true, || false),
            Ok(SandboxieStart::Started)
        );
        let mut failure = std::process::Command::new(command);
        failure.args(["/c", "exit", "7"]);
        assert_eq!(
            run_sandboxie_start(&mut failure, SANDBOXIE_START_TIMEOUT, || true, || false),
            Err("sandboxie_launch_error".to_owned())
        );
    }

    #[test]
    fn sandboxie_start_reports_a_support_reminder_that_opens_after_start_exe() {
        let command = std::env::var_os("COMSPEC").unwrap();
        let mut start = std::process::Command::new(command);
        start.args(["/c", "exit", "0"]);
        let mut checks = 0;
        assert_eq!(
            run_sandboxie_start(
                &mut start,
                SANDBOXIE_START_TIMEOUT,
                || false,
                || {
                    checks += 1;
                    checks > 3
                }
            ),
            Ok(SandboxieStart::Reminder)
        );
    }

    #[test]
    fn sandboxie_start_ends_a_start_exe_that_does_not_exit() {
        let system = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32");
        let mut stuck = std::process::Command::new(system.join("PING.EXE"));
        stuck
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null());
        let started = Instant::now();
        assert_eq!(
            run_sandboxie_start(&mut stuck, Duration::from_millis(100), || false, || false),
            Err("sandboxie_launch_error".to_owned())
        );
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn only_a_null_box_inherits_the_current_default() {
        assert_eq!(
            resolve_box_name(Some("GameBox"), "First").unwrap(),
            "GameBox"
        );
        assert_eq!(
            resolve_box_name(Some("GameBox"), "Second").unwrap(),
            "GameBox"
        );
        assert_eq!(resolve_box_name(None, "Second").unwrap(), "Second");
        assert!(resolve_box_name(Some("__ask__"), "DefaultBox").is_err());
    }
}
