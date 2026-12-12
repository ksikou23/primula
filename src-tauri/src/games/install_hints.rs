//! What an executable's path and its installation tell about the game: the titles to suggest
//! and search for, the brand that made it, and the DLsite product IDs it was downloaded as.
//!
//! An installer records the product's name and publisher among the programs Windows can
//! uninstall, which names the game far better than its executable, often named after its game
//! engine. Without an installer, the folder the game was copied to usually carries its name.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use crate::windows::{from_wide, to_wide};

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};

const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

#[derive(Debug, Default, PartialEq)]
pub(crate) struct InstallHints {
    /// Titles for the game, the most reliable first.
    pub(crate) titles: Vec<String>,
    /// Names that may be the brand that made the game.
    pub(crate) brands: Vec<String>,
    /// DLsite product IDs in the path, such as `RJ01234567`, in upper case.
    pub(crate) dlsite_ids: Vec<String>,
}

/// A program Windows can uninstall, as its installer recorded it.
#[derive(Debug, Default, Clone, PartialEq)]
struct UninstallEntry {
    name: String,
    publisher: String,
    install_location: String,
    display_icon: String,
    uninstall_string: String,
}

/// Reads the hints for an executable, including the programs Windows can uninstall.
pub(crate) fn read(executable_path: &str) -> InstallHints {
    hints(executable_path, &uninstall_entries())
}

fn hints(executable_path: &str, entries: &[UninstallEntry]) -> InstallHints {
    let folders = folders(executable_path);
    let mut hints = InstallHints {
        dlsite_ids: dlsite_ids(executable_path),
        ..InstallHints::default()
    };
    let title_dir = folders.title.as_ref().map(|(dir, _)| dir.as_str());
    if let Some(entry) = matching_entry(executable_path, title_dir, entries) {
        push_unique(&mut hints.titles, without_version(&entry.name));
        push_unique(&mut hints.brands, entry.publisher.trim());
    }
    if let Some((_, name)) = &folders.title {
        push_unique(&mut hints.titles, &folder_title(name));
        // Tags that are a date or an ID name no brand.
        for tag in leading_tags(name).0 {
            if !tag.chars().all(|c| c.is_ascii_digit()) && dlsite_ids(tag).is_empty() {
                push_unique(&mut hints.brands, tag);
            }
        }
    }
    if let Some(brand) = &folders.brand {
        push_unique(&mut hints.brands, brand);
    }
    hints
}

fn push_unique(values: &mut Vec<String>, value: &str) {
    let value = value.trim();
    if !value.is_empty() && !values.iter().any(|existing| existing == value) {
        values.push(value.to_owned());
    }
}

/// Folder names that do not name a game: those of Windows, of a game's own files, and of
/// libraries of games.
fn is_generic_folder(name: &str) -> bool {
    const NAMES: [&str; 31] = [
        "app",
        "apps",
        "bin",
        "bin32",
        "bin64",
        "data",
        "desktop",
        "documents",
        "downloads",
        "drive",
        "exe",
        "files",
        "game",
        "games",
        "image",
        "opt",
        "program",
        "program files",
        "program files (x86)",
        "programdata",
        "release",
        "sandbox",
        "system",
        "users",
        "win",
        "win32",
        "win64",
        "windows",
        "x64",
        "x86",
        "ゲーム",
    ];
    // Also in brackets, as in the `(files)` a download may keep its files in.
    let name = name
        .trim()
        .trim_matches(|c| "()[]（）［］".contains(c))
        .trim();
    let lower = name.to_lowercase();
    if name.is_empty() || NAMES.contains(&lower.as_str()) {
        return true;
    }
    // A drive letter, as in Sandboxie's `drive\C`, and an ID such as a store's product number.
    if name.chars().all(|c| c.is_ascii_digit()) || (name.len() == 1 && name.is_ascii()) {
        return true;
    }
    // Folders a few installers keep the executable in, such as `a01files`.
    lower.len() <= 10 && lower.is_ascii() && lower.ends_with("files")
}

#[derive(Debug, Default, PartialEq)]
struct Folders {
    /// The folder most likely named after the game: the nearest one with a name that is not
    /// generic. Its full path, in lower case, and its name.
    title: Option<(String, String)>,
    /// The folder holding that one, which often names the brand.
    brand: Option<String>,
}

fn folders(executable_path: &str) -> Folders {
    let path = executable_path.replace('/', "\\");
    let parts: Vec<&str> = path.split('\\').collect();
    // The last part is the executable, and the first the drive, which names nothing.
    let directories = parts.len().saturating_sub(1);
    for index in (1..directories).rev() {
        let name = parts[index];
        // A user's own folder is named after the user.
        if is_generic_folder(name) || parts[index - 1].eq_ignore_ascii_case("users") {
            continue;
        }
        let title = (parts[..=index].join("\\").to_lowercase(), name.to_owned());
        let brand = (index > 1)
            .then(|| parts[index - 1])
            .filter(|name| {
                !is_generic_folder(name) && !parts[index - 2].eq_ignore_ascii_case("users")
            })
            .map(str::to_owned);
        return Folders {
            title: Some(title),
            brand,
        };
    }
    Folders::default()
}

fn closing_bracket(open: char) -> Option<char> {
    match open {
        '[' => Some(']'),
        '(' => Some(')'),
        '【' => Some('】'),
        '（' => Some('）'),
        '［' => Some('］'),
        _ => None,
    }
}

/// The bracketed tags a folder name starts with, such as the release date and the brand in
/// `[250926] [ブランド] タイトル`, without their brackets, and the rest of the name.
fn leading_tags(name: &str) -> (Vec<&str>, &str) {
    let mut tags = Vec::new();
    let mut rest = name.trim_start();
    while let Some(open) = rest.chars().next()
        && let Some(close) = closing_bracket(open)
        && let Some(end) = rest.find(close)
    {
        tags.push(rest[open.len_utf8()..end].trim());
        rest = rest[end + close.len_utf8()..].trim_start();
    }
    (tags, rest)
}

/// A folder name as a title: without the bracketed tags it starts with, DLsite product IDs, and
/// the `(files)` some downloads end with.
fn folder_title(name: &str) -> String {
    let mut title = leading_tags(name).1.trim_end();
    if let Some(before) = title.strip_suffix("(files)") {
        title = before.trim_end();
    }
    let mut result = String::new();
    let mut last = 0;
    for (start, end) in dlsite_id_ranges(title) {
        result.push_str(&title[last..start]);
        last = end;
    }
    result.push_str(&title[last..]);
    result.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where DLsite product IDs are in the text: `RJ` or `VJ` and 6 or 8 digits, standing on their
/// own.
fn dlsite_id_ranges(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut index = 0;
    while index + 2 <= bytes.len() {
        let prefix = [
            bytes[index].to_ascii_uppercase(),
            bytes[index + 1].to_ascii_uppercase(),
        ];
        let starts_alone = index == 0 || !bytes[index - 1].is_ascii_alphanumeric();
        if starts_alone && (prefix == *b"RJ" || prefix == *b"VJ") {
            let digits = bytes[index + 2..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            let end = index + 2 + digits;
            let ends_alone = bytes
                .get(end)
                .is_none_or(|byte| !byte.is_ascii_alphabetic());
            if (digits == 6 || digits == 8) && ends_alone {
                ranges.push((index, end));
                index = end;
                continue;
            }
        }
        index += 1;
    }
    ranges
}

fn dlsite_ids(path: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for (start, end) in dlsite_id_ranges(path) {
        push_unique(&mut ids, &path[start..end].to_ascii_uppercase());
    }
    ids
}

/// A product's name without the version its installer added, as in `タイトル 1.0.0` or
/// `タイトル バージョン 1.00`.
pub(super) fn without_version(name: &str) -> &str {
    let is_version = |word: &str| {
        let lower = word.to_lowercase();
        let number = ["version", "ver.", "ver", "v"]
            .iter()
            .find_map(|prefix| lower.strip_prefix(prefix))
            .unwrap_or(&lower);
        // A bare `v` and a number may be part of the name, as may a number on its own.
        let prefixed = lower.starts_with("ver");
        !number.is_empty()
            && number.chars().all(|c| c.is_ascii_digit() || c == '.')
            && number.starts_with(|c: char| c.is_ascii_digit())
            && (prefixed || number.contains('.'))
    };
    let mut name = name.trim();
    let Some((before, last)) = name.rsplit_once(char::is_whitespace) else {
        return name;
    };
    // Some brands write a version that adds to the first release as `Ver1.00＋α`.
    let last = last
        .strip_suffix("＋α")
        .or_else(|| last.strip_suffix("+α"))
        .unwrap_or(last);
    if !is_version(last) {
        return name;
    }
    name = before.trim_end();
    if let Some((before, word)) = name.rsplit_once(char::is_whitespace)
        && ["バージョン", "version", "ver", "ver."]
            .contains(&word.trim_end_matches(':').to_lowercase().as_str())
    {
        name = before.trim_end();
    }
    name
}

/// A path as compared: in lower case, with backslashes, and without quotes, an icon index or a
/// closing backslash.
fn comparable_path(path: &str) -> String {
    let mut path = path.trim().trim_matches('"').trim();
    if let Some((file, index)) = path.rsplit_once(',')
        && index
            .trim()
            .trim_start_matches('-')
            .chars()
            .all(|c| c.is_ascii_digit())
    {
        path = file.trim().trim_matches('"');
    }
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// The program an uninstall command runs.
fn command_program(command: &str) -> &str {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split('"').next().unwrap_or_default();
    }
    let end = command
        .as_bytes()
        .windows(4)
        .position(|window| window.eq_ignore_ascii_case(b".exe"));
    match end {
        Some(end) => &command[..end + ".exe".len()],
        None => command,
    }
}

fn parent(path: &str) -> Option<&str> {
    path.rsplit_once('\\')
        .map(|(parent, _)| parent)
        .filter(|parent| !parent.is_empty())
}

/// The program installed with the executable. An entry whose icon is the executable is the one;
/// otherwise the entry whose folder holds the executable, nearest to it, as long as that folder
/// is no higher than the one named after the game: a folder higher up may hold other games too.
/// Several entries for the same folder give no answer.
fn matching_entry<'a>(
    executable_path: &str,
    title_dir: Option<&str>,
    entries: &'a [UninstallEntry],
) -> Option<&'a UninstallEntry> {
    let executable = comparable_path(executable_path);
    let executable_dir = parent(&executable)?;
    let only = |found: Vec<&'a UninstallEntry>| match found.as_slice() {
        [entry] => Some(*entry),
        [first, rest @ ..] if rest.iter().all(|entry| entry.name == first.name) => Some(*first),
        _ => None,
    };
    let by_icon: Vec<_> = entries
        .iter()
        .filter(|entry| comparable_path(&entry.display_icon) == executable)
        .collect();
    if !by_icon.is_empty() {
        return only(by_icon);
    }
    let lowest = title_dir.unwrap_or(executable_dir).len();
    let holds = |dir: &str| {
        dir.len() >= lowest
            && (executable_dir == dir
                || executable_dir
                    .strip_prefix(dir)
                    .is_some_and(|rest| rest.starts_with('\\')))
    };
    let depth = |entry: &UninstallEntry| {
        let icon = comparable_path(&entry.display_icon);
        let program = comparable_path(command_program(&entry.uninstall_string));
        [
            Some(comparable_path(&entry.install_location)),
            icon.ends_with(".exe")
                .then(|| parent(&icon).map(str::to_owned))
                .flatten(),
            program
                .ends_with(".exe")
                .then(|| parent(&program).map(str::to_owned))
                .flatten(),
        ]
        .into_iter()
        .flatten()
        .filter(|dir| !dir.is_empty() && holds(dir))
        .map(|dir| dir.len())
        .max()
    };
    let found: Vec<_> = entries
        .iter()
        .filter_map(|entry| Some((depth(entry)?, entry)))
        .collect();
    let deepest = found.iter().map(|(depth, _)| *depth).max()?;
    only(
        found
            .into_iter()
            .filter(|(depth, _)| *depth == deepest)
            .map(|(_, entry)| entry)
            .collect(),
    )
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

fn open_key(root: HKEY, path: &str, view: u32) -> Option<Key> {
    let mut key: HKEY = null_mut();
    let path = to_wide(path);
    let result = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ | view, &mut key) };
    (result == ERROR_SUCCESS).then(|| Key(key))
}

fn subkey_names(key: &Key) -> Vec<String> {
    let mut names = Vec::new();
    let mut buffer = vec![0u16; 256];
    for index in 0.. {
        let mut length = buffer.len() as u32;
        let result = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                buffer.as_mut_ptr(),
                &mut length,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        match result {
            ERROR_SUCCESS => names.push(String::from_utf16_lossy(&buffer[..length as usize])),
            ERROR_NO_MORE_ITEMS => break,
            // Key names are at most 255 characters, so a longer one is not a key to read.
            ERROR_MORE_DATA => continue,
            _ => break,
        }
    }
    names
}

fn string_value(key: &Key, subkey: &[u16], name: &str) -> String {
    let name = to_wide(name);
    let mut size = 0u32;
    let flags = RRF_RT_REG_SZ;
    let result = unsafe {
        RegGetValueW(
            key.0,
            subkey.as_ptr(),
            name.as_ptr(),
            flags,
            null_mut(),
            null_mut(),
            &mut size,
        )
    };
    if result != ERROR_SUCCESS || size == 0 || size > 65_536 {
        return String::new();
    }
    let mut buffer = vec![0u16; size as usize / 2 + 1];
    let result = unsafe {
        RegGetValueW(
            key.0,
            subkey.as_ptr(),
            name.as_ptr(),
            flags,
            null_mut(),
            buffer.as_mut_ptr().cast::<c_void>(),
            &mut size,
        )
    };
    if result != ERROR_SUCCESS {
        return String::new();
    }
    from_wide(&buffer)
}

/// The programs Windows can uninstall, for every user and for this one, both 64-bit and 32-bit.
fn uninstall_entries() -> Vec<UninstallEntry> {
    let mut entries = Vec::new();
    for (root, view) in [
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, 0),
    ] {
        let Some(key) = open_key(root, UNINSTALL_KEY, view) else {
            continue;
        };
        for subkey in subkey_names(&key) {
            let subkey = to_wide(&subkey);
            let entry = UninstallEntry {
                name: string_value(&key, &subkey, "DisplayName"),
                publisher: string_value(&key, &subkey, "Publisher"),
                install_location: string_value(&key, &subkey, "InstallLocation"),
                display_icon: string_value(&key, &subkey, "DisplayIcon"),
                uninstall_string: string_value(&key, &subkey, "UninstallString"),
            };
            if !entry.name.trim().is_empty() && !entries.contains(&entry) {
                entries.push(entry);
            }
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(
        name: &str,
        publisher: &str,
        location: &str,
        icon: &str,
        uninstall: &str,
    ) -> UninstallEntry {
        UninstallEntry {
            name: name.into(),
            publisher: publisher.into(),
            install_location: location.into(),
            display_icon: icon.into(),
            uninstall_string: uninstall.into(),
        }
    }

    #[test]
    fn title_and_brand_folders_skip_generic_names() {
        let folder = |path: &str| {
            let folders = folders(path);
            (folders.title.map(|(_, name)| name), folders.brand)
        };
        assert_eq!(
            folder(r"C:\Games\Maker\title\title.exe"),
            (Some("title".into()), Some("Maker".into()))
        );
        assert_eq!(
            folder(r"C:\Program Files (x86)\Maker Soft\ゲーム名\a01files\game.exe"),
            (Some("ゲーム名".into()), Some("Maker Soft".into()))
        );
        assert_eq!(
            folder(r"C:\Games\ゲーム名\engine.exe"),
            (Some("ゲーム名".into()), None)
        );
        assert_eq!(
            folder(r"C:\Sandbox\user\box\drive\C\opt\short\game.exe"),
            (Some("short".into()), None)
        );
        assert_eq!(folder(r"C:\Users\user\Desktop\game.exe"), (None, None));
        assert_eq!(folder(r"C:\Games\data\game.exe"), (None, None));
        assert_eq!(folder(r"C:\game.exe"), (None, None));
        assert_eq!(
            folders(r"C:\Games\Maker\Title\title.exe")
                .title
                .map(|(dir, _)| dir),
            Some(r"c:\games\maker\title".into())
        );
    }

    #[test]
    fn folder_titles_leave_out_tags_ids_and_files() {
        assert_eq!(
            folder_title("(18禁ゲーム) [200101] [ブランド] タイトル ～副題～"),
            "タイトル ～副題～"
        );
        assert_eq!(
            folder_title("[200101][1234567][ブランド＋1] タイトル DL版 (files)"),
            "タイトル DL版"
        );
        assert_eq!(folder_title("RJ01234567 Title"), "Title");
        assert_eq!(folder_title("タイトル［弐］"), "タイトル［弐］");
        assert_eq!(folder_title("[only tags]"), "");
        assert_eq!(
            leading_tags("(18禁ゲーム) [200101] [ブランド] タイトル"),
            (vec!["18禁ゲーム", "200101", "ブランド"], "タイトル")
        );
    }

    #[test]
    fn dlsite_ids_stand_on_their_own() {
        assert_eq!(
            dlsite_ids(r"C:\Downloads\RJ01234567\Game-1.0-win\Game.exe"),
            ["RJ01234567"]
        );
        assert_eq!(
            dlsite_ids(r"C:\[vj012345] Game\rj123456_game.exe"),
            ["VJ012345", "RJ123456"]
        );
        assert!(dlsite_ids(r"C:\PROJ0123456\RJ1234567\RJ123456789\XRJ123456\a.exe").is_empty());
        assert_eq!(dlsite_ids(r"C:\RJ123456\RJ123456\a.exe"), ["RJ123456"]);
    }

    #[test]
    fn product_names_leave_out_versions() {
        for (name, expected) in [
            ("タイトル　1.0.0", "タイトル"),
            ("タイトル バージョン 1.00", "タイトル"),
            ("タイトル～副題～ 1.0.0", "タイトル～副題～"),
            ("Title Ver1.00", "Title"),
            ("Title Ver1.00＋α", "Title"),
            ("Title Ver1.00+α", "Title"),
            ("Title＋α", "Title＋α"),
            ("Title ver. 2", "Title ver. 2"),
            ("Title v2", "Title v2"),
            ("Title v2.1", "Title"),
            ("タイトル ", "タイトル"),
            ("タイトル2", "タイトル2"),
            ("Title 2", "Title 2"),
            ("1.0.0", "1.0.0"),
        ] {
            assert_eq!(without_version(name), expected, "{name}");
        }
    }

    #[test]
    fn entries_are_matched_by_icon_then_by_the_nearest_folder() {
        let entries = [
            entry(
                "ゲームA",
                "ブランド",
                r"C:\Games\Brand\",
                r"C:\Games\Brand\ゲームA\a.exe",
                r#""C:\Games\Brand\unins000.exe""#,
            ),
            entry(
                "ゲームB",
                "ブランド",
                r"C:\Games\Brand\",
                r"C:\Games\Brand\ゲームB\b.exe",
                r#""C:\Games\Brand\unins001.exe""#,
            ),
            entry(
                "ゲームC",
                "Maker",
                r"C:\Games\Maker\title\",
                r"C:\Games\Maker\title\title.exe",
                r"C:\Games\Maker\title\inst.exe",
            ),
            entry(
                "ゲームD",
                "メーカー",
                r"C:\Program Files (x86)\Maker Soft\ゲームD\",
                "",
                "MsiExec.exe /X{00000000-0000-0000-0000-000000000000}",
            ),
            entry("ゲームE", "", "", "", r"C:\Games\ゲームE\uninst64.exe"),
            entry("Games", "", r"C:\Games\", "", ""),
        ];
        let name = |path: &str| {
            let folders = folders(path);
            let title_dir = folders.title.as_ref().map(|(dir, _)| dir.as_str());
            matching_entry(path, title_dir, &entries).map(|entry| entry.name.as_str())
        };
        assert_eq!(name(r"C:\Games\Brand\ゲームB\b.exe"), Some("ゲームB"));
        assert_eq!(name(r"c:\games\maker\title\title.exe"), Some("ゲームC"));
        assert_eq!(
            name(r"C:\Program Files (x86)\Maker Soft\ゲームD\a01files\game.exe"),
            Some("ゲームD")
        );
        assert_eq!(name(r"C:\Games\ゲームE\engine.exe"), Some("ゲームE"));
        // A folder holding several games, and an installer for many, name none of them.
        assert_eq!(name(r"C:\Games\Brand\ゲームF\game.exe"), None);
        assert_eq!(name(r"C:\Games\Other\game.exe"), None);
    }

    #[test]
    fn hints_put_the_installed_product_first() {
        let entries = [entry(
            "製品名 1.0.0",
            "Maker",
            r"C:\Games\Maker\title\",
            r"C:\Games\Maker\title\title.exe",
            "",
        )];
        assert_eq!(
            hints(r"C:\Games\Maker\title\title.exe", &entries),
            InstallHints {
                titles: vec!["製品名".into(), "title".into()],
                brands: vec!["Maker".into()],
                dlsite_ids: Vec::new(),
            }
        );
        assert_eq!(
            hints(
                r"C:\Games\[RJ01234567] [200101] [Brand] Title\(files)\game.exe",
                &entries
            ),
            InstallHints {
                titles: vec!["Title".into()],
                brands: vec!["Brand".into()],
                dlsite_ids: vec!["RJ01234567".into()],
            }
        );
    }

    #[test]
    #[ignore = "reads this computer's installed programs"]
    fn installed_programs_are_readable() {
        assert!(!uninstall_entries().is_empty());
    }
}
