use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::{self, Write},
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;

const MAX_PENDING: usize = 8;

/// The stream's limits, chosen by the device that starts it and shared by every viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamQuality {
    #[default]
    Standard,
    /// Limits data use on metered connections. Text stays readable, since the mitigation keeps
    /// the full resolution until the bitrate drops below 1.5 Mbps.
    Saver,
}

impl StreamQuality {
    /// Bursts of 60 to 120 Mbps at scene changes made phones lose packets and wait for keyframes,
    /// even on a home Wi-Fi network, which froze the video for up to a second. Lower values blur the
    /// video for seconds after fades.
    pub fn max_bitrate(self) -> u32 {
        match self {
            Self::Standard => 40_000_000,
            Self::Saver => 3_000_000,
        }
    }

    /// The bitrate before the connection's bandwidth is measured. The estimate grows by only about 8%
    /// per second, so a low value keeps the video blurred for many seconds.
    pub fn start_bitrate(self) -> u32 {
        match self {
            Self::Standard => 8_000_000,
            Self::Saver => 2_048_000,
        }
    }

    /// The bitrate congestion control does not go below. It cuts its estimate to 85% of what was
    /// received over the last second, which is little when a still image starts to move, so the video
    /// could drop to 360p on a fast connection. Slow connections are left to the data saver, which
    /// keeps the default of `webrtcsink`.
    pub fn min_bitrate(self) -> u32 {
        match self {
            Self::Standard => 4_000_000,
            Self::Saver => 1_000,
        }
    }

    pub fn framerate(self) -> u32 {
        match self {
            Self::Standard => 60,
            Self::Saver => 30,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ClientAction {
    Games {
        offset: u32,
    },
    GameStatus {},
    Thumbnail {
        game_id: String,
        /// The version of the image the device already has, which is not sent again.
        #[serde(skip_serializing_if = "Option::is_none")]
        version: Option<String>,
    },
    /// What a game's details show: its brand and links, and the playtime of each day and of one.
    GameDetails {
        game_id: String,
        /// The day whose playtime is shown in full, or the last one with any.
        #[serde(skip_serializing_if = "Option::is_none")]
        date: Option<String>,
    },
    /// The icon of the game's executable as an .ico file, for a shortcut on another PC.
    GameIcon {
        game_id: String,
    },
    Launch {
        game_id: String,
    },
    TerminateGame {
        game_id: String,
    },
    PrepareStream {
        game_id: String,
        confirmation: Option<String>,
        quality: Option<StreamQuality>,
    },
    StartStream {
        game_id: String,
        quality: StreamQuality,
    },
    StopStream {},
    CurrentGame {},
    PrepareTerminate {},
    Terminate {
        target_id: String,
    },
    CloseGame {
        target_id: String,
    },
    GameVolume {},
    SetGameVolume {
        percent: Option<u8>,
        muted: Option<bool>,
    },
    ResetCaptureVolume {},
    SetGameIsolation {
        enabled: bool,
    },
    /// Saves a screenshot of the streamed game's window on the PC.
    TakeScreenshot {},
    /// The game's screenshots by file name, newest first.
    ScreenshotList {
        game_id: String,
    },
    /// A JPEG of one screenshot: a small one for the list, or a larger one to view it with.
    ScreenshotImage {
        game_id: String,
        name: String,
        preview: bool,
    },
    /// The part of a screenshot's file from `offset`, which is sent in parts as it was saved.
    ScreenshotFile {
        game_id: String,
        name: String,
        offset: u64,
    },
    SandboxieReminder {},
    ContinueSandboxieReminder {},
}

#[derive(Serialize)]
struct ClientEvent<'a> {
    event: &'static str,
    id: u64,
    request: &'a ClientAction,
}

struct Pending {
    device_id: String,
    claimed: bool,
    reply: oneshot::Sender<Result<Value, String>>,
}

#[derive(Default)]
struct State {
    next_id: u64,
    pending: HashMap<u64, Pending>,
}

#[derive(Default)]
pub(crate) struct ClientRequests {
    state: Mutex<State>,
}

pub(crate) struct RequestGuard {
    requests: Arc<ClientRequests>,
    id: u64,
}

impl Drop for RequestGuard {
    fn drop(&mut self) {
        match self.requests.state.lock() {
            Ok(mut state) => {
                state.pending.remove(&self.id);
            }
            Err(error) => eprintln!("Failed to clean up client request: {error}"),
        }
    }
}

impl ClientRequests {
    pub(crate) fn submit(
        self: &Arc<Self>,
        device_id: String,
        request: ClientAction,
    ) -> Result<(RequestGuard, oneshot::Receiver<Result<Value, String>>), String> {
        self.submit_with(device_id, request, |event| {
            let mut output = io::stdout().lock();
            serde_json::to_writer(&mut output, event).map_err(|error| error.to_string())?;
            output.write_all(b"\n").map_err(|error| error.to_string())?;
            output.flush().map_err(|error| error.to_string())
        })
    }

    fn submit_with(
        self: &Arc<Self>,
        device_id: String,
        request: ClientAction,
        emit: impl FnOnce(&ClientEvent<'_>) -> Result<(), String>,
    ) -> Result<(RequestGuard, oneshot::Receiver<Result<Value, String>>), String> {
        let (reply, receiver) = oneshot::channel();
        let id = {
            let mut state = self.state.lock().map_err(|error| error.to_string())?;
            if state.pending.len() >= MAX_PENDING {
                return Err("Too many pending client requests".to_owned());
            }
            state.next_id = state
                .next_id
                .checked_add(1)
                .ok_or("Client request ID exhausted")?;
            let id = state.next_id;
            state.pending.insert(
                id,
                Pending {
                    device_id,
                    claimed: false,
                    reply,
                },
            );
            id
        };
        let guard = RequestGuard {
            requests: Arc::clone(self),
            id,
        };
        emit(&ClientEvent {
            event: "client_request",
            id,
            request: &request,
        })?;
        Ok((guard, receiver))
    }

    pub(crate) fn claim(
        &self,
        id: u64,
        device_exists: impl FnOnce(&str) -> Result<bool, String>,
    ) -> Result<String, String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        let pending = state.pending.get_mut(&id).ok_or("Client request expired")?;
        if pending.claimed || pending.reply.is_closed() {
            return Err("Client request is no longer available".to_owned());
        }
        if !device_exists(&pending.device_id)? {
            let pending = state.pending.remove(&id).expect("pending request exists");
            if pending
                .reply
                .send(Err("Device registration was revoked".to_owned()))
                .is_err()
            {
                return Err("Client request expired".to_owned());
            }
            return Err("Device registration was revoked".to_owned());
        }
        pending.claimed = true;
        Ok(pending.device_id.clone())
    }

    pub(crate) fn complete(&self, id: u64, result: Result<Value, String>) -> Result<(), String> {
        let pending = self
            .state
            .lock()
            .map_err(|error| error.to_string())?
            .pending
            .remove(&id)
            .ok_or("Client request expired")?;
        if !pending.claimed {
            return Err("Client request was not claimed".to_owned());
        }
        pending
            .reply
            .send(result)
            .map_err(|_| "Client request expired".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_must_be_live_and_registered_before_claiming() {
        let requests = Arc::new(ClientRequests::default());
        let (guard, mut receiver) = requests
            .submit_with("device".into(), ClientAction::Games { offset: 0 }, |_| {
                Ok(())
            })
            .unwrap();
        requests.claim(guard.id, |id| Ok(id == "device")).unwrap();
        assert!(requests.claim(guard.id, |_| Ok(true)).is_err());
        requests
            .complete(guard.id, Ok(serde_json::json!({"games": []})))
            .unwrap();
        assert_eq!(
            receiver.try_recv().unwrap().unwrap(),
            serde_json::json!({"games": []})
        );
        assert!(requests.claim(guard.id, |_| Ok(true)).is_err());
    }

    #[test]
    fn revoked_device_is_rejected_without_dispatch() {
        let requests = Arc::new(ClientRequests::default());
        let (guard, mut receiver) = requests
            .submit_with("device".into(), ClientAction::Games { offset: 0 }, |_| {
                Ok(())
            })
            .unwrap();
        assert!(requests.claim(guard.id, |_| Ok(false)).is_err());
        assert_eq!(
            receiver.try_recv().unwrap().unwrap_err(),
            "Device registration was revoked"
        );
    }

    #[test]
    fn expired_requests_cannot_be_claimed_and_capacity_is_bounded() {
        let requests = Arc::new(ClientRequests::default());
        let mut guards = Vec::new();
        for _ in 0..MAX_PENDING {
            guards.push(
                requests
                    .submit_with("device".into(), ClientAction::StopStream {}, |_| Ok(()))
                    .unwrap(),
            );
        }
        assert!(
            requests
                .submit_with("device".into(), ClientAction::StopStream {}, |_| Ok(()))
                .is_err()
        );
        let (guard, receiver) = guards.pop().unwrap();
        let id = guard.id;
        drop(receiver);
        assert!(requests.claim(id, |_| Ok(true)).is_err());
        drop(guard);
        assert!(requests.claim(id, |_| Ok(true)).is_err());
        assert!(
            requests
                .submit_with("device".into(), ClientAction::StopStream {}, |_| Ok(()))
                .is_ok()
        );
    }
}
