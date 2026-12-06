//! Per-application output routing and endpoint mute.
//!
//! Routing uses Windows' undocumented `AudioPolicyConfig` factory, the mechanism behind
//! Settings > App volume and device preferences. Windows persists the choice per application.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    eCommunications, eConsole, eMultimedia, eRender,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, STGM_READ};
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, Interface};

use super::read_com_string;

const POLICY_CONFIG_CLASS: &str = "Windows.Media.Internal.AudioPolicyConfig";
/// The interface ID changed in Windows 10 21H2; try the newer one first.
const POLICY_CONFIG_IIDS: [GUID; 2] = [
    GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324),
    GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258),
];
const DEVICE_PREFIX: &str = r"\\?\SWD#MMDEVAPI#";
const RENDER_SUFFIX: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

windows_core::link!("api-ms-win-core-winrt-l1-1-0.dll" "system" fn RoGetActivationFactory(activatableclassid : *mut c_void, iid : *const GUID, factory : *mut *mut c_void) -> HRESULT);

/// The factory derives from IInspectable; 19 unused methods precede the persisted endpoint methods.
#[repr(C)]
struct PolicyConfigVtbl {
    _inspectable: [usize; 6],
    _unused: [usize; 19],
    set_persisted_default_audio_endpoint:
        unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut c_void) -> HRESULT,
    get_persisted_default_audio_endpoint:
        unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut *mut c_void) -> HRESULT,
}

pub(super) struct PolicyConfig(IUnknown);

impl PolicyConfig {
    pub(super) fn new() -> windows::core::Result<Self> {
        let class = HSTRING::from(POLICY_CONFIG_CLASS);
        let mut error = HRESULT(0x80004002_u32 as i32);
        for iid in &POLICY_CONFIG_IIDS {
            let mut factory = null_mut();
            let result = unsafe {
                RoGetActivationFactory(std::mem::transmute_copy(&class), iid, &mut factory)
            };
            if result.is_ok() && !factory.is_null() {
                return Ok(Self(unsafe { IUnknown::from_raw(factory) }));
            }
            error = result;
        }
        Err(error.into())
    }

    fn vtable(&self) -> &PolicyConfigVtbl {
        unsafe { &**(self.0.as_raw() as *const *const PolicyConfigVtbl) }
    }

    /// Routes the application of `process_id` to an endpoint; `None` restores the system default.
    pub(super) fn set_output(
        &self,
        process_id: u32,
        endpoint_id: Option<&str>,
    ) -> windows::core::Result<()> {
        let device =
            endpoint_id.map(|id| HSTRING::from(format!("{DEVICE_PREFIX}{id}{RENDER_SUFFIX}")));
        let raw = device.as_ref().map_or(null_mut(), |device| unsafe {
            std::mem::transmute_copy(device)
        });
        for role in [eConsole, eMultimedia] {
            unsafe {
                (self.vtable().set_persisted_default_audio_endpoint)(
                    self.0.as_raw(),
                    process_id,
                    eRender,
                    role,
                    raw,
                )
            }
            .ok()?;
        }
        Ok(())
    }

    /// Returns the endpoint the application of `process_id` is routed to, or `None` for the default.
    pub(super) fn output(&self, process_id: u32) -> windows::core::Result<Option<String>> {
        let mut value = HSTRING::new();
        unsafe {
            (self.vtable().get_persisted_default_audio_endpoint)(
                self.0.as_raw(),
                process_id,
                eRender,
                eMultimedia,
                &mut value as *mut HSTRING as *mut *mut c_void,
            )
        }
        .ok()?;
        Ok(unpack_device_id(&value.to_string_lossy()))
    }
}

fn unpack_device_id(value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    let id = value.strip_prefix(DEVICE_PREFIX).unwrap_or(value);
    let id = id.strip_suffix(RENDER_SUFFIX).unwrap_or(id);
    Some(id.to_owned())
}

pub(super) fn same_endpoint(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn endpoint_volume(endpoint_id: &str) -> windows::core::Result<IAudioEndpointVolume> {
    let device = unsafe { enumerator()?.GetDevice(&HSTRING::from(endpoint_id))? };
    unsafe { device.Activate(CLSCTX_ALL, None) }
}

pub(super) fn endpoint_muted(endpoint_id: &str) -> windows::core::Result<bool> {
    unsafe { endpoint_volume(endpoint_id)?.GetMute() }.map(|muted| muted.as_bool())
}

pub(super) fn set_endpoint_muted(endpoint_id: &str, muted: bool) -> windows::core::Result<()> {
    unsafe { endpoint_volume(endpoint_id)?.SetMute(muted, std::ptr::null()) }
}

fn device_id(device: &IMMDevice) -> Result<String, String> {
    read_com_string(unsafe { device.GetId() }.map_err(|error| error.to_string())?)
}

fn default_output_for(role: ERole) -> Result<String, String> {
    let device = unsafe { enumerator().and_then(|e| e.GetDefaultAudioEndpoint(eRender, role)) }
        .map_err(|error| error.to_string())?;
    device_id(&device)
}

pub(super) fn default_output() -> Result<String, String> {
    default_output_for(eConsole)
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OutputDevice {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) is_default: bool,
    /// Windows' default communications device; some games cannot be captured on it while it is.
    pub(crate) is_communications: bool,
}

pub(super) fn output_devices() -> Result<Vec<OutputDevice>, String> {
    let default = default_output().ok();
    let communications = default_output_for(eCommunications).ok();
    let devices =
        unsafe { enumerator().and_then(|e| e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)) }
            .map_err(|error| error.to_string())?;
    let count = unsafe { devices.GetCount() }.map_err(|error| error.to_string())?;
    let mut result = Vec::new();
    for index in 0..count {
        let device = unsafe { devices.Item(index) }.map_err(|error| error.to_string())?;
        let id = device_id(&device)?;
        let name = unsafe {
            device
                .OpenPropertyStore(STGM_READ)
                .and_then(|store| store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME))
                .and_then(|value| PropVariantToStringAlloc(&value))
        }
        .map_err(|error| error.to_string())
        .and_then(read_com_string)
        .unwrap_or_else(|_| id.clone());
        let is_default = default
            .as_deref()
            .is_some_and(|default| same_endpoint(default, &id));
        let is_communications = communications
            .as_deref()
            .is_some_and(|communications| same_endpoint(communications, &id));
        result.push(OutputDevice {
            id,
            name,
            is_default,
            is_communications,
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_ids_are_unwrapped_from_the_policy_format() {
        assert_eq!(unpack_device_id(""), None);
        assert_eq!(
            unpack_device_id(&format!(
                "{DEVICE_PREFIX}{{0.0.0.00000000}}.{{abc}}{RENDER_SUFFIX}"
            )),
            Some("{0.0.0.00000000}.{abc}".to_owned())
        );
        assert_eq!(unpack_device_id("raw"), Some("raw".to_owned()));
        assert!(same_endpoint(
            "{0.0.0.00000000}.{ABC}",
            "{0.0.0.00000000}.{abc}"
        ));
    }
}
