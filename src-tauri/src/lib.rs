#[cfg(target_os = "windows")]
mod audio;
mod audio_notices;
mod brands;
#[cfg(target_os = "windows")]
mod bulk_update;
#[cfg(target_os = "windows")]
mod erogamescape;
#[cfg(target_os = "windows")]
mod foreground;
mod games;
mod playtime;
mod running_games;
#[cfg(target_os = "windows")]
mod sandboxie;
mod settings;
mod startup;
mod tray;
#[cfg(target_os = "windows")]
mod vndb;
mod windows;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "windows")]
use tauri::Manager;

#[cfg(not(target_os = "windows"))]
#[tauri::command]
fn get_erogamescape_update_status() -> serde_json::Value {
    serde_json::json!({
        "status": "idle",
        "stage": "preparing",
        "completed": 0,
        "total": 0,
        "generation": 0,
        "vndbWaiting": false,
        "vndbCountsReady": false,
        "vndbFound": 0,
        "vndbMissing": 0,
        "vndbInvalid": 0,
        "vndbFailed": 0,
        "vndbUnprocessed": 0
    })
}

#[cfg(not(target_os = "windows"))]
#[tauri::command]
fn resolve_erogamescape_update_start() -> bool {
    true
}

#[derive(Default)]
struct Shutdown {
    stopping: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
}

enum ShutdownFailure {
    Audio(String),
    Playtime(String),
    Other(String),
}

impl Shutdown {
    fn request(
        &mut self,
        stop: impl FnOnce() -> Result<(), ShutdownFailure> + Send + 'static,
        on_error: impl FnOnce(ShutdownFailure) + Send + 'static,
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
                        stopping.store(false, Ordering::Release);
                        on_error(error);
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

fn stop_before_exit<E>(
    prepare_audio: impl FnOnce() -> Result<(), E>,
    stop_running_games: impl FnOnce() -> Result<(), E>,
    finish_audio: impl FnOnce(),
    resume_audio: impl FnOnce(),
) -> Result<(), E> {
    prepare_audio()?;
    if let Err(error) = stop_running_games() {
        resume_audio();
        return Err(error);
    }
    finish_audio();
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "windows")]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        tray::show_window(app);
    }));
    #[cfg(target_os = "windows")]
    let builder = builder.plugin(
        tauri_plugin_autostart::Builder::new()
            .arg("--autostart")
            .build(),
    );

    let mut shutdown = Shutdown::default();
    builder
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            settings::setup(app)?;
            startup::setup(app)?;
            games::setup_database(app);
            #[cfg(target_os = "windows")]
            erogamescape::setup(app)?;
            #[cfg(target_os = "windows")]
            vndb::setup(app)?;
            #[cfg(target_os = "windows")]
            erogamescape::thumbnail::setup(app)?;
            tray::setup(app)?;
            playtime::setup(app)?;
            audio_notices::setup(app);
            #[cfg(target_os = "windows")]
            app.manage(games::sandboxie_monitor::SandboxieNotices::default());
            #[cfg(target_os = "windows")]
            foreground::setup(app);
            #[cfg(target_os = "windows")]
            audio::setup(app)?;
            running_games::setup(app)?;
            #[cfg(target_os = "windows")]
            erogamescape::thumbnail::start(app.handle().clone());
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![
            settings::get_ui_settings,
            settings::open_settings_folder,
            settings::set_ui_setting,
            settings::get_background_mute_settings,
            settings::set_background_mute_settings,
            settings::get_sandboxie_settings,
            settings::set_sandboxie_settings,
            settings::get_default_hidden_executables,
            tray::get_tray_enabled,
            tray::set_tray_enabled,
            tray::set_tray_menu_text,
            startup::get_windows_startup_status,
            startup::set_windows_startup_enabled,
            windows::list_windows,
            windows::window_executable_icon,
            games::check_game_database,
            brands::get_brands,
            brands::save_local_brand,
            brands::delete_local_brand,
            brands::set_game_brand,
            games::register_game,
            #[cfg(target_os = "windows")]
            games::get_game_sandboxie_settings,
            #[cfg(target_os = "windows")]
            games::set_game_sandboxie_settings,
            #[cfg(target_os = "windows")]
            games::show_game_in_sandboxie,
            #[cfg(target_os = "windows")]
            games::sandboxie_monitor::get_sandboxie_notices,
            #[cfg(target_os = "windows")]
            games::sandboxie_monitor::dismiss_sandboxie_notice,
            #[cfg(target_os = "windows")]
            games::sandboxie_monitor::accept_sandboxie_notice,
            games::list_games,
            games::get_game_data_snapshot,
            games::get_game,
            games::launch_game,
            games::show_running_game,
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
            #[cfg(target_os = "windows")]
            erogamescape::search_erogamescape,
            #[cfg(target_os = "windows")]
            erogamescape::get_erogamescape_link,
            #[cfg(target_os = "windows")]
            erogamescape::link_erogamescape,
            #[cfg(target_os = "windows")]
            erogamescape::unlink_erogamescape,
            #[cfg(target_os = "windows")]
            erogamescape::update_erogamescape,
            #[cfg(target_os = "windows")]
            erogamescape::resolve_erogamescape_update_start,
            #[cfg(not(target_os = "windows"))]
            resolve_erogamescape_update_start,
            #[cfg(target_os = "windows")]
            erogamescape::get_erogamescape_update_status,
            #[cfg(not(target_os = "windows"))]
            get_erogamescape_update_status,
            #[cfg(target_os = "windows")]
            erogamescape::thumbnail::get_game_thumbnail,
            #[cfg(target_os = "windows")]
            erogamescape::thumbnail::get_cached_game_thumbnail,
            #[cfg(target_os = "windows")]
            erogamescape::thumbnail::set_thumbnail_priority,
            #[cfg(target_os = "windows")]
            erogamescape::thumbnail::refresh_all_game_thumbnails,
            playtime::get_playtime_settings,
            playtime::set_playtime_settings,
            playtime::get_playtime_status,
            playtime::dismiss_playtime_notice,
            playtime::resolve_playtime_shutdown,
            audio_notices::get_audio_notices,
            audio_notices::dismiss_audio_notice,
            audio_notices::acknowledge_audio_review,
            audio_notices::get_audio_shutdown_status,
            audio_notices::resolve_audio_shutdown,
            running_games::refresh_running_games_for_update,
            running_games::get_running_games,
            running_games::get_running_games_snapshot
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |app, event| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                #[cfg(target_os = "windows")]
                if !shutdown.stopped.load(Ordering::Acquire) {
                    match app
                        .state::<erogamescape::ErogamescapeState>()
                        .coordinator
                        .begin_exit()
                    {
                        Ok(true) => {}
                        Ok(false) => {
                            api.prevent_exit();
                            tray::show_window(app);
                            return;
                        }
                        Err(error) => {
                            api.prevent_exit();
                            eprintln!("Failed to coordinate shutdown: {error}");
                            return;
                        }
                    }
                }
                let stop_app = app.clone();
                let exit_app = app.clone();
                let error_app = app.clone();
                match shutdown.request(
                    move || {
                        let discard = playtime::take_discard_on_exit(&stop_app)
                            .map_err(ShutdownFailure::Other)?;
                        let force_audio = audio_notices::take_force_exit(&stop_app)
                            .map_err(ShutdownFailure::Other)?;
                        stop_before_exit(
                            || {
                                #[cfg(target_os = "windows")]
                                if !force_audio
                                    && let Err(error) = audio::prepare_shutdown(&stop_app)
                                {
                                    return Err(ShutdownFailure::Audio(error));
                                }
                                #[cfg(not(target_os = "windows"))]
                                let _ = force_audio;
                                Ok(())
                            },
                            || match running_games::stop(&stop_app, discard) {
                                Ok(()) => Ok(()),
                                Err(error) => Err(ShutdownFailure::Playtime(error)),
                            },
                            || {
                                #[cfg(target_os = "windows")]
                                if let Err(error) = audio::finish(&stop_app) {
                                    eprintln!(
                                        "Failed to stop background audio before shutdown: {error}"
                                    );
                                }
                            },
                            || {
                                #[cfg(target_os = "windows")]
                                if !force_audio && let Err(error) = audio::resume(&stop_app) {
                                    eprintln!("Failed to resume audio monitoring: {error}");
                                }
                            },
                        )
                    },
                    move |error| {
                        #[cfg(target_os = "windows")]
                        if let Err(error) = error_app
                            .state::<erogamescape::ErogamescapeState>()
                            .coordinator
                            .exit_failed()
                        {
                            eprintln!("Failed to reset shutdown state: {error}");
                        }
                        match error {
                            ShutdownFailure::Audio(error) => {
                                eprintln!("Failed to prepare audio shutdown: {error}");
                                audio_notices::shutdown_failed(&error_app);
                            }
                            ShutdownFailure::Playtime(error) => {
                                eprintln!("Failed to stop running games: {error}");
                                playtime::shutdown_failed(&error_app);
                            }
                            ShutdownFailure::Other(error) => {
                                eprintln!("Failed to stop before shutdown: {error}");
                            }
                        }
                    },
                    move || {
                        #[cfg(target_os = "windows")]
                        erogamescape::thumbnail::stop(&exit_app);
                        exit_app.exit(code.unwrap_or(0))
                    },
                ) {
                    Ok(false) => {}
                    Ok(true) => api.prevent_exit(),
                    Err(error) => {
                        api.prevent_exit();
                        #[cfg(target_os = "windows")]
                        if let Err(error) = app
                            .state::<erogamescape::ErogamescapeState>()
                            .coordinator
                            .exit_failed()
                        {
                            eprintln!("Failed to reset shutdown state: {error}");
                        }
                        eprintln!("Failed to start shutdown: {error}");
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn shutdown_resumes_audio_if_running_games_fails() {
        let calls = RefCell::new(Vec::new());
        let failure = stop_before_exit(
            || {
                calls.borrow_mut().push("prepare audio");
                Ok(())
            },
            || {
                calls.borrow_mut().push("running games");
                Err("save failed".to_owned())
            },
            || calls.borrow_mut().push("finish audio"),
            || calls.borrow_mut().push("resume audio"),
        );
        assert_eq!(failure.unwrap_err(), "save failed");
        assert_eq!(
            *calls.borrow(),
            ["prepare audio", "running games", "resume audio"]
        );

        calls.borrow_mut().clear();
        stop_before_exit::<String>(
            || {
                calls.borrow_mut().push("prepare audio");
                Ok(())
            },
            || {
                calls.borrow_mut().push("running games");
                Ok(())
            },
            || calls.borrow_mut().push("finish audio"),
            || calls.borrow_mut().push("resume audio"),
        )
        .unwrap();
        assert_eq!(
            *calls.borrow(),
            ["prepare audio", "running games", "finish audio"]
        );
    }

    #[test]
    fn failed_audio_preparation_keeps_running_games_active() {
        let calls = RefCell::new(Vec::new());
        let result = stop_before_exit(
            || Err("audio failed".to_owned()),
            || {
                calls.borrow_mut().push("running games");
                Ok(())
            },
            || calls.borrow_mut().push("finish"),
            || calls.borrow_mut().push("resume"),
        );
        assert_eq!(result.unwrap_err(), "audio failed");
        assert!(calls.borrow().is_empty());
    }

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
                    |_| panic!("unexpected failure"),
                    move || exited.send(()).unwrap(),
                )
                .unwrap()
        );
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            shutdown
                .request(
                    || panic!("stop called twice"),
                    |_| panic!("unexpected failure"),
                    || panic!("exit called twice")
                )
                .unwrap()
        );
        assert!(matches!(result.try_recv(), Err(mpsc::TryRecvError::Empty)));
        release.send(()).unwrap();
        result.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!shutdown.request(|| Ok(()), |_| {}, || {}).unwrap());
    }

    #[test]
    fn shutdown_failure_is_reported_after_retry_is_enabled() {
        let mut shutdown = Shutdown::default();
        let (reported, received) = mpsc::channel();
        assert!(
            shutdown
                .request(
                    || Err(ShutdownFailure::Audio("failed".to_owned())),
                    move |_| reported.send(()).unwrap(),
                    || panic!("failed shutdown exited"),
                )
                .unwrap()
        );
        received.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!shutdown.stopping.load(Ordering::Acquire));
        let (exited, done) = mpsc::channel();
        assert!(
            shutdown
                .request(
                    || Ok(()),
                    |_| panic!("unexpected failure"),
                    move || { exited.send(()).unwrap() }
                )
                .unwrap()
        );
        done.recv_timeout(Duration::from_secs(2)).unwrap();
    }
}
