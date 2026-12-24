//! Installing a game in a Sandboxie box of its own: the box is made like the default one, the
//! installer runs in it or the game's folder is copied into it, and the game is registered from the
//! executables found there.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use tauri::{Emitter, Manager};
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_core::HSTRING;

use super::archive_storage::relative_to;
use super::{box_copy, engine, game_file, launch, launcher_storage, storage};
use crate::box_snapshots::{self, BoxSnapshots, blocking};
use crate::sandboxie::boxes;

const MAX_BOX_NAME_LENGTH: usize = 32;
/// A name of fewer characters, such as the number left of a Japanese title, tells nothing.
const MIN_BOX_NAME_LENGTH: usize = 3;
/// A shorter alias, such as a game's initials, does not tell the game well.
const MIN_CLEAR_ALIAS_LENGTH: usize = 5;
const MAX_SUGGESTED_NAMES: usize = 6;
/// Settings that say where a box is, or what it is called, which no other box can share.
const OWN_SETTINGS: [&str; 4] = ["FileRootPath", "KeyRootPath", "IpcRootPath", "BoxNameTitle"];
const DRIVE_REMOTE: u32 = 4;
const MAX_EXECUTABLES: usize = 20;

/// The box made for the installation under way, the only one that giving up on it may delete.
/// Games run in it are not registered by themselves.
#[derive(Default)]
pub(crate) struct BoxInstall {
    box_name: Mutex<Option<String>>,
    copy_cancelled: AtomicBool,
}

impl BoxInstall {
    fn set(&self, box_name: Option<String>) -> Result<(), String> {
        *self.box_name.lock().map_err(|error| error.to_string())? = box_name;
        self.copy_cancelled.store(false, Ordering::Relaxed);
        Ok(())
    }

    pub(super) fn is_for(&self, box_name: &str) -> bool {
        self.box_name.lock().is_ok_and(|current| {
            current
                .as_deref()
                .is_some_and(|current| current.eq_ignore_ascii_case(box_name))
        })
    }
}

/// Names for the box of an installed game that no box or archived box has, the best first, from
/// the first title that leaves enough letters Sandboxie accepts and from the game's aliases.
#[tauri::command]
pub(crate) async fn suggest_box_names(
    app: tauri::AppHandle,
    titles: Vec<String>,
    aliases: Vec<String>,
) -> Result<Vec<String>, String> {
    blocking(move || {
        let install_dir = box_snapshots::sandboxie_install_dir(&app)?;
        let archived = box_snapshots::saved_box_names(&app);
        name_candidates(&titles, &aliases)
            .iter()
            .map(|base| unused_name(&install_dir, &archived, |number| numbered(base, number)))
            .collect()
    })
    .await
}

/// The whole title comes first if it fits. Otherwise it is left without its subtitle, then told by
/// an alias, then cut.
fn name_candidates(titles: &[String], aliases: &[String]) -> Vec<String> {
    let fits = |name: &String| (MIN_BOX_NAME_LENGTH..=MAX_BOX_NAME_LENGTH).contains(&name.len());
    let mut names = Vec::new();
    if let Some(title) = titles
        .iter()
        .find(|title| box_name_from(title).len() >= MIN_BOX_NAME_LENGTH)
    {
        names.push(box_name_from(title));
        names.push(box_name_from(without_subtitle(title)));
    }
    let (clear, short): (Vec<_>, Vec<_>) = aliases
        .iter()
        // Only the number would be left of a Japanese one.
        .filter(|alias| alias.is_ascii())
        .map(|alias| box_name_from(alias))
        .partition(|alias| alias.len() >= MIN_CLEAR_ALIAS_LENGTH);
    let cut = names.first().map(|name| shortened(name));
    names.extend(clear);
    names.extend(cut);
    names.extend(short);
    let mut seen = HashSet::new();
    names.retain(|name| fits(name) && seen.insert(name.to_ascii_lowercase()));
    names.truncate(MAX_SUGGESTED_NAMES);
    names
}

/// A title up to the `~` or the `-` after a space that its subtitle starts with.
fn without_subtitle(title: &str) -> &str {
    let mut before = ' ';
    for (index, character) in title.char_indices() {
        if matches!(character, '~' | '～' | '〜') || character == '-' && before.is_whitespace() {
            return &title[..index];
        }
        before = character;
    }
    title
}

/// The first name, counting from 1, that neither a box nor an archived one has.
fn unused_name(
    install_dir: &Path,
    archived: &HashSet<String>,
    name: impl Fn(usize) -> String,
) -> Result<String, String> {
    for number in 1.. {
        let name = name(number);
        if !archived.contains(&name.to_ascii_lowercase())
            && boxes::settings(install_dir, &name)
                .map_err(box_snapshots::sandboxie_error)?
                .is_none()
        {
            return Ok(name);
        }
    }
    unreachable!("some number is not used yet")
}

fn numbered(base: &str, number: usize) -> String {
    if number == 1 {
        return base.to_owned();
    }
    let suffix = format!("_{number}");
    let length = base.len().min(MAX_BOX_NAME_LENGTH - suffix.len());
    format!("{}{suffix}", &base[..length])
}

/// What a box is called until the game installed in it is known.
fn temporary_name(date: chrono::NaiveDate, number: usize) -> String {
    format!("Primula_{}_{number}", date.format("%Y%m%d"))
}

/// The ASCII letters and digits of a title, with an underscore for anything between them but
/// apostrophes. May be too long.
fn box_name_from(title: &str) -> String {
    title
        .replace(['\'', '’'], "")
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

/// Cuts a name that is too long after a whole word, unless that leaves out most of it, and not
/// after one that joins others.
fn shortened(name: &str) -> String {
    const JOINING: [&str; 19] = [
        "a", "and", "de", "e", "for", "ga", "ha", "he", "kara", "na", "ni", "no", "node", "o",
        "of", "the", "to", "wa", "wo",
    ];
    if name.len() <= MAX_BOX_NAME_LENGTH {
        return name.to_owned();
    }
    let Some(end) = name[..=MAX_BOX_NAME_LENGTH]
        .rfind('_')
        .filter(|end| *end >= MAX_BOX_NAME_LENGTH / 2)
    else {
        return name[..MAX_BOX_NAME_LENGTH].to_owned();
    };
    let mut name = &name[..end];
    while let Some((before, last)) = name.rsplit_once('_')
        && JOINING.contains(&last.to_ascii_lowercase().as_str())
    {
        name = before;
    }
    name.to_owned()
}

/// Makes a box like the default one and starts an installer in it. Returns the name of the box.
#[tauri::command]
pub(crate) async fn start_box_install(
    app: tauri::AppHandle,
    path: String,
) -> Result<String, String> {
    blocking(move || {
        let installer = game_file::resolve(&path)?.executable_path;
        let box_name = make_box(&app, |settings| check_reachable(&installer, settings))?;
        run_file(&app, &box_name, &installer).inspect_err(|_| {
            if let Err(error) = remove_box(&app, &box_name) {
                eprintln!("Failed to remove the box of an installer that did not start: {error}");
            }
        })?;
        Ok(box_name)
    })
    .await
}

/// Makes the box of an installation, like the default one, if its settings pass `check`. Returns
/// its name, which is temporary.
fn make_box(
    app: &tauri::AppHandle,
    check: impl FnOnce(&[(String, String)]) -> Result<(), String>,
) -> Result<String, String> {
    let install_dir = box_snapshots::sandboxie_install_dir(app)?;
    let sandboxie = |error| box_snapshots::sandboxie_error(error);
    let today = chrono::Local::now().date_naive();
    let archived = box_snapshots::saved_box_names(app);
    let box_name = unused_name(&install_dir, &archived, |number| {
        temporary_name(today, number)
    })?;
    let default = super::default_sandboxie_box(app)?;
    let settings = new_box_settings(
        boxes::settings(&install_dir, &default)
            .map_err(sandboxie)?
            .unwrap_or_default(),
    );
    check(&settings)?;
    boxes::register(&install_dir, &box_name, &settings).map_err(sandboxie)?;
    app.state::<BoxInstall>().set(Some(box_name.clone()))?;
    Ok(box_name)
}

/// A folder to copy into a box, as a file to register is told.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CopySource {
    #[serde(flatten)]
    file: game_file::GameFile,
    copied: bool,
    /// The name of an installer directly in the folder, which may have to be run instead.
    installer: Option<String>,
}

/// `None` for anything but a folder that can be copied into a box, which the root of a drive cannot.
pub(super) fn copy_source(app: &tauri::AppHandle, path: &str) -> Option<CopySource> {
    let source = Path::new(path);
    if !source.is_dir() {
        return None;
    }
    // The title is told from the folders of an executable.
    let executable = source.join(format!("{}.exe", source.file_name()?.to_str()?));
    let file = game_file::GameFile::new(executable.to_str()?.to_owned(), None, false);
    Some(CopySource {
        file: game_file::GameFile {
            executable_path: path.to_owned(),
            ..game_file::with_catalog_title(app, file)
        },
        copied: true,
        installer: std::fs::read_dir(source)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
            })
            .find(|path| {
                let name = stem(path).to_lowercase();
                is_installer_name(&name) && !name.contains("unins")
            })
            .and_then(|path| Some(path.file_name()?.to_str()?.to_owned())),
    })
}

/// Makes a box like the default one for a game to be copied into. Returns its name.
#[tauri::command]
pub(crate) async fn make_box_for_copy(app: tauri::AppHandle) -> Result<String, String> {
    blocking(move || make_box(&app, |_| Ok(()))).await
}

/// Copies a folder to `C:\Games` in the box just made for it. The box is deleted if that fails or
/// is cancelled.
#[tauri::command]
pub(crate) async fn copy_into_box(
    app: tauri::AppHandle,
    box_name: String,
    path: String,
) -> Result<(), String> {
    blocking(move || {
        let install = app.state::<BoxInstall>();
        if !install.is_for(&box_name) {
            return Err("box_not_found".to_owned());
        }
        let source = Path::new(&path);
        let copied = box_folder(&app, &box_name).and_then(|folder| {
            let name = source.file_name().ok_or("file_not_found")?;
            let destination = folder.join(r"drive\C\Games").join(name);
            let mut report = box_snapshots::progress(&app, &box_name);
            box_copy::copy(source, &destination, &mut |done, total| {
                report(done, total);
                !install.copy_cancelled.load(Ordering::Relaxed)
            })
        });
        copied.inspect_err(|_| {
            if let Err(error) = remove_box(&app, &box_name) {
                eprintln!("Failed to remove the box of a game not copied: {error}");
            }
        })
    })
    .await
}

/// Stops the copying under way, which then ends with `cancelled`.
#[tauri::command]
pub(crate) fn cancel_box_copy(state: tauri::State<'_, BoxInstall>) {
    state.copy_cancelled.store(true, Ordering::Relaxed);
}

fn new_box_settings(mut default: Vec<(String, String)>) -> Vec<(String, String)> {
    default.retain(|(name, _)| {
        !OWN_SETTINGS.iter().any(|own| {
            name.to_ascii_lowercase()
                .starts_with(&own.to_ascii_lowercase())
        })
    });
    default
}

/// Fails for a file on the network that the box would not let its programs read.
fn check_reachable(path: &str, settings: &[(String, String)]) -> Result<(), String> {
    let blocked = settings.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("BlockNetworkFiles") && value.trim().eq_ignore_ascii_case("y")
    });
    if blocked && is_network_file(path) {
        return Err("network_file".to_owned());
    }
    Ok(())
}

fn is_network_file(path: &str) -> bool {
    path.starts_with(r"\\")
        || path
            .get(..3)
            .is_some_and(|root| unsafe { GetDriveTypeW(&HSTRING::from(root)) } == DRIVE_REMOTE)
}

/// Runs a file, such as a patch, in the box of a registered game.
#[tauri::command]
pub(crate) async fn run_file_in_game_box(
    app: tauri::AppHandle,
    game_id: String,
    path: String,
) -> Result<(), String> {
    blocking(move || {
        let file = game_file::resolve(&path)?.executable_path;
        let box_name = super::sandboxie_box(&app, &game_id)?;
        if super::is_archived(&app, &game_id)? {
            return Err("game_archived".to_owned());
        }
        let settings = boxes::settings(&box_snapshots::sandboxie_install_dir(&app)?, &box_name)
            .map_err(box_snapshots::sandboxie_error)?
            .ok_or("box_not_found")?;
        check_reachable(&file, &settings)?;
        run_file(&app, &box_name, &file)
    })
    .await
}

/// Runs an executable left in the box of an installation, to see whether it is the game.
#[tauri::command]
pub(crate) async fn try_installed_executable(
    app: tauri::AppHandle,
    box_name: String,
    path: String,
) -> Result<(), String> {
    blocking(move || run_file(&app, &box_name, &game_file::resolve(&path)?.executable_path)).await
}

/// Runs a file in a box. One that is in the box runs from where the programs there see it, as a
/// registered game does.
fn run_file(app: &tauri::AppHandle, box_name: &str, path: &str) -> Result<(), String> {
    let folder = box_folder(app, box_name)?;
    let directory = Path::new(path).parent().ok_or("invalid_path")?;
    let inside = virtual_path(&folder, Path::new(path));
    launch::start_file_in_box(
        app,
        box_name,
        inside.as_deref().unwrap_or(path),
        &[],
        directory,
    )
}

/// Opens Explorer in the box of an installation, to work on its files while installing, such as
/// copying a patch into it. Its window counts as a program in the box until it is closed.
#[tauri::command]
pub(crate) async fn open_explorer_in_box(
    app: tauri::AppHandle,
    box_name: String,
) -> Result<(), String> {
    blocking(move || {
        let windows = std::env::var_os("SystemRoot").ok_or("sandboxie_launch_error")?;
        // Opened at This PC, as Sandboxie Plus opens Explorer in a box.
        launch::start_file_in_box(
            &app,
            &box_name,
            "explorer.exe",
            &["/e,::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"],
            Path::new(&windows),
        )
    })
    .await
}

pub(super) fn box_folder(app: &tauri::AppHandle, box_name: &str) -> Result<PathBuf, String> {
    let install_dir = box_snapshots::sandboxie_install_dir(app)?;
    crate::sandboxie::box_path(install_dir.to_str(), box_name)
        .map_err(box_snapshots::sandboxie_error)
}

/// Whether programs run in the box of an installation.
#[tauri::command]
pub(crate) async fn is_box_install_running(
    app: tauri::AppHandle,
    box_name: String,
) -> Result<bool, String> {
    blocking(move || {
        let start = box_snapshots::sandboxie_install_dir(&app)?.join("Start.exe");
        Ok(box_snapshots::box_process_count(&start, &box_name)? > 0)
    })
    .await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstalledExecutable {
    executable_path: String,
    /// Where the programs in the box see it.
    virtual_path: String,
    title: String,
    /// Whether it seems to be the game rather than one of its tools.
    likely: bool,
}

/// Ends what still runs in the box of an installation and lists the executables left in it, those
/// most likely to be the game first.
#[tauri::command]
pub(crate) async fn list_installed_executables(
    app: tauri::AppHandle,
    box_name: String,
) -> Result<Vec<InstalledExecutable>, String> {
    blocking(move || {
        let sandbox = box_snapshots::prepare_box(&app, &box_name)?;
        Ok(describe_executables(&app, &sandbox.folder))
    })
    .await
}

fn describe_executables(app: &tauri::AppHandle, folder: &Path) -> Vec<InstalledExecutable> {
    installed_executables(folder)
        .into_iter()
        .take(MAX_EXECUTABLES)
        .filter_map(|found| {
            let virtual_path = virtual_path(folder, &found.path)?;
            let path = found.path.to_str()?.to_owned();
            let file = game_file::with_catalog_title(
                app,
                game_file::GameFile::new(path, found.shortcut, false),
            );
            Some(InstalledExecutable {
                executable_path: file.executable_path,
                virtual_path,
                title: file.title,
                likely: found.rank <= RANK_ENGINE,
            })
        })
        .collect()
}

/// The executables in the box of a registered game, to choose another one for it.
#[tauri::command]
pub(crate) async fn list_game_executables(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<Vec<InstalledExecutable>, String> {
    blocking(move || {
        if super::is_archived(&app, &game_id)? {
            return Err("game_archived".to_owned());
        }
        let folder = box_folder(&app, &super::sandboxie_box(&app, &game_id)?)?;
        Ok(describe_executables(&app, &folder))
    })
    .await
}

/// Makes a registered game another executable in its box, keeping its title, links, playtime and
/// versions. Returns where the programs in the box see the executable.
#[tauri::command]
pub(crate) async fn change_game_executable(
    app: tauri::AppHandle,
    game_id: String,
    path: String,
) -> Result<String, String> {
    blocking(move || {
        let state = app.state::<crate::erogamescape::ErogamescapeState>();
        let _operation = state.coordinator.begin_operation()?;
        let folder = box_folder(&app, &super::sandboxie_box(&app, &game_id)?)?;
        let executable = game_file::resolve(&path)?.executable_path;
        let inside = virtual_path(&folder, Path::new(&executable)).ok_or("invalid_path")?;
        // The thumbnail may be the icon of the executable.
        crate::erogamescape::thumbnail::with_cache_changes(&app, |cache| {
            match launcher_storage::change_executable(&app, &game_id, &executable, &inside) {
                Ok(launcher_storage::ChangeResult::Changed) => {}
                Ok(launcher_storage::ChangeResult::NotFound) => return Err("not_found".to_owned()),
                Ok(launcher_storage::ChangeResult::Duplicate) => {
                    return Err("duplicate".to_owned());
                }
                Err(error) => {
                    eprintln!("Failed to change the executable of a game: {error}");
                    return Err("database_error".to_owned());
                }
            }
            if let Err(error) = cache.expire(&game_id) {
                eprintln!("Failed to expire the thumbnail of a changed game: {error}");
            }
            Ok(())
        })?;
        if let Err(error) = app.emit("thumbnail-invalidated", [&game_id]) {
            eprintln!("Failed to report a changed thumbnail: {error}");
        }
        super::games_registered_or_deleted(&app);
        Ok(inside)
    })
    .await
}

/// Registers an executable in the box of an installation, to be launched in that box.
#[tauri::command]
pub(crate) async fn register_installed_game(
    app: tauri::AppHandle,
    box_name: String,
    path: String,
    title: String,
) -> Result<String, String> {
    blocking(move || {
        let state = app.state::<crate::erogamescape::ErogamescapeState>();
        let _operation = state.coordinator.begin_operation()?;
        let folder = box_folder(&app, &box_name)?;
        let executable = game_file::resolve(&path)?.executable_path;
        let configuration = launcher_storage::SandboxieConfiguration {
            virtual_executable_path: virtual_path(&folder, Path::new(&executable))
                .ok_or("invalid_path")?,
            box_name: Some(box_name),
        };
        let id = storage::register(&app, &executable, &title, Some(&configuration))?;
        app.state::<BoxInstall>().set(None)?;
        super::games_registered_or_deleted(&app);
        Ok(id)
    })
    .await
}

/// Gives up the installation under way without registering a game, and deletes the box made for
/// it with all that was installed in it, if asked to.
#[tauri::command]
pub(crate) async fn stop_box_install(
    app: tauri::AppHandle,
    box_name: String,
    delete_box: bool,
) -> Result<(), String> {
    blocking(move || {
        if !app.state::<BoxInstall>().is_for(&box_name) {
            return Err("box_not_found".to_owned());
        }
        if !delete_box {
            return app.state::<BoxInstall>().set(None);
        }
        remove_box(&app, &box_name)
    })
    .await
}

fn remove_box(app: &tauri::AppHandle, box_name: &str) -> Result<(), String> {
    let snapshots = app.state::<BoxSnapshots>();
    let _operation = snapshots.begin(box_name)?;
    let sandbox = box_snapshots::prepare_box(app, box_name)?;
    let deleted = if sandbox.folder.exists() {
        boxes::delete_contents(&sandbox.install_dir, box_name, &sandbox.folder)
    } else {
        Ok(())
    };
    deleted
        .and_then(|()| boxes::unregister(&sandbox.install_dir, box_name))
        .map_err(|error| {
            eprintln!("Failed to delete the box of an installation: {error}");
            "box_not_removed".to_owned()
        })?;
    app.state::<BoxInstall>().set(None)
}

/// The folders of a box and what they stand for to the programs in it.
fn box_roots(box_folder: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut roots: Vec<(PathBuf, PathBuf)> = [
        ("current", "USERPROFILE"),
        ("all", "ProgramData"),
        ("public", "PUBLIC"),
    ]
    .into_iter()
    .filter_map(|(name, variable)| {
        let real = std::env::var_os(variable)?;
        Some((box_folder.join("user").join(name), PathBuf::from(real)))
    })
    .collect();
    for entry in std::fs::read_dir(box_folder.join("drive"))
        .into_iter()
        .flatten()
        .flatten()
    {
        // Other names stand for volumes that had no letter when they were written to.
        if let Some(letter) = entry.file_name().to_str()
            && letter.len() == 1
        {
            roots.push((entry.path(), PathBuf::from(format!(r"{letter}:\"))));
        }
    }
    roots
}

/// The path by which programs in a box see a file of the box.
pub(super) fn virtual_path(box_folder: &Path, path: &Path) -> Option<String> {
    box_roots(box_folder)
        .into_iter()
        .find_map(|(inside, real)| {
            let relative = relative_to(path, &inside)?.replace('/', r"\");
            real.join(relative).to_str().map(str::to_owned)
        })
}

/// The file of a box that programs in it see at a path.
fn file_in_box(box_folder: &Path, virtual_path: &str) -> Option<PathBuf> {
    let lower = virtual_path.to_lowercase();
    box_roots(box_folder)
        .into_iter()
        .filter_map(|(inside, real)| {
            let real = real.to_str()?.trim_end_matches('\\').to_lowercase();
            let rest = lower.strip_prefix(&real)?.strip_prefix('\\')?;
            // Lower case may be longer than the text it is of, so the length is counted back.
            let start = virtual_path.len().checked_sub(rest.len())?;
            Some(inside.join(virtual_path.get(start..)?))
        })
        .find(|file| file.is_file())
}

const RANK_SHORTCUT: u8 = 0;
const RANK_ENGINE: u8 = 1;
const RANK_OTHER: u8 = 2;
const RANK_TOOL: u8 = 3;

struct Found {
    path: PathBuf,
    /// The name of the shortcut the installer made to it.
    shortcut: Option<String>,
    rank: u8,
    size: u64,
}

fn installed_executables(box_folder: &Path) -> Vec<Found> {
    let mut executables = Vec::new();
    let mut shortcuts = Vec::new();
    for root in ["drive", "user"] {
        collect(
            &box_folder.join(root),
            box_folder,
            &mut executables,
            &mut shortcuts,
        );
    }
    let mut named: Vec<(PathBuf, String)> = Vec::new();
    for shortcut in shortcuts {
        let Some((target, name)) = shortcut.to_str().and_then(|path| {
            let target = game_file::shortcut_target(path).ok()?;
            Some((target, game_file::shortcut_name(&shortcut)))
        }) else {
            continue;
        };
        if !is_installer_name(&name)
            && let Some(file) = file_in_box(box_folder, &target)
        {
            named.push((file, name));
        }
    }
    let mut found: Vec<Found> = executables
        .into_iter()
        .map(|(path, size)| {
            let mut names = named.iter().filter(|(file, _)| same_path(file, &path));
            let shortcut = names
                .clone()
                .find(|(_, name)| !is_tool_name(name))
                .or_else(|| names.next())
                .map(|(_, name)| name.clone());
            let tool = shortcut.as_deref().map_or_else(
                || is_tool_name(&stem(&path)),
                |name| is_tool_name(name) || is_tool_name(&stem(&path)),
            );
            let rank = if tool {
                RANK_TOOL
            } else if shortcut.is_some() {
                RANK_SHORTCUT
            } else if engine::detect(&path).is_some() {
                RANK_ENGINE
            } else {
                RANK_OTHER
            };
            Found {
                path,
                shortcut,
                rank,
                size,
            }
        })
        .collect();
    found.sort_by(|left, right| {
        (left.rank, std::cmp::Reverse(left.size), &left.path).cmp(&(
            right.rank,
            std::cmp::Reverse(right.size),
            &right.path,
        ))
    });
    found
}

fn same_path(left: &Path, right: &Path) -> bool {
    left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase()
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Gathers the executables, with their sizes, and the shortcuts below a folder of a box.
fn collect(
    folder: &Path,
    box_folder: &Path,
    executables: &mut Vec<(PathBuf, u64)>,
    shortcuts: &mut Vec<PathBuf>,
) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        // Does not follow links.
        let (Ok(kind), path) = (entry.file_type(), entry.path()) else {
            continue;
        };
        if kind.is_dir() {
            if !is_system_folder(&path, box_folder) {
                collect(&path, box_folder, executables, shortcuts);
            }
            continue;
        }
        let Some(extension) = path.extension().map(|value| value.to_ascii_lowercase()) else {
            continue;
        };
        if extension == "lnk" {
            shortcuts.push(path);
        } else if extension == "exe"
            && !is_installer_name(&stem(&path))
            // Sandboxie may leave an empty file for one deleted in the box.
            && let Some(size) = entry.metadata().ok().map(|data| data.len())
            && size > 0
        {
            executables.push((path, size));
        }
    }
}

/// Folders that hold what Windows, an installer or a runtime keeps, not a game.
pub(super) fn is_system_folder(path: &Path, box_folder: &Path) -> bool {
    const FOLDERS: [&str; 5] = [
        "temp",
        "recent",
        "package cache",
        "common files",
        "installshield installation information",
    ];
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    FOLDERS.contains(&name.as_str())
        || (name == "windows"
            && path.parent().and_then(Path::parent) == Some(&box_folder.join("drive")))
}

/// Whether a file or shortcut is named as an installer, an uninstaller or a runtime.
fn is_installer_name(name: &str) -> bool {
    const PARTS: [&str; 11] = [
        "setup",
        "install",
        "unins",
        "vcredist",
        "vc_redist",
        "dxsetup",
        "dxwebsetup",
        "dotnet",
        "oalinst",
        "インストール",
        "インストーラ",
    ];
    let name = name.to_lowercase();
    PARTS.iter().any(|part| name.contains(part))
}

/// Whether a file or shortcut is named as something that comes with a game, such as its settings.
fn is_tool_name(name: &str) -> bool {
    const PARTS: [&str; 16] = [
        "config",
        "setting",
        "manual",
        "readme",
        "update",
        "patch",
        "crash",
        "report",
        "helper",
        "diag",
        "launcher_",
        "設定",
        "マニュアル",
        "説明書",
        "修復",
        "サポート",
    ];
    let name = name.to_lowercase();
    PARTS.iter().any(|part| name.contains(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestBox(PathBuf);

    impl TestBox {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("primula-box-install-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(std::fs::canonicalize(&path).unwrap())
        }

        fn file(&self, path: &str, size: usize) -> PathBuf {
            let path = self.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, vec![0; size]).unwrap();
            path
        }
    }

    impl Drop for TestBox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn box_names_keep_what_sandboxie_accepts() {
        assert_eq!(box_name_from("Title: The Game!"), "Title_The_Game");
        assert_eq!(box_name_from("shin'ai Player’s"), "shinai_Players");
        assert_eq!(box_name_from("タイトル 2"), "2");
        assert_eq!(box_name_from("タイトル"), "");
        let date = chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        assert_eq!(temporary_name(date, 3), "Primula_20260102_3");
        assert!(boxes::valid_box_name(&temporary_name(date, 1)));
        assert_eq!(numbered("Title", 1), "Title");
        assert_eq!(
            numbered(&"a".repeat(32), 12),
            format!("{}_12", "a".repeat(29))
        );
    }

    #[test]
    fn long_titles_are_told_without_the_subtitle_or_by_an_alias_or_cut() {
        let names = |title: &str, aliases: &[&str]| {
            let aliases: Vec<String> = aliases.iter().map(|alias| alias.to_string()).collect();
            name_candidates(&["題名".to_owned(), title.to_owned()], &aliases)
        };
        assert_eq!(
            names(
                "Title -Part-",
                &["T1", "TTL", "Taitl", "タイトル123", "title"]
            ),
            ["Title_Part", "Title", "Taitl", "TTL"]
        );
        assert_eq!(
            names(
                "Daimei ~Totemo Nagai Fukudai no Monogatari~",
                &["Daimeishou"]
            ),
            ["Daimei", "Daimeishou", "Daimei_Totemo_Nagai_Fukudai"]
        );
        let long = "Totemo Nagai Daimei no Sakuhin no Hanashi";
        assert_eq!(
            names(long, &["TND", "Nagadai"]),
            ["Nagadai", "Totemo_Nagai_Daimei_no_Sakuhin", "TND"]
        );
        assert_eq!(names(long, &[]), ["Totemo_Nagai_Daimei_no_Sakuhin"]);
        // Cut within a word where little would be left.
        assert_eq!(names(&"c".repeat(40), &[]), ["c".repeat(32)]);
        assert_eq!(names("題名 2", &[]), Vec::<String>::new());
        assert_eq!(without_subtitle("as:1-two- Title"), "as:1-two- Title");
        assert_eq!(without_subtitle("題名〜副題〜"), "題名");
    }

    #[test]
    fn new_boxes_take_the_settings_of_the_default_one_but_not_its_place() {
        let setting = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        assert_eq!(
            new_box_settings(vec![
                setting("Enabled", "y"),
                setting("FileRootPath", r"C:\Boxes\Default"),
                setting("Template", "SkipHook"),
                setting("boxnametitle", "y"),
            ]),
            [setting("Enabled", "y"), setting("Template", "SkipHook")]
        );
    }

    #[test]
    fn network_files_are_refused_only_by_boxes_that_block_them() {
        let blocking = [("BlockNetworkFiles".to_owned(), "y".to_owned())];
        assert_eq!(
            check_reachable(r"\\server\share\setup.exe", &blocking),
            Err("network_file".to_owned())
        );
        assert!(check_reachable(r"\\server\share\setup.exe", &[]).is_ok());
        let local = std::env::current_exe().unwrap();
        assert!(check_reachable(local.to_str().unwrap(), &blocking).is_ok());
    }

    #[test]
    fn maps_paths_between_a_box_and_the_programs_in_it() {
        let sandbox = TestBox::new();
        let profile = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
        for (inside, outside) in [
            (
                r"drive\C\Games\Title\game.exe",
                PathBuf::from(r"C:\Games\Title\game.exe"),
            ),
            (
                r"user\current\AppData\Local\Title\game.exe",
                profile.join(r"AppData\Local\Title\game.exe"),
            ),
        ] {
            let file = sandbox.file(inside, 1);
            let outside = outside.to_str().unwrap();
            assert_eq!(virtual_path(&sandbox.0, &file).as_deref(), Some(outside));
            assert!(same_path(
                &file_in_box(&sandbox.0, &outside.to_uppercase()).unwrap(),
                &file
            ));
        }
        assert!(file_in_box(&sandbox.0, r"C:\Games\Other\game.exe").is_none());
        assert!(virtual_path(&sandbox.0, Path::new(r"C:\Games\Title\game.exe")).is_none());
    }

    #[test]
    fn lists_the_game_before_its_tools_and_leaves_out_installers() {
        let sandbox = TestBox::new();
        sandbox.file(r"drive\C\Games\Title\small.exe", 10);
        sandbox.file(r"drive\C\Games\Title\large.exe", 100);
        sandbox.file(r"drive\C\Games\Title\engine_config.exe", 1000);
        sandbox.file(r"drive\C\Games\Title\named.exe", 1);
        sandbox.file(r"drive\C\Games\Title\unins000.exe", 1000);
        sandbox.file(r"drive\C\Games\Title\deleted.exe", 0);
        sandbox.file(r"drive\C\Windows\System32\tool.exe", 1000);
        sandbox.file(r"user\current\AppData\Local\Temp\is-1\tool.exe", 1000);
        for (name, target) in [
            ("タイトル.lnk", r"C:\Games\Title\named.exe"),
            (
                "タイトルをアンインストール.lnk",
                r"C:\Games\Title\small.exe",
            ),
        ] {
            let folder = sandbox.file(r"user\current\Desktop\desktop.ini", 1);
            game_file::write_shortcut(&folder.with_file_name(name), target);
        }
        let found = installed_executables(&sandbox.0);
        let names: Vec<(String, u8)> = found
            .iter()
            .map(|found| (stem(&found.path), found.rank))
            .collect();
        assert_eq!(
            names,
            [
                ("named".to_owned(), RANK_SHORTCUT),
                ("large".to_owned(), RANK_OTHER),
                ("small".to_owned(), RANK_OTHER),
                ("engine_config".to_owned(), RANK_TOOL),
            ]
        );
        assert_eq!(found[0].shortcut.as_deref(), Some("タイトル"));
    }

    /// Runs the installer named by `PRIMULA_INSTALL_TEST_FILE`, which must need no answers, in a
    /// new box like `DefaultBox`, lists the executables it left and deletes the box.
    #[test]
    #[ignore = "requires an installed, running Sandboxie and an installer"]
    fn install_in_a_live_box() {
        use std::time::{Duration, Instant};

        let installer = PathBuf::from(std::env::var("PRIMULA_INSTALL_TEST_FILE").unwrap());
        let start = crate::sandboxie::start_exe(None).unwrap();
        let install_dir = start.parent().unwrap();
        let box_name = format!("PrimulaTest_{}", std::process::id());
        assert!(boxes::settings(install_dir, &box_name).unwrap().is_none());
        let settings = new_box_settings(
            boxes::settings(install_dir, "DefaultBox")
                .unwrap()
                .unwrap_or_default(),
        );
        boxes::register(install_dir, &box_name, &settings).unwrap();
        let folder = crate::sandboxie::box_path(install_dir.to_str(), &box_name).unwrap();
        let status = std::process::Command::new(&start)
            .arg(format!("/box:{box_name}"))
            .arg(&installer)
            .current_dir(installer.parent().unwrap())
            .status()
            .unwrap();
        println!("Start.exe: {status}");
        let began = Instant::now();
        let mut idle = 0;
        let mut seen = false;
        while idle < 3 && began.elapsed() < Duration::from_secs(60) {
            let count = box_snapshots::box_process_count(&start, &box_name).unwrap();
            println!("{:>5.1}s: {count}", began.elapsed().as_secs_f32());
            seen |= count > 0;
            idle = if seen && count == 0 { idle + 1 } else { 0 };
            std::thread::sleep(Duration::from_secs(2));
        }
        let found: Vec<_> = installed_executables(&folder)
            .into_iter()
            .map(|found| {
                (
                    virtual_path(&folder, &found.path),
                    found.shortcut,
                    found.rank,
                )
            })
            .collect();
        let _ = std::process::Command::new(&start)
            .arg(format!("/box:{box_name}"))
            .arg("/terminate")
            .status();
        if folder.exists() {
            boxes::delete_contents(install_dir, &box_name, &folder).unwrap();
        }
        boxes::unregister(install_dir, &box_name).unwrap();
        println!("{found:#?}");
        assert!(!found.is_empty());
    }

    /// Copies the folder named by `PRIMULA_COPY_TEST_SOURCE` into a new box, runs the
    /// likeliest executable from where the programs in the box see it and deletes the box.
    #[test]
    #[ignore = "requires an installed, running Sandboxie and a game to copy"]
    fn copy_into_a_live_box() {
        let source = PathBuf::from(std::env::var("PRIMULA_COPY_TEST_SOURCE").unwrap());
        let start = crate::sandboxie::start_exe(None).unwrap();
        let install_dir = start.parent().unwrap();
        let box_name = format!("PrimulaTest_{}", std::process::id());
        assert!(boxes::settings(install_dir, &box_name).unwrap().is_none());
        let settings = new_box_settings(
            boxes::settings(install_dir, "DefaultBox")
                .unwrap()
                .unwrap_or_default(),
        );
        boxes::register(install_dir, &box_name, &settings).unwrap();
        let folder = crate::sandboxie::box_path(install_dir.to_str(), &box_name).unwrap();
        let name = source.file_name().unwrap();
        let copied = box_copy::copy(
            &source,
            &folder.join(r"drive\C\Games").join(name),
            &mut |_, _| true,
        );
        let found = installed_executables(&folder);
        let seen = found
            .first()
            .and_then(|found| virtual_path(&folder, &found.path));
        if let Some(path) = &seen {
            std::process::Command::new(&start)
                .arg(format!("/box:{box_name}"))
                .arg(path)
                .current_dir(found[0].path.parent().unwrap())
                .status()
                .unwrap();
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
        let running = box_snapshots::box_process_count(&start, &box_name).unwrap();
        let written = std::fs::read_to_string(folder.join(r"drive\C\Games\primula-where.txt"));
        let _ = std::process::Command::new(&start)
            .arg(format!("/box:{box_name}"))
            .arg("/terminate")
            .status();
        std::thread::sleep(std::time::Duration::from_secs(2));
        if folder.exists() {
            boxes::delete_contents(install_dir, &box_name, &folder).unwrap();
        }
        boxes::unregister(install_dir, &box_name).unwrap();
        println!("{copied:?} {seen:?} {running} {written:?}");
        copied.unwrap();
        assert!(running > 0);
    }
}
