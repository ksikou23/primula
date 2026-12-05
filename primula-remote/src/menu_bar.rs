//! The menu bar of the game window. Window capture covers only the client area, so the menu bar
//! is listed for the remote client, which asks for an item to be clicked. A menu it opens is then
//! shown and operated as a popup menu, while a command placed on the menu bar runs at once.

use serde::Serialize;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    UI::WindowsAndMessaging::{
        GetMenu, GetMenuItemCount, GetMenuItemRect, GetMenuState, GetMenuStringW, HMENU, IsMenu,
        MF_BYPOSITION, MF_DISABLED, MF_GRAYED, MF_POPUP, MF_SEPARATOR,
    },
};

const MAX_ITEMS: usize = 32;
const MAX_LABEL_CHARS: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct MenuBarItem {
    /// The item's text without mnemonics. Owner-drawn items have none.
    pub label: String,
    pub enabled: bool,
}

fn menu(game: usize) -> Option<HMENU> {
    let menu = unsafe { GetMenu(game as HWND) };
    (!menu.is_null() && unsafe { IsMenu(menu) } != 0).then_some(menu)
}

/// Removes mnemonic markers and the accelerator after a tab, as the menu bar shows the text.
fn display_label(text: &str) -> String {
    let text = text.split('\t').next().unwrap_or_default();
    let mut label = String::new();
    let mut chars = text.chars();
    while let Some(char) = chars.next() {
        if char == '&' {
            if let Some(next) = chars.next() {
                label.push(next);
            }
        } else {
            label.push(char);
        }
    }
    label.trim().chars().take(MAX_LABEL_CHARS).collect()
}

/// Returns the positions of the items other than separators, with whether each is enabled.
fn menu_items(menu: HMENU) -> impl Iterator<Item = (u32, bool)> {
    let count = unsafe { GetMenuItemCount(menu) };
    (0..count.clamp(0, MAX_ITEMS as i32) as u32).filter_map(move |position| {
        let state = unsafe { GetMenuState(menu, position, MF_BYPOSITION) };
        // For an item that opens a menu, the high byte holds the number of items in that menu,
        // which would otherwise read as flags such as MF_SEPARATOR.
        let flags = if state & MF_POPUP != 0 {
            state & 0xff
        } else {
            state
        };
        (state != u32::MAX && flags & MF_SEPARATOR == 0)
            .then_some((position, flags & (MF_DISABLED | MF_GRAYED) == 0))
    })
}

/// Lists the menu bar items, which open a menu or run a command. A game without a menu bar has
/// none.
pub(crate) fn items(game: usize) -> Vec<MenuBarItem> {
    let Some(menu) = menu(game) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for (index, enabled) in menu_items(menu) {
        let mut text = [0u16; 256];
        let length = unsafe {
            GetMenuStringW(
                menu,
                index,
                text.as_mut_ptr(),
                text.len() as i32,
                MF_BYPOSITION,
            )
        };
        items.push(MenuBarItem {
            label: display_label(&String::from_utf16_lossy(
                &text[..length.clamp(0, text.len() as i32) as usize],
            )),
            enabled,
        });
    }
    items
}

/// Returns the screen point at the center of the item at the position [`items`] lists it.
pub(crate) fn item_center(game: usize, listed_index: usize) -> Result<POINT, String> {
    let menu = menu(game).ok_or("menu_unavailable")?;
    let (index, enabled) = menu_items(menu)
        .nth(listed_index)
        .ok_or("menu_unavailable")?;
    let mut rect = RECT::default();
    if !enabled
        || unsafe { GetMenuItemRect(game as HWND, menu, index, &mut rect) } == 0
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return Err("menu_unavailable".to_owned());
    }
    Ok(POINT {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateMenu, CreatePopupMenu, CreateWindowExW, DestroyWindow, MF_OWNERDRAW,
        MF_STRING, SetMenu, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    #[test]
    fn labels_drop_mnemonics_and_accelerators() {
        assert_eq!(display_label("ファイル(&F)"), "ファイル(F)");
        assert_eq!(display_label("&Save\tCtrl+S"), "Save");
        assert_eq!(display_label("Load && Save"), "Load & Save");
        assert_eq!(display_label("&"), "");
        assert_eq!(
            display_label(&"a".repeat(100)).chars().count(),
            MAX_LABEL_CHARS
        );
    }

    #[test]
    fn lists_menu_bar_items_except_separators_and_locates_them() {
        let class = wide("STATIC");
        let game = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                class.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                -30000,
                -30000,
                400,
                300,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!game.is_null());
        assert!(items(game as usize).is_empty());
        let bar = unsafe { CreateMenu() };
        for (label, flags) in [("&File", 0), ("&Edit", MF_GRAYED), ("&System", 0)] {
            let popup = unsafe { CreatePopupMenu() };
            // Ten items set the bit of MF_SEPARATOR in the high byte of the item's state.
            for id in 1..=10 {
                unsafe { AppendMenuW(popup, MF_STRING, id, wide("Item").as_ptr()) };
            }
            unsafe {
                AppendMenuW(bar, MF_POPUP | flags, popup as usize, wide(label).as_ptr());
            }
        }
        unsafe {
            // Some engines place commands such as posting to social media on the menu bar.
            AppendMenuW(bar, MF_STRING, 2, wide("&Tweet").as_ptr());
            AppendMenuW(bar, MF_SEPARATOR, 0, ptr::null());
            // Owner-drawn items carry no text.
            AppendMenuW(
                bar,
                MF_POPUP | MF_OWNERDRAW,
                CreatePopupMenu() as usize,
                ptr::null(),
            );
            SetMenu(game, bar);
        }
        let listed = items(game as usize);
        assert_eq!(
            listed,
            [
                ("File", true),
                ("Edit", false),
                ("System", true),
                ("Tweet", true),
                ("", true),
            ]
            .map(|(label, enabled)| MenuBarItem {
                label: label.to_owned(),
                enabled,
            })
        );
        let file = item_center(game as usize, 0).unwrap();
        let system = item_center(game as usize, 2).unwrap();
        assert!(system.x > file.x);
        assert!(item_center(game as usize, 1).is_err());
        assert!(item_center(game as usize, 3).unwrap().x > system.x);
        assert!(item_center(game as usize, 5).is_err());
        unsafe { DestroyWindow(game) };
    }
}
