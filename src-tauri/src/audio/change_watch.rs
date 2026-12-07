//! Change notifications that tell background muting when to list audio sessions and windows again,
//! so it can list them only occasionally instead of every few hundred milliseconds.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole, IAudioSessionControl,
    IAudioSessionManager2, IAudioSessionNotification, IAudioSessionNotification_Impl,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::{PCWSTR, Ref, implement};

use super::ErrorLog;

/// An audio session was created or ended, so the sessions are listed again.
static SESSIONS_CHANGED: AtomicBool = AtomicBool::new(true);
/// A top-level window was shown or hidden, so the windows are listed again.
static WINDOWS_CHANGED: AtomicBool = AtomicBool::new(true);
/// An audio session was created since output isolation last asked, so a game whose output is still
/// to be restored may be running again.
static SESSIONS_CREATED: AtomicBool = AtomicBool::new(false);
/// An output device was added, removed, enabled or disabled, so session notifications are
/// registered again for the active outputs.
static DEVICES_CHANGED: AtomicBool = AtomicBool::new(true);

pub(super) fn sessions_changed() {
    SESSIONS_CHANGED.store(true, Ordering::Release);
}

pub(super) fn windows_changed() {
    WINDOWS_CHANGED.store(true, Ordering::Release);
}

/// Takes a pending session change; cleared before listing, so a change during it is kept.
pub(super) fn take_sessions_changed() -> bool {
    SESSIONS_CHANGED.swap(false, Ordering::AcqRel)
}

pub(super) fn take_windows_changed() -> bool {
    WINDOWS_CHANGED.swap(false, Ordering::AcqRel)
}

pub(super) fn take_sessions_created() -> bool {
    SESSIONS_CREATED.swap(false, Ordering::AcqRel)
}

#[implement(IAudioSessionNotification)]
struct SessionCreated;

impl IAudioSessionNotification_Impl for SessionCreated_Impl {
    fn OnSessionCreated(
        &self,
        _newsession: Ref<IAudioSessionControl>,
    ) -> windows::core::Result<()> {
        sessions_changed();
        SESSIONS_CREATED.store(true, Ordering::Release);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceChanged;

impl DeviceChanged {
    fn changed() {
        DEVICES_CHANGED.store(true, Ordering::Release);
        sessions_changed();
    }
}

impl IMMNotificationClient_Impl for DeviceChanged_Impl {
    fn OnDeviceStateChanged(
        &self,
        _deviceid: &PCWSTR,
        _newstate: DEVICE_STATE,
    ) -> windows::core::Result<()> {
        DeviceChanged::changed();
        Ok(())
    }

    fn OnDeviceAdded(&self, _deviceid: &PCWSTR) -> windows::core::Result<()> {
        DeviceChanged::changed();
        Ok(())
    }

    fn OnDeviceRemoved(&self, _deviceid: &PCWSTR) -> windows::core::Result<()> {
        DeviceChanged::changed();
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        _flow: EDataFlow,
        _role: ERole,
        _defaultdeviceid: &PCWSTR,
    ) -> windows::core::Result<()> {
        // Sessions that follow the default output move to the new one.
        sessions_changed();
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _deviceid: &PCWSTR,
        _key: &PROPERTYKEY,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Registers for new audio sessions on every active output, and for changes of the outputs.
/// Created and dropped on the audio monitor thread.
#[derive(Default)]
pub(super) struct SessionWatch {
    devices: Option<(IMMDeviceEnumerator, IMMNotificationClient)>,
    managers: Vec<(IAudioSessionManager2, IAudioSessionNotification)>,
}

impl SessionWatch {
    /// Registers again when the outputs changed; until it succeeds, the sessions are listed on
    /// every refresh as if they had changed.
    pub(super) fn update(&mut self, errors: &mut ErrorLog) {
        if !DEVICES_CHANGED.swap(false, Ordering::AcqRel) {
            return;
        }
        if let Err(error) = self.register() {
            errors.log("watch-audio-sessions", error);
            DEVICES_CHANGED.store(true, Ordering::Release);
        }
        sessions_changed();
    }

    /// Whether notifications cover every output; otherwise the sessions are listed regularly.
    pub(super) fn active(&self) -> bool {
        self.devices.is_some() && !DEVICES_CHANGED.load(Ordering::Acquire)
    }

    fn register(&mut self) -> windows::core::Result<()> {
        self.unregister_sessions();
        if self.devices.is_none() {
            let enumerator: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
            let client: IMMNotificationClient = DeviceChanged.into();
            unsafe { enumerator.RegisterEndpointNotificationCallback(&client)? };
            self.devices = Some((enumerator, client));
        }
        let Some((enumerator, _)) = &self.devices else {
            return Ok(());
        };
        let devices = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
        for index in 0..unsafe { devices.GetCount()? } {
            let device = unsafe { devices.Item(index)? };
            let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None)? };
            let notification: IAudioSessionNotification = SessionCreated.into();
            unsafe { manager.RegisterSessionNotification(&notification)? };
            // Windows sends session notifications only after the sessions were listed once.
            let listed = unsafe { manager.GetSessionEnumerator() };
            self.managers.push((manager, notification));
            listed?;
        }
        Ok(())
    }

    fn unregister_sessions(&mut self) {
        for (manager, notification) in self.managers.drain(..) {
            if let Err(error) = unsafe { manager.UnregisterSessionNotification(&notification) } {
                eprintln!("Failed to stop watching audio sessions: {error}");
            }
        }
    }
}

impl Drop for SessionWatch {
    fn drop(&mut self) {
        self.unregister_sessions();
        if let Some((enumerator, client)) = self.devices.take()
            && let Err(error) =
                unsafe { enumerator.UnregisterEndpointNotificationCallback(&client) }
        {
            eprintln!("Failed to stop watching audio outputs: {error}");
        }
    }
}
