use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    io,
    mem::size_of,
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
        CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
        SRCCOPY, SelectObject,
    },
    Storage::Xps::{PW_CLIENTONLY, PrintWindow},
    UI::Input::KeyboardAndMouse::IsWindowEnabled,
    UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_STYLE, GetClassNameW, GetClientRect, GetWindow,
        GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        WS_CAPTION, WS_CHILD,
    },
};

const MAX_DIMENSION: i32 = 2048;
const MAX_ENCODED_BYTES: usize = 60_000;
// A hung PrintWindow must not start another capture worker.
static CAPTURING: AtomicBool = AtomicBool::new(false);

/// A screen area in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Region {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// What the remote view shows and operates instead of the game window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// A modal dialog window, or the game window itself.
    Window(usize),
    /// The game's open popup menus. Window capture leaves out these separate windows, which
    /// engines use for their menu bars and context menus.
    Menu(Region),
}

struct Search {
    game: HWND,
    /// The game and the windows that own it. Delphi's VCL makes modal forms siblings of the
    /// main form, owned by the hidden application window.
    owners: Vec<HWND>,
    pid: u32,
    matches: Vec<usize>,
}

fn has_class(hwnd: HWND, name: &str) -> bool {
    let mut class = [0u16; 64];
    let length = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    length > 0 && String::from_utf16_lossy(&class[..length as usize]) == name
}

/// Whether the window is a popup menu of the process. Popup menus use the `#32768` class.
pub(crate) fn menu_window(hwnd: HWND, pid: u32) -> bool {
    let mut owner_pid = 0;
    !hwnd.is_null()
        && unsafe { GetWindowThreadProcessId(hwnd, &mut owner_pid) } != 0
        && owner_pid == pid
        && unsafe { IsWindowVisible(hwnd) } != 0
        && has_class(hwnd, "#32768")
}

struct MenuSearch {
    pid: u32,
    region: Option<Region>,
}

unsafe extern "system" fn inspect_menu(hwnd: HWND, data: LPARAM) -> i32 {
    let search = unsafe { &mut *(data as *mut MenuSearch) };
    let mut rect = RECT::default();
    if !menu_window(hwnd, search.pid)
        || unsafe { GetWindowRect(hwnd, &mut rect) } == 0
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return 1;
    }
    // A submenu opens beside its parent, so the menus are shown together as one area.
    search.region = Some(match search.region {
        None => Region {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        },
        Some(region) => Region {
            left: region.left.min(rect.left),
            top: region.top.min(rect.top),
            right: region.right.max(rect.right),
            bottom: region.bottom.max(rect.bottom),
        },
    });
    1
}

fn find_menu(pid: u32) -> Result<Option<Region>, String> {
    let mut search = MenuSearch { pid, region: None };
    if unsafe { EnumWindows(Some(inspect_menu), &mut search as *mut MenuSearch as LPARAM) } == 0 {
        return Err(format!(
            "Failed to enumerate menu windows: {}",
            io::Error::last_os_error()
        ));
    }
    Ok(search.region)
}

/// Standard dialogs use the `#32770` class, while frameworks such as Delphi's VCL create
/// modal forms with their own classes. A caption distinguishes those from tooltips and menus.
fn dialog_like(hwnd: HWND) -> bool {
    if has_class(hwnd, "#32770") {
        return true;
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    style & WS_CAPTION == WS_CAPTION && style & WS_CHILD == 0
}

unsafe extern "system" fn inspect(hwnd: HWND, data: LPARAM) -> i32 {
    let search = unsafe { &mut *(data as *mut Search) };
    let mut pid = 0;
    if hwnd == search.game
        || unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0
        || pid != search.pid
        || unsafe { IsWindowVisible(hwnd) } == 0
        || unsafe { IsIconic(hwnd) } != 0
        || unsafe { IsWindowEnabled(hwnd) } == 0
        || !dialog_like(hwnd)
    {
        return 1;
    }
    let mut owner = unsafe { GetWindow(hwnd, GW_OWNER) };
    for _ in 0..16 {
        if owner.is_null() {
            break;
        }
        if search.owners.contains(&owner) {
            search.matches.push(hwnd as usize);
            break;
        }
        let mut owner_pid = 0;
        if unsafe { GetWindowThreadProcessId(owner, &mut owner_pid) } == 0
            || owner_pid != search.pid
        {
            break;
        }
        owner = unsafe { GetWindow(owner, GW_OWNER) };
    }
    1
}

/// Finds what the remote view should show instead of the game window. Open popup menus come
/// first, since a menu opened from a dialog belongs in front of it.
pub(crate) fn find(game: usize, pid: u32) -> Result<Option<Source>, String> {
    crate::capture::validate_window(game, pid).map_err(|error| error.to_string())?;
    if let Some(region) = find_menu(pid)? {
        return Ok(Some(Source::Menu(region)));
    }
    if unsafe { IsWindowEnabled(game as HWND) } != 0 {
        return Ok(None);
    }
    let mut owners = vec![game as HWND];
    let mut owner = unsafe { GetWindow(game as HWND, GW_OWNER) };
    while !owner.is_null() && owners.len() < 16 {
        let mut owner_pid = 0;
        if unsafe { GetWindowThreadProcessId(owner, &mut owner_pid) } == 0 || owner_pid != pid {
            break;
        }
        owners.push(owner);
        owner = unsafe { GetWindow(owner, GW_OWNER) };
    }
    let mut search = Search {
        game: game as HWND,
        owners,
        pid,
        matches: Vec::new(),
    };
    if unsafe { EnumWindows(Some(inspect), &mut search as *mut Search as LPARAM) } == 0 {
        return Err(format!(
            "Failed to enumerate dialog windows: {}",
            io::Error::last_os_error()
        ));
    }
    match search.matches.as_slice() {
        [] => Err("The game has an unsupported or unavailable modal window".to_owned()),
        [hwnd] => Ok(Some(Source::Window(*hwnd))),
        _ => Err("Multiple game dialogs are active".to_owned()),
    }
}

pub(crate) struct Frame {
    pub game: usize,
    pub source: Source,
    pub pid: u32,
    pub view: u64,
    pub image: String,
}

pub(crate) struct Worker {
    request: mpsc::SyncSender<(usize, Source, u32, u64)>,
    pub frames: mpsc::Receiver<(u64, Result<Frame, String>)>,
}

impl Worker {
    pub fn new() -> Self {
        let (request, requests) = mpsc::sync_channel::<(usize, Source, u32, u64)>(1);
        let (results, frames) = mpsc::channel();
        thread::spawn(move || {
            while let Ok((game, source, pid, view)) = requests.recv() {
                let result = if CAPTURING
                    .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                    .is_ok()
                {
                    let result = render(game, source, pid, view);
                    CAPTURING.store(false, Ordering::Release);
                    result
                } else {
                    Err("Dialog capture is unavailable".to_owned())
                };
                if results.send((view, result)).is_err() {
                    break;
                }
            }
        });
        Self { request, frames }
    }

    pub fn request(&self, game: usize, source: Source, pid: u32, view: u64) -> Result<(), String> {
        self.request
            .try_send((game, source, pid, view))
            .map_err(|error| format!("Failed to request dialog capture: {error}"))
    }
}

fn render(game: usize, source: Source, pid: u32, view: u64) -> Result<Frame, String> {
    if find(game, pid)? != Some(source) {
        return Err("Dialog changed before capture".to_owned());
    }
    let (width, height) = match source {
        Source::Window(hwnd) => {
            let mut rect = RECT::default();
            if unsafe { GetClientRect(hwnd as HWND, &mut rect) } == 0 {
                return Err(format!(
                    "Failed to inspect dialog: {}",
                    io::Error::last_os_error()
                ));
            }
            (rect.right - rect.left, rect.bottom - rect.top)
        }
        Source::Menu(region) => (region.right - region.left, region.bottom - region.top),
    };
    if width <= 0 || height <= 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err("Dialog dimensions are unsupported".to_owned());
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = unsafe { CreateCompatibleDC(ptr::null_mut()) };
    if dc.is_null() {
        return Err("Failed to create dialog capture DC".to_owned());
    }
    let mut bits = ptr::null_mut();
    let bitmap =
        unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0) };
    if bitmap.is_null() || bits.is_null() {
        if !bitmap.is_null() {
            unsafe {
                DeleteObject(bitmap);
            }
        }
        unsafe { DeleteDC(dc) };
        return Err("Failed to create dialog bitmap".to_owned());
    }
    let old = unsafe { SelectObject(dc, bitmap) };
    if old.is_null() || old as isize == -1 {
        unsafe {
            DeleteObject(bitmap);
            DeleteDC(dc);
        }
        return Err("Failed to select dialog bitmap".to_owned());
    }
    let printed = match source {
        Source::Window(hwnd) => (unsafe { PrintWindow(hwnd as HWND, dc, PW_CLIENTONLY) }) != 0,
        // Menus are drawn by the system on top of other windows, so they are copied from the screen.
        Source::Menu(region) => {
            let screen = unsafe { GetDC(ptr::null_mut()) };
            if screen.is_null() {
                false
            } else {
                let copied = unsafe {
                    BitBlt(
                        dc,
                        0,
                        0,
                        width,
                        height,
                        screen,
                        region.left,
                        region.top,
                        SRCCOPY | CAPTUREBLT,
                    )
                } != 0;
                unsafe { ReleaseDC(ptr::null_mut(), screen) };
                copied
            }
        }
    };
    let flushed = unsafe { GdiFlush() } != 0;
    let bgra = unsafe {
        std::slice::from_raw_parts(bits as *const u8, width as usize * height as usize * 4)
    };
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for pixel in bgra.as_chunks::<4>().0 {
        rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
    }
    unsafe {
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
    }
    if !printed {
        return Err("Failed to render game dialog".to_owned());
    }
    if !flushed {
        return Err("Failed to flush dialog rendering".to_owned());
    }
    if rgb
        .as_chunks::<3>()
        .0
        .iter()
        .all(|pixel| pixel == &rgb[..3])
    {
        return Err("Dialog capture contains no visible detail".to_owned());
    }
    if find(game, pid)? != Some(source) {
        return Err("Dialog changed during capture".to_owned());
    }
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
        writer
            .write_image_data(&rgb)
            .map_err(|error| error.to_string())?;
    }
    let image = STANDARD.encode(png);
    if image.len() > MAX_ENCODED_BYTES {
        return Err("Dialog image is too large to send".to_owned());
    }
    Ok(Frame {
        game,
        source,
        pid,
        view,
        image,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::EnableWindow,
        WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
            WS_VISIBLE,
        },
    };

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    struct Window(HWND);
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                DestroyWindow(self.0);
            }
        }
    }

    fn window(class: &str, title: &str, style: u32, parent: HWND) -> Window {
        let position = if style & WS_CHILD != 0 { 10 } else { -30000 };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                wide(class).as_ptr(),
                wide(title).as_ptr(),
                style | WS_VISIBLE,
                position,
                position,
                300,
                120,
                parent,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(
            !hwnd.is_null(),
            "Failed to create test window: {}",
            io::Error::last_os_error()
        );
        Window(hwnd)
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn owned_dialog_detection_and_capture() {
        let game = window("STATIC", "game", WS_POPUP, ptr::null_mut());
        let pid = std::process::id();
        assert_eq!(find(game.0 as usize, pid).unwrap(), None);
        unsafe {
            EnableWindow(game.0, 0);
        }
        assert!(find(game.0 as usize, pid).is_err());
        let dialog = window("#32770", "dialog", WS_POPUP, game.0);
        let _child = window("STATIC", "confirmation", WS_CHILD, dialog.0);
        assert_eq!(
            find(game.0 as usize, pid).unwrap(),
            Some(Source::Window(dialog.0 as usize))
        );
        let frame = render(game.0 as usize, Source::Window(dialog.0 as usize), pid, 7).unwrap();
        assert_eq!(frame.view, 7);
        let png = STANDARD.decode(frame.image).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let reader = decoder.read_info().unwrap();
        assert_eq!((reader.info().width, reader.info().height), (300, 120));
        let other = window("#32770", "another", WS_POPUP, game.0);
        assert!(find(game.0 as usize, pid).is_err());
        drop(other);
        unsafe {
            EnableWindow(dialog.0, 0);
        }
        let nested = window("#32770", "nested", WS_POPUP, dialog.0);
        assert_eq!(
            find(game.0 as usize, pid).unwrap(),
            Some(Source::Window(nested.0 as usize))
        );
        drop(nested);
        drop(dialog);
        unsafe {
            EnableWindow(game.0, 1);
        }
        assert_eq!(find(game.0 as usize, pid).unwrap(), None);
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn sibling_form_owned_by_the_application_window_is_a_dialog() {
        // Delphi's VCL owns the main form and its modal forms by a hidden application window.
        let application = window("STATIC", "application", WS_POPUP, ptr::null_mut());
        let game = window("STATIC", "game", WS_POPUP, application.0);
        let pid = std::process::id();
        unsafe {
            EnableWindow(game.0, 0);
            EnableWindow(application.0, 0);
        }
        let popup = window("STATIC", "popup", WS_POPUP, application.0);
        assert!(find(game.0 as usize, pid).is_err());
        drop(popup);
        let dialog = window("STATIC", "exit", WS_POPUP | WS_CAPTION, application.0);
        assert_eq!(
            find(game.0 as usize, pid).unwrap(),
            Some(Source::Window(dialog.0 as usize))
        );
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn open_popup_menus_come_first_and_are_captured_from_the_screen() {
        use std::time::{Duration, Instant};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, MF_STRING, PostMessageW, TrackPopupMenu,
            WM_CANCELMODE,
        };
        let pid = std::process::id();
        let (opened, owner) = mpsc::channel();
        let menu_thread = thread::spawn(move || {
            let game = window("STATIC", "game", WS_POPUP, ptr::null_mut());
            let menu = unsafe { CreatePopupMenu() };
            for (id, label) in [(1, "Save"), (2, "Load"), (3, "Settings")] {
                unsafe { AppendMenuW(menu, MF_STRING, id, wide(label).as_ptr()) };
            }
            opened.send(game.0 as usize).unwrap();
            unsafe { TrackPopupMenu(menu, 0, 100, 100, 0, game.0, ptr::null()) };
            unsafe { DestroyMenu(menu) };
        });
        let game = owner.recv().unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let region = loop {
            if let Some(Source::Menu(region)) = find(game, pid).unwrap() {
                break region;
            }
            assert!(Instant::now() < deadline, "The popup menu did not open");
            thread::sleep(Duration::from_millis(20));
        };
        assert!(region.right > region.left && region.bottom > region.top);
        let frame = render(game, Source::Menu(region), pid, 3).unwrap();
        let png = STANDARD.decode(frame.image).unwrap();
        let reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        assert_eq!(
            (reader.info().width as i32, reader.info().height as i32),
            (region.right - region.left, region.bottom - region.top)
        );
        unsafe { PostMessageW(game as HWND, WM_CANCELMODE, 0, 0) };
        menu_thread.join().unwrap();
        assert_eq!(find_menu(pid).unwrap(), None);
    }
}
