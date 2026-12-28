use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use image::{ImageFormat, ImageReader};
use reqwest::Client;
use rusqlite::OptionalExtension;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::settings::{SettingsState, ThumbnailSource};

pub(crate) mod archived;

const CACHE_SECONDS: u64 = 180 * 24 * 60 * 60;
const RETRY_SECONDS: u64 = 10 * 60;
/// How long to wait before trying a source that failed again, when another one had an image. Some
/// sources cannot be reached from some countries at all.
const RETRY_WITH_IMAGE_SECONDS: u64 = 24 * 60 * 60;
const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_PAGE_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) struct ThumbnailState {
    client: Client,
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    cache_revision: Mutex<CacheRevisions>,
    hosts: Mutex<HashMap<String, Arc<HostGate>>>,
    priorities: Mutex<HashMap<String, Arc<AtomicU8>>>,
    bulk_refreshing: AtomicBool,
    stopping: AtomicBool,
}

struct BulkRefreshGuard<'a>(&'a AtomicBool);

impl Drop for BulkRefreshGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(ThumbnailState {
        client: build_client()?,
        locks: Mutex::new(HashMap::new()),
        cache_revision: Mutex::new(CacheRevisions::default()),
        hosts: Mutex::new(HashMap::new()),
        priorities: Mutex::new(HashMap::new()),
        bulk_refreshing: AtomicBool::new(false),
        stopping: AtomicBool::new(false),
    });
    Ok(())
}

fn build_client() -> Result<Client, reqwest::Error> {
    Client::builder()
        .user_agent(concat!(
            "Primula/",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/ksikou23/primula)"
        ))
        .timeout(Duration::from_secs(15))
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .build()
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct ImageInfo {
    fanza_genre: Option<String>,
    fanza_subgenre: Option<String>,
    fanza_id: Option<String>,
    booth_id: Option<String>,
    dlsite_id: Option<String>,
    steam_id: Option<String>,
    vndb_cover_url: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Cache {
    expires_at: u64,
    image: Option<String>,
    source: Option<ThumbnailSource>,
    #[serde(default)]
    failed: bool,
    #[serde(default)]
    refreshed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CacheRevision {
    all: u64,
    game: u64,
}

#[derive(Default)]
struct CacheRevisions {
    all: u64,
    games: HashMap<String, u64>,
}

impl CacheRevisions {
    fn for_game(&self, game_id: &str) -> CacheRevision {
        CacheRevision {
            all: self.all,
            game: self.games.get(game_id).copied().unwrap_or_default(),
        }
    }

    fn advance_game(&mut self, game_id: &str) -> Result<(), String> {
        let revision = self.games.entry(game_id.to_owned()).or_default();
        *revision = revision
            .checked_add(1)
            .ok_or("Thumbnail cache revision overflow")?;
        Ok(())
    }
}

impl Cache {
    fn is_current(&self, now: u64) -> bool {
        self.expires_at > now && (self.image.is_none() || self.source.is_some() || self.failed)
    }
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn source_url(info: &ImageInfo, source: ThumbnailSource) -> Result<Option<String>, String> {
    match source {
        ThumbnailSource::Fanza => {
            let Some(id) = info.fanza_id.as_deref().filter(|value| !value.is_empty()) else {
                return Ok(None);
            };
            if !identifier(id) {
                return Err("Invalid FANZA ID".into());
            }
            let (path, suffix) = match (info.fanza_genre.as_deref(), info.fanza_subgenre.as_deref())
            {
                (Some("digital"), Some("pcgame")) => ("digital/pcgame", "ps"),
                (Some("mono"), Some("pcgame")) => ("mono/game", "ps"),
                (Some("digital"), Some("doujin")) => ("digital/game", "pl"),
                (Some("mono"), Some("doujin")) => ("mono/doujin", "pl"),
                _ => return Err("Unsupported FANZA image category".into()),
            };
            Ok(Some(format!(
                "https://pics.dmm.co.jp/{path}/{id}/{id}{suffix}.jpg"
            )))
        }
        ThumbnailSource::Booth => {
            let Some(id) = info.booth_id.as_deref().filter(|value| !value.is_empty()) else {
                return Ok(None);
            };
            if !id.bytes().all(|byte| byte.is_ascii_digit()) || id == "0" {
                return Err("Invalid BOOTH ID".into());
            }
            Ok(Some(format!("https://booth.pm/ja/items/{id}")))
        }
        ThumbnailSource::Dlsite => {
            let Some(id) = info.dlsite_id.as_deref().filter(|value| !value.is_empty()) else {
                return Ok(None);
            };
            let (prefix, category) = if id.starts_with("RJ") {
                ("RJ", "doujin")
            } else if id.starts_with("VJ") {
                ("VJ", "professional")
            } else {
                return Err("Unsupported DLsite ID".into());
            };
            let digits = &id[2..];
            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err("Invalid DLsite ID".into());
            }
            let number: u64 = digits
                .parse()
                .map_err(|error: std::num::ParseIntError| error.to_string())?;
            let bucket = number.checked_add(999).ok_or("Invalid DLsite ID")? / 1000 * 1000;
            Ok(Some(format!(
                "https://img.dlsite.jp/modpub/images2/work/{category}/{prefix}{bucket:0width$}/{id}_img_main.jpg",
                width = digits.len()
            )))
        }
        ThumbnailSource::Steam => {
            let Some(id) = info.steam_id.as_deref().filter(|value| !value.is_empty()) else {
                return Ok(None);
            };
            if !id.bytes().all(|byte| byte.is_ascii_digit()) || id == "0" {
                return Err("Invalid Steam ID".into());
            }
            Ok(Some(format!(
                "https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/library_600x900.jpg"
            )))
        }
        ThumbnailSource::Vndb => Ok(info.vndb_cover_url.clone()),
        ThumbnailSource::Exe => Err("Executable icon is not a remote source".into()),
    }
}

#[derive(Default)]
struct HostQueue {
    busy: bool,
    last: Option<Instant>,
    next_ticket: u64,
    waiting: Vec<(u64, Arc<AtomicU8>)>,
}

#[derive(Default)]
struct HostGate {
    queue: Mutex<HostQueue>,
    notify: tokio::sync::Notify,
}

struct HostWaiter {
    gate: Arc<HostGate>,
    ticket: u64,
    queued: bool,
}

impl Drop for HostWaiter {
    fn drop(&mut self) {
        if self.queued {
            match self.gate.queue.lock() {
                Ok(mut queue) => queue.waiting.retain(|(ticket, _)| *ticket != self.ticket),
                Err(error) => eprintln!("Failed to remove thumbnail host waiter: {error}"),
            }
            self.gate.notify.notify_waiters();
        }
    }
}

struct HostPermit {
    gate: Arc<HostGate>,
    started: bool,
}

impl Drop for HostPermit {
    fn drop(&mut self) {
        match self.gate.queue.lock() {
            Ok(mut queue) => {
                queue.busy = false;
                if self.started {
                    queue.last = Some(Instant::now());
                }
            }
            Err(error) => eprintln!("Failed to release thumbnail host: {error}"),
        }
        self.gate.notify.notify_waiters();
    }
}

impl HostGate {
    async fn acquire(
        self: &Arc<Self>,
        priority: Arc<AtomicU8>,
        stopping: &AtomicBool,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<HostPermit, String> {
        let ticket = {
            let mut queue = self.queue.lock().map_err(|error| error.to_string())?;
            let ticket = queue.next_ticket;
            queue.next_ticket = ticket
                .checked_add(1)
                .ok_or("Thumbnail host queue overflow")?;
            queue.waiting.push((ticket, priority));
            ticket
        };
        let mut waiter = HostWaiter {
            gate: Arc::clone(self),
            ticket,
            queued: true,
        };
        self.notify.notify_waiters();
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let delay = {
                let mut queue = self.queue.lock().map_err(|error| error.to_string())?;
                if stopping.load(Ordering::Acquire) {
                    return Err("thumbnail_shutdown".into());
                }
                check()?;
                let first = queue
                    .waiting
                    .iter()
                    .max_by_key(|(ticket, priority)| {
                        (priority.load(Ordering::Acquire), std::cmp::Reverse(*ticket))
                    })
                    .map(|(ticket, _)| *ticket);
                let delay = queue
                    .last
                    .map(|last| Duration::from_secs(1).saturating_sub(last.elapsed()))
                    .unwrap_or_default();
                if !queue.busy && delay.is_zero() && first == Some(ticket) {
                    queue.busy = true;
                    queue.waiting.retain(|(queued, _)| *queued != ticket);
                    waiter.queued = false;
                    return Ok(HostPermit {
                        gate: Arc::clone(self),
                        started: false,
                    });
                }
                if !queue.busy && first == Some(ticket) && !delay.is_zero() {
                    Some(delay)
                } else {
                    None
                }
            };
            if let Some(delay) = delay {
                let _ = tokio::time::timeout(delay, &mut notified).await;
            } else {
                notified.await;
            }
        }
    }
}

impl ThumbnailState {
    fn priority(&self, game_id: &str) -> Result<Arc<AtomicU8>, String> {
        let mut priorities = self.priorities.lock().map_err(|error| error.to_string())?;
        Ok(Arc::clone(
            priorities.entry(game_id.to_owned()).or_default(),
        ))
    }

    fn set_priority(&self, game_id: &str, priority: u8) -> Result<(), String> {
        if self.priority(game_id)?.swap(priority, Ordering::AcqRel) == priority {
            return Ok(());
        }
        for gate in self
            .hosts
            .lock()
            .map_err(|error| error.to_string())?
            .values()
        {
            gate.notify.notify_waiters();
        }
        Ok(())
    }

    async fn get_bytes(
        &self,
        url: &str,
        limit: u64,
        priority: Arc<AtomicU8>,
        game_id: &str,
        revision: CacheRevision,
    ) -> Result<Option<Vec<u8>>, String> {
        follow_redirects(url, |url, host| {
            let priority = Arc::clone(&priority);
            async move {
                let gate = {
                    let mut hosts = self.hosts.lock().map_err(|error| error.to_string())?;
                    Arc::clone(hosts.entry(host).or_default())
                };
                let mut permit = gate
                    .acquire(priority, &self.stopping, || {
                        self.check_revision(game_id, revision)
                    })
                    .await?;
                self.check_revision(game_id, revision)?;
                permit.started = true;
                let mut response = self
                    .client
                    .get(url.clone())
                    .send()
                    .await
                    .map_err(|error| error.to_string())?;
                let status = response.status();
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .map(|value| value.to_str().map(str::to_owned))
                    .transpose()
                    .map_err(|error| error.to_string())?;
                let mut bytes = Vec::new();
                if status.is_success() {
                    while let Some(chunk) =
                        response.chunk().await.map_err(|error| error.to_string())?
                    {
                        if bytes.len().saturating_add(chunk.len()) as u64 > limit {
                            return Err(format!("Response too large from {url}"));
                        }
                        bytes.extend_from_slice(&chunk);
                    }
                }
                Ok((status, location, bytes))
            }
        })
        .await
    }

    fn check_revision(&self, game_id: &str, revision: CacheRevision) -> Result<(), String> {
        let current = self
            .cache_revision
            .lock()
            .map_err(|error| error.to_string())?;
        if current.for_game(game_id) != revision {
            return Err("thumbnail_changed".into());
        }
        Ok(())
    }

    fn notify_hosts(&self) -> Result<(), String> {
        for gate in self
            .hosts
            .lock()
            .map_err(|error| error.to_string())?
            .values()
        {
            gate.notify.notify_waiters();
        }
        Ok(())
    }
}

async fn follow_redirects<F, Fut>(url: &str, mut request: F) -> Result<Option<Vec<u8>>, String>
where
    F: FnMut(reqwest::Url, String) -> Fut,
    Fut: std::future::Future<Output = Result<(reqwest::StatusCode, Option<String>, Vec<u8>), String>>,
{
    let mut url = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
    for redirects in 0..=5 {
        let host = url.host_str().ok_or("URL has no host")?.to_owned();
        if url.scheme() != "https"
            || !matches!(
                host.as_str(),
                "booth.pm"
                    | "booth.pximg.net"
                    | "pics.dmm.co.jp"
                    | "img.dlsite.jp"
                    | "cdn.cloudflare.steamstatic.com"
                    | "t.vndb.org"
            )
            || url.port_or_known_default() != Some(443)
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("Unexpected thumbnail URL".into());
        }
        let (status, location, bytes) = request(url.clone(), host).await?;
        if status.is_redirection() {
            if redirects == 5 {
                return Err("Too many thumbnail redirects".into());
            }
            url = url
                .join(&location.ok_or("Redirect missing location")?)
                .map_err(|error| error.to_string())?;
            continue;
        }
        if status.as_u16() == 404 {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(format!("HTTP {status} from {url}"));
        }
        return Ok(Some(bytes));
    }
    Err("Too many thumbnail redirects".into())
}

fn booth_image_url(page: &[u8]) -> Result<String, String> {
    let html = std::str::from_utf8(page).map_err(|error| error.to_string())?;
    let document = Html::parse_document(html);
    let selector = Selector::parse("meta[property='og:image']").expect("static selector");
    let value = document
        .select(&selector)
        .next()
        .and_then(|element| element.value().attr("content"))
        .ok_or("Missing BOOTH image")?;
    let url = reqwest::Url::parse(value).map_err(|error| error.to_string())?;
    if url.scheme() != "https" || url.host_str() != Some("booth.pximg.net") {
        return Err("Unexpected BOOTH image URL".into());
    }
    Ok(url.into())
}

async fn fetch_image(
    state: &ThumbnailState,
    source: ThumbnailSource,
    url: &str,
    priority: Arc<AtomicU8>,
    game_id: &str,
    revision: CacheRevision,
) -> Result<Option<String>, String> {
    let image_url = if source == ThumbnailSource::Booth {
        let Some(page) = state
            .get_bytes(
                url,
                MAX_PAGE_BYTES,
                Arc::clone(&priority),
                game_id,
                revision,
            )
            .await?
        else {
            return Ok(None);
        };
        tauri::async_runtime::spawn_blocking(move || booth_image_url(&page))
            .await
            .map_err(|error| error.to_string())??
    } else {
        url.to_owned()
    };
    let Some(bytes) = state
        .get_bytes(&image_url, MAX_IMAGE_BYTES, priority, game_id, revision)
        .await?
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || decode_image(bytes))
        .await
        .map_err(|error| error.to_string())?
}

fn decode_image(bytes: Vec<u8>) -> Result<Option<String>, String> {
    let mut reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mime = match reader.format() {
        Some(ImageFormat::Jpeg) => "image/jpeg",
        Some(ImageFormat::Png) => "image/png",
        Some(ImageFormat::WebP) => "image/webp",
        Some(ImageFormat::Gif) => "image/gif",
        _ => return Err("Unsupported image format".into()),
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|error| error.to_string())?;
    Ok(Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )))
}

fn now_seconds() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|error| error.to_string())
}

async fn choose_image<F, Fut>(
    game_id: &str,
    priority: &[ThumbnailSource],
    mut fetch: F,
) -> Result<(Option<(String, ThumbnailSource)>, bool), String>
where
    F: FnMut(ThumbnailSource) -> Fut,
    Fut: std::future::Future<Output = Result<Option<String>, String>>,
{
    let mut failed = false;
    for source in priority {
        match fetch(*source).await {
            Ok(Some(value)) => return Ok((Some((value, *source)), failed)),
            Ok(None) => {}
            Err(error) if error == "thumbnail_shutdown" || error == "thumbnail_changed" => {
                return Err(error);
            }
            Err(error) => {
                eprintln!("Thumbnail {source:?} failed for {game_id}: {error}");
                failed = true;
            }
        }
    }
    Ok((None, failed))
}

#[derive(Clone)]
struct GameImageInfo {
    /// None for a game not registered here.
    executable_path: Option<String>,
    remote: ImageInfo,
}

fn image_info(app: &tauri::AppHandle, game_id: &str) -> Result<GameImageInfo, String> {
    let path = crate::games::storage::database_path(app).map_err(|error| error.to_string())?;
    let connection = crate::games::storage::open_existing_database_read_only(&path)
        .map_err(|error| error.to_string())?;
    match query_image_info(&connection, game_id) {
        // A game whose box is in the archive, not retrieved here yet.
        Err(error) if error == "not_found" => match archived::read(app, game_id)? {
            Some(thumbnail) => Ok(GameImageInfo {
                executable_path: None,
                remote: thumbnail.remote,
            }),
            None => Err(error),
        },
        result => result,
    }
}

/// The icon of a game's executable, or, where the executable is not, as for a game whose box is
/// in the archive, the icon a PC that has it put there.
fn executable_or_archived_icon(
    app: &tauri::AppHandle,
    game_id: &str,
    executable_path: Option<&str>,
) -> Result<Option<String>, String> {
    if let Some(path) = executable_path
        && let Some(icon) = executable_thumbnail(path)?
    {
        return Ok(Some(icon));
    }
    Ok(archived::read(app, game_id)?.and_then(|thumbnail| thumbnail.executable_icon))
}

fn query_image_info(
    connection: &rusqlite::Connection,
    game_id: &str,
) -> Result<GameImageInfo, String> {
    connection
        .query_row(
            "SELECT g.executable_path, e.fanza_genre, e.fanza_subgenre, e.fanza_id, e.booth_id, e.dlsite_id, e.steam_id, v.cover_url
             FROM games g
             LEFT JOIN game_erogamescape_links l ON l.game_id = g.game_id
             LEFT JOIN erogamescape_games e ON e.erogamescape_game_id = l.erogamescape_game_id
             LEFT JOIN game_vndb_links d ON d.game_id = g.game_id
             LEFT JOIN vndb_vn v ON v.id = COALESCE(d.vndb_id, e.vndb_id)
             WHERE g.game_id = ?1",
            [game_id],
            |row| Ok(GameImageInfo {
                executable_path: Some(row.get(0)?),
                remote: ImageInfo {
                    fanza_genre: row.get(1)?,
                    fanza_subgenre: row.get(2)?,
                    fanza_id: row.get(3)?,
                    booth_id: row.get(4)?,
                    dlsite_id: row.get(5)?,
                    steam_id: row.get(6)?,
                    vndb_cover_url: row.get(7)?,
                },
            }),
        )
        .optional()
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "not_found".to_owned())
}

fn cache_directory(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app
        .path()
        .app_cache_dir()
        .map_err(|error| error.to_string())?
        .join("thumbnails"))
}

fn cache_path(directory: &std::path::Path, game_id: &str) -> Result<std::path::PathBuf, String> {
    let id = uuid::Uuid::parse_str(game_id).map_err(|error| error.to_string())?;
    Ok(directory.join(format!("{id}.json")))
}

fn read_cache(path: &std::path::Path) -> Result<Option<Cache>, String> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let mut cache =
                serde_json::from_slice::<Cache>(&bytes).map_err(|error| error.to_string())?;
            if migrate_executable_thumbnail(&mut cache)? {
                write_cache(path, &cache)?;
            }
            Ok(Some(cache))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => return Err(error.to_string()),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThumbnailImage {
    data: String,
    source: Option<ThumbnailSource>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThumbnailResult {
    image: Option<ThumbnailImage>,
    failed: bool,
    refresh_after_seconds: u64,
    #[serde(skip)]
    refreshed: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CachedThumbnail {
    #[serde(flatten)]
    result: ThumbnailResult,
    needs_refresh: bool,
}

fn result_from_cache(cache: &Cache, now: u64) -> ThumbnailResult {
    ThumbnailResult {
        image: cache.image.clone().map(|data| ThumbnailImage {
            data,
            source: cache.source,
        }),
        failed: cache.failed,
        refresh_after_seconds: cache.expires_at.saturating_sub(now).max(1),
        refreshed: cache.refreshed,
    }
}

fn cache_selection(
    old: Option<Cache>,
    image: Option<(String, ThumbnailSource)>,
    failed: bool,
    now: u64,
) -> Cache {
    let refreshed = image.is_some() || !failed;
    let lifetime = match &image {
        _ if !failed => CACHE_SECONDS,
        Some((_, source)) if *source != ThumbnailSource::Exe => RETRY_WITH_IMAGE_SECONDS,
        _ => RETRY_SECONDS,
    };
    let (image, source) = if let Some((image, source)) = image {
        (Some(image), Some(source))
    } else if failed {
        old.map(|cache| (cache.image, cache.source))
            .unwrap_or((None, None))
    } else {
        (None, None)
    };
    Cache {
        expires_at: now + lifetime,
        image,
        source,
        failed,
        refreshed,
    }
}

fn write_cache(path: &std::path::Path, cache: &Cache) -> Result<(), String> {
    let directory = path.parent().ok_or("Missing thumbnail cache directory")?;
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let temporary = directory.join(format!(".thumbnail-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let data = serde_json::to_vec(&cache).map_err(|error| error.to_string())?;
        std::fs::write(&temporary, data).map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &path).map_err(|error| error.to_string())
    })();
    if result.is_err() && temporary.exists() {
        if let Err(error) = std::fs::remove_file(&temporary) {
            eprintln!("Failed to remove temporary thumbnail cache: {error}");
        }
    }
    result
}

fn expire_cache(path: &std::path::Path) -> Result<(), String> {
    if let Some(mut cache) = read_cache(path)? {
        cache.expires_at = 0;
        write_cache(path, &cache)?;
    }
    Ok(())
}

pub(crate) fn with_invalidated_cache<T>(
    app: &tauri::AppHandle,
    game_id: Option<&str>,
    change: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    with_cache_changes(app, |cache| {
        if let Some(game_id) = game_id {
            cache.expire(game_id)?;
        } else {
            cache.expire_all()?;
        }
        change()
    })
}

pub(crate) struct CacheChanges<'a> {
    directory: std::path::PathBuf,
    revisions: MutexGuard<'a, CacheRevisions>,
}

impl CacheChanges<'_> {
    pub(crate) fn expire(&mut self, game_id: &str) -> Result<(), String> {
        let path = cache_path(&self.directory, game_id)?;
        self.revisions.advance_game(game_id)?;
        expire_cache(&path)
    }

    pub(crate) fn remove(&mut self, game_id: &str) -> Result<(), String> {
        let path = cache_path(&self.directory, game_id)?;
        self.revisions.advance_game(game_id)?;
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn expire_all(&mut self) -> Result<(), String> {
        self.revisions.all = self
            .revisions
            .all
            .checked_add(1)
            .ok_or("Thumbnail cache revision overflow")?;
        match std::fs::read_dir(&self.directory) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(|error| error.to_string())?;
                    let path = entry.path();
                    if path.extension().and_then(|value| value.to_str()) == Some("json")
                        && path
                            .file_stem()
                            .and_then(|value| value.to_str())
                            .is_some_and(|value| uuid::Uuid::parse_str(value).is_ok())
                    {
                        expire_cache(&path)?;
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        Ok(())
    }
}

pub(crate) fn with_cache_changes<T>(
    app: &tauri::AppHandle,
    change: impl FnOnce(&mut CacheChanges<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let state = app.state::<ThumbnailState>();
    let directory = cache_directory(app)?;
    let result = {
        let revisions = state
            .cache_revision
            .lock()
            .map_err(|error| error.to_string())?;
        change(&mut CacheChanges {
            directory,
            revisions,
        })
    };
    if let Err(error) = state.notify_hosts() {
        eprintln!("Failed to notify thumbnail host queues: {error}");
    }
    result
}

fn encode_executable_thumbnail(icon: Vec<u8>) -> Result<String, String> {
    let mut reader = ImageReader::new(Cursor::new(icon))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|error| error.to_string())?;
    let mut png = Cursor::new(Vec::new());
    image
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png.into_inner())
    ))
}

fn migrate_executable_thumbnail(cache: &mut Cache) -> Result<bool, String> {
    if cache.source != Some(ThumbnailSource::Exe) {
        return Ok(false);
    }
    let Some(encoded) = cache
        .image
        .as_deref()
        .and_then(|image| image.strip_prefix("data:image/x-icon;base64,"))
    else {
        return Ok(false);
    };
    let icon = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| error.to_string())?;
    cache.image = Some(encode_executable_thumbnail(icon)?);
    Ok(true)
}

fn executable_thumbnail(path: &str) -> Result<Option<String>, String> {
    if !std::path::Path::new(path)
        .try_exists()
        .map_err(|error| error.to_string())?
    {
        return Ok(None);
    }
    let icon = crate::windows::icons::executable_icon_at_size(path, 256)
        .map_err(|error| error.to_string())?;
    encode_executable_thumbnail(icon).map(Some)
}

async fn thumbnail(app: &tauri::AppHandle, game_id: &str) -> Result<ThumbnailResult, String> {
    let state = app.state::<ThumbnailState>();
    let path = cache_path(&cache_directory(app)?, game_id)?;
    let rank = state.priority(game_id)?;
    cached_or_refresh(&state, game_id, &path, |revision| {
        let state = &state;
        let rank = Arc::clone(&rank);
        async move {
            let task_app = app.clone();
            let id = game_id.to_owned();
            let game = tauri::async_runtime::spawn_blocking(move || image_info(&task_app, &id))
                .await
                .map_err(|error| error.to_string())??;
            let priority = app
                .state::<SettingsState>()
                .get()?
                .thumbnail_priority()
                .to_vec();
            choose_image(game_id, &priority, |source| {
                let game = game.clone();
                let rank = Arc::clone(&rank);
                async move {
                    if source == ThumbnailSource::Exe {
                        let app = app.clone();
                        let id = game_id.to_owned();
                        tauri::async_runtime::spawn_blocking(move || {
                            executable_or_archived_icon(&app, &id, game.executable_path.as_deref())
                        })
                        .await
                        .map_err(|error| error.to_string())?
                    } else {
                        match source_url(&game.remote, source)? {
                            Some(url) => {
                                fetch_image(state, source, &url, rank, game_id, revision).await
                            }
                            None => Ok(None),
                        }
                    }
                }
            })
            .await
        }
    })
    .await
}

async fn cached_or_refresh<F, Fut>(
    state: &ThumbnailState,
    game_id: &str,
    path: &std::path::Path,
    mut fetch: F,
) -> Result<ThumbnailResult, String>
where
    F: FnMut(CacheRevision) -> Fut,
    Fut: std::future::Future<Output = Result<(Option<(String, ThumbnailSource)>, bool), String>>,
{
    let lock = {
        let mut locks = state.locks.lock().map_err(|error| error.to_string())?;
        Arc::clone(locks.entry(game_id.to_owned()).or_default())
    };
    let _guard = lock.lock().await;
    loop {
        if state.stopping.load(Ordering::Acquire) {
            return Err("thumbnail_shutdown".into());
        }
        let (old, revision) = {
            let revision = state
                .cache_revision
                .lock()
                .map_err(|error| error.to_string())?;
            let old = read_cache(path)?;
            let now = now_seconds()?;
            if let Some(cache) = &old {
                if cache.is_current(now) {
                    return Ok(result_from_cache(cache, now));
                }
            }
            (old, revision.for_game(game_id))
        };
        let (image, failed) = match fetch(revision).await {
            Err(error) if error == "thumbnail_changed" => continue,
            result => result?,
        };
        if state.stopping.load(Ordering::Acquire) {
            return Err("thumbnail_shutdown".into());
        }
        let current = state
            .cache_revision
            .lock()
            .map_err(|error| error.to_string())?;
        if current.for_game(game_id) != revision {
            continue;
        }
        let now = now_seconds()?;
        let cache = cache_selection(old, image, failed, now);
        write_cache(path, &cache)?;
        return Ok(result_from_cache(&cache, now));
    }
}

pub(crate) fn refresh_in_background(app: tauri::AppHandle, game_id: String) {
    tauri::async_runtime::spawn(async move {
        loop {
            let delay = match thumbnail(&app, &game_id).await {
                Ok(result) if result.failed => result.refresh_after_seconds,
                Ok(_) => return,
                Err(error) if error == "thumbnail_shutdown" => return,
                Err(error) if error == "not_found" => return,
                Err(error) => {
                    eprintln!("Failed to refresh thumbnail for {game_id}: {error}");
                    RETRY_SECONDS
                }
            };
            tokio::time::sleep(Duration::from_secs(delay)).await;
        }
    });
}

fn registered_game_ids(app: &tauri::AppHandle) -> Result<Vec<String>, String> {
    let path = crate::games::storage::database_path(app).map_err(|error| error.to_string())?;
    if !path.try_exists().map_err(|error| error.to_string())? {
        return Ok(Vec::new());
    }
    let connection = crate::games::storage::open_existing_database_read_only(&path)
        .map_err(|error| error.to_string())?;
    let mut statement = connection
        .prepare("SELECT game_id FROM games ORDER BY registered_at DESC, rowid DESC")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

pub(crate) fn start(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let task_app = app.clone();
            let games =
                tauri::async_runtime::spawn_blocking(move || registered_game_ids(&task_app)).await;
            match games {
                Ok(Ok(games)) => {
                    for game_id in games {
                        if app
                            .state::<ThumbnailState>()
                            .stopping
                            .load(Ordering::Acquire)
                        {
                            return;
                        }
                        refresh_in_background(app.clone(), game_id);
                    }
                    return;
                }
                Ok(Err(error)) => eprintln!("Failed to list games for thumbnail refresh: {error}"),
                Err(error) => eprintln!("Failed to start thumbnail refresh: {error}"),
            }
            tokio::time::sleep(Duration::from_secs(RETRY_SECONDS)).await;
        }
    });
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThumbnailRefreshProgress {
    completed: usize,
    total: usize,
    failed: usize,
}

fn send_refresh_progress(
    channel: &tauri::ipc::Channel<ThumbnailRefreshProgress>,
    progress: &ThumbnailRefreshProgress,
) {
    if let Err(error) = channel.send(progress.clone()) {
        eprintln!("Failed to send thumbnail refresh progress: {error}");
    }
}

#[tauri::command]
pub(crate) async fn refresh_all_game_thumbnails(
    app: tauri::AppHandle,
    on_progress: tauri::ipc::Channel<ThumbnailRefreshProgress>,
) -> Result<ThumbnailRefreshProgress, String> {
    let state = app.state::<ThumbnailState>();
    state
        .bulk_refreshing
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "thumbnail_refresh_in_progress".to_owned())?;
    let _guard = BulkRefreshGuard(&state.bulk_refreshing);

    refresh_all_game_thumbnails_inner(app.clone(), on_progress).await
}

async fn refresh_all_game_thumbnails_inner(
    app: tauri::AppHandle,
    on_progress: tauri::ipc::Channel<ThumbnailRefreshProgress>,
) -> Result<ThumbnailRefreshProgress, String> {
    let task_app = app.clone();
    let game_ids = tauri::async_runtime::spawn_blocking(move || registered_game_ids(&task_app))
        .await
        .map_err(|error| error.to_string())??;

    with_invalidated_cache(&app, None, || Ok(()))?;
    if !game_ids.is_empty() {
        use tauri::Emitter;
        if let Err(error) = app.emit("thumbnail-invalidated", &game_ids) {
            eprintln!("Failed to notify thumbnail invalidation: {error}");
        }
    }
    let mut progress = ThumbnailRefreshProgress {
        completed: 0,
        total: game_ids.len(),
        failed: 0,
    };
    send_refresh_progress(&on_progress, &progress);
    let mut tasks = tokio::task::JoinSet::new();
    for game_id in game_ids {
        let task_app = app.clone();
        tasks.spawn(async move {
            let result = thumbnail(&task_app, &game_id).await;
            (game_id, result)
        });
    }

    while let Some(result) = tasks.join_next().await {
        match result {
            Ok((game_id, Ok(thumbnail))) => {
                if thumbnail.failed {
                    refresh_in_background(app.clone(), game_id.clone());
                }
                if !thumbnail.refreshed {
                    eprintln!("Failed to refresh thumbnail for {game_id}");
                    progress.failed += 1;
                }
            }
            Ok((game_id, Err(error))) => {
                eprintln!("Failed to refresh thumbnail for {game_id}: {error}");
                refresh_in_background(app.clone(), game_id);
                progress.failed += 1;
            }
            Err(error) => {
                eprintln!("Failed to join thumbnail refresh task: {error}");
                progress.failed += 1;
            }
        }
        progress.completed += 1;
        send_refresh_progress(&on_progress, &progress);
    }
    Ok(progress)
}

pub(crate) fn stop(app: &tauri::AppHandle) {
    let state = app.state::<ThumbnailState>();
    state.stopping.store(true, Ordering::Release);
    match state.hosts.lock() {
        Ok(hosts) => {
            for gate in hosts.values() {
                gate.notify.notify_waiters();
            }
        }
        Err(error) => eprintln!("Failed to stop thumbnail host queues: {error}"),
    }
}

#[tauri::command]
pub(crate) fn set_thumbnail_priority(
    app: tauri::AppHandle,
    game_id: String,
    priority: u8,
) -> Result<(), String> {
    uuid::Uuid::parse_str(&game_id).map_err(|error| error.to_string())?;
    if priority > 2 {
        return Err("Invalid thumbnail request priority".into());
    }
    app.state::<ThumbnailState>()
        .set_priority(&game_id, priority)
}

#[tauri::command]
pub(crate) async fn get_cached_game_thumbnail(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<Option<CachedThumbnail>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = cache_path(&cache_directory(&app)?, &game_id)?;
        let now = now_seconds()?;
        Ok(read_cache(&path)?.map(|cache| CachedThumbnail {
            result: result_from_cache(&cache, now),
            needs_refresh: !cache.is_current(now),
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Serialize)]
pub(crate) struct RemoteThumbnail {
    data: String,
    source: Option<ThumbnailSource>,
    wide: bool,
    /// Changes with the image and how it is shown, so that devices can keep it until then.
    pub(crate) version: String,
}

fn remote_thumbnail_version(data: &str, source: Option<ThumbnailSource>, wide: bool) -> String {
    let mut hasher = DefaultHasher::new();
    (data, source, wide).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

pub(crate) fn remote_cached_thumbnail(
    app: &tauri::AppHandle,
    game_id: &str,
) -> Result<Option<RemoteThumbnail>, String> {
    let path = cache_path(&cache_directory(app)?, game_id)?;
    let Some(cache) = read_cache(&path)? else {
        return Ok(None);
    };
    cache
        .image
        .map(|data| {
            let (data, wide) = remote_thumbnail_image(&data)?;
            Ok(RemoteThumbnail {
                version: remote_thumbnail_version(&data, cache.source, wide),
                data,
                source: cache.source,
                wide,
            })
        })
        .transpose()
}

fn remote_thumbnail_image(data: &str) -> Result<(String, bool), String> {
    let (_, encoded) = data
        .split_once(";base64,")
        .ok_or("Invalid cached thumbnail")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err("Cached thumbnail exceeds image size limit".to_owned());
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|error| error.to_string())?;
    let wide = image.width() >= image.height();
    let image = image.thumbnail(160, 240).to_rgb8();
    let mut output = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, 60)
        .encode_image(&image)
        .map_err(|error| error.to_string())?;
    if output.len() > 40_000 {
        return Err("Remote thumbnail exceeds size limit".to_owned());
    }
    Ok((
        format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(output)
        ),
        wide,
    ))
}

#[tauri::command]
pub(crate) async fn get_game_thumbnail(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<ThumbnailResult, String> {
    thumbnail(&app, &game_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_thumbnail_is_resized_and_bounded_for_ipc() {
        let image = image::RgbImage::from_fn(400, 600, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 80])
        });
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png).unwrap();
        let data = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png.into_inner())
        );
        let (result, wide) = remote_thumbnail_image(&data).unwrap();
        assert!(!wide);
        assert!(result.len() < 65_536);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(result.strip_prefix("data:image/jpeg;base64,").unwrap())
            .unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (160, 240));
        let image = image::RgbImage::new(1000, 1001);
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png).unwrap();
        let data = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png.into_inner())
        );
        assert!(!remote_thumbnail_image(&data).unwrap().1);
        let image = image::RgbImage::new(10, 10);
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png).unwrap();
        let data = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png.into_inner())
        );
        assert!(remote_thumbnail_image(&data).unwrap().1);
        assert!(remote_thumbnail_image("invalid").is_err());
    }

    #[test]
    fn remote_thumbnail_version_changes_with_what_is_shown() {
        let version = remote_thumbnail_version("a", Some(ThumbnailSource::Dlsite), false);
        assert_eq!(
            version,
            remote_thumbnail_version("a", Some(ThumbnailSource::Dlsite), false)
        );
        for other in [
            remote_thumbnail_version("b", Some(ThumbnailSource::Dlsite), false),
            remote_thumbnail_version("a", Some(ThumbnailSource::Exe), false),
            remote_thumbnail_version("a", None, false),
            remote_thumbnail_version("a", Some(ThumbnailSource::Dlsite), true),
        ] {
            assert_ne!(version, other);
        }
    }

    fn invalidate_cache(
        directory: &std::path::Path,
        revision: &Mutex<CacheRevisions>,
        game_id: Option<&str>,
    ) -> Result<(), String> {
        let mut changes = CacheChanges {
            directory: directory.to_owned(),
            revisions: revision.lock().map_err(|error| error.to_string())?,
        };
        match game_id {
            Some(id) => changes.expire(id),
            None => changes.expire_all(),
        }
    }

    fn info() -> ImageInfo {
        ImageInfo {
            fanza_genre: Some("digital".into()),
            fanza_subgenre: Some("pcgame".into()),
            fanza_id: Some("abcd_0001".into()),
            booth_id: Some("1234567".into()),
            dlsite_id: Some("RJ01234567".into()),
            steam_id: Some("1234560".into()),
            vndb_cover_url: Some("https://t.vndb.org/cv/01/1.jpg".into()),
        }
    }

    /// Products that exist, for the test that fetches their images.
    fn live_info() -> ImageInfo {
        ImageInfo {
            fanza_id: Some("vsat_0244".into()),
            booth_id: Some("6335131".into()),
            dlsite_id: Some("RJ01318457".into()),
            steam_id: Some("3101040".into()),
            vndb_cover_url: None,
            ..info()
        }
    }

    #[test]
    fn source_urls_follow_observed_patterns_and_reject_invalid_ids() {
        let mut game = info();
        assert_eq!(
            source_url(&game, ThumbnailSource::Fanza).unwrap().unwrap(),
            "https://pics.dmm.co.jp/digital/pcgame/abcd_0001/abcd_0001ps.jpg"
        );
        assert_eq!(
            source_url(&game, ThumbnailSource::Dlsite).unwrap().unwrap(),
            "https://img.dlsite.jp/modpub/images2/work/doujin/RJ01235000/RJ01234567_img_main.jpg"
        );
        game.fanza_genre = Some("mono".into());
        game.fanza_subgenre = Some("doujin".into());
        game.fanza_id = Some("d_d0001234".into());
        assert_eq!(
            source_url(&game, ThumbnailSource::Fanza).unwrap().unwrap(),
            "https://pics.dmm.co.jp/mono/doujin/d_d0001234/d_d0001234pl.jpg"
        );
        game.dlsite_id = Some("VJ012000".into());
        assert_eq!(
            source_url(&game, ThumbnailSource::Dlsite).unwrap().unwrap(),
            "https://img.dlsite.jp/modpub/images2/work/professional/VJ012000/VJ012000_img_main.jpg"
        );
        assert_eq!(
            source_url(&game, ThumbnailSource::Vndb).unwrap().unwrap(),
            "https://t.vndb.org/cv/01/1.jpg"
        );
        game.fanza_id = Some("../unexpected".into());
        assert!(source_url(&game, ThumbnailSource::Fanza).is_err());
    }

    #[tokio::test]
    async fn selection_tries_sources_in_order_after_missing_and_failure() {
        let priority = [
            ThumbnailSource::Fanza,
            ThumbnailSource::Booth,
            ThumbnailSource::Steam,
        ];
        let mut calls = Vec::new();
        let (image, failed) = choose_image("game", &priority, |source| {
            calls.push(source);
            std::future::ready(match source {
                ThumbnailSource::Fanza => Ok(None),
                ThumbnailSource::Booth => Err("offline".into()),
                ThumbnailSource::Steam => Ok(Some("steam image".into())),
                ThumbnailSource::Dlsite | ThumbnailSource::Vndb | ThumbnailSource::Exe => {
                    unreachable!()
                }
            })
        })
        .await
        .unwrap();
        assert_eq!(calls, priority);
        assert_eq!(image, Some(("steam image".into(), ThumbnailSource::Steam)));
        assert!(failed);
    }

    #[tokio::test]
    async fn executable_icon_obeys_priority_and_avoids_lower_sources() {
        let priority = [
            ThumbnailSource::Fanza,
            ThumbnailSource::Exe,
            ThumbnailSource::Steam,
        ];
        let mut calls = Vec::new();
        let (image, failed) = choose_image("game", &priority, |source| {
            calls.push(source);
            std::future::ready(match source {
                ThumbnailSource::Fanza => Err("offline".into()),
                ThumbnailSource::Exe => Ok(Some("icon".into())),
                _ => panic!("Lower-priority source must not be queried"),
            })
        })
        .await
        .unwrap();
        assert_eq!(calls, priority[..2]);
        assert_eq!(image, Some(("icon".into(), ThumbnailSource::Exe)));
        assert!(failed);
    }

    #[test]
    fn executable_thumbnail_extracts_an_icon_and_skips_missing_files() {
        let path = std::path::Path::new(&std::env::var_os("WINDIR").unwrap()).join("explorer.exe");
        let icon = executable_thumbnail(path.to_str().unwrap())
            .unwrap()
            .unwrap();
        let encoded = icon.strip_prefix("data:image/png;base64,").unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let missing =
            std::env::temp_dir().join(format!("primula-no-icon-{}.exe", uuid::Uuid::new_v4()));
        assert!(
            executable_thumbnail(missing.to_str().unwrap())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn cached_executable_icons_are_migrated_to_png() {
        let path = std::path::Path::new(&std::env::var_os("WINDIR").unwrap()).join("explorer.exe");
        let icon =
            crate::windows::icons::executable_icon_at_size(path.to_str().unwrap(), 256).unwrap();
        let cache_path = std::env::temp_dir().join(format!(
            "primula-thumbnail-cache-{}.json",
            uuid::Uuid::new_v4()
        ));
        write_cache(
            &cache_path,
            &Cache {
                expires_at: u64::MAX,
                image: Some(format!(
                    "data:image/x-icon;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(icon)
                )),
                source: Some(ThumbnailSource::Exe),
                failed: false,
                refreshed: true,
            },
        )
        .unwrap();

        let cache = read_cache(&cache_path).unwrap().unwrap();
        assert!(cache.image.unwrap().starts_with("data:image/png;base64,"));
        let _ = std::fs::remove_file(cache_path);
    }

    #[test]
    fn image_info_keeps_each_executable_even_without_a_link() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE games (game_id TEXT, executable_path TEXT);
             CREATE TABLE game_erogamescape_links (game_id TEXT, erogamescape_game_id INTEGER);
             CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER, fanza_genre TEXT,
                 fanza_subgenre TEXT, fanza_id TEXT, booth_id TEXT, dlsite_id TEXT, steam_id TEXT, vndb_id TEXT);
             CREATE TABLE game_vndb_links (game_id TEXT, vndb_id TEXT);
             CREATE TABLE vndb_vn (id TEXT, cover_url TEXT);
             INSERT INTO games VALUES ('unlinked', 'C:\\unlinked.exe'),
                 ('first', 'C:\\first.exe'), ('second', 'C:\\second.exe');
             INSERT INTO erogamescape_games (erogamescape_game_id, vndb_id) VALUES (10, 'v1');
             INSERT INTO vndb_vn VALUES ('v1', 'https://t.vndb.org/cv/01/1.jpg'),
                 ('v2', 'https://t.vndb.org/cv/02/2.jpg');
             INSERT INTO game_erogamescape_links VALUES ('first', 10), ('second', 10);",
        )
        .unwrap();
        let unlinked = query_image_info(&db, "unlinked").unwrap();
        assert_eq!(
            unlinked.executable_path.as_deref(),
            Some("C:\\unlinked.exe")
        );
        assert_eq!(unlinked.remote.vndb_cover_url, None);
        let first = query_image_info(&db, "first").unwrap();
        let second = query_image_info(&db, "second").unwrap();
        assert_eq!(
            first.remote.vndb_cover_url.as_deref(),
            Some("https://t.vndb.org/cv/01/1.jpg")
        );
        assert_eq!(first.remote, second.remote);
        assert_ne!(first.executable_path, second.executable_path);
        assert!(query_image_info(&db, "missing").is_err());

        // A game chosen on VNDB comes before the one ErogameScape names, and needs no link there.
        db.execute_batch("INSERT INTO game_vndb_links VALUES ('first', 'v2'), ('unlinked', 'v2');")
            .unwrap();
        for game in ["first", "unlinked"] {
            assert_eq!(
                query_image_info(&db, game)
                    .unwrap()
                    .remote
                    .vndb_cover_url
                    .as_deref(),
                Some("https://t.vndb.org/cv/02/2.jpg")
            );
        }
    }

    #[test]
    fn booth_requires_a_trusted_image_host() {
        assert_eq!(
            booth_image_url(
                br#"<meta property="og:image" content="https://booth.pximg.net/test.jpg">"#
            )
            .unwrap(),
            "https://booth.pximg.net/test.jpg"
        );
        assert!(
            booth_image_url(
                br#"<meta property="og:image" content="https://example.com/test.jpg">"#
            )
            .is_err()
        );
    }

    #[test]
    fn cache_expires_and_can_be_invalidated_without_losing_its_image() {
        let legacy: Cache = serde_json::from_value(serde_json::json!({
            "expires_at": 100 + CACHE_SECONDS,
            "image": "image",
            "source": "fanza"
        }))
        .unwrap();
        assert!(!legacy.refreshed);

        let cache = Cache {
            expires_at: 100 + CACHE_SECONDS,
            image: Some("image".into()),
            source: Some(ThumbnailSource::Fanza),
            failed: false,
            refreshed: true,
        };
        assert!(cache.is_current(99 + CACHE_SECONDS));
        assert!(!cache.is_current(100 + CACHE_SECONDS));
        let directory =
            std::env::temp_dir().join(format!("primula-thumbnail-{}", uuid::Uuid::new_v4()));
        let id = uuid::Uuid::new_v4().to_string();
        let path = cache_path(&directory, &id).unwrap();
        write_cache(&path, &cache).unwrap();
        expire_cache(&path).unwrap();
        let expired = read_cache(&path).unwrap().unwrap();
        assert_eq!(expired.expires_at, 0);
        assert_eq!(expired.image.as_deref(), Some("image"));
        assert!(cache_path(&directory, "../outside").is_err());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[tokio::test]
    async fn fresh_game_cache_needs_no_lookup_and_invalidation_retries_in_flight_fetch() {
        let directory =
            std::env::temp_dir().join(format!("primula-thumbnail-{}", uuid::Uuid::new_v4()));
        let id = uuid::Uuid::new_v4().to_string();
        let other_id = uuid::Uuid::new_v4().to_string();
        let path = cache_path(&directory, &id).unwrap();
        let other_path = cache_path(&directory, &other_id).unwrap();
        let state = ThumbnailState {
            client: build_client().unwrap(),
            locks: Mutex::new(HashMap::new()),
            cache_revision: Mutex::new(CacheRevisions::default()),
            hosts: Mutex::new(HashMap::new()),
            priorities: Mutex::new(HashMap::new()),
            bulk_refreshing: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        };
        let cache = cache_selection(
            None,
            Some(("icon".into(), ThumbnailSource::Exe)),
            false,
            now_seconds().unwrap(),
        );
        let json = serde_json::to_value(&cache).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 5);
        assert_eq!(json["source"], "exe");
        let response = serde_json::to_value(CachedThumbnail {
            result: result_from_cache(&cache, now_seconds().unwrap()),
            needs_refresh: false,
        })
        .unwrap();
        assert_eq!(response["image"]["source"], "exe");
        assert_eq!(response["needsRefresh"], false);
        assert!(response["refreshAfterSeconds"].is_number());
        write_cache(&path, &cache).unwrap();
        write_cache(&other_path, &cache).unwrap();
        let result = cached_or_refresh(&state, &id, &path, |_| async {
            panic!("Fresh cache must not query the database")
        })
        .await
        .unwrap();
        assert_eq!(result.image.unwrap().source, Some(ThumbnailSource::Exe));

        invalidate_cache(&directory, &state.cache_revision, Some(&id)).unwrap();
        assert_eq!(read_cache(&path).unwrap().unwrap().expires_at, 0);
        assert!(
            read_cache(&other_path)
                .unwrap()
                .unwrap()
                .is_current(now_seconds().unwrap())
        );
        let mut calls = 0;
        let result = cached_or_refresh(&state, &id, &path, |_| {
            calls += 1;
            let result = if calls == 1 {
                invalidate_cache(&directory, &state.cache_revision, None).unwrap();
                Ok((Some(("obsolete".into(), ThumbnailSource::Fanza)), false))
            } else {
                Ok((Some(("current".into(), ThumbnailSource::Steam)), false))
            };
            std::future::ready(result)
        })
        .await
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(result.image.unwrap().data, "current");
        assert_eq!(
            read_cache(&path).unwrap().unwrap().image.as_deref(),
            Some("current")
        );
        assert_eq!(read_cache(&other_path).unwrap().unwrap().expires_at, 0);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(other_path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[tokio::test]
    async fn unrelated_invalidation_does_not_repeat_fetch_and_deletion_cannot_restore_cache() {
        let directory =
            std::env::temp_dir().join(format!("primula-thumbnail-{}", uuid::Uuid::new_v4()));
        let id = uuid::Uuid::new_v4().to_string();
        let other_id = uuid::Uuid::new_v4().to_string();
        let path = cache_path(&directory, &id).unwrap();
        let state = ThumbnailState {
            client: build_client().unwrap(),
            locks: Mutex::new(HashMap::new()),
            cache_revision: Mutex::new(CacheRevisions::default()),
            hosts: Mutex::new(HashMap::new()),
            priorities: Mutex::new(HashMap::new()),
            bulk_refreshing: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        };
        let mut calls = 0;
        cached_or_refresh(&state, &id, &path, |_| {
            calls += 1;
            invalidate_cache(&directory, &state.cache_revision, Some(&other_id)).unwrap();
            std::future::ready(Ok((Some(("image".into(), ThumbnailSource::Fanza)), false)))
        })
        .await
        .unwrap();
        assert_eq!(calls, 1);
        expire_cache(&path).unwrap();

        calls = 0;
        let result = cached_or_refresh(&state, &id, &path, |_| {
            calls += 1;
            if calls == 1 {
                let mut changes = CacheChanges {
                    directory: directory.clone(),
                    revisions: state.cache_revision.lock().unwrap(),
                };
                changes.remove(&id).unwrap();
                std::future::ready(Ok((
                    Some(("obsolete".into(), ThumbnailSource::Fanza)),
                    false,
                )))
            } else {
                std::future::ready(Err("not_found".into()))
            }
        })
        .await;
        assert!(matches!(result, Err(error) if error == "not_found"));
        assert_eq!(calls, 2);
        assert!(!path.exists());
        std::fs::remove_dir(directory).unwrap();
    }

    #[tokio::test]
    async fn invalidated_waiter_stops_before_requesting_a_host() {
        let state = Arc::new(ThumbnailState {
            client: build_client().unwrap(),
            locks: Mutex::new(HashMap::new()),
            cache_revision: Mutex::new(CacheRevisions::default()),
            hosts: Mutex::new(HashMap::new()),
            priorities: Mutex::new(HashMap::new()),
            bulk_refreshing: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        });
        let id = uuid::Uuid::new_v4().to_string();
        let gate = Arc::new(HostGate::default());
        state
            .hosts
            .lock()
            .unwrap()
            .insert("test".into(), Arc::clone(&gate));
        let mut permit = gate
            .acquire(Arc::new(AtomicU8::new(0)), &state.stopping, || Ok(()))
            .await
            .unwrap();
        permit.started = true;
        let revision = state.cache_revision.lock().unwrap().for_game(&id);
        let worker_state = Arc::clone(&state);
        let worker_gate = Arc::clone(&gate);
        let worker_id = id.clone();
        let task = tokio::spawn(async move {
            worker_gate
                .acquire(Arc::new(AtomicU8::new(0)), &worker_state.stopping, || {
                    worker_state.check_revision(&worker_id, revision)
                })
                .await
        });
        tokio::task::yield_now().await;
        state
            .cache_revision
            .lock()
            .unwrap()
            .advance_game(&id)
            .unwrap();
        state.notify_hosts().unwrap();
        let result = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(result, Err(error) if error == "thumbnail_changed"));
        assert!(gate.queue.lock().unwrap().waiting.is_empty());
        drop(permit);
    }

    #[tokio::test]
    async fn concurrent_background_and_list_requests_share_the_game_cache() {
        let directory =
            std::env::temp_dir().join(format!("primula-thumbnail-{}", uuid::Uuid::new_v4()));
        let id = uuid::Uuid::new_v4().to_string();
        let path = cache_path(&directory, &id).unwrap();
        let state = Arc::new(ThumbnailState {
            client: build_client().unwrap(),
            locks: Mutex::new(HashMap::new()),
            cache_revision: Mutex::new(CacheRevisions::default()),
            hosts: Mutex::new(HashMap::new()),
            priorities: Mutex::new(HashMap::new()),
            bulk_refreshing: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        });
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let worker_state = Arc::clone(&state);
        let worker_id = id.clone();
        let worker_path = path.clone();
        let worker = tokio::spawn(async move {
            let mut channels = Some((started_tx, release_rx));
            cached_or_refresh(&worker_state, &worker_id, &worker_path, |_| {
                let (started, release) = channels.take().unwrap();
                async move {
                    started.send(()).unwrap();
                    release.await.unwrap();
                    Ok((Some(("image".into(), ThumbnailSource::Fanza)), false))
                }
            })
            .await
            .unwrap()
        });
        started_rx.await.unwrap();
        let reader_state = Arc::clone(&state);
        let reader_id = id.clone();
        let reader_path = path.clone();
        let reader = tokio::spawn(async move {
            cached_or_refresh(&reader_state, &reader_id, &reader_path, |_| async {
                panic!("Concurrent request must reuse the first result")
            })
            .await
            .unwrap()
        });
        tokio::task::yield_now().await;
        release_tx.send(()).unwrap();
        assert_eq!(worker.await.unwrap().image.unwrap().data, "image");
        assert_eq!(reader.await.unwrap().image.unwrap().data, "image");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn failed_selection_preserves_image_and_expires_after_ten_minutes() {
        let old = Cache {
            expires_at: 1,
            image: Some("old image".into()),
            source: Some(ThumbnailSource::Fanza),
            failed: false,
            refreshed: true,
        };
        let cache = cache_selection(Some(old), None, true, 100);
        assert_eq!(cache.image.as_deref(), Some("old image"));
        assert_eq!(cache.source, Some(ThumbnailSource::Fanza));
        assert!(cache.failed);
        assert!(!cache.refreshed);
        assert_eq!(
            result_from_cache(&cache, 100).refresh_after_seconds,
            RETRY_SECONDS
        );
        assert!(cache.is_current(100 + RETRY_SECONDS - 1));
        assert!(!cache.is_current(100 + RETRY_SECONDS));
        let missing = cache_selection(Some(cache), None, false, 200);
        assert!(missing.image.is_none());
        let success = cache_selection(
            None,
            Some(("new".into(), ThumbnailSource::Steam)),
            false,
            300,
        );
        assert_eq!(success.source, Some(ThumbnailSource::Steam));
        assert!(success.is_current(300 + 180 * 24 * 60 * 60 - 1));
        assert!(!success.is_current(300 + 180 * 24 * 60 * 60));
        assert!(success.refreshed);
        let response = serde_json::to_value(result_from_cache(&success, 300)).unwrap();
        assert_eq!(
            response["image"],
            serde_json::json!({ "data": "new", "source": "steam" })
        );
        assert!(response.get("refreshed").is_none());
        let fallback = cache_selection(
            None,
            Some(("fallback".into(), ThumbnailSource::Steam)),
            true,
            400,
        );
        assert!(fallback.failed);
        assert!(fallback.refreshed);
        assert!(fallback.is_current(400 + RETRY_WITH_IMAGE_SECONDS - 1));
        assert!(!fallback.is_current(400 + RETRY_WITH_IMAGE_SECONDS));
        let icon = cache_selection(None, Some(("icon".into(), ThumbnailSource::Exe)), true, 500);
        assert!(!icon.is_current(500 + RETRY_SECONDS));
    }

    #[test]
    fn image_without_source_is_revalidated_and_failure_respects_retry_interval() {
        let old = Cache {
            expires_at: 100 + CACHE_SECONDS,
            image: Some("old image".into()),
            source: None,
            failed: false,
            refreshed: true,
        };
        assert!(!old.is_current(100));
        let failed = cache_selection(Some(old), None, true, 100);
        assert_eq!(failed.image.as_deref(), Some("old image"));
        assert_eq!(failed.source, None);
        assert!(failed.is_current(100 + RETRY_SECONDS - 1));
        assert!(!failed.is_current(100 + RETRY_SECONDS));
    }

    #[tokio::test]
    async fn redirects_check_and_gate_each_destination() {
        let mut hosts = Vec::new();
        let image = follow_redirects("https://booth.pm/test", |_, host| {
            hosts.push(host.to_owned());
            std::future::ready(if host == "booth.pm" {
                Ok((
                    reqwest::StatusCode::FOUND,
                    Some("https://booth.pximg.net/test".into()),
                    Vec::new(),
                ))
            } else {
                Ok((reqwest::StatusCode::OK, None, vec![1, 2]))
            })
        })
        .await
        .unwrap();
        assert_eq!(image, Some(vec![1, 2]));
        assert_eq!(hosts, ["booth.pm", "booth.pximg.net"]);
        let mut calls = 0;
        assert!(
            follow_redirects("https://booth.pm/test", |_, _| {
                calls += 1;
                std::future::ready(Ok((
                    reqwest::StatusCode::FOUND,
                    Some("https://example.com/test".into()),
                    Vec::new(),
                )))
            })
            .await
            .is_err()
        );
        assert_eq!(calls, 1);
    }

    #[tokio::test]
    async fn host_queue_prioritizes_visible_games_and_keeps_hosts_independent() {
        let gate = Arc::new(HostGate::default());
        let other = Arc::new(HostGate::default());
        let stopping = Arc::new(AtomicBool::new(false));
        let mut first = gate
            .acquire(Arc::new(AtomicU8::new(0)), &stopping, || Ok(()))
            .await
            .unwrap();
        first.started = true;
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let low = Arc::new(AtomicU8::new(0));
        for (name, priority) in [
            ("background", Arc::clone(&low)),
            ("visible", Arc::new(AtomicU8::new(2))),
        ] {
            let gate = Arc::clone(&gate);
            let stopping = Arc::clone(&stopping);
            let sender = sender.clone();
            tokio::spawn(async move {
                let mut permit = gate.acquire(priority, &stopping, || Ok(())).await.unwrap();
                permit.started = true;
                sender.send((name, Instant::now())).unwrap();
            });
            tokio::task::yield_now().await;
        }
        let other_permit = other
            .acquire(Arc::new(AtomicU8::new(0)), &stopping, || Ok(()))
            .await
            .unwrap();
        drop(other_permit);
        assert!(receiver.try_recv().is_err());
        let finished = Instant::now();
        drop(first);
        let (name, started) = tokio::time::timeout(Duration::from_secs(3), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(name, "visible");
        assert!(started.duration_since(finished) >= Duration::from_secs(1));
        let (name, next) = tokio::time::timeout(Duration::from_secs(3), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(name, "background");
        assert!(next.duration_since(started) >= Duration::from_secs(1));
    }

    #[tokio::test]
    async fn waiting_request_can_be_promoted_or_cancelled_on_shutdown() {
        let gate = Arc::new(HostGate::default());
        let stopping = Arc::new(AtomicBool::new(false));
        let mut first = gate
            .acquire(Arc::new(AtomicU8::new(0)), &stopping, || Ok(()))
            .await
            .unwrap();
        first.started = true;
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let promoted = Arc::new(AtomicU8::new(0));
        let mut handles = Vec::new();
        for (name, priority) in [
            ("promoted", Arc::clone(&promoted)),
            ("offscreen", Arc::new(AtomicU8::new(1))),
        ] {
            let gate = Arc::clone(&gate);
            let stopping = Arc::clone(&stopping);
            let sender = sender.clone();
            handles.push(tokio::spawn(async move {
                match gate.acquire(priority, &stopping, || Ok(())).await {
                    Ok(mut permit) => {
                        permit.started = true;
                        sender.send(name).unwrap();
                    }
                    Err(error) => {
                        assert_eq!(error, "thumbnail_shutdown");
                    }
                }
            }));
            tokio::task::yield_now().await;
        }
        promoted.store(2, Ordering::Release);
        gate.notify.notify_waiters();
        drop(first);
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(3), receiver.recv())
                .await
                .unwrap(),
            Some("promoted")
        );
        stopping.store(true, Ordering::Release);
        gate.notify.notify_waiters();
        for handle in handles {
            tokio::time::timeout(Duration::from_secs(1), handle)
                .await
                .unwrap()
                .unwrap();
        }
        assert!(receiver.try_recv().is_err());
        assert!(gate.queue.lock().unwrap().waiting.is_empty());
    }

    #[tokio::test]
    #[ignore = "requires network access to thumbnail sources"]
    async fn live_sources_return_decodable_images() {
        let state = ThumbnailState {
            client: build_client().unwrap(),
            locks: Mutex::new(HashMap::new()),
            cache_revision: Mutex::new(CacheRevisions::default()),
            hosts: Mutex::new(HashMap::new()),
            priorities: Mutex::new(HashMap::new()),
            bulk_refreshing: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        };
        let game = live_info();
        for source in [
            ThumbnailSource::Fanza,
            ThumbnailSource::Booth,
            ThumbnailSource::Dlsite,
            ThumbnailSource::Steam,
        ] {
            let url = source_url(&game, source).unwrap().unwrap();
            // Fetching takes this lock too, so it must be released first.
            let revision = state.cache_revision.lock().unwrap().for_game("game");
            assert!(
                fetch_image(
                    &state,
                    source,
                    &url,
                    Arc::new(AtomicU8::new(0)),
                    "game",
                    revision
                )
                .await
                .unwrap()
                .is_some(),
                "{source:?}"
            );
        }
    }
}
