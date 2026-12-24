#[cfg(target_os = "windows")]
mod audio;
mod audio_notices;
#[cfg(target_os = "windows")]
mod box_snapshots;
mod brands;
#[cfg(target_os = "windows")]
mod bulk_update;
#[cfg(target_os = "windows")]
mod erogamescape;
#[cfg(target_os = "windows")]
mod foreground;
#[cfg(target_os = "windows")]
mod game_catalogs;
mod games;
#[cfg(target_os = "windows")]
mod input_activity;
#[cfg(target_os = "windows")]
mod pc;
mod playtime;
#[cfg(target_os = "windows")]
mod playtime_sharing;
#[cfg(target_os = "windows")]
mod relay_admin;
#[cfg(target_os = "windows")]
mod remote_audit;
#[cfg(target_os = "windows")]
mod remote_notification;
#[cfg(target_os = "windows")]
pub mod remote_process;
#[cfg(target_os = "windows")]
mod remote_viewer;
mod running_games;
#[cfg(target_os = "windows")]
mod sandboxie;
#[cfg(target_os = "windows")]
mod screenshots;
mod settings;
mod startup;
mod tray;
#[cfg(target_os = "windows")]
mod vndb;
mod window_state;
mod windows;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "windows")]
use tauri::Manager;

macro_rules! startup_step {
    ($name:literal, $operation:expr) => {{
        #[cfg(debug_assertions)]
        let started = std::time::Instant::now();
        let result = $operation;
        #[cfg(debug_assertions)]
        eprintln!(
            "[startup/native] {}: {:.1} ms",
            $name,
            started.elapsed().as_secs_f64() * 1000.0
        );
        result
    }};
}

#[cfg(debug_assertions)]
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum StartupOutcome {
    Ready,
    SettingsError,
    DatabaseError,
}

#[cfg(debug_assertions)]
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FrontendStartupTimings {
    time_origin_ms: f64,
    module_loaded_ms: f64,
    settings_ms: Option<f64>,
    language_theme_ms: Option<f64>,
    database_check_ms: Option<f64>,
    game_data_ms: Option<f64>,
    running_games_ms: Option<f64>,
    app_committed_ms: Option<f64>,
    outcome: StartupOutcome,
}

#[cfg(debug_assertions)]
#[tauri::command]
fn log_startup_timings(timings: FrontendStartupTimings) {
    eprintln!(
        "[startup/frontend] origin={:.0} ms, module={:.1} ms, settings={:?} ms, language_theme={:?} ms, database_check={:?} ms, game_data={:?} ms, running_games={:?} ms, app_commit={:?} ms, outcome={:?}",
        timings.time_origin_ms,
        timings.module_loaded_ms,
        timings.settings_ms,
        timings.language_theme_ms,
        timings.database_check_ms,
        timings.game_data_ms,
        timings.running_games_ms,
        timings.app_committed_ms,
        timings.outcome,
    );
}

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
        "results": {}
    })
}

#[cfg(not(target_os = "windows"))]
#[tauri::command]
fn resolve_erogamescape_update_start() -> bool {
    true
}

#[cfg(not(target_os = "windows"))]
#[tauri::command]
fn get_remote_status() -> Result<Option<()>, String> {
    Err("unsupported_platform".to_owned())
}

#[cfg(not(target_os = "windows"))]
#[tauri::command]
fn get_remote_startup_status() -> serde_json::Value {
    serde_json::json!({ "starting": false, "error": null })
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
    #[cfg(debug_assertions)]
    let startup_started = std::time::Instant::now();
    #[cfg(debug_assertions)]
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(time) => eprintln!(
            "[startup/native] run started: {} ms since Unix epoch",
            time.as_millis()
        ),
        Err(error) => eprintln!("[startup/native] cannot read wall clock: {error}"),
    }
    let builder = tauri::Builder::default();
    #[cfg(target_os = "windows")]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
        // A game's shortcut starts the game without bringing Primula forward.
        if !games::shortcut::request(app, &args) {
            tray::show_window(app);
        }
    }));
    #[cfg(target_os = "windows")]
    let builder = builder.plugin(
        tauri_plugin_autostart::Builder::new()
            .arg("--autostart")
            .build(),
    );

    #[cfg(target_os = "windows")]
    let builder = builder.plugin(tauri_plugin_notification::init());
    let mut shutdown = Shutdown::default();
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(window_state::plugin())
        .setup(move |app| {
            #[cfg(debug_assertions)]
            eprintln!(
                "[startup/native] setup started: {:.1} ms after run",
                startup_started.elapsed().as_secs_f64() * 1000.0
            );
            startup_step!("settings", settings::setup(app))?;
            #[cfg(target_os = "windows")]
            app.manage(games::shortcut::ShortcutLaunches::default());
            startup_step!("show window", startup::setup(app))?;
            startup_step!("game database", games::setup_database(app));
            #[cfg(target_os = "windows")]
            games::shortcut::request(app.handle(), &std::env::args().collect::<Vec<_>>());
            #[cfg(target_os = "windows")]
            startup_step!("erogamescape", erogamescape::setup(app))?;
            #[cfg(target_os = "windows")]
            startup_step!("vndb", vndb::setup(app))?;
            #[cfg(target_os = "windows")]
            startup_step!("thumbnails", erogamescape::thumbnail::setup(app))?;
            startup_step!("tray", tray::setup(app))?;
            startup_step!("playtime", playtime::setup(app))?;
            startup_step!("audio notices", audio_notices::setup(app));
            #[cfg(target_os = "windows")]
            app.manage(remote_process::RemoteSupervisor::default());
            #[cfg(target_os = "windows")]
            app.manage(remote_notification::ConnectionNotificationText::default());
            #[cfg(target_os = "windows")]
            app.manage(games::detection::DetectionNotificationText::default());
            app.manage(games::RemoteSearchTerms::default());
            #[cfg(target_os = "windows")]
            app.manage(box_snapshots::BoxSnapshots::default());
            #[cfg(target_os = "windows")]
            app.manage(games::box_install::BoxInstall::default());
            #[cfg(target_os = "windows")]
            app.manage(box_snapshots::AutoSave::start(app.handle()));
            #[cfg(target_os = "windows")]
            app.manage(playtime_sharing::PlaytimeSharing::start(app.handle()));
            #[cfg(target_os = "windows")]
            app.manage(games::sandboxie_monitor::SandboxieNotices::new(
                app.handle().clone(),
            ));
            #[cfg(target_os = "windows")]
            startup_step!("foreground monitor", foreground::setup(app));
            #[cfg(target_os = "windows")]
            startup_step!("input activity", input_activity::setup(app));
            #[cfg(target_os = "windows")]
            startup_step!("audio", audio::setup(app))?;
            startup_step!("running games monitor", running_games::setup(app))?;
            #[cfg(target_os = "windows")]
            startup_step!("game detection", games::detection::setup(app))?;
            #[cfg(target_os = "windows")]
            startup_step!("screenshot hotkey", screenshots::setup(app));
            #[cfg(target_os = "windows")]
            startup_step!(
                "remote startup",
                remote_process::start_on_launch(app.handle().clone())
            );
            #[cfg(target_os = "windows")]
            startup_step!(
                "thumbnail worker",
                erogamescape::thumbnail::start(app.handle().clone())
            );
            #[cfg(target_os = "windows")]
            startup_step!("game catalogs", game_catalogs::refresh(app.handle()));
            #[cfg(debug_assertions)]
            eprintln!(
                "[startup/native] setup complete: {:.1} ms after run",
                startup_started.elapsed().as_secs_f64() * 1000.0
            );
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![
            #[cfg(debug_assertions)]
            log_startup_timings,
            settings::get_ui_settings,
            settings::open_settings_folder,
            #[cfg(target_os = "windows")]
            screenshots::take_screenshot,
            #[cfg(target_os = "windows")]
            screenshots::list_screenshots,
            screenshots::list_screenshot_games,
            #[cfg(target_os = "windows")]
            screenshots::get_screenshot_thumbnail,
            #[cfg(target_os = "windows")]
            screenshots::read_screenshot,
            #[cfg(target_os = "windows")]
            screenshots::delete_screenshot,
            #[cfg(target_os = "windows")]
            screenshots::open_screenshot_folder,
            #[cfg(target_os = "windows")]
            screenshots::reveal_screenshot,
            screenshots::set_screenshot_wallpaper,
            #[cfg(target_os = "windows")]
            screenshots::get_screenshot_settings,
            #[cfg(target_os = "windows")]
            screenshots::set_screenshot_settings,
            #[cfg(target_os = "windows")]
            screenshots::notify_screenshot_failed,
            window_state::reset_window,
            settings::set_ui_setting,
            settings::get_background_mute_settings,
            settings::set_background_mute_settings,
            settings::get_remote_audio_settings,
            settings::set_remote_audio_settings,
            audio::list_output_devices,
            games::get_running_games_audio,
            games::set_running_game_volume,
            games::reset_running_game_output,
            settings::get_remote_port,
            settings::get_remote_settings,
            settings::set_remote_connection_notifications,
            settings::set_remote_hub_only,
            settings::set_remote_idle_stop_minutes,
            settings::set_remote_port,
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
            games::pick_game_file,
            games::pick_files,
            games::inspect_game_file,
            games::register_game_file,
            #[cfg(target_os = "windows")]
            games::get_game_sandboxie_settings,
            #[cfg(target_os = "windows")]
            games::set_game_sandboxie_settings,
            #[cfg(target_os = "windows")]
            games::show_game_in_sandboxie,
            #[cfg(target_os = "windows")]
            games::box_install::suggest_box_names,
            #[cfg(target_os = "windows")]
            games::box_install::start_box_install,
            #[cfg(target_os = "windows")]
            games::box_install::run_file_in_game_box,
            #[cfg(target_os = "windows")]
            games::box_install::is_box_install_running,
            #[cfg(target_os = "windows")]
            games::box_install::list_installed_executables,
            #[cfg(target_os = "windows")]
            games::box_install::register_installed_game,
            #[cfg(target_os = "windows")]
            games::box_install::stop_box_install,
            #[cfg(target_os = "windows")]
            games::box_install::make_box_for_copy,
            #[cfg(target_os = "windows")]
            games::box_install::copy_into_box,
            #[cfg(target_os = "windows")]
            games::box_install::cancel_box_copy,
            #[cfg(target_os = "windows")]
            games::box_install::try_installed_executable,
            #[cfg(target_os = "windows")]
            games::box_install::open_explorer_in_box,
            #[cfg(target_os = "windows")]
            games::box_install::list_game_executables,
            #[cfg(target_os = "windows")]
            games::box_install::change_game_executable,
            #[cfg(target_os = "windows")]
            games::box_replace::find_files_to_replace,
            #[cfg(target_os = "windows")]
            games::box_replace::replace_box_files,
            #[cfg(target_os = "windows")]
            box_snapshots::create_box_snapshot,
            #[cfg(target_os = "windows")]
            box_snapshots::restore_box_snapshot,
            #[cfg(target_os = "windows")]
            box_snapshots::delete_box_snapshot,
            #[cfg(target_os = "windows")]
            box_snapshots::archive_box,
            #[cfg(target_os = "windows")]
            box_snapshots::list_archived_snapshots,
            #[cfg(target_os = "windows")]
            box_snapshots::list_box_archive,
            #[cfg(target_os = "windows")]
            box_snapshots::list_box_versions,
            #[cfg(target_os = "windows")]
            box_snapshots::notify_box_operation,
            #[cfg(target_os = "windows")]
            box_snapshots::move_snapshot_folder,
            #[cfg(target_os = "windows")]
            box_snapshots::sync::check_box_sync,
            #[cfg(target_os = "windows")]
            box_snapshots::sync::sync_box,
            #[cfg(target_os = "windows")]
            box_snapshots::auto_save::first_version_question,
            #[cfg(target_os = "windows")]
            box_snapshots::auto_save::plan_first_version,
            #[cfg(target_os = "windows")]
            box_snapshots::has_own_sandboxie_box,
            #[cfg(target_os = "windows")]
            box_snapshots::rename_box_snapshot,
            #[cfg(target_os = "windows")]
            box_snapshots::set_box_snapshot_locked,
            #[cfg(target_os = "windows")]
            box_snapshots::rename::rename_box,
            #[cfg(target_os = "windows")]
            box_snapshots::list_sandboxie_boxes,
            #[cfg(target_os = "windows")]
            box_snapshots::retrieve_archived_snapshot,
            #[cfg(target_os = "windows")]
            games::sandboxie_monitor::get_sandboxie_notices,
            #[cfg(target_os = "windows")]
            games::sandboxie_monitor::dismiss_sandboxie_notice,
            #[cfg(target_os = "windows")]
            games::sandboxie_monitor::accept_sandboxie_notice,
            #[cfg(target_os = "windows")]
            games::detection::list_provisional_games,
            #[cfg(target_os = "windows")]
            games::detection::confirm_provisional_game,
            #[cfg(target_os = "windows")]
            games::detection::dismiss_provisional_game,
            #[cfg(target_os = "windows")]
            games::detection::list_detection_exclusions,
            #[cfg(target_os = "windows")]
            games::detection::remove_detection_exclusion,
            #[cfg(target_os = "windows")]
            games::detection::set_detection_notification_text,
            games::list_games,
            games::get_game_data_snapshot,
            games::get_game,
            games::launch_game,
            #[cfg(target_os = "windows")]
            games::shortcut::create_game_shortcut,
            #[cfg(target_os = "windows")]
            games::shortcut::create_peer_game_shortcut,
            #[cfg(target_os = "windows")]
            games::shortcut::take_shortcut_launches,
            #[cfg(target_os = "windows")]
            games::shortcut::show_main_window,
            games::is_sandboxie_reminder_open,
            games::show_running_game,
            games::exit_running_game,
            games::get_game_total_playtime,
            games::list_playtime_games,
            games::list_game_background_mute_overrides,
            games::get_playtime_history,
            games::get_playtime_days,
            games::get_playtime_totals,
            games::get_idle_periods,
            games::set_idle_period_kept,
            games::acknowledge_idle_periods,
            games::set_game_playtime_mode,
            games::set_game_background_mute_enabled_override,
            games::set_game_background_mute_delay_override,
            games::registered_window_paths,
            games::delete_game,
            games::set_remote_search_terms,
            #[cfg(target_os = "windows")]
            erogamescape::search_erogamescape,
            #[cfg(target_os = "windows")]
            erogamescape::get_erogamescape_link,
            #[cfg(target_os = "windows")]
            erogamescape::link_erogamescape,
            #[cfg(target_os = "windows")]
            erogamescape::unlink_erogamescape,
            #[cfg(target_os = "windows")]
            vndb::search_vndb,
            #[cfg(target_os = "windows")]
            vndb::get_vndb_link,
            #[cfg(target_os = "windows")]
            vndb::link_vndb,
            #[cfg(target_os = "windows")]
            vndb::unlink_vndb,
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
            #[cfg(target_os = "windows")]
            remote_process::start_remote,
            #[cfg(target_os = "windows")]
            remote_viewer::open_remote_game,
            #[cfg(target_os = "windows")]
            remote_viewer::get_peer_games,
            #[cfg(target_os = "windows")]
            remote_viewer::get_peer_thumbnail,
            #[cfg(target_os = "windows")]
            remote_viewer::get_peer_game_details,
            #[cfg(target_os = "windows")]
            remote_process::set_remote_origin,
            #[cfg(target_os = "windows")]
            remote_process::get_remote_startup_status,
            #[cfg(not(target_os = "windows"))]
            get_remote_startup_status,
            #[cfg(target_os = "windows")]
            remote_process::get_remote_status,
            #[cfg(not(target_os = "windows"))]
            get_remote_status,
            #[cfg(target_os = "windows")]
            remote_process::stop_remote,
            #[cfg(target_os = "windows")]
            remote_process::start_remote_stream,
            #[cfg(target_os = "windows")]
            remote_process::stop_remote_stream,
            #[cfg(target_os = "windows")]
            remote_process::begin_remote_pairing,
            #[cfg(target_os = "windows")]
            remote_process::list_remote_devices,
            #[cfg(target_os = "windows")]
            remote_process::revoke_remote_device,
            remote_process::add_remote_peer,
            remote_process::list_remote_peers,
            remote_process::remove_remote_peer,
            #[cfg(target_os = "windows")]
            remote_process::set_remote_device_unlock,
            #[cfg(target_os = "windows")]
            remote_process::set_remote_device_background_lock,
            #[cfg(target_os = "windows")]
            remote_process::accept_remote_passkey,
            #[cfg(target_os = "windows")]
            remote_process::list_remote_passkeys,
            #[cfg(target_os = "windows")]
            remote_process::delete_remote_passkey,
            #[cfg(target_os = "windows")]
            remote_notification::set_remote_notification_text,
            #[cfg(target_os = "windows")]
            remote_audit::list_remote_events,
            #[cfg(target_os = "windows")]
            relay_admin::get_managed_relay,
            #[cfg(target_os = "windows")]
            relay_admin::get_managed_relay_version,
            #[cfg(target_os = "windows")]
            relay_admin::pair_managed_relay,
            #[cfg(target_os = "windows")]
            relay_admin::forget_managed_relay,
            #[cfg(target_os = "windows")]
            remote_audit::get_remote_last_connected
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
                        if let Err(error) =
                            exit_app.state::<remote_process::RemoteSupervisor>().stop()
                        {
                            eprintln!("Failed to stop remote process: {error}");
                        }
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

    #[cfg(debug_assertions)]
    #[test]
    fn frontend_startup_timings_accept_expected_reports() {
        let report = serde_json::json!({
            "timeOriginMs": 1.0,
            "moduleLoadedMs": 2.0,
            "settingsMs": 3.0,
            "appCommittedMs": 4.0,
            "outcome": "ready"
        });
        let timings: FrontendStartupTimings = serde_json::from_value(report.clone()).unwrap();
        assert_eq!(timings.settings_ms, Some(3.0));
        assert_eq!(timings.database_check_ms, None);
        for outcome in ["settings_error", "database_error"] {
            let mut failed = report.clone();
            failed["outcome"] = outcome.into();
            assert!(serde_json::from_value::<FrontendStartupTimings>(failed).is_ok());
        }
        let mut unexpected = report;
        unexpected["gameName"] = "not logged".into();
        assert!(serde_json::from_value::<FrontendStartupTimings>(unexpected).is_err());
    }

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
