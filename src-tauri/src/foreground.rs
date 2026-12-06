use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use tauri::Manager;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, DispatchMessageW, EVENT_OBJECT_HIDE, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND,
    GA_ROOT, GetAncestor, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, IsWindow,
    MSG, OBJID_WINDOW, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, TranslateMessage,
    WINEVENT_OUTOFCONTEXT, WM_QUIT,
};

use crate::games::Game;
use crate::windows::{ExecutablePathError, WindowInfo, executable_path};

#[derive(Default)]
struct History {
    sequence: u64,
    windows: HashMap<(usize, u32), u64>,
    executables: HashMap<String, u64>,
}

impl History {
    fn record_window(&mut self, window: usize, process: u32) -> u64 {
        self.sequence += 1;
        self.windows.insert((window, process), self.sequence);
        self.sequence
    }

    fn game_ranks(
        &self,
        paths: &[&str],
        mut same_executable: impl FnMut(&str, &str) -> Result<bool, String>,
    ) -> Result<Vec<Option<u64>>, String> {
        let mut ranks = Vec::with_capacity(paths.len());
        for game_path in paths {
            let mut latest = None;
            for (path, &sequence) in &self.executables {
                if same_executable(path, game_path)? {
                    latest = Some(latest.unwrap_or(0_u64).max(sequence));
                }
            }
            ranks.push(latest);
        }
        Ok(ranks)
    }
}

#[derive(Clone, Copy)]
struct Activation {
    window: usize,
    process: u32,
}

/// Called on the hook thread whenever the foreground window changes, including to Primula itself.
type ChangeListener = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

struct CallbackContext {
    sender: mpsc::Sender<Activation>,
    failed: Arc<AtomicBool>,
    listener: ChangeListener,
    window_listener: ChangeListener,
}

thread_local! {
    static CALLBACK: RefCell<Option<CallbackContext>> = const { RefCell::new(None) };
}

fn send_foreground(window: HWND) {
    if window.is_null() {
        return;
    }
    CALLBACK.with(|callback| {
        if let Some(context) = callback.borrow().as_ref()
            && let Ok(listener) = context.listener.lock()
            && let Some(listener) = listener.as_ref()
        {
            listener();
        }
    });
    let mut process = 0;
    if unsafe { GetWindowThreadProcessId(window, &mut process) } == 0 || process == 0 {
        eprintln!("Failed to identify activated window process");
        return;
    }
    if process == std::process::id() {
        return;
    }
    CALLBACK.with(|callback| {
        if let Some(context) = callback.borrow().as_ref() {
            if let Err(error) = context.sender.send(Activation {
                window: window as usize,
                process,
            }) {
                context.failed.store(true, Ordering::Release);
                eprintln!("Failed to record foreground activation: {error}");
            }
        }
    });
}

unsafe extern "system" fn foreground_changed(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _object: i32,
    _child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    send_foreground(window);
}

/// Reports a top-level window being shown or hidden, which changes the list of open windows.
unsafe extern "system" fn window_visibility_changed(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if object != OBJID_WINDOW || child != CHILDID_SELF as i32 || window.is_null() {
        return;
    }
    // A window destroyed since has no ancestor left to check; its hiding still counts.
    let root = unsafe { GetAncestor(window, GA_ROOT) };
    if !root.is_null() && root != window {
        return;
    }
    CALLBACK.with(|callback| {
        if let Some(context) = callback.borrow().as_ref()
            && let Ok(listener) = context.window_listener.lock()
            && let Some(listener) = listener.as_ref()
        {
            listener();
        }
    });
}

fn valid_window(window: usize, process: u32) -> bool {
    let window = window as HWND;
    if unsafe { IsWindow(window) } == 0 {
        return false;
    }
    let mut actual_process = 0;
    (unsafe { GetWindowThreadProcessId(window, &mut actual_process) }) != 0
        && actual_process == process
}

fn run_hook(
    sender: mpsc::Sender<Activation>,
    failed: Arc<AtomicBool>,
    listener: ChangeListener,
    window_listener: ChangeListener,
    windows_unwatched: Arc<AtomicBool>,
    ready: mpsc::SyncSender<Result<u32, String>>,
) {
    CALLBACK.with(|callback| {
        *callback.borrow_mut() = Some(CallbackContext {
            sender,
            failed: Arc::clone(&failed),
            listener,
            window_listener,
        });
    });
    let mut message: MSG = unsafe { std::mem::zeroed() };
    unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            std::ptr::null_mut(),
            Some(foreground_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if hook.is_null() {
        let error = io::Error::last_os_error().to_string();
        failed.store(true, Ordering::Release);
        let _ = ready.send(Err(error));
        return;
    }
    let visibility_hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_HIDE,
            std::ptr::null_mut(),
            Some(window_visibility_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if visibility_hook.is_null() {
        // Window changes are then found by listing the windows regularly.
        windows_unwatched.store(true, Ordering::Release);
        eprintln!(
            "Failed to watch window visibility: {}",
            io::Error::last_os_error()
        );
    }
    if ready.send(Ok(unsafe { GetCurrentThreadId() })).is_err() {
        eprintln!("Failed to report foreground monitor startup");
    } else {
        send_foreground(unsafe { GetForegroundWindow() });
        loop {
            let result = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
            if result == 0 {
                break;
            }
            if result == -1 {
                failed.store(true, Ordering::Release);
                eprintln!("Foreground monitor failed: {}", io::Error::last_os_error());
                break;
            }
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    if !visibility_hook.is_null() && unsafe { UnhookWinEvent(visibility_hook) } == 0 {
        eprintln!(
            "Failed to remove window visibility hook: {}",
            io::Error::last_os_error()
        );
    }
    if unsafe { UnhookWinEvent(hook) } == 0 {
        eprintln!(
            "Failed to remove foreground hook: {}",
            io::Error::last_os_error()
        );
    }
    CALLBACK.with(|callback| *callback.borrow_mut() = None);
}

fn run_recorder(
    receiver: mpsc::Receiver<Activation>,
    history: Arc<Mutex<History>>,
    failed: Arc<AtomicBool>,
    recorded_listener: ChangeListener,
) {
    while let Ok(activation) = receiver.recv() {
        let sequence = match history.lock() {
            Ok(mut history) => {
                let sequence = history.record_window(activation.window, activation.process);
                if sequence % 128 == 0 {
                    history
                        .windows
                        .retain(|&(window, process), _| valid_window(window, process));
                }
                sequence
            }
            Err(error) => {
                failed.store(true, Ordering::Release);
                eprintln!("Failed to record activated window: {error}");
                return;
            }
        };
        match executable_path(activation.process) {
            Ok(path) => match history.lock() {
                Ok(mut history) => {
                    history.executables.insert(path, sequence);
                }
                Err(error) => {
                    failed.store(true, Ordering::Release);
                    eprintln!("Failed to record activated executable: {error}");
                    return;
                }
            },
            Err(ExecutablePathError::ProcessUnavailable) => {}
            Err(error) => eprintln!(
                "Failed to inspect activated process {}: {error:?}",
                activation.process
            ),
        }
        if let Ok(listener) = recorded_listener.lock()
            && let Some(listener) = listener.as_ref()
        {
            listener();
        }
    }
}

struct HookWorker {
    thread_id: u32,
    thread: JoinHandle<()>,
    recorder: JoinHandle<()>,
}

pub(crate) struct ForegroundMonitor {
    history: Arc<Mutex<History>>,
    failed: Arc<AtomicBool>,
    listener: ChangeListener,
    window_listener: ChangeListener,
    recorded_listener: ChangeListener,
    windows_unwatched: Arc<AtomicBool>,
    worker: Option<HookWorker>,
}

impl ForegroundMonitor {
    fn start() -> Self {
        let history = Arc::new(Mutex::new(History::default()));
        let failed = Arc::new(AtomicBool::new(false));
        let listener: ChangeListener = Arc::default();
        let window_listener: ChangeListener = Arc::default();
        let recorded_listener: ChangeListener = Arc::default();
        let windows_unwatched = Arc::new(AtomicBool::new(false));
        let result = Self::start_worker(
            Arc::clone(&history),
            Arc::clone(&failed),
            Arc::clone(&listener),
            Arc::clone(&window_listener),
            Arc::clone(&recorded_listener),
            Arc::clone(&windows_unwatched),
        );
        let worker = match result {
            Ok(worker) => Some(worker),
            Err(error) => {
                failed.store(true, Ordering::Release);
                eprintln!("Failed to start foreground monitor: {error}");
                None
            }
        };
        Self {
            history,
            failed,
            listener,
            window_listener,
            recorded_listener,
            windows_unwatched,
            worker,
        }
    }

    fn start_worker(
        history: Arc<Mutex<History>>,
        failed: Arc<AtomicBool>,
        listener: ChangeListener,
        window_listener: ChangeListener,
        recorded_listener: ChangeListener,
        windows_unwatched: Arc<AtomicBool>,
    ) -> Result<HookWorker, String> {
        let (sender, receiver) = mpsc::channel::<Activation>();
        let recorder_failed = Arc::clone(&failed);
        let recorder = std::thread::Builder::new()
            .name("foreground-recorder".to_owned())
            .spawn(move || run_recorder(receiver, history, recorder_failed, recorded_listener))
            .map_err(|error| error.to_string())?;
        let (ready, result) = mpsc::sync_channel(1);
        let hook_failed = Arc::clone(&failed);
        let thread = match std::thread::Builder::new()
            .name("foreground-hook".to_owned())
            .spawn(move || {
                run_hook(
                    sender,
                    hook_failed,
                    listener,
                    window_listener,
                    windows_unwatched,
                    ready,
                )
            }) {
            Ok(thread) => thread,
            Err(error) => {
                if let Err(error) = recorder.join() {
                    eprintln!("Foreground recorder panicked: {error:?}");
                }
                return Err(error.to_string());
            }
        };
        match result.recv() {
            Ok(Ok(thread_id)) => Ok(HookWorker {
                thread_id,
                thread,
                recorder,
            }),
            result => {
                if let Err(error) = thread.join() {
                    eprintln!("Foreground hook panicked: {error:?}");
                }
                if let Err(error) = recorder.join() {
                    eprintln!("Foreground recorder panicked: {error:?}");
                }
                Err(match result {
                    Ok(Err(error)) => error,
                    Err(error) => error.to_string(),
                    Ok(Ok(_)) => unreachable!(),
                })
            }
        }
    }

    pub(crate) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
            || self
                .worker
                .as_ref()
                .is_some_and(|worker| worker.thread.is_finished() || worker.recorder.is_finished())
    }

    /// Sets what to call whenever the foreground window changes; it runs on the hook thread, so it
    /// must return quickly.
    pub(crate) fn set_change_listener(&self, listener: impl Fn() + Send + 'static) {
        match self.listener.lock() {
            Ok(mut current) => *current = Some(Box::new(listener)),
            Err(error) => eprintln!("Failed to set foreground change listener: {error}"),
        }
    }

    /// Sets what to call after the activation of another app's window is recorded, which can
    /// change the order `rank_games` and `rank_windows` give; it runs on the recorder thread.
    pub(crate) fn set_recorded_listener(&self, listener: impl Fn() + Send + 'static) {
        match self.recorded_listener.lock() {
            Ok(mut current) => *current = Some(Box::new(listener)),
            Err(error) => eprintln!("Failed to set foreground record listener: {error}"),
        }
    }

    /// Sets what to call whenever a top-level window is shown or hidden; it runs on the hook
    /// thread, so it must return quickly.
    pub(crate) fn set_window_listener(&self, listener: impl Fn() + Send + 'static) {
        match self.window_listener.lock() {
            Ok(mut current) => *current = Some(Box::new(listener)),
            Err(error) => eprintln!("Failed to set window change listener: {error}"),
        }
    }

    /// Whether shown and hidden windows are reported to the window listener.
    pub(crate) fn watches_windows(&self) -> bool {
        !self.failed() && !self.windows_unwatched.load(Ordering::Acquire)
    }

    pub(crate) fn rank_windows(&self, windows: &mut [WindowInfo]) -> Result<(), String> {
        let mut history = self.history.lock().map_err(|error| error.to_string())?;
        history
            .windows
            .retain(|&(window, process), _| valid_window(window, process));
        for window in windows {
            window.last_active = history
                .windows
                .get(&(window.window_id, window.process_id))
                .copied();
        }
        Ok(())
    }

    pub(crate) fn rank_games(&self, games: &mut [Game]) -> Result<(), String> {
        let history = self.history.lock().map_err(|error| error.to_string())?;
        let paths: Vec<_> = games
            .iter()
            .map(|game| game.executable_path.as_str())
            .collect();
        let ranks = history.game_ranks(&paths, crate::games::same_executable)?;
        let by_id: HashMap<_, _> = games
            .iter()
            .zip(ranks)
            .map(|(game, rank)| (game.game_id.clone(), rank))
            .collect();
        games.sort_by(|a, b| by_id[&b.game_id].cmp(&by_id[&a.game_id]));
        Ok(())
    }
}

impl Drop for ForegroundMonitor {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            if unsafe { PostThreadMessageW(worker.thread_id, WM_QUIT, 0, 0) } == 0 {
                eprintln!(
                    "Failed to stop foreground monitor: {}",
                    io::Error::last_os_error()
                );
                return;
            }
            if let Err(error) = worker.thread.join() {
                eprintln!("Foreground hook panicked: {error:?}");
            }
            if let Err(error) = worker.recorder.join() {
                eprintln!("Foreground recorder panicked: {error:?}");
            }
        }
    }
}

pub(crate) fn setup(app: &mut tauri::App) {
    app.manage(ForegroundMonitor::start());
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};

    use super::{Activation, ForegroundMonitor, History, run_recorder};

    #[test]
    fn foreground_hook_starts_and_stops() {
        let monitor = ForegroundMonitor::start();
        assert!(!monitor.failed());
        drop(monitor);
    }

    #[test]
    fn tracks_recency_per_window_and_process() {
        let mut history = History::default();
        let first = history.record_window(1, 10);
        let second = history.record_window(2, 10);
        let latest = history.record_window(1, 10);
        assert!(first < second && second < latest);
        assert_eq!(history.windows.get(&(1, 10)), Some(&latest));
        assert_eq!(history.windows.get(&(2, 10)), Some(&second));
        assert_eq!(history.windows.get(&(1, 11)), None);
    }

    #[test]
    fn recorder_keeps_rapid_activation_order() {
        let history = Arc::new(Mutex::new(History::default()));
        let failed = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let process = std::process::id();
        for window in [1, 2, 1] {
            sender.send(Activation { window, process }).unwrap();
        }
        drop(sender);
        let recorded = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&recorded);
        let listener: super::ChangeListener = Arc::new(Mutex::new(Some(Box::new(move || {
            counter.fetch_add(1, Ordering::AcqRel);
        }))));
        run_recorder(
            receiver,
            Arc::clone(&history),
            Arc::clone(&failed),
            listener,
        );
        assert_eq!(recorded.load(Ordering::Acquire), 3);
        let history = history.lock().unwrap();
        assert_eq!(history.windows.get(&(1, process)), Some(&3));
        assert_eq!(history.windows.get(&(2, process)), Some(&2));
        assert_eq!(history.executables.values().copied().max(), Some(3));
        assert!(!failed.load(Ordering::Acquire));
    }

    #[test]
    fn game_ranks_use_latest_matching_executable_and_propagate_errors() {
        let mut history = History::default();
        history.executables.insert("C:\\Games\\A.exe".into(), 1);
        history.executables.insert("c:\\games\\a.EXE".into(), 3);
        history.executables.insert("C:\\Games\\B.exe".into(), 2);
        let paths = ["c:\\games\\a.exe", "C:\\Games\\B.exe", "C:\\Games\\C.exe"];
        assert_eq!(
            history
                .game_ranks(&paths, |a, b| Ok(a.eq_ignore_ascii_case(b)))
                .unwrap(),
            vec![Some(3), Some(2), None]
        );
        assert!(
            history
                .game_ranks(&paths, |_, _| Err("comparison failed".into()))
                .is_err()
        );
    }

    #[test]
    fn game_ranks_use_windows_path_comparison() {
        let mut history = History::default();
        history.executables.insert(r"C:\Games\Å\game.exe".into(), 4);
        assert_eq!(
            history
                .game_ranks(
                    &[r"c:\games\å\other\..\GAME.exe"],
                    crate::games::same_executable
                )
                .unwrap(),
            vec![Some(4)]
        );
    }
}
