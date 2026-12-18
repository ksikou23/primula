//! The ID that tells this PC apart from the others that share an archive folder, kept in the app
//! data folder. It is not the computer name, which may change or be the same on two PCs.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::Manager;

const PC_FILE: &str = "pc.json";

/// Held while the ID is read or made, so that two threads do not make two.
static ID: Mutex<Option<String>> = Mutex::new(None);

#[derive(Serialize, Deserialize)]
struct Pc {
    id: String,
}

pub(crate) fn pc_id(app: &tauri::AppHandle) -> Result<String, String> {
    let mut known = ID.lock().map_err(|error| error.to_string())?;
    if let Some(id) = known.as_ref() {
        return Ok(id.clone());
    }
    let path = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join(PC_FILE);
    let id = match std::fs::read(&path) {
        Ok(bytes) => {
            let pc: Pc = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            uuid::Uuid::parse_str(&pc.id).map_err(|error| error.to_string())?;
            pc.id
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let id = uuid::Uuid::new_v4().to_string();
            let content =
                serde_json::to_vec(&Pc { id: id.clone() }).map_err(|error| error.to_string())?;
            let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
            std::fs::write(&temporary, content)
                .and_then(|()| std::fs::rename(&temporary, &path))
                .map_err(|error| {
                    let _ = std::fs::remove_file(&temporary);
                    error.to_string()
                })?;
            id
        }
        Err(error) => return Err(error.to_string()),
    };
    *known = Some(id.clone());
    Ok(id)
}
