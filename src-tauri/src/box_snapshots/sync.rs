//! Brings a box up to a version another PC saved before a game in it starts, like a save synced
//! before a game is launched. A newer version that follows the one the box is at here replaces it
//! when the box has not changed since; otherwise the player chooses, and the version not chosen
//! stays as a branch.

use serde::Serialize;
use tauri::{Emitter, Manager};

use super::{
    BoxSnapshot, BoxSnapshots, Manifest, Store, auto_save, boxes, file_error, io_error, list,
    open_store, prepare_box, progress, read, sandboxie_install_dir, save_if_changed, set_head,
};

/// A version of a box newer than the one it is at here.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BoxSync {
    box_name: String,
    current: BoxSnapshot,
    newer: BoxSnapshot,
    /// Whether the newer one follows the current one and the box has not changed since, so that
    /// it may replace the box without asking.
    fast_forward: bool,
    /// Whether the box has changed since the current one.
    changed: bool,
    /// All versions of the box, newest first, to show where the two are in its tree.
    snapshots: Vec<BoxSnapshot>,
}

struct Pending {
    current: Manifest,
    newer: Manifest,
    fast_forward: bool,
    changed: bool,
    snapshots: Vec<Manifest>,
}

/// What a game's box lacks of the versions in the snapshot folder, if anything. A game outside a
/// box, or one whose snapshot folder is out of reach, has nothing to bring up.
#[tauri::command]
pub(crate) async fn check_box_sync(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<Option<BoxSync>, String> {
    super::blocking(move || {
        let Ok(box_name) = crate::games::sandboxie_box(&app, &game_id) else {
            return Ok(None);
        };
        let Ok(store) = open_store(&app) else {
            return Ok(None);
        };
        Ok(pending(&app, &store, &box_name)?.map(|pending| BoxSync {
            box_name,
            current: BoxSnapshot::new(&pending.current, &pending.snapshots),
            newer: BoxSnapshot::new(&pending.newer, &pending.snapshots),
            fast_forward: pending.fast_forward,
            changed: pending.changed,
            snapshots: newest_first(&pending.snapshots),
        }))
    })
    .await
}

/// Brings a game's box to the version `snapshot_id`, keeping what the box has now as a version
/// first. Without one, the box stays as it is and the versions saved until now no longer count as
/// newer.
#[tauri::command]
pub(crate) async fn sync_box(
    app: tauri::AppHandle,
    game_id: String,
    snapshot_id: Option<String>,
) -> Result<(), String> {
    super::blocking(move || {
        let box_name = crate::games::sandboxie_box(&app, &game_id)?;
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&box_name)?;
        let store = open_store(&app)?;
        let boxes = boxes(&app, &store)?;
        let box_id = boxes.id_of(&box_name);
        let current = box_id
            .and_then(|id| boxes.here(id))
            .and_then(|here| here.snapshot.as_ref());
        let Some(snapshot_id) = snapshot_id else {
            return match current {
                Some(current) => set_head(&app, &store, &box_name, &read(&store, box_id, current)?),
                None => Ok(()),
            };
        };
        let chosen = read(&store, box_id, &snapshot_id)?;
        let sandbox = prepare_box(&app, &box_name)?;
        if current.is_some() {
            save_if_changed(
                &app,
                &store,
                &sandbox,
                &box_name,
                auto_save::LABEL_BEFORE_SWITCH,
            )?;
        }
        bring_to(&app, &store, &box_name, &chosen, &sandbox.folder)
    })
    .await
}

/// Brings a box up before a game in it starts, unless the player has to choose: then the launch
/// is refused with `box_versions_diverged`, or, with `ask` false, as when launched from another
/// device, the box is kept as it is.
pub(crate) fn sync_before_launch(
    app: &tauri::AppHandle,
    box_name: &str,
    ask: bool,
) -> Result<(), String> {
    let Ok(store) = open_store(app) else {
        return Ok(());
    };
    let pending = match pending(app, &store, box_name) {
        Ok(Some(pending)) => pending,
        Ok(None) => return Ok(()),
        Err(error) => {
            eprintln!("Failed to check the versions of the box {box_name}: {error}");
            return Ok(());
        }
    };
    if !pending.fast_forward {
        return if ask {
            Err("box_versions_diverged".to_owned())
        } else {
            Ok(())
        };
    }
    let state = app.state::<BoxSnapshots>();
    let _operation = state.begin(box_name)?;
    let sandbox = prepare_box(app, box_name)?;
    bring_to(app, &store, box_name, &pending.newer, &sandbox.folder)
}

fn bring_to(
    app: &tauri::AppHandle,
    store: &Store,
    box_name: &str,
    chosen: &Manifest,
    folder: &std::path::Path,
) -> Result<(), String> {
    store
        .restore(chosen, folder, &mut progress(app, box_name))
        .map_err(|error| file_error("bring up", box_name, &error))?;
    set_head(app, store, box_name, chosen)?;
    if let Err(error) = app.emit(auto_save::VERSIONS_CHANGED_EVENT, box_name) {
        eprintln!("Failed to report a box brought up: {error}");
    }
    Ok(())
}

fn pending(
    app: &tauri::AppHandle,
    store: &Store,
    box_name: &str,
) -> Result<Option<Pending>, String> {
    let boxes = boxes(app, store)?;
    let Some((box_id, here)) = boxes
        .id_of(box_name)
        .and_then(|id| Some((id, boxes.here(id)?)))
    else {
        return Ok(None);
    };
    let snapshots = list(store, box_id)?;
    let Some(current) = snapshots
        .iter()
        .find(|manifest| Some(&manifest.id) == here.snapshot.as_ref())
    else {
        return Ok(None);
    };
    let Some(newer) = newer(&snapshots, current, here.since.as_deref()) else {
        return Ok(None);
    };
    let install_dir = sandboxie_install_dir(app)?;
    let folder = crate::sandboxie::box_path(install_dir.to_str(), box_name)
        .map_err(super::sandboxie_error)?;
    // A box in use, as by a game in it that is being shown again, is left as it is.
    if !folder.is_dir() || super::box_process_count(&install_dir.join("Start.exe"), box_name)? > 0 {
        return Ok(None);
    }
    let changed = !super::store::matches(current, &folder).map_err(io_error)?;
    let fast_forward = !changed && follows(&snapshots, newer, &current.id);
    Ok(Some(Pending {
        current: current.clone(),
        newer: newer.clone(),
        fast_forward,
        changed,
        snapshots,
    }))
}

fn newest_first(snapshots: &[Manifest]) -> Vec<BoxSnapshot> {
    let mut sorted: Vec<&Manifest> = snapshots.iter().collect();
    sorted.sort_by(|a, b| (time(&b.created_at), &b.id).cmp(&(time(&a.created_at), &a.id)));
    sorted
        .into_iter()
        .map(|manifest| BoxSnapshot::new(manifest, snapshots))
        .collect()
}

/// The newest version of a box saved after the box here was last saved or restored, other than
/// the one it is at.
fn newer<'a>(
    snapshots: &'a [Manifest],
    current: &Manifest,
    since: Option<&str>,
) -> Option<&'a Manifest> {
    let since = time(since.unwrap_or(&current.created_at))?;
    snapshots
        .iter()
        .filter(|manifest| manifest.id != current.id)
        .filter_map(|manifest| Some((time(&manifest.created_at)?, manifest)))
        .filter(|(created, _)| *created > since)
        .max_by_key(|(created, _)| *created)
        .map(|(_, manifest)| manifest)
}

/// Whether `id` is among the versions `manifest` follows.
fn follows(snapshots: &[Manifest], manifest: &Manifest, id: &str) -> bool {
    let mut parent = manifest.parent.as_deref();
    // A damaged tree with a loop ends once every version has been seen.
    for _ in 0..snapshots.len() {
        match parent {
            Some(parent_id) if parent_id == id => return true,
            Some(parent_id) => {
                parent = snapshots
                    .iter()
                    .find(|snapshot| snapshot.id == parent_id)
                    .and_then(|snapshot| snapshot.parent.as_deref());
            }
            None => return false,
        }
    }
    false
}

fn time(value: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(id: &str, parent: Option<&str>, created_at: &str) -> Manifest {
        let mut manifest: Manifest = serde_json::from_value(serde_json::json!({
            "format": 2,
            "id": id,
            "label": id,
            "createdAt": created_at,
            "boxId": "box",
            "files": [],
            "directories": [],
        }))
        .unwrap();
        manifest.parent = parent.map(str::to_owned);
        manifest
    }

    #[test]
    fn finds_the_newest_version_saved_since_the_box_was_last_saved_here() {
        let root = version("root", None, "2026-01-01T00:00:00+00:00");
        let current = version("current", Some("root"), "2026-01-02T00:00:00+00:00");
        let later = version("later", Some("current"), "2026-01-03T00:00:00+00:00");
        let latest = version("latest", Some("later"), "2026-01-04T00:00:00.5+09:00");
        let branch = version("branch", Some("root"), "2026-01-03T16:00:00+00:00");
        let snapshots = [
            root.clone(),
            current.clone(),
            later.clone(),
            latest.clone(),
            branch.clone(),
        ];

        assert_eq!(
            newer(&snapshots, &current, None).map(|m| m.id.as_str()),
            Some("branch")
        );
        assert_eq!(
            newer(&snapshots[..4], &current, None).map(|m| m.id.as_str()),
            Some("latest")
        );
        assert!(follows(&snapshots, &latest, "current"));
        assert!(!follows(&snapshots, &branch, "current"));
        // The box was brought back to the current one after the others were saved.
        assert!(newer(&snapshots, &current, Some("2026-01-05T00:00:00+00:00")).is_none());
        assert!(newer(&snapshots[..4], &latest, None).is_none());
    }
}
