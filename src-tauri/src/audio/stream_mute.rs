//! Keeps the stream audible: while a game is streamed, mute changes made outside Primula, such as in the
//! volume mixer, to the game's sessions or the remote service's capture session are undone.
//!
//! A mute change made through Primula, from the remote client or the home screen, becomes the state kept.
//! Sessions under background muting are left to it. Only playing sessions are corrected: an inactive one,
//! such as the session a game left on its previous output when routed to the dedicated one, has nothing
//! to capture, so a mute meant for the PC survives the stream.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::stream_volume::{process_tree, sessions};
use super::{ErrorLog, PRIMULA_AUDIO_EVENT_CONTEXT};
use crate::windows::processes::list_processes;

const CHECK_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stream {
    /// The process owning the streamed window; its process tree is captured.
    pub(super) game: u32,
    /// The remote service, whose capture session carries the stream's audio.
    pub(super) remote: u32,
}

struct Guarded {
    stream: Stream,
    /// The game's mute as last set through Primula. A stream starts unmuted, since it captures the game.
    game_muted: bool,
}

#[derive(Default)]
pub(super) struct StreamMuteGuard {
    guarded: Option<Guarded>,
    next_check: Option<Instant>,
}

impl StreamMuteGuard {
    /// Follows the current stream and undoes outside mute changes.
    /// `controlled` tells whether background muting controls a process's sessions.
    pub(super) fn tick(
        &mut self,
        stream: Option<Stream>,
        now: Instant,
        controlled: &dyn Fn(u32) -> bool,
        errors: &mut ErrorLog,
    ) {
        self.follow(stream);
        let Some(guarded) = &self.guarded else {
            return;
        };
        if self.next_check.is_some_and(|next| now < next) {
            return;
        }
        self.next_check = Some(now + CHECK_INTERVAL);
        check(guarded, controlled, errors);
    }

    /// Records a mute change made through Primula to the process trees of `roots`.
    pub(super) fn changed(
        &mut self,
        stream: Option<Stream>,
        roots: &[u32],
        muted: bool,
        errors: &mut ErrorLog,
    ) {
        self.follow(stream);
        let Some(guarded) = &mut self.guarded else {
            return;
        };
        let streamed = roots.contains(&guarded.stream.game)
            || match list_processes() {
                Ok(processes) => roots
                    .iter()
                    .any(|&root| process_tree(root, &processes).contains(&guarded.stream.game)),
                Err(error) => {
                    errors.log("guard-stream-mute-processes", error);
                    false
                }
            };
        if streamed {
            guarded.game_muted = muted;
        }
    }

    fn follow(&mut self, stream: Option<Stream>) {
        if self.guarded.as_ref().map(|guarded| guarded.stream) != stream {
            self.guarded = stream.map(|stream| Guarded {
                stream,
                game_muted: false,
            });
            self.next_check = None;
        }
    }
}

fn check(guarded: &Guarded, controlled: &dyn Fn(u32) -> bool, errors: &mut ErrorLog) {
    let processes = match list_processes() {
        Ok(processes) => processes,
        Err(error) => {
            errors.log("guard-stream-mute-processes", error);
            return;
        }
    };
    let game_tree = process_tree(guarded.stream.game, &processes);
    let mut targets = game_tree.clone();
    targets.insert(guarded.stream.remote);
    let sessions = match sessions(&targets) {
        Ok(sessions) => sessions,
        Err(error) => {
            errors.log("guard-stream-mute-sessions", error);
            return;
        }
    };
    for session in &sessions {
        let state = SessionState {
            process_id: session.process_id,
            active: session.active,
            muted: unsafe { session.volume.GetMute() }
                .map(|muted| muted.as_bool())
                .ok(),
        };
        if let Some(muted) = correction(state, &game_tree, guarded, controlled)
            && let Err(error) =
                unsafe { session.volume.SetMute(muted, &PRIMULA_AUDIO_EVENT_CONTEXT) }
        {
            errors.log("guard-stream-mute", error);
        }
    }
}

/// What the guard reads of a session.
#[derive(Clone, Copy)]
struct SessionState {
    process_id: u32,
    active: bool,
    /// `None` when the mute could not be read.
    muted: Option<bool>,
}

/// Returns the mute to restore when a playing session's mute differs from the state kept.
fn correction(
    state: SessionState,
    game_tree: &HashSet<u32>,
    guarded: &Guarded,
    controlled: &dyn Fn(u32) -> bool,
) -> Option<bool> {
    if !state.active || controlled(state.process_id) {
        return None;
    }
    let expected = if state.process_id == guarded.stream.remote {
        // The remote client cannot mute the capture, so it is always kept audible.
        false
    } else if game_tree.contains(&state.process_id) {
        guarded.game_muted
    } else {
        return None;
    };
    (state.muted? != expected).then_some(expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: Stream = Stream {
        game: 10,
        remote: 30,
    };

    fn guarded(game_muted: bool) -> Guarded {
        Guarded {
            stream: STREAM,
            game_muted,
        }
    }

    fn state(process_id: u32, active: bool, muted: Option<bool>) -> SessionState {
        SessionState {
            process_id,
            active,
            muted,
        }
    }

    fn corrections(
        states: &[SessionState],
        guarded: &Guarded,
        controlled: &dyn Fn(u32) -> bool,
    ) -> Vec<Option<bool>> {
        let tree = HashSet::from([10, 11]);
        states
            .iter()
            .map(|&state| correction(state, &tree, guarded, controlled))
            .collect()
    }

    #[test]
    fn undoes_outside_mutes_of_the_capture_and_the_game_tree() {
        let states = [
            state(10, true, Some(true)),
            state(11, true, Some(false)),
            state(30, true, Some(true)),
            state(40, true, Some(true)),
            state(11, true, None),
        ];
        assert_eq!(
            corrections(&states, &guarded(false), &|_| false),
            [Some(false), None, Some(false), None, None]
        );
    }

    #[test]
    fn keeps_the_game_mute_set_through_primula() {
        let states = [
            state(10, true, Some(true)),
            state(11, true, Some(false)),
            state(30, true, Some(true)),
        ];
        assert_eq!(
            corrections(&states, &guarded(true), &|_| false),
            [None, Some(true), Some(false)]
        );
    }

    #[test]
    fn leaves_sessions_under_background_muting() {
        let states = [state(10, true, Some(true)), state(11, true, Some(true))];
        assert_eq!(
            corrections(&states, &guarded(false), &|process_id| process_id == 10),
            [None, Some(false)]
        );
    }

    #[test]
    fn leaves_inactive_sessions_alone() {
        // Such as the sessions left on the speakers after routing to the dedicated output.
        let states = [state(10, false, Some(true)), state(30, false, Some(true))];
        assert_eq!(
            corrections(&states, &guarded(false), &|_| false),
            [None, None]
        );
    }

    #[test]
    fn records_changes_for_the_current_stream() {
        let mut guard = StreamMuteGuard::default();
        let mut errors = ErrorLog::default();
        let game_muted = |guard: &StreamMuteGuard| guard.guarded.as_ref().map(|g| g.game_muted);

        guard.changed(None, &[10], true, &mut errors);
        assert_eq!(game_muted(&guard), None);

        // A change made before the first poll of a stream is kept.
        guard.changed(Some(STREAM), &[10], true, &mut errors);
        assert_eq!(game_muted(&guard), Some(true));
        guard.follow(Some(STREAM));
        assert_eq!(game_muted(&guard), Some(true));
        guard.changed(Some(STREAM), &[10, 20], false, &mut errors);
        assert_eq!(game_muted(&guard), Some(false));

        // A new stream starts unmuted again.
        guard.changed(Some(STREAM), &[10], true, &mut errors);
        guard.follow(Some(Stream { game: 12, ..STREAM }));
        assert_eq!(game_muted(&guard), Some(false));
        guard.follow(None);
        assert_eq!(game_muted(&guard), None);
    }
}
