use std::cmp::Ordering;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use windows_sys::Win32::Globalization::{
    CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringOrdinal,
};

use super::GameResult;

pub(super) fn compare_paths(left: &str, right: &str, failed: &AtomicBool) -> Ordering {
    let left_wide: Vec<u16> = left.encode_utf16().collect();
    let right_wide: Vec<u16> = right.encode_utf16().collect();
    compare_wide(&left_wide, &right_wide, failed)
}

fn compare_wide(left: &[u16], right: &[u16], failed: &AtomicBool) -> Ordering {
    if left.is_empty() || right.is_empty() {
        return left.cmp(right);
    }
    let result = unsafe {
        CompareStringOrdinal(
            left.as_ptr(),
            left.len() as i32,
            right.as_ptr(),
            right.len() as i32,
            1,
        )
    };
    match result {
        CSTR_LESS_THAN => Ordering::Less,
        CSTR_EQUAL => Ordering::Equal,
        CSTR_GREATER_THAN => Ordering::Greater,
        _ => {
            // SQLite collations cannot return an error; roll back the transaction afterwards.
            failed.store(true, AtomicOrdering::Relaxed);
            left.cmp(right)
        }
    }
}

#[derive(Default)]
pub(crate) struct ExecutableIndex {
    paths: Vec<(Vec<u16>, usize)>,
    names: Vec<(Vec<u16>, usize)>,
}

impl ExecutableIndex {
    pub(crate) fn new<'a>(paths: impl IntoIterator<Item = &'a str>) -> GameResult<Self> {
        let mut index = Self::default();
        for (position, path) in paths.into_iter().enumerate() {
            let name = Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("Registered executable path has no valid file name")?;
            index.names.push((name.encode_utf16().collect(), position));
            index
                .paths
                .push((normalize_path(path)?.encode_utf16().collect(), position));
        }
        let failed = AtomicBool::new(false);
        index
            .paths
            .sort_by(|left, right| compare_wide(&left.0, &right.0, &failed));
        index
            .names
            .sort_by(|left, right| compare_wide(&left.0, &right.0, &failed));
        check_comparison(&failed)?;
        Ok(index)
    }

    fn matching(entries: &[(Vec<u16>, usize)], value: &str) -> GameResult<Vec<usize>> {
        let value: Vec<u16> = value.encode_utf16().collect();
        let failed = AtomicBool::new(false);
        let start = entries
            .partition_point(|entry| compare_wide(&entry.0, &value, &failed) == Ordering::Less);
        let end = entries
            .partition_point(|entry| compare_wide(&entry.0, &value, &failed) != Ordering::Greater);
        check_comparison(&failed)?;
        Ok(entries[start..end].iter().map(|entry| entry.1).collect())
    }

    pub(crate) fn paths(&self, path: &str) -> GameResult<Vec<usize>> {
        if self.paths.is_empty() {
            return Ok(Vec::new());
        }
        Self::matching(&self.paths, &normalize_path(path)?)
    }

    pub(crate) fn names(&self, name: &str) -> GameResult<Vec<usize>> {
        Self::matching(&self.names, name)
    }
}

pub(super) fn normalize_path(path: &str) -> GameResult<String> {
    if path.contains('\0') {
        return Err("Executable path contains a null character".into());
    }
    let path = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(dos) = path.strip_prefix(r"\\?\") {
        dos.to_owned()
    } else {
        path.to_owned()
    };
    if !Path::new(&path).is_absolute() {
        return Err("Executable path must be absolute".into());
    }
    let normalized = std::path::absolute(path)?;
    Ok(normalized
        .to_str()
        .ok_or("Executable path is not valid Unicode")?
        .to_owned())
}

/// Whether the path lies below the directory, compared as Windows compares paths. A drive or share
/// root contains everything on it, so it is never treated as containing the path.
pub(super) fn path_in_directory(path: &str, directory: &str) -> GameResult<bool> {
    let mut directory = normalize_path(directory)?;
    if Path::new(&directory).parent().is_none() {
        return Ok(false);
    }
    if !directory.ends_with('\\') {
        directory.push('\\');
    }
    let directory: Vec<u16> = directory.encode_utf16().collect();
    let path: Vec<u16> = normalize_path(path)?.encode_utf16().collect();
    if path.len() <= directory.len() {
        return Ok(false);
    }
    let failed = AtomicBool::new(false);
    let inside = compare_wide(&path[..directory.len()], &directory, &failed) == Ordering::Equal;
    check_comparison(&failed)?;
    Ok(inside)
}

pub(super) fn check_comparison(flag: &AtomicBool) -> GameResult<()> {
    if flag.load(AtomicOrdering::Relaxed) {
        return Err("Windows path comparison failed".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::ExecutableIndex;

    #[test]
    fn executable_index_matches_windows_paths_and_same_names() {
        let index = ExecutableIndex::new([
            r"C:\Games\Å\game.exe",
            r"C:\Library\game.exe",
            r"C:\Games\other.exe",
        ])
        .unwrap();

        assert_eq!(index.names("GAME.EXE").unwrap(), vec![0, 1]);
        assert_eq!(
            index.paths(r"\\?\C:\games\å\sub\..\GAME.exe").unwrap(),
            vec![0]
        );
        assert!(index.paths(r"C:\Unregistered\game.exe").unwrap().is_empty());
        assert!(index.names("unrelated.exe").unwrap().is_empty());
    }

    #[test]
    fn executable_index_preserves_order_for_equivalent_paths() {
        let index = ExecutableIndex::new([r"C:\Games\game.exe", r"c:\games\GAME.exe"]).unwrap();
        assert_eq!(index.paths(r"C:\Games\game.exe").unwrap(), vec![0, 1]);
        assert!(ExecutableIndex::new(["relative.exe"]).is_err());
    }

    #[test]
    fn path_in_directory_compares_windows_paths_below_the_directory() {
        let inside = |path, directory| super::path_in_directory(path, directory).unwrap();
        assert!(inside(
            r"\\?\c:\games\Å\Binaries\Win64\game-Shipping.exe",
            r"C:\Games\å"
        ));
        assert!(inside(r"C:\Games\game\sub.exe", r"C:\Games\game\"));
        assert!(!inside(r"C:\Games\game2\sub.exe", r"C:\Games\game"));
        assert!(!inside(r"C:\Games\game", r"C:\Games\game"));
        assert!(!inside(r"C:\Games\..\Other\game.exe", r"C:\Games"));
        assert!(!inside(r"C:\Program Files\browser.exe", r"C:\"));
        assert!(!inside(r"\\server\share\game.exe", r"\\server\share"));
        assert!(super::path_in_directory("relative.exe", r"C:\Games").is_err());
    }
}
