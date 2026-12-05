//! Remembers the volume of games run in Sandboxie.
//!
//! Windows does not persist per-application volume for sandboxed processes, so every launch starts at 100%.
//! The user's level is recorded per game and applied to each new audio session of the game.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{AudioState, ErrorLog};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
struct Level {
    volume: f32,
    muted: bool,
}

impl From<AudioState> for Level {
    fn from(state: AudioState) -> Self {
        Self {
            volume: state.volume,
            muted: state.muted,
        }
    }
}

impl From<Level> for AudioState {
    fn from(level: Level) -> Self {
        Self {
            volume: level.volume,
            muted: level.muted,
        }
    }
}

/// An audio session of a sandboxed game seen in one refresh, with the level the user chose for it.
pub(super) struct ObservedSession {
    pub(super) identifier: String,
    pub(super) game_id: String,
    pub(super) user_state: AudioState,
}

pub(super) struct SandboxVolumes {
    path: Option<PathBuf>,
    levels: HashMap<String, Level>,
    /// The user's level of each session seen in the previous refresh.
    observed: HashMap<String, AudioState>,
}

fn load_levels(path: &Path) -> Result<HashMap<String, Level>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(error) => Err(error.to_string()),
    }
}

fn save_levels(path: &Path, levels: &HashMap<String, Level>) -> Result<(), String> {
    let parent = path.parent().ok_or("Missing levels directory")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = parent.join(format!(
        ".sandboxie-audio-levels-{}.tmp",
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let bytes = serde_json::to_vec_pretty(levels).map_err(std::io::Error::other)?;
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|error| error.to_string())
}

impl SandboxVolumes {
    pub(super) fn load(path: Option<PathBuf>, errors: &mut ErrorLog) -> Self {
        let levels = match path.as_deref().map(load_levels) {
            Some(Ok(levels)) => levels,
            Some(Err(error)) => {
                errors.log("load-sandboxie-audio-levels", error);
                HashMap::new()
            }
            None => HashMap::new(),
        };
        Self {
            path,
            levels,
            observed: HashMap::new(),
        }
    }

    /// The level to apply to a session seen for the first time, if one was recorded for its game.
    pub(super) fn level_for_new_session(
        &self,
        identifier: &str,
        game_id: &str,
    ) -> Option<AudioState> {
        if self.observed.contains_key(identifier) {
            return None;
        }
        self.levels.get(game_id).copied().map(AudioState::from)
    }

    /// Records levels the user changed since the previous refresh. Sessions seen for the first time
    /// only set the starting point, so a game's own default never replaces the recorded level.
    pub(super) fn observe(
        &mut self,
        sessions: impl IntoIterator<Item = ObservedSession>,
        record: bool,
        errors: &mut ErrorLog,
    ) {
        let mut observed = HashMap::new();
        let mut changed = HashSet::new();
        for session in sessions {
            if let Some(previous) = self.observed.get(&session.identifier)
                && !previous.matches(session.user_state)
                && record
            {
                let level = Level::from(session.user_state);
                if self.levels.insert(session.game_id.clone(), level) != Some(level) {
                    changed.insert(session.game_id);
                }
            }
            observed.insert(session.identifier, session.user_state);
        }
        self.observed = observed;
        if !changed.is_empty()
            && let Some(path) = &self.path
            && let Err(error) = save_levels(path, &self.levels)
        {
            errors.log("save-sandboxie-audio-levels", error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(volume: f32, muted: bool) -> AudioState {
        AudioState { volume, muted }
    }

    fn session(identifier: &str, user_state: AudioState) -> ObservedSession {
        ObservedSession {
            identifier: identifier.to_owned(),
            game_id: "game".to_owned(),
            user_state,
        }
    }

    #[test]
    fn records_changes_and_applies_them_to_later_sessions() {
        let directory =
            std::env::temp_dir().join(format!("primula-sandbox-volume-{}", uuid::Uuid::new_v4()));
        let path = directory.join("levels.json");
        let mut errors = ErrorLog::default();
        let mut volumes = SandboxVolumes::load(Some(path.clone()), &mut errors);
        assert!(volumes.level_for_new_session("a", "game").is_none());

        // The first sighting is the game's default and is not recorded.
        volumes.observe([session("a", state(1.0, false))], true, &mut errors);
        assert!(!path.exists());
        volumes.observe([session("a", state(0.4, true))], true, &mut errors);
        assert!(volumes.level_for_new_session("a", "game").is_none());

        let restarted = SandboxVolumes::load(Some(path), &mut errors);
        let level = restarted.level_for_new_session("b", "game").unwrap();
        assert!(level.matches(state(0.4, true)));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn ignores_changes_while_disabled_and_forgets_ended_sessions() {
        let mut errors = ErrorLog::default();
        let mut volumes = SandboxVolumes::load(None, &mut errors);
        volumes.observe([session("a", state(1.0, false))], false, &mut errors);
        volumes.observe([session("a", state(0.5, false))], false, &mut errors);
        assert!(volumes.levels.is_empty());

        volumes.observe([session("a", state(0.3, false))], true, &mut errors);
        volumes.observe([], true, &mut errors);
        let level = volumes.level_for_new_session("a", "game").unwrap();
        assert!(level.matches(state(0.3, false)));
    }
}
