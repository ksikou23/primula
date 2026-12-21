//! Takes one frame of a window with Windows Graphics Capture, which also captures games drawn with
//! DirectX and windows covered by others.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use image::RgbImage;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    GW_OWNER, GWL_EXSTYLE, GetClientRect, GetWindow, GetWindowLongPtrW, IsIconic,
    SetWindowLongPtrW, WS_EX_APPWINDOW,
};
use windows::core::{Interface, factory};

/// How long to wait for the first frame, which a window that is not being drawn never sends.
const FRAME_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, PartialEq)]
pub(crate) enum CaptureError {
    Minimized,
    Failed(String),
}

/// Names the step that failed, as the errors of Windows Graphics Capture do not tell it.
fn at(step: &'static str) -> impl Fn(windows::core::Error) -> CaptureError {
    move |error| CaptureError::Failed(format!("{step}: {error}"))
}

/// Captures the client area of a window, on a thread of its own so that the thread is set up for
/// Windows Runtime calls whatever thread asks.
pub(crate) fn capture_window(window: usize) -> Result<RgbImage, CaptureError> {
    std::thread::spawn(move || {
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let result = capture(HWND(window as *mut c_void));
        if initialized {
            unsafe { CoUninitialize() };
        }
        result
    })
    .join()
    .unwrap_or_else(|_| Err(CaptureError::Failed("Capture thread panicked".to_owned())))
}

fn capture(window: HWND) -> Result<RgbImage, CaptureError> {
    if unsafe { IsIconic(window) }.as_bool() {
        return Err(CaptureError::Minimized);
    }
    // Declared first so that it is dropped after the frame has been read.
    let _eligibility = CaptureEligibility::acquire(window);
    let device = create_device()?;
    let dxgi: IDXGIDevice = device.cast().map_err(at("IDXGIDevice"))?;
    let direct3d: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
        .and_then(|device| device.cast())
        .map_err(at("IDirect3DDevice"))?;
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(at("IGraphicsCaptureItemInterop"))?;
    let item: GraphicsCaptureItem =
        unsafe { interop.CreateForWindow(window) }.map_err(at("CreateForWindow"))?;
    let size = item.Size().map_err(at("Size"))?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &direct3d,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        1,
        size,
    )
    .map_err(at("CreateFreeThreaded"))?;
    let session = pool
        .CreateCaptureSession(&item)
        .map_err(at("CreateCaptureSession"))?;
    // Not available on older versions of Windows 10, which show the cursor and a border.
    let _ = session.SetIsCursorCaptureEnabled(false);
    let _ = session.SetIsBorderRequired(false);
    session.StartCapture().map_err(at("StartCapture"))?;
    let deadline = Instant::now() + FRAME_TIMEOUT;
    let frame = loop {
        if let Ok(frame) = pool.TryGetNextFrame() {
            break frame;
        }
        if Instant::now() >= deadline {
            let _ = session.Close();
            let _ = pool.Close();
            return Err(if unsafe { IsIconic(window) }.as_bool() {
                CaptureError::Minimized
            } else {
                CaptureError::Failed("No frame arrived".to_owned())
            });
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let content = frame.ContentSize().map_err(at("ContentSize"))?;
    let texture: ID3D11Texture2D = frame
        .Surface()
        .and_then(|surface| surface.cast::<IDirect3DDxgiInterfaceAccess>())
        .and_then(|access| unsafe { access.GetInterface() })
        .map_err(at("Surface"))?;
    let image = read_texture(&device, &texture);
    let _ = frame.Close();
    let _ = session.Close();
    let _ = pool.Close();
    let (pixels, pitch, width, height) = image?;
    let area = client_area(window)
        .map(|area| clamp_area(area, content.Width.min(width), content.Height.min(height)))
        .unwrap_or_else(|| Area {
            left: 0,
            top: 0,
            width: content.Width.min(width).max(0) as u32,
            height: content.Height.min(height).max(0) as u32,
        });
    if area.width == 0 || area.height == 0 {
        return Err(CaptureError::Failed(
            "The window has no client area".to_owned(),
        ));
    }
    Ok(crop_bgra(&pixels, pitch, area))
}

/// Windows Graphics Capture rejects owned windows without `WS_EX_APPWINDOW` and stops delivering
/// frames once the style is removed. Some frameworks such as Delphi's VCL own the main form by a
/// hidden application window, so the style is added while capturing and removed when dropped.
struct CaptureEligibility(Option<HWND>);

impl CaptureEligibility {
    fn acquire(window: HWND) -> Self {
        let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        let owned = unsafe { GetWindow(window, GW_OWNER) }.is_ok_and(|owner| !owner.is_invalid());
        if !owned || style & WS_EX_APPWINDOW.0 as isize != 0 {
            return Self(None);
        }
        unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_APPWINDOW.0 as isize) };
        Self(Some(window))
    }
}

impl Drop for CaptureEligibility {
    fn drop(&mut self) {
        let Some(window) = self.0 else {
            return;
        };
        let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, style & !(WS_EX_APPWINDOW.0 as isize)) };
    }
}

fn create_device() -> Result<ID3D11Device, CaptureError> {
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    }
    .map_err(at("D3D11CreateDevice"))?;
    device.ok_or_else(|| CaptureError::Failed("No Direct3D device".to_owned()))
}

/// Copies the texture to memory: the BGRA bytes, the bytes per row, the width and the height.
fn read_texture(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
) -> Result<(Vec<u8>, usize, i32, i32), CaptureError> {
    let mut description = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut description) };
    description.Usage = D3D11_USAGE_STAGING;
    description.BindFlags = 0;
    description.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    description.MiscFlags = 0;
    let mut staging = None;
    unsafe { device.CreateTexture2D(&description, None, Some(&mut staging)) }
        .map_err(at("CreateTexture2D"))?;
    let staging = staging.ok_or_else(|| CaptureError::Failed("No staging texture".to_owned()))?;
    let context = unsafe { device.GetImmediateContext() }.map_err(at("GetImmediateContext"))?;
    unsafe { context.CopyResource(&staging, texture) };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.map_err(at("Map"))?;
    let pitch = mapped.RowPitch as usize;
    let length = pitch * description.Height as usize;
    let pixels = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, length) }.to_vec();
    unsafe { context.Unmap(&staging, 0) };
    Ok((
        pixels,
        pitch,
        description.Width as i32,
        description.Height as i32,
    ))
}

/// The client area relative to the captured image, which covers the window's visible frame.
fn client_area(window: HWND) -> Option<RECT> {
    let mut frame = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut frame as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    let mut client = RECT::default();
    unsafe { GetClientRect(window, &mut client) }.ok()?;
    let mut origin = POINT::default();
    if !unsafe { ClientToScreen(window, &mut origin) }.as_bool() {
        return None;
    }
    Some(RECT {
        left: origin.x - frame.left,
        top: origin.y - frame.top,
        right: origin.x - frame.left + client.right,
        bottom: origin.y - frame.top + client.bottom,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
}

fn clamp_area(area: RECT, width: i32, height: i32) -> Area {
    let left = area.left.clamp(0, width.max(0));
    let top = area.top.clamp(0, height.max(0));
    let right = area.right.clamp(left, width.max(0));
    let bottom = area.bottom.clamp(top, height.max(0));
    Area {
        left: left as u32,
        top: top as u32,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    }
}

fn crop_bgra(pixels: &[u8], pitch: usize, area: Area) -> RgbImage {
    RgbImage::from_fn(area.width, area.height, |x, y| {
        let offset = (area.top + y) as usize * pitch + (area.left + x) as usize * 4;
        image::Rgb([pixels[offset + 2], pixels[offset + 1], pixels[offset]])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens Notepad on the desktop, so it is run only by hand.
    #[test]
    #[ignore]
    fn captures_a_window_on_the_desktop() {
        let mut notepad = std::process::Command::new("notepad.exe").spawn().unwrap();
        std::thread::sleep(Duration::from_secs(2));
        let class = crate::windows::to_wide("Notepad");
        let window = unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(
                class.as_ptr(),
                std::ptr::null(),
            )
        };
        let result = capture_window(window as usize);
        notepad.kill().unwrap();
        notepad.wait().unwrap();
        let image = result.unwrap();
        assert!(image.width() > 0 && image.height() > 0);
    }

    #[test]
    fn clamps_the_client_area_to_the_captured_image() {
        let area = RECT {
            left: 8,
            top: 31,
            right: 1288,
            bottom: 751,
        };
        assert_eq!(
            clamp_area(area, 1296, 759),
            Area {
                left: 8,
                top: 31,
                width: 1280,
                height: 720
            }
        );
        let outside = RECT {
            left: -10,
            top: -10,
            right: 2000,
            bottom: 2000,
        };
        assert_eq!(
            clamp_area(outside, 100, 50),
            Area {
                left: 0,
                top: 0,
                width: 100,
                height: 50
            }
        );
    }

    #[test]
    fn crops_bgra_rows_into_rgb() {
        // Two rows of three pixels with two bytes of padding per row.
        let pitch = 14;
        let mut pixels = vec![0; pitch * 2];
        for y in 0..2 {
            for x in 0..3 {
                let offset = y * pitch + x * 4;
                pixels[offset..offset + 4].copy_from_slice(&[x as u8, y as u8, 200, 255]);
            }
        }
        let image = crop_bgra(
            &pixels,
            pitch,
            Area {
                left: 1,
                top: 1,
                width: 2,
                height: 1,
            },
        );
        assert_eq!(image.dimensions(), (2, 1));
        assert_eq!(image.get_pixel(0, 0).0, [200, 1, 1]);
        assert_eq!(image.get_pixel(1, 0).0, [200, 1, 2]);
    }
}
