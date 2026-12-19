//! Renames a box: in the snapshot folder, and in Sandboxie if it is on this PC. Other PCs go on
//! calling it what they do, as snapshots tell their box by its ID.

use std::path::Path;
use std::time::Instant;

use tauri::{Emitter, Manager};

use super::{
    BoxSnapshots, STOP_POLL_INTERVAL, STOP_TIMEOUT, Store, auto_save, boxes, file_error, find_box,
    io_error, open_store, prepare_box, sandboxie_error, sandboxie_install_dir,
};
use crate::sandboxie::boxes as sandboxie_boxes;

/// Renames the box `box_id`, or else the one Sandboxie calls `box_name` here. Programs running in
/// it are ended.
#[tauri::command]
pub(crate) async fn rename_box(
    app: tauri::AppHandle,
    box_name: String,
    box_id: Option<String>,
    new_name: String,
) -> Result<(), String> {
    super::blocking(move || {
        let new_name = new_name.trim();
        if !sandboxie_boxes::valid_box_name(new_name) {
            return Err("invalid_box_name".to_owned());
        }
        let store = match open_store(&app) {
            Err(error) if error == "archive_folder_not_set" => None,
            result => Some(result?),
        };
        let found = find_box(&app, store.as_ref(), box_name, box_id)?;
        let stored = store.as_ref().zip(found.id.as_deref());
        if !found.present && stored.is_none() {
            return Err("box_not_found".to_owned());
        }
        let default = crate::games::default_sandboxie_box(&app)?;
        if found.present
            && [default.as_str(), "DefaultBox"]
                .iter()
                .any(|name| found.name.eq_ignore_ascii_case(name))
        {
            return Err("default_box".to_owned());
        }
        let names = match &store {
            Some(store) => store.box_names().map_err(io_error)?,
            None => Default::default(),
        };
        let used = names
            .iter()
            .any(|(id, name)| Some(id) != found.id.as_ref() && name.eq_ignore_ascii_case(new_name));
        let install_dir = sandboxie_install_dir(&app)?;
        // A name that differs only in case is still the box's own.
        let own = found.present && found.name.eq_ignore_ascii_case(new_name);
        if used
            || !own
                && sandboxie_boxes::settings(&install_dir, new_name)
                    .map_err(sandboxie_error)?
                    .is_some()
        {
            return Err("box_name_used".to_owned());
        }
        let state = app.state::<BoxSnapshots>();
        let _operation = state.begin(&found.name)?;
        if found.present {
            rename_here(&app, stored, &found.name, new_name)?;
        } else if let Some((store, id)) = stored {
            store.put_box(id, new_name).map_err(io_error)?;
        }
        if let Err(error) = app.emit(auto_save::VERSIONS_CHANGED_EVENT, new_name) {
            eprintln!("Failed to report a renamed box: {error}");
        }
        Ok(())
    })
    .await
}

/// Renames a box that is on this PC. Nothing is changed if a step fails.
fn rename_here(
    app: &tauri::AppHandle,
    stored: Option<(&Store, &str)>,
    name: &str,
    new_name: &str,
) -> Result<(), String> {
    let games = app.state::<crate::erogamescape::ErogamescapeState>();
    let _games = games.coordinator.begin_operation()?;
    let sandbox = prepare_box(app, name)?;
    let install_dir = &sandbox.install_dir;
    let settings = sandboxie_boxes::settings(install_dir, name)
        .map_err(sandboxie_error)?
        .ok_or("box_not_found")?;
    sandboxie_boxes::rename(install_dir, name, new_name, &settings).map_err(sandboxie_error)?;
    let renamed = crate::sandboxie::box_path(install_dir.to_str(), new_name)
        .map_err(sandboxie_error)
        .and_then(|folder| {
            let old = match stored {
                Some((store, id)) => Some((store, id, rename_stored(app, store, id, new_name)?)),
                None => None,
            };
            crate::games::rename_sandboxie_box(
                app,
                name,
                new_name,
                &sandbox.folder,
                &folder,
                || move_folder(&sandbox.folder, &folder),
            )
            .inspect_err(|_| {
                if let Some((store, id, stored_name)) = &old {
                    let restored = store
                        .put_box(id, stored_name)
                        .map_err(io_error)
                        .and_then(|()| keep_name_here(app, store, id, name));
                    if let Err(error) = restored {
                        eprintln!("Failed to give a box its name back: {error}");
                    }
                }
            })
        });
    if let Err(error) = renamed {
        if let Err(undo) = sandboxie_boxes::rename(install_dir, new_name, name, &settings) {
            eprintln!("Failed to give a box its name back in Sandboxie: {undo}");
        }
        return Err(error);
    }
    if let Err(error) = auto_save::box_renamed(app, name, new_name) {
        eprintln!("Failed to keep that a renamed box is to be saved: {error}");
    }
    Ok(())
}

/// Names a box in the snapshot folder and for this PC. Returns what the folder called it.
fn rename_stored(
    app: &tauri::AppHandle,
    store: &Store,
    box_id: &str,
    new_name: &str,
) -> Result<String, String> {
    let old = boxes(app, store)?.name(box_id).to_owned();
    store.put_box(box_id, new_name).map_err(io_error)?;
    if let Err(error) = keep_name_here(app, store, box_id, new_name) {
        if let Err(error) = store.put_box(box_id, &old) {
            eprintln!("Failed to give a box its name back: {error}");
        }
        return Err(error);
    }
    Ok(old)
}

fn keep_name_here(
    app: &tauri::AppHandle,
    store: &Store,
    box_id: &str,
    name: &str,
) -> Result<(), String> {
    store
        .rename_here(&crate::pc::pc_id(app)?, box_id, name)
        .map_err(io_error)
}

/// Moves the files of a box, which Sandboxie may still hold for a moment after its programs end.
fn move_folder(from: &Path, to: &Path) -> Result<(), String> {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    if from == to || !from.exists() {
        return Ok(());
    }
    let only_case = from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
    if !only_case && to.exists() {
        return Err("box_folder_exists".to_owned());
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
                ) =>
            {
                if Instant::now() >= deadline {
                    eprintln!("Failed to move the files of a box: {error}");
                    return Err("box_in_use".to_owned());
                }
                std::thread::sleep(STOP_POLL_INTERVAL);
            }
            Err(error) => return Err(file_error("rename", &from.to_string_lossy(), &error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn moves_a_folder_only_where_nothing_is() {
        let root = std::env::temp_dir().join(format!("primula-rename-{}", uuid::Uuid::new_v4()));
        let (from, to) = (root.join("BoxA"), root.join("BoxB"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("save.dat"), "1").unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let refused = move_folder(&from, &to);
        std::fs::remove_dir(&to).unwrap();
        let moved = move_folder(&from, &to);
        let kept = std::fs::read_to_string(to.join("save.dat"));
        let missing = move_folder(&from, &to);
        let cased = move_folder(&to, &root.join("boxb"));
        let names: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(refused, Err("box_folder_exists".to_owned()));
        assert_eq!(moved, Ok(()));
        assert_eq!(kept.unwrap(), "1");
        assert_eq!(missing, Ok(()));
        assert_eq!(cased, Ok(()));
        assert_eq!(names, ["boxb"]);
    }

    /// Writes a file and a registry key in a new box, renames the box and reads both in it.
    #[test]
    #[ignore = "requires an installed, running Sandboxie and changes its settings"]
    fn a_renamed_live_box_keeps_its_files_and_registry() {
        let start = crate::sandboxie::start_exe(None).unwrap();
        let install_dir = start.parent().unwrap();
        let old = format!("PrimulaTest_{}", std::process::id());
        let new = format!("{old}_new");
        let settings = sandboxie_boxes::settings(install_dir, "DefaultBox")
            .unwrap()
            .unwrap_or_default();
        let run = |box_name: &str, script: &str| {
            Command::new(&start)
                .arg(format!("/box:{box_name}"))
                .arg("/wait")
                .args(["cmd.exe", "/c", script])
                .status()
                .unwrap()
                .success()
        };
        sandboxie_boxes::register(install_dir, &old, &settings).unwrap();
        let written = run(
            &old,
            r"echo kept> %USERPROFILE%\primula-rename-test.txt && reg add HKCU\Software\PrimulaRenameTest /f",
        );
        super::super::stop_box(&start, &old).unwrap();
        let from = crate::sandboxie::box_path(install_dir.to_str(), &old).unwrap();
        sandboxie_boxes::rename(install_dir, &old, &new, &settings).unwrap();
        let to = crate::sandboxie::box_path(install_dir.to_str(), &new).unwrap();
        let moved = move_folder(&from, &to);
        // Once more, with only the case changed.
        let cased = new.to_uppercase();
        sandboxie_boxes::rename(install_dir, &new, &cased, &settings).unwrap();
        let new = cased;
        let cased = crate::sandboxie::box_path(install_dir.to_str(), &new).unwrap();
        let moved_again = move_folder(&to, &cased);
        let to = cased;
        let named = sandboxie_boxes::names(install_dir).unwrap().contains(&new);
        let read = run(
            &new,
            r"type %USERPROFILE%\primula-rename-test.txt && reg query HKCU\Software\PrimulaRenameTest",
        );
        super::super::stop_box(&start, &new).unwrap();
        for (name, folder) in [(&old, &from), (&new, &to)] {
            if folder.exists() {
                sandboxie_boxes::delete_contents(install_dir, name, folder).unwrap();
            }
        }
        sandboxie_boxes::unregister(install_dir, &new).unwrap();
        assert!(written);
        assert_eq!(moved, Ok(()));
        assert_eq!(moved_again, Ok(()));
        assert!(named);
        assert!(read);
    }
}
