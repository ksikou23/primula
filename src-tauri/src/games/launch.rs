use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use tauri::Manager;
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, GetLastError, HWND};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GW_HWNDNEXT, GetTopWindow, GetWindow, IsIconic, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow,
    ShowWindowAsync,
};

use super::{Game, launcher_storage, running, storage};
use crate::windows::{WindowInfo, enumerate_windows, executable_path, processes};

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
        focus_game(app, &game)
    } else if !running.uncertain_game_ids.is_empty() {
        Err("running_check_error".to_owned())
    } else {
        let steps = launcher_storage::steps(app, game_id).map_err(|error| {
            eprintln!("Failed to read launcher steps: {error}");
            "sandboxie_launch_error".to_owned()
        })?;
        match steps.as_slice() {
            [] => start_game(&game.executable_path)?,
            [step] if step == "sandboxie" => start_sandboxie(app, &game, false)?,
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
    start_sandboxie(app, &game, true)
}

fn start_sandboxie(app: &tauri::AppHandle, game: &Game, explorer: bool) -> Result<(), String> {
    let global = app.state::<crate::settings::SettingsState>().get()?.sandboxie;
    if !global.enabled {
        return Err("sandboxie_disabled".to_owned());
    }
    let settings = launcher_storage::get(app, &game.game_id).map_err(|error| {
        eprintln!("Failed to read Sandboxie launcher configuration: {error}");
        "sandboxie_launch_error".to_owned()
    })?.ok_or("not_found")?;
    if !settings.enabled {
        eprintln!("Sandboxie launcher configuration is not enabled");
        return Err("sandboxie_launch_error".to_owned());
    }
    let box_name = resolve_box_name(settings.box_name.as_deref(), &global.default_box)?;
    let api = crate::sandboxie::Sandboxie::connect(global.install_dir.as_deref()).map_err(|error| {
        eprintln!("Failed to connect to Sandboxie: {error}");
        "sandboxie_launch_error".to_owned()
    })?;
    let start = api.start_exe().map_err(|error| {
        eprintln!("Failed to locate Sandboxie Start.exe: {error}");
        "sandboxie_launch_error".to_owned()
    })?;
    let directory = Path::new(&game.executable_path).parent().ok_or("sandboxie_launch_error")?;
    let mut command = std::process::Command::new(start);
    command.arg(format!("/box:{box_name}")).current_dir(directory);
    if explorer {
        let folder = Path::new(&settings.virtual_executable_path).parent().ok_or("sandboxie_launch_error")?;
        command.arg("explorer.exe").arg(folder);
    } else {
        command.arg(&settings.virtual_executable_path);
    }
    run_sandboxie_start(&mut command)
}

fn resolve_box_name<'a>(specific: Option<&'a str>, default: &'a str) -> Result<&'a str, String> {
    let name = specific.unwrap_or(default).trim();
    if !crate::settings::valid_sandboxie_box_name(name) {
        eprintln!("Sandboxie box name is empty or invalid");
        return Err("sandboxie_launch_error".to_owned());
    }
    Ok(name)
}

fn run_sandboxie_start(command: &mut std::process::Command) -> Result<(), String> {
    let status = command.status().map_err(|error| {
        eprintln!("Failed to start Sandboxie: {error}");
        "sandboxie_launch_error".to_owned()
    })?;
    if status.success() {
        Ok(())
    } else {
        eprintln!("Sandboxie Start.exe failed: {status}");
        Err("sandboxie_launch_error".to_owned())
    }
}

pub(super) fn show_running_game(app: &tauri::AppHandle, game_id: &str) -> Result<(), String> {
    let _guard = LaunchGuard::begin(game_id)?;
    let game = registered_game(app, game_id)?;
    focus_game(app, &game)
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

fn focus_game(app: &tauri::AppHandle, game: &Game) -> Result<(), String> {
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
    let mut candidates = Vec::new();
    for window in windows {
        if let Some(path) = &window.exe_path {
            if super::same_executable(path, &game.executable_path).map_err(|error| {
                eprintln!("Failed to compare game window executable: {error}");
                "focus_error".to_owned()
            })? {
                candidates.push(window);
            }
        }
    }
    let mut z_order = Vec::new();
    let mut hwnd = unsafe { GetTopWindow(std::ptr::null_mut()) };
    while !hwnd.is_null() {
        z_order.push(hwnd as usize);
        hwnd = unsafe { GetWindow(hwnd, GW_HWNDNEXT) };
    }
    let window = select_window(&candidates, &z_order).ok_or("focus_error")?;
    let hwnd = window.window_id as HWND;
    if unsafe { IsIconic(hwnd) } != 0 && unsafe { ShowWindowAsync(hwnd, SW_RESTORE) } == 0 {
        return Err("focus_error".to_owned());
    }
    if unsafe { SetForegroundWindow(hwnd) } == 0 {
        return Err("focus_error".to_owned());
    }
    Ok(())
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
    let executable = wide(OsStr::new(executable_path));
    let directory = wide(directory.as_os_str());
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

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(run_sandboxie_start(&mut success), Ok(()));
        let mut failure = std::process::Command::new(command);
        failure.args(["/c", "exit", "7"]);
        assert_eq!(run_sandboxie_start(&mut failure), Err("sandboxie_launch_error".to_owned()));
    }

    #[test]
    fn only_a_null_box_inherits_the_current_default() {
        assert_eq!(resolve_box_name(Some("GameBox"), "First").unwrap(), "GameBox");
        assert_eq!(resolve_box_name(Some("GameBox"), "Second").unwrap(), "GameBox");
        assert_eq!(resolve_box_name(None, "Second").unwrap(), "Second");
        assert!(resolve_box_name(Some("__ask__"), "DefaultBox").is_err());
    }
}
