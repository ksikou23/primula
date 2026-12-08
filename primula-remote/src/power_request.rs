use std::{error::Error, io};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Power::{
            POWER_REQUEST_TYPE, PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired,
            PowerRequestSystemRequired, PowerSetRequest,
        },
        Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0},
    },
};

// POWER_REQUEST_CONTEXT_VERSION, which windows-sys defines under another feature.
const CONTEXT_VERSION: u32 = 0;
// The display stays on as well, since screen capture can stop once it turns off or locks.
const REQUESTS: [POWER_REQUEST_TYPE; 2] = [PowerRequestSystemRequired, PowerRequestDisplayRequired];

/// Keeps the PC awake with its display on while held. Released on drop.
pub(crate) struct PowerRequest {
    handle: HANDLE,
    set: Vec<POWER_REQUEST_TYPE>,
}

impl PowerRequest {
    pub(crate) fn acquire() -> Result<Self, Box<dyn Error>> {
        // Shown by `powercfg /requests`.
        let mut reason: Vec<u16> = "Primula remote stream"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let context = REASON_CONTEXT {
            Version: CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: reason.as_mut_ptr(),
            },
        };
        // SAFETY: The context and its reason string outlive the call, which copies them.
        let handle = unsafe { PowerCreateRequest(&context) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(format!(
                "Failed to create power request: {}",
                io::Error::last_os_error()
            )
            .into());
        }
        let mut request = Self {
            handle,
            set: Vec::new(),
        };
        for kind in REQUESTS {
            // SAFETY: The handle is a live power request owned by `request`.
            if unsafe { PowerSetRequest(request.handle, kind) } == 0 {
                return Err(format!(
                    "Failed to set power request: {}",
                    io::Error::last_os_error()
                )
                .into());
            }
            request.set.push(kind);
        }
        Ok(request)
    }
}

impl Drop for PowerRequest {
    fn drop(&mut self) {
        for &kind in &self.set {
            // SAFETY: The handle is live and the request type was set on it.
            if unsafe { PowerClearRequest(self.handle, kind) } == 0 {
                eprintln!(
                    "Failed to clear power request: {}",
                    io::Error::last_os_error()
                );
            }
        }
        // SAFETY: The handle is owned here and closed only once.
        unsafe { CloseHandle(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_request_is_acquired_and_released() {
        let request = PowerRequest::acquire().unwrap();
        assert_eq!(request.set, REQUESTS);
        drop(request);
    }
}
