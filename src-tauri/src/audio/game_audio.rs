//! Volume, mute, and output routing of a running game, controlled from the home screen.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use super::ErrorLog;
use super::output_policy::{self, PolicyConfig, same_endpoint};
use super::stream_volume::{self, StreamVolume, VolumeChange, process_tree};
use crate::windows::processes::ProcessInfo;

/// How long a process's output route is reused; reading it for every process each second is costly.
const ROUTE_REFRESH_INTERVAL: Duration = Duration::from_secs(5);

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
    /// The output each process was routed to when last read, and when it was read.
    routes: HashMap<u32, (Instant, Option<String>)>,
}

fn game_tree(roots: &[u32], processes: &[ProcessInfo]) -> HashSet<u32> {
    roots
        .iter()
        .flat_map(|&root| process_tree(root, processes))
        .collect()
}

impl GameAudioControl {
    /// Reads the audio of several games, listing the audio sessions once for all of them.
    pub(super) fn read_many(
        &mut self,
        games: &[Vec<u32>],
        processes: &[ProcessInfo],
        isolated_process: Option<u32>,
        errors: &mut ErrorLog,
    ) -> Vec<Result<GameAudio, String>> {
        let trees: Vec<_> = games
            .iter()
            .map(|roots| game_tree(roots, processes))
            .collect();
        let all: HashSet<u32> = trees.iter().flatten().copied().collect();
        let sessions = match stream_volume::sessions(&all) {
            Ok(sessions) => sessions,
            Err(error) => return trees.iter().map(|_| Err(error.to_string())).collect(),
        };
        trees
            .iter()
            .map(|tree| {
                let volume = stream_volume::read_sessions(
                    sessions
                        .iter()
                        .filter(|session| tree.contains(&session.process_id)),
                )?;
                let outputs =
                    self.routed_outputs(tree, GameAudioChange::Read, &mut |_| true, errors);
                Ok(GameAudio {
                    volume,
                    outputs: named_outputs(outputs, errors),
                    isolated: isolated_process.is_some_and(|process_id| tree.contains(&process_id)),
                })
            })
            .collect()
    }

    /// Lists the outputs other than the default that the processes are routed to, and with
    /// `ResetOutput` sends them back to the default output; `None` when routing cannot be read.
    fn routed_outputs(
        &mut self,
        tree: &HashSet<u32>,
        change: GameAudioChange,
        release: &mut dyn FnMut(u32) -> bool,
        errors: &mut ErrorLog,
    ) -> Option<Vec<String>> {
        if self.policy.is_none() {
            match PolicyConfig::new() {
                Ok(policy) => self.policy = Some(policy),
                Err(error) => errors.log("game-audio-routing", error),
            }
        }
        let policy = self.policy.as_ref()?;
        let now = Instant::now();
        let reset = matches!(change, GameAudioChange::ResetOutput);
        self.routes
            .retain(|_, (read_at, _)| now.duration_since(*read_at) < ROUTE_REFRESH_INTERVAL);
        let mut routed = BTreeMap::new();
        for &process_id in tree {
            let endpoint = match self.routes.get(&process_id) {
                Some((_, endpoint)) if !reset => endpoint.clone(),
                _ => {
                    // Exited processes and system processes cannot be read; they have no route to show.
                    let endpoint = policy.output(process_id).ok().flatten();
                    self.routes.insert(process_id, (now, endpoint.clone()));
                    endpoint
                }
            };
            let Some(endpoint_id) = endpoint else {
                continue;
            };
            if reset {
                self.routes.remove(&process_id);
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
        Some(routed.into_values().collect())
    }

    /// Reads or changes the audio of the given game processes and their descendants.
    /// `isolated_process` is the streamed game kept off the PC; its output is left to the stream.
    /// `release` is called with each process just before its output is reset; the reset is skipped
    /// for a process whose volume could not be restored.
    pub(super) fn control(
        &mut self,
        roots: &[u32],
        processes: &[ProcessInfo],
        change: GameAudioChange,
        isolated_process: Option<u32>,
        release: &mut dyn FnMut(u32) -> bool,
        errors: &mut ErrorLog,
    ) -> Result<GameAudio, String> {
        let tree = game_tree(roots, processes);
        let isolated = isolated_process.is_some_and(|process_id| tree.contains(&process_id));
        let volume_change = match change {
            GameAudioChange::Volume(change) => change,
            GameAudioChange::ResetOutput if isolated => return Err("output_isolated".to_owned()),
            _ => VolumeChange::default(),
        };
        let volume = stream_volume::control_processes(&tree, volume_change)?;
        let outputs = named_outputs(self.routed_outputs(&tree, change, release, errors), errors);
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

/// Names the routed outputs, leaving the name out for a device that is disconnected or disabled.
fn named_outputs(ids: Option<Vec<String>>, errors: &mut ErrorLog) -> Option<Vec<RoutedOutput>> {
    let ids = ids?;
    if ids.is_empty() {
        return Some(Vec::new());
    }
    let devices = output_policy::output_devices().unwrap_or_else(|error| {
        errors.log("list-game-audio-outputs", error);
        Vec::new()
    });
    Some(
        ids.into_iter()
            .map(|id| RoutedOutput {
                name: devices
                    .iter()
                    .find(|device| same_endpoint(&device.id, &id))
                    .map(|device| device.name.clone()),
                id,
            })
            .collect(),
    )
}
