//! Desktop shortcuts that start a game through Primula, so that the game is started the way the
//! launch button starts it: in its Sandboxie box, with its box brought up to date, and so on.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::Engine;
use tauri::{Emitter, Manager};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows_core::{HSTRING, Interface};

use super::game_file::ComApartment;
use super::storage;

/// The command-line option a shortcut starts Primula with, followed by the game's ID.
const LAUNCH_OPTION: &str = "--launch-game";
/// Told to the window when a shortcut has asked for a game; the IDs are taken with
/// `take_shortcut_launches`, so that none is lost before the window listens.
const LAUNCH_REQUESTED_EVENT: &str = "shortcut-launch-requested";

/// The games shortcuts have asked for that the window has not yet started.
#[derive(Default)]
pub(crate) struct ShortcutLaunches(Mutex<Vec<String>>);

/// The game a shortcut asks for in the command line Primula was started with.
pub(crate) fn requested_game(args: &[String]) -> Option<&str> {
    let position = args.iter().position(|arg| arg == LAUNCH_OPTION)?;
    args.get(position + 1)
        .map(String::as_str)
        .filter(|id| !id.is_empty())
}

/// Queues the game the command line asks for. Returns whether it asked for one.
pub(crate) fn request(app: &tauri::AppHandle, args: &[String]) -> bool {
    let Some(game_id) = requested_game(args) else {
        return false;
    };
    match app.state::<ShortcutLaunches>().0.lock() {
        Ok(mut pending) => pending.push(game_id.to_owned()),
        Err(error) => {
            eprintln!("Failed to queue the game a shortcut asked for: {error}");
            return true;
        }
    }
    if let Err(error) = app.emit(LAUNCH_REQUESTED_EVENT, ()) {
        eprintln!("Failed to tell the window about a shortcut launch: {error}");
    }
    true
}

#[tauri::command]
pub(crate) fn take_shortcut_launches(
    launches: tauri::State<'_, ShortcutLaunches>,
) -> Result<Vec<String>, String> {
    let mut pending = launches.0.lock().map_err(|error| {
        eprintln!("Failed to take the games shortcuts asked for: {error}");
        "shortcut_error".to_owned()
    })?;
    Ok(std::mem::take(&mut *pending))
}

/// Shows the window, for a shortcut launch that needs the player to answer or read something.
#[tauri::command]
pub(crate) fn show_main_window(app: tauri::AppHandle) {
    crate::tray::show_window(&app);
}

/// Creates a shortcut on the desktop that starts the game through Primula. Returns its path.
#[tauri::command]
pub(crate) async fn create_game_shortcut(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let game = storage::list(&app)
            .map_err(|error| {
                eprintln!("Failed to retrieve game for its shortcut: {error}");
                "shortcut_error".to_owned()
            })?
            .into_iter()
            .find(|game| game.game_id == game_id)
            .ok_or_else(|| "not_found".to_owned())?;
        // The game's own icon, so the shortcut looks like the game's.
        save(
            &file_stem(game.title.as_deref(), None),
            &game_id,
            Some(Path::new(&game.executable_path)),
        )
    })
    .await
    .map_err(|error| {
        eprintln!("Shortcut task failed: {error}");
        "shortcut_error".to_owned()
    })?
}

/// Creates a shortcut on the desktop that opens a game on another PC in the remote's window, with
/// the icon of the game's executable there when that PC gives it. Returns its path.
#[tauri::command]
pub(crate) async fn create_peer_game_shortcut(
    app: tauri::AppHandle,
    pc_id: String,
    game_id: String,
    title: Option<String>,
    pc_name: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let icon = peer_icon(&app, &pc_id, &game_id)
            .inspect_err(|error| {
                eprintln!("Failed to get the icon of a game on another PC: {error}")
            })
            .ok()
            .flatten();
        save(
            &file_stem(title.as_deref(), Some(&pc_name)),
            &format!("peer:{pc_id}:{game_id}"),
            icon.as_deref(),
        )
    })
    .await
    .map_err(|error| {
        eprintln!("Shortcut task failed: {error}");
        "shortcut_error".to_owned()
    })?
}

/// The icon of the game's executable as an .ico file in Base64, for another PC's shortcut to the
/// game; none when the executable or its icon cannot be read.
pub(crate) fn remote_game_icon(
    app: &tauri::AppHandle,
    game_id: &str,
) -> Result<Option<String>, String> {
    let game = storage::list(app)
        .map_err(|error| {
            eprintln!("Failed to retrieve game for its icon: {error}");
            "database_error".to_owned()
        })?
        .into_iter()
        .find(|game| game.game_id == game_id)
        .ok_or_else(|| "not_found".to_owned())?;
    match crate::windows::icons::executable_icon_at_size(&game.executable_path, 256) {
        Ok(icon) => Ok(Some(base64::engine::general_purpose::STANDARD.encode(icon))),
        Err(error) => {
            eprintln!("Failed to read the icon of a game for another PC: {error}");
            Ok(None)
        }
    }
}

/// Saves the icon another PC gives for its game in Primula's folder, where the shortcut finds
/// it. None when that PC has no icon for it.
fn peer_icon(
    app: &tauri::AppHandle,
    pc_id: &str,
    game_id: &str,
) -> Result<Option<PathBuf>, String> {
    let reply: serde_json::Value = crate::remote_process::Remote::new(app, false).request(
        serde_json::json!({ "action": "peer_game_icon", "peer_id": pc_id, "game_id": game_id }),
    )?;
    let Some(encoded) = reply["icon"].as_str() else {
        return Ok(None);
    };
    let icon = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| error.to_string())?;
    if !icon.starts_with(&[0, 0, 1, 0]) {
        return Err("not an icon".to_owned());
    }
    let folder = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("shortcut-icons");
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let path = folder.join(format!("{}.ico", icon_file_stem(pc_id, game_id)));
    std::fs::write(&path, icon).map_err(|error| error.to_string())?;
    Ok(Some(path))
}

/// The icon's file name, made only of characters a file name can have whatever the IDs hold.
fn icon_file_stem(pc_id: &str, game_id: &str) -> String {
    format!("{pc_id}-{game_id}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Writes a shortcut on the desktop that starts Primula for the game, with the icon of `icon`, or
/// Primula's own when there is none. Returns its path.
fn save(stem: &str, launch_id: &str, icon: Option<&Path>) -> Result<String, String> {
    let primula = std::env::current_exe().map_err(|error| {
        eprintln!("Failed to locate Primula for a shortcut: {error}");
        "shortcut_error".to_owned()
    })?;
    let _com = ComApartment::new()?;
    let desktop = desktop_folder().map_err(|error| {
        eprintln!("Failed to locate the desktop: {error}");
        "shortcut_error".to_owned()
    })?;
    let path = unused_path(&desktop, stem, |path| path.exists());
    write(&path, &primula, launch_id, icon.unwrap_or(&primula)).map_err(|error| {
        eprintln!("Failed to write a game shortcut: {error}");
        "shortcut_error".to_owned()
    })?;
    Ok(path.to_string_lossy().into_owned())
}

fn desktop_folder() -> windows_core::Result<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
        let folder = path.to_string();
        CoTaskMemFree(Some(path.0 as _));
        Ok(PathBuf::from(
            folder.map_err(|_| windows_core::Error::empty())?,
        ))
    }
}

fn write(path: &Path, primula: &Path, launch_id: &str, icon: &Path) -> windows_core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(primula.as_os_str()))?;
        link.SetArguments(&HSTRING::from(format!("{LAUNCH_OPTION} {launch_id}")))?;
        if let Some(folder) = primula.parent() {
            link.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
        }
        link.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(path.as_os_str()), true)
    }
}

/// Text in a file name, without the characters one cannot have.
fn file_name_text(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    // Windows drops trailing dots and spaces from file names.
    text.trim().trim_end_matches('.').trim().to_owned()
}

/// The shortcut's name: the title, marked as Primula's so it is told apart from the game's own
/// shortcut, and with the PC the game is on when it is on another.
fn file_stem(title: Option<&str>, pc_name: Option<&str>) -> String {
    let title = file_name_text(title.unwrap_or_default());
    let title = if title.is_empty() { "Game" } else { &title };
    match pc_name.map(file_name_text).filter(|pc| !pc.is_empty()) {
        Some(pc) => format!("{title} ({pc} - Primula)"),
        None => format!("{title} (Primula)"),
    }
}

/// A path in `folder` no file has, so a shortcut the game's installer put there is kept.
fn unused_path(folder: &Path, stem: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let path = folder.join(format!("{stem}.lnk"));
    if !exists(&path) {
        return path;
    }
    (2..)
        .map(|number| folder.join(format!("{stem} ({number}).lnk")))
        .find(|path| !exists(path))
        .expect("an unused number")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn finds_the_game_a_shortcut_asks_for() {
        assert_eq!(
            requested_game(&args(&["primula.exe", "--launch-game", "game-1"])),
            Some("game-1")
        );
        assert_eq!(requested_game(&args(&["primula.exe"])), None);
        assert_eq!(requested_game(&args(&["primula.exe", "--autostart"])), None);
        assert_eq!(
            requested_game(&args(&["primula.exe", "--launch-game"])),
            None
        );
        assert_eq!(
            requested_game(&args(&["primula.exe", "--launch-game", ""])),
            None
        );
    }

    #[test]
    fn names_the_shortcut_after_the_title() {
        assert_eq!(file_stem(Some("タイトル"), None), "タイトル (Primula)");
        assert_eq!(file_stem(Some("A: B / C?"), None), "A  B   C (Primula)");
        assert_eq!(file_stem(Some("Title..."), None), "Title (Primula)");
        assert_eq!(file_stem(Some(" ?* "), None), "Game (Primula)");
        assert_eq!(file_stem(None, None), "Game (Primula)");
    }

    #[test]
    fn names_a_shortcut_to_another_pc_after_the_pc() {
        assert_eq!(
            file_stem(Some("タイトル"), Some("pc-b")),
            "タイトル (pc-b - Primula)"
        );
        assert_eq!(
            file_stem(Some("Title"), Some("PC/B")),
            "Title (PC B - Primula)"
        );
        assert_eq!(file_stem(Some("Title"), Some(" : ")), "Title (Primula)");
    }

    #[test]
    fn names_the_icon_with_file_name_characters_only() {
        assert_eq!(icon_file_stem("pc-b", "game-1"), "pc-b-game-1");
        assert_eq!(icon_file_stem("a/b", "c:d"), "a_b-c_d");
    }

    #[test]
    fn keeps_existing_shortcuts() {
        let folder = Path::new(r"C:\Desktop");
        let taken = [folder.join("Title.lnk"), folder.join("Title (2).lnk")];
        assert_eq!(
            unused_path(folder, "Title", |path| taken.iter().any(|t| t == path)),
            folder.join("Title (3).lnk")
        );
        assert_eq!(
            unused_path(folder, "Other", |path| taken.iter().any(|t| t == path)),
            folder.join("Other.lnk")
        );
    }
}
