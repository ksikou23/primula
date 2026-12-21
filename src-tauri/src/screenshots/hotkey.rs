//! The screenshot hotkey. It is registered only while a registered game is in front, so that the
//! key reaches other programs as usual.

use std::sync::mpsc;

use serde::Serialize;
use tauri::{Emitter, Manager};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GA_ROOT, GetAncestor, GetForegroundWindow, GetMessageW,
    GetWindowThreadProcessId, MB_OK, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    TranslateMessage, WM_APP, WM_HOTKEY,
};

use crate::running_games::{RunningGamesMonitor, RunningGamesState};
use crate::settings::{Hotkey, SettingsState};

const HOTKEY_ID: i32 = 1;
const CHECK_ID: i32 = 2;
const WM_UPDATE: u32 = WM_APP + 1;

pub(crate) struct ScreenshotHotkey {
    thread_id: u32,
}

pub(crate) fn setup(app: &mut tauri::App) {
    let handle = app.handle().clone();
    let (ready, thread_id) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("screenshot-hotkey".to_owned())
        .spawn(move || run(handle, ready));
    if let Err(error) = spawned {
        eprintln!("Failed to start the screenshot hotkey: {error}");
        return;
    }
    match thread_id.recv() {
        Ok(thread_id) => {
            app.manage(ScreenshotHotkey { thread_id });
        }
        Err(error) => eprintln!("Failed to start the screenshot hotkey: {error}"),
    }
}

/// Registers or unregisters the hotkey after the game in front or the settings changed.
pub(crate) fn request_update(app: &tauri::AppHandle) {
    if let Some(hotkey) = app.try_state::<ScreenshotHotkey>()
        && unsafe { PostThreadMessageW(hotkey.thread_id, WM_UPDATE, 0, 0) } == 0
    {
        eprintln!("Failed to update the screenshot hotkey");
    }
}

/// Whether no other program has registered the hotkey.
pub(super) fn available(hotkey: &Hotkey) -> bool {
    let Some(key) = hotkey.virtual_key() else {
        return false;
    };
    let registered =
        unsafe { RegisterHotKey(std::ptr::null_mut(), CHECK_ID, modifiers(hotkey), key) } != 0;
    if registered {
        unsafe { UnregisterHotKey(std::ptr::null_mut(), CHECK_ID) };
    }
    registered
}

fn modifiers(hotkey: &Hotkey) -> u32 {
    let mut modifiers = MOD_NOREPEAT;
    if hotkey.ctrl {
        modifiers |= MOD_CONTROL;
    }
    if hotkey.alt {
        modifiers |= MOD_ALT;
    }
    if hotkey.shift {
        modifiers |= MOD_SHIFT;
    }
    modifiers
}

fn run(app: tauri::AppHandle, ready: mpsc::Sender<u32>) {
    let mut message = unsafe { std::mem::zeroed::<MSG>() };
    // Creates the thread's message queue before others post to it.
    unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
    if ready.send(unsafe { GetCurrentThreadId() }).is_err() {
        return;
    }
    let mut registered = None;
    update(&app, &mut registered);
    while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
        match message.message {
            WM_HOTKEY if message.wParam == HOTKEY_ID as usize => pressed(&app),
            WM_UPDATE => update(&app, &mut registered),
            _ => unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    }
}

fn update(app: &tauri::AppHandle, registered: &mut Option<Hotkey>) {
    let wanted = match app.state::<SettingsState>().get() {
        Ok(settings) => settings.screenshots.hotkey,
        Err(error) => {
            eprintln!("Failed to read the screenshot hotkey: {error}");
            None
        }
    }
    .filter(|_| foreground_game(app).is_some());
    if *registered == wanted {
        return;
    }
    if registered.take().is_some() {
        unsafe { UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID) };
    }
    let Some(hotkey) = wanted else {
        return;
    };
    let Some(key) = hotkey.virtual_key() else {
        return;
    };
    if unsafe { RegisterHotKey(std::ptr::null_mut(), HOTKEY_ID, modifiers(&hotkey), key) } != 0 {
        *registered = Some(hotkey);
    } else {
        eprintln!("Failed to register the screenshot hotkey");
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScreenshotFailed {
    game_id: String,
    error: String,
}

fn pressed(app: &tauri::AppHandle) {
    let Some(game_id) = foreground_game(app) else {
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || match super::take(&app, &game_id) {
        Ok(_) => unsafe {
            MessageBeep(MB_OK);
        },
        Err(error) if error == "screenshot_busy" => {}
        Err(error) => {
            if let Err(error) = app.emit("screenshot-failed", ScreenshotFailed { game_id, error }) {
                eprintln!("Failed to report a failed screenshot: {error}");
            }
        }
    });
}

/// The registered game whose window is in front. The window itself is not what is captured, as
/// some games' window in front is a hidden one of their engine that Windows does not capture.
fn foreground_game(app: &tauri::AppHandle) -> Option<String> {
    let window = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT) };
    if window.is_null() {
        return None;
    }
    let mut process_id = 0;
    if unsafe { GetWindowThreadProcessId(window, &mut process_id) } == 0
        || process_id == std::process::id()
    {
        return None;
    }
    let RunningGamesState::Loaded { result, .. } =
        app.try_state::<RunningGamesMonitor>()?.snapshot().ok()?
    else {
        return None;
    };
    // Provisional games are left out, as their screenshots would have no game to belong to.
    if let Some(game_id) = result.launched_processes.game_id(process_id, || {
        crate::windows::process_creation_time(process_id)
    }) && result.games.iter().any(|game| game.game_id == game_id)
    {
        return Some(game_id.to_owned());
    }
    let path = crate::windows::executable_path(process_id).ok()?;
    result
        .games
        .iter()
        .find(|game| crate::games::same_executable(&path, &game.executable_path).unwrap_or(false))
        .map(|game| game.game_id.clone())
}
