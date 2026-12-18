//! Shares the playtime of games between PCs through the archive folder, so that a game retrieved
//! on several PCs shows the playtime of all of them. Each PC writes only its own file there and
//! reads the others', so PCs never write the same file. It also puts there what the other PCs
//! need to show the thumbnails of these games before retrieving them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::games::peer_playtime_storage::SharedGame;

const FOLDER: &str = "playtime";
const PC_FILE: &str = "pc.json";
const FORMAT: u32 = 1;
/// How often the files are written and read when nothing asks for it sooner.
const INTERVAL: Duration = Duration::from_secs(60);
/// How long after a game ends its playtime is shared, for it to be saved first.
const AFTER_GAME: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaytimeFile {
    format: u32,
    pc_id: String,
    /// The name of the PC, to tell the PCs apart.
    name: String,
    games: Vec<SharedGame>,
}

/// Asks the thread that shares playtime to do it soon.
pub(crate) struct PlaytimeSharing(Mutex<mpsc::Sender<()>>);

impl PlaytimeSharing {
    pub(crate) fn start(app: &tauri::AppHandle) -> Self {
        let (sender, receiver) = mpsc::channel();
        let app = app.clone();
        std::thread::spawn(move || run(&app, &receiver));
        Self(Mutex::new(sender))
    }
}

/// Shares the playtime soon, as after a game has ended.
pub(crate) fn request(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<PlaytimeSharing>()
        && let Ok(sender) = state.0.lock()
    {
        let _ = sender.send(());
    }
}

/// What was last written and read, so that files are written and read only when they change.
#[derive(Default)]
struct Shared {
    written: Option<(PathBuf, Vec<u8>)>,
    read: HashMap<String, (SystemTime, u64)>,
    /// Whether the thumbnails were written since the app started. Afterwards only those of games
    /// the archive has none for are.
    thumbnails: bool,
}

fn run(app: &tauri::AppHandle, receiver: &mpsc::Receiver<()>) {
    let mut shared = Shared::default();
    loop {
        if let Err(error) = share(app, &mut shared) {
            eprintln!("Failed to share playtime: {error}");
        }
        match receiver.recv_timeout(INTERVAL) {
            Ok(()) => {
                std::thread::sleep(AFTER_GAME);
                while receiver.try_recv().is_ok() {}
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn share(app: &tauri::AppHandle, shared: &mut Shared) -> Result<(), String> {
    let Some(folder) = app
        .state::<crate::settings::SettingsState>()
        .get()?
        .sandboxie
        .archive_folder
    else {
        return Ok(());
    };
    let folder = Path::new(&folder).join(FOLDER);
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let pc_id = pc_id(app)?;

    let own = folder.join(format!("{pc_id}.json"));
    let content = serde_json::to_vec(&PlaytimeFile {
        format: FORMAT,
        pc_id: pc_id.clone(),
        name: std::env::var("COMPUTERNAME").unwrap_or_default(),
        games: crate::games::shared_playtime(app)?,
    })
    .map_err(|error| error.to_string())?;
    let unchanged = shared
        .written
        .as_ref()
        .is_some_and(|(path, written)| path == &own && written == &content);
    if !unchanged || !own.is_file() {
        write_atomically(&own, &content)?;
        shared.written = Some((own, content));
    }
    let game_ids: Vec<String> = crate::games::games_in_own_sandboxie_boxes(app)?
        .into_iter()
        .map(|(game_id, _)| game_id)
        .collect();
    crate::erogamescape::thumbnail::archived::share(app, &game_ids, shared.thumbnails)?;
    shared.thumbnails = true;

    let mut pcs = Vec::new();
    let mut changed = false;
    for entry in std::fs::read_dir(&folder).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        let Some(id) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".json"))
            .filter(|id| uuid::Uuid::parse_str(id).is_ok() && *id != pc_id)
        else {
            continue;
        };
        pcs.push(id.to_owned());
        let metadata = std::fs::metadata(&path).map_err(|error| error.to_string())?;
        let stamp = (
            metadata.modified().map_err(|error| error.to_string())?,
            metadata.len(),
        );
        if shared.read.get(id) == Some(&stamp) {
            continue;
        }
        match read_file(&path, id) {
            Ok(file) => {
                crate::games::import_shared_playtime(app, &pc_id, id, &file.games)?;
                changed = true;
            }
            // A file being written by its PC is read again next time.
            Err(error) => eprintln!("Skipped the playtime of another PC: {error}"),
        }
        shared.read.insert(id.to_owned(), stamp);
    }
    shared.read.retain(|id, _| pcs.contains(id));
    changed |= crate::games::keep_shared_playtime_of(app, &pcs)?;
    if changed {
        crate::games::notify_game_data_changed(app);
    }
    Ok(())
}

fn read_file(path: &Path, pc_id: &str) -> Result<PlaytimeFile, String> {
    let file: PlaytimeFile =
        serde_json::from_slice(&std::fs::read(path).map_err(|error| error.to_string())?)
            .map_err(|error| format!("{}: {error}", path.display()))?;
    if file.format != FORMAT || file.pc_id != pc_id {
        return Err(format!("Unexpected playtime file {}", path.display()));
    }
    Ok(file)
}

/// The ID of this PC, made the first time it is needed.
fn pc_id(app: &tauri::AppHandle) -> Result<String, String> {
    #[derive(Serialize, Deserialize)]
    struct Pc {
        id: String,
    }
    let path = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join(PC_FILE);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let pc: Pc = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            uuid::Uuid::parse_str(&pc.id).map_err(|error| error.to_string())?;
            Ok(pc.id)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let id = uuid::Uuid::new_v4().to_string();
            let content =
                serde_json::to_vec(&Pc { id: id.clone() }).map_err(|error| error.to_string())?;
            write_atomically(&path, &content)?;
            Ok(id)
        }
        Err(error) => Err(error.to_string()),
    }
}

fn write_atomically(path: &Path, content: &[u8]) -> Result<(), String> {
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&temporary, content)
        .and_then(|()| std::fs::rename(&temporary, path))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            error.to_string()
        })
}
