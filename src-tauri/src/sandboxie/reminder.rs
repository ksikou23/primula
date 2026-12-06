//! The Sandboxie-Plus support reminder: a dialog (Qt class CSupportDialog)
//! that SandMan.exe shows now and then to users without a supporter
//! certificate. A program started in a sandbox while it is open does not
//! start, even once the dialog is continued, so a launch has to be repeated
//! after the dialog has closed.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_InvokePatternId, UIA_TextControlTypeId,
};

const DIALOG_CLASS: &str = "CSupportDialog";
const SANDMAN_EXECUTABLE: &str = "SandMan.exe";
/// Labels of the Continue button in the languages it has been seen in. The
/// buttons are placed in a random order and differ only in their labels.
const CONTINUE_LABELS: [&str; 2] = ["Continue", "続行"];
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_DIMENSION: i32 = 2048;
/// Leaves room for the rest of a remote response, which is limited to 64 KiB.
const MAX_IMAGE_DATA_URL: usize = 48_000;

#[derive(Debug)]
pub(crate) struct Reminder {
    pub(crate) window: usize,
    pub(crate) message: String,
    /// Whether the dialog has a Continue button that can be pressed.
    pub(crate) continuable: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ContinueOutcome {
    /// The dialog was continued and has closed, or was not open.
    Closed,
    /// The dialog has no Continue button that can be recognised.
    Unavailable,
}

/// Returns the open support reminder, if any.
pub(crate) fn find() -> Result<Option<Reminder>, String> {
    let _apartment = ComApartment::enter()?;
    let automation = automation()?;
    for window in sandman_windows()? {
        let Some(element) = dialog_element(&automation, window) else {
            continue;
        };
        let elements = descendants(&automation, &element)?;
        let continuable = continue_button(&elements).is_some();
        let message = elements
            .into_iter()
            .filter(|element| {
                unsafe { element.CurrentControlType() }
                    .is_ok_and(|control_type| control_type == UIA_TextControlTypeId)
            })
            .filter_map(|element| unsafe { element.CurrentName() }.ok())
            .map(|name| name.to_string().trim().to_owned())
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        return Ok(Some(Reminder {
            window,
            message,
            continuable,
        }));
    }
    Ok(None)
}

/// Whether the support reminder is open. A failure to tell is logged and
/// treated as closed, so that it never blocks a launch on its own.
pub(crate) fn is_open() -> bool {
    match find() {
        Ok(reminder) => reminder.is_some(),
        Err(error) => {
            eprintln!("Failed to look for the Sandboxie support reminder: {error}");
            false
        }
    }
}

/// Captures the reminder dialog as it appears on the screen, as a data URL.
pub(crate) fn capture(reminder: &Reminder) -> Result<String, String> {
    let (width, height, bgra) = render(reminder.window)?;
    let rgb = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0]])
        .collect::<Vec<_>>();
    let image = image::RgbImage::from_raw(width, height, rgb)
        .ok_or("The captured Sandboxie support reminder has an invalid size")?;
    let png = encode(&image, image::ImageFormat::Png, None)?;
    if png.len() <= MAX_IMAGE_DATA_URL {
        return Ok(png);
    }
    for quality in [85, 70, 55, 40] {
        let jpeg = encode(&image, image::ImageFormat::Jpeg, Some(quality))?;
        if jpeg.len() <= MAX_IMAGE_DATA_URL {
            return Ok(jpeg);
        }
    }
    Err("The captured Sandboxie support reminder is too large".to_owned())
}

fn encode(
    image: &image::RgbImage,
    format: image::ImageFormat,
    quality: Option<u8>,
) -> Result<String, String> {
    use base64::Engine;
    let mut bytes = Vec::new();
    let result = match quality {
        Some(quality) => image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality)
            .encode_image(image),
        None => image.write_to(&mut std::io::Cursor::new(&mut bytes), format),
    };
    result.map_err(|error| format!("Failed to encode the Sandboxie support reminder: {error}"))?;
    Ok(format!(
        "data:{};base64,{}",
        format.to_mime_type(),
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

/// Draws the whole window, title bar included, into 32-bit BGRA pixels.
fn render(window: usize) -> Result<(u32, u32, Vec<u8>), String> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GdiFlush, SelectObject,
    };
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, IsIconic, PW_RENDERFULLCONTENT,
    };

    let hwnd = window as windows_sys::Win32::Foundation::HWND;
    if unsafe { IsIconic(hwnd) } != 0 {
        return Err("The Sandboxie support reminder is minimized".to_owned());
    }
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return Err(format!(
            "Failed to measure the Sandboxie support reminder: {}",
            std::io::Error::last_os_error()
        ));
    }
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width <= 0 || height <= 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err("The Sandboxie support reminder has an unsupported size".to_owned());
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
    if dc.is_null() {
        return Err("Failed to create a device context for the reminder".to_owned());
    }
    let mut bits = std::ptr::null_mut();
    let bitmap = unsafe {
        CreateDIBSection(
            dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    let result = if bitmap.is_null() || bits.is_null() {
        Err("Failed to create a bitmap for the reminder".to_owned())
    } else {
        let old = unsafe { SelectObject(dc, bitmap) };
        if old.is_null() || old as isize == -1 {
            Err("Failed to select the reminder bitmap".to_owned())
        } else {
            let printed = unsafe { PrintWindow(hwnd, dc, PW_RENDERFULLCONTENT) } != 0;
            let flushed = unsafe { GdiFlush() } != 0;
            let pixels = (printed && flushed).then(|| {
                unsafe {
                    std::slice::from_raw_parts(
                        bits as *const u8,
                        width as usize * height as usize * 4,
                    )
                }
                .to_vec()
            });
            unsafe { SelectObject(dc, old) };
            pixels.ok_or_else(|| "Failed to draw the Sandboxie support reminder".to_owned())
        }
    };
    unsafe {
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
    }
    result.map(|pixels| (width as u32, height as u32, pixels))
}

pub(crate) fn bring_to_front(reminder: &Reminder) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
    };
    let window = reminder.window as windows_sys::Win32::Foundation::HWND;
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindowAsync(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
}

/// Presses the Continue button of the open support reminder and waits for
/// the dialog to close.
pub(crate) fn continue_reminder() -> Result<ContinueOutcome, String> {
    {
        let _apartment = ComApartment::enter()?;
        let automation = automation()?;
        let Some(dialog) = sandman_windows()?
            .into_iter()
            .find_map(|window| dialog_element(&automation, window))
        else {
            return Ok(ContinueOutcome::Closed);
        };
        let elements = descendants(&automation, &dialog)?;
        let Some(button) = continue_button(&elements) else {
            return Ok(ContinueOutcome::Unavailable);
        };
        unsafe {
            button
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .and_then(|pattern| pattern.Invoke())
        }
        .map_err(|error| format!("Failed to continue the Sandboxie support reminder: {error}"))?;
    }
    let deadline = Instant::now() + CLOSE_TIMEOUT;
    while find()?.is_some() {
        if Instant::now() >= deadline {
            return Err("The Sandboxie support reminder did not close".to_owned());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(ContinueOutcome::Closed)
}

fn continue_button(elements: &[IUIAutomationElement]) -> Option<&IUIAutomationElement> {
    elements.iter().find(|element| {
        unsafe { element.CurrentControlType() }
            .is_ok_and(|control_type| control_type == UIA_ButtonControlTypeId)
            && unsafe { element.CurrentName() }
                .is_ok_and(|name| is_continue_label(&name.to_string()))
    })
}

fn is_continue_label(label: &str) -> bool {
    let label = label.replace('&', "");
    CONTINUE_LABELS.contains(&label.trim())
}

fn sandman_windows() -> Result<Vec<usize>, String> {
    Ok(crate::windows::enumerate_windows()?
        .into_iter()
        .filter(|window| {
            window
                .exe_name
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case(SANDMAN_EXECUTABLE))
        })
        .map(|window| window.window_id)
        .collect())
}

fn dialog_element(automation: &IUIAutomation, window: usize) -> Option<IUIAutomationElement> {
    let element = unsafe { automation.ElementFromHandle(HWND(window as *mut _)) }.ok()?;
    let class = unsafe { element.CurrentClassName() }.ok()?;
    (class == DIALOG_CLASS).then_some(element)
}

fn descendants(
    automation: &IUIAutomation,
    element: &IUIAutomationElement,
) -> Result<Vec<IUIAutomationElement>, String> {
    let found = unsafe {
        automation
            .CreateTrueCondition()
            .and_then(|condition| element.FindAll(TreeScope_Descendants, &condition))
    }
    .map_err(|error| format!("Failed to read the Sandboxie support reminder: {error}"))?;
    let length = unsafe { found.Length() }
        .map_err(|error| format!("Failed to read the Sandboxie support reminder: {error}"))?;
    Ok((0..length)
        .filter_map(|index| unsafe { found.GetElement(index) }.ok())
        .collect())
}

fn automation() -> Result<IUIAutomation, String> {
    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
        .map_err(|error| format!("Failed to start UI Automation: {error}"))
}

struct ComApartment {
    initialized: bool,
}

impl ComApartment {
    fn enter() -> Result<Self, String> {
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result.is_ok() {
            Ok(Self { initialized: true })
        } else if result == RPC_E_CHANGED_MODE {
            // The thread already has a single-threaded apartment, which UI
            // Automation can use as well.
            Ok(Self { initialized: false })
        } else {
            Err(format!("Failed to initialize COM: {result}"))
        }
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_continue_label;

    /// Run by hand with SandMan.exe running, with and without the reminder open.
    #[test]
    #[ignore = "inspects the desktop of the signed-in user"]
    fn reports_the_open_reminder() {
        let reminder = super::find().unwrap();
        println!("{reminder:#?}");
        if let Some(reminder) = reminder {
            let image = super::capture(&reminder).unwrap();
            let path = std::env::temp_dir().join("primula-sandboxie-reminder.txt");
            std::fs::write(&path, &image).unwrap();
            println!("{} bytes written to {}", image.len(), path.display());
        }
    }

    #[test]
    fn captures_a_window_as_a_small_image() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP, WS_VISIBLE,
        };
        let class = "STATIC\0".encode_utf16().collect::<Vec<_>>();
        let title = "Reminder\0".encode_utf16().collect::<Vec<_>>();
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                420,
                320,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!window.is_null());
        let reminder = super::Reminder {
            window: window as usize,
            message: String::new(),
            continuable: false,
        };
        let image = super::capture(&reminder);
        unsafe { DestroyWindow(window) };
        let image = image.unwrap();
        assert!(image.starts_with("data:image/png;base64,"));
        assert!(image.len() <= super::MAX_IMAGE_DATA_URL);
    }

    #[test]
    fn recognises_continue_labels_only() {
        assert!(is_continue_label("続行"));
        assert!(is_continue_label("&Continue"));
        assert!(!is_continue_label("終了"));
        assert!(!is_continue_label("証明書を取得"));
        assert!(!is_continue_label("3"));
    }
}
