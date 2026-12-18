use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use reqwest::blocking::Client;
use reqwest::{Method, Url};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use scraper::{ElementRef, Html, Selector};
use serde::Serialize;
use tauri::{Emitter, Manager, State};

use crate::bulk_update::Counts;

pub(crate) mod catalog;
pub(crate) mod thumbnail;

const BASE: &str = "https://erogamescape.org/~ap2/ero/toukei_kaiseki/";
const BATCH_SIZE: usize = 1000;
/// The release date ErogameScape gives games whose release date is unknown.
const UNKNOWN_RELEASE_DATE: &str = "2050-01-01";
/// The error when Cloudflare in front of ErogameScape asks for a browser check, which Primula
/// cannot pass.
pub(crate) const CHALLENGE_ERROR: &str = "erogamescape_challenge";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Priority {
    User,
    Background,
}

#[derive(Default)]
struct HostState {
    active: bool,
    waiting_users: usize,
    last: Option<(Instant, Priority)>,
}

#[derive(Default)]
struct HostGate {
    state: Mutex<HostState>,
    changed: Condvar,
}

#[derive(Default)]
struct RequestGate {
    hosts: Mutex<HashMap<String, Arc<HostGate>>>,
}

impl RequestGate {
    fn run<T>(
        &self,
        host: &str,
        priority: Priority,
        request: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let gate = {
            let mut hosts = self.hosts.lock().map_err(|e| e.to_string())?;
            Arc::clone(hosts.entry(host.to_owned()).or_default())
        };
        let mut state = gate.state.lock().map_err(|e| e.to_string())?;
        if priority == Priority::User {
            state.waiting_users += 1;
            gate.changed.notify_all();
        }
        loop {
            let remaining = state.last.map_or(Duration::ZERO, |(last, previous)| {
                let interval = if previous == Priority::User && priority == Priority::User {
                    Duration::from_secs(2)
                } else {
                    Duration::from_secs(5)
                };
                interval.saturating_sub(last.elapsed())
            });
            if !state.active
                && remaining.is_zero()
                && (priority == Priority::User || state.waiting_users == 0)
            {
                state.active = true;
                if priority == Priority::User {
                    state.waiting_users -= 1;
                }
                break;
            }
            let wait = if remaining.is_zero() {
                Duration::from_millis(100)
            } else {
                remaining.min(Duration::from_millis(100))
            };
            state = gate
                .changed
                .wait_timeout(state, wait)
                .map_err(|e| e.to_string())?
                .0;
        }
        drop(state);
        let result = request();
        let mut state = gate.state.lock().map_err(|e| e.to_string())?;
        state.last = Some((Instant::now(), priority));
        state.active = false;
        gate.changed.notify_all();
        result
    }
}

pub(crate) struct ErogamescapeState {
    client: Client,
    gate: RequestGate,
    pub(crate) coordinator: crate::bulk_update::Coordinator,
}

pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(ErogamescapeState {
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
        gate: RequestGate::default(),
        coordinator: crate::bulk_update::Coordinator::default(),
    });
    catalog::setup(app);
    Ok(())
}

impl ErogamescapeState {
    fn request(
        &self,
        mut url: Url,
        mut method: Method,
        sql: Option<&str>,
        priority: Priority,
    ) -> Result<String, String> {
        for _ in 0..=10 {
            let host = url.host_str().ok_or("URL has no host")?.to_owned();
            let (status, location, body) = self.gate.run(&host, priority, || {
                let mut request = self.client.request(method.clone(), url.clone());
                if method == Method::POST {
                    request = request.form(&[("sql", sql.ok_or("Missing SQL")?)]);
                }
                let response = request.send().map_err(|e| e.to_string())?;
                let status = response.status();
                if is_challenge(status, response.headers()) {
                    return Err(CHALLENGE_ERROR.to_owned());
                }
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .map(|value| value.to_str().map(str::to_owned))
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let body = response.bytes().map_err(|e| e.to_string())?;
                Ok((status, location, body))
            })?;
            if status.is_redirection() {
                let location = location.ok_or("Redirect missing location")?;
                let next = url.join(&location).map_err(|e| e.to_string())?;
                if next.scheme() != "https" || next.host_str() != url.host_str() {
                    return Err("Redirect to an unexpected host".into());
                }
                url = next;
                if status.as_u16() == 303
                    || ((status.as_u16() == 301 || status.as_u16() == 302)
                        && method == Method::POST)
                {
                    method = Method::GET;
                }
                continue;
            }
            if !status.is_success() {
                return Err(format!("HTTP {status}"));
            }
            return String::from_utf8(body.to_vec()).map_err(|e| e.to_string());
        }
        Err("Too many redirects".into())
    }
}

/// Whether Cloudflare answered with a check that only a browser can pass.
fn is_challenge(status: reqwest::StatusCode, headers: &reqwest::header::HeaderMap) -> bool {
    status == reqwest::StatusCode::FORBIDDEN
        && headers
            .get("cf-mitigated")
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"challenge"))
}

fn selector(value: &str) -> Selector {
    Selector::parse(value).expect("static selector")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchResult {
    pub(crate) id: i64,
    pub(crate) title: String,
    pub(crate) label: Option<String>,
    pub(crate) brand: String,
    pub(crate) release_date: String,
}

fn parse_search(html: &str, query: &str) -> Result<Vec<SearchResult>, String> {
    let document = Html::parse_document(html);
    let result = document
        .select(&selector("#result"))
        .next()
        .ok_or("Missing search result")?;
    let tables: Vec<_> = result.select(&selector("table")).collect();
    if tables.is_empty() {
        let text = result.text().collect::<String>();
        let rejection = "記号文字だけの検索は出来ません。";
        if text.contains(rejection) && !query.contains(rejection) {
            return Err("Search rejected: symbols only".into());
        }
        return if text.contains("該当するゲームがありませんでした。") {
            Ok(Vec::new())
        } else {
            Err("Unrecognized search result".into())
        };
    }
    if tables.len() != 1 {
        return Err("Unexpected search tables".into());
    }
    let row_selector = selector("tr");
    let mut rows = tables[0].select(&row_selector);
    let header = rows.next().ok_or("Missing search header")?;
    if header.select(&selector("th")).count() != 6 {
        return Err("Unexpected search header".into());
    }
    let mut results = Vec::new();
    for row in rows {
        let cells: Vec<_> = row.select(&selector("td")).collect();
        if cells.len() != 6 {
            return Err("Unexpected search row".into());
        }
        let link = cells[0]
            .select(&selector("a"))
            .next()
            .ok_or("Missing game link")?;
        let href = link.value().attr("href").ok_or("Missing game URL")?;
        let url = Url::parse(BASE)
            .map_err(|e| e.to_string())?
            .join(href)
            .map_err(|e| e.to_string())?;
        if !url.path().ends_with("/game.php") && !url.path().ends_with("/before_game.php") {
            return Err("Unexpected game URL".into());
        }
        let id = url
            .query_pairs()
            .find(|(key, _)| key == "game")
            .ok_or("Missing game ID")?
            .1
            .parse::<i64>()
            .map_err(|e| e.to_string())?;
        if id <= 0 {
            return Err("Invalid game ID".into());
        }
        let title = link.text().collect::<String>().trim().to_owned();
        if title.is_empty() {
            return Err("Missing game title".into());
        }
        let label = link
            .next_siblings()
            .find_map(ElementRef::wrap)
            .filter(|element| element.value().name() == "span")
            .map(|element| element.text().collect::<String>().trim().to_owned());
        if label.as_deref() == Some("") {
            return Err("Empty game label".into());
        }
        let brand = cells[1].text().collect::<String>().trim().to_owned();
        let release_date = cells[2].text().collect::<String>().trim().to_owned();
        results.push(SearchResult {
            id,
            title,
            label,
            brand,
            release_date,
        });
    }
    if results.is_empty() {
        return Err("Empty search table".into());
    }
    Ok(results)
}

const GAME_COLUMNS: [&str; 17] = [
    "id",
    "brandname",
    "gamename",
    "furigana",
    "sellday",
    "dlsite_domain",
    "dlsite_id",
    "dmm_genre",
    "dmm_genre_2",
    "dmm",
    "steam",
    "booth_sub_domain",
    "booth_item_id",
    "vndb",
    "model",
    "erogame",
    "total_play_time_median",
];
const BRAND_COLUMNS: [&str; 4] = ["id", "brandname", "brandfurigana", "kind"];

fn sql_for_ids(table: &str, columns: &[&str], ids: &[i64]) -> Result<String, String> {
    if ids.is_empty() || ids.len() > BATCH_SIZE || ids.iter().any(|id| *id <= 0) {
        return Err("Invalid batch IDs".into());
    }
    // Encode values so markup in source data cannot alter the result table.
    let fields = columns
        .iter()
        .enumerate()
        .map(|(i, column)| {
            if i == 0 {
                format!("{column}::text AS {column}")
            } else {
                format!("encode(convert_to({column}::text, 'UTF8'), 'base64') AS {column}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    // The form omits the table entirely for zero rows.
    let sentinel = columns
        .iter()
        .enumerate()
        .map(|(i, column)| {
            if i == 0 {
                format!("'0' AS {column}")
            } else {
                format!("NULL::text AS {column}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "SELECT * FROM (SELECT {fields} FROM {table} WHERE id IN ({}) UNION ALL SELECT {sentinel}) AS results ORDER BY CASE WHEN id = '0' THEN 1 ELSE 0 END",
        ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
    ))
}

fn parse_sql(html: &str, columns: &[&str], requested: &[i64]) -> Result<Vec<Vec<String>>, String> {
    let requested: HashSet<_> = requested.iter().copied().collect();
    parse_sql_rows(html, columns, |id| requested.contains(&id))
}

/// Reads the rows of a query whose first column is a positive ID and whose other columns are
/// base64, followed by a sentinel row. `accept` says which IDs the query may return.
fn parse_sql_rows(
    html: &str,
    columns: &[&str],
    accept: impl Fn(i64) -> bool,
) -> Result<Vec<Vec<String>>, String> {
    let document = Html::parse_document(html);
    let main = document
        .select(&selector("#query_result_main"))
        .next()
        .ok_or("Missing SQL result")?;
    let tables: Vec<_> = main.select(&selector("table")).collect();
    if tables.len() != 1 {
        return Err("Missing SQL result table".into());
    }
    let row_selector = selector("tr");
    let mut rows = tables[0].select(&row_selector);
    let header = rows.next().ok_or("Missing SQL header")?;
    let names: Vec<_> = header
        .select(&selector("th"))
        .map(|cell| cell.text().collect::<String>())
        .collect();
    if names != columns {
        return Err("Unexpected SQL columns".into());
    }
    let mut seen = HashSet::new();
    let mut sentinel = false;
    let mut values = Vec::new();
    for row in rows {
        if sentinel {
            return Err("SQL sentinel is not last".into());
        }
        let mut cells: Vec<_> = row
            .select(&selector("td"))
            .map(|cell| cell.text().collect::<String>())
            .collect();
        if cells.len() != columns.len() {
            return Err("Unexpected SQL row".into());
        }
        let id = cells[0].parse::<i64>().map_err(|e| e.to_string())?;
        if id == 0 {
            if cells[1..].iter().any(|value| !value.is_empty()) {
                return Err("Invalid SQL sentinel".into());
            }
            sentinel = true;
        } else {
            if id < 0 || !accept(id) || !seen.insert(id) {
                return Err("Unexpected SQL ID".into());
            }
            for value in &mut cells[1..] {
                let encoded: String = value.chars().filter(|c| !c.is_ascii_whitespace()).collect();
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .map_err(|e| e.to_string())?;
                *value = String::from_utf8(decoded).map_err(|e| e.to_string())?;
            }
            values.push(cells);
        }
    }
    if !sentinel {
        return Err("Missing SQL sentinel".into());
    }
    Ok(values)
}

impl ErogamescapeState {
    fn fetch_rows(
        &self,
        table: &str,
        columns: &[&str],
        ids: &[i64],
        priority: Priority,
    ) -> Result<Vec<Vec<String>>, String> {
        let sql = sql_for_ids(table, columns, ids)?;
        let url = Url::parse(BASE)
            .map_err(|e| e.to_string())?
            .join("sql_for_erogamer_form.php")
            .map_err(|e| e.to_string())?;
        let html = self.request(url, Method::POST, Some(&sql), priority)?;
        parse_sql(&html, columns, ids)
    }
}

/// What a registered game's executable tells about it, to put the games it points to first.
pub(crate) fn search_hints(app: &tauri::AppHandle, game_id: &str) -> catalog::SearchHints {
    let path: Result<Option<String>, String> = database(app).and_then(|connection| {
        connection
            .query_row(
                "SELECT executable_path FROM games WHERE game_id = ?1",
                [game_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())
    });
    match path {
        #[cfg(target_os = "windows")]
        Ok(Some(path)) => {
            let hints = crate::games::install_hints::read(&path);
            catalog::SearchHints {
                dlsite_ids: hints.dlsite_ids,
                brands: hints.brands,
            }
        }
        Ok(_) => catalog::SearchHints::default(),
        Err(error) => {
            eprintln!("Failed to read the game searched for: {error}");
            catalog::SearchHints::default()
        }
    }
}

/// Searches for the query. With a game's ID, the games its executable points to come first:
/// those with a DLsite product ID in its path, and those of its brand among names that match
/// alike.
#[tauri::command]
pub(crate) async fn search_erogamescape(
    app: tauri::AppHandle,
    query: String,
    game_id: Option<String>,
) -> Result<Vec<SearchResult>, String> {
    if query.trim().is_empty() {
        return Err("empty_search".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        // Search the local copy first; the site's search form covers what it cannot answer,
        // including games added since the copy was last brought up to date.
        catalog::ensure_fresh(&app);
        let hints = game_id
            .map(|game_id| search_hints(&app, &game_id))
            .unwrap_or_default();
        match catalog::search(&app, &query, &hints) {
            Ok(Some(results)) if !results.is_empty() => return Ok(results),
            Ok(_) => {}
            Err(error) => eprintln!("ErogameScape catalog search failed: {error}"),
        }
        let mut url = Url::parse(BASE)
            .map_err(|e| e.to_string())?
            .join("kensaku.php")
            .map_err(|e| e.to_string())?;
        url.query_pairs_mut()
            .append_pair("category", "game")
            .append_pair("word_category", "name")
            .append_pair("word", &query)
            .append_pair("mode", "normal");
        let html =
            app.state::<ErogamescapeState>()
                .request(url, Method::GET, None, Priority::User)?;
        parse_search(&html, &query)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| {
        eprintln!("ErogameScape search failed: {e}");
        "search_failed".to_owned()
    })
}

#[derive(Clone)]
struct Brand {
    id: i64,
    name: Option<String>,
    furigana: Option<String>,
    kind: Option<String>,
}

#[derive(Clone)]
struct RemoteGame {
    id: i64,
    brand_id: Option<i64>,
    fields: Vec<Option<String>>,
    model: Option<String>,
    erogame: Option<bool>,
    median_playtime_hours: Option<u32>,
}

fn optional(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_owned())
    }
}

fn parse_brands(rows: Vec<Vec<String>>) -> Result<Vec<Brand>, String> {
    rows.into_iter()
        .map(|row| {
            Ok(Brand {
                id: row[0].parse::<i64>().map_err(|e| e.to_string())?,
                name: optional(&row[1]),
                furigana: optional(&row[2]),
                kind: optional(&row[3]),
            })
        })
        .collect()
}

fn parse_games(rows: Vec<Vec<String>>) -> Result<Vec<RemoteGame>, String> {
    rows.into_iter()
        .map(|row| {
            let id = row[0].parse::<i64>().map_err(|e| e.to_string())?;
            let brand_id = optional(&row[1])
                .map(|value| value.parse::<i64>().map_err(|e| e.to_string()))
                .transpose()?;
            if brand_id.is_some_and(|id| id <= 0) {
                return Err("Invalid brand ID".into());
            }
            let mut fields: Vec<_> = row[2..14].iter().map(|value| optional(value)).collect();
            if fields[2].as_deref() == Some(UNKNOWN_RELEASE_DATE) {
                fields[2] = None;
            } else if let Some(date) = &fields[2] {
                chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|e| e.to_string())?;
            }
            if fields[10].as_deref() == Some("0") {
                fields[10] = None;
            }
            let erogame = match row[15].as_str() {
                "" => None,
                "true" => Some(true),
                "false" => Some(false),
                _ => return Err("Invalid erogame value".into()),
            };
            let median_playtime_hours = optional(&row[16])
                .map(|value| value.parse::<u32>().map_err(|e| e.to_string()))
                .transpose()?
                .filter(|hours| *hours > 0);
            Ok(RemoteGame {
                id,
                brand_id,
                fields,
                model: optional(&row[14]),
                erogame,
                median_playtime_hours,
            })
        })
        .collect()
}

pub(crate) fn database(app: &tauri::AppHandle) -> Result<Connection, String> {
    let path = crate::games::storage::database_path(app).map_err(|e| e.to_string())?;
    crate::games::storage::open_existing_database(&path)
        .map(|(connection, _)| connection)
        .map_err(|e| e.to_string())
}

fn read_ids(connection: &Connection, table: &str, column: &str) -> Result<Vec<i64>, String> {
    let mut statement = connection
        .prepare(&format!("SELECT {column} FROM {table} ORDER BY {column}"))
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn save_brand(connection: &Connection, brand: &Brand) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO erogamescape_brands (erogamescape_brand_id, brand_name, furigana, kind)
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT(erogamescape_brand_id) DO UPDATE SET
         brand_name = excluded.brand_name, furigana = excluded.furigana, kind = excluded.kind",
            params![brand.id, brand.name, brand.furigana, brand.kind],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Saves the game. A VNDB ID found elsewhere stays while ErogameScape has none.
fn save_game(connection: &Connection, game: &RemoteGame) -> Result<(), String> {
    connection.execute(
        "INSERT INTO erogamescape_games
         (erogamescape_game_id, erogamescape_brand_id, game_name, furigana, release_date,
          dlsite_domain, dlsite_id, fanza_genre, fanza_subgenre, fanza_id, steam_id, booth_subdomain, booth_id, vndb_id,
          model, erogame, median_playtime_hours)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
         ON CONFLICT(erogamescape_game_id) DO UPDATE SET
         erogamescape_brand_id = excluded.erogamescape_brand_id, game_name = excluded.game_name,
         furigana = excluded.furigana, release_date = excluded.release_date,
         dlsite_domain = excluded.dlsite_domain, dlsite_id = excluded.dlsite_id,
         fanza_genre = excluded.fanza_genre, fanza_subgenre = excluded.fanza_subgenre,
         fanza_id = excluded.fanza_id, steam_id = excluded.steam_id,
         booth_subdomain = excluded.booth_subdomain, booth_id = excluded.booth_id,
         vndb_id = COALESCE(excluded.vndb_id, vndb_id),
         model = excluded.model, erogame = excluded.erogame,
         median_playtime_hours = excluded.median_playtime_hours",
        params![game.id, game.brand_id, game.fields[0], game.fields[1], game.fields[2],
            game.fields[3], game.fields[4], game.fields[5], game.fields[6], game.fields[7],
            game.fields[8], game.fields[9], game.fields[10], game.fields[11], game.model, game.erogame,
            game.median_playtime_hours],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

fn changed_thumbnail_games(
    connection: &Connection,
    games: &[RemoteGame],
) -> Result<HashSet<String>, String> {
    let mut statement = connection
        .prepare(
            "SELECT l.game_id FROM game_erogamescape_links l
             JOIN erogamescape_games e ON e.erogamescape_game_id = l.erogamescape_game_id
             WHERE e.erogamescape_game_id = ?1 AND
             (e.dlsite_id IS NOT ?2 OR e.fanza_genre IS NOT ?3 OR
              e.fanza_subgenre IS NOT ?4 OR e.fanza_id IS NOT ?5 OR
              e.steam_id IS NOT ?6 OR e.booth_id IS NOT ?7)",
        )
        .map_err(|e| e.to_string())?;
    let mut affected = HashSet::new();
    for game in games {
        let rows = statement
            .query_map(
                params![
                    game.id,
                    game.fields[4],
                    game.fields[5],
                    game.fields[6],
                    game.fields[7],
                    game.fields[8],
                    game.fields[10]
                ],
                |row| row.get::<_, String>(0),
            )
            .map_err(|e| e.to_string())?;
        for row in rows {
            affected.insert(row.map_err(|e| e.to_string())?);
        }
    }
    Ok(affected)
}

fn commit_game_changes(
    connection: &mut Connection,
    games: &[RemoteGame],
    brands: &[Brand],
    link: Option<(&str, i64)>,
    invalidate: impl FnOnce(&HashSet<String>) -> Result<(), String>,
) -> Result<HashSet<String>, String> {
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let mut affected = changed_thumbnail_games(&transaction, games)?;
    if let Some((game_id, _)) = link {
        affected.insert(game_id.to_owned());
    }
    invalidate(&affected)?;
    for brand in brands {
        save_brand(&transaction, brand)?;
    }
    for game in games {
        save_game(&transaction, game)?;
    }
    if let Some((game_id, id)) = link {
        transaction.execute(
            "INSERT INTO game_erogamescape_links (game_id, erogamescape_game_id) VALUES (?1, ?2)
             ON CONFLICT(game_id) DO UPDATE SET erogamescape_game_id = excluded.erogamescape_game_id",
            params![game_id, id],
        ).map_err(|e| e.to_string())?;
    }
    transaction.commit().map_err(|e| e.to_string())?;
    Ok(affected)
}

fn commit_games_with_thumbnails(
    app: &tauri::AppHandle,
    connection: &mut Connection,
    games: &[RemoteGame],
    brands: &[Brand],
    link: Option<(&str, i64)>,
) -> Result<(), String> {
    let affected = thumbnail::with_cache_changes(app, |cache| {
        commit_game_changes(connection, games, brands, link, |affected| {
            for game_id in affected {
                cache.expire(game_id)?;
            }
            Ok(())
        })
    })?;
    let affected: Vec<_> = affected.into_iter().collect();
    notify_game_titles_changed(app);
    notify_thumbnail_invalidated(app, &affected);
    for game_id in affected {
        thumbnail::refresh_in_background(app.clone(), game_id);
    }
    Ok(())
}

/// Fetches the games' thumbnails again, after the information they come from changed.
pub(crate) fn expire_thumbnails(
    app: &tauri::AppHandle,
    game_ids: Vec<String>,
) -> Result<(), String> {
    if game_ids.is_empty() {
        return Ok(());
    }
    thumbnail::with_cache_changes(app, |cache| {
        for game_id in &game_ids {
            cache.expire(game_id)?;
        }
        Ok(())
    })?;
    notify_thumbnail_invalidated(app, &game_ids);
    for game_id in game_ids {
        thumbnail::refresh_in_background(app.clone(), game_id);
    }
    Ok(())
}

fn notify_thumbnail_invalidated(app: &tauri::AppHandle, game_ids: &[String]) {
    if !game_ids.is_empty() {
        if let Err(error) = app.emit("thumbnail-invalidated", game_ids) {
            eprintln!("Failed to notify thumbnail invalidation: {error}");
        }
    }
}

fn notify_game_titles_changed(app: &tauri::AppHandle) {
    if let Err(error) = app.emit("game-titles-changed", ()) {
        eprintln!("Failed to notify game title changes: {error}");
    }
}

fn missing_brand_ids(connection: &Connection, games: &[RemoteGame]) -> Result<Vec<i64>, String> {
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    for id in games.iter().filter_map(|game| game.brand_id) {
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM erogamescape_brands WHERE erogamescape_brand_id = ?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !exists && seen.insert(id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LinkInfo {
    search_title: String,
    linked_title: Option<String>,
    linked_id: Option<i64>,
    linked_brand: Option<String>,
    linked_release_date: Option<String>,
    linked_model: Option<String>,
    linked_erogame: Option<bool>,
}

#[tauri::command]
pub(crate) async fn get_erogamescape_link(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<LinkInfo, String> {
    let connection = database(&app)?;
    read_link_info(&connection, &game_id)
}

fn read_link_info(connection: &Connection, game_id: &str) -> Result<LinkInfo, String> {
    connection
        .query_row(
            "SELECT g.user_title, e.game_name, g.registered_window_title,
                g.latest_window_title, e.erogamescape_game_id, b.brand_name,
                e.release_date, e.model, e.erogame
         FROM games g
         LEFT JOIN game_erogamescape_links l ON l.game_id = g.game_id
         LEFT JOIN erogamescape_games e ON e.erogamescape_game_id = l.erogamescape_game_id
         LEFT JOIN erogamescape_brands b ON b.erogamescape_brand_id = e.erogamescape_brand_id
         WHERE g.game_id = ?1",
            [game_id],
            |row| {
                let user: Option<String> = row.get(0)?;
                let linked: Option<String> = row.get(1)?;
                let registered: Option<String> = row.get(2)?;
                let latest: Option<String> = row.get(3)?;
                let name = crate::games::window_title_name;
                Ok(LinkInfo {
                    search_title: crate::games::select_title(&[
                        linked.as_deref(),
                        user.as_deref(),
                        registered.as_deref().map(name),
                        latest.as_deref().map(name),
                    ])
                    .unwrap_or_default(),
                    linked_title: linked,
                    linked_id: row.get(4)?,
                    linked_brand: row.get(5)?,
                    linked_release_date: row.get(6)?,
                    linked_model: row.get(7)?,
                    linked_erogame: row.get(8)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "not_found".into())
}

#[tauri::command]
pub(crate) async fn unlink_erogamescape(
    app: tauri::AppHandle,
    game_id: String,
    expected_id: i64,
) -> Result<(), String> {
    let state = app.state::<ErogamescapeState>();
    let _operation = state.coordinator.begin_operation()?;
    change_link(&app, game_id, |connection, game_id| {
        unlink_game(connection, game_id, expected_id)
    })
}

/// Changes what a game is linked to, and updates what is shown for it.
pub(crate) fn change_link(
    app: &tauri::AppHandle,
    game_id: String,
    change: impl FnOnce(&Connection, &str) -> Result<(), String>,
) -> Result<(), String> {
    thumbnail::with_invalidated_cache(app, Some(&game_id), || change(&database(app)?, &game_id))?;
    notify_game_titles_changed(app);
    notify_thumbnail_invalidated(app, std::slice::from_ref(&game_id));
    thumbnail::refresh_in_background(app.clone(), game_id);
    Ok(())
}

fn unlink_game(connection: &Connection, game_id: &str, expected_id: i64) -> Result<(), String> {
    let deleted = connection
        .execute(
            "DELETE FROM game_erogamescape_links WHERE game_id = ?1 AND erogamescape_game_id = ?2",
            params![game_id, expected_id],
        )
        .map_err(|error| error.to_string())?;
    if deleted == 0 {
        return Err("link_changed".into());
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LinkVndbResult {
    NoId,
    Success,
    NotFound,
    InvalidId,
    Failed,
}

fn link_game(app: &tauri::AppHandle, game_id: &str, id: i64) -> Result<LinkVndbResult, String> {
    let state = app.state::<ErogamescapeState>();
    let games = parse_games(state.fetch_rows("gamelist", &GAME_COLUMNS, &[id], Priority::User)?)?;
    let game = games.first().ok_or("Game no longer exists")?;
    let mut connection = database(app)?;
    let brands = if let Some(brand_id) = game.brand_id {
        let brands = parse_brands(state.fetch_rows(
            "brandlist",
            &BRAND_COLUMNS,
            &[brand_id],
            Priority::User,
        )?)?;
        if brands.len() != 1 {
            return Err("Referenced brand not found".into());
        }
        brands
    } else {
        Vec::new()
    };
    let result = finish_link(
        || {
            commit_games_with_thumbnails(
                app,
                &mut connection,
                std::slice::from_ref(game),
                &brands,
                Some((game_id, id)),
            )
        },
        game.fields[11].clone(),
        |vndb_id| crate::vndb::update(app, vec![vndb_id], |_, _| Ok(())),
    )?;
    if matches!(result, LinkVndbResult::Success | LinkVndbResult::Failed) {
        return Ok(result);
    }
    match crate::vndb::find_missing_ids(app, &connection, Some(id)) {
        Ok(0) => Ok(result),
        Ok(_) => Ok(LinkVndbResult::Success),
        Err(error) => {
            eprintln!("Failed to find the VNDB ID after linking: {error}");
            Ok(LinkVndbResult::Failed)
        }
    }
}

fn finish_link(
    commit: impl FnOnce() -> Result<(), String>,
    vndb_id: Option<String>,
    fetch: impl FnOnce(String) -> Result<Counts, String>,
) -> Result<LinkVndbResult, String> {
    commit()?;
    let Some(vndb_id) = vndb_id else {
        return Ok(LinkVndbResult::NoId);
    };
    match fetch(vndb_id) {
        Ok(counts) if counts.invalid > 0 => Ok(LinkVndbResult::InvalidId),
        Ok(counts) if counts.failed > 0 || counts.unprocessed > 0 => Ok(LinkVndbResult::Failed),
        Ok(counts) if counts.missing > 0 => Ok(LinkVndbResult::NotFound),
        Ok(_) => Ok(LinkVndbResult::Success),
        Err(error) => {
            eprintln!("Failed to save VNDB information after linking: {error}");
            Ok(LinkVndbResult::Failed)
        }
    }
}

/// Links a game as linking it by hand does, for a game registered from another PC, whose
/// ErogameScape entry this PC may not have yet.
pub(crate) fn link_registered_game(
    app: &tauri::AppHandle,
    game_id: &str,
    id: i64,
) -> Result<(), String> {
    let state = app.state::<ErogamescapeState>();
    let _operation = state.coordinator.begin_operation()?;
    link_game(app, game_id, id).map(|_| ())
}

#[tauri::command]
pub(crate) async fn link_erogamescape(
    app: tauri::AppHandle,
    game_id: String,
    id: i64,
) -> Result<LinkVndbResult, String> {
    let state = app.state::<ErogamescapeState>();
    let _operation = state.coordinator.begin_operation()?;
    let task_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || link_game(&task_app, &game_id, id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| {
            eprintln!("Failed to link ErogameScape: {e}");
            if e == CHALLENGE_ERROR {
                e
            } else {
                "link_failed".to_owned()
            }
        })
}

fn update_all(app: &tauri::AppHandle) -> Result<(), String> {
    let state = app.state::<ErogamescapeState>();
    let path = crate::games::storage::database_path(app).map_err(|e| e.to_string())?;
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(());
    }
    let mut connection = database(app)?;
    // VNDB is updated even when ErogameScape cannot be reached, as from outside Japan.
    let erogamescape = update_batches(
        &mut connection,
        |table, columns, ids| state.fetch_rows(table, columns, ids, Priority::Background),
        |connection, games, brands| {
            commit_games_with_thumbnails(app, connection, games, brands, None)
        },
        |stage, counts, total| state.coordinator.progress(stage, counts, total),
    );
    if let Err(error) = &erogamescape {
        eprintln!("Failed to update ErogameScape information: {error}");
    }
    let ids = crate::vndb::all_ids(&connection)?;
    let waiting = Counts {
        unprocessed: ids.len(),
        ..Counts::default()
    };
    state.coordinator.progress("vndb", waiting, ids.len())?;
    let counts = crate::vndb::update(app, ids, |counts, total| {
        state.coordinator.progress("vndb", counts, total)
    })?;
    if counts.failed == 0 && counts.unprocessed == 0 {
        crate::vndb::find_missing_ids(app, &connection, None)?;
    }
    if counts.invalid > 0 || counts.failed > 0 || counts.unprocessed > 0 {
        return Err("VNDB information could not be fully updated".into());
    }
    erogamescape
}

fn update_batches(
    connection: &mut Connection,
    mut fetch: impl FnMut(&str, &[&str], &[i64]) -> Result<Vec<Vec<String>>, String>,
    mut commit_games: impl FnMut(&mut Connection, &[RemoteGame], &[Brand]) -> Result<(), String>,
    mut progress: impl FnMut(&'static str, Counts, usize) -> Result<(), String>,
) -> Result<(), String> {
    let game_ids = read_ids(connection, "erogamescape_games", "erogamescape_game_id")?;
    let brand_ids = read_ids(connection, "erogamescape_brands", "erogamescape_brand_id")?;
    let games = update_stage("games", &game_ids, &mut progress, |ids| {
        let games = parse_games(fetch("gamelist", &GAME_COLUMNS, ids)?)?;
        let missing = missing_brand_ids(connection, &games)?;
        let brands = if missing.is_empty() {
            Vec::new()
        } else {
            let brands = parse_brands(fetch("brandlist", &BRAND_COLUMNS, &missing)?)?;
            if brands.len() != missing.len() {
                return Err("Referenced brand not found".into());
            }
            brands
        };
        commit_games(connection, &games, &brands)?;
        Ok(games.len())
    });
    if let Err(error) = games {
        let skipped = Counts {
            unprocessed: brand_ids.len(),
            ..Counts::default()
        };
        progress("brands", skipped, brand_ids.len())?;
        return Err(error);
    }
    update_stage("brands", &brand_ids, &mut progress, |ids| {
        let brands = parse_brands(fetch("brandlist", &BRAND_COLUMNS, ids)?)?;
        let transaction = connection.transaction().map_err(|e| e.to_string())?;
        for brand in &brands {
            save_brand(&transaction, brand)?;
        }
        transaction.commit().map_err(|e| e.to_string())?;
        Ok(brands.len())
    })
}

/// Updates the entries in batches and stops at the first failure. `update` returns how many of
/// the batch ErogameScape has.
fn update_stage(
    stage: &'static str,
    ids: &[i64],
    progress: &mut impl FnMut(&'static str, Counts, usize) -> Result<(), String>,
    mut update: impl FnMut(&[i64]) -> Result<usize, String>,
) -> Result<(), String> {
    let mut counts = Counts::default();
    progress(stage, counts, ids.len())?;
    for batch in ids.chunks(BATCH_SIZE) {
        match update(batch) {
            Ok(found) => {
                counts.found += found;
                counts.missing += batch.len().saturating_sub(found);
            }
            Err(error) => {
                counts.failed += batch.len();
                counts.unprocessed = ids.len() - counts.completed();
                progress(stage, counts, ids.len())?;
                return Err(error);
            }
        }
        progress(stage, counts, ids.len())?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn update_erogamescape(
    app: tauri::AppHandle,
    generation: u64,
) -> Result<(), String> {
    let state = app.state::<ErogamescapeState>();
    state.coordinator.begin_update(generation)?;
    let task_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = task_app.state::<ErogamescapeState>();
        struct Completion<'a>(&'a crate::bulk_update::Coordinator, bool);
        impl Drop for Completion<'_> {
            fn drop(&mut self) {
                if self.1 {
                    if let Err(error) = self.0.finish_update(false) {
                        eprintln!("Failed to record update failure: {error}");
                    }
                }
            }
        }
        let mut completion = Completion(&state.coordinator, true);
        let result = update_all(&task_app);
        state.coordinator.finish_update(result.is_ok())?;
        completion.1 = false;
        notify_game_titles_changed(&task_app);
        result
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|e| {
        eprintln!("ErogameScape update failed: {e}");
        e
    })
}

#[tauri::command]
pub(crate) fn resolve_erogamescape_update_start(
    state: State<'_, ErogamescapeState>,
    generation: u64,
) -> Result<bool, String> {
    state.coordinator.resolve_update_start(generation)
}

#[tauri::command]
pub(crate) fn get_erogamescape_update_status(
    state: State<'_, ErogamescapeState>,
    vndb: State<'_, crate::vndb::VndbState>,
) -> Result<crate::bulk_update::UpdateStatus, String> {
    let mut status = state.coordinator.status()?;
    status.vndb_waiting = vndb.is_waiting();
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_needs_forbidden_status_and_cloudflare_header() {
        let mut headers = reqwest::header::HeaderMap::new();
        assert!(!is_challenge(reqwest::StatusCode::FORBIDDEN, &headers));
        headers.insert("cf-mitigated", "challenge".parse().unwrap());
        assert!(is_challenge(reqwest::StatusCode::FORBIDDEN, &headers));
        assert!(!is_challenge(reqwest::StatusCode::OK, &headers));
        headers.insert("cf-mitigated", "block".parse().unwrap());
        assert!(!is_challenge(reqwest::StatusCode::FORBIDDEN, &headers));
    }

    fn test_database() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .pragma_update(None, "foreign_keys", true)
            .unwrap();
        connection
            .execute_batch("CREATE TABLE games (game_id TEXT PRIMARY KEY NOT NULL); INSERT INTO games VALUES ('local');")
            .unwrap();
        connection
            .execute_batch(crate::games::storage::EROGAMESCAPE_SCHEMA)
            .unwrap();
        connection
            .execute_batch(crate::games::storage::EROGAMESCAPE_PLAYTIME_SCHEMA)
            .unwrap();
        connection
    }

    #[test]
    fn link_is_kept_when_vndb_fetch_fails() {
        let connection = test_database();
        connection
            .execute(
                "INSERT INTO erogamescape_games (erogamescape_game_id) VALUES (5)",
                [],
            )
            .unwrap();
        let result = finish_link(
            || {
                connection
                    .execute(
                        "INSERT INTO game_erogamescape_links VALUES ('local', 5)",
                        [],
                    )
                    .map_err(|error| error.to_string())?;
                Ok(())
            },
            Some("v1".into()),
            |_| Err("VNDB unavailable".into()),
        )
        .unwrap();
        assert_eq!(result, LinkVndbResult::Failed);
        assert_eq!(connection.query_row("SELECT erogamescape_game_id FROM game_erogamescape_links WHERE game_id = 'local'", [], |row| row.get::<_, i64>(0)).unwrap(), 5);
    }

    #[test]
    fn search_title_uses_link_user_registered_then_latest_without_placeholder() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(
            "CREATE TABLE games (game_id TEXT, user_title TEXT, registered_window_title TEXT, latest_window_title TEXT);
             CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER, game_name TEXT, erogamescape_brand_id INTEGER, release_date TEXT, model TEXT, erogame INTEGER);
             CREATE TABLE erogamescape_brands (erogamescape_brand_id INTEGER, brand_name TEXT);
             CREATE TABLE game_erogamescape_links (game_id TEXT, erogamescape_game_id INTEGER);
             INSERT INTO games VALUES ('local', ' User ', ' Registered Ver1.02 ', ' Latest ');
             INSERT INTO erogamescape_games VALUES (1, '　Linked (Edition)　', 2, '2020-01-02', 'PC', 0);
             INSERT INTO erogamescape_brands VALUES (2, 'Brand');
             INSERT INTO game_erogamescape_links VALUES ('local', 1);",
        ).unwrap();
        let info = read_link_info(&connection, "local").unwrap();
        assert_eq!(info.linked_brand.as_deref(), Some("Brand"));
        assert_eq!(info.linked_release_date.as_deref(), Some("2020-01-02"));
        assert_eq!(info.linked_model.as_deref(), Some("PC"));
        assert_eq!(info.linked_erogame, Some(false));
        assert_eq!(
            read_link_info(&connection, "local").unwrap().search_title,
            "Linked (Edition)"
        );
        connection
            .execute("UPDATE erogamescape_games SET game_name = '　'", [])
            .unwrap();
        assert_eq!(
            read_link_info(&connection, "local").unwrap().search_title,
            "User"
        );
        connection
            .execute("UPDATE games SET user_title = '　'", [])
            .unwrap();
        assert_eq!(
            read_link_info(&connection, "local").unwrap().search_title,
            "Registered"
        );
        connection
            .execute("UPDATE games SET registered_window_title = '　'", [])
            .unwrap();
        assert_eq!(
            read_link_info(&connection, "local").unwrap().search_title,
            "Latest"
        );
        connection
            .execute("UPDATE games SET latest_window_title = '　'", [])
            .unwrap();
        assert_eq!(
            read_link_info(&connection, "local").unwrap().search_title,
            ""
        );
        connection
            .execute(
                "DELETE FROM game_erogamescape_links WHERE game_id = 'local'",
                [],
            )
            .unwrap();
        let unlinked = read_link_info(&connection, "local").unwrap();
        assert_eq!(unlinked.linked_id, None);
        assert_eq!(unlinked.linked_brand, None);
        assert_eq!(unlinked.linked_erogame, None);
        assert_eq!(
            read_link_info(&connection, "missing").err().as_deref(),
            Some("not_found")
        );
    }

    #[test]
    #[ignore = "requires ErogameScape network access"]
    fn live_search_and_sql_results_are_readable() {
        let state = ErogamescapeState {
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap(),
            gate: RequestGate::default(),
            coordinator: crate::bulk_update::Coordinator::default(),
        };
        let mut url = Url::parse(BASE).unwrap().join("kensaku.php").unwrap();
        url.query_pairs_mut()
            .append_pair("category", "game")
            .append_pair("word_category", "name")
            .append_pair("word", "CLANNAD")
            .append_pair("mode", "normal");
        let search = state
            .request(url, Method::GET, None, Priority::User)
            .unwrap();
        let results = parse_search(&search, "CLANNAD").unwrap();
        assert!(
            results
                .iter()
                .any(|game| game.label.as_deref() == Some("(PS4)"))
        );
        assert!(
            results
                .iter()
                .any(|game| game.label.as_deref() == Some("(非18禁)"))
        );
        let games = parse_games(
            state
                .fetch_rows("gamelist", &GAME_COLUMNS, &[3454], Priority::User)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].fields[0].as_deref(), Some("CLANNAD"));
        assert_eq!(games[0].model.as_deref(), Some("PC"));
        assert_eq!(games[0].erogame, Some(false));
        assert!(games[0].median_playtime_hours.is_some());
        let brands = parse_brands(
            state
                .fetch_rows(
                    "brandlist",
                    &BRAND_COLUMNS,
                    &[games[0].brand_id.unwrap()],
                    Priority::User,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(brands.len(), 1);
    }

    #[test]
    fn search_distinguishes_empty_results_from_invalid_html() {
        assert!(
            parse_search(
                "<div id='result'><p>該当するゲームがありませんでした。</p></div>",
                "example"
            )
            .unwrap()
            .is_empty()
        );
        assert!(parse_search("<div id='result'></div>", "example").is_err());
        assert!(
            parse_search("<div id='result'><h2>記号文字だけの検索は出来ません。</h2><p>該当するゲームがありませんでした。</p></div>", "!!!").is_err()
        );
        for query in [
            "記号文字だけの検索は出来ません。",
            "確認用記号文字だけの検索は出来ません。テスト",
        ] {
            let html = format!(
                "<div id='result'><h2>検索結果 game : name : normal : {query}</h2><p>該当するゲームがありませんでした。</p></div>"
            );
            assert!(parse_search(&html, query).unwrap().is_empty());
        }
        let html = r#"<div id="result"><table>
            <tr><th>1</th><th>2</th><th>3</th><th>4</th><th>5</th><th>6</th></tr>
            <tr><td><a href="game.php?game=123#ad">A &amp; B</a></td><td>Brand</td>
                <td>2020-01-02</td><td></td><td></td><td></td></tr>
            </table></div>"#;
        let games = parse_search(html, "A").unwrap();
        assert_eq!(games[0].id, 123);
        assert_eq!(games[0].title, "A & B");
        assert_eq!(games[0].brand, "Brand");
        assert_eq!(games[0].release_date, "2020-01-02");
    }

    #[test]
    fn search_accepts_before_game_links_and_rejects_invalid_urls() {
        let html = r#"<div id="result"><table>
            <tr><th>1</th><th>2</th><th>3</th><th>4</th><th>5</th><th>6</th></tr>
            <tr><td><a href="game.php?game=123#ad">Released</a></td><td>Brand A</td>
                <td>2020-01-02</td><td></td><td></td><td></td></tr>
            <tr><td><a href="before_game.php?game=456#ad">Upcoming</a></td><td>Brand B</td>
                <td>2030-01-02</td><td></td><td></td><td></td></tr>
            </table></div>"#;
        let games = parse_search(html, "game").unwrap();
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].id, 123);
        assert_eq!(games[1].id, 456);
        assert_eq!(games[1].title, "Upcoming");
        assert_eq!(games[1].brand, "Brand B");
        assert_eq!(games[1].release_date, "2030-01-02");

        for invalid in [
            "other_game.php?game=456",
            "before_game.php",
            "before_game.php?game=0",
            "before_game.php?game=invalid",
        ] {
            let invalid_html = html.replace("before_game.php?game=456#ad", invalid);
            assert!(parse_search(&invalid_html, "game").is_err(), "{invalid}");
        }
    }

    #[test]
    fn search_extracts_game_labels_without_tooltip_text() {
        let html = r#"<div id="result"><table>
            <tr><th>1</th><th>2</th><th>3</th><th>4</th><th>5</th><th>6</th></tr>
            <tr><td><a href="game.php?game=1">Title (Edition)</a>
                <span style="font-weight:bold;">(PS5)</span><div class="tooltip"><span>OHP</span></div></td>
                <td>Brand</td><td>2020-01-02</td><td></td><td></td><td></td></tr>
            <tr><td><a href="before_game.php?game=2">Title</a><span class="bold">(非18禁)</span></td>
                <td>Brand</td><td>2020-01-02</td><td></td><td></td><td></td></tr>
            <tr><td><a href="game.php?game=3">Title</a><div class="tooltip"><span>(PS4)</span></div><span>(Other)</span></td>
                <td>Brand</td><td>2020-01-02</td><td></td><td></td><td></td></tr>
            </table></div>"#;
        let games = parse_search(html, "Title").unwrap();
        assert_eq!(games[0].title, "Title (Edition)");
        assert_eq!(games[0].label.as_deref(), Some("(PS5)"));
        assert_eq!(games[1].label.as_deref(), Some("(非18禁)"));
        assert_eq!(games[2].label, None);
    }

    #[test]
    fn sql_result_requires_sentinel_and_exact_columns() {
        let empty = "<div id='query_result_main'><table><tr><th>id</th><th>brandname</th><th>brandfurigana</th><th>kind</th></tr><tr><td>0</td><td></td><td></td><td></td></tr></table></div>";
        assert!(parse_sql(empty, &BRAND_COLUMNS, &[5]).unwrap().is_empty());
        assert!(
            parse_sql(
                empty.replace("<td>0</td>", "<td>5</td>").as_str(),
                &BRAND_COLUMNS,
                &[5]
            )
            .is_err()
        );
        assert!(
            parse_sql(
                empty.replace("brandname", "wrong").as_str(),
                &BRAND_COLUMNS,
                &[5]
            )
            .is_err()
        );
        assert!(parse_sql("<div id='query_result_main'></div>", &BRAND_COLUMNS, &[5]).is_err());
    }

    #[test]
    fn sql_rows_reject_unknown_and_duplicate_ids() {
        let row = "<tr><td>5</td><td>QnJhbmQ=</td><td></td><td>Q0lSQ0xF</td></tr>";
        let header = "<div id='query_result_main'><table><tr><th>id</th><th>brandname</th><th>brandfurigana</th><th>kind</th></tr>";
        let sentinel = "<tr><td>0</td><td></td><td></td><td></td></tr></table></div>";
        let parsed = parse_sql(&format!("{header}{row}{sentinel}"), &BRAND_COLUMNS, &[5]).unwrap();
        assert_eq!(parsed[0][1], "Brand");
        assert_eq!(parsed[0][3], "CIRCLE");
        assert!(
            parse_sql(
                &format!("{header}{row}{row}{sentinel}"),
                &BRAND_COLUMNS,
                &[5]
            )
            .is_err()
        );
        let sentinel_row = "<tr><td>0</td><td></td><td></td><td></td></tr>";
        assert!(
            parse_sql(
                &format!("{header}{sentinel_row}{row}</table></div>"),
                &BRAND_COLUMNS,
                &[5]
            )
            .is_err()
        );
        assert!(
            parse_sql(
                &format!("{header}{sentinel_row}<tr><td>5</td><td>QnJhbmQ=</td><td></td><td>"),
                &BRAND_COLUMNS,
                &[5]
            )
            .is_err()
        );
        assert!(
            parse_sql(
                &format!("{header}<tr><td>5</td><td>QnJhbmQ=</td><td></td><td>"),
                &BRAND_COLUMNS,
                &[5]
            )
            .is_err()
        );
        assert!(parse_sql(&format!("{header}{row}{sentinel}"), &BRAND_COLUMNS, &[6]).is_err());
        assert!(
            parse_sql(
                &format!("{header}{}{sentinel}", row.replace("QnJhbmQ=", "!")),
                &BRAND_COLUMNS,
                &[5]
            )
            .is_err()
        );
    }

    #[test]
    fn unknown_release_date_and_empty_fields_are_null() {
        let mut row = vec![String::new(); GAME_COLUMNS.len()];
        row[0] = "5".into();
        row[1] = "10".into();
        row[2] = "Game".into();
        row[4] = "2050-01-01".into();
        let game = parse_games(vec![row.clone()]).unwrap().remove(0);
        assert_eq!(game.brand_id, Some(10));
        assert_eq!(game.fields[0].as_deref(), Some("Game"));
        assert_eq!(game.fields[1], None);
        assert_eq!(game.fields[2], None);
        row[4] = "2050-01-02".into();
        assert_eq!(
            parse_games(vec![row.clone()]).unwrap()[0].fields[2].as_deref(),
            Some("2050-01-02")
        );
        row[4] = "invalid".into();
        assert!(parse_games(vec![row]).is_err());
    }

    #[test]
    fn game_model_and_erogame_are_saved_and_updated() {
        let connection = test_database();
        let mut row = vec![String::new(); GAME_COLUMNS.len()];
        row[0] = "5".into();
        for (model, erogame, expected) in [
            ("PS5", "true", (Some("PS5"), Some(true))),
            ("PC", "false", (Some("PC"), Some(false))),
            ("", "", (None, None)),
        ] {
            row[14] = model.into();
            row[15] = erogame.into();
            let game = parse_games(vec![row.clone()]).unwrap().remove(0);
            save_game(&connection, &game).unwrap();
            let stored: (Option<String>, Option<bool>) = connection
                .query_row(
                    "SELECT model, erogame FROM erogamescape_games WHERE erogamescape_game_id = 5",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!((stored.0.as_deref(), stored.1), expected);
        }
    }

    #[test]
    fn median_playtime_is_saved_and_zero_is_unknown() {
        let connection = test_database();
        let mut row = vec![String::new(); GAME_COLUMNS.len()];
        row[0] = "5".into();
        for (value, expected) in [("15", Some(15)), ("0", None), ("", None)] {
            row[16] = value.into();
            let game = parse_games(vec![row.clone()]).unwrap().remove(0);
            save_game(&connection, &game).unwrap();
            let stored: Option<u32> = connection
                .query_row(
                    "SELECT median_playtime_hours FROM erogamescape_games",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(stored, expected);
        }
        row[16] = "invalid".into();
        assert!(parse_games(vec![row]).is_err());
    }

    #[test]
    fn invalid_erogame_rejects_batch_without_overwriting_saved_data() {
        let mut connection = test_database();
        connection
            .execute_batch(
                "INSERT INTO erogamescape_games (erogamescape_game_id, model, erogame)
             VALUES (1, 'PC', 0), (2, 'PS4', 1);",
            )
            .unwrap();
        let result = update_batches(
            &mut connection,
            |_, _, _| {
                let mut first = vec![String::new(); GAME_COLUMNS.len()];
                first[0] = "1".into();
                first[14] = "PS5".into();
                first[15] = "true".into();
                let mut second = first.clone();
                second[0] = "2".into();
                second[15] = "invalid".into();
                Ok(vec![first, second])
            },
            |connection, games, brands| {
                commit_game_changes(connection, games, brands, None, |_| Ok(())).map(|_| ())
            },
            |_, _, _| Ok(()),
        );
        assert_eq!(result, Err("Invalid erogame value".into()));
        for (id, expected) in [(1, ("PC", false)), (2, ("PS4", true))] {
            let stored: (String, bool) = connection
                .query_row(
                    "SELECT model, erogame FROM erogamescape_games WHERE erogamescape_game_id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!((stored.0.as_str(), stored.1), expected);
        }
    }

    #[test]
    fn vndb_id_stays_until_erogamescape_has_one() {
        let connection = test_database();
        let mut row = vec![String::new(); GAME_COLUMNS.len()];
        row[0] = "5".into();
        for (id, expected) in [("v1", "v1"), ("", "v1"), ("v2", "v2")] {
            row[13] = id.into();
            let game = parse_games(vec![row.clone()]).unwrap().remove(0);
            save_game(&connection, &game).unwrap();
            let stored: String = connection
                .query_row("SELECT vndb_id FROM erogamescape_games", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(stored, expected);
        }
    }

    #[test]
    fn booth_id_zero_is_saved_as_null_and_other_ids_are_preserved() {
        let connection = test_database();
        let mut row = vec![String::new(); GAME_COLUMNS.len()];
        row[0] = "5".into();
        row[12] = "0".into();
        let game = parse_games(vec![row.clone()]).unwrap().remove(0);
        save_game(&connection, &game).unwrap();
        let stored: Option<String> = connection
            .query_row(
                "SELECT booth_id FROM erogamescape_games WHERE erogamescape_game_id = 5",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, None);

        row[12] = "5140322".into();
        let game = parse_games(vec![row]).unwrap().remove(0);
        save_game(&connection, &game).unwrap();
        let stored: Option<String> = connection
            .query_row(
                "SELECT booth_id FROM erogamescape_games WHERE erogamescape_game_id = 5",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored.as_deref(), Some("5140322"));
    }

    #[test]
    fn sql_builder_rejects_invalid_ids_and_keeps_sentinel() {
        assert!(sql_for_ids("gamelist", &GAME_COLUMNS, &[0]).is_err());
        assert!(sql_for_ids("gamelist", &GAME_COLUMNS, &[]).is_err());
        assert!(sql_for_ids("gamelist", &GAME_COLUMNS, &vec![1; BATCH_SIZE + 1]).is_err());
        let sql = sql_for_ids("gamelist", &GAME_COLUMNS, &[5, 6]).unwrap();
        assert!(sql.contains("WHERE id IN (5,6) UNION ALL SELECT '0' AS id"));
        assert!(sql.ends_with("ORDER BY CASE WHEN id = '0' THEN 1 ELSE 0 END"));
    }

    #[test]
    fn game_and_new_brand_are_atomic_and_unlink_preserves_cached_records() {
        let mut connection = test_database();
        let brand = Brand {
            id: 2,
            name: Some("New".into()),
            furigana: None,
            kind: None,
        };
        let mut row = vec![String::new(); GAME_COLUMNS.len()];
        row[0] = "5".into();
        row[1] = "2".into();
        row[2] = "Game".into();
        let game = parse_games(vec![row]).unwrap().remove(0);

        {
            let tx = connection.transaction().unwrap();
            save_brand(&tx, &brand).unwrap();
            let mut invalid_game = game.clone();
            invalid_game.brand_id = Some(999);
            assert!(save_game(&tx, &invalid_game).is_err());
        }
        assert_eq!(
            read_ids(&connection, "erogamescape_games", "erogamescape_game_id")
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            read_ids(&connection, "erogamescape_brands", "erogamescape_brand_id")
                .unwrap()
                .len(),
            0
        );
        {
            let tx = connection.transaction().unwrap();
            save_brand(&tx, &brand).unwrap();
            save_game(&tx, &game).unwrap();
            tx.execute(
                "INSERT INTO game_erogamescape_links VALUES ('local', 5)",
                [],
            )
            .unwrap();
            tx.commit().unwrap();
        }
        assert_eq!(
            unlink_game(&connection, "local", 6),
            Err("link_changed".into())
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT erogamescape_game_id FROM game_erogamescape_links WHERE game_id = 'local'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap(),
            5
        );
        unlink_game(&connection, "local", 5).unwrap();
        assert_eq!(
            unlink_game(&connection, "local", 5),
            Err("link_changed".into())
        );
        assert_eq!(
            read_ids(&connection, "erogamescape_games", "erogamescape_game_id").unwrap(),
            vec![5]
        );
        assert_eq!(
            read_ids(&connection, "erogamescape_brands", "erogamescape_brand_id").unwrap(),
            vec![2]
        );
    }

    #[test]
    fn image_metadata_changes_invalidate_all_linked_games_and_link_target() {
        let mut connection = test_database();
        connection.execute_batch(
            "INSERT INTO games VALUES ('second'), ('target'), ('other');
             INSERT INTO erogamescape_games (erogamescape_game_id, fanza_id) VALUES (5, 'old'), (6, 'other');
             INSERT INTO game_erogamescape_links VALUES ('local', 5), ('second', 5), ('other', 6);",
        ).unwrap();
        let mut row = vec![String::new(); GAME_COLUMNS.len()];
        row[0] = "5".into();
        row[9] = "old".into();
        row[2] = "new title".into();
        let unchanged = parse_games(vec![row.clone()]).unwrap();
        let affected =
            commit_game_changes(&mut connection, &unchanged, &[], None, |_| Ok(())).unwrap();
        assert!(affected.is_empty());

        row[9] = "new".into();
        let changed = parse_games(vec![row]).unwrap();
        let result =
            commit_game_changes(&mut connection, &changed, &[], Some(("target", 5)), |ids| {
                assert_eq!(
                    ids,
                    &HashSet::from(["local".into(), "second".into(), "target".into()])
                );
                Err("cache failure".into())
            });
        assert_eq!(result, Err("cache failure".into()));
        assert_eq!(
            connection
                .query_row(
                    "SELECT fanza_id FROM erogamescape_games WHERE erogamescape_game_id = 5",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .unwrap(),
            "old"
        );
        let affected =
            commit_game_changes(&mut connection, &changed, &[], Some(("target", 5)), |_| {
                Ok(())
            })
            .unwrap();
        assert_eq!(
            affected,
            HashSet::from(["local".into(), "second".into(), "target".into()])
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT fanza_id FROM erogamescape_games WHERE erogamescape_game_id = 5",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .unwrap(),
            "new"
        );
    }

    #[test]
    fn update_keeps_successful_batch_and_stops_after_failure() {
        let mut connection = test_database();
        {
            let tx = connection.transaction().unwrap();
            for id in 1..=1001 {
                tx.execute(
                        "INSERT INTO erogamescape_games (erogamescape_game_id, game_name, model, erogame)
                         VALUES (?1, 'old', 'PC', 0)",
                        [id],
                    ).unwrap();
            }
            tx.execute(
                "INSERT INTO erogamescape_brands (erogamescape_brand_id) VALUES (10)",
                [],
            )
            .unwrap();
            tx.commit().unwrap();
        }
        let mut calls = Vec::new();
        let mut progress = Vec::new();
        let result = update_batches(
            &mut connection,
            |table, _, ids| {
                calls.push((table.to_owned(), ids.len()));
                if calls.len() == 2 {
                    return Err("failed".into());
                }
                let mut row = vec![String::new(); GAME_COLUMNS.len()];
                row[0] = ids[0].to_string();
                row[2] = "updated".into();
                row[14] = "PS5".into();
                row[15] = "true".into();
                Ok(vec![row])
            },
            |connection, games, brands| {
                commit_game_changes(connection, games, brands, None, |_| Ok(())).map(|_| ())
            },
            |stage, counts, total| {
                progress.push((stage, counts, total));
                Ok(())
            },
        );
        assert_eq!(result, Err("failed".into()));
        assert_eq!(calls, [("gamelist".into(), 1000), ("gamelist".into(), 1)]);
        let after_first = Counts {
            found: 1,
            missing: 999,
            ..Counts::default()
        };
        let after_failure = Counts {
            failed: 1,
            ..after_first
        };
        let skipped_brands = Counts {
            unprocessed: 1,
            ..Counts::default()
        };
        assert_eq!(
            progress,
            [
                ("games", Counts::default(), 1001),
                ("games", after_first, 1001),
                ("games", after_failure, 1001),
                ("brands", skipped_brands, 1),
            ]
        );
        for (id, expected) in [
            (1, ("updated", "PS5", true)),
            (2, ("old", "PC", false)),
            (1001, ("old", "PC", false)),
        ] {
            let stored: (String, String, bool) = connection
                .query_row(
                    "SELECT game_name, model, erogame FROM erogamescape_games WHERE erogamescape_game_id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!((stored.0.as_str(), stored.1.as_str(), stored.2), expected);
        }
    }

    #[test]
    fn failed_new_brand_fetch_does_not_save_partial_batch() {
        let mut connection = test_database();
        connection.execute(
                "INSERT INTO erogamescape_games (erogamescape_game_id, game_name) VALUES (1, 'old')",
                [],
            ).unwrap();
        let mut calls = 0;
        let result = update_batches(
            &mut connection,
            |_, _, _| {
                calls += 1;
                if calls == 2 {
                    return Err("brand fetch failed".into());
                }
                let mut row = vec![String::new(); GAME_COLUMNS.len()];
                row[0] = "1".into();
                row[1] = "2".into();
                row[2] = "updated".into();
                Ok(vec![row])
            },
            |connection, games, brands| {
                commit_game_changes(connection, games, brands, None, |_| Ok(())).map(|_| ())
            },
            |_, _, _| Ok(()),
        );
        assert_eq!(result, Err("brand fetch failed".into()));
        assert_eq!(calls, 2);
        assert_eq!(
            connection
                .query_row(
                    "SELECT game_name FROM erogamescape_games WHERE erogamescape_game_id = 1",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            "old"
        );
        assert!(
            read_ids(&connection, "erogamescape_brands", "erogamescape_brand_id")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn update_fetches_new_brand_and_updates_unlinked_cached_records() {
        let mut connection = test_database();
        connection.execute_batch(
                "INSERT INTO erogamescape_brands (erogamescape_brand_id, brand_name) VALUES (10, 'old');
                 INSERT INTO erogamescape_games (erogamescape_game_id, erogamescape_brand_id, game_name) VALUES (1, 10, 'old');",
            ).unwrap();
        let mut calls = Vec::new();
        update_batches(
            &mut connection,
            |table, _, ids| {
                calls.push((table.to_owned(), ids.to_vec()));
                if table == "gamelist" {
                    let mut row = vec![String::new(); GAME_COLUMNS.len()];
                    row[0] = "1".into();
                    row[1] = "20".into();
                    row[2] = "updated".into();
                    Ok(vec![row])
                } else {
                    Ok(vec![vec![
                        ids[0].to_string(),
                        "brand".into(),
                        String::new(),
                        "CIRCLE".into(),
                    ]])
                }
            },
            |connection, games, brands| {
                commit_game_changes(connection, games, brands, None, |_| Ok(())).map(|_| ())
            },
            |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(
            calls,
            [
                ("gamelist".into(), vec![1]),
                ("brandlist".into(), vec![20]),
                ("brandlist".into(), vec![10])
            ]
        );
        assert_eq!(
                connection.query_row("SELECT erogamescape_brand_id FROM erogamescape_games WHERE erogamescape_game_id = 1", [], |row| row.get::<_, i64>(0)).unwrap(),
                20
            );
        assert_eq!(
            connection
                .query_row(
                    "SELECT COUNT(*) FROM erogamescape_brands WHERE brand_name = 'brand'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            2
        );
    }
    #[test]
    fn waiting_user_is_prioritized_over_background() {
        let gate = Arc::new(RequestGate::default());
        let host = Arc::new(HostGate::default());
        host.state.lock().unwrap().active = true;
        gate.hosts
            .lock()
            .unwrap()
            .insert("test".into(), Arc::clone(&host));
        let (sender, receiver) = std::sync::mpsc::channel();
        let background = {
            let gate = Arc::clone(&gate);
            let sender = sender.clone();
            std::thread::spawn(move || {
                gate.run("test", Priority::Background, || {
                    sender.send("background").unwrap();
                    Ok(())
                })
            })
        };
        let user = {
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                gate.run("test", Priority::User, || {
                    sender.send("user").unwrap();
                    Ok(())
                })
            })
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let mut state = host.state.lock().unwrap();
            if state.waiting_users > 0 {
                state.active = false;
                host.changed.notify_all();
                break;
            }
            drop(state);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(2)).unwrap(),
            "user"
        );
        assert_eq!(user.join().unwrap(), Ok(()));
        host.state.lock().unwrap().last = None;
        host.changed.notify_all();
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(2)).unwrap(),
            "background"
        );
        assert_eq!(background.join().unwrap(), Ok(()));
    }

    #[test]
    fn request_intervals_use_the_longer_operation_type() {
        for (previous, next, interval) in [
            (Priority::User, Priority::User, Duration::from_secs(2)),
            (Priority::User, Priority::Background, Duration::from_secs(5)),
            (Priority::Background, Priority::User, Duration::from_secs(5)),
            (
                Priority::Background,
                Priority::Background,
                Duration::from_secs(5),
            ),
        ] {
            let gate = RequestGate::default();
            let host = Arc::new(HostGate::default());
            host.state.lock().unwrap().last = Some((
                Instant::now() - interval + Duration::from_millis(150),
                previous,
            ));
            gate.hosts.lock().unwrap().insert("test".into(), host);
            let start = Instant::now();
            gate.run("test", next, || Ok(())).unwrap();
            assert!(start.elapsed() >= Duration::from_millis(120));
        }
    }
}
