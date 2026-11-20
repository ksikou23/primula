use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::Serialize;
use tauri::{Manager, State};

use crate::games::{self, RunningGames};

const REFRESH_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub(crate) enum RunningGamesState {
    Loading,
    Loaded { result: RunningGames },
    Error { error: String },
}

pub(crate) struct RunningGamesMonitor {
    state: Arc<Mutex<RunningGamesState>>,
    worker: MonitorWorker,
}

pub(crate) enum MonitorCommand {
    Refresh,
    Stop,
}

struct MonitorWorker {
    sender: mpsc::Sender<MonitorCommand>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl MonitorWorker {
    fn start(interval: Duration, refresh: impl FnMut() + Send + 'static) -> std::io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("running-games-monitor".to_owned())
            .spawn(move || run_monitor(receiver, interval, refresh))?;
        Ok(Self {
            sender,
            thread: Mutex::new(Some(thread)),
        })
    }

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
}

pub(crate) fn run_monitor(
    receiver: mpsc::Receiver<MonitorCommand>,
    interval: Duration,
    mut refresh: impl FnMut(),
) {
    loop {
        refresh();
        match receiver.recv_timeout(interval) {
            Ok(MonitorCommand::Stop) => break,
            Ok(MonitorCommand::Refresh) => loop {
                match receiver.try_recv() {
                    Ok(MonitorCommand::Refresh) => {}
                    Ok(MonitorCommand::Stop) | Err(mpsc::TryRecvError::Disconnected) => return,
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let state = Arc::new(Mutex::new(RunningGamesState::Loading));
    let worker_state = Arc::clone(&state);
    let handle = app.handle().clone();
    let worker = MonitorWorker::start(REFRESH_INTERVAL, move || {
        let state = match games::list_running_games(&handle) {
            Ok(result) => RunningGamesState::Loaded { result },
            Err(error) => RunningGamesState::Error { error },
        };
        match worker_state.lock() {
            Ok(mut current) => *current = state,
            Err(error) => {
                eprintln!("Failed to update running games state: {error}");
            }
        }
    })?;
    app.manage(RunningGamesMonitor { state, worker });
    Ok(())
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

pub(crate) fn stop(app: &tauri::AppHandle) {
    app.state::<RunningGamesMonitor>().worker.stop();
}

#[tauri::command]
pub(crate) fn get_running_games(
    monitor: State<'_, RunningGamesMonitor>,
) -> Result<RunningGamesState, String> {
    monitor
        .state
        .lock()
        .map(|snapshot| snapshot.clone())
        .map_err(|error| error.to_string())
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
            MonitorWorker::start(Duration::from_secs(60), move || {
                started.send(()).unwrap();
                proceed.recv().unwrap();
            })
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
}
