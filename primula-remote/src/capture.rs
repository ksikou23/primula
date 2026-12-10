use gst::prelude::*;
use gstreamer as gst;
use serde::Serialize;
use std::{
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy)]
pub enum CaptureSource {
    Synthetic,
    Window { hwnd: usize, pid: u32 },
}

#[derive(Serialize)]
pub struct CaptureResult {
    pub video_buffers: usize,
    pub audio_buffers: usize,
}

/// Pipeline sources for the video and audio. `framerate` is the frame rate requested from a window.
/// Windows are converted on the GPU to the NV12 that encoders take, since converting on the CPU
/// limits the frame rate on slow PCs. The colorimetry is sRGB content in limited-range BT.709, as the
/// converter would otherwise choose BT.601, which viewers may show with wrong colors. Windows stay in
/// GPU memory unless `download` is set.
pub(crate) fn sources(source: CaptureSource, framerate: u32, download: bool) -> (String, String) {
    match source {
        CaptureSource::Synthetic => (
            "videotestsrc name=video_source is-live=true ! video/x-raw,width=640,height=360,framerate=30/1"
                .to_owned(),
            "audiotestsrc is-live=true".to_owned(),
        ),
        CaptureSource::Window { hwnd, pid } => {
            let memory = if download {
                " ! d3d11download ! video/x-raw"
            } else {
                ""
            };
            (
            format!(
                "d3d11screencapturesrc name=video_source capture-api=wgc window-handle={hwnd} window-capture-mode=client ! d3d11convert ! video/x-raw(memory:D3D11Memory),format=NV12,colorimetry=2:3:7:1,framerate={framerate}/1{memory}"
            ),
            format!(
                "wasapi2src loopback=true loopback-mode=include-process-tree loopback-target-pid={pid}"
            ),
        )}
    }
}

fn pipeline_description(source: CaptureSource) -> String {
    let (video, audio) = sources(source, 60, true);
    format!(
        "{video} ! queue ! videoconvert ! fakesink name=video_check signal-handoffs=true sync=false \
         {audio} ! queue ! audioconvert ! audioresample ! fakesink name=audio_check signal-handoffs=true sync=false"
    )
}

#[cfg(windows)]
pub(crate) fn window_closed(hwnd: usize, pid: u32) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow};
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    let mut actual_pid = 0;
    unsafe {
        IsWindow(hwnd) == 0
            || GetWindowThreadProcessId(hwnd, &mut actual_pid) == 0
            || actual_pid != pid
    }
}

/// Accepts minimized windows, which stop delivering frames until restored but keep the capture.
#[cfg(windows)]
pub(crate) fn validate_window_shown(hwnd: usize, pid: u32) -> Result<(), Box<dyn Error>> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowThreadProcessId, IsWindow, IsWindowVisible,
    };
    let window = hwnd as windows_sys::Win32::Foundation::HWND;
    let mut actual_pid = 0;
    // Both the handle and process ID are checked because Windows may reuse window handles.
    unsafe {
        if IsWindow(window) == 0
            || (IsWindowVisible(window) == 0 && !window_minimized(hwnd))
            || GetWindowThreadProcessId(window, &mut actual_pid) == 0
            || actual_pid != pid
        {
            return Err(
                "The selected window is unavailable, hidden, or has a different process ID".into(),
            );
        }
    }
    Ok(())
}

/// Returns the window that holds the minimized state. Frameworks such as Delphi's VCL minimize
/// the hidden application window that owns the main form and hide the form instead.
#[cfg(windows)]
fn minimized_window(hwnd: usize) -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GetWindow, IsIconic, IsWindowVisible,
    };
    let mut window = hwnd as windows_sys::Win32::Foundation::HWND;
    for _ in 0..16 {
        if window.is_null() {
            return None;
        }
        // A hidden minimized window, such as one moved to the notification area, stays hidden.
        if unsafe { IsIconic(window) } != 0 && unsafe { IsWindowVisible(window) } != 0 {
            return Some(window);
        }
        window = unsafe { GetWindow(window, GW_OWNER) };
    }
    None
}

#[cfg(windows)]
pub(crate) fn window_minimized(hwnd: usize) -> bool {
    minimized_window(hwnd).is_some()
}

#[cfg(windows)]
pub(crate) fn restore_window(hwnd: usize, pid: u32) -> Result<(), Box<dyn Error>> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SC_RESTORE, SMTO_ABORTIFHUNG, SW_RESTORE, SendMessageTimeoutW, ShowWindow, WM_SYSCOMMAND,
    };
    validate_window_shown(hwnd, pid)?;
    let Some(window) = minimized_window(hwnd) else {
        return Ok(());
    };
    // A system command restores owned windows too, as the taskbar does. Delphi's application
    // window shows its forms again only in response to this command.
    let mut result = 0;
    unsafe {
        SendMessageTimeoutW(
            window,
            WM_SYSCOMMAND,
            SC_RESTORE as usize,
            0,
            SMTO_ABORTIFHUNG,
            2000,
            &mut result,
        )
    };
    if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(window) } != 0 {
        unsafe { ShowWindow(window, SW_RESTORE) };
    }
    if window_minimized(hwnd) {
        return Err("restore_failed".into());
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn validate_window(hwnd: usize, pid: u32) -> Result<(), Box<dyn Error>> {
    validate_window_shown(hwnd, pid)?;
    if window_minimized(hwnd) {
        return Err("The selected window is minimized".into());
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn validate_window_shown(_hwnd: usize, _pid: u32) -> Result<(), Box<dyn Error>> {
    Err("Window capture is only supported on Windows".into())
}

#[cfg(not(windows))]
pub(crate) fn validate_window(_hwnd: usize, _pid: u32) -> Result<(), Box<dyn Error>> {
    Err("Window capture is only supported on Windows".into())
}

/// Windows Graphics Capture rejects owned windows without `WS_EX_APPWINDOW` and stops delivering
/// frames once the style is removed. Some frameworks such as Delphi's VCL own the main form by a
/// hidden application window, so the style is added while capturing and removed when dropped.
#[cfg(windows)]
pub(crate) struct CaptureEligibility(Option<(usize, u32)>);

#[cfg(windows)]
impl CaptureEligibility {
    pub(crate) fn acquire(source: CaptureSource) -> Result<Self, Box<dyn Error>> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_APPWINDOW,
        };
        let CaptureSource::Window { hwnd, pid } = source else {
            return Ok(Self(None));
        };
        validate_window(hwnd, pid)?;
        let window = hwnd as windows_sys::Win32::Foundation::HWND;
        let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        if unsafe { GetWindow(window, GW_OWNER) }.is_null() || style & WS_EX_APPWINDOW as isize != 0
        {
            return Ok(Self(None));
        }
        unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_APPWINDOW as isize) };
        if unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } & WS_EX_APPWINDOW as isize == 0 {
            return Err(format!(
                "Failed to make the owned window capturable: {}",
                std::io::Error::last_os_error()
            )
            .into());
        }
        Ok(Self(Some((hwnd, pid))))
    }
}

#[cfg(windows)]
impl Drop for CaptureEligibility {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_APPWINDOW,
        };
        let Some((hwnd, pid)) = self.0.take() else {
            return;
        };
        if window_closed(hwnd, pid) {
            return;
        }
        let window = hwnd as windows_sys::Win32::Foundation::HWND;
        let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, style & !(WS_EX_APPWINDOW as isize)) };
    }
}

#[cfg(not(windows))]
pub(crate) struct CaptureEligibility;

#[cfg(not(windows))]
impl CaptureEligibility {
    pub(crate) fn acquire(_source: CaptureSource) -> Result<Self, Box<dyn Error>> {
        Ok(Self)
    }
}

struct PlayingPipeline(gst::Pipeline);

impl Drop for PlayingPipeline {
    fn drop(&mut self) {
        if let Err(error) = self.0.set_state(gst::State::Null) {
            eprintln!("Failed to stop capture pipeline: {error}");
        }
    }
}

pub fn check(source: CaptureSource) -> Result<CaptureResult, Box<dyn Error>> {
    if let CaptureSource::Window { hwnd, pid } = source {
        validate_window(hwnd, pid)?;
    }
    gst::init()?;
    // Declared before the pipeline so the style is restored only after capture stops.
    let _eligibility = CaptureEligibility::acquire(source)?;
    let pipeline = gst::parse::launch(&pipeline_description(source))?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "Capture pipeline could not be created")?;
    let pipeline = PlayingPipeline(pipeline);
    let video_buffers = Arc::new(AtomicUsize::new(0));
    let audio_buffers = Arc::new(AtomicUsize::new(0));
    for (name, count) in [
        ("video_check", Arc::clone(&video_buffers)),
        ("audio_check", Arc::clone(&audio_buffers)),
    ] {
        let sink = pipeline
            .0
            .by_name(name)
            .ok_or("Capture check sink missing")?;
        sink.connect("handoff", false, move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            None
        });
    }
    let bus = pipeline.0.bus().ok_or("Capture pipeline has no bus")?;
    pipeline.0.set_state(gst::State::Playing)?;
    let deadline = Instant::now() + CAPTURE_TIMEOUT;
    loop {
        if let Some(message) = bus.timed_pop_filtered(
            gst::ClockTime::from_mseconds(50),
            &[gst::MessageType::Error, gst::MessageType::Eos],
        ) {
            match message.view() {
                gst::MessageView::Error(error) => {
                    return Err(format!(
                        "Capture pipeline error: {} ({:?})",
                        error.error(),
                        error.debug()
                    )
                    .into());
                }
                gst::MessageView::Eos(_) => {
                    return Err("Capture pipeline ended unexpectedly".into());
                }
                _ => unreachable!(),
            }
        }
        let result = CaptureResult {
            video_buffers: video_buffers.load(Ordering::Relaxed),
            audio_buffers: audio_buffers.load(Ordering::Relaxed),
        };
        if result.video_buffers > 0 && result.audio_buffers > 0 {
            return Ok(result);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "Capture timed out: video buffers={}, audio buffers={}",
                result.video_buffers, result.audio_buffers
            )
            .into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn window_capture_requests_the_given_frame_rate() {
        gst::init().unwrap();
        for (framerate, download) in [(60, true), (30, true), (60, false), (30, false)] {
            let (video, _) = sources(
                CaptureSource::Window { hwnd: 1, pid: 1 },
                framerate,
                download,
            );
            let pipeline = gst::parse::launch(&format!("{video} ! fakesink name=video_check"))
                .unwrap()
                .downcast::<gst::Pipeline>()
                .unwrap();
            let source = pipeline.by_name("video_source").unwrap();
            let source_caps = source
                .static_pad("src")
                .unwrap()
                .peer()
                .unwrap()
                .query_caps(None);
            assert_eq!(
                source_caps
                    .structure(0)
                    .unwrap()
                    .get::<gst::Fraction>("framerate")
                    .unwrap(),
                gst::Fraction::new(framerate as i32, 1)
            );
            let sink = pipeline.by_name("video_check").unwrap();
            let caps = sink
                .static_pad("sink")
                .unwrap()
                .peer()
                .unwrap()
                .query_caps(None);
            assert_eq!(
                caps.structure(0)
                    .unwrap()
                    .get::<gst::Fraction>("framerate")
                    .unwrap(),
                gst::Fraction::new(framerate as i32, 1)
            );
        }
    }

    #[test]
    fn synthetic_capture_produces_video_and_audio() {
        let result = check(CaptureSource::Synthetic).unwrap();
        assert!(result.video_buffers > 0);
        assert!(result.audio_buffers > 0);
    }

    #[test]
    fn rejects_invalid_window() {
        assert!(check(CaptureSource::Window { hwnd: 0, pid: 0 }).is_err());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn owned_windows_are_capturable_only_while_eligibility_is_held() {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GetWindowLongPtrW, WS_EX_APPWINDOW,
            WS_POPUP, WS_VISIBLE,
        };
        let class: Vec<u16> = "STATIC".encode_utf16().chain(Some(0)).collect();
        let create = |owner: HWND| unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                -30000,
                -30000,
                300,
                120,
                owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        let owner = create(std::ptr::null_mut());
        let owned = create(owner);
        assert!(!owner.is_null() && !owned.is_null());
        let app_window = |hwnd: HWND| {
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
            style & WS_EX_APPWINDOW as isize != 0
        };
        let pid = std::process::id();

        let eligibility = CaptureEligibility::acquire(CaptureSource::Window {
            hwnd: owned as usize,
            pid,
        })
        .unwrap();
        assert!(app_window(owned));
        drop(eligibility);
        assert!(!app_window(owned));

        drop(
            CaptureEligibility::acquire(CaptureSource::Window {
                hwnd: owner as usize,
                pid,
            })
            .unwrap(),
        );
        assert!(!app_window(owner));
        unsafe {
            DestroyWindow(owned);
            DestroyWindow(owner);
        }
    }

    #[cfg(windows)]
    #[test]
    fn hidden_window_with_a_minimized_owner_is_treated_as_minimized() {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, IsIconic, SW_HIDE, SW_SHOWMINNOACTIVE, ShowWindow,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        };
        let class: Vec<u16> = "STATIC".encode_utf16().chain(Some(0)).collect();
        let create = |owner: HWND| unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                class.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                320,
                240,
                owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        let owner = create(std::ptr::null_mut());
        let owned = create(owner);
        assert!(!owner.is_null() && !owned.is_null());
        let pid = std::process::id();

        // Delphi's VCL minimizes the owning application window and hides the main form.
        unsafe {
            ShowWindow(owner, SW_SHOWMINNOACTIVE);
            ShowWindow(owned, SW_HIDE);
        }
        assert!(validate_window_shown(owned as usize, pid).is_ok());
        assert!(window_minimized(owned as usize));
        assert!(validate_window(owned as usize, pid).is_err());

        restore_window(owned as usize, pid).unwrap();
        assert_eq!(unsafe { IsIconic(owner) }, 0);
        assert!(!window_minimized(owned as usize));

        // A minimized owner moved to the notification area leaves nothing to restore.
        unsafe {
            ShowWindow(owner, SW_SHOWMINNOACTIVE);
            ShowWindow(owned, SW_HIDE);
            ShowWindow(owner, SW_HIDE);
        }
        assert!(validate_window_shown(owned as usize, pid).is_err());
        unsafe {
            DestroyWindow(owned);
            DestroyWindow(owner);
        }
    }
}
