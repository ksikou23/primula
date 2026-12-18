//! Thumbnails of games whose boxes are in the archive, for the PCs that do not have the games yet:
//! where their images are fetched from, and the icon of their executables, which those PCs do not
//! have. Each PC that has a game writes them, so that the others choose by their own settings.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::Manager;

use super::{ImageInfo, cache_directory, cache_path, executable_thumbnail, read_cache};
use crate::settings::{SettingsState, ThumbnailSource};

pub(crate) const FOLDER: &str = "thumbnails";
const FORMAT: u32 = 1;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const ICON_PREFIX: &str = "data:image/png;base64,";

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ArchivedThumbnail {
    format: u32,
    pub(super) remote: ImageInfo,
    pub(super) executable_icon: Option<String>,
}

/// What the archive says of a game's thumbnail, if an archive folder is set and has it.
pub(super) fn read(
    app: &tauri::AppHandle,
    game_id: &str,
) -> Result<Option<ArchivedThumbnail>, String> {
    match archive_folder(app)? {
        Some(folder) => read_from(&path(&folder, game_id)?),
        None => Ok(None),
    }
}

/// Writes what the archive needs to show the thumbnails of these games, which this PC has. With
/// `only_missing`, only for those the archive has nothing for yet.
pub(crate) fn share(
    app: &tauri::AppHandle,
    game_ids: &[String],
    only_missing: bool,
) -> Result<(), String> {
    let Some(folder) = archive_folder(app)? else {
        return Ok(());
    };
    std::fs::create_dir_all(folder.join(FOLDER)).map_err(|error| error.to_string())?;
    let database = crate::games::storage::database_path(app).map_err(|error| error.to_string())?;
    let connection = crate::games::storage::open_existing_database_read_only(&database)
        .map_err(|error| error.to_string())?;
    for game_id in game_ids {
        let path = path(&folder, game_id)?;
        if only_missing && path.is_file() {
            continue;
        }
        let result = super::query_image_info(&connection, game_id).and_then(|info| {
            let icon = info
                .executable_path
                .as_deref()
                .and_then(|path| match executable_thumbnail(path) {
                    Ok(icon) => icon,
                    Err(error) => {
                        eprintln!("Failed to read the icon of {path}: {error}");
                        None
                    }
                });
            write(&path, info.remote, icon, cached_icon(app, game_id)?)
        });
        if let Err(error) = result {
            eprintln!("Failed to put the thumbnail of {game_id} in the archive: {error}");
        }
    }
    Ok(())
}

/// Writes the thumbnail of a game at `path` unless it says that already. The executable is gone
/// with the box once it is archived: then the icon shown here before, or the one in the archive,
/// stays.
fn write(
    path: &Path,
    remote: ImageInfo,
    icon: Option<String>,
    cached_icon: Option<String>,
) -> Result<(), String> {
    // A damaged file is written again.
    let existing = read_from(path).ok().flatten();
    let executable_icon = icon.or(cached_icon).or_else(|| {
        existing
            .as_ref()
            .and_then(|thumbnail| thumbnail.executable_icon.clone())
    });
    let thumbnail = ArchivedThumbnail {
        format: FORMAT,
        remote,
        executable_icon,
    };
    if existing.as_ref() == Some(&thumbnail) {
        return Ok(());
    }
    let content = serde_json::to_vec(&thumbnail).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result =
        std::fs::write(&temporary, content).and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|error| error.to_string())
}

/// The executable's icon this PC showed for the game, if it showed one.
fn cached_icon(app: &tauri::AppHandle, game_id: &str) -> Result<Option<String>, String> {
    let cache = read_cache(&cache_path(&cache_directory(app)?, game_id)?)?;
    Ok(cache
        .filter(|cache| cache.source == Some(ThumbnailSource::Exe))
        .and_then(|cache| cache.image)
        .filter(|image| image.starts_with(ICON_PREFIX)))
}

fn read_from(path: &Path) -> Result<Option<ArchivedThumbnail>, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let mut content = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut content)
        .map_err(|error| error.to_string())?;
    if content.len() as u64 > MAX_FILE_BYTES {
        return Err(format!("{} is too large", path.display()));
    }
    let thumbnail: ArchivedThumbnail =
        serde_json::from_slice(&content).map_err(|error| error.to_string())?;
    if thumbnail.format != FORMAT
        || thumbnail
            .executable_icon
            .as_deref()
            .is_some_and(|icon| !icon.starts_with(ICON_PREFIX))
    {
        return Err(format!(
            "{} is not a thumbnail Primula can show",
            path.display()
        ));
    }
    Ok(Some(thumbnail))
}

fn archive_folder(app: &tauri::AppHandle) -> Result<Option<PathBuf>, String> {
    Ok(app
        .state::<SettingsState>()
        .get()?
        .sandboxie
        .archive_folder
        .map(PathBuf::from))
}

fn path(folder: &Path, game_id: &str) -> Result<PathBuf, String> {
    let id = uuid::Uuid::parse_str(game_id).map_err(|error| error.to_string())?;
    Ok(folder.join(FOLDER).join(format!("{id}.json")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(dlsite_id: &str) -> ImageInfo {
        ImageInfo {
            fanza_genre: None,
            fanza_subgenre: None,
            fanza_id: None,
            booth_id: None,
            dlsite_id: Some(dlsite_id.to_owned()),
            steam_id: None,
            vndb_cover_url: None,
        }
    }

    fn icon(name: &str) -> Option<String> {
        Some(format!("{ICON_PREFIX}{name}"))
    }

    #[test]
    fn keeps_the_icon_of_an_executable_gone_with_its_box() {
        let folder =
            std::env::temp_dir().join(format!("primula-thumbnails-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(folder.join(FOLDER)).unwrap();
        let path = path(&folder, &uuid::Uuid::new_v4().to_string()).unwrap();
        assert_eq!(read_from(&path).unwrap(), None);

        write(&path, info("RJ01234567"), icon("exe"), icon("cached")).unwrap();
        let written = read_from(&path).unwrap().unwrap();
        assert_eq!(written.remote, info("RJ01234567"));
        assert_eq!(written.executable_icon, icon("exe"));
        // Once the executable is gone, the icon shown here before takes its place, and then the
        // one already in the archive.
        write(&path, info("RJ01234567"), None, icon("cached")).unwrap();
        assert_eq!(
            read_from(&path).unwrap().unwrap().executable_icon,
            icon("cached")
        );
        write(&path, info("RJ07654321"), None, None).unwrap();
        let written = read_from(&path).unwrap().unwrap();
        assert_eq!(written.remote, info("RJ07654321"));
        assert_eq!(written.executable_icon, icon("cached"));
        assert_eq!(std::fs::read_dir(folder.join(FOLDER)).unwrap().count(), 1);

        std::fs::write(
            &path,
            r#"{"format":1,"remote":{},"executableIcon":"data:text/html,x"}"#,
        )
        .unwrap();
        assert!(read_from(&path).is_err());
        // A damaged file is written again.
        write(&path, info("RJ01234567"), icon("exe"), None).unwrap();
        assert_eq!(
            read_from(&path).unwrap().unwrap().executable_icon,
            icon("exe")
        );
        assert!(super::path(&folder, "../game").is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
