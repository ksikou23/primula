use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tauri::{Emitter, Manager, State};

/// Sent whenever the audio notices or the failed shutdown change, so the app reads them only then.
const AUDIO_NOTICES_CHANGED_EVENT: &str = "audio-notices-changed";

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum AudioNoticeKind {
    Collision,
    CleanupFailure,
    ManualReview,
    RestoreFailure,
    JournalFailure,
    InformationFailure,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AudioNotice {
    id: u64,
    kind: AudioNoticeKind,
    executable_name: String,
    #[serde(skip_serializing)]
    executable_path: String,
    #[serde(skip_serializing)]
    session_identifier: Option<String>,
}

#[derive(Default)]
struct NoticeState {
    next_id: u64,
    notices: Vec<AudioNotice>,
    shutdown_failed: bool,
    force_exit: bool,
}

#[derive(Default)]
pub(crate) struct AudioNotices(Mutex<NoticeState>, OnceLock<tauri::AppHandle>);

impl AudioNotices {
    /// Tells the app that the notices changed; called after the state is unlocked.
    fn changed(&self) {
        if let Some(app) = self.1.get()
            && let Err(error) = app.emit(AUDIO_NOTICES_CHANGED_EVENT, ())
        {
            eprintln!("Failed to notify audio notice changes: {error}");
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn report_collision(&self, executable_path: &str) -> Result<(), String> {
        self.report(executable_path, None, None, AudioNoticeKind::Collision)
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn report_cleanup_failure(&self, executable_path: &str) -> Result<(), String> {
        self.report(executable_path, None, None, AudioNoticeKind::CleanupFailure)
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn report_restore_failure(&self, executable_path: &str) -> Result<(), String> {
        self.report(executable_path, None, None, AudioNoticeKind::RestoreFailure)
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn report_journal_failure(&self) -> Result<(), String> {
        self.report("", None, None, AudioNoticeKind::JournalFailure)
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn report_information_failure(&self) -> Result<(), String> {
        self.report("", None, None, AudioNoticeKind::InformationFailure)
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn clear_information_failure(&self) -> Result<(), String> {
        self.retain(|notice| notice.kind != AudioNoticeKind::InformationFailure)
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn report_manual_review(
        &self,
        executable_path: &str,
        session_identifier: &str,
        game_name: Option<&str>,
    ) -> Result<(), String> {
        self.report(
            executable_path,
            Some(session_identifier),
            game_name,
            AudioNoticeKind::ManualReview,
        )
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn update_manual_review_title(
        &self,
        executable_path: &str,
        session_identifier: &str,
        title: &str,
    ) -> Result<(), String> {
        let mut state = self.0.lock().map_err(|error| error.to_string())?;
        let mut changed = false;
        if let Some(notice) = state.notices.iter_mut().find(|notice| {
            notice.kind == AudioNoticeKind::ManualReview
                && notice.executable_path == executable_path
                && notice.session_identifier.as_deref() == Some(session_identifier)
        }) && notice.executable_name != title
        {
            notice.executable_name = title.to_owned();
            changed = true;
        }
        drop(state);
        if changed {
            self.changed();
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn clear_manual_review(
        &self,
        executable_path: &str,
        session_identifier: &str,
    ) -> Result<(), String> {
        self.retain(|notice| {
            notice.kind != AudioNoticeKind::ManualReview
                || notice.executable_path != executable_path
                || notice.session_identifier.as_deref() != Some(session_identifier)
        })
    }

    #[cfg(target_os = "windows")]
    fn report(
        &self,
        executable_path: &str,
        session_identifier: Option<&str>,
        game_name: Option<&str>,
        kind: AudioNoticeKind,
    ) -> Result<(), String> {
        let name = game_name.unwrap_or_else(|| {
            executable_path
                .rsplit('\\')
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or(executable_path)
        });
        let mut state = self.0.lock().map_err(|error| error.to_string())?;
        let added = !state.notices.iter().any(|notice| {
            notice.executable_path == executable_path
                && notice.session_identifier.as_deref() == session_identifier
                && notice.kind == kind
        });
        if added {
            state.next_id += 1;
            let id = state.next_id;
            state.notices.push(AudioNotice {
                id,
                kind,
                executable_name: name.to_owned(),
                executable_path: executable_path.to_owned(),
                session_identifier: session_identifier.map(str::to_owned),
            });
        }
        drop(state);
        if added {
            self.changed();
        }
        Ok(())
    }

    /// Keeps the notices `keep` accepts, and tells the app when any was removed.
    fn retain(&self, keep: impl FnMut(&AudioNotice) -> bool) -> Result<(), String> {
        let mut state = self.0.lock().map_err(|error| error.to_string())?;
        let count = state.notices.len();
        state.notices.retain(keep);
        let changed = state.notices.len() != count;
        drop(state);
        if changed {
            self.changed();
        }
        Ok(())
    }

    pub(crate) fn list(&self) -> Result<Vec<AudioNotice>, String> {
        Ok(self
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .notices
            .clone())
    }

    fn notice(&self, id: u64) -> Result<Option<AudioNotice>, String> {
        Ok(self
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .notices
            .iter()
            .find(|notice| notice.id == id)
            .cloned())
    }

    fn dismiss(&self, id: u64) -> Result<(), String> {
        self.retain(|notice| notice.id != id)
    }
}

pub(crate) fn setup(app: &mut tauri::App) {
    let notices = AudioNotices::default();
    let _ = notices.1.set(app.handle().clone());
    app.manage(notices);
}

#[tauri::command]
pub(crate) fn get_audio_notices(
    state: State<'_, AudioNotices>,
) -> Result<Vec<AudioNotice>, String> {
    state.list()
}

#[tauri::command]
pub(crate) fn dismiss_audio_notice(state: State<'_, AudioNotices>, id: u64) -> Result<(), String> {
    if state
        .notice(id)?
        .is_some_and(|notice| notice.kind == AudioNoticeKind::ManualReview)
    {
        return Err("Manual audio review requires acknowledgement".to_owned());
    }
    state.dismiss(id)
}

#[tauri::command]
pub(crate) async fn acknowledge_audio_review(app: tauri::AppHandle, id: u64) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        tauri::async_runtime::spawn_blocking(move || {
            let notices = app.state::<AudioNotices>();
            let notice = notices.notice(id)?.ok_or("Audio notice is unavailable")?;
            if notice.kind != AudioNoticeKind::ManualReview {
                return Err("Audio notice does not require manual review".to_owned());
            }
            let identifier = notice
                .session_identifier
                .ok_or("Audio session is unavailable")?;
            crate::audio::acknowledge_review(&app, identifier, notice.executable_path)?;
            notices.dismiss(id)
        })
        .await
        .map_err(|error| error.to_string())?
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, id);
        Err("Audio review is unavailable on this platform".to_owned())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AudioShutdownStatus {
    shutdown_failed: bool,
}

#[tauri::command]
pub(crate) fn get_audio_shutdown_status(
    state: State<'_, AudioNotices>,
) -> Result<AudioShutdownStatus, String> {
    Ok(AudioShutdownStatus {
        shutdown_failed: state
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .shutdown_failed,
    })
}

pub(crate) fn shutdown_failed(app: &tauri::AppHandle) {
    let notices = app.state::<AudioNotices>();
    match notices.0.lock() {
        Ok(mut state) => state.shutdown_failed = true,
        Err(error) => eprintln!("Failed to report audio shutdown error: {error}"),
    }
    notices.changed();
    crate::tray::show_window(app);
}

pub(crate) fn take_force_exit(app: &tauri::AppHandle) -> Result<bool, String> {
    let notices = app.state::<AudioNotices>();
    let mut state = notices.0.lock().map_err(|error| error.to_string())?;
    Ok(std::mem::take(&mut state.force_exit))
}

#[tauri::command]
pub(crate) fn resolve_audio_shutdown(
    app: tauri::AppHandle,
    state: State<'_, AudioNotices>,
    force: bool,
) -> Result<(), String> {
    let mut state = state.0.lock().map_err(|error| error.to_string())?;
    if !state.shutdown_failed {
        return Err("No failed audio shutdown is awaiting a decision".to_owned());
    }
    state.shutdown_failed = false;
    state.force_exit = force;
    drop(state);
    app.exit(0);
    Ok(())
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::AudioNotices;

    #[test]
    fn collision_notices_are_deduplicated_until_dismissed() {
        let notices = AudioNotices::default();
        let path = r"C:\Games\game.exe";
        notices.report_collision(path).unwrap();
        notices.report_collision(path).unwrap();
        notices.report_cleanup_failure(path).unwrap();
        notices.report_cleanup_failure(path).unwrap();
        let existing = notices.list().unwrap();
        assert_eq!(existing.len(), 2);
        assert_eq!(existing[0].executable_name, "game.exe");
        notices.dismiss(existing[0].id).unwrap();
        assert_eq!(notices.list().unwrap().len(), 1);
        notices.report_collision(path).unwrap();
        assert_ne!(notices.list().unwrap()[1].id, existing[0].id);
    }

    #[test]
    fn manual_reviews_are_distinct_per_session_and_keep_game_names() {
        let notices = AudioNotices::default();
        let path = r"C:\Games\game.exe";
        notices
            .report_manual_review(path, "first", Some("Game"))
            .unwrap();
        notices
            .report_manual_review(path, "first", Some("Game"))
            .unwrap();
        notices.report_manual_review(path, "second", None).unwrap();
        let existing = notices.list().unwrap();
        assert_eq!(existing.len(), 2);
        assert_eq!(existing[0].executable_name, "Game");
        assert_eq!(existing[1].executable_name, "game.exe");
        notices.clear_manual_review(path, "first").unwrap();
        assert_eq!(notices.list().unwrap()[0].id, existing[1].id);
    }

    #[test]
    fn information_failure_notice_is_deduplicated_and_cleared_on_recovery() {
        let notices = AudioNotices::default();
        notices.report_information_failure().unwrap();
        notices.report_information_failure().unwrap();
        assert_eq!(notices.list().unwrap().len(), 1);
        notices.clear_information_failure().unwrap();
        assert!(notices.list().unwrap().is_empty());
    }
}
