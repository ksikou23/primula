//! Screenshots of games' windows. Each game's are saved in a folder of their own, named after the
//! game when the first is taken, and the gallery shows the images in that folder as they are.

mod capture;
mod hotkey;

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use image::ImageEncoder;
use serde::Serialize;
use tauri::{Emitter, Manager, State};
use tauri_plugin_notification::NotificationExt;

pub(crate) use hotkey::{request_update as update_hotkey, setup};

use crate::settings::{ScreenshotSettings, SettingsState};

const IMAGE_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];
const THUMBNAIL_SIZE: u32 = 480;
const FOLDER_NAME_LENGTH: usize = 80;
const REMOTE_THUMBNAIL_SIZE: u32 = 320;
const REMOTE_PREVIEW_SIZE: u32 = 1920;
/// What one reply to the remote carries at most, leaving room for base64 within the service's limit.
const REMOTE_CHUNK_BYTES: usize = 512 * 1024;

/// One screenshot at a time, as a held hotkey or repeated clicks would otherwise pile them up.
static TAKING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScreenshotsChanged<'a> {
    game_id: &'a str,
}

/// Takes a screenshot of the game's window in front of its others and returns where it was saved.
pub(crate) fn take(app: &tauri::AppHandle, game_id: &str) -> Result<String, String> {
    if TAKING.swap(true, Ordering::AcqRel) {
        return Err("screenshot_busy".to_owned());
    }
    let result = take_once(app, game_id);
    TAKING.store(false, Ordering::Release);
    let path = result?;
    if let Err(error) = app.emit("screenshots-changed", ScreenshotsChanged { game_id }) {
        eprintln!("Failed to notify screenshot changes: {error}");
    }
    Ok(path)
}

fn take_once(app: &tauri::AppHandle, game_id: &str) -> Result<String, String> {
    let game = crate::games::registered_game(app, game_id)?;
    let window =
        crate::games::main_game_window(app, &game)?.ok_or_else(|| "window_not_found".to_owned())?;
    let image = capture::capture_window(window).map_err(|error| match error {
        capture::CaptureError::Minimized => "window_minimized".to_owned(),
        capture::CaptureError::Failed(error) => {
            eprintln!("Failed to capture a game window: {error}");
            "capture_failed".to_owned()
        }
    })?;
    let folder = match crate::games::screenshot_folder(app, game_id)? {
        Some(folder) => folder,
        None => {
            let name = folder_name(game.title.as_deref().unwrap_or_else(|| {
                Path::new(&game.executable_path)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or_default()
            }));
            let root = root_folder(app)?;
            crate::games::assign_screenshot_folder(app, game_id, folder_candidates(&root, &name))?
        }
    };
    let save_error = |error: &dyn std::fmt::Display| {
        eprintln!("Failed to save a screenshot: {error}");
        "save_failed".to_owned()
    };
    std::fs::create_dir_all(&folder).map_err(|error| save_error(&error))?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let (path, file) =
        create_unique_file(Path::new(&folder), &stamp).map_err(|error| save_error(&error))?;
    let written = (|| {
        let mut writer = BufWriter::new(file);
        image::codecs::png::PngEncoder::new(&mut writer)
            .write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(io::Error::other)?;
        writer.flush()
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_file(&path);
        return Err(save_error(&error));
    }
    Ok(path.to_string_lossy().into_owned())
}

fn root_folder(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    if let Some(folder) = app.state::<SettingsState>().get()?.screenshots.folder {
        return Ok(PathBuf::from(folder));
    }
    app.path()
        .picture_dir()
        .map(|pictures| pictures.join("Primula"))
        .map_err(|error| {
            eprintln!("Failed to find the Pictures folder: {error}");
            "save_failed".to_owned()
        })
}

/// A folder name for the title: characters Windows does not allow are replaced by their
/// full-width forms, which look the same in Japanese titles.
fn folder_name(title: &str) -> String {
    let replaced: String = title
        .chars()
        .map(|c| match c {
            '<' => '＜',
            '>' => '＞',
            ':' => '：',
            '"' => '＂',
            '/' => '／',
            '\\' => '＼',
            '|' => '｜',
            '?' => '？',
            '*' => '＊',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let shortened: String = replaced.trim().chars().take(FOLDER_NAME_LENGTH).collect();
    let name = shortened.trim_end_matches(['.', ' ']).trim_start();
    if name.is_empty() {
        return "Game".to_owned();
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let reserved = ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
        || (stem.len() == 4
            && (stem[..3].eq_ignore_ascii_case("COM") || stem[..3].eq_ignore_ascii_case("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    if reserved {
        format!("{name}_")
    } else {
        name.to_owned()
    }
}

fn folder_candidates(root: &Path, name: &str) -> impl Iterator<Item = String> {
    let root = root.to_path_buf();
    let name = name.to_owned();
    (1..).map(move |number| {
        let name = if number == 1 {
            name.clone()
        } else {
            format!("{name} ({number})")
        };
        root.join(name).to_string_lossy().into_owned()
    })
}

/// Creates `<stamp>.png`, or `<stamp>-2.png` and so on when screenshots were taken in the same
/// second.
fn create_unique_file(folder: &Path, stamp: &str) -> io::Result<(PathBuf, File)> {
    for number in 1..1000 {
        let name = if number == 1 {
            format!("{stamp}.png")
        } else {
            format!("{stamp}-{number}.png")
        };
        let path = folder.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("Too many screenshots in one second"))
}

fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            IMAGE_EXTENSIONS
                .iter()
                .any(|image| extension.eq_ignore_ascii_case(image))
        })
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Screenshot {
    path: String,
    /// Milliseconds since the Unix epoch.
    modified_at: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScreenshotList {
    folder: Option<String>,
    /// The newest first.
    screenshots: Vec<Screenshot>,
}

fn list(folder: &Path) -> io::Result<Vec<Screenshot>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut screenshots = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let metadata = entry.metadata()?;
        if !metadata.is_file() || !is_image(&path) {
            continue;
        }
        let modified_at = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |time| time.as_millis() as u64);
        screenshots.push(Screenshot {
            path: path.to_string_lossy().into_owned(),
            modified_at,
        });
    }
    screenshots.sort_by(|left, right| {
        right
            .modified_at
            .cmp(&left.modified_at)
            .then_with(|| right.path.cmp(&left.path))
    });
    Ok(screenshots)
}

/// How many screenshots the folder has, or none when it cannot be read.
pub(crate) fn count(folder: &Path) -> u32 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_file()) && is_image(&entry.path())
        })
        .count() as u32
}

/// The path of one of the game's screenshots, refusing any other file.
fn screenshot_path(app: &tauri::AppHandle, game_id: &str, path: &str) -> Result<PathBuf, String> {
    let folder =
        crate::games::screenshot_folder(app, game_id)?.ok_or_else(|| "not_found".to_owned())?;
    let path = PathBuf::from(path);
    let in_folder = path
        .parent()
        .and_then(|parent| parent.to_str())
        .is_some_and(|parent| crate::games::same_executable(parent, &folder).unwrap_or(false));
    if !in_folder || !is_image(&path) {
        return Err("not_found".to_owned());
    }
    Ok(path)
}

/// Whether `name` names a file by itself, not a path that leads out of the folder.
fn is_file_name(name: &str) -> bool {
    Path::new(name).file_name().and_then(|file| file.to_str()) == Some(name)
}

/// One of the game's screenshots by its file name, which is all the remote knows of it.
fn remote_path(app: &tauri::AppHandle, game_id: &str, name: &str) -> Result<PathBuf, String> {
    if !is_file_name(name) {
        return Err("not_found".to_owned());
    }
    let folder =
        crate::games::screenshot_folder(app, game_id)?.ok_or_else(|| "not_found".to_owned())?;
    let path = screenshot_path(
        app,
        game_id,
        &Path::new(&folder).join(name).to_string_lossy(),
    )?;
    if !path.is_file() {
        return Err("not_found".to_owned());
    }
    Ok(path)
}

/// The game's screenshots for the remote, by file name and newest first.
pub(crate) fn remote_list(
    app: &tauri::AppHandle,
    game_id: &str,
) -> Result<serde_json::Value, String> {
    let Some(folder) = crate::games::screenshot_folder(app, game_id)? else {
        return Ok(serde_json::json!({ "screenshots": [] }));
    };
    let screenshots = list(Path::new(&folder)).map_err(|error| {
        eprintln!("Failed to list screenshots: {error}");
        "list_failed".to_owned()
    })?;
    let screenshots: Vec<_> = screenshots
        .iter()
        .filter_map(|screenshot| {
            let name = Path::new(&screenshot.path).file_name()?.to_str()?;
            Some(serde_json::json!({ "name": name, "modifiedAt": screenshot.modified_at }))
        })
        .collect();
    Ok(serde_json::json!({ "screenshots": screenshots }))
}

/// A JPEG of a screenshot for the remote: a small one for its list, or one to view it with.
/// Either fits in one reply, so the quality is lowered for images that would not.
pub(crate) fn remote_image(
    app: &tauri::AppHandle,
    game_id: &str,
    name: &str,
    preview: bool,
) -> Result<serde_json::Value, String> {
    use base64::Engine;
    let path = remote_path(app, game_id, name)?;
    let image = image::open(&path).map_err(|error| {
        eprintln!("Failed to read a screenshot: {error}");
        "read_failed".to_owned()
    })?;
    let size = if preview {
        REMOTE_PREVIEW_SIZE
    } else {
        REMOTE_THUMBNAIL_SIZE
    };
    let image = if image.width().max(image.height()) > size {
        image.thumbnail(size, size)
    } else {
        image
    }
    .into_rgb8();
    for quality in [85, 70, 55, 40] {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality)
            .encode_image(&image)
            .map_err(|error| {
                eprintln!("Failed to make a screenshot for the remote: {error}");
                "read_failed".to_owned()
            })?;
        if bytes.len() <= REMOTE_CHUNK_BYTES {
            let data = base64::engine::general_purpose::STANDARD.encode(bytes);
            return Ok(serde_json::json!({ "image": format!("data:image/jpeg;base64,{data}") }));
        }
    }
    Err("read_failed".to_owned())
}

/// A part of a screenshot's file as it was saved, as the whole is too large for one reply.
pub(crate) fn remote_file_part(
    app: &tauri::AppHandle,
    game_id: &str,
    name: &str,
    offset: u64,
) -> Result<serde_json::Value, String> {
    use base64::Engine;
    let path = remote_path(app, game_id, name)?;
    let (data, size) = read_part(&path, offset).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidInput {
            return "invalid_offset".to_owned();
        }
        eprintln!("Failed to read a screenshot: {error}");
        "read_failed".to_owned()
    })?;
    Ok(serde_json::json!({
        "data": base64::engine::general_purpose::STANDARD.encode(data),
        "size": size,
    }))
}

/// The bytes of the file from `offset`, at most one reply's worth, and the file's size.
fn read_part(path: &Path, offset: u64) -> io::Result<(Vec<u8>, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if offset > size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The offset is past the end of the file",
        ));
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut data = Vec::new();
    file.take(REMOTE_CHUNK_BYTES as u64)
        .read_to_end(&mut data)?;
    Ok((data, size))
}

async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| {
            eprintln!("Screenshot task failed: {error}");
            "screenshot_error".to_owned()
        })?
}

#[tauri::command]
pub(crate) async fn take_screenshot(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<String, String> {
    blocking(move || take(&app, &game_id)).await
}

#[tauri::command]
pub(crate) async fn list_screenshots(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<ScreenshotList, String> {
    blocking(move || {
        let Some(folder) = crate::games::screenshot_folder(&app, &game_id)? else {
            return Ok(ScreenshotList {
                folder: None,
                screenshots: Vec::new(),
            });
        };
        let screenshots = list(Path::new(&folder)).map_err(|error| {
            eprintln!("Failed to list screenshots: {error}");
            "list_failed".to_owned()
        })?;
        Ok(ScreenshotList {
            folder: Some(folder),
            screenshots,
        })
    })
    .await
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScreenshotGame {
    game_id: String,
    count: u32,
    /// The newest, which stands for the game in the list.
    latest: Screenshot,
}

/// The games whose folders hold screenshots, the most recently taken first. A folder that cannot
/// be read is left out.
fn games_with_screenshots(
    folders: std::collections::HashMap<String, String>,
) -> Vec<ScreenshotGame> {
    let mut games: Vec<ScreenshotGame> = folders
        .into_iter()
        .filter_map(|(game_id, folder)| {
            let screenshots = list(Path::new(&folder))
                .inspect_err(|error| eprintln!("Failed to list screenshots: {error}"))
                .ok()?;
            let count = screenshots.len() as u32;
            Some(ScreenshotGame {
                game_id,
                count,
                latest: screenshots.into_iter().next()?,
            })
        })
        .collect();
    games.sort_by(|left, right| {
        right
            .latest
            .modified_at
            .cmp(&left.latest.modified_at)
            .then_with(|| left.game_id.cmp(&right.game_id))
    });
    games
}

#[tauri::command]
pub(crate) async fn list_screenshot_games(
    app: tauri::AppHandle,
) -> Result<Vec<ScreenshotGame>, String> {
    blocking(move || {
        Ok(games_with_screenshots(crate::games::screenshot_folders(
            &app,
        )?))
    })
    .await
}

/// A small JPEG of a screenshot for the gallery.
#[tauri::command]
pub(crate) async fn get_screenshot_thumbnail(
    app: tauri::AppHandle,
    game_id: String,
    path: String,
) -> Result<tauri::ipc::Response, String> {
    blocking(move || {
        let path = screenshot_path(&app, &game_id, &path)?;
        let thumbnail = image::open(&path)
            .map_err(|error| {
                eprintln!("Failed to read a screenshot: {error}");
                "read_failed".to_owned()
            })?
            .thumbnail(THUMBNAIL_SIZE, THUMBNAIL_SIZE)
            .into_rgb8();
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85)
            .encode_image(&thumbnail)
            .map_err(|error| {
                eprintln!("Failed to make a screenshot thumbnail: {error}");
                "read_failed".to_owned()
            })?;
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
}

#[tauri::command]
pub(crate) async fn read_screenshot(
    app: tauri::AppHandle,
    game_id: String,
    path: String,
) -> Result<tauri::ipc::Response, String> {
    blocking(move || {
        let path = screenshot_path(&app, &game_id, &path)?;
        std::fs::read(path)
            .map(tauri::ipc::Response::new)
            .map_err(|error| {
                eprintln!("Failed to read a screenshot: {error}");
                "read_failed".to_owned()
            })
    })
    .await
}

/// Moves a screenshot to the Recycle Bin, from where it can be restored.
#[tauri::command]
pub(crate) async fn delete_screenshot(
    app: tauri::AppHandle,
    game_id: String,
    path: String,
) -> Result<(), String> {
    blocking(move || {
        let path = screenshot_path(&app, &game_id, &path)?;
        recycle(&path).map_err(|error| {
            eprintln!("Failed to delete a screenshot: {error}");
            "delete_failed".to_owned()
        })?;
        if let Err(error) = app.emit(
            "screenshots-changed",
            ScreenshotsChanged { game_id: &game_id },
        ) {
            eprintln!("Failed to notify screenshot changes: {error}");
        }
        Ok(())
    })
    .await
}

fn recycle(path: &Path) -> io::Result<()> {
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };
    // The list of paths ends with an empty one.
    let mut from = crate::windows::to_wide(path.as_os_str());
    from.push(0);
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    match unsafe { SHFileOperationW(&mut operation) } {
        0 if operation.fAnyOperationsAborted == 0 => Ok(()),
        0 => Err(io::Error::other("Deleting was cancelled")),
        code => Err(io::Error::other(format!(
            "SHFileOperationW failed: {code:#x}"
        ))),
    }
}

#[tauri::command]
pub(crate) async fn open_screenshot_folder(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<(), String> {
    blocking(move || {
        let folder = crate::games::screenshot_folder(&app, &game_id)?
            .ok_or_else(|| "not_found".to_owned())?;
        std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        tauri_plugin_opener::open_path(folder, None::<&str>).map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn reveal_screenshot(
    app: tauri::AppHandle,
    game_id: String,
    path: String,
) -> Result<(), String> {
    blocking(move || {
        let path = screenshot_path(&app, &game_id, &path)?;
        tauri_plugin_opener::reveal_item_in_dir(path).map_err(|error| error.to_string())
    })
    .await
}

/// Makes the screenshot the desktop wallpaper on every monitor, keeping how Windows fits it.
#[tauri::command]
pub(crate) async fn set_screenshot_wallpaper(
    app: tauri::AppHandle,
    game_id: String,
    path: String,
) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW,
    };

    blocking(move || {
        let path = screenshot_path(&app, &game_id, &path)?;
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let set = unsafe {
            SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                wide.as_mut_ptr().cast(),
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            )
        };
        if set == 0 {
            eprintln!(
                "Failed to set the wallpaper: {}",
                io::Error::last_os_error()
            );
            return Err("wallpaper_failed".to_owned());
        }
        Ok(())
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScreenshotSettingsView {
    #[serde(flatten)]
    settings: ScreenshotSettings,
    /// Where the folders are made while no folder is set.
    default_folder: Option<String>,
}

#[tauri::command]
pub(crate) fn get_screenshot_settings(
    app: tauri::AppHandle,
    state: State<'_, SettingsState>,
) -> Result<ScreenshotSettingsView, String> {
    Ok(ScreenshotSettingsView {
        settings: state.get()?.screenshots,
        default_folder: app
            .path()
            .picture_dir()
            .ok()
            .map(|pictures| pictures.join("Primula").to_string_lossy().into_owned()),
    })
}

#[tauri::command]
pub(crate) fn set_screenshot_settings(
    app: tauri::AppHandle,
    state: State<'_, SettingsState>,
    settings: ScreenshotSettings,
) -> Result<(), String> {
    settings.validate()?;
    let current = state.get()?.screenshots;
    if let Some(hotkey) = &settings.hotkey
        && current.hotkey.as_ref() != Some(hotkey)
        && !hotkey::available(hotkey)
    {
        return Err("hotkey_in_use".to_owned());
    }
    state.update(|current| {
        current.screenshots = settings;
        Ok(())
    })?;
    update_hotkey(&app);
    Ok(())
}

/// Tells the user that a screenshot taken with the hotkey failed, with the text in the user's
/// language from the frontend.
#[tauri::command]
pub(crate) fn notify_screenshot_failed(app: tauri::AppHandle, title: String, body: String) {
    if let Err(error) = app.notification().builder().title(title).body(body).show() {
        eprintln!("Failed to show a screenshot notification: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_folders_after_titles_that_windows_allows() {
        assert_eq!(folder_name("タイトル"), "タイトル");
        assert_eq!(folder_name("Title: Part 2?"), "Title： Part 2？");
        assert_eq!(folder_name(r#"A/B\C<D>E|F*G"H"#), "A／B＼C＜D＞E｜F＊G＂H");
        assert_eq!(folder_name("  Title...  "), "Title");
        assert_eq!(folder_name("Title\tEdition"), "Title Edition");
        assert_eq!(folder_name("..."), "Game");
        assert_eq!(folder_name(""), "Game");
        assert_eq!(folder_name("con"), "con_");
        assert_eq!(folder_name("COM1"), "COM1_");
        assert_eq!(folder_name("Nul.txt"), "Nul.txt_");
        assert_eq!(folder_name("Console"), "Console");
        assert_eq!(
            folder_name(&"あ".repeat(100)).chars().count(),
            FOLDER_NAME_LENGTH
        );
    }

    #[test]
    fn numbers_folders_after_the_first() {
        let names: Vec<String> = folder_candidates(Path::new(r"C:\Pictures"), "Title")
            .take(3)
            .collect();
        assert_eq!(
            names,
            [
                r"C:\Pictures\Title",
                r"C:\Pictures\Title (2)",
                r"C:\Pictures\Title (3)"
            ]
        );
    }

    #[test]
    fn numbers_screenshots_taken_in_the_same_second() {
        let folder =
            std::env::temp_dir().join(format!("primula-screenshots-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let (first, _) = create_unique_file(&folder, "20260101-120000").unwrap();
        let (second, _) = create_unique_file(&folder, "20260101-120000").unwrap();
        assert_eq!(first.file_name().unwrap(), "20260101-120000.png");
        assert_eq!(second.file_name().unwrap(), "20260101-120000-2.png");

        std::fs::write(folder.join("notes.txt"), "").unwrap();
        std::fs::create_dir(folder.join("sub.png")).unwrap();
        let listed = list(&folder).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(count(&folder), 2);
        assert_eq!(count(&folder.join("missing")), 0);
        assert!(
            listed
                .iter()
                .all(|screenshot| screenshot.path.ends_with(".png"))
        );
        assert!(list(&folder.join("missing")).unwrap().is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn accepts_only_bare_file_names_from_the_remote() {
        assert!(is_file_name("20260101-120000.png"));
        assert!(!is_file_name(""));
        assert!(!is_file_name("."));
        assert!(!is_file_name(".."));
        assert!(!is_file_name(r"..\other.png"));
        assert!(!is_file_name("sub/20260101-120000.png"));
        assert!(!is_file_name(r"C:\Pictures\20260101-120000.png"));
        assert!(!is_file_name("C:20260101-120000.png"));
    }

    #[test]
    fn reads_a_file_in_parts() {
        let folder =
            std::env::temp_dir().join(format!("primula-screenshots-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("20260101-120000.png");
        let bytes: Vec<u8> = (0..REMOTE_CHUNK_BYTES + 10).map(|i| i as u8).collect();
        std::fs::write(&path, &bytes).unwrap();

        let (first, size) = read_part(&path, 0).unwrap();
        assert_eq!(size, bytes.len() as u64);
        assert_eq!(first, bytes[..REMOTE_CHUNK_BYTES]);
        let (rest, _) = read_part(&path, first.len() as u64).unwrap();
        assert_eq!(rest, bytes[REMOTE_CHUNK_BYTES..]);
        assert!(read_part(&path, size).unwrap().0.is_empty());
        assert_eq!(
            read_part(&path, size + 1).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn lists_the_games_with_screenshots_most_recent_first() {
        let root =
            std::env::temp_dir().join(format!("primula-screenshots-{}", uuid::Uuid::new_v4()));
        let older = root.join("Older");
        let newer = root.join("Newer");
        let empty = root.join("Empty");
        for folder in [&older, &newer, &empty] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(older.join("20260101-120000.png"), b"png").unwrap();
        std::fs::write(older.join("20260101-120100.png"), b"png").unwrap();
        std::fs::write(older.join("notes.txt"), b"text").unwrap();
        std::fs::write(newer.join("20260102-120000.png"), b"png").unwrap();
        let at = |seconds: u64| UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        for (path, seconds) in [
            (older.join("20260101-120000.png"), 1_000),
            (older.join("20260101-120100.png"), 2_000),
            (newer.join("20260102-120000.png"), 3_000),
        ] {
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(at(seconds))
                .unwrap();
        }
        let folders = [
            ("older", &older),
            ("newer", &newer),
            ("empty", &empty),
            ("missing", &root.join("Missing")),
        ]
        .into_iter()
        .map(|(id, folder)| (id.to_owned(), folder.to_string_lossy().into_owned()))
        .collect();

        assert_eq!(
            games_with_screenshots(folders),
            [
                ScreenshotGame {
                    game_id: "newer".to_owned(),
                    count: 1,
                    latest: Screenshot {
                        path: newer
                            .join("20260102-120000.png")
                            .to_string_lossy()
                            .into_owned(),
                        modified_at: 3_000_000,
                    },
                },
                ScreenshotGame {
                    game_id: "older".to_owned(),
                    count: 2,
                    latest: Screenshot {
                        path: older
                            .join("20260101-120100.png")
                            .to_string_lossy()
                            .into_owned(),
                        modified_at: 2_000_000,
                    },
                },
            ]
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
