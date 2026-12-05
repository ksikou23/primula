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
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GdiFlush, SelectObject,
    },
    Storage::Xps::{PW_CLIENTONLY, PrintWindow},
    UI::Input::KeyboardAndMouse::IsWindowEnabled,
    UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_STYLE, GetClassNameW, GetClientRect, GetWindow,
        GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_CAPTION,
        WS_CHILD,
    },
};

const MAX_DIMENSION: i32 = 2048;
const MAX_ENCODED_BYTES: usize = 60_000;
// A hung PrintWindow must not start another capture worker.
static CAPTURING: AtomicBool = AtomicBool::new(false);

struct Search {
    game: HWND,
    /// The game and the windows that own it. Delphi's VCL makes modal forms siblings of the
    /// main form, owned by the hidden application window.
    owners: Vec<HWND>,
    pid: u32,
    matches: Vec<usize>,
}

/// Standard dialogs use the `#32770` class, while frameworks such as Delphi's VCL create
/// modal forms with their own classes. A caption distinguishes those from tooltips and menus.
fn dialog_like(hwnd: HWND) -> bool {
    let mut class = [0u16; 64];
    let length = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    if length > 0 && String::from_utf16_lossy(&class[..length as usize]) == "#32770" {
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

pub(crate) fn find(game: usize, pid: u32) -> Result<Option<usize>, String> {
    crate::capture::validate_window(game, pid).map_err(|error| error.to_string())?;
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
        [hwnd] => Ok(Some(*hwnd)),
        _ => Err("Multiple game dialogs are active".to_owned()),
    }
}

pub(crate) struct Frame {
    pub game: usize,
    pub hwnd: usize,
    pub pid: u32,
    pub view: u64,
    pub image: String,
}

pub(crate) struct Worker {
    request: mpsc::SyncSender<(usize, usize, u32, u64)>,
    pub frames: mpsc::Receiver<(u64, Result<Frame, String>)>,
}

impl Worker {
    pub fn new() -> Self {
        let (request, requests) = mpsc::sync_channel::<(usize, usize, u32, u64)>(1);
        let (results, frames) = mpsc::channel();
        thread::spawn(move || {
            while let Ok((game, hwnd, pid, view)) = requests.recv() {
                let result = if CAPTURING
                    .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                    .is_ok()
                {
                    let result = render(game, hwnd, pid, view);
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

    pub fn request(&self, game: usize, hwnd: usize, pid: u32, view: u64) -> Result<(), String> {
        self.request
            .try_send((game, hwnd, pid, view))
            .map_err(|error| format!("Failed to request dialog capture: {error}"))
    }
}

fn render(game: usize, hwnd: usize, pid: u32, view: u64) -> Result<Frame, String> {
    if find(game, pid)? != Some(hwnd) {
        return Err("Dialog changed before capture".to_owned());
    }
    let mut rect = RECT::default();
    if unsafe { GetClientRect(hwnd as HWND, &mut rect) } == 0 {
        return Err(format!(
            "Failed to inspect dialog: {}",
            io::Error::last_os_error()
        ));
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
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
    let printed = unsafe { PrintWindow(hwnd as HWND, dc, PW_CLIENTONLY) } != 0;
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
    if find(game, pid)? != Some(hwnd) {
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
        hwnd,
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
        assert_eq!(find(game.0 as usize, pid).unwrap(), Some(dialog.0 as usize));
        let frame = render(game.0 as usize, dialog.0 as usize, pid, 7).unwrap();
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
        assert_eq!(find(game.0 as usize, pid).unwrap(), Some(nested.0 as usize));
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
        assert_eq!(find(game.0 as usize, pid).unwrap(), Some(dialog.0 as usize));
    }
}
