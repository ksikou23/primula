mod games;
mod running_games;
mod tray;
mod windows;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct Shutdown {
    stopping: bool,
    stopped: Arc<AtomicBool>,
}

impl Shutdown {
    fn request(
        &mut self,
        stop: impl FnOnce() + Send + 'static,
        exit: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<bool> {
        if self.stopped.load(Ordering::Acquire) {
            return Ok(false);
        }
        if !self.stopping {
            let stopped = Arc::clone(&self.stopped);
            std::thread::Builder::new()
                .name("shutdown".to_owned())
                .spawn(move || {
                    stop();
                    stopped.store(true, Ordering::Release);
                    exit();
                })?;
            self.stopping = true;
        }
        Ok(true)
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "windows")]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        tray::show_window(app);
    }));

    let mut shutdown = Shutdown::default();
    builder
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            tray::setup(app)?;
            running_games::setup(app)?;
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![
            tray::get_tray_enabled,
            tray::set_tray_enabled,
            tray::set_tray_menu_text,
            windows::list_windows,
            windows::window_executable_icon,
            games::register_game,
            games::list_games,
            running_games::get_running_games,
            games::registered_window_paths,
            games::delete_game
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |app, event| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                let stop_app = app.clone();
                let exit_app = app.clone();
                match shutdown.request(
                    move || running_games::stop(&stop_app),
                    move || exit_app.exit(code.unwrap_or(0)),
                ) {
                    Ok(false) => {}
                    Ok(true) => api.prevent_exit(),
                    Err(error) => {
                        api.prevent_exit();
                        eprintln!("Failed to start shutdown: {error}");
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn shutdown_waits_for_stop_and_coalesces_exit_requests() {
        let mut shutdown = Shutdown::default();
        let (started, observed) = mpsc::channel();
        let (release, proceed) = mpsc::channel();
        let (exited, result) = mpsc::channel();

        assert!(
            shutdown
                .request(
                    move || {
                        started.send(()).unwrap();
                        proceed.recv().unwrap();
                    },
                    move || exited.send(()).unwrap(),
                )
                .unwrap()
        );
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            shutdown
                .request(
                    || panic!("stop called twice"),
                    || panic!("exit called twice")
                )
                .unwrap()
        );
        assert!(matches!(result.try_recv(), Err(mpsc::TryRecvError::Empty)));
        release.send(()).unwrap();
        result.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!shutdown.request(|| {}, || {}).unwrap());
    }
}
