//! The snapshot store: each snapshot of a folder is a manifest that lists its files, folders,
//! times and attributes, and names each file's contents by their hash. The contents are kept once
//! however many snapshots share them, so a snapshot after another stores only what changed.
//!
//! ```text
//! <store>/store.json          the format version
//! <store>/blobs/ab/ab01…      file contents, named by their BLAKE3 hash
//! <store>/snapshots/<id>.json the manifests
//! <store>/tmp/<writer>/       files being written, in a folder for each open store
//! ```
//!
//! The layout does not depend on Windows: paths in a manifest are relative and separated by `/`,
//! and times and attributes are only data, so that a store can be kept on another machine. A
//! shared store, as one in a shared folder, may be used by several PCs at once: each writes in
//! its own temporary folder, and only contents written long enough ago are taken as no longer
//! needed.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::{FileTimesExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const FORMAT: u32 = 1;
const STORE_FILE: &str = "store.json";
const BLOBS: &str = "blobs";
const SNAPSHOTS: &str = "snapshots";
const TEMPORARY: &str = "tmp";
/// Which snapshot each box was last saved as or restored from on each PC, in a file per PC.
const HEADS: &str = "heads";
/// Which snapshot each box was at, in a store that only one PC used.
const LEGACY_HEADS_FILE: &str = "heads.json";
/// The suffix of a file being restored next to the file it replaces.
const RESTORING: &str = ".primula-restoring";
const BUFFER: usize = 1 << 20;
/// How long a restore waits for a file that another program has open, such as a sync tool or a
/// virus scanner reading a file just written, before it gives up.
const IN_USE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a shared store keeps contents that no snapshot names, since another PC may be
/// copying the snapshot that names them, and how old another writer's temporary folder must be
/// to be taken as left behind.
const GRACE_PERIOD: Duration = Duration::from_secs(24 * 60 * 60);

const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
/// The attributes a snapshot keeps: read-only, hidden, system, archive and not content indexed.
/// Others, such as compression, belong to the disk rather than to the file.
const KEPT_ATTRIBUTES: u32 = 0x1 | 0x2 | 0x4 | 0x20 | 0x2000;
const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
/// 100-nanosecond intervals between 1601-01-01, where Windows file times start, and 1970-01-01.
const UNIX_EPOCH_IN_FILE_TIME: u64 = 116_444_736_000_000_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Manifest {
    pub(crate) format: u32,
    pub(crate) id: String,
    pub(crate) label: String,
    /// RFC 3339.
    pub(crate) created_at: String,
    pub(crate) box_name: String,
    /// The snapshot the box was at when this one was taken, so that snapshots form a tree that
    /// branches where an older one was restored and changed. None for the first one of a box,
    /// and for snapshots saved before parents were kept.
    #[serde(default)]
    pub(crate) parent: Option<String>,
    /// The name of the PC the snapshot was taken on.
    #[serde(default)]
    pub(crate) computer: Option<String>,
    /// Whether the snapshot was taken by itself when the box's programs ended.
    #[serde(default)]
    pub(crate) automatic: bool,
    /// Whether the snapshot is kept from deletion, by hand or with old automatic ones, until it
    /// is unlocked.
    #[serde(default)]
    pub(crate) locked: bool,
    /// The lines of the box's section in Sandboxie's settings.
    #[serde(default)]
    pub(crate) box_settings: Vec<BoxSetting>,
    /// The games launched in the box, to register them where the snapshot is restored.
    #[serde(default)]
    pub(crate) games: Vec<GameRecord>,
    pub(crate) files: Vec<FileEntry>,
    pub(crate) directories: Vec<DirectoryEntry>,
}

/// What a snapshot is of, besides its files.
#[derive(Clone, Debug, Default)]
pub(crate) struct Details {
    pub(crate) label: String,
    pub(crate) box_name: String,
    pub(crate) parent: Option<String>,
    pub(crate) computer: Option<String>,
    pub(crate) automatic: bool,
    pub(crate) box_settings: Vec<BoxSetting>,
    pub(crate) games: Vec<GameRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BoxSetting {
    pub(crate) name: String,
    pub(crate) value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameRecord {
    pub(crate) game_id: String,
    pub(crate) user_title: Option<String>,
    pub(crate) registered_window_title: String,
    /// The executable in the box's folder, relative to it and separated by `/`.
    pub(crate) executable: String,
    /// The executable as programs in the box see it.
    pub(crate) virtual_executable_path: String,
    pub(crate) erogamescape_game_id: Option<i64>,
    pub(crate) vndb_id: Option<String>,
    /// Missing in snapshots saved before it was kept.
    #[serde(default)]
    pub(crate) history: GameHistory,
}

/// What the player chose for a game on the PC its box was saved on, to register it with on a
/// PC that does not have it. Its playtime is shared between PCs apart from snapshots.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct GameHistory {
    pub(crate) registered_at: Option<String>,
    pub(crate) playtime_mode: Option<String>,
    pub(crate) background_mute_enabled: Option<bool>,
    pub(crate) background_mute_delay_seconds: Option<i64>,
    pub(crate) brand: Option<BrandRecord>,
}

/// The brand the player chose for a game in place of the one its ErogameScape entry names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub(crate) enum BrandRecord {
    /// A brand the player added, found again here by its name.
    Local {
        name: String,
        furigana: Option<String>,
    },
    /// An ErogameScape brand, with what this PC needs to know it before fetching it.
    #[serde(rename_all = "camelCase")]
    Erogamescape {
        id: i64,
        brand_name: Option<String>,
        furigana: Option<String>,
        brand_kind: Option<String>,
    },
}

impl Manifest {
    pub(crate) fn size(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileEntry {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) times: Times,
    pub(crate) attributes: u32,
    pub(crate) hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DirectoryEntry {
    pub(crate) path: String,
    pub(crate) times: Times,
    pub(crate) attributes: u32,
}

/// Windows file times: 100-nanosecond intervals since 1601-01-01 UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Times {
    pub(crate) created: u64,
    pub(crate) modified: u64,
}

/// Reports bytes copied so far out of the bytes to copy.
pub(crate) type Progress<'a> = &'a mut dyn FnMut(u64, u64);

pub(crate) struct Store {
    root: PathBuf,
    /// This writer's temporary folder.
    temporary: PathBuf,
    grace_period: Duration,
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.temporary);
    }
}

/// The snapshot a box is at on a PC, and since when. A snapshot taken elsewhere before then is
/// not newer for that PC, as when the box was brought back to an older one on purpose.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum Head {
    Since {
        id: String,
        since: String,
    },
    /// As kept before the time was.
    Id(String),
}

impl Head {
    fn id(&self) -> &str {
        match self {
            Self::Since { id, .. } | Self::Id(id) => id,
        }
    }
}

fn read_heads<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<BTreeMap<String, T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error),
    }
}

/// Removes the files and folders in `temporaries` that `left` tells were left behind.
fn clear_temporaries(temporaries: &Path, left: impl Fn(&fs::Metadata) -> bool) -> io::Result<()> {
    for entry in fs::read_dir(temporaries)? {
        let entry = entry?;
        if left(&entry.metadata()?) {
            let path = entry.path();
            let removed = if entry.file_type()?.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            if let Err(error) = removed {
                eprintln!("Failed to remove {}: {error}", path.display());
            }
        }
    }
    Ok(())
}

impl Store {
    /// Opens a store that only this app uses, creating it if needed. What an operation that did
    /// not finish left stays, as another operation here may be writing next to this one.
    pub(crate) fn open(root: &Path) -> io::Result<Self> {
        Self::open_with_grace_period(root, Duration::ZERO)
    }

    /// Opens a store that other PCs may use at the same time, and clears files left long ago by an
    /// operation that did not finish.
    pub(crate) fn open_shared(root: &Path) -> io::Result<Self> {
        Self::open_with_grace_period(root, GRACE_PERIOD)
    }

    fn open_with_grace_period(root: &Path, grace_period: Duration) -> io::Result<Self> {
        let temporaries = root.join(TEMPORARY);
        let store = Self {
            root: root.to_owned(),
            temporary: temporaries.join(uuid::Uuid::new_v4().to_string()),
            grace_period,
        };
        fs::create_dir_all(root)?;
        let store_file = root.join(STORE_FILE);
        match fs::read(&store_file) {
            Ok(content) => {
                let format = serde_json::from_slice::<serde_json::Value>(&content)
                    .ok()
                    .and_then(|value| value.get("format")?.as_u64());
                if format != Some(FORMAT.into()) {
                    return Err(io::Error::other(format!(
                        "Unsupported snapshot store format in {}",
                        store_file.display()
                    )));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                store.write_atomically(
                    &store_file,
                    &serde_json::to_vec(&serde_json::json!({ "format": FORMAT }))?,
                )?;
            }
            Err(error) => return Err(error),
        }
        fs::create_dir_all(root.join(BLOBS))?;
        fs::create_dir_all(root.join(SNAPSHOTS))?;
        fs::create_dir_all(&temporaries)?;
        if !grace_period.is_zero() {
            clear_temporaries(&temporaries, |metadata| store.unused_for_long(metadata))?;
        }
        fs::create_dir_all(&store.temporary)?;
        Ok(store)
    }

    /// Whether there is a store at `root`.
    pub(crate) fn exists(root: &Path) -> bool {
        root.join(STORE_FILE).is_file()
    }

    /// Removes the store at `root` once its snapshots are elsewhere, leaving other files in its
    /// folder.
    pub(crate) fn remove(root: &Path) -> io::Result<()> {
        for folder in [BLOBS, SNAPSHOTS, TEMPORARY, HEADS] {
            match fs::remove_dir_all(root.join(folder)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        for file in [LEGACY_HEADS_FILE, STORE_FILE] {
            match fs::remove_file(root.join(file)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    /// All snapshots, oldest first. A manifest that cannot be read fails the whole list, so that
    /// nothing is decided from part of the store.
    pub(crate) fn list(&self) -> io::Result<Vec<Manifest>> {
        let mut manifests = Vec::new();
        for entry in fs::read_dir(self.root.join(SNAPSHOTS))? {
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                manifests.push(read_manifest(&path)?);
            }
        }
        manifests.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        Ok(manifests)
    }

    pub(crate) fn read(&self, id: &str) -> io::Result<Manifest> {
        read_manifest(&self.manifest_path(id)?)
    }

    /// Copies a snapshot to another store, with only the contents that store lacks. Each content
    /// is checked against its hash as it is copied, and the manifest is copied last.
    pub(crate) fn copy_to(
        &self,
        target: &Store,
        id: &str,
        progress: Progress<'_>,
    ) -> io::Result<()> {
        let manifest = self.read(id)?;
        validate(&manifest)?;
        let mut missing = Vec::new();
        let mut seen = HashSet::new();
        for file in &manifest.files {
            if seen.insert(&file.hash) && !target.blob_path(&file.hash)?.is_file() {
                missing.push(file);
            }
        }
        let total = missing.iter().map(|file| file.size).sum();
        let mut done = 0;
        progress(done, total);
        for file in missing {
            let temporary = target.temporary_path();
            let mut blob = File::open(self.blob_path(&file.hash)?)?;
            let hash = copy_hashing(&mut blob, &temporary, &mut |copied| {
                done += copied;
                progress(done, total);
            })?;
            if hash != file.hash {
                let _ = fs::remove_file(&temporary);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("The stored contents of {} are damaged", file.path),
                ));
            }
            target.put_blob(&temporary, &hash)?;
        }
        target.write_atomically(
            &target.manifest_path(&manifest.id)?,
            &serde_json::to_vec(&manifest)?,
        )
    }

    /// Takes a snapshot of `source`, which need not exist. The hashes of files whose size and
    /// modification time are as in `previous` are taken from it instead of being read again.
    pub(crate) fn capture(
        &self,
        source: &Path,
        details: Details,
        previous: Option<&Manifest>,
        progress: Progress<'_>,
    ) -> io::Result<Manifest> {
        let scanned = scan(source)?;
        let previous: HashMap<&str, &FileEntry> = previous
            .into_iter()
            .flat_map(|manifest| &manifest.files)
            .map(|file| (file.path.as_str(), file))
            .collect();
        let total = scanned.files.iter().map(|file| file.metadata.len()).sum();
        let mut done = 0;
        progress(done, total);
        let mut files = Vec::with_capacity(scanned.files.len());
        for file in scanned.files {
            let size = file.metadata.len();
            let times = times(&file.metadata);
            let reused = previous.get(file.relative.as_str()).filter(|entry| {
                entry.size == size
                    && entry.times.modified == times.modified
                    && self.blob_path(&entry.hash).is_ok_and(|blob| blob.is_file())
            });
            let hash = match reused {
                Some(entry) => {
                    done += size;
                    progress(done, total);
                    entry.hash.clone()
                }
                None => self.store_blob(&file.path, &mut |copied| {
                    done += copied;
                    progress(done, total);
                })?,
            };
            files.push(FileEntry {
                path: file.relative,
                size,
                times,
                attributes: attributes(&file.metadata),
                hash,
            });
        }
        let manifest = Manifest {
            format: FORMAT,
            id: uuid::Uuid::new_v4().to_string(),
            label: details.label,
            created_at: chrono::Utc::now().to_rfc3339(),
            box_name: details.box_name,
            parent: details.parent,
            computer: details.computer,
            automatic: details.automatic,
            locked: false,
            box_settings: details.box_settings,
            games: details.games,
            files,
            directories: scanned
                .directories
                .into_iter()
                .map(|directory| DirectoryEntry {
                    path: directory.relative,
                    times: times(&directory.metadata),
                    attributes: attributes(&directory.metadata),
                })
                .collect(),
        };
        // The manifest is written last, so that a snapshot is listed only once all its contents
        // are in the store.
        self.write_atomically(
            &self.manifest_path(&manifest.id)?,
            &serde_json::to_vec(&manifest)?,
        )?;
        Ok(manifest)
    }

    /// Makes `target` as it was in the snapshot: files and folders not in it are removed, files
    /// that differ in size or modification time are written again from the store, and times and
    /// attributes are set as they were.
    pub(crate) fn restore(
        &self,
        manifest: &Manifest,
        target: &Path,
        progress: Progress<'_>,
    ) -> io::Result<()> {
        validate(manifest)?;
        fs::create_dir_all(target)?;
        let existing = scan(target)?;
        let wanted_files: HashMap<String, &FileEntry> = manifest
            .files
            .iter()
            .map(|file| (key(&file.path), file))
            .collect();
        let wanted_directories: HashSet<String> = manifest
            .directories
            .iter()
            .map(|directory| key(&directory.path))
            .collect();

        let mut unchanged = HashSet::new();
        for file in &existing.files {
            let key = key(&file.relative);
            match wanted_files.get(&key) {
                Some(wanted)
                    if wanted.size == file.metadata.len()
                        && wanted.times.modified == times(&file.metadata).modified =>
                {
                    unchanged.insert(key);
                }
                Some(_) => {}
                None => remove_file(&file.path)?,
            }
        }
        // Deepest first, so that each folder is empty when it is removed: a folder that is not
        // wanted holds nothing that is.
        for directory in existing.directories.iter().rev() {
            if !wanted_directories.contains(&key(&directory.relative)) {
                set_attributes(&directory.path, 0)?;
                while_in_use(|| fs::remove_dir(&directory.path))?;
            }
        }
        for directory in &manifest.directories {
            fs::create_dir_all(join(target, &directory.path))?;
        }

        let total = manifest
            .files
            .iter()
            .filter(|file| !unchanged.contains(&key(&file.path)))
            .map(|file| file.size)
            .sum();
        let mut done = 0;
        progress(done, total);
        for file in &manifest.files {
            let path = join(target, &file.path);
            if !unchanged.contains(&key(&file.path)) {
                self.write_file(file, &path, &mut |copied| {
                    done += copied;
                    progress(done, total);
                })?;
            }
            set_attributes(&path, file.attributes)?;
        }
        // Writing files changes their folders' times, so folders are set last, deepest first.
        for directory in manifest.directories.iter().rev() {
            let path = join(target, &directory.path);
            set_times(&path, directory.times, true)?;
            set_attributes(&path, directory.attributes)?;
        }
        Ok(())
    }

    /// Deletes a snapshot and the contents no other snapshot uses, unless they were written within
    /// the grace period.
    /// The snapshots taken after it are attached to its parent, and a box at it is taken to be at
    /// its parent.
    pub(crate) fn delete(&self, id: &str) -> io::Result<()> {
        let deleted = self.read(id)?;
        for mut child in self.list()? {
            if child.parent.as_deref() == Some(id) {
                child.parent = deleted.parent.clone();
                self.write_atomically(
                    &self.manifest_path(&child.id)?,
                    &serde_json::to_vec(&child)?,
                )?;
            }
        }
        let key = deleted.box_name.to_ascii_lowercase();
        for pc_id in self.pcs_with_heads()? {
            let mut heads = self.stored_heads(&pc_id)?;
            if let Some(head) = heads.get_mut(&key)
                && head.id() == id
            {
                match (&deleted.parent, head) {
                    (Some(parent), Head::Since { id, .. } | Head::Id(id)) => *id = parent.clone(),
                    (None, _) => {
                        heads.remove(&key);
                    }
                }
                self.write_heads(&pc_id, &heads)?;
            }
        }
        fs::remove_file(self.manifest_path(id)?)?;
        self.collect_garbage()
    }

    /// Names a snapshot again. One saved by itself is then kept like one saved by hand.
    pub(crate) fn rename(&self, id: &str, label: &str) -> io::Result<()> {
        let mut manifest = self.read(id)?;
        manifest.label = label.to_owned();
        manifest.automatic = false;
        self.write_atomically(&self.manifest_path(id)?, &serde_json::to_vec(&manifest)?)
    }

    /// Locks a snapshot against deletion or unlocks it.
    pub(crate) fn set_locked(&self, id: &str, locked: bool) -> io::Result<()> {
        let mut manifest = self.read(id)?;
        manifest.locked = locked;
        self.write_atomically(&self.manifest_path(id)?, &serde_json::to_vec(&manifest)?)
    }

    /// Replaces what a snapshot tells of its box besides its files.
    pub(crate) fn update_details(
        &self,
        id: &str,
        box_settings: &[BoxSetting],
        games: &[GameRecord],
    ) -> io::Result<()> {
        let mut manifest = self.read(id)?;
        manifest.box_settings = box_settings.to_vec();
        manifest.games = games.to_vec();
        self.write_atomically(&self.manifest_path(id)?, &serde_json::to_vec(&manifest)?)
    }

    /// The snapshot a box was last saved as or restored from on a PC, which its next snapshot
    /// there follows.
    pub(crate) fn head(&self, pc_id: &str, box_name: &str) -> io::Result<Option<String>> {
        Ok(self.heads(pc_id)?.remove(&box_name.to_ascii_lowercase()))
    }

    /// When the snapshot a box is at on a PC was set there, as RFC 3339, if that is known.
    pub(crate) fn head_since(&self, pc_id: &str, box_name: &str) -> io::Result<Option<String>> {
        Ok(
            match self
                .stored_heads(pc_id)?
                .remove(&box_name.to_ascii_lowercase())
            {
                Some(Head::Since { since, .. }) => Some(since),
                _ => None,
            },
        )
    }

    /// Sets the snapshot a box is at on a PC from now on. Each PC sets only its own, but for a
    /// snapshot that is deleted.
    pub(crate) fn set_head(&self, pc_id: &str, box_name: &str, id: Option<&str>) -> io::Result<()> {
        let mut heads = self.stored_heads(pc_id)?;
        let key = box_name.to_ascii_lowercase();
        match id {
            Some(id) => heads.insert(
                key,
                Head::Since {
                    id: id.to_owned(),
                    since: chrono::Utc::now().to_rfc3339(),
                },
            ),
            None => heads.remove(&key),
        };
        self.write_heads(pc_id, &heads)
    }

    fn stored_heads(&self, pc_id: &str) -> io::Result<BTreeMap<String, Head>> {
        read_heads(&self.heads_path(pc_id)?)
    }

    fn write_heads(&self, pc_id: &str, heads: &BTreeMap<String, Head>) -> io::Result<()> {
        fs::create_dir_all(self.root.join(HEADS))?;
        self.write_atomically(&self.heads_path(pc_id)?, &serde_json::to_vec(heads)?)
    }

    /// The snapshots a box is at on any PC, which are kept while the box is there.
    pub(crate) fn heads_of_box(&self, box_name: &str) -> io::Result<Vec<String>> {
        let key = box_name.to_ascii_lowercase();
        let mut heads = Vec::new();
        for pc_id in self.pcs_with_heads()? {
            heads.extend(self.heads(&pc_id)?.remove(&key));
        }
        Ok(heads)
    }

    /// Which snapshot each box was at in a store that only one PC used, by lowercase box name.
    pub(crate) fn legacy_heads(&self) -> io::Result<BTreeMap<String, String>> {
        read_heads(&self.root.join(LEGACY_HEADS_FILE))
    }

    /// Which snapshot each box is at on a PC, by lowercase box name.
    pub(crate) fn heads(&self, pc_id: &str) -> io::Result<BTreeMap<String, String>> {
        Ok(self
            .stored_heads(pc_id)?
            .into_iter()
            .map(|(name, head)| (name, head.id().to_owned()))
            .collect())
    }

    fn heads_path(&self, pc_id: &str) -> io::Result<PathBuf> {
        let id = uuid::Uuid::parse_str(pc_id)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Invalid PC ID"))?;
        Ok(self.root.join(HEADS).join(format!("{id}.json")))
    }

    /// The PCs that keep which snapshot their boxes are at here.
    pub(crate) fn pcs_with_heads(&self) -> io::Result<Vec<String>> {
        let entries = match fs::read_dir(self.root.join(HEADS)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut pcs = Vec::new();
        for entry in entries {
            let name = entry?.file_name();
            if let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            {
                pcs.push(id.to_owned());
            }
        }
        Ok(pcs)
    }

    fn collect_garbage(&self) -> io::Result<()> {
        let used: HashSet<String> = self
            .list()?
            .into_iter()
            .flat_map(|manifest| manifest.files)
            .map(|file| file.hash)
            .collect();
        for group in fs::read_dir(self.root.join(BLOBS))? {
            let group = group?.path();
            if !group.is_dir() {
                continue;
            }
            for blob in fs::read_dir(&group)? {
                let blob = blob?;
                if !blob
                    .file_name()
                    .to_str()
                    .is_some_and(|name| used.contains(name))
                    && self.unused_for_long(&blob.metadata()?)
                {
                    fs::remove_file(blob.path())?;
                }
            }
        }
        Ok(())
    }

    /// Whether a file was written before the grace period, when no writer may still need it.
    fn unused_for_long(&self, metadata: &fs::Metadata) -> bool {
        self.grace_period.is_zero()
            || metadata
                .modified()
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age >= self.grace_period)
    }

    fn manifest_path(&self, id: &str) -> io::Result<PathBuf> {
        uuid::Uuid::parse_str(id)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Invalid snapshot ID"))?;
        Ok(self.root.join(SNAPSHOTS).join(format!("{id}.json")))
    }

    fn blob_path(&self, hash: &str) -> io::Result<PathBuf> {
        if !valid_hash(hash) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid content hash",
            ));
        }
        Ok(self.root.join(BLOBS).join(&hash[..2]).join(hash))
    }

    fn temporary_path(&self) -> PathBuf {
        self.temporary.join(uuid::Uuid::new_v4().to_string())
    }

    /// Copies a file into the store and returns the hash of its contents.
    fn store_blob(&self, path: &Path, progress: &mut dyn FnMut(u64)) -> io::Result<String> {
        let temporary = self.temporary_path();
        let hash = copy_hashing(&mut File::open(path)?, &temporary, progress)?;
        self.put_blob(&temporary, &hash)?;
        Ok(hash)
    }

    /// Moves a file whose hash has been checked into the store's contents.
    fn put_blob(&self, temporary: &Path, hash: &str) -> io::Result<()> {
        let blob = self.blob_path(hash)?;
        if blob.is_file() {
            fs::remove_file(temporary)
        } else {
            fs::create_dir_all(blob.parent().expect("blobs are in a folder"))?;
            fs::rename(temporary, &blob)
        }
    }

    /// Writes a file from the store next to `path`, checks its contents against the manifest,
    /// and only then puts it in place of whatever is at `path`.
    fn write_file(
        &self,
        file: &FileEntry,
        path: &Path,
        progress: &mut dyn FnMut(u64),
    ) -> io::Result<()> {
        let mut name = path.file_name().expect("paths are validated").to_owned();
        name.push(RESTORING);
        let temporary = path.with_file_name(name);
        let mut blob = File::open(self.blob_path(&file.hash)?)?;
        let hash = copy_hashing(&mut blob, &temporary, progress);
        if hash.as_deref().ok() != Some(file.hash.as_str()) {
            let _ = fs::remove_file(&temporary);
            return Err(hash.err().unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("The stored contents of {} are damaged", file.path),
                )
            }));
        }
        set_times(&temporary, file.times, false)?;
        if path.exists() {
            set_attributes(path, 0)?;
        }
        while_in_use(|| fs::rename(&temporary, path))
    }

    fn write_atomically(&self, path: &Path, content: &[u8]) -> io::Result<()> {
        let temporary = self.temporary_path();
        fs::create_dir_all(&self.temporary)?;
        let mut file = File::create(&temporary)?;
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    }
}

fn read_manifest(path: &Path) -> io::Result<Manifest> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(path)?).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid snapshot manifest {}: {error}", path.display()),
        )
    })?;
    if manifest.format != FORMAT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Unsupported snapshot format in {}", path.display()),
        ));
    }
    Ok(manifest)
}

/// Rejects a manifest whose paths would leave the target folder or whose hashes are not hashes,
/// as one from another machine might have.
fn validate(manifest: &Manifest) -> io::Result<()> {
    let paths = manifest
        .files
        .iter()
        .map(|file| &file.path)
        .chain(manifest.directories.iter().map(|directory| &directory.path));
    for path in paths {
        if !valid_relative_path(path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid path in snapshot: {path}"),
            ));
        }
    }
    if let Some(game) = manifest
        .games
        .iter()
        .find(|game| !valid_relative_path(&game.executable))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid executable in snapshot: {}", game.executable),
        ));
    }
    if let Some(file) = manifest.files.iter().find(|file| !valid_hash(&file.hash)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid content hash in snapshot: {}", file.path),
        ));
    }
    Ok(())
}

fn valid_relative_path(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with(['.', ' '])
                && !part
                    .chars()
                    .any(|character| character.is_control() || r#"\:*?"<>|"#.contains(character))
        })
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether the files and folders of `folder` are as `manifest` has them, by their size and
/// modification time, as after the snapshot was taken or restored there. Paths are compared as
/// Windows compares names.
pub(crate) fn matches(manifest: &Manifest, folder: &Path) -> io::Result<bool> {
    let scanned = scan(folder)?;
    if scanned.files.len() != manifest.files.len()
        || scanned.directories.len() != manifest.directories.len()
    {
        return Ok(false);
    }
    let files: HashMap<String, &FileEntry> = manifest
        .files
        .iter()
        .map(|file| (key(&file.path), file))
        .collect();
    let same_files = scanned.files.iter().all(|file| {
        files.get(&key(&file.relative)).is_some_and(|entry| {
            entry.size == file.metadata.len()
                && entry.times.modified == times(&file.metadata).modified
        })
    });
    let directories: HashSet<String> = manifest
        .directories
        .iter()
        .map(|directory| key(&directory.path))
        .collect();
    Ok(same_files
        && scanned
            .directories
            .iter()
            .all(|directory| directories.contains(&key(&directory.relative))))
}

fn key(path: &str) -> String {
    path.to_lowercase()
}

fn join(root: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(root.to_owned(), |path, part| path.join(part))
}

struct Scanned {
    files: Vec<ScannedEntry>,
    /// Parents before their children.
    directories: Vec<ScannedEntry>,
}

struct ScannedEntry {
    relative: String,
    path: PathBuf,
    metadata: fs::Metadata,
}

/// Lists the files and folders below `root`, or nothing if it does not exist. Links are refused
/// rather than followed or kept, as neither would bring back what they point to.
fn scan(root: &Path) -> io::Result<Scanned> {
    let mut scanned = Scanned {
        files: Vec::new(),
        directories: Vec::new(),
    };
    match fs::symlink_metadata(root) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(scanned),
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    let mut pending = vec![(root.to_owned(), String::new())];
    while let Some((directory, relative)) = pending.pop() {
        let mut entries = fs::read_dir(&directory)?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        let mut children = Vec::new();
        for entry in entries {
            let name = entry.file_name().into_string().map_err(|name| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Unsupported file name: {}", name.display()),
                )
            })?;
            let relative = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path)?;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("Links cannot be kept in a snapshot: {}", path.display()),
                ));
            }
            let entry = ScannedEntry {
                relative,
                path,
                metadata,
            };
            if entry.metadata.is_dir() {
                children.push((entry.path.clone(), entry.relative.clone()));
                scanned.directories.push(entry);
            } else {
                scanned.files.push(entry);
            }
        }
        // Reversed so that the stack visits folders in name order.
        pending.extend(children.into_iter().rev());
    }
    scanned
        .directories
        .sort_by(|a, b| a.relative.cmp(&b.relative));
    scanned.files.sort_by(|a, b| a.relative.cmp(&b.relative));
    Ok(scanned)
}

fn copy_hashing(
    input: &mut File,
    destination: &Path,
    progress: &mut dyn FnMut(u64),
) -> io::Result<String> {
    let mut output = File::create(destination)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; BUFFER];
    loop {
        let read = match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        hasher.update(&buffer[..read]);
        output.write_all(&buffer[..read])?;
        progress(read as u64);
    }
    output.flush()?;
    Ok(hasher.finalize().to_hex().to_string())
}

fn times(metadata: &fs::Metadata) -> Times {
    Times {
        created: metadata.creation_time(),
        modified: metadata.last_write_time(),
    }
}

fn attributes(metadata: &fs::Metadata) -> u32 {
    metadata.file_attributes() & KEPT_ATTRIBUTES
}

fn system_time(file_time: u64) -> SystemTime {
    let since_unix = |intervals: u64| Duration::from_nanos(intervals.saturating_mul(100));
    if file_time >= UNIX_EPOCH_IN_FILE_TIME {
        SystemTime::UNIX_EPOCH + since_unix(file_time - UNIX_EPOCH_IN_FILE_TIME)
    } else {
        SystemTime::UNIX_EPOCH - since_unix(UNIX_EPOCH_IN_FILE_TIME - file_time)
    }
}

fn set_times(path: &Path, times: Times, directory: bool) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.access_mode(FILE_WRITE_ATTRIBUTES);
    if directory {
        options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    while_in_use(|| options.open(path))?.set_times(
        FileTimes::new()
            .set_created(system_time(times.created))
            .set_modified(system_time(times.modified)),
    )
}

/// Tries an operation on a file again while another program has the file open for a moment.
fn while_in_use<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    let deadline = Instant::now() + IN_USE_TIMEOUT;
    let mut wait = Duration::from_millis(50);
    loop {
        match operation() {
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
                ) && Instant::now() + wait < deadline =>
            {
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_secs(1));
            }
            result => return result,
        }
    }
}

fn set_attributes(path: &Path, attributes: u32) -> io::Result<()> {
    use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
    use windows::core::HSTRING;

    let attributes = match attributes & KEPT_ATTRIBUTES {
        0 => FILE_ATTRIBUTE_NORMAL,
        attributes => attributes,
    };
    let path = HSTRING::from(path);
    while_in_use(|| {
        unsafe { SetFileAttributesW(&path, FILE_FLAGS_AND_ATTRIBUTES(attributes)) }
            .map_err(io::Error::from)
    })
}

fn remove_file(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.file_attributes() & FILE_ATTRIBUTE_READONLY != 0 {
        set_attributes(path, 0)?;
    }
    while_in_use(|| fs::remove_file(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PC_A: &str = "00000000-0000-4000-8000-00000000000a";
    const PC_B: &str = "00000000-0000-4000-8000-00000000000b";

    struct TemporaryFolder(PathBuf);

    impl TemporaryFolder {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("primula-box-store-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TemporaryFolder {
        fn drop(&mut self) {
            if let Ok(scanned) = scan(&self.0) {
                for entry in scanned.files.iter().chain(&scanned.directories) {
                    let _ = set_attributes(&entry.path, 0);
                }
            }
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(root: &Path, relative: &str, content: &str) {
        let path = join(root, relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// The files and folders below `root`, with their contents, attributes and modification
    /// times.
    fn state(root: &Path) -> Vec<(String, Option<String>, u32, u64)> {
        let scanned = scan(root).unwrap();
        let mut state: Vec<_> = scanned
            .files
            .iter()
            .map(|file| {
                (
                    file.relative.clone(),
                    Some(fs::read_to_string(&file.path).unwrap()),
                    attributes(&file.metadata),
                    times(&file.metadata).modified,
                )
            })
            .chain(scanned.directories.iter().map(|directory| {
                (
                    directory.relative.clone(),
                    None,
                    attributes(&directory.metadata),
                    times(&directory.metadata).modified,
                )
            }))
            .collect();
        state.sort();
        state
    }

    fn blob_count(store: &Path) -> usize {
        fs::read_dir(store.join(BLOBS))
            .unwrap()
            .map(|group| fs::read_dir(group.unwrap().path()).unwrap().count())
            .sum()
    }

    fn no_progress() -> impl FnMut(u64, u64) {
        |_, _| {}
    }

    fn details(label: &str) -> Details {
        Details {
            label: label.to_owned(),
            box_name: "BoxA".to_owned(),
            ..Details::default()
        }
    }

    /// Makes everything below `path` look written before the grace period.
    fn age(path: &Path) {
        let old = SystemTime::now() - GRACE_PERIOD - Duration::from_secs(60);
        let scanned = scan(path).unwrap();
        for entry in scanned.files.iter().chain(&scanned.directories) {
            let mut options = OpenOptions::new();
            options.access_mode(FILE_WRITE_ATTRIBUTES);
            if entry.metadata.is_dir() {
                options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
            }
            options
                .open(&entry.path)
                .unwrap()
                .set_times(FileTimes::new().set_modified(old))
                .unwrap();
        }
    }

    fn set_modified(path: &Path, file_time: u64) {
        set_times(
            path,
            Times {
                created: file_time,
                modified: file_time,
            },
            path.is_dir(),
        )
        .unwrap();
    }

    #[test]
    fn restores_files_folders_times_and_attributes_as_captured() {
        let folder = TemporaryFolder::new();
        let source = folder.0.join("box");
        write(&source, "drive/C/Game/game.exe", "game");
        write(&source, "drive/C/Game/data/a.dat", "data a");
        write(&source, "user/current/save.dat", "save");
        fs::create_dir_all(source.join("drive/C/Game/empty")).unwrap();
        set_attributes(
            &source.join("drive/C/Game/data/a.dat"),
            FILE_ATTRIBUTE_READONLY,
        )
        .unwrap();
        set_modified(
            &source.join("user/current/save.dat"),
            130_000_000_000_000_000,
        );
        set_modified(&source.join("drive/C/Game/empty"), 125_000_000_000_000_000);
        let before = state(&source);

        let store = Store::open(&folder.0.join("store")).unwrap();
        let mut reports = Vec::new();
        let manifest = store
            .capture(&source, details("Installed"), None, &mut |done, total| {
                reports.push((done, total))
            })
            .unwrap();
        assert_eq!(reports.last(), Some(&(14, 14)));
        assert_eq!(manifest.size(), 14);
        assert_eq!(store.list().unwrap(), std::slice::from_ref(&manifest));

        write(&source, "user/current/save.dat", "changed save");
        write(&source, "user/current/new.dat", "new");
        fs::create_dir_all(source.join("drive/C/New/Deep")).unwrap();
        write(&source, "drive/C/New/Deep/file.txt", "new");
        set_attributes(
            &source.join("drive/C/Game/game.exe"),
            FILE_ATTRIBUTE_READONLY,
        )
        .unwrap();
        remove_file(&source.join("drive/C/Game/data/a.dat")).unwrap();
        fs::remove_dir(source.join("drive/C/Game/empty")).unwrap();
        // A file where a folder was, and a folder where a file was.
        fs::remove_dir(source.join("drive/C/Game/data")).unwrap();
        write(&source, "drive/C/Game/data", "not a folder");
        write(
            &source,
            "drive/C/Game/game.exe.primula-restoring",
            "left over",
        );

        let mut restored = Vec::new();
        store
            .restore(&manifest, &source, &mut |done, total| {
                restored.push((done, total))
            })
            .unwrap();
        assert_eq!(state(&source), before);
        // game.exe is unchanged and is not written again.
        assert_eq!(restored.last(), Some(&(10, 10)));

        let empty = folder.0.join("empty");
        store
            .restore(&manifest, &empty, &mut no_progress())
            .unwrap();
        assert_eq!(state(&empty), before);
    }

    #[test]
    fn a_later_snapshot_stores_only_changed_contents_and_deleting_keeps_shared_ones() {
        let folder = TemporaryFolder::new();
        let source = folder.0.join("box");
        write(&source, "a.txt", "a");
        write(&source, "b.txt", "b");
        let store_path = folder.0.join("store");
        let store = Store::open_shared(&store_path).unwrap();
        let first = store
            .capture(&source, details("First"), None, &mut no_progress())
            .unwrap();
        assert_eq!(blob_count(&store_path), 2);

        write(&source, "b.txt", "changed");
        write(&source, "c.txt", "a");
        let mut copied = 0;
        let second = store
            .capture(&source, details("Second"), Some(&first), &mut |done, _| {
                copied = done
            })
            .unwrap();
        assert_eq!(blob_count(&store_path), 3);
        assert_eq!(copied, 1 + 7 + 1);
        assert_eq!(second.files[0].hash, first.files[0].hash);
        assert_eq!(second.files[2].hash, first.files[0].hash);

        // Contents are kept for a while after no snapshot names them.
        store.delete(&first.id).unwrap();
        assert_eq!(blob_count(&store_path), 3);
        let third = store
            .capture(&source, details("Third"), Some(&second), &mut no_progress())
            .unwrap();
        store.delete(&third.id).unwrap();
        age(&store_path.join(BLOBS));
        store.delete(&first.id).unwrap_err();
        store.collect_garbage().unwrap();
        assert_eq!(blob_count(&store_path), 2);
        assert_eq!(store.list().unwrap(), std::slice::from_ref(&second));
        store.delete(&second.id).unwrap();
        assert_eq!(blob_count(&store_path), 0);
    }

    #[test]
    fn a_missing_source_is_an_empty_snapshot_that_empties_the_target() {
        let folder = TemporaryFolder::new();
        let store = Store::open(&folder.0.join("store")).unwrap();
        let manifest = store
            .capture(
                &folder.0.join("missing"),
                details("Empty"),
                None,
                &mut no_progress(),
            )
            .unwrap();
        assert!(manifest.files.is_empty() && manifest.directories.is_empty());
        let target = folder.0.join("target");
        write(&target, "a/b.txt", "b");
        store
            .restore(&manifest, &target, &mut no_progress())
            .unwrap();
        assert!(state(&target).is_empty());
    }

    #[test]
    fn copies_a_snapshot_with_only_the_contents_the_other_store_lacks() {
        let folder = TemporaryFolder::new();
        let source = folder.0.join("box");
        write(&source, "a.txt", "a");
        write(&source, "b.txt", "b");
        let local = Store::open(&folder.0.join("local")).unwrap();
        let archive_path = folder.0.join("archive");
        let archive = Store::open(&archive_path).unwrap();
        let mut first_details = details("First");
        first_details.box_settings = vec![BoxSetting {
            name: "Enabled".to_owned(),
            value: "y".to_owned(),
        }];
        first_details.games = vec![GameRecord {
            game_id: "game-1".to_owned(),
            user_title: None,
            registered_window_title: "Title".to_owned(),
            executable: "drive/C/Games/Title/game.exe".to_owned(),
            virtual_executable_path: r"C:\Games\Title\game.exe".to_owned(),
            erogamescape_game_id: Some(1),
            vndb_id: None,
            history: GameHistory::default(),
        }];
        let first = local
            .capture(&source, first_details, None, &mut no_progress())
            .unwrap();
        assert!(archive.read(&first.id).is_err());
        let mut copied = 0;
        local
            .copy_to(&archive, &first.id, &mut |done, _| copied = done)
            .unwrap();
        assert_eq!(copied, 2);
        assert_eq!(archive.read(&first.id).unwrap(), first);

        write(&source, "b.txt", "changed");
        let second = local
            .capture(&source, details("Second"), Some(&first), &mut no_progress())
            .unwrap();
        local
            .copy_to(&archive, &second.id, &mut |done, _| copied = done)
            .unwrap();
        assert_eq!(copied, 7);
        assert_eq!(blob_count(&archive_path), 3);

        let target = folder.0.join("target");
        archive
            .restore(&second, &target, &mut no_progress())
            .unwrap();
        assert_eq!(state(&target), state(&source));
    }

    #[test]
    fn waits_for_a_file_another_program_has_open_for_a_moment() {
        const FILE_SHARE_READ: u32 = 1;
        let folder = TemporaryFolder::new();
        let path = folder.0.join("save.dat");
        fs::write(&path, "1").unwrap();
        // Like a sync tool reading the file without letting it be renamed meanwhile.
        let reader = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
            .unwrap();
        assert_eq!(
            fs::rename(&path, folder.0.join("other.dat"))
                .unwrap_err()
                .raw_os_error(),
            Some(32)
        );
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(reader);
        });
        while_in_use(|| fs::rename(&path, folder.0.join("renamed.dat"))).unwrap();
        release.join().unwrap();
        assert!(folder.0.join("renamed.dat").is_file());
        // Other failures are not waited for.
        assert!(while_in_use(|| fs::remove_file(&path)).is_err());
    }

    #[test]
    fn deleting_a_snapshot_attaches_its_children_to_its_parent() {
        let folder = TemporaryFolder::new();
        let store = Store::open(&folder.0.join("store")).unwrap();
        let source = folder.0.join("source");
        let take = |label: &str, parent: Option<&str>| {
            store
                .capture(
                    &source,
                    Details {
                        parent: parent.map(str::to_owned),
                        ..details(label)
                    },
                    None,
                    &mut no_progress(),
                )
                .unwrap()
                .id
        };
        let root = take("Root", None);
        let middle = take("Middle", Some(&root));
        let first = take("First", Some(&middle));
        let second = take("Second", Some(&middle));
        assert_eq!(store.head(PC_A, "BoxA").unwrap(), None);
        store.set_head(PC_A, "BoxA", Some(&middle)).unwrap();
        // Another PC's box is at another snapshot.
        store.set_head(PC_B, "BoxA", Some(&first)).unwrap();
        assert_eq!(store.head(PC_A, "boxa").unwrap(), Some(middle.clone()));
        let mut heads = store.heads_of_box("boxa").unwrap();
        heads.sort();
        let mut expected = vec![middle.clone(), first.clone()];
        expected.sort();
        assert_eq!(heads, expected);

        store.delete(&middle).unwrap();
        assert_eq!(store.read(&first).unwrap().parent, Some(root.clone()));
        assert_eq!(store.read(&second).unwrap().parent, Some(root.clone()));
        assert_eq!(store.head(PC_A, "BoxA").unwrap(), Some(root.clone()));
        assert_eq!(store.head(PC_B, "BoxA").unwrap(), Some(first.clone()));
        store.delete(&root).unwrap();
        assert_eq!(store.read(&first).unwrap().parent, None);
        assert_eq!(store.head(PC_A, "BoxA").unwrap(), None);
        store.set_head(PC_A, "BoxA", Some(&second)).unwrap();
        store.set_head(PC_A, "BoxA", None).unwrap();
        assert_eq!(store.head(PC_A, "BoxA").unwrap(), None);
        assert!(store.set_head("../pc", "BoxA", None).is_err());
    }

    #[test]
    fn remembers_when_a_box_was_set_to_a_snapshot_and_reads_heads_without_it() {
        let folder = TemporaryFolder::new();
        let store = Store::open(&folder.0.join("store")).unwrap();
        fs::create_dir_all(folder.0.join("store").join(HEADS)).unwrap();
        fs::write(
            store.heads_path(PC_A).unwrap(),
            r#"{"boxa":"old","boxb":{"id":"new","since":"2026-01-01T00:00:00+00:00"}}"#,
        )
        .unwrap();
        assert_eq!(store.head(PC_A, "BoxA").unwrap(), Some("old".to_owned()));
        assert_eq!(store.head_since(PC_A, "BoxA").unwrap(), None);
        assert_eq!(store.head(PC_A, "BoxB").unwrap(), Some("new".to_owned()));
        assert_eq!(
            store.head_since(PC_A, "BoxB").unwrap().as_deref(),
            Some("2026-01-01T00:00:00+00:00")
        );

        store.set_head(PC_A, "BoxA", Some("old")).unwrap();
        let since = store.head_since(PC_A, "BoxA").unwrap().unwrap();
        assert!(chrono::DateTime::parse_from_rfc3339(&since).is_ok());
        assert_eq!(store.head(PC_A, "BoxB").unwrap(), Some("new".to_owned()));
    }

    #[test]
    fn tells_whether_a_folder_is_still_as_a_snapshot_left_it() {
        let folder = TemporaryFolder::new();
        let source = folder.0.join("box");
        write(&source, "Save/a.txt", "a");
        let store = Store::open(&folder.0.join("store")).unwrap();
        let snapshot = store
            .capture(&source, details("First"), None, &mut no_progress())
            .unwrap();
        assert!(matches(&snapshot, &source).unwrap());

        fs::rename(source.join("Save"), source.join("SAVE")).unwrap();
        assert!(matches(&snapshot, &source).unwrap());
        set_modified(&source.join("SAVE").join("a.txt"), 0x01DC_0000_0000_0000);
        assert!(!matches(&snapshot, &source).unwrap());
        store
            .restore(&snapshot, &source, &mut no_progress())
            .unwrap();
        assert!(matches(&snapshot, &source).unwrap());
        fs::create_dir_all(source.join("Other")).unwrap();
        assert!(!matches(&snapshot, &source).unwrap());
        fs::remove_dir(source.join("Other")).unwrap();
        write(&source, "Save/b.txt", "b");
        assert!(!matches(&snapshot, &source).unwrap());
    }

    #[test]
    fn locks_and_unlocks_a_snapshot() {
        let folder = TemporaryFolder::new();
        let store = Store::open(&folder.0.join("store")).unwrap();
        let snapshot = store
            .capture(
                &folder.0.join("source"),
                details("First"),
                None,
                &mut no_progress(),
            )
            .unwrap();
        assert!(!snapshot.locked);
        store.set_locked(&snapshot.id, true).unwrap();
        assert!(store.read(&snapshot.id).unwrap().locked);
        store.set_locked(&snapshot.id, false).unwrap();
        assert!(!store.read(&snapshot.id).unwrap().locked);
        // Snapshots saved before locks were kept read as unlocked.
        let mut value = serde_json::to_value(store.read(&snapshot.id).unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("locked");
        let older: Manifest = serde_json::from_value(value).unwrap();
        assert!(!older.locked);
    }

    #[test]
    fn renaming_keeps_a_snapshot_saved_by_itself_like_one_saved_by_hand() {
        let folder = TemporaryFolder::new();
        let store = Store::open(&folder.0.join("store")).unwrap();
        let manifest = store
            .capture(
                &folder.0.join("source"),
                Details {
                    automatic: true,
                    ..details("Auto-save")
                },
                None,
                &mut no_progress(),
            )
            .unwrap();
        store.rename(&manifest.id, "Route A").unwrap();
        let renamed = store.read(&manifest.id).unwrap();
        assert_eq!(renamed.label, "Route A");
        assert!(!renamed.automatic);
        assert_eq!(renamed.files, manifest.files);
    }

    #[test]
    fn damaged_contents_are_not_restored() {
        let folder = TemporaryFolder::new();
        let source = folder.0.join("box");
        write(&source, "a.txt", "original");
        let store_path = folder.0.join("store");
        let store = Store::open(&store_path).unwrap();
        let manifest = store
            .capture(&source, details("First"), None, &mut no_progress())
            .unwrap();
        fs::write(
            store.blob_path(&manifest.files[0].hash).unwrap(),
            "damaged!",
        )
        .unwrap();
        write(&source, "a.txt", "current");
        let error = store
            .restore(&manifest, &source, &mut no_progress())
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(source.join("a.txt")).unwrap(), "current");
        assert!(!source.join("a.txt.primula-restoring").exists());
    }

    #[test]
    fn manifests_that_would_leave_the_target_are_refused() {
        let folder = TemporaryFolder::new();
        let store = Store::open(&folder.0.join("store")).unwrap();
        let mut manifest = store
            .capture(
                &folder.0.join("missing"),
                details("Empty"),
                None,
                &mut no_progress(),
            )
            .unwrap();
        for path in [
            "../outside",
            "a/../../b",
            "C:/x",
            r"a\..\b",
            "",
            "a//b",
            "con.",
        ] {
            manifest.directories = vec![DirectoryEntry {
                path: path.to_owned(),
                times: Times {
                    created: 0,
                    modified: 0,
                },
                attributes: 0,
            }];
            assert!(
                store
                    .restore(&manifest, &folder.0.join("target"), &mut no_progress())
                    .is_err(),
                "{path}"
            );
        }
        assert!(store.read("../store").is_err());
    }

    #[test]
    fn files_left_long_ago_by_an_unfinished_operation_are_cleared_on_open() {
        let folder = TemporaryFolder::new();
        let store_path = folder.0.join("store");
        let temporaries = store_path.join(TEMPORARY);
        drop(Store::open_shared(&store_path).unwrap());
        assert_eq!(fs::read_dir(&temporaries).unwrap().count(), 0);
        // Another writer's folder is kept while it may still be in use.
        let other = Store::open_shared(&store_path).unwrap();
        fs::write(other.temporary.join("partial"), "partial").unwrap();
        std::mem::forget(other);
        let store = Store::open_shared(&store_path).unwrap();
        assert_eq!(fs::read_dir(&temporaries).unwrap().count(), 2);
        drop(store);
        age(&temporaries);
        drop(Store::open_shared(&store_path).unwrap());
        assert_eq!(fs::read_dir(&temporaries).unwrap().count(), 0);
        // A store only this app uses keeps what another operation here is writing.
        let other = Store::open(&store_path).unwrap();
        fs::write(other.temporary.join("partial"), "partial").unwrap();
        drop(Store::open(&store_path).unwrap());
        assert!(other.temporary.join("partial").is_file());
        std::mem::forget(other);
        // Removing the store leaves the other files in its folder.
        fs::write(store_path.join("other.json"), "{}").unwrap();
        Store::remove(&store_path).unwrap();
        assert_eq!(
            fs::read_dir(&store_path)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect::<Vec<_>>(),
            ["other.json"]
        );
        Store::remove(&folder.0.join("missing")).unwrap();
        fs::write(store_path.join(STORE_FILE), r#"{"format":2}"#).unwrap();
        assert!(Store::open(&store_path).is_err());
    }
}
