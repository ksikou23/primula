#[cfg(target_os = "windows")]
mod foreground;
mod games;
mod playtime;
mod running_games;
mod settings;
mod tray;
mod windows;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct Shutdown {
    stopping: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
}

impl Shutdown {
    fn request(
        &mut self,
        stop: impl FnOnce() -> Result<(), String> + Send + 'static,
        exit: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<bool> {
        if self.stopped.load(Ordering::Acquire) {
            return Ok(false);
        }
        if self
            .stopping
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let stopped = Arc::clone(&self.stopped);
            let stopping = Arc::clone(&self.stopping);
            if let Err(error) = std::thread::Builder::new()
                .name("shutdown".to_owned())
                .spawn(move || match stop() {
                    Ok(()) => {
                        stopped.store(true, Ordering::Release);
                        exit();
                    }
                    Err(error) => {
                        eprintln!("Failed to stop before shutdown: {error}");
                        stopping.store(false, Ordering::Release);
                    }
                })
            {
                self.stopping.store(false, Ordering::Release);
                return Err(error);
            }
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
            settings::setup(app)?;
            tray::setup(app)?;
            playtime::setup(app)?;
            #[cfg(target_os = "windows")]
            foreground::setup(app);
            running_games::setup(app)?;
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![
            settings::get_ui_settings,
            settings::set_ui_setting,
            settings::get_background_mute_settings,
            settings::set_background_mute_settings,
            settings::get_default_hidden_executables,
            tray::get_tray_enabled,
            tray::set_tray_enabled,
            tray::set_tray_menu_text,
            windows::list_windows,
            windows::window_executable_icon,
            games::register_game,
            games::list_games,
            games::get_game,
            games::get_game_total_playtime,
            games::list_playtime_games,
            games::list_game_background_mute_overrides,
            games::get_playtime_history,
            games::get_playtime_history_dates,
            games::set_game_playtime_mode,
            games::set_game_background_mute_enabled_override,
            games::set_game_background_mute_delay_override,
            games::registered_window_paths,
            games::delete_game,
            playtime::get_playtime_settings,
            playtime::set_playtime_settings,
            playtime::get_playtime_status,
            playtime::dismiss_playtime_notice,
            playtime::resolve_playtime_shutdown,
            running_games::get_running_games
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |app, event| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                let stop_app = app.clone();
                let exit_app = app.clone();
                match shutdown.request(
                    move || {
                        let discard = playtime::take_discard_on_exit(&stop_app)?;
                        match running_games::stop(&stop_app, discard) {
                            Ok(()) => Ok(()),
                            Err(error) => {
                                playtime::shutdown_failed(&stop_app);
                                Err(error)
                            }
                        }
                    },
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
                        Ok(())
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
        assert!(!shutdown.request(|| Ok(()), || {}).unwrap());
    }
}
