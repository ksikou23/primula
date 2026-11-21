use std::cmp::Ordering;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use windows_sys::Win32::Globalization::{
    CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringOrdinal,
};

use super::GameResult;

pub(super) fn compare_paths(left: &str, right: &str, failed: &AtomicBool) -> Ordering {
    if left.is_empty() || right.is_empty() {
        return left.cmp(right);
    }
    let left_wide: Vec<u16> = left.encode_utf16().collect();
    let right_wide: Vec<u16> = right.encode_utf16().collect();
    let result = unsafe {
        CompareStringOrdinal(
            left_wide.as_ptr(),
            left_wide.len() as i32,
            right_wide.as_ptr(),
            right_wide.len() as i32,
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

pub(super) fn check_comparison(flag: &AtomicBool) -> GameResult<()> {
    if flag.load(AtomicOrdering::Relaxed) {
        return Err("Windows path comparison failed".into());
    }
    Ok(())
}
