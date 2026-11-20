mod games;
mod tray;
mod windows;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "windows")]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        tray::show_window(app);
    }));

    builder
        .plugin(tauri_plugin_opener::init())
        .setup(tray::setup)
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![
            tray::get_tray_enabled,
            tray::set_tray_enabled,
            tray::set_tray_menu_text,
            windows::list_windows,
            windows::window_executable_icon,
            games::register_game,
            games::list_games,
            games::list_running_games,
            games::registered_window_paths,
            games::delete_game
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
