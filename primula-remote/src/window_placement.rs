//! Keeps the client area of a streamed window on the displays. Some programs do not draw the parts
//! of their window outside the displays, so Windows Graphics Capture streams garbage there. It is
//! also kept clear of the taskbar where it fits, since remote input is not sent to covered parts.

use std::error::Error;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromRect,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GUI_INMOVESIZE, GUITHREADINFO, GetClientRect, GetGUIThreadInfo, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsZoomed, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
};
use windows_sys::core::BOOL;

/// A program that keeps putting its window back is left where it put it after this many moves.
const MAX_ATTEMPTS: u8 = 3;

#[derive(Default)]
pub(crate) struct WindowPlacement {
    window: usize,
    /// The window bounds last checked, so that an unchanged window is not checked again.
    checked: Option<(i32, i32, i32, i32)>,
    attempts: u8,
}

impl WindowPlacement {
    /// Moves the window so that its client area is within the work area of a display, or on the
    /// display when it is larger than the work area. A client area larger than the display is
    /// aligned to the display's top-left corner and is not resized.
    pub(crate) fn keep_on_screen(&mut self, hwnd: usize) -> Result<(), Box<dyn Error>> {
        if self.window != hwnd {
            *self = Self {
                window: hwnd,
                ..Self::default()
            };
        }
        let window = hwnd as HWND;
        // A maximized window is placed by Windows, and one being dragged follows the user.
        if unsafe { IsIconic(window) } != 0 || unsafe { IsZoomed(window) } != 0 || moving(window) {
            return Ok(());
        }
        let bounds = window_rect(window)?;
        let key = (bounds.left, bounds.top, bounds.right, bounds.bottom);
        if self.checked == Some(key) {
            return Ok(());
        }
        self.checked = Some(key);
        let client = client_rect(window)?;
        if empty(&client) {
            return Ok(());
        }
        let Some((dx, dy)) = offset_onto(&client, &displays()?, &nearest_display(&client)?) else {
            self.attempts = 0;
            return Ok(());
        };
        if self.attempts >= MAX_ATTEMPTS {
            return Ok(());
        }
        self.attempts += 1;
        let moved = unsafe {
            SetWindowPos(
                window,
                std::ptr::null_mut(),
                bounds.left + dx,
                bounds.top + dy,
                0,
                0,
                // Does not wait for a game that is not responding, which would hold up the remote.
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
        };
        if moved == 0 {
            return Err(format!(
                "Failed to move the game window onto a display: {}",
                std::io::Error::last_os_error()
            )
            .into());
        }
        Ok(())
    }
}

fn moving(window: HWND) -> bool {
    let thread = unsafe { GetWindowThreadProcessId(window, std::ptr::null_mut()) };
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    thread != 0
        && unsafe { GetGUIThreadInfo(thread, &mut info) } != 0
        && info.flags & GUI_INMOVESIZE != 0
}

fn window_rect(window: HWND) -> Result<RECT, Box<dyn Error>> {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(window, &mut rect) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(rect)
}

fn client_rect(window: HWND) -> Result<RECT, Box<dyn Error>> {
    let mut rect = RECT::default();
    let mut origin = POINT::default();
    if unsafe { GetClientRect(window, &mut rect) } == 0
        || unsafe { ClientToScreen(window, &mut origin) } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(RECT {
        left: origin.x,
        top: origin.y,
        right: origin.x + rect.right,
        bottom: origin.y + rect.bottom,
    })
}

#[derive(Clone, Copy)]
struct Display {
    bounds: RECT,
    /// The bounds without the taskbar and docked toolbars.
    work: RECT,
}

fn display(monitor: HMONITOR) -> Result<Display, Box<dyn Error>> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return Err("Failed to read display bounds".into());
    }
    Ok(Display {
        bounds: info.rcMonitor,
        work: info.rcWork,
    })
}

/// The display that holds most of the client area, or the closest one.
fn nearest_display(client: &RECT) -> Result<Display, Box<dyn Error>> {
    display(unsafe { MonitorFromRect(client, MONITOR_DEFAULTTONEAREST) })
}

fn displays() -> Result<Vec<Display>, Box<dyn Error>> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let monitors = unsafe { &mut *(data as *mut Vec<HMONITOR>) };
        monitors.push(monitor);
        1
    }
    let mut handles = Vec::<HMONITOR>::new();
    if unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect),
            &mut handles as *mut Vec<HMONITOR> as LPARAM,
        )
    } == 0
    {
        return Err("Failed to enumerate displays".into());
    }
    handles.into_iter().map(display).collect()
}

fn empty(rect: &RECT) -> bool {
    rect.right <= rect.left || rect.bottom <= rect.top
}

fn area(rect: &RECT) -> i64 {
    if empty(rect) {
        0
    } else {
        i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top)
    }
}

fn intersection(a: &RECT, b: &RECT) -> RECT {
    RECT {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    }
}

/// Whether the areas, which do not overlap, cover all of the client area.
fn covered<'a>(client: &RECT, areas: impl Iterator<Item = &'a RECT>) -> bool {
    let visible: i64 = areas.map(|area_| area(&intersection(client, area_))).sum();
    visible >= area(client)
}

fn fits(client: &RECT, area: &RECT) -> bool {
    client.right - client.left <= area.right - area.left
        && client.bottom - client.top <= area.bottom - area.top
}

/// Returns how far to move a client area so that the taskbar does not cover it, since input is
/// not sent to covered positions, or so that it is on the displays when it is larger than the
/// work area of `target`. A client area larger than `target` keeps its top-left part on it.
fn offset_onto(client: &RECT, displays: &[Display], target: &Display) -> Option<(i32, i32)> {
    let area = if fits(client, &target.work) {
        if covered(client, displays.iter().map(|display| &display.work)) {
            return None;
        }
        &target.work
    } else {
        // Windows hides the taskbar for a foreground window that covers the display.
        if covered(client, displays.iter().map(|display| &display.bounds)) {
            return None;
        }
        &target.bounds
    };
    let shift = |start: i32, end: i32, min: i32, max: i32| {
        if start < min || end - start > max - min {
            min - start
        } else if end > max {
            max - end
        } else {
            0
        }
    };
    let dx = shift(client.left, client.right, area.left, area.right);
    let dy = shift(client.top, client.bottom, area.top, area.bottom);
    (dx != 0 || dy != 0).then_some((dx, dy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    /// A 1920x1080 display with a 40 pixel taskbar at the bottom.
    const PRIMARY: Display = Display {
        bounds: RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        },
        work: RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        },
    };

    fn without_taskbar(bounds: RECT) -> Display {
        Display {
            bounds,
            work: bounds,
        }
    }

    #[test]
    fn client_area_on_the_displays_stays() {
        assert_eq!(
            offset_onto(&rect(100, 100, 900, 700), &[PRIMARY], &PRIMARY),
            None
        );
        // A client area spanning two displays is entirely visible.
        let right = without_taskbar(rect(1920, 0, 3840, 1080));
        assert_eq!(
            offset_onto(&rect(1500, 100, 2300, 700), &[PRIMARY, right], &PRIMARY),
            None
        );
    }

    #[test]
    fn client_area_off_a_display_edge_moves_inside() {
        assert_eq!(
            offset_onto(&rect(-200, 100, 600, 700), &[PRIMARY], &PRIMARY),
            Some((200, 0))
        );
        assert_eq!(
            offset_onto(&rect(1500, 800, 2300, 1400), &[PRIMARY], &PRIMARY),
            Some((-380, -360))
        );
        assert_eq!(
            offset_onto(&rect(-32000, -32000, -31200, -31400), &[PRIMARY], &PRIMARY),
            Some((32000, 32000))
        );
    }

    #[test]
    fn client_area_partly_outside_mismatched_displays_moves_into_the_target() {
        let short = without_taskbar(rect(1920, 0, 3200, 720));
        assert_eq!(
            offset_onto(&rect(1500, 400, 2300, 1000), &[PRIMARY, short], &PRIMARY),
            Some((-380, 0))
        );
    }

    #[test]
    fn client_area_under_the_taskbar_moves_above_it() {
        assert_eq!(
            offset_onto(&rect(100, 500, 900, 1060), &[PRIMARY], &PRIMARY),
            Some((0, -20))
        );
        // The taskbar of another display is avoided as well.
        let right = Display {
            bounds: rect(1920, 0, 3840, 1080),
            work: rect(1920, 0, 3840, 1040),
        };
        assert_eq!(
            offset_onto(&rect(1500, 500, 2300, 1060), &[PRIMARY, right], &right),
            Some((420, -20))
        );
    }

    #[test]
    fn client_area_larger_than_the_work_area_may_cover_the_taskbar() {
        // A borderless fullscreen window covers the display, taskbar included.
        assert_eq!(
            offset_onto(&rect(0, 0, 1920, 1080), &[PRIMARY], &PRIMARY),
            None
        );
        assert_eq!(
            offset_onto(&rect(100, 30, 900, 1080), &[PRIMARY], &PRIMARY),
            None
        );
        assert_eq!(
            offset_onto(&rect(100, 30, 900, 1100), &[PRIMARY], &PRIMARY),
            Some((0, -20))
        );
    }

    #[test]
    fn client_area_larger_than_the_display_aligns_to_its_top_left() {
        assert_eq!(
            offset_onto(&rect(-50, 300, 2350, 1500), &[PRIMARY], &PRIMARY),
            Some((50, -300))
        );
        // Once aligned, a client area that can never fit is not moved again.
        assert_eq!(
            offset_onto(&rect(0, 0, 2400, 1300), &[PRIMARY], &PRIMARY),
            None
        );
    }

    #[test]
    fn window_partly_off_the_displays_is_moved_into_a_work_area() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        };
        crate::input::enable_dpi_awareness().unwrap();
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "Primula placement test\0".encode_utf16().collect();
        let display = nearest_display(&rect(0, 0, 1, 1)).unwrap();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                display.bounds.left - 30000,
                display.bounds.top + 10,
                320,
                240,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        let mut placement = WindowPlacement::default();
        placement.keep_on_screen(hwnd as usize).unwrap();
        let client = client_rect(hwnd).unwrap();
        let displays = displays().unwrap();
        unsafe { DestroyWindow(hwnd) };
        assert!(covered(
            &client,
            displays.iter().map(|display| &display.work)
        ));
    }
}
