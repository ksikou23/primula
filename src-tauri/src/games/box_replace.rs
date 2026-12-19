//! Replacing files in a game's box with files of the same names from outside it, such as the save
//! data of a finished game. The box is saved as a version first, so that it can be brought back.

use std::collections::{HashMap, HashSet};
use std::fs::{File, FileTimes};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::Manager;

use super::box_install::{box_folder, is_system_folder, virtual_path};
use crate::box_snapshots::{self, BoxSnapshots, blocking};

/// More files than any save data has, as when the folder of a whole game is chosen.
const MAX_SOURCES: usize = 2000;
/// The places offered for one file, the likeliest first.
const MAX_PLACES: usize = 10;
/// Files that games share the names of, or that do not hold what a player did.
const UNLIKELY_EXTENSIONS: [&str; 10] = [
    "bat", "dll", "exe", "htm", "html", "lnk", "md", "pdf", "txt", "url",
];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Found {
    places: Vec<Place>,
    /// The chosen files that the box has nothing like.
    missing: Vec<String>,
}

/// A file outside the box and where it may go in it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Place {
    source: PathBuf,
    /// The path below the box's folder, separated by `/`.
    destination: String,
    name: String,
    /// The folder as the programs in the box see it.
    folder: String,
    /// The file that is replaced; `None` for one that is added.
    current: Option<Details>,
    new: Details,
    same: bool,
    /// Whether this seems to be the right place.
    likely: bool,
}

#[derive(Debug, Serialize)]
struct Details {
    size: u64,
    /// In milliseconds since 1970.
    modified: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Replacement {
    source: PathBuf,
    destination: String,
}

/// Finds the files in the box of a game that are named as the chosen files or those in the chosen
/// folders, and where files that the box lacks belong.
#[tauri::command]
pub(crate) async fn find_files_to_replace(
    app: tauri::AppHandle,
    game_id: String,
    paths: Vec<PathBuf>,
) -> Result<Found, String> {
    blocking(move || {
        let folder = folder_of(&app, &game_id)?.1;
        find(&folder, &sources(&paths)?)
    })
    .await
}

/// Ends the programs in the box of a game, saves the box as a version called `label` and replaces
/// files in it. Either all are replaced or none.
#[tauri::command]
pub(crate) async fn replace_box_files(
    app: tauri::AppHandle,
    game_id: String,
    label: String,
    files: Vec<Replacement>,
) -> Result<(), String> {
    blocking(move || {
        let (box_name, folder) = folder_of(&app, &game_id)?;
        let files = checked(&folder, &files)?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&box_name)?;
        box_snapshots::save_before_change(&app, &box_name, label)?;
        replace(&files).map_err(|error| io_error(&error))
    })
    .await
}

/// The name of a game's box and its folder, with links followed.
fn folder_of(app: &tauri::AppHandle, game_id: &str) -> Result<(String, PathBuf), String> {
    if super::is_archived(app, game_id)? {
        return Err("game_archived".to_owned());
    }
    // Only the boxes of games have versions to go back to.
    if !super::games_in_own_sandboxie_boxes(app)?
        .iter()
        .any(|(id, _)| id == game_id)
    {
        return Err("shared_box".to_owned());
    }
    let box_name = super::sandboxie_box(app, game_id)?;
    let folder = std::fs::canonicalize(box_folder(app, &box_name)?).map_err(|error| {
        eprintln!("Failed to open the folder of a box: {error}");
        "box_not_found"
    })?;
    Ok((box_name, folder))
}

/// A chosen file, or one in a chosen folder.
struct Source {
    path: PathBuf,
    /// The path from the folder that holds the chosen folder or the chosen file's folder.
    relative: PathBuf,
}

fn sources(paths: &[PathBuf]) -> Result<Vec<Source>, String> {
    let mut sources = Vec::new();
    let mut add = |path: PathBuf, base: Option<&Path>| {
        let relative = base
            .and_then(|base| path.strip_prefix(base).ok())
            .unwrap_or(&path)
            .to_owned();
        sources.push(Source { path, relative });
        if sources.len() > MAX_SOURCES {
            return Err("too_many_files".to_owned());
        }
        Ok(())
    };
    for path in paths {
        let metadata = std::fs::metadata(path).map_err(|error| io_error(&error))?;
        if metadata.is_dir() {
            for file in files_below(path, |_| false).map_err(|error| io_error(&error))? {
                add(file, path.parent())?;
            }
        } else {
            add(path.clone(), path.parent().and_then(Path::parent))?;
        }
    }
    Ok(sources)
}

/// The files in a folder and those below it, without following links.
fn files_below(folder: &Path, skip: impl Fn(&Path) -> bool) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                if !skip(&entry.path()) {
                    folders.push(entry.path());
                }
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    Ok(files)
}

fn find(box_folder: &Path, sources: &[Source]) -> Result<Found, String> {
    let names: HashSet<String> = sources
        .iter()
        .map(|source| name_key(&source.path))
        .collect();
    let mut inside: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for root in ["drive", "user"].map(|name| box_folder.join(name)) {
        if !root.is_dir() {
            continue;
        }
        let files = files_below(&root, |path| is_system_folder(path, box_folder))
            .map_err(|error| io_error(&error))?;
        for file in files {
            let key = name_key(&file);
            // Sandboxie may leave an empty file for one deleted in the box.
            if names.contains(&key) && file.metadata().is_ok_and(|data| data.len() > 0) {
                inside.entry(key).or_default().push(file);
            }
        }
    }

    // How many files of a chosen folder a folder of the box has.
    let mut shared: HashMap<(&Path, &Path), usize> = HashMap::new();
    for source in sources.iter().filter(|source| !is_unlikely(&source.path)) {
        for file in inside.get(&name_key(&source.path)).into_iter().flatten() {
            if let (Some(from), Some(to)) = (source.path.parent(), file.parent()) {
                *shared.entry((from, to)).or_default() += 1;
            }
        }
    }
    let rank = |source: &Source, file: &Path| {
        let count = source
            .path
            .parent()
            .zip(file.parent())
            .and_then(|folders| shared.get(&folders).copied());
        (count.unwrap_or(0), common_folders(&source.relative, file))
    };

    // Where the files of each chosen folder go, or `None` if that is not clear.
    let mut targets: HashMap<&Path, Option<PathBuf>> = HashMap::new();
    let mut found = Vec::new();
    for source in sources {
        let mut files: Vec<_> = inside
            .get(&name_key(&source.path))
            .into_iter()
            .flatten()
            .map(|file| (rank(source, file), file))
            .collect();
        files.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
        let clear = match files.as_slice() {
            [] => false,
            [_] => true,
            [first, second, ..] => first.0 > second.0,
        };
        if let (Some((_, file)), Some(from)) = (files.first(), source.path.parent())
            && !is_unlikely(&source.path)
        {
            let to = clear.then(|| file.parent().map(Path::to_owned)).flatten();
            targets
                .entry(from)
                .and_modify(|target| {
                    if *target != to {
                        *target = None;
                    }
                })
                .or_insert(to);
        }
        found.push((source, files, clear));
    }

    let mut result = Found {
        places: Vec::new(),
        missing: Vec::new(),
    };
    for (source, files, clear) in found {
        for (index, (_, file)) in files.iter().take(MAX_PLACES).enumerate() {
            result
                .places
                .push(place(box_folder, source, file, clear && index == 0)?);
        }
        if files.is_empty() {
            match added_to(&source.path, &targets) {
                Some(file) => result.places.push(place(box_folder, source, &file, true)?),
                None => result
                    .missing
                    .push(source.relative.to_string_lossy().into_owned()),
            }
        }
    }
    // Only one file can go to a place, which the player has to choose.
    let mut counts: HashMap<String, usize> = HashMap::new();
    for place in result.places.iter().filter(|place| place.likely) {
        *counts.entry(place.destination.to_lowercase()).or_default() += 1;
    }
    for place in &mut result.places {
        place.likely &= counts.get(&place.destination.to_lowercase()) == Some(&1);
    }
    Ok(result)
}

/// Where a file that the box lacks belongs: with the other files of its folder, or below the place
/// of a folder that holds it.
fn added_to(path: &Path, targets: &HashMap<&Path, Option<PathBuf>>) -> Option<PathBuf> {
    let (folder, target) = path
        .ancestors()
        .skip(1)
        .find_map(|folder| Some((folder, targets.get(folder)?)))?;
    Some(target.as_ref()?.join(path.strip_prefix(folder).ok()?))
}

fn place(box_folder: &Path, source: &Source, file: &Path, likely: bool) -> Result<Place, String> {
    let new = std::fs::metadata(&source.path).map_err(|error| io_error(&error))?;
    let current = std::fs::metadata(file).ok().filter(|data| data.len() > 0);
    let same = match &current {
        Some(current) => {
            current.len() == new.len()
                && same_contents(&source.path, file).map_err(|error| io_error(&error))?
        }
        None => false,
    };
    let text = |path: &Path| path.to_string_lossy().into_owned();
    Ok(Place {
        source: source.path.clone(),
        destination: text(file.strip_prefix(box_folder).map_err(|_| "copy_failed")?)
            .replace('\\', "/"),
        name: text(Path::new(file.file_name().unwrap_or_default())),
        folder: file
            .parent()
            .and_then(|folder| virtual_path(box_folder, folder))
            .unwrap_or_default(),
        current: current.as_ref().map(details),
        new: details(&new),
        same,
        likely: likely && !same && !is_unlikely(file),
    })
}

fn details(metadata: &std::fs::Metadata) -> Details {
    Details {
        size: metadata.len(),
        modified: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .and_then(|time| u64::try_from(time.as_millis()).ok()),
    }
}

fn name_key(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_unlikely(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        UNLIKELY_EXTENSIONS.contains(&extension.to_string_lossy().to_lowercase().as_str())
    })
}

/// How many folders right above two files are named alike.
fn common_folders(left: &Path, right: &Path) -> usize {
    left.ancestors()
        .skip(1)
        .zip(right.ancestors().skip(1))
        .take_while(|(left, right)| left.file_name().is_some() && name_key(left) == name_key(right))
        .count()
}

fn same_contents(left: &Path, right: &Path) -> std::io::Result<bool> {
    const BUFFER_SIZE: u64 = 1 << 20;
    let (mut left, mut right) = (File::open(left)?, File::open(right)?);
    let (mut a, mut b) = (Vec::new(), Vec::new());
    loop {
        a.clear();
        b.clear();
        left.by_ref().take(BUFFER_SIZE).read_to_end(&mut a)?;
        right.by_ref().take(BUFFER_SIZE).read_to_end(&mut b)?;
        if a != b {
            return Ok(false);
        }
        if a.is_empty() {
            return Ok(true);
        }
    }
}

/// The files to copy and where, all in the box's folder and each in a place of its own.
fn checked(box_folder: &Path, files: &[Replacement]) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut places = HashSet::new();
    files
        .iter()
        .map(|file| {
            let relative = Path::new(&file.destination);
            if !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
                || !places.insert(file.destination.to_lowercase())
            {
                return Err("copy_failed".to_owned());
            }
            if !file.source.is_file() {
                return Err("file_not_found".to_owned());
            }
            Ok((
                file.source.clone(),
                box_folder.join(relative.components().collect::<PathBuf>()),
            ))
        })
        .collect()
}

/// Copies files over others. They are all copied next to their places first, so that a failure
/// leaves the files there as they were.
fn replace(files: &[(PathBuf, PathBuf)]) -> std::io::Result<()> {
    let mark = format!("primula-{}", uuid::Uuid::new_v4());
    let beside = |place: &Path, kind: &str| {
        let mut name = place.file_name().unwrap_or_default().to_owned();
        name.push(format!(".{mark}.{kind}"));
        place.with_file_name(name)
    };
    let copied = files.iter().try_for_each(|(source, place)| {
        if let Some(folder) = place.parent() {
            std::fs::create_dir_all(folder)?;
        }
        copy(source, &beside(place, "new"))
    });
    let mut moved = Vec::new();
    let replaced = copied.and_then(|()| {
        files.iter().try_for_each(|(_, place)| {
            let old = beside(place, "old");
            let existed = place.exists();
            if existed {
                std::fs::rename(place, &old)?;
            }
            moved.push((place, existed.then_some(old)));
            std::fs::rename(beside(place, "new"), place)
        })
    });
    if replaced.is_err() {
        for (_, place) in files {
            remove(&beside(place, "new"));
        }
        for (place, old) in moved.iter().rev() {
            match old {
                Some(old) => {
                    if let Err(error) = std::fs::rename(old, place) {
                        eprintln!("Failed to bring a file of a box back: {error}");
                    }
                }
                None => remove(place),
            }
        }
        return replaced;
    }
    for old in moved.iter().filter_map(|(_, old)| old.as_ref()) {
        remove(old);
    }
    Ok(())
}

fn copy(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::FileTimesExt;

    let mut input = File::open(source)?;
    let mut output = File::create_new(destination)?;
    std::io::copy(&mut input, &mut output)?;
    // Games tell when a save was made by the time it was modified. Sandboxie marks deleted files by
    // when they were created, so a file in the place of one must not take that over.
    output.set_times(
        FileTimes::new()
            .set_modified(input.metadata()?.modified()?)
            .set_created(SystemTime::now()),
    )
}

/// Deletes a file if it is there, even one that is read-only.
fn remove(path: &Path) {
    let Ok(metadata) = std::fs::metadata(path) else {
        return;
    };
    let mut permissions = metadata.permissions();
    if permissions.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = std::fs::set_permissions(path, permissions);
    }
    if let Err(error) = std::fs::remove_file(path) {
        eprintln!("Failed to delete a temporary file in a box: {error}");
    }
}

fn io_error(error: &std::io::Error) -> String {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    eprintln!("Failed to replace files in a box: {error}");
    match error.raw_os_error() {
        Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION) => "box_in_use",
        _ if error.kind() == ErrorKind::StorageFull => "disk_full",
        _ if error.kind() == ErrorKind::NotFound => "file_not_found",
        _ => "copy_failed",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("primula-box-replace-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(std::fs::canonicalize(path).unwrap())
        }

        fn file(&self, path: &str, contents: &str) -> PathBuf {
            let path = self.0.join(path.replace('/', r"\"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, contents).unwrap();
            path
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What is found for the folder `clear`.
    fn found(root: &TestFolder) -> Found {
        let sources = sources(&[root.0.join("clear")]).unwrap();
        find(&root.0.join("box"), &sources).unwrap()
    }

    fn likely(found: &Found) -> Vec<&str> {
        let places = found.places.iter().filter(|place| place.likely);
        places.map(|place| place.destination.as_str()).collect()
    }

    #[test]
    fn finds_files_of_the_same_names_and_where_the_others_belong() {
        let root = TestFolder::new();
        root.file("box/drive/C/Title/Save/GLOBAL.dat", "old");
        root.file("box/drive/C/Title/Save/save1.dat", "same");
        root.file("box/drive/C/Title/Save/empty.dat", "");
        root.file("box/drive/C/Title/readme.txt", "game");
        root.file("box/user/current/AppData/Local/Temp/global.dat", "temp");
        root.file("clear/save/global.dat", "new");
        root.file("clear/save/save1.dat", "same");
        root.file("clear/save/save2.dat", "added");
        root.file("clear/save/empty.dat", "added");
        root.file("clear/save/sub/save3.dat", "added");
        root.file("clear/other/unknown.dat", "?");
        root.file("clear/readme.txt", "clear data");
        let found = found(&root);
        assert_eq!(
            likely(&found),
            [
                "drive/C/Title/Save/empty.dat",
                "drive/C/Title/Save/GLOBAL.dat",
                "drive/C/Title/Save/save2.dat",
                "drive/C/Title/Save/sub/save3.dat",
            ]
        );
        let names = |pick: fn(&Place) -> bool| -> Vec<&str> {
            let places = found.places.iter().filter(|place| pick(place));
            places.map(|place| place.name.as_str()).collect()
        };
        assert_eq!(names(|place| place.same), ["save1.dat"]);
        assert_eq!(
            names(|place| place.current.is_none()),
            ["empty.dat", "save2.dat", "save3.dat"]
        );
        assert_eq!(names(|place| !place.same && !place.likely), ["readme.txt"]);
        assert!(
            found
                .places
                .iter()
                .all(|place| place.folder.starts_with(r"C:\Title"))
        );
        assert_eq!(found.missing, [r"clear\other\unknown.dat"]);
    }

    #[test]
    fn prefers_the_folder_most_alike_and_leaves_ties_to_the_player() {
        let root = TestFolder::new();
        for folder in ["GameA/save", "GameB/save", "GameB/backup"] {
            root.file(&format!("box/drive/C/{folder}/1.dat"), "old");
        }
        root.file("box/drive/C/GameB/save/2.dat", "old");
        root.file("clear/save/1.dat", "new");
        let tied = found(&root);
        assert_eq!(tied.places.len(), 3);
        assert!(likely(&tied).is_empty());
        // The second file tells the folder.
        root.file("clear/save/2.dat", "new");
        assert_eq!(
            likely(&found(&root)),
            ["drive/C/GameB/save/1.dat", "drive/C/GameB/save/2.dat"]
        );
    }

    #[test]
    fn two_files_for_one_place_are_left_to_the_player() {
        let root = TestFolder::new();
        root.file("box/drive/C/Title/save.dat", "old");
        root.file("clear/half/save.dat", "half");
        root.file("clear/full/save.dat", "full");
        let found = found(&root);
        assert_eq!(found.places.len(), 2);
        assert!(likely(&found).is_empty());
    }

    #[test]
    fn replaces_and_adds_files_with_their_times() {
        let root = TestFolder::new();
        let old = root.file("box/save1.dat", "old");
        let mut permissions = std::fs::metadata(&old).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&old, permissions).unwrap();
        let first = root.file("clear/save1.dat", "new");
        let time = UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
        let file = File::options().write(true).open(&first).unwrap();
        file.set_modified(time).unwrap();
        drop(file);
        let second = root.file("clear/save2.dat", "added");
        let added = root.0.join(r"box\sub\save2.dat");
        replace(&[(first, old.clone()), (second, added.clone())]).unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "new");
        assert_eq!(std::fs::metadata(&old).unwrap().modified().unwrap(), time);
        assert!(!std::fs::metadata(&old).unwrap().permissions().readonly());
        assert_eq!(std::fs::read_to_string(&added).unwrap(), "added");
        let left = files_below(&root.0.join("box"), |_| false).unwrap();
        assert_eq!(left, [old, added]);
    }

    #[test]
    fn a_failure_leaves_the_files_as_they_were() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;

        let root = TestFolder::new();
        let first = root.file("box/save1.dat", "old 1");
        let second = root.file("box/save2.dat", "old 2");
        let new = root.file("clear/save.dat", "new");
        let missing = root.0.join(r"clear\missing.dat");
        let added = root.0.join(r"box\added.dat");
        assert!(replace(&[(new.clone(), first.clone()), (missing, second.clone())]).is_err());
        // Held open, as by a program in the box, the second file cannot be moved.
        let mut options = File::options();
        options.read(true).share_mode(FILE_SHARE_READ);
        let held = options.open(&second).unwrap();
        let error = replace(&[
            (new.clone(), first.clone()),
            (new.clone(), added),
            (new, second.clone()),
        ])
        .unwrap_err();
        drop(held);
        assert_eq!(io_error(&error), "box_in_use");
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "old 1");
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "old 2");
        let left = files_below(&root.0.join("box"), |_| false).unwrap();
        assert_eq!(left, [first, second]);
    }

    #[test]
    fn only_places_in_the_box_are_written_to_and_each_once() {
        let root = TestFolder::new();
        let source = root.file("clear/save.dat", "new");
        let check = |places: &[&str]| {
            let files: Vec<_> = places
                .iter()
                .map(|place| Replacement {
                    source: source.clone(),
                    destination: place.to_string(),
                })
                .collect();
            checked(&root.0, &files)
        };
        assert_eq!(
            check(&["drive/C/save.dat"]).unwrap(),
            [(source.clone(), root.0.join(r"drive\C\save.dat"))]
        );
        for places in [
            &["../save.dat"][..],
            &["C:/save.dat"],
            &["/save.dat"],
            &["drive/a", "drive/A"],
        ] {
            assert!(check(places).is_err(), "{places:?}");
        }
    }
}
