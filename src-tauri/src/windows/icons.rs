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
        .as_chunks::<14>()
        .0
        .iter()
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
        .map(|entry| entry.as_slice())
        .ok_or_else(|| io::Error::other("Icon group is empty"))
}

fn build_ico(entry: &[u8], icon: &[u8]) -> Vec<u8> {
    let mut directory_entry = [0; 8];
    directory_entry.copy_from_slice(&entry[..8]);
    // Some executables have garbage in the group's planes and bit count, which decoders refuse.
    // An icon has one plane, and its bitmap says the bit count; 0 leaves it unspecified.
    directory_entry[4..6].copy_from_slice(&1_u16.to_le_bytes());
    if u16::from_le_bytes([directory_entry[6], directory_entry[7]]) > 32 {
        directory_entry[6..8].copy_from_slice(&0_u16.to_le_bytes());
    }

    // DIB icon heights include both the color bitmap and the AND mask.
    if let Some(header) = icon.get(..16) {
        let header_size = u32::from_le_bytes(header[..4].try_into().unwrap());
        let width = i32::from_le_bytes(header[4..8].try_into().unwrap());
        let height = i32::from_le_bytes(header[8..12].try_into().unwrap());
        let bit_count = u16::from_le_bytes(header[14..16].try_into().unwrap());
        if header_size >= 40
            && header_size as usize <= icon.len()
            && (1..=256).contains(&width)
            && (2..=512).contains(&height)
            && height % 2 == 0
        {
            directory_entry[0] = if width == 256 { 0 } else { width as u8 };
            directory_entry[1] = if height == 512 { 0 } else { (height / 2) as u8 };
            if bit_count <= 32 {
                directory_entry[6..8].copy_from_slice(&bit_count.to_le_bytes());
            }
        }
    }

    let mut ico = Vec::with_capacity(22 + icon.len());
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.extend_from_slice(&directory_entry);
    ico.extend_from_slice(&(icon.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22_u32.to_le_bytes());
    ico.extend_from_slice(icon);
    ico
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
    let wide = super::to_wide(path);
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
    Ok(Some(build_ico(entry, &icon)))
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
    #[ignore = "requires a process ID in PRIMULA_ICON_TEST_PID"]
    fn extracts_an_icon_from_test_executable() {
        let process_id = std::env::var("PRIMULA_ICON_TEST_PID")
            .unwrap()
            .parse()
            .unwrap();
        let path = crate::windows::executable_path(process_id).unwrap();
        let icon = executable_icon(&path)
            .unwrap()
            .expect("Executable has no icon");
        assert_eq!(&icon[..6], &[0, 0, 1, 0, 1, 0]);
        image::load_from_memory_with_format(&icon, image::ImageFormat::Ico).unwrap();
    }

    #[test]
    fn corrects_bitmap_dimensions_in_icon_directory() {
        let entry = [2, 4, 0, 0, 1, 0, 32, 0];
        let mut bitmap = vec![0; 40 + 16 + 8];
        bitmap[0..4].copy_from_slice(&40_u32.to_le_bytes());
        bitmap[4..8].copy_from_slice(&2_i32.to_le_bytes());
        bitmap[8..12].copy_from_slice(&4_i32.to_le_bytes());
        bitmap[12..14].copy_from_slice(&1_u16.to_le_bytes());
        bitmap[14..16].copy_from_slice(&32_u16.to_le_bytes());
        let ico = build_ico(&entry, &bitmap);
        assert_eq!(&ico[6..8], &[2, 2]);
        let image = image::load_from_memory_with_format(&ico, image::ImageFormat::Ico).unwrap();
        assert_eq!((image.width(), image.height()), (2, 2));
    }

    #[test]
    fn replaces_invalid_planes_and_bit_count_in_icon_directory() {
        let entry = [2, 2, 0, 0, 0x34, 0x12, 0x78, 0x56];
        let mut bitmap = vec![0; 40 + 16 + 8];
        bitmap[0..4].copy_from_slice(&40_u32.to_le_bytes());
        bitmap[4..8].copy_from_slice(&2_i32.to_le_bytes());
        bitmap[8..12].copy_from_slice(&4_i32.to_le_bytes());
        bitmap[12..14].copy_from_slice(&1_u16.to_le_bytes());
        bitmap[14..16].copy_from_slice(&32_u16.to_le_bytes());
        let ico = build_ico(&entry, &bitmap);
        assert_eq!(&ico[10..14], &[1, 0, 32, 0]);
        image::load_from_memory_with_format(&ico, image::ImageFormat::Ico).unwrap();

        let png_header = [137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13];
        let ico = build_ico(&entry, &png_header);
        assert_eq!(&ico[10..14], &[1, 0, 0, 0]);
    }

    #[test]
    fn preserves_directory_dimensions_for_png_icons() {
        let entry = [32, 32, 0, 0, 1, 0, 32, 0];
        let png_header = [137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13];
        let ico = build_ico(&entry, &png_header);
        assert_eq!(&ico[6..14], &entry);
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
