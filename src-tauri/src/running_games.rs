use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::Serialize;
use tauri::{Manager, State};

use crate::games::{self, RunningGames};
use crate::playtime::Tracker;

const REFRESH_INTERVAL: Duration = Duration::from_secs(5);
/// Sent when the running games or their order change, so the app reads them only then.
const RUNNING_GAMES_CHANGED_EVENT: &str = "running-games-changed";

pub(crate) fn notify_changed(app: &tauri::AppHandle) {
    use tauri::Emitter;
    if let Err(error) = app.emit(RUNNING_GAMES_CHANGED_EVENT, ()) {
        eprintln!("Failed to notify running games changes: {error}");
    }
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub(crate) enum RunningGamesState {
    Loading,
    Loaded {
        result: RunningGames,
        #[serde(rename = "foregroundTrackingFailed")]
        foreground_tracking_failed: bool,
    },
    Error {
        error: String,
    },
}

pub(crate) struct RunningGamesMonitor {
    state: Arc<Mutex<RunningGamesState>>,
    worker: MonitorWorker,
}

impl RunningGamesMonitor {
    pub(crate) fn snapshot(&self) -> Result<RunningGamesState, String> {
        self.state
            .lock()
            .map(|snapshot| snapshot.clone())
            .map_err(|error| error.to_string())
    }
}

pub(crate) enum MonitorCommand {
    Refresh,
    RefreshAndReply(mpsc::Sender<()>),
    #[cfg(test)]
    Stop,
    Shutdown {
        discard: bool,
        reply: mpsc::Sender<Result<(), String>>,
    },
}

struct MonitorWorker {
    sender: mpsc::Sender<MonitorCommand>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl MonitorWorker {
    fn start(
        interval: Duration,
        refresh: impl FnMut() + Send + 'static,
        shutdown: impl FnMut(bool) -> Result<(), String> + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("running-games-monitor".to_owned())
            .spawn(move || run_monitor_with_shutdown(receiver, interval, refresh, shutdown))?;
        Ok(Self {
            sender,
            thread: Mutex::new(Some(thread)),
        })
    }

    #[cfg(test)]
    fn stop(&self) {
        let thread = match self.thread.lock() {
            Ok(mut thread) => thread.take(),
            Err(error) => {
                eprintln!("Failed to lock running games monitor thread: {error}");
                error.into_inner().take()
            }
        };
        if let Some(thread) = thread {
            if let Err(error) = self.sender.send(MonitorCommand::Stop) {
                eprintln!("Failed to stop running games monitor: {error}");
            }
            if let Err(error) = thread.join() {
                eprintln!("Running games monitor thread panicked: {error:?}");
            }
        }
    }

    fn try_shutdown(&self, discard: bool) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        if let Err(error) = self
            .sender
            .send(MonitorCommand::Shutdown { discard, reply })
        {
            if !discard {
                return Err(error.to_string());
            }
            if let Some(thread) = self
                .thread
                .lock()
                .map_err(|error| error.to_string())?
                .take()
            {
                if let Err(error) = thread.join() {
                    eprintln!("Running games monitor panicked: {error:?}");
                }
            }
            return Ok(());
        }
        result.recv().map_err(|error| error.to_string())??;
        let thread = self
            .thread
            .lock()
            .map_err(|error| error.to_string())?
            .take();
        if let Some(thread) = thread {
            thread
                .join()
                .map_err(|error| format!("Running games monitor panicked: {error:?}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn run_monitor(
    receiver: mpsc::Receiver<MonitorCommand>,
    interval: Duration,
    refresh: impl FnMut(),
) {
    run_monitor_with_shutdown(receiver, interval, refresh, |_| Ok(()));
}

fn run_monitor_with_shutdown(
    receiver: mpsc::Receiver<MonitorCommand>,
    interval: Duration,
    mut refresh: impl FnMut(),
    mut shutdown: impl FnMut(bool) -> Result<(), String>,
) {
    let mut replies: Vec<mpsc::Sender<()>> = Vec::new();
    loop {
        refresh();
        for reply in replies.drain(..) {
            if let Err(error) = reply.send(()) {
                eprintln!("Failed to report running games refresh: {error}");
            }
        }
        match receiver.recv_timeout(interval) {
            #[cfg(test)]
            Ok(MonitorCommand::Stop) => break,
            Ok(MonitorCommand::Shutdown { discard, reply }) => {
                let result = shutdown(discard);
                let stopped = result.is_ok();
                if let Err(error) = reply.send(result) {
                    eprintln!("Failed to report monitor shutdown result: {error}");
                }
                if stopped {
                    break;
                }
            }
            Ok(command @ (MonitorCommand::Refresh | MonitorCommand::RefreshAndReply(_))) => {
                if let MonitorCommand::RefreshAndReply(reply) = command {
                    replies.push(reply);
                }
                loop {
                    match receiver.try_recv() {
                        Ok(MonitorCommand::Refresh) => {}
                        Ok(MonitorCommand::RefreshAndReply(reply)) => replies.push(reply),
                        #[cfg(test)]
                        Ok(MonitorCommand::Stop) => return,
                        Err(mpsc::TryRecvError::Disconnected) => return,
                        Ok(MonitorCommand::Shutdown { discard, reply }) => {
                            let result = shutdown(discard);
                            let stopped = result.is_ok();
                            if let Err(error) = reply.send(result) {
                                eprintln!("Failed to report monitor shutdown result: {error}");
                            }
                            if stopped {
                                return;
                            }
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let state = Arc::new(Mutex::new(RunningGamesState::Loading));
    let worker_state = Arc::clone(&state);
    let handle = app.handle().clone();
    let tracker = Arc::new(Mutex::new(Tracker::new()));
    let refresh_tracker = Arc::clone(&tracker);
    let shutdown_handle = handle.clone();
    #[cfg(debug_assertions)]
    let mut first_refresh = true;
    #[cfg(target_os = "windows")]
    let mut reported = None;
    let worker = MonitorWorker::start(
        REFRESH_INTERVAL,
        move || {
            #[cfg(debug_assertions)]
            let started = std::time::Instant::now();
            let result = games::list_running_games(&handle);
            #[cfg(debug_assertions)]
            if first_refresh {
                eprintln!(
                    "[startup/monitor] list running games: {:.1} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
            #[cfg(all(debug_assertions, target_os = "windows"))]
            let sandboxie_started = std::time::Instant::now();
            #[cfg(target_os = "windows")]
            if let Ok(ref running) = result {
                games::sandboxie_monitor::refresh(&handle, &running.games);
            }
            #[cfg(all(debug_assertions, target_os = "windows"))]
            if first_refresh {
                eprintln!(
                    "[startup/monitor] Sandboxie refresh: {:.1} ms",
                    sandboxie_started.elapsed().as_secs_f64() * 1000.0
                );
            }
            #[cfg(debug_assertions)]
            let tracker_started = std::time::Instant::now();
            match refresh_tracker.lock() {
                Ok(mut tracker) => tracker.refresh(&handle, &result, true),
                Err(error) => eprintln!("Failed to lock playtime tracker: {error}"),
            }
            #[cfg(debug_assertions)]
            if first_refresh {
                eprintln!(
                    "[startup/monitor] playtime refresh: {:.1} ms; total: {:.1} ms",
                    tracker_started.elapsed().as_secs_f64() * 1000.0,
                    started.elapsed().as_secs_f64() * 1000.0
                );
                first_refresh = false;
            }
            let state = match result {
                Ok(result) => RunningGamesState::Loaded {
                    result,
                    foreground_tracking_failed: false,
                },
                Err(error) => RunningGamesState::Error { error },
            };
            let changed = match worker_state.lock() {
                Ok(mut current) => {
                    let changed = *current != state;
                    *current = state;
                    changed
                }
                Err(error) => {
                    eprintln!("Failed to update running games state: {error}");
                    false
                }
            };
            if changed {
                #[cfg(target_os = "windows")]
                crate::audio::running_games_changed();
                #[cfg(target_os = "windows")]
                if let Ok(current) = worker_state.lock()
                    && let RunningGamesState::Loaded { result, .. } = &*current
                {
                    let game_ids = result.games.iter().map(|game| game.game_id.clone());
                    crate::box_snapshots::running_games_changed(&handle, game_ids.collect());
                    crate::playtime_sharing::request(&handle);
                    crate::screenshots::update_hotkey(&handle);
                }
                notify_changed(&handle);
                #[cfg(target_os = "windows")]
                if let Ok(current) = worker_state.lock() {
                    let view = remote_view(&current);
                    if view != reported {
                        reported = view;
                        crate::remote_process::report_games_changed(&handle);
                    }
                }
            }
        },
        move |discard| {
            if discard {
                return Ok(());
            }
            let mut tracker = tracker.lock().map_err(|error| error.to_string())?;
            let result = games::list_running_games(&shutdown_handle);
            tracker.refresh(&shutdown_handle, &result, false);
            tracker.finish();
            tracker.save(&shutdown_handle)
        },
    )?;
    app.manage(RunningGamesMonitor { state, worker });
    // The running games are ordered by when they were last in front.
    #[cfg(target_os = "windows")]
    if let Some(foreground) = app.try_state::<crate::foreground::ForegroundMonitor>() {
        let handle = app.handle().clone();
        foreground.set_recorded_listener(move || {
            notify_changed(&handle);
            games::detection::foreground_changed(&handle);
            crate::screenshots::update_hotkey(&handle);
        });
    }
    Ok(())
}

/// What the remote shows of the running games, whose changes the hubs that show this PC's games
/// hear of: not their titles or order.
#[cfg(target_os = "windows")]
fn remote_view(
    state: &RunningGamesState,
) -> Option<(
    std::collections::BTreeSet<String>,
    std::collections::BTreeSet<String>,
    bool,
)> {
    let RunningGamesState::Loaded { result, .. } = state else {
        return None;
    };
    Some((
        result
            .games
            .iter()
            .map(|game| game.game_id.clone())
            .collect(),
        result.uncertain_game_ids.iter().cloned().collect(),
        result.incomplete,
    ))
}

pub(crate) fn request_refresh(app: &tauri::AppHandle) {
    if let Err(error) = app
        .state::<RunningGamesMonitor>()
        .worker
        .sender
        .send(MonitorCommand::Refresh)
    {
        eprintln!("Failed to request running games refresh: {error}");
    }
}

pub(crate) fn stop(app: &tauri::AppHandle, discard: bool) -> Result<(), String> {
    app.state::<RunningGamesMonitor>()
        .worker
        .try_shutdown(discard)
}

#[tauri::command]
pub(crate) async fn refresh_running_games_for_update(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let monitor = app.state::<RunningGamesMonitor>();
        let (reply, result) = mpsc::channel();
        monitor
            .worker
            .sender
            .send(MonitorCommand::RefreshAndReply(reply))
            .map_err(|error| error.to_string())?;
        result.recv().map_err(|error| error.to_string())?;
        match monitor.snapshot()? {
            RunningGamesState::Loaded { .. } => Ok(()),
            RunningGamesState::Error { error } => Err(error),
            RunningGamesState::Loading => Err("Running games refresh did not complete".into()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) fn get_running_games(
    app: tauri::AppHandle,
    monitor: State<'_, RunningGamesMonitor>,
) -> Result<RunningGamesState, String> {
    let state = monitor.snapshot()?;
    #[cfg(target_os = "windows")]
    {
        if let RunningGamesState::Loaded { mut result, .. } = state {
            let foreground = app.state::<crate::foreground::ForegroundMonitor>();
            foreground.rank_games(&mut result.games)?;
            return Ok(RunningGamesState::Loaded {
                result,
                foreground_tracking_failed: foreground.failed(),
            });
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = app;
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_refreshes_on_start_and_request_without_overlapping() {
        let (sender, receiver) = mpsc::channel();
        let (observed, results) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut count = 0;
            run_monitor(receiver, Duration::from_secs(60), || {
                count += 1;
                observed.send(count).unwrap();
            });
        });

        assert_eq!(results.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        sender.send(MonitorCommand::Refresh).unwrap();
        assert_eq!(results.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
        drop(sender);
        worker.join().unwrap();
    }

    #[test]
    fn requested_refresh_is_acknowledged_after_completion() {
        let (sender, receiver) = mpsc::channel();
        let (started, observed) = mpsc::channel();
        let (release, proceed) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_monitor(receiver, Duration::from_secs(60), || {
                started.send(()).unwrap();
                proceed.recv().unwrap();
            });
        });
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        let (reply, result) = mpsc::channel();
        sender.send(MonitorCommand::RefreshAndReply(reply)).unwrap();
        release.send(()).unwrap();
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(result.recv_timeout(Duration::from_millis(50)).is_err());
        release.send(()).unwrap();
        result.recv_timeout(Duration::from_secs(2)).unwrap();
        drop(sender);
        worker.join().unwrap();
    }

    #[test]
    fn monitor_refreshes_periodically_without_requests() {
        let (sender, receiver) = mpsc::channel();
        let (observed, results) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_monitor(receiver, Duration::from_millis(20), || {
                observed.send(()).unwrap();
            });
        });

        results.recv_timeout(Duration::from_secs(2)).unwrap();
        results.recv_timeout(Duration::from_secs(2)).unwrap();
        drop(sender);
        worker.join().unwrap();
    }

    #[test]
    fn stop_waits_for_current_refresh() {
        let (started, observed) = mpsc::channel();
        let (release, proceed) = mpsc::channel();
        let worker = Arc::new(
            MonitorWorker::start(
                Duration::from_secs(60),
                move || {
                    started.send(()).unwrap();
                    proceed.recv().unwrap();
                },
                |_| Ok(()),
            )
            .unwrap(),
        );
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        let (finished, result) = mpsc::channel();
        let stop_worker = Arc::clone(&worker);
        let stopper = std::thread::spawn(move || {
            stop_worker.stop();
            finished.send(()).unwrap();
        });
        assert!(matches!(
            result.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        release.send(()).unwrap();
        result.recv_timeout(Duration::from_secs(2)).unwrap();
        stopper.join().unwrap();
        assert!(observed.try_recv().is_err());
    }

    #[test]
    fn stop_takes_precedence_over_queued_refreshes() {
        let (sender, receiver) = mpsc::channel();
        let (started, observed) = mpsc::channel();
        let (release, proceed) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_monitor(receiver, Duration::from_secs(60), || {
                started.send(()).unwrap();
                proceed.recv().unwrap();
            });
        });
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        sender.send(MonitorCommand::Refresh).unwrap();
        sender.send(MonitorCommand::Stop).unwrap();
        release.send(()).unwrap();
        worker.join().unwrap();
        assert!(observed.try_recv().is_err());
    }

    #[test]
    fn failed_shutdown_keeps_monitor_running_until_retry_succeeds() {
        let (observed, results) = mpsc::channel();
        let mut attempts = 0;
        let worker = MonitorWorker::start(
            Duration::from_secs(60),
            move || observed.send(()).unwrap(),
            move |_| {
                attempts += 1;
                if attempts == 1 {
                    Err("save failed".to_owned())
                } else {
                    Ok(())
                }
            },
        )
        .unwrap();
        results.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(worker.try_shutdown(false).is_err());
        results.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(worker.try_shutdown(false).is_ok());
    }
}
