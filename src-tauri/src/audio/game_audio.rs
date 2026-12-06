//! Volume, mute, and output routing of a running game, controlled from the home screen.

use std::collections::{BTreeMap, HashSet};

use super::ErrorLog;
use super::output_policy::{self, PolicyConfig, same_endpoint};
use super::stream_volume::{self, StreamVolume, VolumeChange, process_tree};
use crate::windows::processes::list_processes;

#[derive(Clone, Copy, Debug)]
pub(crate) enum GameAudioChange {
    Read,
    Volume(VolumeChange),
    /// Removes the game's per-application output, so it follows the default output again.
    ResetOutput,
}

/// An output a game process is routed to instead of the default output.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RoutedOutput {
    pub(crate) id: String,
    /// `None` when the device is disconnected or disabled.
    pub(crate) name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameAudio {
    pub(crate) volume: Option<StreamVolume>,
    /// Outputs other than the default, or `None` when routing cannot be read on this Windows version.
    pub(crate) outputs: Option<Vec<RoutedOutput>>,
    /// The game is routed to the muted dedicated output for a remote stream.
    pub(crate) isolated: bool,
}

#[derive(Default)]
pub(super) struct GameAudioControl {
    policy: Option<PolicyConfig>,
}

impl GameAudioControl {
    fn policy(&mut self, errors: &mut ErrorLog) -> Option<&PolicyConfig> {
        if self.policy.is_none() {
            match PolicyConfig::new() {
                Ok(policy) => self.policy = Some(policy),
                Err(error) => errors.log("game-audio-routing", error),
            }
        }
        self.policy.as_ref()
    }

    /// Reads or changes the audio of the given game processes and their descendants.
    /// `isolated_process` is the streamed game kept off the PC; its output is left to the stream.
    /// `release` is called with each process just before its output is reset; the reset is skipped
    /// for a process whose volume could not be restored.
    pub(super) fn control(
        &mut self,
        roots: &[u32],
        change: GameAudioChange,
        isolated_process: Option<u32>,
        release: &mut dyn FnMut(u32) -> bool,
        errors: &mut ErrorLog,
    ) -> Result<GameAudio, String> {
        let processes = list_processes().map_err(|error| error.to_string())?;
        let tree: HashSet<u32> = roots
            .iter()
            .flat_map(|&root| process_tree(root, &processes))
            .collect();
        let isolated = isolated_process.is_some_and(|process_id| tree.contains(&process_id));
        let volume_change = match change {
            GameAudioChange::Volume(change) => change,
            GameAudioChange::ResetOutput if isolated => return Err("output_isolated".to_owned()),
            _ => VolumeChange::default(),
        };
        let volume = stream_volume::control_processes(&tree, volume_change)?;
        let outputs = self.policy(errors).map(|policy| {
            let mut routed = BTreeMap::new();
            for &process_id in &tree {
                // Exited processes and system processes cannot be read; they have no route to show.
                let Ok(Some(endpoint_id)) = policy.output(process_id) else {
                    continue;
                };
                if matches!(change, GameAudioChange::ResetOutput) {
                    // Windows ends the session on the old output, so its volume is restored first.
                    if !release(process_id) {
                        routed.insert(endpoint_id.to_lowercase(), endpoint_id);
                        continue;
                    }
                    if let Err(error) = policy.set_output(process_id, None) {
                        errors.log(format!("reset-game-output-{process_id}"), error);
                        routed.insert(endpoint_id.to_lowercase(), endpoint_id);
                    }
                    continue;
                }
                routed.insert(endpoint_id.to_lowercase(), endpoint_id);
            }
            routed.into_values().collect::<Vec<_>>()
        });
        let outputs = outputs.map(|ids| {
            if ids.is_empty() {
                return Vec::new();
            }
            let devices = output_policy::output_devices().unwrap_or_else(|error| {
                errors.log("list-game-audio-outputs", error);
                Vec::new()
            });
            ids.into_iter()
                .map(|id| RoutedOutput {
                    name: devices
                        .iter()
                        .find(|device| same_endpoint(&device.id, &id))
                        .map(|device| device.name.clone()),
                    id,
                })
                .collect()
        });
        if matches!(change, GameAudioChange::ResetOutput)
            && outputs.as_ref().is_some_and(|outputs| !outputs.is_empty())
        {
            return Err("output_reset_failed".to_owned());
        }
        Ok(GameAudio {
            volume,
            outputs,
            isolated,
        })
    }
}
