use crate::capture::validate_window;
use crate::dialog_capture::Source;
use serde::{Deserialize, Serialize};
use std::{
    error::Error,
    io::{self, BufRead, Read, Write},
    mem::size_of,
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint,
    },
    System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory,
        WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
    },
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
        Input::Ime::{IMC_SETOPENSTATUS, ImmGetDefaultIMEWnd},
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
            KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE,
            MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
            MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
            VK_BACK, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LBUTTON, VK_LEFT, VK_MBUTTON, VK_RBUTTON,
            VK_RIGHT, VK_UP, VK_XBUTTON1, VK_XBUTTON2,
        },
        WindowsAndMessaging::{
            GA_ROOT, GUITHREADINFO, GW_HWNDPREV, GWL_EXSTYLE, GetAncestor, GetClientRect,
            GetClipCursor, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics,
            GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, HWND_TOP, IsWindowVisible,
            SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
            SMTO_ABORTIFHUNG, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            SendMessageTimeoutW, SetForegroundWindow, SetWindowPos, WM_IME_CONTROL, WS_EX_TOPMOST,
            WindowFromPoint,
        },
    },
};

pub(crate) const MAX_COMMAND_BYTES: u64 = 65_536;
const RAISE_TIMEOUT: Duration = Duration::from_millis(100);
const CLICK_HOLD_DURATION: Duration = Duration::from_millis(50);
const MAX_TEXT_CHARS: usize = 200;

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Command {
    Click {
        x: f64,
        y: f64,
    },
    Right {
        x: f64,
        y: f64,
    },
    Down {
        x: f64,
        y: f64,
    },
    Move {
        x: f64,
        y: f64,
    },
    Scroll {
        x: f64,
        y: f64,
        delta: i32,
    },
    Text {
        text: String,
    },
    Key {
        key: EditKey,
    },
    /// Closes the innermost open menu. Escape is not sent otherwise, since games bind it.
    CloseMenu {},
    /// Opens a menu from the game window's menu bar, which the stream does not show.
    OpenMenu {
        index: usize,
    },
    Up {},
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum EditKey {
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
}

fn validate_text(text: &str) -> Result<(), Box<dyn Error>> {
    let count = text.chars().count();
    if count == 0 || count > MAX_TEXT_CHARS || text.chars().any(char::is_control) {
        return Err("Invalid text input".into());
    }
    Ok(())
}

// Each UTF-16 unit is sent as a key press and release so no key remains held after the batch.
fn text_inputs(text: &str) -> Vec<INPUT> {
    text.encode_utf16()
        .flat_map(|unit| {
            [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP].map(|flags| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wScan: unit,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            })
        })
        .collect()
}

fn key_inputs(key: EditKey) -> [INPUT; 2] {
    // Scan codes are included for games that read raw keyboard scan codes.
    let (vk, scan, extended) = match key {
        EditKey::Backspace => (VK_BACK, 0x0e, 0),
        EditKey::Delete => (VK_DELETE, 0x53, KEYEVENTF_EXTENDEDKEY),
        EditKey::Left => (VK_LEFT, 0x4b, KEYEVENTF_EXTENDEDKEY),
        EditKey::Right => (VK_RIGHT, 0x4d, KEYEVENTF_EXTENDEDKEY),
        EditKey::Up => (VK_UP, 0x48, KEYEVENTF_EXTENDEDKEY),
        EditKey::Down => (VK_DOWN, 0x50, KEYEVENTF_EXTENDEDKEY),
    };
    virtual_key_inputs(vk, scan, extended)
}

fn virtual_key_inputs(vk: u16, scan: u16, extended: u32) -> [INPUT; 2] {
    [extended, extended | KEYEVENTF_KEYUP].map(|flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    })
}

#[derive(Serialize)]
struct Response<'a> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
}

fn normalized_coordinate(value: f64, size: i32) -> Result<i32, Box<dyn Error>> {
    if !valid_coordinate(value) || size <= 0 {
        return Err("Invalid coordinates or client area".into());
    }
    Ok((value * f64::from(size - 1)).round() as i32)
}

/// Some games ignore presses on the outermost pixels of their window, so a press there is moved
/// slightly inwards. The distance grows with the window, as a game may stretch a smaller screen.
fn press_coordinate(value: f64, size: i32) -> Result<i32, Box<dyn Error>> {
    let position = normalized_coordinate(value, size)?;
    let inset = (size / 400).max(2).min((size - 1) / 2);
    Ok(position.clamp(inset, size - 1 - inset))
}

fn valid_coordinate(value: f64) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

fn desktop_coordinate(position: i32, origin: i32, size: i32) -> Result<i32, Box<dyn Error>> {
    let offset = i64::from(position) - i64::from(origin);
    if size <= 1 || offset < 0 || offset >= i64::from(size) {
        return Err("Position is outside the virtual desktop".into());
    }
    Ok(((offset * 65_535 + i64::from(size - 1) / 2) / i64::from(size - 1)) as i32)
}

fn mouse_input(flags: u32, dx: i32, dy: i32, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

/// An open IME takes some of the injected characters into its composition while others are
/// committed directly, which scrambles their order, so the IME of the focused window is closed
/// before typing. It is not reopened afterwards: the injected keys are handled asynchronously, and
/// a message reopening it would be handled before the keys still waiting in the queue.
fn close_ime() {
    let foreground = unsafe { GetForegroundWindow() };
    let thread = unsafe { GetWindowThreadProcessId(foreground, std::ptr::null_mut()) };
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let focus = if unsafe { GetGUIThreadInfo(thread, &mut info) } != 0 && !info.hwndFocus.is_null()
    {
        info.hwndFocus
    } else {
        foreground
    };
    let ime = unsafe { ImmGetDefaultIMEWnd(focus) };
    if ime.is_null() {
        return;
    }
    // Typing still goes ahead if this fails: the order only matters while an IME is open.
    let mut result = 0;
    unsafe {
        SendMessageTimeoutW(
            ime,
            WM_IME_CONTROL,
            IMC_SETOPENSTATUS as usize,
            0,
            SMTO_ABORTIFHUNG,
            1000,
            &mut result,
        )
    };
}

fn send_mouse(flags: u32, dx: i32, dy: i32, data: u32) -> Result<(), Box<dyn Error>> {
    let input = mouse_input(flags, dx, dy, data);
    if unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) } != 1 {
        return Err(format!(
            "SendInput failed; the target may have higher privileges: {}",
            io::Error::last_os_error()
        )
        .into());
    }
    Ok(())
}

/// Whether a visible window of another process is above a window that is not topmost.
fn covered_by_other_process(hwnd: HWND, pid: u32) -> bool {
    let mut above = unsafe { GetWindow(hwnd, GW_HWNDPREV) };
    while !above.is_null() {
        // Topmost windows come first in the z-order, so none above this one can be covering.
        if unsafe { GetWindowLongPtrW(above, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST != 0 {
            return false;
        }
        let mut above_pid = 0;
        if unsafe { IsWindowVisible(above) } != 0
            && unsafe { GetWindowThreadProcessId(above, &mut above_pid) } != 0
            && above_pid != pid
        {
            return true;
        }
        above = unsafe { GetWindow(above, GW_HWNDPREV) };
    }
    false
}

/// A window can be the foreground window while another process's window stays above it, such as
/// when a game started in the background activates itself, so it is raised without activation.
/// The wait is short, as a game that is not responding would otherwise hold up the remote.
fn raise_foreground_window(hwnd: HWND, pid: u32) -> Result<(), Box<dyn Error>> {
    if !covered_by_other_process(hwnd, pid) {
        return Ok(());
    }
    if unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        )
    } == 0
    {
        eprintln!(
            "Failed to raise the foreground game window: {}",
            io::Error::last_os_error()
        );
        return Err("foreground_request_denied".into());
    }
    let deadline = Instant::now() + RAISE_TIMEOUT;
    while covered_by_other_process(hwnd, pid) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

/// Whether the PC is locked, when no window but the lock screen's can be in the foreground.
fn pc_locked() -> bool {
    let mut info = std::ptr::null_mut();
    let mut length = 0;
    if unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut info,
            &mut length,
        )
    } == 0
    {
        eprintln!(
            "Failed to check whether the PC is locked: {}",
            io::Error::last_os_error()
        );
        return false;
    }
    let locked = length as usize >= size_of::<WTSINFOEXW>() && {
        let info = unsafe { &*info.cast::<WTSINFOEXW>() };
        info.Level == 1
            && unsafe { info.Data.WTSInfoExLevel1 }.SessionFlags == WTS_SESSIONSTATE_LOCK as i32
    };
    unsafe { WTSFreeMemory(info.cast()) };
    locked
}

fn activate(
    hwnd: HWND,
    pid: u32,
    validate: impl Fn() -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    if unsafe { GetForegroundWindow() } != hwnd {
        if pc_locked() {
            return Err("pc_locked".into());
        }
        request_foreground(
            || {
                validate()?;
                if unsafe { GetForegroundWindow() } == hwnd {
                    return Ok(None);
                }
                if unsafe { SetForegroundWindow(hwnd) } == 0 {
                    return Ok(Some("foreground_request_denied"));
                }
                let deadline = Instant::now() + Duration::from_millis(500);
                loop {
                    validate()?;
                    if unsafe { GetForegroundWindow() } == hwnd {
                        return Ok(None);
                    }
                    if Instant::now() >= deadline {
                        return Ok(Some("foreground_activation_timeout"));
                    }
                    thread::sleep(Duration::from_millis(10));
                }
            },
            || {
                validate()?;
                if unsafe { GetForegroundWindow() } == hwnd {
                    return Ok(());
                }
                prime_foreground()
            },
        )?;
    }
    // The window becomes the foreground window before its thread raises it, so input sent right
    // after activation could still hit a window that covered it.
    raise_foreground_window(hwnd, pid)
}

/// Brings a game window to the foreground for the parent process, which Windows may refuse.
pub(crate) fn activate_window(hwnd: usize, pid: u32) -> Result<(), Box<dyn Error>> {
    enable_dpi_awareness()?;
    activate(hwnd as HWND, pid, || validate_window(hwnd, pid))
}

fn request_foreground(
    mut request: impl FnMut() -> Result<Option<&'static str>, Box<dyn Error>>,
    prime: impl FnOnce() -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    if request()?.is_none() {
        return Ok(());
    }
    prime()?;
    if let Some(error) = request()? {
        return Err(error.into());
    }
    Ok(())
}

fn nudge_inputs(
    point: POINT,
    monitor: RECT,
    clip: RECT,
    desktop: RECT,
) -> Result<[INPUT; 2], Box<dyn Error>> {
    let left = monitor.left.max(clip.left).max(desktop.left);
    let right = monitor.right.min(clip.right).min(desktop.right);
    let top = monitor.top.max(clip.top).max(desktop.top);
    let bottom = monitor.bottom.min(clip.bottom).min(desktop.bottom);
    let width = desktop
        .right
        .checked_sub(desktop.left)
        .ok_or("foreground_cursor_unavailable")?;
    let height = desktop
        .bottom
        .checked_sub(desktop.top)
        .ok_or("foreground_cursor_unavailable")?;
    if width > 65_536
        || height > 65_536
        || point.x < left
        || point.x >= right
        || point.y < top
        || point.y >= bottom
        || i64::from(right) - i64::from(left) < 2
    {
        return Err("foreground_cursor_unavailable".into());
    }
    let next_x = if i64::from(point.x) + 1 < i64::from(right) {
        point.x + 1
    } else {
        point.x - 1
    };
    let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    let y = desktop_coordinate(point.y, desktop.top, height)?;
    let next = desktop_coordinate(next_x, desktop.left, width)?;
    let original = desktop_coordinate(point.x, desktop.left, width)?;
    Ok([
        mouse_input(flags, next, y, 0),
        mouse_input(flags, original, y, 0),
    ])
}

fn send_nudge(
    inputs: &[INPUT; 2],
    mut send: impl FnMut(&[INPUT]) -> u32,
) -> Result<(), Box<dyn Error>> {
    let sent = send(inputs);
    if sent == 2 {
        return Ok(());
    }
    eprintln!("Failed to send both foreground mouse movements: {sent} of 2");
    if sent == 1 && send(&inputs[1..]) != 1 {
        eprintln!("Failed to restore the cursor after partial foreground mouse movement");
    }
    Err("foreground_input_failed".into())
}

fn prime_foreground() -> Result<(), Box<dyn Error>> {
    if [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
        .into_iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key)) } < 0)
    {
        return Err("foreground_mouse_busy".into());
    }
    let mut point = POINT::default();
    let mut clip = RECT::default();
    if unsafe { GetCursorPos(&mut point) } == 0 || unsafe { GetClipCursor(&mut clip) } == 0 {
        eprintln!("Failed to inspect cursor: {}", io::Error::last_os_error());
        return Err("foreground_cursor_unavailable".into());
    }
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) };
    if monitor.is_null() {
        return Err("foreground_cursor_unavailable".into());
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        eprintln!(
            "Failed to inspect cursor monitor: {}",
            io::Error::last_os_error()
        );
        return Err("foreground_cursor_unavailable".into());
    }
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let right = left
        .checked_add(unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) })
        .ok_or("foreground_cursor_unavailable")?;
    let bottom = top
        .checked_add(unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) })
        .ok_or("foreground_cursor_unavailable")?;
    let inputs = nudge_inputs(
        point,
        info.rcMonitor,
        clip,
        RECT {
            left,
            top,
            right,
            bottom,
        },
    )?;
    send_nudge(&inputs, |events| unsafe {
        SendInput(
            events.len() as u32,
            events.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    })
}

trait MouseBackend {
    fn prepare_target(&self) -> Result<(), Box<dyn Error>>;
    fn move_to(&self, x: f64, y: f64, press: bool) -> Result<(), Box<dyn Error>>;
    fn send(&self, flags: u32, data: u32) -> Result<(), Box<dyn Error>>;
    fn type_text(&self, text: &str) -> Result<(), Box<dyn Error>>;
    fn press_key(&self, key: EditKey) -> Result<(), Box<dyn Error>>;
    fn close_menu(&self) -> Result<(), Box<dyn Error>>;
    fn open_menu(&self, index: usize) -> Result<(), Box<dyn Error>>;
    fn target_available(&self) -> bool;
}

struct WindowBackend {
    game: usize,
    target: Source,
    pid: u32,
}

impl WindowBackend {
    fn validate_target(&self) -> Result<(), Box<dyn Error>> {
        if let Source::Window(hwnd) = self.target {
            validate_window(hwnd, self.pid)?;
        }
        let current = crate::dialog_capture::find(self.game, self.pid)?;
        if current.unwrap_or(Source::Window(self.game)) != self.target {
            return Err("stale_view".into());
        }
        Ok(())
    }
}

impl MouseBackend for WindowBackend {
    fn prepare_target(&self) -> Result<(), Box<dyn Error>> {
        self.validate_target()?;
        // Activating a window closes open menus, and their window keeps the keyboard focus.
        let Source::Window(hwnd) = self.target else {
            return Ok(());
        };
        activate(hwnd as HWND, self.pid, || self.validate_target())
    }

    fn move_to(&self, x: f64, y: f64, press: bool) -> Result<(), Box<dyn Error>> {
        self.validate_target()?;
        let mut rect = RECT::default();
        let mut origin = POINT::default();
        match self.target {
            Source::Window(hwnd) => {
                let hwnd = hwnd as HWND;
                if unsafe { GetForegroundWindow() } != hwnd {
                    return Err("foreground_lost".into());
                }
                if unsafe { GetClientRect(hwnd, &mut rect) } == 0
                    || unsafe { ClientToScreen(hwnd, &mut origin) } == 0
                {
                    return Err(io::Error::last_os_error().into());
                }
            }
            Source::Menu(region) => {
                rect = RECT {
                    left: 0,
                    top: 0,
                    right: region.right - region.left,
                    bottom: region.bottom - region.top,
                };
                origin = POINT {
                    x: region.left,
                    y: region.top,
                };
            }
        }
        let width = rect
            .right
            .checked_sub(rect.left)
            .ok_or("Invalid client width")?;
        let height = rect
            .bottom
            .checked_sub(rect.top)
            .ok_or("Invalid client height")?;
        let coordinate = if press {
            press_coordinate
        } else {
            normalized_coordinate
        };
        let point = POINT {
            x: origin
                .x
                .checked_add(coordinate(x, width)?)
                .ok_or("Invalid horizontal position")?,
            y: origin
                .y
                .checked_add(coordinate(y, height)?)
                .ok_or("Invalid vertical position")?,
        };
        let hit = unsafe { WindowFromPoint(point) };
        let reachable = match self.target {
            Source::Window(hwnd) => (unsafe { GetAncestor(hit, GA_ROOT) }) == hwnd as HWND,
            // Between submenus the area holds no menu, and a click there would close them.
            Source::Menu(_) => crate::dialog_capture::menu_window(hit, self.pid),
        };
        if !reachable {
            return Err("The selected game window is covered at the input position".into());
        }
        let dx = desktop_coordinate(
            point.x,
            unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) },
            unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) },
        )?;
        let dy = desktop_coordinate(
            point.y,
            unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) },
            unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) },
        )?;
        send_mouse(
            MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE,
            dx,
            dy,
            0,
        )
    }

    fn send(&self, flags: u32, data: u32) -> Result<(), Box<dyn Error>> {
        if flags & (MOUSEEVENTF_LEFTDOWN | MOUSEEVENTF_RIGHTDOWN | MOUSEEVENTF_WHEEL) != 0
            && !self.target_available()
        {
            return Err("foreground_lost".into());
        }
        send_mouse(flags, 0, 0, data)
    }

    fn type_text(&self, text: &str) -> Result<(), Box<dyn Error>> {
        // Checked first so no other window's IME is closed.
        if !self.target_available() {
            return Err("foreground_lost".into());
        }
        close_ime();
        self.send_keyboard(&text_inputs(text))
    }

    fn press_key(&self, key: EditKey) -> Result<(), Box<dyn Error>> {
        self.send_keyboard(&key_inputs(key))
    }

    fn close_menu(&self) -> Result<(), Box<dyn Error>> {
        if !matches!(self.target, Source::Menu(_)) {
            return Err("No game menu is open".into());
        }
        self.send_keyboard(&virtual_key_inputs(VK_ESCAPE, 0x01, 0))
    }

    fn open_menu(&self, index: usize) -> Result<(), Box<dyn Error>> {
        if self.target != Source::Window(self.game) {
            return Err("menu_unavailable".into());
        }
        let hwnd = self.game as HWND;
        if unsafe { GetForegroundWindow() } != hwnd {
            return Err("foreground_lost".into());
        }
        let point = crate::menu_bar::item_center(self.game, index)?;
        if unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) } != hwnd {
            return Err("The game's menu bar is covered".into());
        }
        let dx = desktop_coordinate(
            point.x,
            unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) },
            unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) },
        )?;
        let dy = desktop_coordinate(
            point.y,
            unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) },
            unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) },
        )?;
        send_mouse(
            MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE,
            dx,
            dy,
            0,
        )?;
        send_mouse(MOUSEEVENTF_LEFTDOWN, 0, 0, 0)?;
        thread::sleep(CLICK_HOLD_DURATION);
        send_mouse(MOUSEEVENTF_LEFTUP, 0, 0, 0)
    }

    fn target_available(&self) -> bool {
        match self.target {
            Source::Window(hwnd) => {
                (unsafe { GetForegroundWindow() }) == hwnd as HWND && self.validate_target().is_ok()
            }
            Source::Menu(_) => self.validate_target().is_ok(),
        }
    }
}

impl WindowBackend {
    fn send_keyboard(&self, inputs: &[INPUT]) -> Result<(), Box<dyn Error>> {
        if !self.target_available() {
            return Err("foreground_lost".into());
        }
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        };
        if sent as usize != inputs.len() {
            return Err(format!(
                "SendInput failed; the target may have higher privileges: {}",
                io::Error::last_os_error()
            )
            .into());
        }
        Ok(())
    }
}

struct Controller<B: MouseBackend> {
    backend: B,
    left_pressed: bool,
    right_pressed: bool,
}

impl<B: MouseBackend> Controller<B> {
    fn release(&mut self) -> Result<(), Box<dyn Error>> {
        if self.left_pressed {
            self.backend.send(MOUSEEVENTF_LEFTUP, 0)?;
            self.left_pressed = false;
        }
        if self.right_pressed {
            self.backend.send(MOUSEEVENTF_RIGHTUP, 0)?;
            self.right_pressed = false;
        }
        Ok(())
    }

    fn release_if_unavailable(&mut self) -> Result<(), Box<dyn Error>> {
        if (self.left_pressed || self.right_pressed) && !self.backend.target_available() {
            self.release()?;
        }
        Ok(())
    }

    fn prepare_keyboard(&mut self) -> Result<(), Box<dyn Error>> {
        self.release_if_unavailable()?;
        if self.left_pressed || self.right_pressed {
            return Err("Cannot type while dragging".into());
        }
        self.backend.prepare_target()
    }

    fn handle(&mut self, command: Command) -> Result<(), Box<dyn Error>> {
        match command {
            Command::Up {} => self.release(),
            Command::Text { text } => {
                validate_text(&text)?;
                self.prepare_keyboard()?;
                self.backend.type_text(&text)
            }
            Command::Key { key } => {
                self.prepare_keyboard()?;
                self.backend.press_key(key)
            }
            Command::CloseMenu {} => {
                self.prepare_keyboard()?;
                self.backend.close_menu()
            }
            Command::OpenMenu { index } => {
                self.release_if_unavailable()?;
                if self.left_pressed || self.right_pressed {
                    return Err("Cannot open a menu while dragging".into());
                }
                self.backend.prepare_target()?;
                self.backend.open_menu(index)
            }
            command => {
                let (x, y) = match command {
                    Command::Click { x, y }
                    | Command::Right { x, y }
                    | Command::Down { x, y }
                    | Command::Move { x, y }
                    | Command::Scroll { x, y, .. } => (x, y),
                    Command::Up {}
                    | Command::Text { .. }
                    | Command::Key { .. }
                    | Command::CloseMenu {}
                    | Command::OpenMenu { .. } => unreachable!(),
                };
                if !valid_coordinate(x) || !valid_coordinate(y) {
                    return Err("Invalid coordinates or client area".into());
                }
                if matches!(command, Command::Scroll { delta, .. } if delta != 120 && delta != -120)
                {
                    return Err("Invalid wheel delta".into());
                }
                self.release_if_unavailable()?;
                if self.left_pressed
                    && matches!(command, Command::Click { .. } | Command::Right { .. })
                {
                    return Err("Cannot click while dragging".into());
                }
                if matches!(command, Command::Move { .. }) {
                    if !self.backend.target_available() {
                        return Err("foreground_lost".into());
                    }
                } else {
                    self.backend.prepare_target()?;
                }
                // Hovering still reaches the very edge, where games may scroll or show a menu.
                let press = self.left_pressed || !matches!(command, Command::Move { .. });
                self.backend.move_to(x, y, press)?;
                match command {
                    Command::Click { .. } => {
                        self.backend.send(MOUSEEVENTF_LEFTDOWN, 0)?;
                        self.left_pressed = true;
                        thread::sleep(CLICK_HOLD_DURATION);
                        self.release()
                    }
                    Command::Right { .. } => {
                        self.backend.send(MOUSEEVENTF_RIGHTDOWN, 0)?;
                        self.right_pressed = true;
                        thread::sleep(CLICK_HOLD_DURATION);
                        self.release()
                    }
                    Command::Down { .. } if !self.left_pressed => {
                        self.backend.send(MOUSEEVENTF_LEFTDOWN, 0)?;
                        self.left_pressed = true;
                        Ok(())
                    }
                    Command::Scroll { delta, .. } => {
                        self.backend.send(MOUSEEVENTF_WHEEL, delta as u32)
                    }
                    _ => Ok(()),
                }
            }
        }
    }
}

impl<B: MouseBackend> Drop for Controller<B> {
    fn drop(&mut self) {
        if let Err(error) = self.release() {
            eprintln!("Failed to release mouse button: {error}");
        }
    }
}

fn handle_message<B: MouseBackend>(
    controller: &mut Controller<B>,
    message: &[u8],
) -> Result<Result<(), Box<dyn Error>>, Box<dyn Error>> {
    let result = serde_json::from_slice::<Command>(message)
        .map_err(|error| -> Box<dyn Error> { error.into() })
        .and_then(|command| controller.handle(command));
    if result.is_err() {
        controller.release()?;
    }
    Ok(result)
}

pub(crate) struct WindowController(Controller<WindowBackend>);

pub(crate) fn enable_dpi_awareness() -> Result<(), String> {
    static RESULT: OnceLock<Result<(), String>> = OnceLock::new();
    RESULT
        .get_or_init(|| {
            if unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
                == 0
            {
                Err(format!(
                    "Failed to enable per-monitor DPI awareness: {}",
                    io::Error::last_os_error()
                ))
            } else {
                Ok(())
            }
        })
        .clone()
}

impl WindowController {
    pub(crate) fn new(hwnd: usize, pid: u32) -> Result<Self, Box<dyn Error>> {
        enable_dpi_awareness()?;
        validate_window(hwnd, pid)?;
        Ok(Self(Controller {
            backend: WindowBackend {
                game: hwnd,
                target: Source::Window(hwnd),
                pid,
            },
            left_pressed: false,
            right_pressed: false,
        }))
    }

    pub(crate) fn handle_message(
        &mut self,
        message: &[u8],
    ) -> Result<Result<(), Box<dyn Error>>, Box<dyn Error>> {
        handle_message(&mut self.0, message)
    }

    pub(crate) fn release_if_unavailable(&mut self) -> Result<(), Box<dyn Error>> {
        self.0.release_if_unavailable()
    }

    pub(crate) fn release(&mut self) -> Result<(), Box<dyn Error>> {
        self.0.release()
    }

    pub(crate) fn set_target(&mut self, target: Source) -> Result<(), Box<dyn Error>> {
        self.0.release()?;
        self.0.backend.target = target;
        Ok(())
    }
}

pub fn run(hwnd: usize, pid: u32) -> Result<(), Box<dyn Error>> {
    let controller = Arc::new(Mutex::new(WindowController::new(hwnd, pid)?));
    let (stop, stop_signal) = mpsc::channel::<()>();
    let monitored = Arc::clone(&controller);
    let monitor = thread::spawn(move || {
        let mut failure_reported = false;
        while let Err(mpsc::RecvTimeoutError::Timeout) =
            stop_signal.recv_timeout(Duration::from_millis(100))
        {
            let Ok(mut controller) = monitored.lock() else {
                eprintln!("Mouse input monitor stopped: controller lock poisoned");
                return;
            };
            if let Err(error) = controller.release_if_unavailable() {
                if !failure_reported {
                    eprintln!("Failed to release mouse button after focus loss: {error}");
                    failure_reported = true;
                }
            } else {
                failure_reported = false;
            }
        }
    });
    let result = input_loop(&controller);
    drop(stop);
    let monitor_result = monitor.join();
    let release_result = controller
        .lock()
        .map_err(|_| "Mouse controller lock poisoned")?
        .release();
    if monitor_result.is_err() {
        return Err("Mouse input monitor panicked".into());
    }
    release_result?;
    result
}

fn input_loop(controller: &Mutex<WindowController>) -> Result<(), Box<dyn Error>> {
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let stdout = io::stdout();
    let mut output = stdout.lock();
    loop {
        let mut line = Vec::new();
        let read = (&mut input)
            .take(MAX_COMMAND_BYTES + 1)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(());
        }
        if read as u64 > MAX_COMMAND_BYTES {
            return Err("Input command exceeds size limit".into());
        }
        let mut controller = controller
            .lock()
            .map_err(|_| "Mouse controller lock poisoned")?;
        let result = controller.handle_message(&line)?;
        drop(controller);
        let message = result.as_ref().err().map(|error| error.to_string());
        serde_json::to_writer(
            &mut output,
            &Response {
                ok: result.is_ok(),
                error: message.as_deref(),
            },
        )?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    #[test]
    fn dpi_awareness_can_be_initialized_for_multiple_streams() {
        enable_dpi_awareness().unwrap();
        enable_dpi_awareness().unwrap();
    }

    #[test]
    fn foreground_retry_only_primes_after_a_denied_request() {
        let calls = RefCell::new(Vec::new());
        request_foreground(
            || {
                calls.borrow_mut().push("request");
                Ok(None)
            },
            || {
                calls.borrow_mut().push("prime");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*calls.borrow(), ["request"]);

        calls.borrow_mut().clear();
        let attempts = Cell::new(0);
        request_foreground(
            || {
                calls.borrow_mut().push("request");
                attempts.set(attempts.get() + 1);
                Ok((attempts.get() != 2).then_some("foreground_request_denied"))
            },
            || {
                calls.borrow_mut().push("prime");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*calls.borrow(), ["request", "prime", "request"]);

        calls.borrow_mut().clear();
        let error = request_foreground(
            || {
                calls.borrow_mut().push("request");
                Ok(Some("foreground_request_denied"))
            },
            || {
                calls.borrow_mut().push("prime");
                Err("foreground_mouse_busy".into())
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "foreground_mouse_busy");
        assert_eq!(*calls.borrow(), ["request", "prime"]);

        calls.borrow_mut().clear();
        let error = request_foreground(
            || {
                calls.borrow_mut().push("request");
                Ok(Some("foreground_request_denied"))
            },
            || {
                calls.borrow_mut().push("prime");
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "foreground_request_denied");
        assert_eq!(*calls.borrow(), ["request", "prime", "request"]);

        calls.borrow_mut().clear();
        let error = request_foreground(
            || {
                calls.borrow_mut().push("request");
                Ok(Some("foreground_activation_timeout"))
            },
            || {
                calls.borrow_mut().push("prime");
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "foreground_activation_timeout");
        assert_eq!(*calls.borrow(), ["request", "prime", "request"]);

        calls.borrow_mut().clear();
        let error = request_foreground(
            || {
                calls.borrow_mut().push("request");
                Err("target unavailable".into())
            },
            || {
                calls.borrow_mut().push("prime");
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "target unavailable");
        assert_eq!(*calls.borrow(), ["request"]);
    }

    #[test]
    fn foreground_nudge_stays_inside_current_monitor_and_clip() {
        let desktop = RECT {
            left: -100,
            top: -50,
            right: 200,
            bottom: 150,
        };
        let monitor = RECT {
            left: -100,
            top: -50,
            right: 0,
            bottom: 150,
        };
        let clip = RECT {
            left: -30,
            top: 0,
            right: 0,
            bottom: 100,
        };
        let point = POINT { x: -1, y: 30 };
        let inputs = nudge_inputs(point, monitor, clip, desktop).unwrap();
        let next = unsafe { inputs[0].Anonymous.mi };
        let original = unsafe { inputs[1].Anonymous.mi };
        assert_eq!(
            next.dwFlags,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK
        );
        assert_eq!(next.dx, desktop_coordinate(-2, -100, 300).unwrap());
        assert_eq!(original.dx, desktop_coordinate(-1, -100, 300).unwrap());
        assert_eq!(next.dy, original.dy);
        assert_eq!(next.mouseData, 0);
        assert_eq!(original.mouseData, 0);
        let one_pixel_clip = RECT {
            left: -1,
            right: 0,
            ..clip
        };
        assert!(nudge_inputs(point, monitor, one_pixel_clip, desktop).is_err());
        let outside = POINT { x: 1, y: 30 };
        assert!(nudge_inputs(outside, monitor, clip, desktop).is_err());
    }

    #[test]
    fn partial_foreground_nudge_attempts_to_restore_cursor_and_fails() {
        let bounds = RECT {
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        };
        let inputs = nudge_inputs(POINT { x: 50, y: 50 }, bounds, bounds, bounds).unwrap();
        let mut lengths = Vec::new();
        send_nudge(&inputs, |events| {
            lengths.push(events.len());
            2
        })
        .unwrap();
        assert_eq!(lengths, [2]);
        lengths.clear();
        let result = send_nudge(&inputs, |events| {
            lengths.push(events.len());
            1
        });
        assert_eq!(result.unwrap_err().to_string(), "foreground_input_failed");
        assert_eq!(lengths, [2, 1]);
        lengths.clear();
        assert!(
            send_nudge(&inputs, |events| {
                lengths.push(events.len());
                0
            })
            .is_err()
        );
        assert_eq!(lengths, [2]);
    }

    #[derive(Default)]
    struct FakeBackend {
        available: Rc<Cell<bool>>,
        can_focus: Rc<Cell<bool>>,
        focus_attempts: Rc<Cell<usize>>,
        events: Rc<RefCell<Vec<(u32, u32)>>>,
        presses: Rc<RefCell<Vec<bool>>>,
        event_times: Rc<RefCell<Vec<Instant>>>,
        texts: Rc<RefCell<Vec<String>>>,
        keys: Rc<RefCell<Vec<EditKey>>>,
        menus_closed: Rc<Cell<usize>>,
        menus_opened: Rc<RefCell<Vec<usize>>>,
    }

    impl MouseBackend for FakeBackend {
        fn prepare_target(&self) -> Result<(), Box<dyn Error>> {
            if !self.available.get() {
                self.focus_attempts.set(self.focus_attempts.get() + 1);
                if !self.can_focus.get() {
                    return Err("target unavailable".into());
                }
                self.available.set(true);
            }
            Ok(())
        }

        fn move_to(&self, x: f64, y: f64, press: bool) -> Result<(), Box<dyn Error>> {
            normalized_coordinate(x, 100)?;
            normalized_coordinate(y, 100)?;
            self.presses.borrow_mut().push(press);
            if !self.target_available() {
                return Err("target unavailable".into());
            }
            Ok(())
        }

        fn send(&self, flags: u32, data: u32) -> Result<(), Box<dyn Error>> {
            self.events.borrow_mut().push((flags, data));
            self.event_times.borrow_mut().push(Instant::now());
            Ok(())
        }

        fn type_text(&self, text: &str) -> Result<(), Box<dyn Error>> {
            if !self.target_available() {
                return Err("target unavailable".into());
            }
            self.texts.borrow_mut().push(text.to_owned());
            Ok(())
        }

        fn press_key(&self, key: EditKey) -> Result<(), Box<dyn Error>> {
            if !self.target_available() {
                return Err("target unavailable".into());
            }
            self.keys.borrow_mut().push(key);
            Ok(())
        }

        fn close_menu(&self) -> Result<(), Box<dyn Error>> {
            if !self.target_available() {
                return Err("target unavailable".into());
            }
            self.menus_closed.set(self.menus_closed.get() + 1);
            Ok(())
        }

        fn open_menu(&self, index: usize) -> Result<(), Box<dyn Error>> {
            if !self.target_available() {
                return Err("target unavailable".into());
            }
            self.menus_opened.borrow_mut().push(index);
            Ok(())
        }

        fn target_available(&self) -> bool {
            self.available.get()
        }
    }

    #[test]
    fn releases_drag_when_focus_is_lost() {
        let backend = FakeBackend::default();
        let available = backend.available.clone();
        let events = backend.events.clone();
        available.set(true);
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        controller.handle(Command::Down { x: 0.5, y: 0.5 }).unwrap();
        controller.handle(Command::Down { x: 0.5, y: 0.5 }).unwrap();
        available.set(false);
        controller.release_if_unavailable().unwrap();
        controller.release_if_unavailable().unwrap();
        assert_eq!(
            *events.borrow(),
            vec![(MOUSEEVENTF_LEFTDOWN, 0), (MOUSEEVENTF_LEFTUP, 0)]
        );
    }

    #[test]
    fn input_attempts_to_focus_before_sending_and_rejects_failures() {
        let backend = FakeBackend::default();
        let can_focus = backend.can_focus.clone();
        let attempts = backend.focus_attempts.clone();
        let events = backend.events.clone();
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        assert!(
            controller
                .handle(Command::Click { x: 0.5, y: 0.5 })
                .is_err()
        );
        assert_eq!(attempts.get(), 1);
        assert!(events.borrow().is_empty());
        can_focus.set(true);
        controller
            .handle(Command::Click { x: 0.5, y: 0.5 })
            .unwrap();
        assert_eq!(attempts.get(), 2);
        assert_eq!(
            *events.borrow(),
            vec![(MOUSEEVENTF_LEFTDOWN, 0), (MOUSEEVENTF_LEFTUP, 0)]
        );
    }

    #[test]
    fn releases_drag_before_reacquiring_focus() {
        let backend = FakeBackend::default();
        let available = backend.available.clone();
        let events = backend.events.clone();
        available.set(true);
        backend.can_focus.set(true);
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        controller.handle(Command::Down { x: 0.5, y: 0.5 }).unwrap();
        available.set(false);
        controller
            .handle(Command::Click { x: 0.5, y: 0.5 })
            .unwrap();
        assert_eq!(
            *events.borrow(),
            vec![
                (MOUSEEVENTF_LEFTDOWN, 0),
                (MOUSEEVENTF_LEFTUP, 0),
                (MOUSEEVENTF_LEFTDOWN, 0),
                (MOUSEEVENTF_LEFTUP, 0),
            ]
        );
    }

    #[test]
    fn invalid_input_and_release_do_not_activate_a_window() {
        let backend = FakeBackend::default();
        let attempts = backend.focus_attempts.clone();
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        assert!(
            controller
                .handle(Command::Click { x: -0.5, y: 0.5 })
                .is_err()
        );
        assert!(
            controller
                .handle(Command::Scroll {
                    x: 0.5,
                    y: 0.5,
                    delta: 7
                })
                .is_err()
        );
        controller.handle(Command::Up {}).unwrap();
        assert!(controller.handle(Command::Move { x: 0.5, y: 0.5 }).is_err());
        assert_eq!(attempts.get(), 0);
    }

    #[test]
    fn move_reports_lost_foreground_without_sending_input() {
        let backend = FakeBackend::default();
        let events = backend.events.clone();
        let attempts = backend.focus_attempts.clone();
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        let result =
            handle_message(&mut controller, br#"{"action":"move","x":0.5,"y":0.5}"#).unwrap();
        assert_eq!(result.unwrap_err().to_string(), "foreground_lost");
        assert!(events.borrow().is_empty());
        assert_eq!(attempts.get(), 0);
    }

    #[test]
    fn clicks_and_scroll_use_expected_mouse_events() {
        let backend = FakeBackend::default();
        let events = backend.events.clone();
        backend.available.set(true);
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        controller
            .handle(Command::Click { x: 0.0, y: 1.0 })
            .unwrap();
        controller
            .handle(Command::Right { x: 0.0, y: 1.0 })
            .unwrap();
        controller
            .handle(Command::Scroll {
                x: 0.5,
                y: 0.5,
                delta: -120,
            })
            .unwrap();
        assert_eq!(
            *events.borrow(),
            vec![
                (MOUSEEVENTF_LEFTDOWN, 0),
                (MOUSEEVENTF_LEFTUP, 0),
                (MOUSEEVENTF_RIGHTDOWN, 0),
                (MOUSEEVENTF_RIGHTUP, 0),
                (MOUSEEVENTF_WHEEL, (-120_i32) as u32),
            ]
        );
    }

    #[test]
    fn clicks_remain_pressed_long_enough_for_polling_games() {
        let backend = FakeBackend::default();
        let events = backend.events.clone();
        let times = backend.event_times.clone();
        backend.available.set(true);
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        controller
            .handle(Command::Click { x: 0.5, y: 0.5 })
            .unwrap();
        controller
            .handle(Command::Right { x: 0.5, y: 0.5 })
            .unwrap();
        assert_eq!(
            *events.borrow(),
            vec![
                (MOUSEEVENTF_LEFTDOWN, 0),
                (MOUSEEVENTF_LEFTUP, 0),
                (MOUSEEVENTF_RIGHTDOWN, 0),
                (MOUSEEVENTF_RIGHTUP, 0),
            ]
        );
        let times = times.borrow();
        assert!(times[1].duration_since(times[0]) >= CLICK_HOLD_DURATION);
        assert!(times[3].duration_since(times[2]) >= CLICK_HOLD_DURATION);
        assert!(!controller.left_pressed && !controller.right_pressed);
    }

    #[test]
    fn maps_video_and_negative_desktop_coordinates() {
        assert_eq!(normalized_coordinate(0.0, 100).unwrap(), 0);
        assert_eq!(normalized_coordinate(1.0, 100).unwrap(), 99);
        assert!(normalized_coordinate(-0.1, 100).is_err());
        assert!(normalized_coordinate(f64::NAN, 100).is_err());
        assert_eq!(desktop_coordinate(-1920, -1920, 3840).unwrap(), 0);
        assert_eq!(desktop_coordinate(1919, -1920, 3840).unwrap(), 65_535);
        assert!(desktop_coordinate(1920, -1920, 3840).is_err());
    }

    #[test]
    fn keeps_presses_off_the_window_edge() {
        assert_eq!(press_coordinate(0.0, 1920).unwrap(), 4);
        assert_eq!(press_coordinate(1.0, 1920).unwrap(), 1915);
        assert_eq!(press_coordinate(0.5, 1920).unwrap(), 960);
        assert_eq!(press_coordinate(0.0, 640).unwrap(), 2);
        assert_eq!(press_coordinate(1.0, 1).unwrap(), 0);
        assert_eq!(press_coordinate(1.0, 2).unwrap(), 1);
        assert!(press_coordinate(0.0, 0).is_err());
        assert!(press_coordinate(1.1, 1920).is_err());
    }

    #[test]
    fn only_hovering_reaches_the_window_edge() {
        let backend = FakeBackend::default();
        backend.available.set(true);
        let presses = backend.presses.clone();
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        for command in [
            Command::Move { x: 0.0, y: 0.0 },
            Command::Down { x: 0.0, y: 0.0 },
            Command::Move { x: 0.0, y: 0.0 },
            Command::Up {},
            Command::Move { x: 0.0, y: 0.0 },
        ] {
            controller.handle(command).unwrap();
        }
        assert_eq!(*presses.borrow(), vec![false, true, true, false]);
    }

    #[test]
    fn rejects_invalid_commands() {
        assert!(serde_json::from_str::<Command>(r#"{"action":"up","x":0}"#).is_err());
        assert!(serde_json::from_str::<Command>(r#"{"action":"click","x":0}"#).is_err());
        assert!(serde_json::from_str::<Command>(r#"{"action":"unknown"}"#).is_err());
    }

    #[test]
    fn types_valid_text_after_focusing_the_target() {
        let backend = FakeBackend::default();
        let can_focus = backend.can_focus.clone();
        let attempts = backend.focus_attempts.clone();
        let texts = backend.texts.clone();
        can_focus.set(true);
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        for text in ["", "a\nb", "\u{7f}", &"あ".repeat(MAX_TEXT_CHARS + 1)] {
            assert!(
                handle_message(
                    &mut controller,
                    serde_json::json!({ "action": "text", "text": text })
                        .to_string()
                        .as_bytes()
                )
                .unwrap()
                .is_err()
            );
        }
        assert_eq!(attempts.get(), 0);
        let name = "あ".repeat(MAX_TEXT_CHARS);
        controller
            .handle(Command::Text { text: name.clone() })
            .unwrap();
        assert_eq!(attempts.get(), 1);
        controller.handle(Command::Down { x: 0.5, y: 0.5 }).unwrap();
        assert!(
            controller
                .handle(Command::Text {
                    text: "b".to_owned()
                })
                .is_err()
        );
        assert_eq!(*texts.borrow(), vec![name]);
    }

    #[test]
    fn presses_only_allowed_edit_keys_after_focusing_the_target() {
        let backend = FakeBackend::default();
        let attempts = backend.focus_attempts.clone();
        let keys = backend.keys.clone();
        backend.can_focus.set(true);
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        for key in ["enter", "tab", "escape", "Backspace"] {
            let message = serde_json::json!({ "action": "key", "key": key }).to_string();
            assert!(
                handle_message(&mut controller, message.as_bytes())
                    .unwrap()
                    .is_err()
            );
        }
        assert_eq!(attempts.get(), 0);
        let message = r#"{"action":"key","key":"backspace"}"#;
        handle_message(&mut controller, message.as_bytes())
            .unwrap()
            .unwrap();
        assert_eq!(attempts.get(), 1);
        controller.handle(Command::Down { x: 0.5, y: 0.5 }).unwrap();
        assert!(
            controller
                .handle(Command::Key { key: EditKey::Left })
                .is_err()
        );
        assert_eq!(*keys.borrow(), vec![EditKey::Backspace]);
    }

    #[test]
    fn closes_menus_only_by_the_dedicated_command() {
        let backend = FakeBackend::default();
        let closed = backend.menus_closed.clone();
        backend.can_focus.set(true);
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        let message = r#"{"action":"closemenu"}"#;
        handle_message(&mut controller, message.as_bytes())
            .unwrap()
            .unwrap();
        assert_eq!(closed.get(), 1);
        for message in [
            r#"{"action":"closemenu","key":"escape"}"#,
            r#"{"action":"key","key":"escape"}"#,
        ] {
            assert!(
                handle_message(&mut controller, message.as_bytes())
                    .unwrap()
                    .is_err()
            );
        }
        assert_eq!(closed.get(), 1);
    }

    #[test]
    fn opens_menu_bar_items_after_focusing_but_not_while_dragging() {
        let backend = FakeBackend::default();
        let attempts = backend.focus_attempts.clone();
        let opened = backend.menus_opened.clone();
        backend.can_focus.set(true);
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        let message = r#"{"action":"openmenu","index":2}"#;
        handle_message(&mut controller, message.as_bytes())
            .unwrap()
            .unwrap();
        assert_eq!(attempts.get(), 1);
        assert_eq!(*opened.borrow(), vec![2]);
        for message in [
            r#"{"action":"openmenu"}"#,
            r#"{"action":"openmenu","index":-1}"#,
            r#"{"action":"openmenu","index":1,"x":0.5}"#,
        ] {
            assert!(
                handle_message(&mut controller, message.as_bytes())
                    .unwrap()
                    .is_err()
            );
        }
        controller.handle(Command::Down { x: 0.5, y: 0.5 }).unwrap();
        assert!(controller.handle(Command::OpenMenu { index: 0 }).is_err());
        assert_eq!(*opened.borrow(), vec![2]);
    }

    #[test]
    fn sends_edit_keys_as_released_virtual_keys() {
        let keys: Vec<(u16, u16, u32)> = [EditKey::Backspace, EditKey::Delete, EditKey::Left]
            .into_iter()
            .flat_map(key_inputs)
            .map(|input| {
                assert_eq!(input.r#type, INPUT_KEYBOARD);
                let key = unsafe { input.Anonymous.ki };
                (key.wVk, key.wScan, key.dwFlags)
            })
            .collect();
        let ext = KEYEVENTF_EXTENDEDKEY;
        assert_eq!(
            keys,
            vec![
                (VK_BACK, 0x0e, 0),
                (VK_BACK, 0x0e, KEYEVENTF_KEYUP),
                (VK_DELETE, 0x53, ext),
                (VK_DELETE, 0x53, ext | KEYEVENTF_KEYUP),
                (VK_LEFT, 0x4b, ext),
                (VK_LEFT, 0x4b, ext | KEYEVENTF_KEYUP),
            ]
        );
    }

    #[test]
    fn sends_each_text_unit_as_a_released_unicode_key() {
        let inputs = text_inputs("a😀");
        let keys: Vec<(u16, u32)> = inputs
            .iter()
            .map(|input| {
                assert_eq!(input.r#type, INPUT_KEYBOARD);
                let key = unsafe { input.Anonymous.ki };
                assert_eq!(key.wVk, 0);
                (key.wScan, key.dwFlags)
            })
            .collect();
        let up = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
        assert_eq!(
            keys,
            vec![
                (0x61, KEYEVENTF_UNICODE),
                (0x61, up),
                (0xd83d, KEYEVENTF_UNICODE),
                (0xd83d, up),
                (0xde00, KEYEVENTF_UNICODE),
                (0xde00, up),
            ]
        );
    }

    #[test]
    fn invalid_message_releases_pressed_button() {
        let backend = FakeBackend::default();
        let events = backend.events.clone();
        backend.available.set(true);
        let mut controller = Controller {
            backend,
            left_pressed: false,
            right_pressed: false,
        };
        assert!(
            handle_message(&mut controller, br#"{"action":"down","x":0.5,"y":0.5}"#)
                .unwrap()
                .is_ok()
        );
        assert!(
            handle_message(&mut controller, b"invalid")
                .unwrap()
                .is_err()
        );
        assert_eq!(
            *events.borrow(),
            vec![(MOUSEEVENTF_LEFTDOWN, 0), (MOUSEEVENTF_LEFTUP, 0)]
        );
    }

    #[test]
    fn dropping_controller_releases_pressed_button() {
        let backend = FakeBackend::default();
        let events = backend.events.clone();
        backend.available.set(true);
        {
            let mut controller = Controller {
                backend,
                left_pressed: false,
                right_pressed: false,
            };
            controller.handle(Command::Down { x: 0.5, y: 0.5 }).unwrap();
        }
        assert_eq!(
            *events.borrow(),
            vec![(MOUSEEVENTF_LEFTDOWN, 0), (MOUSEEVENTF_LEFTUP, 0)]
        );
    }
}
