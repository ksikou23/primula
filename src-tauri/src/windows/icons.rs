use std::io;
use std::path::Path;
use std::ptr;
use std::slice;

use windows_sys::Win32::Foundation::{
    ERROR_RESOURCE_DATA_NOT_FOUND, ERROR_RESOURCE_TYPE_NOT_FOUND, FreeLibrary, HMODULE, HRSRC,
};
use windows_sys::Win32::System::LibraryLoader::{
    EnumResourceNamesW, FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE,
    LoadLibraryExW, LoadResource, LockResource, SizeofResource,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{RT_GROUP_ICON, RT_ICON};
use windows_sys::core::{BOOL, PCWSTR};

const MAX_ICON_BYTES: usize = 4 * 1024 * 1024;
const ICON_SIZE: u16 = 32;

struct ResourceModule(HMODULE);

struct IconGroupSearch {
    resource: HRSRC,
    error: Option<io::Error>,
}

impl Drop for ResourceModule {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}

unsafe extern "system" fn first_icon_group(
    module: HMODULE,
    resource_type: PCWSTR,
    name: PCWSTR,
    result: isize,
) -> BOOL {
    let resource = unsafe { FindResourceW(module, name, resource_type) };
    let error = if resource.is_null() {
        Some(io::Error::last_os_error())
    } else {
        None
    };
    unsafe {
        *(result as *mut IconGroupSearch) = IconGroupSearch { resource, error };
    }
    0
}

fn resource_bytes(module: HMODULE, resource: HRSRC) -> io::Result<Vec<u8>> {
    let size = unsafe { SizeofResource(module, resource) } as usize;
    if size == 0 || size > MAX_ICON_BYTES {
        return Err(io::Error::other("Icon resource has an invalid size"));
    }
    let data = unsafe { LoadResource(module, resource) };
    if data.is_null() {
        return Err(io::Error::last_os_error());
    }
    let data = unsafe { LockResource(data) };
    if data.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec())
}

fn choose_icon_entry(group: &[u8], target_size: u16) -> io::Result<&[u8]> {
    if group.len() < 6 || group[..4] != [0, 0, 1, 0] {
        return Err(io::Error::other("Invalid icon group"));
    }
    let count = u16::from_le_bytes([group[4], group[5]]) as usize;
    let entries = group
        .get(6..6 + count * 14)
        .ok_or_else(|| io::Error::other("Truncated icon group"))?;
    entries
        .chunks_exact(14)
        .min_by_key(|entry| {
            let width = if entry[0] == 0 { 256 } else { entry[0] as u16 };
            let height = if entry[1] == 0 { 256 } else { entry[1] as u16 };
            let depth = u16::from_le_bytes([entry[6], entry[7]]);
            (
                width < target_size || height < target_size,
                width.abs_diff(target_size) + height.abs_diff(target_size),
                std::cmp::Reverse(depth),
            )
        })
        .ok_or_else(|| io::Error::other("Icon group is empty"))
}

pub(super) fn executable_icon(path: &str) -> io::Result<Option<Vec<u8>>> {
    read_executable_icon(path, ICON_SIZE)
}

pub(crate) fn executable_icon_at_size(path: &str, target_size: u16) -> io::Result<Vec<u8>> {
    read_executable_icon(path, target_size)?
        .ok_or_else(|| io::Error::other("Executable has no accessible icon group"))
}

fn read_executable_icon(path: &str, target_size: u16) -> io::Result<Option<Vec<u8>>> {
    if path.contains('\0') || !Path::new(path).is_absolute() {
        return Err(io::Error::other("Invalid executable path"));
    }
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let module = unsafe {
        LoadLibraryExW(
            wide.as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        )
    };
    if module.is_null() {
        return Err(io::Error::last_os_error());
    }
    let module = ResourceModule(module);
    let mut group = IconGroupSearch {
        resource: ptr::null_mut(),
        error: None,
    };
    let enumerated = unsafe {
        EnumResourceNamesW(
            module.0,
            RT_GROUP_ICON,
            Some(first_icon_group),
            (&mut group as *mut IconGroupSearch) as isize,
        )
    };
    let enumeration_error = if enumerated == 0 {
        Some(io::Error::last_os_error())
    } else {
        None
    };
    if let Some(error) = group.error {
        return Err(error);
    }
    if group.resource.is_null() {
        if let Some(error) = enumeration_error {
            return match error.raw_os_error() {
                Some(code)
                    if code == ERROR_RESOURCE_TYPE_NOT_FOUND as i32
                        || code == ERROR_RESOURCE_DATA_NOT_FOUND as i32 =>
                {
                    Ok(None)
                }
                _ => Err(error),
            };
        }
        return Err(io::Error::other(
            "Icon group enumeration returned no result",
        ));
    }
    let group = resource_bytes(module.0, group.resource)?;
    let entry = choose_icon_entry(&group, target_size)?;
    let resource_id = u16::from_le_bytes([entry[12], entry[13]]);
    let icon_resource = unsafe { FindResourceW(module.0, resource_id as usize as PCWSTR, RT_ICON) };
    if icon_resource.is_null() {
        return Err(io::Error::last_os_error());
    }
    let icon = resource_bytes(module.0, icon_resource)?;
    let mut ico = Vec::with_capacity(22 + icon.len());
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.extend_from_slice(&entry[..8]);
    ico.extend_from_slice(&(icon.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22_u32.to_le_bytes());
    ico.extend_from_slice(&icon);
    Ok(Some(ico))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_an_icon_from_windows_explorer() {
        let path = Path::new(&std::env::var_os("WINDIR").unwrap()).join("explorer.exe");
        let icon = executable_icon(path.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(&icon[..6], &[0, 0, 1, 0, 1, 0]);
        let offset = u32::from_le_bytes(icon[18..22].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(icon[14..18].try_into().unwrap()) as usize;
        assert_eq!(offset, 22);
        assert_eq!(offset + size, icon.len());
        assert!(size > 0);
    }

    #[test]
    fn reports_missing_icon_groups_without_hiding_file_errors() {
        let path = Path::new(&std::env::var_os("WINDIR").unwrap()).join("System32\\kernel32.dll");
        assert!(executable_icon(path.to_str().unwrap()).unwrap().is_none());
        let missing =
            std::env::temp_dir().join(format!("primula-no-file-{}.exe", uuid::Uuid::new_v4()));
        assert!(executable_icon(missing.to_str().unwrap()).is_err());
    }

    #[test]
    fn rejects_missing_or_invalid_icon_groups() {
        assert!(choose_icon_entry(&[], ICON_SIZE).is_err());
        assert!(choose_icon_entry(&[0, 0, 1, 0, 0, 0], ICON_SIZE).is_err());
        assert!(choose_icon_entry(&[0, 0, 1, 0, 1, 0], ICON_SIZE).is_err());
        assert!(executable_icon("relative.exe").is_err());
    }

    #[test]
    fn selects_matching_size_and_highest_color_depth() {
        let mut group = vec![0, 0, 1, 0, 4, 0];
        for (size, depth, id) in [(16, 32, 1), (32, 8, 2), (32, 32, 3), (0, 32, 4)] {
            group.extend_from_slice(&[size, size, 0, 0, 1, 0, depth, 0, 0, 0, 0, 0, id, 0]);
        }
        assert_eq!(choose_icon_entry(&group, ICON_SIZE).unwrap()[12], 3);
        assert_eq!(choose_icon_entry(&group, 256).unwrap()[12], 4);
    }
}
