//! Registering a game from an executable or a shortcut to one, chosen in a file dialog or dropped
//! on the window.

use std::path::Path;

use windows::Win32::Foundation::{E_UNEXPECTED, ERROR_CANCELLED, HWND, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOLDERID_ProgramFilesX86, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
    FOS_NODEREFERENCELINKS, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem,
    IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN_FILESYSPATH, ShellLink,
};
use windows_core::{HSTRING, Interface, PCWSTR};

use super::paths::normalize_path;
use crate::windows::from_wide;

/// The executable a chosen file registers, with the title suggested for it.
#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameFile {
    pub(crate) executable_path: String,
    /// The first of `title_candidates`, as registering it would save it.
    pub(crate) title: String,
    /// The shortcut passes arguments, which launching the registered executable leaves out.
    pub(crate) shortcut_arguments: bool,
    /// Titles for the game, the most reliable first: the shortcut's name, the name the game was
    /// installed as, the name of the folder it is in, and the executable's name.
    #[serde(skip)]
    pub(crate) title_candidates: Vec<String>,
    /// DLsite product IDs in the executable's path.
    #[serde(skip)]
    pub(crate) dlsite_ids: Vec<String>,
}

impl GameFile {
    pub(super) fn new(
        executable_path: String,
        shortcut_title: Option<String>,
        shortcut_arguments: bool,
    ) -> Self {
        let hints = super::install_hints::read(&executable_path);
        let mut title_candidates: Vec<String> = Vec::new();
        let candidates = shortcut_title
            .into_iter()
            .chain(hints.titles)
            .chain(Some(file_stem(Path::new(&executable_path))));
        for candidate in candidates {
            let candidate = suggested_title(&candidate);
            if !candidate.is_empty() && !title_candidates.contains(&candidate) {
                title_candidates.push(candidate);
            }
        }
        Self {
            title: title_candidates.first().cloned().unwrap_or_default(),
            executable_path,
            shortcut_arguments,
            title_candidates,
            dlsite_ids: hints.dlsite_ids,
        }
    }
}

/// Initializes COM as a single-threaded apartment for the current thread while it lives.
pub(super) struct ComApartment {
    initialized: bool,
}

impl ComApartment {
    pub(super) fn new() -> Result<Self, String> {
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        // Already a multithreaded apartment, where shortcuts can still be read.
        if result == RPC_E_CHANGED_MODE {
            return Ok(Self { initialized: false });
        }
        if result.is_err() {
            eprintln!("Failed to initialize COM: {result:?}");
            return Err("com_error".to_owned());
        }
        Ok(Self { initialized: true })
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// The shortcut's name without the " - ショートカット" or " - Shortcut" Windows adds when it
/// creates one, along with a number such as " (2)" after it, the ".exe" of the executable it was
/// named after and the spaces around it.
fn shortcut_title(name: &str) -> String {
    let title = without_executable_extension(without_shortcut_suffix(name.trim()));
    title.trim().to_owned()
}

fn without_shortcut_suffix(name: &str) -> &str {
    let mut title = name;
    if let Some(rest) = title.strip_suffix(')')
        && let Some((before, number)) = rest.rsplit_once('(')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
    {
        title = before.trim_end();
    }
    for suffix in ["ショートカット", "shortcut"] {
        let Some(start) = title.len().checked_sub(suffix.len()) else {
            continue;
        };
        if !title.is_char_boundary(start) || !title[start..].eq_ignore_ascii_case(suffix) {
            continue;
        }
        if let Some(before) = title[..start].trim_end().strip_suffix('-') {
            return before.trim_end();
        }
    }
    name
}

fn without_executable_extension(name: &str) -> &str {
    let Some(start) = name.len().checked_sub(".exe".len()) else {
        return name;
    };
    if name.is_char_boundary(start) && name[start..].eq_ignore_ascii_case(".exe") {
        &name[..start]
    } else {
        name
    }
}

fn existing_executable(path: &str) -> Result<String, String> {
    let path = normalize_path(path).map_err(|error| {
        eprintln!("Invalid game file path: {error}");
        "invalid_path".to_owned()
    })?;
    if !has_extension(Path::new(&path), "exe") {
        return Err("unsupported_file".to_owned());
    }
    if !Path::new(&path).is_file() {
        return Err("file_not_found".to_owned());
    }
    Ok(without_links(path))
}

/// The path with links to folders followed, as Windows tells the path of a running process, which
/// is how a running game is found. A path on the network is kept, as a drive letter for it would
/// be lost.
fn without_links(path: String) -> String {
    std::fs::canonicalize(&path)
        .ok()
        .and_then(|real| real.to_str().map(str::to_owned))
        .filter(|real| !real.starts_with(r"\\?\UNC\"))
        .and_then(|real| normalize_path(&real).ok())
        .unwrap_or(path)
}

/// Whether the executable is Sandboxie's launcher, which a Sandboxie shortcut opens with the box
/// and the program to start in its arguments. Registering it would register Sandboxie, not the
/// game, so the game is registered from its window instead. Other programs may be named Start.exe,
/// so the name alone is not enough: the arguments must name a box, or Sandboxie's DLL must be
/// beside it.
fn is_sandboxie_launcher(executable_path: &str, arguments: &str) -> bool {
    let path = Path::new(executable_path);
    let named = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("SandMan.exe") || name.eq_ignore_ascii_case("Start.exe")
        });
    named
        && (arguments.to_ascii_lowercase().contains("/box:")
            || path.with_file_name("SbieDll.dll").is_file())
}

/// A title as registering it would save it.
pub(super) fn suggested_title(title: &str) -> String {
    super::storage::registered_title(title).to_owned()
}

/// Reads the executable an executable or a shortcut file stands for.
pub(crate) fn resolve(path: &str) -> Result<GameFile, String> {
    let normalized = normalize_path(path).map_err(|error| {
        eprintln!("Invalid game file path: {error}");
        "invalid_path".to_owned()
    })?;
    let file = Path::new(&normalized);
    if has_extension(file, "lnk") {
        if !file.is_file() {
            return Err("file_not_found".to_owned());
        }
        let (target, arguments) = read_shortcut(&normalized)?;
        if target.is_empty() {
            return Err("shortcut_target_unsupported".to_owned());
        }
        let executable_path =
            existing_executable(&target).map_err(|error| match error.as_str() {
                "unsupported_file" => "shortcut_target_unsupported".to_owned(),
                "file_not_found" => "shortcut_target_not_found".to_owned(),
                _ => error,
            })?;
        if is_sandboxie_launcher(&executable_path, &arguments) {
            return Err("sandboxie_shortcut".to_owned());
        }
        return Ok(GameFile::new(
            executable_path,
            Some(shortcut_title(&file_stem(file))),
            !arguments.trim().is_empty(),
        ));
    }
    let executable_path = existing_executable(&normalized)?;
    if is_sandboxie_launcher(&executable_path, "") {
        return Err("sandboxie_shortcut".to_owned());
    }
    Ok(GameFile::new(executable_path, None, false))
}

/// The path a shortcut points to, whether or not there is a file.
pub(super) fn shortcut_target(path: &str) -> Result<String, String> {
    Ok(read_shortcut(path)?.0)
}

/// What a shortcut is named, as the title of what it opens.
pub(super) fn shortcut_name(path: &Path) -> String {
    shortcut_title(&file_stem(path))
}

/// Gives a file the title a game list on this PC has for it, if any.
pub(super) fn with_catalog_title(app: &tauri::AppHandle, mut file: GameFile) -> GameFile {
    match crate::game_catalogs::suggested_title(app, &file.title_candidates, &file.dlsite_ids) {
        Ok(Some(title)) => {
            let title = suggested_title(&title);
            if !title.is_empty() {
                file.title = title;
            }
        }
        Ok(None) => {}
        Err(error) => eprintln!("Failed to suggest a title from the game list: {error}"),
    }
    file
}

#[cfg(test)]
pub(super) fn write_shortcut(path: &Path, target: &str) {
    let _com = ComApartment::new().unwrap();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(target)).unwrap();
        let file: IPersistFile = link.cast().unwrap();
        file.Save(&HSTRING::from(path), true).unwrap();
    }
}

fn read_shortcut(path: &str) -> Result<(String, String), String> {
    let _com = ComApartment::new()?;
    let result = (|| -> windows_core::Result<(String, String)> {
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
        let file: IPersistFile = link.cast()?;
        unsafe { file.Load(&HSTRING::from(path), STGM_READ)? };
        let mut target = vec![0u16; 32_768];
        unsafe { link.GetPath(&mut target, std::ptr::null_mut(), 0)? };
        let mut arguments = vec![0u16; 32_768];
        unsafe { link.GetArguments(&mut arguments)? };
        Ok((from_wide(&target), from_wide(&arguments)))
    })();
    result.map_err(|error| {
        eprintln!("Failed to read shortcut: {error}");
        "shortcut_unreadable".to_owned()
    })
}

/// What a file dialog lets the player choose.
pub(crate) enum Picked {
    /// An executable or a shortcut, for which the filter has a name.
    Game {
        filter_name: String,
    },
    Folder,
    /// One or more files of any kind.
    Files,
}

/// Shows a file dialog, owned by the window so it stays modal.
/// Returns nothing when the dialog is cancelled. Call it on a thread of its own: the dialog needs a
/// single-threaded apartment.
pub(crate) fn pick(owner: Option<HWND>, picked: &Picked) -> Result<Vec<String>, String> {
    let com = ComApartment::new()?;
    if !com.initialized {
        return Err("com_error".to_owned());
    }
    let result = (|| -> windows_core::Result<Vec<String>> {
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)? };
        if let Picked::Game { filter_name } = picked {
            let name = HSTRING::from(filter_name);
            let spec = HSTRING::from("*.exe;*.lnk");
            let filters = [COMDLG_FILTERSPEC {
                pszName: PCWSTR(name.as_ptr()),
                pszSpec: PCWSTR(spec.as_ptr()),
            }];
            unsafe { dialog.SetFileTypes(&filters)? };
        }
        // A chosen shortcut is returned itself, so its name can be suggested as the title.
        let options = FOS_NODEREFERENCELINKS
            | FOS_FILEMUSTEXIST
            | FOS_FORCEFILESYSTEM
            | match picked {
                Picked::Game { .. } => Default::default(),
                Picked::Folder => FOS_PICKFOLDERS,
                Picked::Files => FOS_ALLOWMULTISELECT,
            };
        unsafe { dialog.SetOptions(dialog.GetOptions()? | options)? };
        // Opens in the 32-bit Program Files, where most games install, until a file is chosen;
        // afterwards Windows opens the folder used last. Without it the dialog keeps its usual
        // folder.
        match unsafe {
            SHGetKnownFolderItem::<IShellItem>(&FOLDERID_ProgramFilesX86, KF_FLAG_DEFAULT, None)
        } {
            Ok(folder) => unsafe { dialog.SetDefaultFolder(&folder)? },
            Err(error) => eprintln!("Failed to find Program Files (x86): {error}"),
        }
        if let Err(error) = unsafe { dialog.Show(owner) } {
            if error.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(Vec::new());
            }
            return Err(error);
        }
        let items = unsafe { dialog.GetResults()? };
        (0..unsafe { items.GetCount()? })
            .map(|index| {
                let path = unsafe { items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)? };
                let text = unsafe { path.to_string() };
                unsafe { CoTaskMemFree(Some(path.0 as *const _)) };
                text.map_err(|_| windows_core::Error::from_hresult(E_UNEXPECTED))
            })
            .collect()
    })();
    result.map_err(|error| {
        eprintln!("Failed to show game file dialog: {error}");
        "dialog_error".to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDirectory(std::path::PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("primula-game-file-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            // The temporary folder may be given by its short name, such as RUNNER~1.
            Self(without_links(path.to_str().unwrap().to_owned()).into())
        }

        fn file(&self, name: &str) -> String {
            let path = self.0.join(name);
            std::fs::write(&path, b"").unwrap();
            path.to_str().unwrap().to_owned()
        }

        fn shortcut(&self, name: &str, target: &str, arguments: &str) -> String {
            let path = self.0.join(name).to_str().unwrap().to_owned();
            let _com = ComApartment::new().unwrap();
            unsafe {
                let link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
                link.SetPath(&HSTRING::from(target)).unwrap();
                link.SetArguments(&HSTRING::from(arguments)).unwrap();
                let file: IPersistFile = link.cast().unwrap();
                file.Save(&HSTRING::from(path.as_str()), true).unwrap();
            }
            path
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn folder_name(directory: &TestDirectory) -> String {
        directory
            .0
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn executable_suggests_its_folder_then_its_own_name() {
        let directory = TestDirectory::new();
        std::fs::create_dir_all(directory.0.join("タイトル").join("data")).unwrap();
        let executable = directory.file(r"タイトル\data\Game Title.EXE");
        assert_eq!(
            resolve(&executable).unwrap(),
            GameFile {
                executable_path: executable,
                title: "タイトル".to_owned(),
                shortcut_arguments: false,
                title_candidates: vec!["タイトル".to_owned(), "Game Title".to_owned()],
                dlsite_ids: Vec::new(),
            }
        );
    }

    #[test]
    fn executable_carries_the_dlsite_ids_in_its_path() {
        let directory = TestDirectory::new();
        std::fs::create_dir_all(directory.0.join("RJ01234567")).unwrap();
        let executable = directory.file(r"RJ01234567\game.exe");
        let file = resolve(&executable).unwrap();
        assert_eq!(file.dlsite_ids, ["RJ01234567"]);
        // A folder named only by the ID names no title.
        assert_eq!(file.title, "game");
    }

    #[test]
    fn shortcut_registers_its_target_with_the_shortcut_name() {
        let directory = TestDirectory::new();
        let executable = directory.file("game.exe");
        let shortcut = directory.shortcut("ゲーム - ショートカット.lnk", &executable, "");
        let file = resolve(&shortcut).unwrap();
        assert!(
            Path::new(&file.executable_path)
                .file_name()
                .is_some_and(|name| name == "game.exe")
        );
        assert_eq!(file.title, "ゲーム");
        assert_eq!(
            file.title_candidates,
            ["ゲーム", &folder_name(&directory), "game"]
        );
        assert!(!file.shortcut_arguments);

        let with_arguments = directory.shortcut("with arguments.lnk", &executable, "-window");
        assert!(resolve(&with_arguments).unwrap().shortcut_arguments);
    }

    #[test]
    fn rejects_sandboxie_launchers() {
        let directory = TestDirectory::new();
        let sandman = directory.file("SandMan.exe");
        let shortcut = directory.shortcut(
            "[rara] Game.lnk",
            &sandman,
            r#"/box:rara "C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Game.lnk""#,
        );
        assert_eq!(resolve(&shortcut).unwrap_err(), "sandboxie_shortcut");
        let upper = directory.shortcut("upper.lnk", &sandman, r"/BOX:rara C:\Game\game.exe");
        assert_eq!(resolve(&upper).unwrap_err(), "sandboxie_shortcut");

        // Another program named Start.exe is registered unless Sandboxie's DLL is beside it.
        let start = directory.file("Start.exe");
        assert!(resolve(&start).is_ok());
        let start_shortcut = directory.shortcut("start.lnk", &start, "-fullscreen");
        assert!(resolve(&start_shortcut).is_ok());
        directory.file("SbieDll.dll");
        assert_eq!(resolve(&start).unwrap_err(), "sandboxie_shortcut");
        assert_eq!(resolve(&start_shortcut).unwrap_err(), "sandboxie_shortcut");
    }

    #[test]
    fn shortcut_title_leaves_out_the_name_windows_adds() {
        assert_eq!(shortcut_title("ゲーム - ショートカット"), "ゲーム");
        assert_eq!(shortcut_title(" ゲーム -ショートカット (2) "), "ゲーム");
        assert_eq!(shortcut_title("Game - Shortcut"), "Game");
        assert_eq!(shortcut_title("Game Shortcut"), "Game Shortcut");
        assert_eq!(shortcut_title("ゲーム (2)"), "ゲーム (2)");
        assert_eq!(shortcut_title(" ショートカット "), "ショートカット");
        assert_eq!(shortcut_title("game.exe - ショートカット"), "game");
        assert_eq!(shortcut_title("Game.EXE - Shortcut (3)"), "Game");
        assert_eq!(shortcut_title("ゲーム.exe"), "ゲーム");
        assert_eq!(shortcut_title("Game.exe.bak"), "Game.exe.bak");
        assert_eq!(shortcut_title(".exe - ショートカット"), "");
    }

    #[test]
    fn suggests_the_title_registration_would_save() {
        let directory = TestDirectory::new();
        let executable = directory.file("game.exe");
        let shortcut =
            directory.shortcut("[#] ゲーム [#].exe - ショートカット.lnk", &executable, "");
        assert_eq!(resolve(&shortcut).unwrap().title, "ゲーム");
        // A shortcut with nothing left of its name suggests the folder's name.
        let unnamed = directory.shortcut(".exe - ショートカット.lnk", &executable, "");
        assert_eq!(resolve(&unnamed).unwrap().title, folder_name(&directory));
    }

    #[test]
    fn rejects_other_files_and_missing_targets() {
        let directory = TestDirectory::new();
        let text = directory.file("readme.txt");
        assert_eq!(resolve(&text).unwrap_err(), "unsupported_file");
        let missing = directory.0.join("missing.exe");
        assert_eq!(
            resolve(missing.to_str().unwrap()).unwrap_err(),
            "file_not_found"
        );
        assert_eq!(resolve("relative.exe").unwrap_err(), "invalid_path");

        let document = directory.shortcut("document.lnk", &text, "");
        assert_eq!(
            resolve(&document).unwrap_err(),
            "shortcut_target_unsupported"
        );
        let gone = directory.file("gone.exe");
        let dangling = directory.shortcut("dangling.lnk", &gone, "");
        std::fs::remove_file(&gone).unwrap();
        assert_eq!(resolve(&dangling).unwrap_err(), "shortcut_target_not_found");
    }

    #[test]
    fn a_file_reached_through_a_link_is_registered_where_it_really_is() {
        let root = std::env::temp_dir().join(format!("primula-link-{}", uuid::Uuid::new_v4()));
        let real = root.join("real");
        let link = root.join("link");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("game.exe"), "").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &real])
            .output()
            .unwrap();
        assert!(made.status.success());
        let resolve = |folder: &Path| {
            super::resolve(folder.join("game.exe").to_str().unwrap())
                .unwrap()
                .executable_path
        };
        let (through_link, direct) = (resolve(&link), resolve(&real));
        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(through_link, direct);
        assert!(direct.ends_with(r"\real\game.exe") && !direct.starts_with(r"\\?\"));
    }
}
