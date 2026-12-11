use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use rusqlite::{Connection, params};
use serde::Deserialize;
use tauri::Manager;

const API_URL: &str = "https://api.vndb.org/kana/vn";
const FIELDS: &str =
    "title,alttitle,aliases,titles{lang,title},released,image.url,developers{id,name,original}";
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
    image: Option<VnImage>,
    developers: Vec<Producer>,
}

#[derive(Debug, Deserialize)]
struct VnTitle {
    lang: String,
    title: String,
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

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) found: usize,
    pub(crate) missing: usize,
    pub(crate) invalid: usize,
    pub(crate) failed: usize,
    pub(crate) unprocessed: usize,
}

impl Counts {
    fn completed(self) -> usize {
        self.found + self.missing + self.invalid + self.failed + self.unprocessed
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

fn parse_response(body: &[u8], ids: &[String]) -> Result<(bool, Vec<Vn>), String> {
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
    let requested: HashSet<_> = ids.iter().map(String::as_str).collect();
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
            "image",
            "developers",
        ]
        .iter()
        .all(|key| fields.contains_key(*key))
        {
            return Err("Missing VNDB result field".into());
        }
        let game: Vn = serde_json::from_value(result.clone()).map_err(|e| e.to_string())?;
        if !requested.contains(game.id.as_str()) || !seen.insert(game.id.clone()) {
            return Err("Unexpected or duplicate VNDB ID".into());
        }
        games.push(game);
    }
    Ok((more, games))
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
        })
        .to_string();

        for attempt in 0..3 {
            self.wait_for_request(gate)?;
            let response = self
                .client
                .post(api_url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.clone())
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
            return parse_response(&bytes, ids).map_err(FetchError::Other);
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
                 cover_url, developer_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET title = excluded.title,
             alttitle = excluded.alttitle, aliases = excluded.aliases,
             english_title = excluded.english_title, release_date = excluded.release_date,
             cover_url = excluded.cover_url, developer_id = excluded.developer_id",
                params![
                    game.id,
                    game.title,
                    game.alttitle,
                    aliases,
                    game.english_title(),
                    game.release_date(),
                    game.image.as_ref().map(|image| &image.url),
                    game.developers.first().map(|developer| &developer.id),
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
                        counts.unprocessed += total - counts.completed();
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
                    counts.unprocessed += total - counts.completed();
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

/// The cover on VNDB of each game linked to a game there.
fn game_covers(connection: &Connection) -> Result<HashMap<String, Option<String>>, String> {
    connection
        .prepare(
            "SELECT l.game_id, v.cover_url FROM game_erogamescape_links l
             JOIN erogamescape_games e ON e.erogamescape_game_id = l.erogamescape_game_id
             LEFT JOIN vndb_vn v ON v.id = e.vndb_id",
        )
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .map_err(|e| e.to_string())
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

    fn test_state() -> VndbState {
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
    fn http_rate_limit_retries_and_sends_requested_fields() {
        let body = r#"{"more":false,"results":[{"id":"v1","title":"Title","alttitle":null,"aliases":[],"titles":[],"released":null,"image":null,"developers":[]}]}"#;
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
        let body = r#"{"more":false,"results":[{"id":"v2","title":"Title","alttitle":null,"aliases":[],"titles":[],"released":null,"image":null,"developers":[]}]}"#;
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
        let valid = br#"{"more":false,"results":[{"id":"v1","title":"Title","alttitle":null,"aliases":[],"titles":[],"released":null,"image":null,"developers":[]}]}"#;
        assert_eq!(parse_response(valid, &ids).unwrap().1.len(), 1);
        for invalid in [
            r#"{"more":false,"results":[{"id":"v1","title":"Title","aliases":[],"titles":[],"released":null,"image":null,"developers":[]}]}"#,
            r#"{"more":false,"results":[{"id":"v1","title":"Title","alttitle":null,"aliases":null,"titles":[],"released":null,"image":null,"developers":[]}]}"#,
            r#"{"more":false,"results":[{"id":"v3","title":"Title","alttitle":null,"aliases":[],"titles":[],"released":null,"image":null,"developers":[]}]}"#,
            r#"{"more":false,"results":[{"id":"v1","title":"Title","alttitle":null,"aliases":[],"titles":[],"released":null,"image":null,"developers":[]},{"id":"v1","title":"Title","alttitle":null,"aliases":[],"titles":[],"released":null,"image":null,"developers":[]}]}"#,
            r#"{"more":false,"results":[{"id":"v1","title":"Title","alttitle":null,"aliases":[]}]}"#,
            r#"{"results":[]}"#,
        ] {
            assert!(parse_response(invalid.as_bytes(), &ids).is_err());
        }
    }

    #[test]
    fn details_are_saved_and_unannounced_dates_left_out() {
        let body = r#"{"more":false,"results":[
            {"id":"v1","title":"Taitoru","alttitle":"タイトル","aliases":[],
             "titles":[{"lang":"ja","title":"タイトル"},{"lang":"en","title":"The Title"}],
             "released":"2025-10","image":{"url":"https://t.vndb.org/cv/01/1.jpg"},
             "developers":[{"id":"p1","name":"Brand","original":"ブランド"},{"id":"p2","name":"Other","original":null}]},
            {"id":"v2","title":"Title","alttitle":null,"aliases":[],"titles":[],
             "released":"TBA","image":null,"developers":[]}]}"#;
        let (_, games) = parse_response(body.as_bytes(), &["v1".into(), "v2".into()]).unwrap();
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
