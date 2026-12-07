//! Records when the user last pressed a key, clicked or scrolled, so playtime can stop while the
//! user is away. Cursor movement counts only when the user asks for it, and only once it covers
//! some distance within a short time, so sensor noise or a bumped desk is not taken for the user.
//!
//! Raw input is used instead of low-level hooks: it receives a copy of the input after delivery,
//! so a slow or stalled listener cannot delay input to games, and Windows never removes it.
//! Registration is process-wide per device type and replaces tao's own foreground-only
//! registration, whose device events Tauri does not use. Do not call `set_device_event_filter`,
//! which would replace this registration in turn.

use std::cell::RefCell;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE,
    MSG, PostMessageW, RI_KEY_BREAK, RegisterClassExW, SendMessageW, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_INPUT, WNDCLASSEXW,
};

use crate::windows::{foreground_process_id, integrity_level};

const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;
const HID_USAGE_GENERIC_KEYBOARD: u16 = 0x06;
const SET_REGISTERED: u32 = WM_APP + 1;
/// `RAWMOUSE::usFlags` bit for a position on the virtual desktop from 0 to 65,535 on each axis.
const MOUSE_MOVE_ABSOLUTE: u16 = 0x01;
/// Movement must cover this distance within `MOVEMENT_WINDOW_TICKS` to count.
const RELATIVE_MOVEMENT_THRESHOLD: u32 = 16;
const ABSOLUTE_MOVEMENT_THRESHOLD: u32 = 256;
const MOVEMENT_WINDOW_TICKS: u64 = 10_000_000;

/// What the input monitor thread shares with the rest of the app.
#[derive(Clone)]
struct Shared {
    /// The last user action, in `awake_ticks` units.
    last_input: Arc<AtomicU64>,
    count_movement: Arc<AtomicBool>,
}

struct Monitor {
    shared: Shared,
    movement: MovementFilter,
}

thread_local! {
    static MONITOR: RefCell<Option<Monitor>> = const { RefCell::new(None) };
}

/// What a raw input says about the user.
#[derive(Debug, PartialEq)]
enum InputKind {
    /// A key press, a mouse button or a wheel turn.
    Action,
    /// Cursor movement by `x` and `y`, or to `x` and `y` when `absolute`.
    Movement {
        x: i32,
        y: i32,
        absolute: bool,
    },
    Other,
}

/// Counts movement only once it covers a threshold distance within a short time.
#[derive(Default)]
struct MovementFilter {
    started_at: u64,
    distance: u32,
    absolute: Option<(i32, i32)>,
}

impl MovementFilter {
    /// Adds a movement at `now`, in `awake_ticks` units, and returns whether it counts.
    fn moved(&mut self, now: u64, x: i32, y: i32, absolute: bool) -> bool {
        if self.distance == 0 || now.saturating_sub(self.started_at) > MOVEMENT_WINDOW_TICKS {
            self.started_at = now;
            self.distance = 0;
        }
        let (step, threshold) = if absolute {
            let step = self
                .absolute
                .replace((x, y))
                .map_or(0, |(previous_x, previous_y)| {
                    x.abs_diff(previous_x)
                        .saturating_add(y.abs_diff(previous_y))
                });
            (step, ABSOLUTE_MOVEMENT_THRESHOLD)
        } else {
            (
                x.unsigned_abs().saturating_add(y.unsigned_abs()),
                RELATIVE_MOVEMENT_THRESHOLD,
            )
        };
        self.distance = self.distance.saturating_add(step);
        if self.distance < threshold {
            return false;
        }
        self.distance = 0;
        true
    }
}

/// Time since boot excluding sleep, in 100-nanosecond units, matching the playtime clock.
fn awake_ticks() -> Result<u64, String> {
    let mut ticks = 0_u64;
    if unsafe { QueryUnbiasedInterruptTime(&mut ticks) } == 0 {
        return Err(io::Error::last_os_error().to_string());
    }
    Ok(ticks)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn classify(input: &RAWINPUT) -> InputKind {
    match input.header.dwType {
        RIM_TYPEKEYBOARD => {
            let flags = unsafe { input.data.keyboard.Flags };
            if u32::from(flags) & RI_KEY_BREAK == 0 {
                InputKind::Action
            } else {
                InputKind::Other
            }
        }
        RIM_TYPEMOUSE => {
            let mouse = unsafe { &input.data.mouse };
            let buttons = unsafe { mouse.Anonymous.Anonymous.usButtonFlags };
            let absolute = mouse.usFlags & MOUSE_MOVE_ABSOLUTE != 0;
            if buttons != 0 {
                InputKind::Action
            } else if absolute || mouse.lLastX != 0 || mouse.lLastY != 0 {
                InputKind::Movement {
                    x: mouse.lLastX,
                    y: mouse.lLastY,
                    absolute,
                }
            } else {
                InputKind::Other
            }
        }
        _ => InputKind::Other,
    }
}

fn record_input(handle: HRAWINPUT) {
    let mut input = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let copied = unsafe {
        GetRawInputData(
            handle,
            RID_INPUT,
            (&mut input as *mut RAWINPUT).cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if copied == u32::MAX {
        return;
    }
    let kind = classify(&input);
    if kind == InputKind::Other {
        return;
    }
    MONITOR.with(|monitor| {
        let mut monitor = monitor.borrow_mut();
        let Some(monitor) = monitor.as_mut() else {
            return;
        };
        if matches!(kind, InputKind::Movement { .. })
            && !monitor.shared.count_movement.load(Ordering::Relaxed)
        {
            return;
        }
        let Ok(now) = awake_ticks() else {
            return;
        };
        let acted = match kind {
            InputKind::Action => true,
            InputKind::Movement { x, y, absolute } => monitor.movement.moved(now, x, y, absolute),
            InputKind::Other => false,
        };
        if acted {
            monitor.shared.last_input.fetch_max(now, Ordering::Relaxed);
        }
    });
}

fn register(window: HWND, enabled: bool) -> Result<(), u32> {
    let (flags, target) = if enabled {
        (RIDEV_INPUTSINK, window)
    } else {
        (RIDEV_REMOVE, std::ptr::null_mut())
    };
    let devices =
        [HID_USAGE_GENERIC_MOUSE, HID_USAGE_GENERIC_KEYBOARD].map(|usage| RAWINPUTDEVICE {
            usUsagePage: HID_USAGE_PAGE_GENERIC,
            usUsage: usage,
            dwFlags: flags,
            hwndTarget: target,
        });
    let registered = unsafe {
        RegisterRawInputDevices(
            devices.as_ptr(),
            devices.len() as u32,
            size_of::<RAWINPUTDEVICE>() as u32,
        )
    };
    if registered == 0 {
        return Err(unsafe { GetLastError() }.max(1));
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_INPUT => {
            record_input(lparam as HRAWINPUT);
            // The system frees the input data only when DefWindowProc handles WM_INPUT.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        SET_REGISTERED => match register(window, wparam != 0) {
            Ok(()) => 0,
            Err(error) => error as LRESULT,
        },
        WM_CLOSE => {
            unsafe { DestroyWindow(window) };
            0
        }
        WM_DESTROY => {
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

fn create_window() -> Result<HWND, String> {
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class_name = wide("PrimulaInputActivity");
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: class_name.as_ptr(),
        ..Default::default()
    };
    if unsafe { RegisterClassExW(&class) } == 0
        && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
    {
        return Err(io::Error::last_os_error().to_string());
    }
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error().to_string());
    }
    Ok(window)
}

fn run(shared: Shared, ready: mpsc::SyncSender<Result<usize, String>>) {
    MONITOR.with(|monitor| {
        *monitor.borrow_mut() = Some(Monitor {
            shared,
            movement: MovementFilter::default(),
        })
    });
    let window = match create_window() {
        Ok(window) => window,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    if ready.send(Ok(window as usize)).is_err() {
        unsafe { DestroyWindow(window) };
    }
    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            eprintln!(
                "Input activity monitor failed: {}",
                io::Error::last_os_error()
            );
            break;
        }
        unsafe { DispatchMessageW(&message) };
    }
    MONITOR.with(|monitor| *monitor.borrow_mut() = None);
}

struct Worker {
    window: usize,
    thread: JoinHandle<()>,
}

impl Worker {
    fn start(shared: Shared) -> Result<Self, String> {
        let (ready, result) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("input-activity".to_owned())
            .spawn(move || run(shared, ready))
            .map_err(|error| error.to_string())?;
        match result.recv() {
            Ok(Ok(window)) => Ok(Self { window, thread }),
            result => {
                if let Err(error) = thread.join() {
                    eprintln!("Input activity monitor panicked: {error:?}");
                }
                Err(match result {
                    Ok(Err(error)) => error,
                    Err(error) => error.to_string(),
                    Ok(Ok(_)) => unreachable!(),
                })
            }
        }
    }

    fn set_registered(&self, enabled: bool) -> Result<(), String> {
        if self.thread.is_finished() {
            return Err("The input activity monitor stopped".to_owned());
        }
        let error = unsafe {
            SendMessageW(
                self.window as HWND,
                SET_REGISTERED,
                WPARAM::from(enabled),
                0,
            )
        };
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error as i32).to_string());
        }
        Ok(())
    }
}

#[derive(Default)]
struct State {
    worker: Option<Worker>,
    registered: bool,
    failure_logged: bool,
}

/// Tracks the last key press, click or scroll while playtime needs it.
pub(crate) struct InputActivity {
    shared: Shared,
    state: Mutex<State>,
}

impl InputActivity {
    fn new() -> Self {
        Self {
            shared: Shared {
                last_input: Arc::new(AtomicU64::new(0)),
                count_movement: Arc::new(AtomicBool::new(false)),
            },
            state: Mutex::new(State::default()),
        }
    }

    /// Starts watching input and returns the last user action, as time awake since boot.
    /// Cursor movement counts as an action when `count_movement` is set.
    ///
    /// Watching starts as though the user acted just then. While a window of a higher integrity
    /// level is in the foreground, Windows withholds its input from this process, so the user is
    /// assumed to be active rather than idle.
    pub(crate) fn last_input(&self, count_movement: bool) -> Result<Duration, String> {
        self.shared
            .count_movement
            .store(count_movement, Ordering::Relaxed);
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        let result = self.watch(&mut state);
        match &result {
            Ok(_) => state.failure_logged = false,
            Err(error) if !state.failure_logged => {
                state.failure_logged = true;
                eprintln!("Failed to watch input activity: {error}");
            }
            Err(_) => {}
        }
        result
    }

    fn watch(&self, state: &mut State) -> Result<Duration, String> {
        if state
            .worker
            .as_ref()
            .is_some_and(|worker| worker.thread.is_finished())
        {
            state.worker = None;
            state.registered = false;
        }
        if state.worker.is_none() {
            state.worker = Some(Worker::start(self.shared.clone())?);
        }
        if !state.registered {
            let worker = state.worker.as_ref().expect("worker started");
            worker.set_registered(true)?;
            state.registered = true;
            self.shared
                .last_input
                .fetch_max(awake_ticks()?, Ordering::Relaxed);
        }
        if !input_observable() {
            self.shared
                .last_input
                .fetch_max(awake_ticks()?, Ordering::Relaxed);
        }
        Ok(Duration::from_nanos(
            self.shared
                .last_input
                .load(Ordering::Relaxed)
                .saturating_mul(100),
        ))
    }

    /// Stops watching input until `last_input` is called again.
    pub(crate) fn stop(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if !state.registered {
            return;
        }
        state.registered = false;
        if let Some(worker) = &state.worker
            && let Err(error) = worker.set_registered(false)
        {
            eprintln!("Failed to stop watching input activity: {error}");
        }
    }
}

impl Drop for InputActivity {
    fn drop(&mut self) {
        let Ok(state) = self.state.get_mut() else {
            return;
        };
        if let Some(worker) = state.worker.take() {
            if unsafe { PostMessageW(worker.window as HWND, WM_CLOSE, 0, 0) } == 0 {
                eprintln!(
                    "Failed to stop input activity monitor: {}",
                    io::Error::last_os_error()
                );
                return;
            }
            if let Err(error) = worker.thread.join() {
                eprintln!("Input activity monitor panicked: {error:?}");
            }
        }
    }
}

/// Whether input to the foreground window reaches this process. Unknown counts as unobservable.
fn input_observable() -> bool {
    static OWN_LEVEL: OnceLock<Option<u32>> = OnceLock::new();
    let own = *OWN_LEVEL.get_or_init(|| integrity_level(std::process::id()).ok());
    let Some(own) = own else {
        return false;
    };
    match foreground_process_id() {
        Ok(None) => true,
        Ok(Some(process)) => integrity_level(process).is_ok_and(|level| level <= own),
        Err(_) => false,
    }
}

pub(crate) fn setup(app: &mut tauri::App) {
    use tauri::Manager;
    app.manage(InputActivity::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_registers_and_stops() {
        let activity = InputActivity::new();
        let before = awake_ticks().unwrap();
        let last = activity.last_input(false).unwrap();
        assert!(last >= Duration::from_nanos(before * 100));
        assert!(activity.state.lock().unwrap().registered);
        activity.stop();
        assert!(!activity.state.lock().unwrap().registered);
        activity.last_input(true).unwrap();
        assert!(activity.shared.count_movement.load(Ordering::Relaxed));
        drop(activity);
    }

    #[test]
    fn tells_key_presses_buttons_and_wheel_from_movement_and_release() {
        let mut input = RAWINPUT::default();
        input.header.dwType = RIM_TYPEMOUSE;
        assert_eq!(classify(&input), InputKind::Other);
        input.data.mouse.lLastX = 10;
        assert_eq!(
            classify(&input),
            InputKind::Movement {
                x: 10,
                y: 0,
                absolute: false
            }
        );
        input.data.mouse.usFlags = MOUSE_MOVE_ABSOLUTE;
        assert!(matches!(
            classify(&input),
            InputKind::Movement { absolute: true, .. }
        ));
        input.data.mouse.Anonymous.Anonymous.usButtonFlags = 0x0400; // RI_MOUSE_WHEEL
        assert_eq!(classify(&input), InputKind::Action);

        let mut input = RAWINPUT::default();
        input.header.dwType = RIM_TYPEKEYBOARD;
        assert_eq!(classify(&input), InputKind::Action);
        input.data.keyboard.Flags = RI_KEY_BREAK as u16;
        assert_eq!(classify(&input), InputKind::Other);
    }

    #[test]
    fn movement_counts_only_past_a_distance_within_a_second() {
        let second = MOVEMENT_WINDOW_TICKS;
        let mut filter = MovementFilter::default();
        // Small movements spread over time are noise.
        for step in 0..20 {
            assert!(!filter.moved(step * second, 1, 0, false));
        }
        assert!(!filter.moved(100 * second, 10, 0, false));
        assert!(filter.moved(100 * second + 1, -3, 4, false));
        assert!(!filter.moved(100 * second + 2, 1, 1, false));

        let mut filter = MovementFilter::default();
        assert!(!filter.moved(0, 30_000, 30_000, true));
        assert!(!filter.moved(1, 30_100, 30_000, true));
        assert!(filter.moved(2, 30_300, 30_000, true));
    }

    #[test]
    fn reads_own_integrity_level() {
        let own = integrity_level(std::process::id()).unwrap();
        assert!(own > 0);
    }
}
