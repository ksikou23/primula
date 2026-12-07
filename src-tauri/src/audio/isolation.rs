//! Keeps the streamed game silent on the PC by routing it to a dedicated output and muting that output.
//!
//! The stream captures the game's process tree regardless of its output, so the remote side still hears it.
//! Windows persists per-application routes, so every change is journaled first and undone when the stream ends,
//! at startup, or for routes of exited processes, the next time the game runs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;

use super::ErrorLog;
use super::output_policy::{self, PolicyConfig, same_endpoint};
use super::stream_volume::process_tree;
use crate::windows::processes::{ProcessInfo, list_processes};

const SCAN_INTERVAL: Duration = Duration::from_secs(1);
/// How often routes left by exited processes are looked for without a new audio session being
/// reported; listing the processes takes several milliseconds.
const RESTORE_SCAN_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Journal {
    device: Option<DeviceRecord>,
    routes: Vec<RouteRecord>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceRecord {
    endpoint_id: String,
    original_muted: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct RouteRecord {
    executable_path: String,
    endpoint_id: String,
    previous: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Target {
    pub(super) process_id: u32,
    pub(super) endpoint_id: String,
}

/// Why a per-application route could not be read or changed.
#[derive(Debug, PartialEq)]
pub(super) enum RouteError {
    /// The process has not opened audio yet; Windows keeps routes only for processes that have.
    NoAudio,
    Failed(String),
}

impl std::fmt::Display for RouteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAudio => formatter.write_str("The process has not opened audio yet"),
            Self::Failed(error) => formatter.write_str(error),
        }
    }
}

impl From<String> for RouteError {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

pub(super) trait Backend {
    fn default_output(&mut self) -> Result<String, String>;
    fn endpoint_muted(&mut self, endpoint_id: &str) -> Result<bool, String>;
    fn set_endpoint_muted(&mut self, endpoint_id: &str, muted: bool) -> Result<(), String>;
    /// Fails when this Windows version does not offer per-application routing.
    fn routing_available(&mut self) -> Result<(), String>;
    fn output(&mut self, process_id: u32) -> Result<Option<String>, RouteError>;
    fn set_output(&mut self, process_id: u32, endpoint_id: Option<&str>) -> Result<(), RouteError>;
    fn processes(&mut self) -> Result<Vec<ProcessInfo>, String>;
    fn executable_path(&mut self, process_id: u32) -> Result<String, String>;
}

#[derive(Default)]
pub(super) struct SystemBackend {
    policy: Option<PolicyConfig>,
    /// The last output whose mute was used, kept as the dedicated output's mute is read on every poll
    /// while streaming. Dropped when a call on it fails, such as after the output was removed.
    endpoint: Option<(String, IAudioEndpointVolume)>,
}

impl SystemBackend {
    fn policy(&mut self) -> Result<&PolicyConfig, String> {
        if self.policy.is_none() {
            self.policy = Some(PolicyConfig::new().map_err(|error| {
                format!("Per-application audio routing is unavailable: {error}")
            })?);
        }
        Ok(self.policy.as_ref().expect("initialized above"))
    }

    fn with_endpoint<T>(
        &mut self,
        endpoint_id: &str,
        call: impl FnOnce(&IAudioEndpointVolume) -> windows::core::Result<T>,
    ) -> Result<T, String> {
        let volume = match &self.endpoint {
            Some((cached, volume)) if same_endpoint(cached, endpoint_id) => volume.clone(),
            _ => {
                let volume = output_policy::endpoint_volume(endpoint_id)
                    .map_err(|error| error.to_string())?;
                self.endpoint = Some((endpoint_id.to_owned(), volume.clone()));
                volume
            }
        };
        call(&volume).map_err(|error| {
            self.endpoint = None;
            error.to_string()
        })
    }
}

/// Windows answers E_INVALIDARG for a process that has not opened audio yet.
fn route_error(error: windows::core::Error) -> RouteError {
    if error.code() == E_INVALIDARG {
        RouteError::NoAudio
    } else {
        RouteError::Failed(error.to_string())
    }
}

impl Backend for SystemBackend {
    fn default_output(&mut self) -> Result<String, String> {
        output_policy::default_output()
    }

    fn endpoint_muted(&mut self, endpoint_id: &str) -> Result<bool, String> {
        self.with_endpoint(endpoint_id, |volume| {
            unsafe { volume.GetMute() }.map(|muted| muted.as_bool())
        })
    }

    fn set_endpoint_muted(&mut self, endpoint_id: &str, muted: bool) -> Result<(), String> {
        self.with_endpoint(endpoint_id, |volume| unsafe {
            volume.SetMute(muted, std::ptr::null())
        })
    }

    fn routing_available(&mut self) -> Result<(), String> {
        self.policy().map(|_| ())
    }

    fn output(&mut self, process_id: u32) -> Result<Option<String>, RouteError> {
        self.policy()?.output(process_id).map_err(route_error)
    }

    fn set_output(&mut self, process_id: u32, endpoint_id: Option<&str>) -> Result<(), RouteError> {
        self.policy()?
            .set_output(process_id, endpoint_id)
            .map_err(route_error)
    }

    fn processes(&mut self) -> Result<Vec<ProcessInfo>, String> {
        list_processes().map_err(|error| error.to_string())
    }

    fn executable_path(&mut self, process_id: u32) -> Result<String, String> {
        crate::windows::executable_path(process_id).map_err(|error| format!("{error:?}"))
    }
}

/// Why the game could not be kept off the PC, as reported to the remote client.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IsolationError {
    /// No dedicated output is chosen in the settings.
    NoDevice,
    /// The dedicated output is the default output, so muting it would silence the PC.
    DefaultDevice,
    /// The dedicated output is disconnected or disabled.
    DeviceUnavailable,
    /// Windows refused per-application routing.
    RoutingUnavailable,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum IsolationStatus {
    Inactive,
    Active,
    Failed(IsolationError),
}

struct Active {
    target: Target,
    /// Routed processes and their executables.
    routed: HashMap<u32, String>,
    /// Set when the game's own process could not be routed.
    error: Option<IsolationError>,
}

/// The muted dedicated output, read before a step of the audio worker; see [`OutputIsolation::keep_device_muted`].
#[must_use]
pub(super) struct DeviceWatch {
    endpoint_id: String,
}

pub(super) struct OutputIsolation<B> {
    backend: B,
    path: Option<PathBuf>,
    journal: Journal,
    active: Option<Active>,
    /// A target that failed to start; it is not retried until the target changes.
    failed: Option<(Target, IsolationError)>,
    next_scan: Instant,
    next_restore_scan: Instant,
    /// An audio session was created since the last scan, so a process with a route to restore may
    /// have started.
    sessions_created: bool,
    /// A process with a route to restore still runs, such as one waiting for its volume to be
    /// restored first, so it is tried again at the next scan.
    restore_soon: bool,
}

fn same_path(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn load_journal(path: &Path) -> Result<Journal, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Journal::default()),
        Err(error) => Err(error.to_string()),
    }
}

fn save_journal(path: &Path, journal: &Journal) -> Result<(), String> {
    if journal.device.is_none() && journal.routes.is_empty() {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        };
    }
    let parent = path.parent().ok_or("Missing journal directory")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = parent.join(format!(".audio-isolation-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let bytes = serde_json::to_vec_pretty(journal).map_err(std::io::Error::other)?;
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|error| error.to_string())
}

impl<B: Backend> OutputIsolation<B> {
    pub(super) fn load(backend: B, path: Option<PathBuf>, errors: &mut ErrorLog) -> Self {
        let journal = match path.as_deref().map(load_journal) {
            Some(Ok(journal)) => journal,
            Some(Err(error)) => {
                errors.log("load-audio-isolation-journal", error);
                Journal::default()
            }
            None => Journal::default(),
        };
        let mut isolation = Self {
            backend,
            path,
            journal,
            active: None,
            failed: None,
            next_scan: Instant::now(),
            next_restore_scan: Instant::now(),
            sessions_created: false,
            restore_soon: false,
        };
        isolation.restore_device(errors);
        isolation
    }

    fn save(&self) -> Result<(), String> {
        match &self.path {
            Some(path) => save_journal(path, &self.journal),
            None => Ok(()),
        }
    }

    /// `release` is called with each process just before its output changes, so its session volume
    /// can be restored while the session still exists. When it fails, moving the game back to its
    /// previous output waits for the next scan; routing to the dedicated output does not wait,
    /// as the game would otherwise be heard on the PC.
    pub(super) fn update(
        &mut self,
        target: Option<Target>,
        now: Instant,
        release: &mut dyn FnMut(u32) -> bool,
        errors: &mut ErrorLog,
    ) {
        if self
            .active
            .as_ref()
            .is_some_and(|active| Some(&active.target) != target.as_ref())
        {
            self.stop(release, errors);
        }
        if self.failed.as_ref().map(|(failed, _)| failed) != target.as_ref() {
            self.failed = None;
        }
        if let Some(target) = target
            && self.active.is_none()
            && self.failed.is_none()
        {
            match self.start(&target) {
                Ok(()) => self.next_scan = now,
                Err((code, error)) => {
                    errors.log(format!("start-audio-isolation-{code:?}"), error);
                    self.failed = Some((target, code));
                }
            }
        }
        // While isolating, new processes of the game are routed soon, and a running process is
        // moved back soon. A route left by an exited process matters only once its executable plays
        // audio again, so it is looked for when an audio session is created, and occasionally in
        // case that was not reported.
        let due = if self.active.is_some() || self.journal.device.is_some() {
            now >= self.next_scan
        } else {
            !self.journal.routes.is_empty()
                && (self.sessions_created
                    || now >= self.next_restore_scan
                    || (self.restore_soon && now >= self.next_scan))
        };
        if due {
            self.next_scan = now + SCAN_INTERVAL;
            self.next_restore_scan = now + RESTORE_SCAN_INTERVAL;
            self.sessions_created = false;
            self.scan(release, errors);
        }
    }

    /// Reports that an audio session was created, so routes left by exited processes are looked for.
    pub(super) fn sessions_created(&mut self) {
        self.sessions_created = true;
    }

    /// Reads the dedicated output's mute before a step that may unmute audio sessions.
    /// Returns `None` unless isolating with the output muted.
    pub(super) fn watch_device(&mut self, errors: &mut ErrorLog) -> Option<DeviceWatch> {
        let endpoint_id = self.active.as_ref()?.target.endpoint_id.clone();
        match self.backend.endpoint_muted(&endpoint_id) {
            Ok(muted) => muted.then_some(DeviceWatch { endpoint_id }),
            Err(error) => {
                errors.log("read-audio-isolation-device", error);
                None
            }
        }
    }

    /// Mutes the dedicated output again when it was unmuted during the step `watch` was read before.
    /// Windows unmutes an output when one of its sessions is unmuted, as Primula does when it follows
    /// the remote client, keeps the stream audible or ends background muting; the game would then be
    /// heard on the PC. An unmute the user makes between steps is left as is.
    pub(super) fn keep_device_muted(&mut self, watch: Option<DeviceWatch>, errors: &mut ErrorLog) {
        let Some(DeviceWatch { endpoint_id }) = watch else {
            return;
        };
        if !self
            .active
            .as_ref()
            .is_some_and(|active| same_endpoint(&active.target.endpoint_id, &endpoint_id))
        {
            return;
        }
        match self.backend.endpoint_muted(&endpoint_id) {
            Ok(true) => {}
            Ok(false) => {
                if let Err(error) = self.backend.set_endpoint_muted(&endpoint_id, true) {
                    errors.log("keep-audio-isolation-device-muted", error);
                }
            }
            Err(error) => errors.log("read-audio-isolation-device", error),
        }
    }

    /// The game process currently routed to the muted dedicated output, if any.
    pub(super) fn active_process(&self) -> Option<u32> {
        self.active.as_ref().map(|active| active.target.process_id)
    }

    /// Reports whether the game of `process_id` is kept off the PC.
    pub(super) fn status(&self, process_id: u32) -> IsolationStatus {
        if let Some(active) = &self.active
            && active.target.process_id == process_id
        {
            return active
                .error
                .map_or(IsolationStatus::Active, IsolationStatus::Failed);
        }
        match &self.failed {
            Some((target, code)) if target.process_id == process_id => {
                IsolationStatus::Failed(*code)
            }
            _ => IsolationStatus::Inactive,
        }
    }

    fn start(&mut self, target: &Target) -> Result<(), (IsolationError, String)> {
        let failed = |error| (IsolationError::Failed, error);
        let default = self.backend.default_output().map_err(failed)?;
        if same_endpoint(&default, &target.endpoint_id) {
            return Err((
                IsolationError::DefaultDevice,
                "The dedicated output is the default output".to_owned(),
            ));
        }
        let muted = self
            .backend
            .endpoint_muted(&target.endpoint_id)
            .map_err(|error| (IsolationError::DeviceUnavailable, error))?;
        // Check routing before muting anything, so an unsupported Windows version changes nothing.
        // The game itself may not have opened audio yet, so it is routed by the scans that follow.
        self.backend
            .routing_available()
            .map_err(|error| (IsolationError::RoutingUnavailable, error))?;
        if self.journal.device.is_none() {
            self.journal.device = Some(DeviceRecord {
                endpoint_id: target.endpoint_id.clone(),
                original_muted: muted,
            });
            self.save().map_err(failed)?;
        }
        if !muted {
            self.backend
                .set_endpoint_muted(&target.endpoint_id, true)
                .map_err(failed)?;
        }
        self.active = Some(Active {
            target: target.clone(),
            routed: HashMap::new(),
            error: None,
        });
        Ok(())
    }

    /// Undoes the routes and the device mute, leaving anything the user changed meanwhile.
    pub(super) fn stop(&mut self, release: &mut dyn FnMut(u32) -> bool, errors: &mut ErrorLog) {
        let Some(active) = self.active.take() else {
            return;
        };
        for (&process_id, executable) in &active.routed {
            let Some(index) = self
                .journal
                .routes
                .iter()
                .position(|route| same_path(&route.executable_path, executable))
            else {
                continue;
            };
            if self.restore_route(process_id, index, release, errors) {
                self.journal.routes.remove(index);
            }
        }
        // Processes still routed may be running, waiting for their volume to be restored.
        self.restore_soon = !self.journal.routes.is_empty();
        if let Err(error) = self.save() {
            errors.log("save-audio-isolation-journal", error);
        }
        self.restore_device(errors);
    }

    /// Returns whether the route record is settled, either restored or changed by the user.
    fn restore_route(
        &mut self,
        process_id: u32,
        index: usize,
        release: &mut dyn FnMut(u32) -> bool,
        errors: &mut ErrorLog,
    ) -> bool {
        let route = self.journal.routes[index].clone();
        // An exited process ID may report no route or belong to another program; restore when the game runs again.
        if !self
            .backend
            .executable_path(process_id)
            .is_ok_and(|path| same_path(&path, &route.executable_path))
        {
            return false;
        }
        match self.backend.output(process_id) {
            Ok(Some(current)) if same_endpoint(&current, &route.endpoint_id) => {
                if !release(process_id) {
                    return false;
                }
                match self
                    .backend
                    .set_output(process_id, route.previous.as_deref())
                {
                    Ok(()) => true,
                    Err(error) => {
                        errors.log(format!("restore-audio-route-{process_id}"), error);
                        false
                    }
                }
            }
            Ok(_) => true,
            // The process exited; restore when the game runs again.
            Err(_) => false,
        }
    }

    fn restore_device(&mut self, errors: &mut ErrorLog) {
        if self.active.is_some() {
            return;
        }
        let Some(device) = self.journal.device.clone() else {
            return;
        };
        let restored = match self.backend.endpoint_muted(&device.endpoint_id) {
            Ok(true) if !device.original_muted => self
                .backend
                .set_endpoint_muted(&device.endpoint_id, false)
                .map_err(|error| errors.log("restore-audio-isolation-device", error))
                .is_ok(),
            Ok(_) => true,
            Err(error) => {
                errors.log("read-audio-isolation-device", error);
                false
            }
        };
        if restored {
            self.journal.device = None;
            if let Err(error) = self.save() {
                errors.log("save-audio-isolation-journal", error);
            }
        }
    }

    fn scan(&mut self, release: &mut dyn FnMut(u32) -> bool, errors: &mut ErrorLog) {
        let processes = match self.backend.processes() {
            Ok(processes) => processes,
            Err(error) => {
                errors.log("list-audio-isolation-processes", error);
                return;
            }
        };
        if let Some(active) = &self.active {
            let pending: Vec<u32> = process_tree(active.target.process_id, &processes)
                .into_iter()
                .filter(|process_id| !active.routed.contains_key(process_id))
                .collect();
            for process_id in pending {
                self.route(process_id, release, errors);
            }
        } else {
            self.restore_device(errors);
        }
        self.restore_pending_routes(&processes, release, errors);
    }

    fn route(
        &mut self,
        process_id: u32,
        release: &mut dyn FnMut(u32) -> bool,
        errors: &mut ErrorLog,
    ) {
        let Some(active) = &self.active else {
            return;
        };
        let endpoint_id = active.target.endpoint_id.clone();
        let result = (|| -> Result<String, RouteError> {
            let executable = self.backend.executable_path(process_id)?;
            let previous = self.backend.output(process_id)?;
            if !self
                .journal
                .routes
                .iter()
                .any(|route| same_path(&route.executable_path, &executable))
            {
                self.journal.routes.push(RouteRecord {
                    executable_path: executable.clone(),
                    endpoint_id: endpoint_id.clone(),
                    previous,
                });
                self.save()?;
            }
            // Routed even if the volume could not be restored, so the game is not heard on the PC.
            release(process_id);
            self.backend.set_output(process_id, Some(&endpoint_id))?;
            Ok(executable)
        })();
        // A process without audio is retried every scan until it opens audio.
        if result == Err(RouteError::NoAudio) {
            return;
        }
        let failed = result.is_err();
        let executable = result.unwrap_or_else(|error| {
            errors.log(format!("route-audio-isolation-{process_id}"), error);
            String::new()
        });
        // Failed processes are not retried, to avoid repeating the error every scan.
        if let Some(active) = &mut self.active {
            if failed && process_id == active.target.process_id {
                active.error = Some(IsolationError::RoutingUnavailable);
            }
            active.routed.insert(process_id, executable);
        }
    }

    /// Restores routes left by exited processes once a process of the same executable runs again.
    fn restore_pending_routes(
        &mut self,
        processes: &[ProcessInfo],
        release: &mut dyn FnMut(u32) -> bool,
        errors: &mut ErrorLog,
    ) {
        let owned: HashSet<String> = self
            .active
            .as_ref()
            .map(|active| {
                active
                    .routed
                    .values()
                    .map(|path| path.to_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        let mut index = 0;
        let mut changed = false;
        let mut waiting = false;
        while index < self.journal.routes.len() {
            let route = self.journal.routes[index].clone();
            if owned.contains(&route.executable_path.to_lowercase()) {
                index += 1;
                continue;
            }
            let name = file_name(&route.executable_path);
            let process_id = processes
                .iter()
                .filter(|process| process.name.eq_ignore_ascii_case(name))
                .map(|process| process.id)
                .find(|&process_id| {
                    self.backend
                        .executable_path(process_id)
                        .is_ok_and(|path| same_path(&path, &route.executable_path))
                });
            if let Some(process_id) = process_id
                && self.restore_route(process_id, index, release, errors)
            {
                self.journal.routes.remove(index);
                changed = true;
            } else {
                waiting |= process_id.is_some();
                index += 1;
            }
        }
        self.restore_soon = waiting;
        if changed && let Err(error) = self.save() {
            errors.log("save-audio-isolation-journal", error);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    #[derive(Default)]
    struct FakeBackend {
        default: String,
        muted: HashMap<String, bool>,
        outputs: HashMap<String, Option<String>>,
        processes: Vec<(u32, u32, String)>,
        fail_output: bool,
        unsupported: bool,
        /// Processes that have not opened audio yet.
        silent: HashSet<u32>,
        missing: bool,
        /// Route changes, shared with the release callback to check their order.
        events: Rc<RefCell<Vec<String>>>,
        /// How often the processes were listed.
        process_lists: usize,
    }

    impl FakeBackend {
        fn path(&self, process_id: u32) -> Result<String, String> {
            self.processes
                .iter()
                .find(|(id, _, _)| *id == process_id)
                .map(|(_, _, path)| path.clone())
                .ok_or_else(|| "exited".to_owned())
        }
    }

    impl Backend for FakeBackend {
        fn default_output(&mut self) -> Result<String, String> {
            Ok(self.default.clone())
        }
        fn endpoint_muted(&mut self, endpoint_id: &str) -> Result<bool, String> {
            if self.missing {
                return Err("not found".to_owned());
            }
            Ok(*self.muted.get(endpoint_id).unwrap_or(&false))
        }
        fn set_endpoint_muted(&mut self, endpoint_id: &str, muted: bool) -> Result<(), String> {
            self.muted.insert(endpoint_id.to_owned(), muted);
            Ok(())
        }
        fn routing_available(&mut self) -> Result<(), String> {
            if self.unsupported {
                return Err("unsupported".to_owned());
            }
            Ok(())
        }
        fn output(&mut self, process_id: u32) -> Result<Option<String>, RouteError> {
            let path = self.path(process_id)?;
            if self.silent.contains(&process_id) {
                return Err(RouteError::NoAudio);
            }
            Ok(self.outputs.get(&path.to_lowercase()).cloned().flatten())
        }
        fn set_output(
            &mut self,
            process_id: u32,
            endpoint_id: Option<&str>,
        ) -> Result<(), RouteError> {
            if self.fail_output {
                return Err(RouteError::Failed("unavailable".to_owned()));
            }
            if self.silent.contains(&process_id) {
                return Err(RouteError::NoAudio);
            }
            let path = self.path(process_id)?;
            self.events.borrow_mut().push(format!("route {process_id}"));
            self.outputs
                .insert(path.to_lowercase(), endpoint_id.map(str::to_owned));
            Ok(())
        }
        fn processes(&mut self) -> Result<Vec<ProcessInfo>, String> {
            self.process_lists += 1;
            Ok(self
                .processes
                .iter()
                .map(|(id, parent_id, path)| ProcessInfo {
                    id: *id,
                    parent_id: *parent_id,
                    name: file_name(path).to_owned(),
                })
                .collect())
        }
        fn executable_path(&mut self, process_id: u32) -> Result<String, String> {
            self.path(process_id)
        }
    }

    const GAME: &str = r"C:\Games\Game.exe";
    const MOVIE: &str = r"C:\Games\movie.exe";

    fn backend() -> FakeBackend {
        FakeBackend {
            default: "speakers".into(),
            processes: vec![
                (10, 1, GAME.into()),
                (11, 10, MOVIE.into()),
                (20, 1, r"C:\Other.exe".into()),
            ],
            ..FakeBackend::default()
        }
    }

    fn target() -> Target {
        Target {
            process_id: 10,
            endpoint_id: "display".into(),
        }
    }

    fn output(isolation: &mut OutputIsolation<FakeBackend>, path: &str) -> Option<String> {
        isolation
            .backend
            .outputs
            .get(&path.to_lowercase())
            .cloned()
            .flatten()
    }

    #[test]
    fn routes_the_game_tree_while_streaming_and_restores_afterwards() {
        let mut errors = ErrorLog::default();
        let mut fake = backend();
        fake.outputs
            .insert(MOVIE.to_lowercase(), Some("headphones".into()));
        let mut isolation = OutputIsolation::load(fake, None, &mut errors);
        let now = Instant::now();

        isolation.update(Some(target()), now, &mut |_| true, &mut errors);
        assert_eq!(isolation.backend.muted["display"], true);
        assert_eq!(output(&mut isolation, GAME).as_deref(), Some("display"));
        assert_eq!(output(&mut isolation, MOVIE).as_deref(), Some("display"));
        assert_eq!(output(&mut isolation, r"C:\Other.exe"), None);
        assert_eq!(isolation.status(10), IsolationStatus::Active);
        assert_eq!(isolation.status(20), IsolationStatus::Inactive);
        assert_eq!(isolation.journal.routes.len(), 2);

        isolation.update(None, now + SCAN_INTERVAL, &mut |_| true, &mut errors);
        assert_eq!(isolation.backend.muted["display"], false);
        assert_eq!(output(&mut isolation, GAME), None);
        assert_eq!(output(&mut isolation, MOVIE).as_deref(), Some("headphones"));
        assert_eq!(isolation.journal, Journal::default());
    }

    #[test]
    fn lists_processes_for_routes_to_restore_only_when_audio_starts_or_occasionally() {
        let mut errors = ErrorLog::default();
        let mut isolation = OutputIsolation::load(backend(), None, &mut errors);
        let now = Instant::now();

        isolation.update(None, now, &mut |_| true, &mut errors);
        isolation.sessions_created();
        isolation.update(None, now + SCAN_INTERVAL, &mut |_| true, &mut errors);
        assert_eq!(isolation.backend.process_lists, 0);

        // While isolating, the processes are listed every scan.
        let start = now + SCAN_INTERVAL * 2;
        isolation.update(Some(target()), start, &mut |_| true, &mut errors);
        isolation.update(
            Some(target()),
            start + SCAN_INTERVAL,
            &mut |_| true,
            &mut errors,
        );
        assert_eq!(isolation.backend.process_lists, 2);

        // The movie exits during the stream, leaving its route to restore.
        isolation.backend.processes.retain(|(id, _, _)| *id != 11);
        let end = start + SCAN_INTERVAL * 2;
        isolation.update(None, end, &mut |_| true, &mut errors);
        assert_eq!(isolation.journal.routes.len(), 1);
        let lists = isolation.backend.process_lists;
        isolation.update(None, end + SCAN_INTERVAL, &mut |_| true, &mut errors);
        assert_eq!(isolation.backend.process_lists, lists);
        isolation.update(
            None,
            end + RESTORE_SCAN_INTERVAL,
            &mut |_| true,
            &mut errors,
        );
        assert_eq!(isolation.backend.process_lists, lists + 1);

        // It plays audio again: the new session has its route restored at the next step.
        isolation.backend.processes.push((12, 1, MOVIE.into()));
        isolation.sessions_created();
        isolation.update(
            None,
            end + RESTORE_SCAN_INTERVAL + SCAN_INTERVAL,
            &mut |_| true,
            &mut errors,
        );
        assert_eq!(isolation.backend.process_lists, lists + 2);
        assert!(isolation.journal.routes.is_empty());

        isolation.sessions_created();
        isolation.update(
            None,
            end + RESTORE_SCAN_INTERVAL * 3,
            &mut |_| true,
            &mut errors,
        );
        assert_eq!(isolation.backend.process_lists, lists + 2);
    }

    #[test]
    fn releases_each_process_just_before_changing_its_output() {
        let mut errors = ErrorLog::default();
        let fake = backend();
        let events = Rc::clone(&fake.events);
        let mut isolation = OutputIsolation::load(fake, None, &mut errors);
        let now = Instant::now();
        let mut release = |process_id| {
            events.borrow_mut().push(format!("release {process_id}"));
            true
        };

        isolation.update(Some(target()), now, &mut release, &mut errors);
        isolation.update(None, now + SCAN_INTERVAL, &mut release, &mut errors);

        let mut events = events.take();
        assert_eq!(events.len(), 8);
        // Processes are routed in no particular order, but each release precedes its own route.
        let (start, stop) = events.split_at_mut(4);
        for half in [start, stop] {
            half.sort_by_key(|event| event.rsplit(' ').next().unwrap().to_owned());
            assert_eq!(half, ["release 10", "route 10", "release 11", "route 11"]);
        }
    }

    #[test]
    fn moving_back_waits_until_the_volume_is_restored() {
        let mut errors = ErrorLog::default();
        let mut isolation = OutputIsolation::load(backend(), None, &mut errors);
        let now = Instant::now();
        isolation.update(Some(target()), now, &mut |_| false, &mut errors);
        assert_eq!(output(&mut isolation, GAME).as_deref(), Some("display"));

        isolation.update(None, now + SCAN_INTERVAL, &mut |_| false, &mut errors);
        assert_eq!(output(&mut isolation, GAME).as_deref(), Some("display"));
        assert_eq!(isolation.journal.routes.len(), 2);

        isolation.update(None, now + SCAN_INTERVAL * 2, &mut |_| true, &mut errors);
        assert_eq!(output(&mut isolation, GAME), None);
        assert!(isolation.journal.routes.is_empty());
    }

    #[test]
    fn mutes_the_dedicated_output_again_only_after_a_step_unmuted_it() {
        let mut errors = ErrorLog::default();
        let mut isolation = OutputIsolation::load(backend(), None, &mut errors);
        assert!(isolation.watch_device(&mut errors).is_none());

        isolation.update(Some(target()), Instant::now(), &mut |_| true, &mut errors);
        let watch = isolation.watch_device(&mut errors);
        // A session unmuted during the step unmutes its output.
        isolation.backend.muted.insert("display".into(), false);
        isolation.keep_device_muted(watch, &mut errors);
        assert_eq!(isolation.backend.muted["display"], true);

        // The user unmuted it before the step.
        isolation.backend.muted.insert("display".into(), false);
        let watch = isolation.watch_device(&mut errors);
        assert!(watch.is_none());
        isolation.keep_device_muted(watch, &mut errors);
        assert_eq!(isolation.backend.muted["display"], false);

        // The stream ended during the step, restoring the output.
        isolation.backend.muted.insert("display".into(), true);
        let watch = isolation.watch_device(&mut errors);
        isolation.update(None, Instant::now(), &mut |_| true, &mut errors);
        assert_eq!(isolation.backend.muted["display"], false);
        isolation.keep_device_muted(watch, &mut errors);
        assert_eq!(isolation.backend.muted["display"], false);
    }

    #[test]
    fn leaves_changes_the_user_made_during_the_stream() {
        let mut errors = ErrorLog::default();
        let mut isolation = OutputIsolation::load(backend(), None, &mut errors);
        let now = Instant::now();
        isolation.update(Some(target()), now, &mut |_| true, &mut errors);
        isolation.backend.muted.insert("display".into(), false);
        isolation
            .backend
            .outputs
            .insert(GAME.to_lowercase(), Some("headphones".into()));

        isolation.update(None, now, &mut |_| true, &mut errors);
        assert_eq!(isolation.backend.muted["display"], false);
        assert_eq!(output(&mut isolation, GAME).as_deref(), Some("headphones"));
        assert_eq!(isolation.journal, Journal::default());
    }

    #[test]
    fn keeps_an_already_muted_device_muted_and_refuses_the_default_output() {
        let mut errors = ErrorLog::default();
        let mut fake = backend();
        fake.muted.insert("display".into(), true);
        let mut isolation = OutputIsolation::load(fake, None, &mut errors);
        let now = Instant::now();
        isolation.update(Some(target()), now, &mut |_| true, &mut errors);
        isolation.update(None, now, &mut |_| true, &mut errors);
        assert_eq!(isolation.backend.muted["display"], true);

        let default = Target {
            process_id: 10,
            endpoint_id: "SPEAKERS".into(),
        };
        isolation.update(Some(default.clone()), now, &mut |_| true, &mut errors);
        assert!(isolation.active.is_none());
        assert_eq!(
            isolation.status(10),
            IsolationStatus::Failed(IsolationError::DefaultDevice)
        );
        assert_eq!(output(&mut isolation, GAME), None);
    }

    #[test]
    fn routes_of_exited_processes_are_restored_when_the_game_runs_again() {
        let mut errors = ErrorLog::default();
        let mut isolation = OutputIsolation::load(backend(), None, &mut errors);
        let now = Instant::now();
        isolation.update(Some(target()), now, &mut |_| true, &mut errors);
        let game = isolation.backend.processes.remove(0);

        isolation.update(None, now + SCAN_INTERVAL, &mut |_| true, &mut errors);
        assert_eq!(isolation.journal.routes.len(), 1);
        assert_eq!(output(&mut isolation, GAME).as_deref(), Some("display"));
        assert_eq!(isolation.backend.muted["display"], false);

        isolation.backend.processes.push((30, 1, game.2));
        isolation.sessions_created();
        isolation.update(None, now + SCAN_INTERVAL * 2, &mut |_| true, &mut errors);
        assert_eq!(output(&mut isolation, GAME), None);
        assert_eq!(isolation.journal, Journal::default());
    }

    #[test]
    fn journal_survives_a_crash_and_restores_the_device_on_load() {
        let directory =
            std::env::temp_dir().join(format!("primula-isolation-{}", uuid::Uuid::new_v4()));
        let path = directory.join("audio-isolation.json");
        let mut errors = ErrorLog::default();
        let mut isolation = OutputIsolation::load(backend(), Some(path.clone()), &mut errors);
        isolation.update(Some(target()), Instant::now(), &mut |_| true, &mut errors);
        let crashed = std::mem::take(&mut isolation.backend);
        assert!(path.is_file());

        let mut recovered = OutputIsolation::load(crashed, Some(path.clone()), &mut errors);
        assert_eq!(recovered.backend.muted["display"], false);
        assert_eq!(recovered.journal.device, None);
        assert_eq!(recovered.journal.routes.len(), 2);

        recovered.update(None, Instant::now(), &mut |_| true, &mut errors);
        assert_eq!(output(&mut recovered, GAME), None);
        assert!(!path.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn reports_a_missing_device_without_changing_anything() {
        let mut errors = ErrorLog::default();
        let mut isolation = OutputIsolation::load(backend(), None, &mut errors);
        isolation.backend.missing = true;
        isolation.update(Some(target()), Instant::now(), &mut |_| true, &mut errors);
        assert_eq!(
            isolation.status(10),
            IsolationStatus::Failed(IsolationError::DeviceUnavailable)
        );
        assert_eq!(isolation.journal, Journal::default());
        assert_eq!(output(&mut isolation, GAME), None);
    }

    #[test]
    fn failed_routing_is_not_retried_every_scan() {
        let mut errors = ErrorLog::default();
        let mut fake = backend();
        fake.fail_output = true;
        let mut isolation = OutputIsolation::load(fake, None, &mut errors);
        let now = Instant::now();
        isolation.update(Some(target()), now, &mut |_| true, &mut errors);
        assert_eq!(isolation.active.as_ref().unwrap().routed.len(), 2);
        assert_eq!(
            isolation.status(10),
            IsolationStatus::Failed(IsolationError::RoutingUnavailable)
        );
        isolation.backend.fail_output = false;
        isolation.update(
            Some(target()),
            now + SCAN_INTERVAL,
            &mut |_| true,
            &mut errors,
        );
        assert_eq!(output(&mut isolation, GAME), None);
    }

    #[test]
    fn routes_the_game_once_it_opens_audio() {
        let mut errors = ErrorLog::default();
        let mut fake = backend();
        fake.silent.extend([10, 11]);
        let mut isolation = OutputIsolation::load(fake, None, &mut errors);
        let now = Instant::now();

        isolation.update(Some(target()), now, &mut |_| true, &mut errors);
        assert_eq!(isolation.backend.muted["display"], true);
        assert_eq!(isolation.status(10), IsolationStatus::Active);
        assert!(isolation.active.as_ref().unwrap().routed.is_empty());
        assert_eq!(output(&mut isolation, GAME), None);
        assert!(isolation.journal.routes.is_empty());

        isolation.backend.silent.remove(&10);
        isolation.update(
            Some(target()),
            now + SCAN_INTERVAL,
            &mut |_| true,
            &mut errors,
        );
        assert_eq!(isolation.status(10), IsolationStatus::Active);
        assert_eq!(output(&mut isolation, GAME).as_deref(), Some("display"));
        assert_eq!(output(&mut isolation, MOVIE), None);

        isolation.backend.silent.remove(&11);
        isolation.update(
            Some(target()),
            now + SCAN_INTERVAL * 2,
            &mut |_| true,
            &mut errors,
        );
        assert_eq!(output(&mut isolation, MOVIE).as_deref(), Some("display"));

        isolation.update(None, now + SCAN_INTERVAL * 3, &mut |_| true, &mut errors);
        assert_eq!(output(&mut isolation, GAME), None);
        assert_eq!(output(&mut isolation, MOVIE), None);
        assert_eq!(isolation.journal, Journal::default());
    }

    #[test]
    fn reports_unsupported_routing_without_changing_anything() {
        let mut errors = ErrorLog::default();
        let mut isolation = OutputIsolation::load(backend(), None, &mut errors);
        isolation.backend.unsupported = true;
        isolation.update(Some(target()), Instant::now(), &mut |_| true, &mut errors);
        assert_eq!(
            isolation.status(10),
            IsolationStatus::Failed(IsolationError::RoutingUnavailable)
        );
        assert!(isolation.active.is_none());
        assert_eq!(isolation.backend.muted.get("display"), None);
        assert_eq!(isolation.journal, Journal::default());
    }
}
