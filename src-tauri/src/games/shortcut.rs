//! Desktop shortcuts that start a game through Primula, so that the game is started the way the
//! launch button starts it: in its Sandboxie box, with its box brought up to date, and so on.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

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
    tauri::async_runtime::spawn_blocking(move || create(&app, &game_id))
        .await
        .map_err(|error| {
            eprintln!("Shortcut task failed: {error}");
            "shortcut_error".to_owned()
        })?
}

fn create(app: &tauri::AppHandle, game_id: &str) -> Result<String, String> {
    let game = storage::list(app)
        .map_err(|error| {
            eprintln!("Failed to retrieve game for its shortcut: {error}");
            "shortcut_error".to_owned()
        })?
        .into_iter()
        .find(|game| game.game_id == game_id)
        .ok_or_else(|| "not_found".to_owned())?;
    let primula = std::env::current_exe().map_err(|error| {
        eprintln!("Failed to locate Primula for a shortcut: {error}");
        "shortcut_error".to_owned()
    })?;
    let _com = ComApartment::new()?;
    let desktop = desktop_folder().map_err(|error| {
        eprintln!("Failed to locate the desktop: {error}");
        "shortcut_error".to_owned()
    })?;
    let path = unused_path(&desktop, &file_stem(game.title.as_deref()), |path| {
        path.exists()
    });
    write(&path, &primula, game_id, &game.executable_path).map_err(|error| {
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

fn write(
    path: &Path,
    primula: &Path,
    game_id: &str,
    executable_path: &str,
) -> windows_core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(primula.as_os_str()))?;
        link.SetArguments(&HSTRING::from(format!("{LAUNCH_OPTION} {game_id}")))?;
        if let Some(folder) = primula.parent() {
            link.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
        }
        // The game's own icon, so the shortcut looks like the game's.
        link.SetIconLocation(&HSTRING::from(executable_path), 0)?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(path.as_os_str()), true)
    }
}

/// The shortcut's name: the title, without the characters a file name cannot have, marked as
/// Primula's so it is told apart from the game's own shortcut.
fn file_stem(title: Option<&str>) -> String {
    let stem: String = title
        .unwrap_or_default()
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
    let stem = stem.trim().trim_end_matches('.').trim();
    let stem = if stem.is_empty() { "Game" } else { stem };
    format!("{stem} (Primula)")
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
        assert_eq!(file_stem(Some("タイトル")), "タイトル (Primula)");
        assert_eq!(file_stem(Some("A: B / C?")), "A  B   C (Primula)");
        assert_eq!(file_stem(Some("Title...")), "Title (Primula)");
        assert_eq!(file_stem(Some(" ?* ")), "Game (Primula)");
        assert_eq!(file_stem(None), "Game (Primula)");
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
