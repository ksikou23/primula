use std::{error::Error, ffi::c_void, io};
use windows_sys::Win32::{
    Foundation::ERROR_INVALID_PARAMETER,
    Media::{TIMERR_NOERROR, timeBeginPeriod, timeEndPeriod},
    System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
        ProcessPowerThrottling, SetProcessInformation,
    },
};

const PERIOD_MS: u32 = 1;

/// Makes waits accurate to about 1 ms while held. GStreamer paces frames by waiting, and with the
/// default resolution of 15.6 ms some frames come in pairs instead of at even intervals.
pub(crate) struct TimerResolution(());

impl TimerResolution {
    pub(crate) fn acquire() -> Result<Self, Box<dyn Error>> {
        keep_resolution_without_visible_windows();
        // SAFETY: The call has no memory requirements and is paired with `timeEndPeriod` on drop.
        let result = unsafe { timeBeginPeriod(PERIOD_MS) };
        if result != TIMERR_NOERROR {
            return Err(format!("Failed to raise the timer resolution: {result}").into());
        }
        Ok(Self(()))
    }
}

impl Drop for TimerResolution {
    fn drop(&mut self) {
        // SAFETY: The call has no memory requirements and matches the one in `acquire`.
        let result = unsafe { timeEndPeriod(PERIOD_MS) };
        if result != TIMERR_NOERROR {
            eprintln!("Failed to restore the timer resolution: {result}");
        }
    }
}

/// Windows 11 may ignore the resolution requested by a process whose windows are not visible.
fn keep_resolution_without_visible_windows() {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    // SAFETY: The pointer and size describe `state`, which outlives the call.
    let result = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast::<c_void>(),
            size_of_val(&state) as u32,
        )
    };
    if result == 0 {
        let error = io::Error::last_os_error();
        // Windows 10 does not know the setting and does not need it.
        if error.raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32) {
            eprintln!("Timer resolution may be ignored while no window is visible: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn short_waits_do_not_last_a_default_timer_tick() {
        let _resolution = TimerResolution::acquire().unwrap();
        let (_sender, receiver) = std::sync::mpsc::channel::<()>();
        let mut waits: Vec<_> = (0..51)
            .map(|_| {
                let start = Instant::now();
                receiver.recv_timeout(Duration::from_millis(2)).unwrap_err();
                start.elapsed()
            })
            .collect();
        waits.sort();
        // A busy PC can delay some of the waits.
        let median = waits[waits.len() / 2];
        assert!(median < Duration::from_millis(8), "{median:?}");
    }
}
