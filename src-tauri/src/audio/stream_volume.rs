//! Volume control for a game's process tree, used for the remotely streamed game and running games.
//!
//! Writes carry no Primula event context, so background muting treats them as user changes.

use std::collections::{HashMap, HashSet};

use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateExpired, DEVICE_STATE_ACTIVE, IAudioSessionControl2,
    IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::Interface;

use crate::windows::processes::{ProcessInfo, list_processes};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub(crate) struct StreamVolume {
    pub(crate) percent: u8,
    pub(crate) muted: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct VolumeChange {
    pub(crate) percent: Option<u8>,
    pub(crate) muted: Option<bool>,
}

/// Collects the process and its descendants, matching what the stream captures.
pub(super) fn process_tree(root: u32, processes: &[ProcessInfo]) -> HashSet<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for process in processes {
        if process.id != process.parent_id {
            children
                .entry(process.parent_id)
                .or_default()
                .push(process.id);
        }
    }
    let mut tree = HashSet::from([root]);
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        for &child in children.get(&id).into_iter().flatten() {
            if tree.insert(child) {
                pending.push(child);
            }
        }
    }
    tree
}

/// A live audio session of a process, on one output.
pub(super) struct Session {
    pub(super) process_id: u32,
    /// The session is playing; an inactive one has no audio to capture until it plays again.
    pub(super) active: bool,
    pub(super) volume: ISimpleAudioVolume,
}

/// Lists the live audio sessions of the given processes on every active output.
pub(super) fn sessions(processes: &HashSet<u32>) -> windows::core::Result<Vec<Session>> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let devices = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
    let mut result = Vec::new();
    for index in 0..unsafe { devices.GetCount()? } {
        let device = unsafe { devices.Item(index)? };
        let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None)? };
        let sessions = unsafe { manager.GetSessionEnumerator()? };
        for index in 0..unsafe { sessions.GetCount()? } {
            let Ok(control) = unsafe { sessions.GetSession(index) }
                .and_then(|session| session.cast::<IAudioSessionControl2>())
            else {
                continue;
            };
            let state = unsafe { control.GetState() }.ok();
            if state == Some(AudioSessionStateExpired) {
                continue;
            }
            let Ok(process_id) = (unsafe { control.GetProcessId() }) else {
                continue;
            };
            if process_id != 0
                && processes.contains(&process_id)
                && let Ok(volume) = control.cast::<ISimpleAudioVolume>()
            {
                result.push(Session {
                    process_id,
                    active: state == Some(AudioSessionStateActive),
                    volume,
                });
            }
        }
    }
    Ok(result)
}

/// Reports the loudest session, and muted only when every session is muted.
fn summarize(states: impl IntoIterator<Item = (f32, bool)>) -> Option<StreamVolume> {
    states
        .into_iter()
        .fold(None, |summary: Option<(f32, bool)>, (volume, muted)| {
            Some(match summary {
                Some((max, all_muted)) => (max.max(volume), all_muted && muted),
                None => (volume, muted),
            })
        })
        .map(|(volume, muted)| StreamVolume {
            percent: (volume.clamp(0.0, 1.0) * 100.0).round() as u8,
            muted,
        })
}

/// Applies the change to every audio session of the process tree and returns the resulting state.
/// Returns `None` when the game has no audio session yet.
pub(super) fn control(root: u32, change: VolumeChange) -> Result<Option<StreamVolume>, String> {
    let processes = list_processes().map_err(|error| error.to_string())?;
    control_processes(&process_tree(root, &processes), change)
}

/// Applies the change to every audio session of the given processes and returns the resulting state.
pub(super) fn control_processes(
    processes: &HashSet<u32>,
    change: VolumeChange,
) -> Result<Option<StreamVolume>, String> {
    if change.percent.is_some_and(|percent| percent > 100) {
        return Err("invalid_volume".to_owned());
    }
    let sessions = sessions(processes).map_err(|error| error.to_string())?;
    let mut first_error = None;
    for Session { volume, .. } in &sessions {
        let result = unsafe {
            change
                .percent
                .map_or(Ok(()), |percent| {
                    volume.SetMasterVolume(f32::from(percent) / 100.0, std::ptr::null())
                })
                .and_then(|()| {
                    change
                        .muted
                        .map_or(Ok(()), |muted| volume.SetMute(muted, std::ptr::null()))
                })
        };
        if let Err(error) = result {
            first_error.get_or_insert(error);
        }
    }
    if let Some(error) = first_error {
        return Err(error.to_string());
    }
    read_sessions(&sessions)
}

/// Reads the volume and mute of sessions that were already listed.
pub(super) fn read_sessions<'a>(
    sessions: impl IntoIterator<Item = &'a Session>,
) -> Result<Option<StreamVolume>, String> {
    let states = sessions
        .into_iter()
        .map(|Session { volume, .. }| unsafe {
            Ok((volume.GetMasterVolume()?, volume.GetMute()?.as_bool()))
        })
        .collect::<windows::core::Result<Vec<_>>>()
        .map_err(|error| error.to_string())?;
    Ok(summarize(states))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(id: u32, parent_id: u32) -> ProcessInfo {
        ProcessInfo {
            id,
            parent_id,
            name: String::new(),
        }
    }

    #[test]
    fn process_tree_includes_descendants_only() {
        let processes = [
            process(10, 1),
            process(11, 10),
            process(12, 11),
            process(20, 1),
            process(0, 0),
        ];
        assert_eq!(process_tree(10, &processes), HashSet::from([10, 11, 12]));
        assert_eq!(process_tree(99, &processes), HashSet::from([99]));
    }

    #[test]
    fn summary_uses_the_loudest_session_and_requires_all_muted() {
        assert_eq!(summarize([]), None);
        assert_eq!(
            summarize([(0.2, true), (0.804, false)]),
            Some(StreamVolume {
                percent: 80,
                muted: false,
            })
        );
        assert_eq!(
            summarize([(0.0, true), (1.0, true)]),
            Some(StreamVolume {
                percent: 100,
                muted: true,
            })
        );
    }
}
