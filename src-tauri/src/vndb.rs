pub(crate) mod catalog;

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::bulk_update::Counts;

const API_URL: &str = "https://api.vndb.org/kana/vn";
const RELEASE_API_URL: &str = "https://api.vndb.org/kana/release";
const FIELDS: &str = "title,alttitle,aliases,titles{lang,title,latin},released,length_minutes,platforms,image.url,developers{id,name,original}";
const BATCH_SIZE: usize = 100;
const MAX_GROUP_REQUESTS: usize = 20;
const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;
const REQUEST_INTERVAL: Duration = Duration::from_secs(2);
const MAX_RETRY_WAIT: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Gate {
    last_request: Option<Instant>,
    cooldown: Option<(Instant, Duration)>,
}

pub(crate) struct VndbState {
    client: Client,
    gate: Mutex<Gate>,
    waiting: AtomicBool,
}

pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(VndbState {
        client: Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(30))
            .user_agent(concat!(
                "Primula/",
                env!("CARGO_PKG_VERSION"),
                " (https://github.com/ksikou23/primula)"
            ))
            .build()?,
        gate: Mutex::new(Gate::default()),
        waiting: AtomicBool::new(false),
    });
    app.manage(catalog::CatalogState::default());
    Ok(())
}

#[derive(Debug, Deserialize)]
struct Vn {
    id: String,
    title: String,
    alttitle: Option<String>,
    aliases: Vec<String>,
    titles: Vec<VnTitle>,
    released: Option<String>,
    /// The average of the play times voted. `None` without votes.
    length_minutes: Option<u32>,
    /// Empty while VNDB lists no full release, as for games with only a demo.
    platforms: Vec<String>,
    image: Option<VnImage>,
    developers: Vec<Producer>,
}

#[derive(Debug, Deserialize)]
struct VnTitle {
    lang: String,
    title: String,
    latin: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VnImage {
    url: String,
}

#[derive(Debug, Deserialize)]
struct Producer {
    id: String,
    name: String,
    original: Option<String>,
}

/// One edition of a game, or of several sold together.
#[derive(Debug, Deserialize)]
struct Release {
    vns: Vec<ReleaseVn>,
    extlinks: Vec<ReleaseLink>,
}

#[derive(Debug, Deserialize)]
struct ReleaseVn {
    id: String,
}

#[derive(Debug, Deserialize)]
struct ReleaseLink {
    name: String,
    id: String,
}

#[derive(Debug, Deserialize)]
struct ReleasePage {
    more: bool,
    results: Vec<Release>,
}

impl Vn {
    fn english_title(&self) -> Option<&str> {
        self.titles
            .iter()
            .find(|title| title.lang == "en")
            .map(|title| title.title.as_str())
    }

    /// The release date, which may be only a year or a month. `None` while it is to be announced.
    fn release_date(&self) -> Option<&str> {
        self.released
            .as_deref()
            .filter(|date| date.starts_with(|c: char| c.is_ascii_digit()))
    }
}

#[derive(Debug)]
enum FetchError {
    InvalidId,
    Other(String),
}

fn retry_delay(value: Option<&reqwest::header::HeaderValue>) -> Result<Duration, String> {
    let Some(value) = value else {
        return Ok(MAX_RETRY_WAIT);
    };
    let value = value.to_str().map_err(|error| error.to_string())?;
    if let Ok(seconds) = value.parse::<u64>() {
        return Ok(Duration::from_secs(seconds));
    }
    let date = chrono::DateTime::parse_from_rfc2822(value).map_err(|error| error.to_string())?;
    let remaining = date.signed_duration_since(chrono::Utc::now());
    if remaining <= chrono::Duration::zero() {
        return Ok(Duration::ZERO);
    }
    remaining.to_std().map_err(|error| error.to_string())
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix('v').is_some_and(|number| {
        !number.is_empty()
            && !number.starts_with('0')
            && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn parse_response(body: &[u8]) -> Result<(bool, Vec<Vn>), String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    let object = value.as_object().ok_or("Invalid VNDB response")?;
    let more = object
        .get("more")
        .and_then(serde_json::Value::as_bool)
        .ok_or("Missing VNDB pagination status")?;
    let results = object
        .get("results")
        .and_then(serde_json::Value::as_array)
        .ok_or("Missing VNDB results")?;
    let mut seen = HashSet::new();
    let mut games = Vec::with_capacity(results.len());
    for result in results {
        let fields = result.as_object().ok_or("Invalid VNDB result")?;
        if ![
            "id",
            "title",
            "alttitle",
            "aliases",
            "titles",
            "released",
            "length_minutes",
            "platforms",
            "image",
            "developers",
        ]
        .iter()
        .all(|key| fields.contains_key(*key))
        {
            return Err("Missing VNDB result field".into());
        }
        let game: Vn = serde_json::from_value(result.clone()).map_err(|e| e.to_string())?;
        if !seen.insert(game.id.clone()) {
            return Err("Duplicate VNDB ID".into());
        }
        games.push(game);
    }
    Ok((more, games))
}

fn check_requested(games: &[Vn], ids: &[String]) -> Result<(), String> {
    if games.iter().any(|game| !ids.contains(&game.id)) {
        return Err("Unexpected VNDB ID".into());
    }
    Ok(())
}

fn fetch_pages(
    ids: &[String],
    mut fetch_page: impl FnMut(usize) -> Result<(bool, Vec<Vn>), FetchError>,
) -> Result<Vec<Vn>, FetchError> {
    let mut games = Vec::new();
    let mut seen = HashSet::new();
    for page in 1..=ids.len() {
        let (more, results) = fetch_page(page)?;
        if more && results.is_empty() {
            return Err(FetchError::Other(
                "Empty VNDB page with more results".into(),
            ));
        }
        for game in results {
            if !seen.insert(game.id.clone()) {
                return Err(FetchError::Other("Duplicate VNDB ID across pages".into()));
            }
            games.push(game);
        }
        if !more {
            return Ok(games);
        }
        if games.len() >= ids.len() {
            break;
        }
    }
    Err(FetchError::Other("Incomplete VNDB response".into()))
}

impl VndbState {
    pub(crate) fn is_waiting(&self) -> bool {
        self.waiting.load(Ordering::Acquire)
    }

    fn wait_for_request(&self, gate: &mut Gate) -> Result<(), FetchError> {
        if let Some((received, delay)) = gate.cooldown {
            let remaining = delay.saturating_sub(received.elapsed());
            if remaining > MAX_RETRY_WAIT {
                return Err(FetchError::Other(format!(
                    "VNDB retry delay is {} seconds",
                    remaining.as_secs()
                )));
            }
            if !remaining.is_zero() {
                struct Waiting<'a>(&'a AtomicBool);
                impl Drop for Waiting<'_> {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::Release);
                    }
                }
                self.waiting.store(true, Ordering::Release);
                let _waiting = Waiting(&self.waiting);
                std::thread::sleep(remaining);
            }
            gate.cooldown = None;
        }
        if let Some(last) = gate.last_request {
            std::thread::sleep(REQUEST_INTERVAL.saturating_sub(last.elapsed()));
        }
        Ok(())
    }

    fn fetch(&self, gate: &mut Gate, ids: &[String]) -> Result<Vec<Vn>, FetchError> {
        fetch_pages(ids, |page| self.fetch_page(gate, ids, page, API_URL))
    }

    fn fetch_page(
        &self,
        gate: &mut Gate,
        ids: &[String],
        page: usize,
        api_url: &str,
    ) -> Result<(bool, Vec<Vn>), FetchError> {
        let predicates: Vec<_> = ids
            .iter()
            .map(|id| serde_json::json!(["id", "=", id]))
            .collect();
        let filter = if predicates.len() == 1 {
            predicates[0].clone()
        } else {
            let mut values = vec![serde_json::json!("or")];
            values.extend(predicates);
            serde_json::Value::Array(values)
        };
        let body = serde_json::json!({
            "filters": filter,
            "fields": FIELDS,
            "results": 100,
            "page": page,
        });
        let (more, games) = self.post(gate, &body, api_url, parse_response)?;
        check_requested(&games, ids).map_err(FetchError::Other)?;
        Ok((more, games))
    }

    /// Fetches the releases VNDB links to the games on ErogameScape.
    fn fetch_releases(
        &self,
        gate: &mut Gate,
        erogamescape_ids: &[i64],
        api_url: &str,
    ) -> Result<Vec<Release>, FetchError> {
        let mut filters = vec![serde_json::json!("or")];
        filters.extend(
            erogamescape_ids
                .iter()
                .map(|id| serde_json::json!(["extlink", "=", ["egs", id.to_string()]])),
        );
        let mut releases = Vec::new();
        for page in 1.. {
            let body = serde_json::json!({
                "filters": filters,
                "fields": "vns.id,extlinks{name,id}",
                "results": 100,
                "page": page,
            });
            let response = self.post(gate, &body, api_url, |bytes| {
                serde_json::from_slice::<ReleasePage>(bytes).map_err(|error| error.to_string())
            })?;
            if response.more && response.results.is_empty() {
                return Err(FetchError::Other(
                    "Empty VNDB page with more results".into(),
                ));
            }
            releases.extend(response.results);
            if !response.more {
                break;
            }
        }
        Ok(releases)
    }

    fn post<T>(
        &self,
        gate: &mut Gate,
        body: &serde_json::Value,
        api_url: &str,
        parse: impl Fn(&[u8]) -> Result<T, String>,
    ) -> Result<T, FetchError> {
        for attempt in 0..3 {
            self.wait_for_request(gate)?;
            let response = self
                .client
                .post(api_url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.to_string())
                .send();
            gate.last_request = Some(Instant::now());
            let mut response = match response {
                Ok(response) => response,
                Err(error) if attempt < 2 => {
                    eprintln!("VNDB request failed, retrying: {error}");
                    continue;
                }
                Err(error) => return Err(FetchError::Other(error.to_string())),
            };
            let status = response.status();
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                gate.cooldown = Some((Instant::now(), MAX_RETRY_WAIT));
                let delay = retry_delay(response.headers().get(reqwest::header::RETRY_AFTER))
                    .map_err(FetchError::Other)?;
                gate.cooldown = Some((Instant::now(), delay));
                if attempt < 2 {
                    continue;
                }
                return Err(FetchError::Other(format!("VNDB request failed: {status}")));
            }
            if status.is_server_error() && attempt < 2 {
                eprintln!("VNDB server error, retrying: {status}");
                continue;
            }
            let mut bytes = Vec::new();
            response
                .by_ref()
                .take(MAX_RESPONSE_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| FetchError::Other(e.to_string()))?;
            if bytes.len() as u64 > MAX_RESPONSE_BYTES {
                return Err(FetchError::Other("VNDB response exceeds size limit".into()));
            }
            if status == reqwest::StatusCode::BAD_REQUEST
                && std::str::from_utf8(&bytes)
                    .is_ok_and(|text| text.trim() == "Invalid 'id' filter: Invalid value.")
            {
                return Err(FetchError::InvalidId);
            }
            if !status.is_success() {
                return Err(FetchError::Other(format!("VNDB request failed: {status}")));
            }
            return parse(&bytes).map_err(FetchError::Other);
        }
        Err(FetchError::Other("VNDB retries exhausted".into()))
    }
}

fn save_games(connection: &mut Connection, games: &[Vn]) -> Result<(), String> {
    let transaction = connection.transaction().map_err(|e| e.to_string())?;
    for game in games {
        // A game has one brand in this app, so only the first developer is kept.
        if let Some(developer) = game.developers.first() {
            transaction
                .execute(
                    "INSERT INTO vndb_producers (id, name, original) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, original = excluded.original",
                    params![developer.id, developer.name, developer.original],
                )
                .map_err(|e| e.to_string())?;
        }
        let aliases = serde_json::to_string(&game.aliases).map_err(|e| e.to_string())?;
        transaction
            .execute(
                "INSERT INTO vndb_vn (id, title, alttitle, aliases, english_title, release_date,
                 cover_url, developer_id, length_minutes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET title = excluded.title,
             alttitle = excluded.alttitle, aliases = excluded.aliases,
             english_title = excluded.english_title, release_date = excluded.release_date,
             cover_url = excluded.cover_url, developer_id = excluded.developer_id,
             length_minutes = excluded.length_minutes",
                params![
                    game.id,
                    game.title,
                    game.alttitle,
                    aliases,
                    game.english_title(),
                    game.release_date(),
                    game.image.as_ref().map(|image| &image.url),
                    game.developers.first().map(|developer| &developer.id),
                    game.length_minutes.filter(|minutes| *minutes > 0),
                ],
            )
            .map_err(|e| e.to_string())?;
    }
    transaction.commit().map_err(|e| e.to_string())
}

fn synchronize(
    connection: &mut Connection,
    mut ids: Vec<String>,
    mut fetch: impl FnMut(&[String]) -> Result<Vec<Vn>, FetchError>,
    mut progress: impl FnMut(Counts, usize) -> Result<(), String>,
) -> Result<Counts, String> {
    ids.sort();
    ids.dedup();
    let total = ids.len();
    let mut counts = Counts::default();
    ids.retain(|id| {
        if valid_id(id) {
            true
        } else {
            eprintln!("Invalid VNDB ID: {id}");
            counts.invalid += 1;
            false
        }
    });
    progress(counts, total)?;
    for chunk in ids.chunks(BATCH_SIZE) {
        let mut pending = VecDeque::from([chunk.to_vec()]);
        let mut group_requests = 0;
        while let Some(group) = pending.pop_front() {
            if group.len() > 1 && group_requests >= MAX_GROUP_REQUESTS {
                for id in group.into_iter().rev() {
                    pending.push_front(vec![id]);
                }
                continue;
            }
            if group_requests < MAX_GROUP_REQUESTS {
                group_requests += 1;
            }
            match fetch(&group) {
                Ok(games) => {
                    if let Err(error) = save_games(connection, &games) {
                        counts.failed += group.len();
                        counts.unprocessed = total - counts.completed();
                        progress(counts, total)?;
                        return Err(error);
                    }
                    counts.found += games.len();
                    counts.missing += group.len() - games.len();
                }
                Err(FetchError::InvalidId) if group.len() > 1 => {
                    let middle = group.len() / 2;
                    pending.push_front(group[middle..].to_vec());
                    pending.push_front(group[..middle].to_vec());
                }
                Err(FetchError::InvalidId) => {
                    eprintln!("VNDB rejected ID: {}", group[0]);
                    counts.invalid += 1;
                }
                Err(FetchError::Other(error)) => {
                    eprintln!("Failed to retrieve VNDB information: {error}");
                    counts.failed += group.len();
                    counts.unprocessed = total - counts.completed();
                    progress(counts, total)?;
                    return Ok(counts);
                }
            }
            progress(counts, total)?;
        }
    }
    Ok(counts)
}

pub(crate) fn update(
    app: &tauri::AppHandle,
    ids: Vec<String>,
    progress: impl FnMut(Counts, usize) -> Result<(), String>,
) -> Result<Counts, String> {
    let state = app.state::<VndbState>();
    let mut gate = state.gate.lock().map_err(|e| e.to_string())?;
    let path = crate::games::storage::database_path(app).map_err(|e| e.to_string())?;
    let (mut connection, _) =
        crate::games::storage::open_existing_database(&path).map_err(|e| e.to_string())?;
    let covers = game_covers(&connection)?;
    let result = synchronize(
        &mut connection,
        ids,
        |ids| state.fetch(&mut gate, ids),
        progress,
    );
    let changed: Vec<String> = game_covers(&connection)?
        .into_iter()
        .filter(|(game_id, cover)| covers.get(game_id) != Some(cover))
        .map(|(game_id, _)| game_id)
        .collect();
    crate::erogamescape::expire_thumbnails(app, changed)?;
    result
}

/// Gives games on ErogameScape the VNDB ID that VNDB's own links to ErogameScape tell, where
/// ErogameScape has none or one VNDB no longer knows. With an ID, only that game is looked up.
/// Returns how many were found.
pub(crate) fn find_missing_ids(
    app: &tauri::AppHandle,
    connection: &Connection,
    erogamescape_id: Option<i64>,
) -> Result<usize, String> {
    let wanted = games_without_vndb(connection, erogamescape_id)?;
    let mut releases = Vec::new();
    for ids in wanted.chunks(BATCH_SIZE) {
        let state = app.state::<VndbState>();
        let mut gate = state.gate.lock().map_err(|e| e.to_string())?;
        releases.extend(
            state
                .fetch_releases(&mut gate, ids, RELEASE_API_URL)
                .map_err(|error| format!("{error:?}"))?,
        );
    }
    let matches = match_releases(&releases, &wanted);
    if matches.is_empty() {
        return Ok(0);
    }
    let ids = matches.iter().map(|(_, id)| id.clone()).collect();
    let counts = update(app, ids, |_, _| Ok(()))?;
    let (found, game_ids) = save_matches(connection, &matches)?;
    crate::erogamescape::expire_thumbnails(app, game_ids)?;
    if counts.failed > 0 || counts.unprocessed > 0 {
        return Err(format!("Some games were not retrieved: {counts:?}"));
    }
    Ok(found)
}

fn games_without_vndb(
    connection: &Connection,
    erogamescape_id: Option<i64>,
) -> Result<Vec<i64>, String> {
    connection
        .prepare(
            "SELECT e.erogamescape_game_id FROM erogamescape_games e
             LEFT JOIN vndb_vn v ON v.id = e.vndb_id
             WHERE v.id IS NULL AND (?1 IS NULL OR e.erogamescape_game_id = ?1)",
        )
        .and_then(|mut statement| {
            statement
                .query_map([erogamescape_id], |row| row.get(0))?
                .collect()
        })
        .map_err(|e| e.to_string())
}

/// The VNDB ID of each wanted game on ErogameScape. Games sold together with others are left out,
/// as nothing tells which of them is meant.
fn match_releases(releases: &[Release], wanted: &[i64]) -> Vec<(i64, String)> {
    wanted
        .iter()
        .filter_map(|&wanted| {
            let id = wanted.to_string();
            let games: HashSet<&str> = releases
                .iter()
                .filter(|release| {
                    release
                        .extlinks
                        .iter()
                        .any(|link| link.name == "egs" && link.id == id)
                })
                .flat_map(|release| release.vns.iter().map(|game| game.id.as_str()))
                .collect();
            match Vec::from_iter(games)[..] {
                [game] => Some((wanted, game.to_owned())),
                _ => None,
            }
        })
        .collect()
}

/// Saves the IDs whose games were retrieved. Returns how many, and the registered games they are
/// of.
fn save_matches(
    connection: &Connection,
    matches: &[(i64, String)],
) -> Result<(usize, Vec<String>), String> {
    let mut found = 0;
    let mut game_ids = Vec::new();
    for (erogamescape_id, id) in matches {
        let saved = connection
            .execute(
                "UPDATE erogamescape_games SET vndb_id = ?2
                 WHERE erogamescape_game_id = ?1 AND EXISTS (SELECT 1 FROM vndb_vn WHERE id = ?2)",
                params![erogamescape_id, id],
            )
            .map_err(|e| e.to_string())?;
        if saved == 0 {
            continue;
        }
        found += 1;
        let linked: Vec<String> = connection
            .prepare("SELECT game_id FROM game_erogamescape_links WHERE erogamescape_game_id = ?1")
            .and_then(|mut statement| {
                statement
                    .query_map([erogamescape_id], |row| row.get(0))?
                    .collect()
            })
            .map_err(|e| e.to_string())?;
        game_ids.extend(linked);
    }
    Ok((found, game_ids))
}

/// The cover on VNDB of each game.
fn game_covers(connection: &Connection) -> Result<HashMap<String, Option<String>>, String> {
    connection
        .prepare(
            "SELECT g.game_id, v.cover_url FROM games g
             LEFT JOIN game_erogamescape_links l ON l.game_id = g.game_id
             LEFT JOIN erogamescape_games e ON e.erogamescape_game_id = l.erogamescape_game_id
             LEFT JOIN game_vndb_links d ON d.game_id = g.game_id
             LEFT JOIN vndb_vn v ON v.id = COALESCE(d.vndb_id, e.vndb_id)",
        )
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .map_err(|e| e.to_string())
}

/// A game on VNDB as it is offered to link.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchResult {
    id: String,
    /// The title in Latin script.
    title: String,
    /// The title in its own script, when it differs.
    original_title: Option<String>,
    english_title: Option<String>,
    brand: Option<String>,
    original_brand: Option<String>,
    release_date: Option<String>,
}

impl From<&Vn> for SearchResult {
    fn from(game: &Vn) -> Self {
        let developer = game.developers.first();
        Self {
            id: game.id.clone(),
            title: game.title.clone(),
            original_title: game.alttitle.clone(),
            english_title: game.english_title().map(str::to_owned),
            brand: developer.map(|developer| developer.name.clone()),
            original_brand: developer.and_then(|developer| developer.original.clone()),
            release_date: game.release_date().map(str::to_owned),
        }
    }
}

/// Searches VNDB itself, for what its local copy cannot answer.
fn search_online(app: &tauri::AppHandle, query: &str) -> Result<Vec<SearchResult>, FetchError> {
    let state = app.state::<VndbState>();
    let mut gate = state
        .gate
        .lock()
        .map_err(|error| FetchError::Other(error.to_string()))?;
    let body = serde_json::json!({
        "filters": ["search", "=", query],
        "fields": FIELDS,
        "sort": "searchrank",
        "results": 50,
    });
    let (_, games) = state.post(&mut gate, &body, API_URL, parse_response)?;
    Ok(games.iter().map(SearchResult::from).collect())
}

/// Searches for the query. With a game's ID, the games of the brand its executable names come
/// first among names that match alike.
#[tauri::command]
pub(crate) async fn search_vndb(
    app: tauri::AppHandle,
    query: String,
    game_id: Option<String>,
) -> Result<Vec<SearchResult>, String> {
    if query.trim().is_empty() {
        return Err("empty_search".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        catalog::ensure_fresh(&app);
        let hints = game_id
            .map(|game_id| crate::erogamescape::search_hints(&app, &game_id))
            .unwrap_or_default();
        match catalog::search(&app, &query, &hints) {
            Ok(Some(results)) if !results.is_empty() => return Ok(results),
            Ok(_) => {}
            Err(error) => eprintln!("VNDB catalog search failed: {error}"),
        }
        search_online(&app, &query)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| {
        eprintln!("VNDB search failed: {error:?}");
        "search_failed".to_owned()
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LinkInfo {
    search_title: String,
    linked: Option<SearchResult>,
}

#[tauri::command]
pub(crate) async fn get_vndb_link(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<LinkInfo, String> {
    read_link_info(&crate::erogamescape::database(&app)?, &game_id)
}

fn read_link_info(connection: &Connection, game_id: &str) -> Result<LinkInfo, String> {
    connection
        .query_row(
            "SELECT v.id, v.title, v.alttitle, v.english_title, p.name, p.original,
                    v.release_date, e.game_name, g.user_title, g.registered_window_title,
                    g.latest_window_title
             FROM games g
             LEFT JOIN game_vndb_links d ON d.game_id = g.game_id
             LEFT JOIN vndb_vn v ON v.id = d.vndb_id
             LEFT JOIN vndb_producers p ON p.id = v.developer_id
             LEFT JOIN game_erogamescape_links l ON l.game_id = g.game_id
             LEFT JOIN erogamescape_games e ON e.erogamescape_game_id = l.erogamescape_game_id
             WHERE g.game_id = ?1",
            [game_id],
            |row| {
                let linked = match row.get::<_, Option<String>>(0)? {
                    Some(id) => Some(SearchResult {
                        id,
                        title: row.get(1)?,
                        original_title: row.get(2)?,
                        english_title: row.get(3)?,
                        brand: row.get(4)?,
                        original_brand: row.get(5)?,
                        release_date: row.get(6)?,
                    }),
                    None => None,
                };
                let names = (7..=10)
                    .map(|column| row.get::<_, Option<String>>(column))
                    .collect::<Result<Vec<_>, _>>()?;
                // The last two are window titles.
                let window_titles = names[2..]
                    .iter()
                    .map(|title| title.as_deref().map(crate::games::window_title_name));
                let mut titles = vec![
                    linked
                        .as_ref()
                        .and_then(|linked| linked.original_title.as_deref()),
                    linked.as_ref().map(|linked| linked.title.as_str()),
                ];
                titles.extend(names[..2].iter().map(Option::as_deref));
                titles.extend(window_titles);
                Ok(LinkInfo {
                    search_title: crate::games::select_title(&titles).unwrap_or_default(),
                    linked,
                })
            },
        )
        .optional()
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "not_found".into())
}

#[tauri::command]
pub(crate) async fn link_vndb(
    app: tauri::AppHandle,
    game_id: String,
    id: String,
) -> Result<(), String> {
    let state = app.state::<crate::erogamescape::ErogamescapeState>();
    let _operation = state.coordinator.begin_operation()?;
    let task_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // The link refers to the saved game, so nothing is linked when it cannot be fetched.
        let counts = update(&task_app, vec![id.clone()], |_, _| Ok(()))?;
        if counts.found != 1 {
            return Err(format!("The game was not retrieved: {counts:?}"));
        }
        crate::erogamescape::change_link(&task_app, game_id, |connection, game_id| {
            link_game(connection, game_id, &id)
        })
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| {
        eprintln!("Failed to link VNDB: {error}");
        "link_failed".to_owned()
    })
}

/// Links a game as linking it by hand does, for a game registered from another PC, whose VNDB
/// entry this PC may not have yet.
pub(crate) fn link_registered_game(
    app: &tauri::AppHandle,
    game_id: &str,
    id: &str,
) -> Result<(), String> {
    let state = app.state::<crate::erogamescape::ErogamescapeState>();
    let _operation = state.coordinator.begin_operation()?;
    let counts = update(app, vec![id.to_owned()], |_, _| Ok(()))?;
    if counts.found != 1 {
        return Err(format!("The game was not retrieved: {counts:?}"));
    }
    crate::erogamescape::change_link(app, game_id.to_owned(), |connection, game_id| {
        link_game(connection, game_id, id)
    })
}

fn link_game(connection: &Connection, game_id: &str, id: &str) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO game_vndb_links (game_id, vndb_id) VALUES (?1, ?2)
             ON CONFLICT(game_id) DO UPDATE SET vndb_id = excluded.vndb_id",
            params![game_id, id],
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn unlink_vndb(
    app: tauri::AppHandle,
    game_id: String,
    expected_id: String,
) -> Result<(), String> {
    let state = app.state::<crate::erogamescape::ErogamescapeState>();
    let _operation = state.coordinator.begin_operation()?;
    crate::erogamescape::change_link(&app, game_id, |connection, game_id| {
        unlink_game(connection, game_id, &expected_id)
    })
}

fn unlink_game(connection: &Connection, game_id: &str, expected_id: &str) -> Result<(), String> {
    let deleted = connection
        .execute(
            "DELETE FROM game_vndb_links WHERE game_id = ?1 AND vndb_id = ?2",
            params![game_id, expected_id],
        )
        .map_err(|error| error.to_string())?;
    if deleted == 0 {
        return Err("link_changed".into());
    }
    Ok(())
}

pub(crate) fn all_ids(connection: &Connection) -> Result<Vec<String>, String> {
    let mut statement = connection
        .prepare(
            "SELECT id FROM vndb_vn UNION
         SELECT vndb_id FROM erogamescape_games WHERE vndb_id IS NOT NULL AND vndb_id != ''",
        )
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    fn database() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::games::storage::VNDB_SCHEMA)
            .unwrap();
        connection
            .execute_batch(crate::games::storage::VNDB_DETAILS_SCHEMA)
            .unwrap();
        connection
            .execute_batch(crate::games::storage::VNDB_LENGTH_SCHEMA)
            .unwrap();
        connection
            .execute_batch("CREATE TABLE erogamescape_games (vndb_id TEXT);")
            .unwrap();
        connection
    }

    fn game(id: &str) -> Vn {
        Vn {
            id: id.into(),
            title: format!("Title {id}"),
            alttitle: None,
            aliases: vec!["Alias".into()],
            titles: Vec::new(),
            released: None,
            length_minutes: None,
            platforms: Vec::new(),
            image: None,
            developers: Vec::new(),
        }
    }

    fn mock_server(responses: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let thread = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(15);
            let mut requests = Vec::new();
            for response in responses {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(error) => panic!("Mock server accept failed: {error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                loop {
                    let mut buffer = [0; 4096];
                    let length = stream.read(&mut buffer).unwrap();
                    assert!(length > 0);
                    request.extend_from_slice(&buffer[..length]);
                    if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&request[..end]);
                        let body_length = headers
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                if name.eq_ignore_ascii_case("content-length") {
                                    Some(value.trim().parse::<usize>().unwrap())
                                } else {
                                    None
                                }
                            })
                            .unwrap();
                        if request.len() >= end + 4 + body_length {
                            break;
                        }
                    }
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                stream.write_all(response.as_bytes()).unwrap();
            }
            requests
        });
        (format!("http://{address}/vn"), thread)
    }

    fn http_response(status: &str, headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    pub(super) fn test_state() -> VndbState {
        VndbState {
            client: Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
            gate: Mutex::new(Gate::default()),
            waiting: AtomicBool::new(false),
        }
    }

    #[test]
    fn games_are_linked_on_vndb_and_unlinked() {
        let db = database();
        db.execute_batch(
            "CREATE TABLE games (game_id TEXT PRIMARY KEY, user_title TEXT,
                 registered_window_title TEXT, latest_window_title TEXT);
             DROP TABLE erogamescape_games;
             INSERT INTO games VALUES ('game', NULL, 'Title Ver1.02', NULL);
             INSERT INTO vndb_producers VALUES ('p1', 'Brand', 'ブランド');
             INSERT INTO vndb_vn (id, title, alttitle, aliases, release_date, developer_id)
                 VALUES ('v1', 'Taitoru', 'タイトル', '[]', '2026', 'p1'),
                     ('v2', 'Title', NULL, '[]', NULL, NULL);",
        )
        .unwrap();
        db.execute_batch(crate::games::storage::EROGAMESCAPE_SCHEMA)
            .unwrap();
        db.execute_batch(crate::games::storage::VNDB_LINK_SCHEMA)
            .unwrap();
        let info = read_link_info(&db, "game").unwrap();
        assert_eq!(info.search_title, "Title");
        assert_eq!(info.linked, None);

        link_game(&db, "game", "v1").unwrap();
        let info = read_link_info(&db, "game").unwrap();
        assert_eq!(info.search_title, "タイトル");
        assert_eq!(
            info.linked,
            Some(SearchResult {
                id: "v1".into(),
                title: "Taitoru".into(),
                original_title: Some("タイトル".into()),
                english_title: None,
                brand: Some("Brand".into()),
                original_brand: Some("ブランド".into()),
                release_date: Some("2026".into()),
            })
        );

        link_game(&db, "game", "v2").unwrap();
        assert!(unlink_game(&db, "game", "v1").is_err());
        unlink_game(&db, "game", "v2").unwrap();
        assert_eq!(read_link_info(&db, "game").unwrap().linked, None);
        assert!(link_game(&db, "game", "v3").is_err());
        assert!(read_link_info(&db, "missing").is_err());
    }

    #[test]
    fn http_rate_limit_retries_and_sends_requested_fields() {
        let body = r#"{"more":false,"results":[{"id":"v1","title":"Title","alttitle":null,"aliases":[],"titles":[],"length_minutes":null,"released":null,"platforms":[],"image":null,"developers":[]}]}"#;
        let (url, server) = mock_server(vec![
            http_response("429 Too Many Requests", "Retry-After: 0\r\n", ""),
            http_response("200 OK", "Content-Type: application/json\r\n", body),
        ]);
        let state = test_state();
        let mut gate = Gate::default();
        let (more, games) = state
            .fetch_page(&mut gate, &["v1".into()], 1, &url)
            .unwrap();
        assert!(!more);
        assert_eq!(games[0].id, "v1");
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        for request in requests {
            assert!(request.contains(FIELDS));
            assert!(request.contains(r#""page":1"#));
        }
    }

    #[test]
    fn releases_of_games_on_erogamescape_are_fetched_page_by_page() {
        let page = |more: bool, id: &str| {
            let body = format!(
                r#"{{"more":{more},"results":[{{"id":"r1","vns":[{{"id":"{id}"}}],"extlinks":[{{"name":"egs","id":"5"}}]}}]}}"#
            );
            http_response("200 OK", "Content-Type: application/json\r\n", &body)
        };
        let (url, server) = mock_server(vec![page(true, "v1"), page(false, "v2")]);
        let releases = test_state()
            .fetch_releases(&mut Gate::default(), &[5, 6], &url)
            .unwrap();
        let ids: Vec<_> = releases.iter().map(|release| &release.vns[0].id).collect();
        assert_eq!(ids, ["v1", "v2"]);
        let requests = server.join().unwrap();
        assert!(
            requests[0]
                .contains(r#"["or",["extlink","=",["egs","5"]],["extlink","=",["egs","6"]]]"#)
        );
        assert!(requests[1].contains(r#""page":2"#));
    }

    #[test]
    fn releases_match_only_games_they_are_the_only_one_of() {
        let release = |games: &[&str], links: &[(&str, &str)]| Release {
            vns: games
                .iter()
                .map(|&id| ReleaseVn { id: id.into() })
                .collect(),
            extlinks: links
                .iter()
                .map(|&(name, id)| ReleaseLink {
                    name: name.into(),
                    id: id.into(),
                })
                .collect(),
        };
        let releases = [
            release(&["v1"], &[("egs", "1"), ("steam", "4")]),
            release(&["v1"], &[("egs", "1")]),
            release(&["v2", "v3"], &[("egs", "2")]),
            release(&["v4"], &[("egs", "3")]),
            release(&["v5"], &[("egs", "3")]),
            release(&["v6"], &[("egs", "5")]),
        ];
        assert_eq!(
            match_releases(&releases, &[1, 2, 3, 4]),
            [(1, "v1".to_owned())]
        );
    }

    #[test]
    fn missing_ids_are_saved_for_games_that_were_retrieved() {
        let mut db = database();
        db.execute_batch(
            "DROP TABLE erogamescape_games;
             CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER PRIMARY KEY, vndb_id TEXT);
             CREATE TABLE game_erogamescape_links (game_id TEXT, erogamescape_game_id INTEGER);
             INSERT INTO erogamescape_games VALUES (1, 'v1'), (2, NULL), (3, 'v30'), (4, NULL);
             INSERT INTO game_erogamescape_links VALUES ('known', 1), ('none', 2), ('gone', 3);",
        )
        .unwrap();
        save_games(&mut db, &[game("v1"), game("v2"), game("v3")]).unwrap();
        assert_eq!(games_without_vndb(&db, None).unwrap(), [2, 3, 4]);
        assert_eq!(games_without_vndb(&db, Some(3)).unwrap(), [3]);
        assert!(games_without_vndb(&db, Some(1)).unwrap().is_empty());

        let matches = [(2, "v2".into()), (3, "v3".into()), (4, "v4".into())];
        assert_eq!(
            save_matches(&db, &matches).unwrap(),
            (2, vec!["none".into(), "gone".into()])
        );
        assert_eq!(games_without_vndb(&db, None).unwrap(), [4]);
    }

    #[test]
    fn rate_limit_cooldown_is_preserved_after_the_final_attempt() {
        let (url, server) = mock_server(vec![
            http_response("429 Too Many Requests", "Retry-After: 0\r\n", ""),
            http_response("429 Too Many Requests", "Retry-After: 0\r\n", ""),
            http_response("429 Too Many Requests", "Retry-After: 120\r\n", ""),
        ]);
        let state = test_state();
        let mut gate = Gate::default();
        assert!(
            state
                .fetch_page(&mut gate, &["v1".into()], 1, &url)
                .is_err()
        );
        assert_eq!(server.join().unwrap().len(), 3);
        assert!(gate.cooldown.is_some());
        let error = state
            .fetch_page(&mut gate, &["v2".into()], 1, &url)
            .unwrap_err();
        assert!(
            matches!(error, FetchError::Other(message) if message.contains("VNDB retry delay"))
        );
    }

    #[test]
    fn long_rate_limit_cooldown_blocks_a_following_operation() {
        let body = r#"{"more":false,"results":[{"id":"v2","title":"Title","alttitle":null,"aliases":[],"titles":[],"length_minutes":null,"released":null,"platforms":[],"image":null,"developers":[]}]}"#;
        let (url, server) = mock_server(vec![
            http_response("429 Too Many Requests", "Retry-After: 120\r\n", ""),
            http_response("200 OK", "Content-Type: application/json\r\n", body),
        ]);
        let state = test_state();
        let mut gate = Gate::default();
        assert!(
            state
                .fetch_page(&mut gate, &["v1".into()], 1, &url)
                .is_err()
        );
        let error = state
            .fetch_page(&mut gate, &["v2".into()], 1, &url)
            .unwrap_err();
        assert!(
            matches!(error, FetchError::Other(message) if message.contains("VNDB retry delay"))
        );
        gate.cooldown = Some((
            Instant::now() - Duration::from_secs(121),
            Duration::from_secs(120),
        ));
        assert_eq!(
            state
                .fetch_page(&mut gate, &["v2".into()], 1, &url)
                .unwrap()
                .1
                .len(),
            1
        );
        assert_eq!(server.join().unwrap().len(), 2);
    }

    #[test]
    fn rate_limit_wait_is_visible_until_it_finishes() {
        let state = std::sync::Arc::new(test_state());
        let worker_state = std::sync::Arc::clone(&state);
        let worker = std::thread::spawn(move || {
            let mut gate = Gate {
                cooldown: Some((Instant::now(), Duration::from_secs(2))),
                ..Gate::default()
            };
            worker_state.wait_for_request(&mut gate).unwrap();
        });
        let deadline = Instant::now() + Duration::from_secs(1);
        while !state.is_waiting() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(state.is_waiting());
        worker.join().unwrap();
        assert!(!state.is_waiting());
    }

    #[test]
    fn retry_after_accepts_http_dates_and_rejects_malformed_values() {
        let date = (chrono::Utc::now() + chrono::Duration::seconds(70))
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        let header = reqwest::header::HeaderValue::from_str(&date).unwrap();
        let delay = retry_delay(Some(&header)).unwrap();
        assert!(delay > Duration::from_secs(68) && delay <= Duration::from_secs(70));
        assert_eq!(retry_delay(None).unwrap(), MAX_RETRY_WAIT);
        assert!(retry_delay(Some(&reqwest::header::HeaderValue::from_static("invalid"))).is_err());
    }

    #[test]
    fn malformed_retry_after_retains_a_conservative_cooldown() {
        let (url, server) = mock_server(vec![http_response(
            "429 Too Many Requests",
            "Retry-After: invalid\r\n",
            "",
        )]);
        let state = test_state();
        let mut gate = Gate::default();
        assert!(
            state
                .fetch_page(&mut gate, &["v1".into()], 1, &url)
                .is_err()
        );
        assert_eq!(gate.cooldown.unwrap().1, MAX_RETRY_WAIT);
        assert_eq!(server.join().unwrap().len(), 1);
    }

    #[test]
    fn only_known_id_filter_errors_are_classified_as_invalid_ids() {
        for (body, expected_invalid) in [
            ("Invalid 'id' filter: Invalid value.", true),
            ("Bad request", false),
        ] {
            let (url, server) = mock_server(vec![http_response("400 Bad Request", "", body)]);
            let error = test_state()
                .fetch_page(&mut Gate::default(), &["v1".into()], 1, &url)
                .unwrap_err();
            assert_eq!(matches!(error, FetchError::InvalidId), expected_invalid);
            server.join().unwrap();
        }
    }

    #[test]
    fn union_and_sync_preserve_missing_and_failed_entries() {
        let mut connection = database();
        connection.execute_batch(
            "INSERT INTO vndb_vn (id, title, alttitle, aliases) VALUES ('v1', 'old', NULL, '[]'), ('v2', 'keep', 'alt', '[\"old\"]');
             INSERT INTO erogamescape_games VALUES ('v1'), ('v3'), ('v3'), ('bad'), (NULL), ('');",
        ).unwrap();
        let ids = all_ids(&connection).unwrap();
        assert_eq!(ids.len(), 4);
        let mut progress = Vec::new();
        let counts = synchronize(
            &mut connection,
            ids,
            |ids| {
                assert_eq!(ids, ["v1", "v2", "v3"]);
                Ok(vec![game("v1"), game("v3")])
            },
            |counts, total| {
                progress.push((counts, total));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            counts,
            Counts {
                found: 2,
                missing: 1,
                invalid: 1,
                failed: 0,
                unprocessed: 0
            }
        );
        assert_eq!(progress.last().unwrap().1, 4);
        let saved: (String, String) = connection
            .query_row(
                "SELECT title, aliases FROM vndb_vn WHERE id = 'v1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(saved, ("Title v1".into(), "[\"Alias\"]".into()));
        assert_eq!(
            connection
                .query_row("SELECT title FROM vndb_vn WHERE id = 'v2'", [], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap(),
            "keep"
        );
    }

    #[test]
    fn invalid_ids_are_isolated_then_fall_back_after_twenty_requests() {
        let mut connection = database();
        let ids: Vec<_> = (1..=100).map(|id| format!("v{id}")).collect();
        let mut requests = Vec::new();
        let mut saved = HashSet::new();
        let counts = synchronize(
            &mut connection,
            ids,
            |group| {
                requests.push(group.to_vec());
                if group
                    .iter()
                    .any(|id| id[1..].parse::<usize>().unwrap() % 2 == 0)
                {
                    return Err(FetchError::InvalidId);
                }
                for id in group {
                    assert!(
                        saved.insert(id.clone()),
                        "Successful IDs must not be fetched again"
                    );
                }
                Ok(group.iter().map(|id| game(id)).collect())
            },
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(
            counts,
            Counts {
                found: 50,
                missing: 0,
                invalid: 50,
                failed: 0,
                unprocessed: 0
            }
        );
        assert!(requests.len() <= 120);
        assert!(requests.iter().skip(20).all(|group| group.len() == 1));
        assert!(requests.iter().all(|group| group.len() <= 100));
    }

    #[test]
    fn network_failure_preserves_success_and_marks_remaining_unprocessed() {
        let mut connection = database();
        let ids: Vec<_> = (1..=101).map(|id| format!("v{id}")).collect();
        let mut calls = 0;
        let counts = synchronize(
            &mut connection,
            ids,
            |ids| {
                calls += 1;
                if calls == 1 {
                    Ok(ids.iter().map(|id| game(id)).collect())
                } else {
                    Err(FetchError::Other("network failed".into()))
                }
            },
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(
            counts,
            Counts {
                found: 100,
                missing: 0,
                invalid: 0,
                failed: 1,
                unprocessed: 0
            }
        );
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM vndb_vn", [], |row| row
                    .get::<_, usize>(0))
                .unwrap(),
            100
        );
    }

    #[test]
    fn network_failure_distinguishes_unprocessed_ids() {
        let mut connection = database();
        let ids: Vec<_> = (1..=150).map(|id| format!("v{id}")).collect();
        let counts = synchronize(
            &mut connection,
            ids,
            |_| Err(FetchError::Other("network failed".into())),
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(
            counts,
            Counts {
                found: 0,
                missing: 0,
                invalid: 0,
                failed: 100,
                unprocessed: 50
            }
        );
    }

    #[test]
    fn storage_failure_keeps_previous_data_and_reports_unprocessed_ids() {
        let mut connection = database();
        connection
            .execute_batch(
                "INSERT INTO vndb_vn (id, title, alttitle, aliases) VALUES ('v1', 'old', NULL, '[]');
             CREATE TRIGGER reject_update BEFORE INSERT ON vndb_vn
             BEGIN SELECT RAISE(FAIL, 'storage failed'); END;",
            )
            .unwrap();
        let ids: Vec<_> = (1..=101).map(|id| format!("v{id}")).collect();
        let mut last_counts = Counts::default();
        let error = synchronize(
            &mut connection,
            ids,
            |group| Ok(group.iter().map(|id| game(id)).collect()),
            |counts, _| {
                last_counts = counts;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.contains("storage failed"));
        assert_eq!(last_counts.failed, 100);
        assert_eq!(last_counts.unprocessed, 1);
        assert_eq!(
            connection
                .query_row("SELECT title FROM vndb_vn WHERE id = 'v1'", [], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap(),
            "old"
        );
    }

    #[test]
    fn response_validation_rejects_missing_fields_unexpected_and_duplicate_ids() {
        let ids = vec!["v1".to_owned(), "v2".to_owned()];
        let valid = br#"{"more":false,"results":[{"id":"v1","title":"Title","alttitle":null,"aliases":[],"titles":[],"length_minutes":null,"released":null,"platforms":[],"image":null,"developers":[]}]}"#;
        assert_eq!(parse_response(valid).unwrap().1.len(), 1);
        for invalid in [
            r#"{"more":false,"results":[{"id":"v1","title":"Title","aliases":[],"titles":[],"length_minutes":null,"released":null,"platforms":[],"image":null,"developers":[]}]}"#,
            r#"{"more":false,"results":[{"id":"v1","title":"Title","alttitle":null,"aliases":null,"titles":[],"length_minutes":null,"released":null,"platforms":[],"image":null,"developers":[]}]}"#,
            r#"{"more":false,"results":[{"id":"v3","title":"Title","alttitle":null,"aliases":[],"titles":[],"length_minutes":null,"released":null,"platforms":[],"image":null,"developers":[]}]}"#,
            r#"{"more":false,"results":[{"id":"v1","title":"Title","alttitle":null,"aliases":[],"titles":[],"length_minutes":null,"released":null,"platforms":[],"image":null,"developers":[]},{"id":"v1","title":"Title","alttitle":null,"aliases":[],"titles":[],"length_minutes":null,"released":null,"platforms":[],"image":null,"developers":[]}]}"#,
            r#"{"more":false,"results":[{"id":"v1","title":"Title","alttitle":null,"aliases":[]}]}"#,
            r#"{"results":[]}"#,
        ] {
            let games = parse_response(invalid.as_bytes())
                .and_then(|(_, games)| check_requested(&games, &ids));
            assert!(games.is_err());
        }
    }

    #[test]
    fn details_are_saved_and_unannounced_dates_left_out() {
        let body = r#"{"more":false,"results":[
            {"id":"v1","title":"Taitoru","alttitle":"タイトル","aliases":[],
             "titles":[{"lang":"ja","title":"タイトル"},{"lang":"en","title":"The Title"}],
             "length_minutes":1510,"released":"2025-10","platforms":[],"image":{"url":"https://t.vndb.org/cv/01/1.jpg"},
             "developers":[{"id":"p1","name":"Brand","original":"ブランド"},{"id":"p2","name":"Other","original":null}]},
            {"id":"v2","title":"Title","alttitle":null,"aliases":[],"titles":[],
             "length_minutes":null,"released":"TBA","platforms":[],"image":null,"developers":[]}]}"#;
        let (_, games) = parse_response(body.as_bytes()).unwrap();
        let mut connection = database();
        save_games(&mut connection, &games).unwrap();
        let details = |id: &str| -> [Option<String>; 4] {
            connection
                .query_row(
                    "SELECT english_title, release_date, cover_url, developer_id
                     FROM vndb_vn WHERE id = ?1",
                    [id],
                    |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
                )
                .unwrap()
        };
        assert_eq!(
            details("v1"),
            [
                "The Title",
                "2025-10",
                "https://t.vndb.org/cv/01/1.jpg",
                "p1"
            ]
            .map(|value| Some(value.to_owned()))
        );
        assert_eq!(details("v2"), [None, None, None, None]);
        let lengths: Vec<Option<u32>> = connection
            .prepare("SELECT length_minutes FROM vndb_vn ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(lengths, [Some(1510), None]);
        let producers: (String, String) = connection
            .query_row("SELECT name, original FROM vndb_producers", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        assert_eq!(producers, ("Brand".into(), "ブランド".into()));
    }

    #[test]
    fn pagination_waits_for_all_pages_and_rejects_duplicates() {
        let ids = vec!["v1".to_owned(), "v2".to_owned()];
        let result = fetch_pages(&ids, |page| match page {
            1 => Ok((true, vec![game("v1")])),
            2 => Ok((false, vec![game("v2")])),
            _ => panic!("unexpected page"),
        })
        .unwrap();
        assert_eq!(result.len(), 2);
        assert!(fetch_pages(&ids, |page| Ok((page == 1, vec![game("v1")]))).is_err());
        assert!(fetch_pages(&ids, |_| Ok((true, Vec::new()))).is_err());
    }
}
