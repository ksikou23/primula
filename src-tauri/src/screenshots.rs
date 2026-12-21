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

#[derive(Serialize)]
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
        assert!(
            listed
                .iter()
                .all(|screenshot| screenshot.path.ends_with(".png"))
        );
        assert!(list(&folder.join("missing")).unwrap().is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
