//! A local copy of ErogameScape's game list, searched before the site's search form.
//!
//! The copy is fetched page by page through the SQL form. A full refresh resumes from the last
//! page it saved, so an interrupted one does not start over. The list has no column that says
//! when a game changed: games added later are fetched by ID every day, and a full refresh every
//! 30 days picks up renamed and removed games.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use reqwest::{Method, Url};
use rusqlite::{Connection, TransactionBehavior, params};
use tauri::Manager;

use super::{
    BASE, ErogamescapeState, Priority, SearchResult, UNKNOWN_RELEASE_DATE, parse_sql_rows,
};

const DATABASE_NAME: &str = "erogamescape-catalog.sqlite3";
const SCHEMA_VERSION: i64 = 2;
const PAGE_SIZE: usize = 5000;
const FULL_REFRESH_DAYS: i64 = 30;
const NEW_GAMES_CHECK_HOURS: i64 = 24;
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(10 * 60);
const RESULT_LIMIT: usize = 500;
/// The models of games played on a PC. `BROWSER` games run in a PC's web browser.
const PC_MODELS: [&str; 2] = ["PC", "BROWSER"];
/// How alike a name and a query must be, out of 1 000 000, to be offered as nearly the same.
/// Chosen against the registered games, names with one character changed, and console-only
/// names, which should find nothing among the PC games.
const NEAR_SIMILARITY: u32 = 750_000;
/// Shorter queries are too often nearly the same as unrelated names.
const MIN_NEAR_CHARS: usize = 4;
/// Shorter names would match too many queries that merely contain them.
const MIN_CONTAINED_NAME_CHARS: usize = 3;
const COLUMNS: [&str; 6] = ["id", "gamename", "brandname", "sellday", "model", "erogame"];

const SCHEMA: &str = "
CREATE TABLE catalog_games (
    erogamescape_game_id INTEGER PRIMARY KEY,
    game_name TEXT NOT NULL,
    brand_name TEXT,
    release_date TEXT,
    model TEXT,
    erogame INTEGER CHECK (erogame IN (0, 1)),
    name_key TEXT NOT NULL,
    main_key TEXT NOT NULL,
    refresh INTEGER NOT NULL
);
CREATE TABLE catalog_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    refresh INTEGER NOT NULL,
    cursor INTEGER,
    refreshed_at TEXT,
    checked_at TEXT
);
INSERT INTO catalog_state (id, refresh) VALUES (1, 0);";

#[derive(Default)]
pub(crate) struct CatalogState {
    syncing: AtomicBool,
    failed_at: Mutex<Option<Instant>>,
}

pub(crate) fn setup(app: &mut tauri::App) {
    app.manage(CatalogState::default());
}

/// Fetches whatever the copy is missing, in the background, unless that is already under way
/// or failed a short while ago.
pub(crate) fn ensure_fresh(app: &tauri::AppHandle) {
    let state = app.state::<CatalogState>();
    match state.failed_at.lock() {
        Ok(failed_at) if failed_at.is_some_and(|at| at.elapsed() < RETRY_AFTER_FAILURE) => return,
        Ok(_) => {}
        Err(error) => {
            eprintln!("Failed to read ErogameScape catalog state: {error}");
            return;
        }
    }
    if state.syncing.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = open(&app).and_then(|mut connection| {
            sync(&mut connection, Utc::now, PAGE_SIZE, |after| {
                fetch_page(&app, after)
            })
        });
        let state = app.state::<CatalogState>();
        match state.failed_at.lock() {
            Ok(mut failed_at) => {
                *failed_at = result.as_ref().err().map(|_| Instant::now());
            }
            Err(error) => eprintln!("Failed to record ErogameScape catalog state: {error}"),
        }
        if let Err(error) = result {
            eprintln!("ErogameScape catalog update failed: {error}");
        }
        state.syncing.store(false, Ordering::Release);
    });
}

/// Searches the copy. `None` means it cannot answer: no full copy has been saved yet, or the
/// query has nothing to compare.
pub(crate) fn search(
    app: &tauri::AppHandle,
    query: &str,
) -> Result<Option<Vec<SearchResult>>, String> {
    let path = database_path(app)?;
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    search_in(&open_at(&path)?, query)
}

fn database_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join(DATABASE_NAME))
}

fn open(app: &tauri::AppHandle) -> Result<Connection, String> {
    let path = database_path(app)?;
    std::fs::create_dir_all(path.parent().ok_or("Missing database directory")?)
        .map_err(|e| e.to_string())?;
    open_at(&path)
}

fn open_at(path: &std::path::Path) -> Result<Connection, String> {
    let mut connection = Connection::open(path).map_err(|e| e.to_string())?;
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    prepare(&mut connection)?;
    Ok(connection)
}

/// Creates the tables. Version 1 only compared titles another way, so its keys are computed
/// again; tables from any other version are recreated, as the copy can always be fetched again.
fn prepare(connection: &mut Connection) -> Result<(), String> {
    let version = |connection: &Connection| {
        connection
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())
    };
    if version(connection)? == SCHEMA_VERSION {
        return Ok(());
    }
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    match version(&transaction)? {
        SCHEMA_VERSION => {}
        1 => update_keys(&transaction)?,
        _ => transaction
            .execute_batch(
                "DROP TABLE IF EXISTS catalog_games; DROP TABLE IF EXISTS catalog_state;",
            )
            .and_then(|()| transaction.execute_batch(SCHEMA))
            .map_err(|e| e.to_string())?,
    }
    transaction
        .pragma_update(None, "user_version", SCHEMA_VERSION)
        .map_err(|e| e.to_string())?;
    transaction.commit().map_err(|e| e.to_string())
}

fn update_keys(transaction: &rusqlite::Transaction<'_>) -> Result<(), String> {
    let names = transaction
        .prepare("SELECT erogamescape_game_id, game_name FROM catalog_games")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| e.to_string())?;
    let mut statement = transaction
        .prepare(
            "UPDATE catalog_games SET name_key = ?2, main_key = ?3
             WHERE erogamescape_game_id = ?1",
        )
        .map_err(|e| e.to_string())?;
    for (id, name) in names {
        statement
            .execute(params![
                id,
                search_key(&name),
                search_key(without_subtitle(&name))
            ])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
struct CatalogGame {
    id: i64,
    name: String,
    brand: Option<String>,
    release_date: Option<String>,
    model: Option<String>,
    erogame: Option<bool>,
}

fn page_sql(after: i64, limit: usize) -> String {
    let fields = COLUMNS[1..]
        .iter()
        .zip([
            "g.gamename",
            "b.brandname",
            "g.sellday",
            "g.model",
            "g.erogame",
        ])
        .map(|(column, expression)| {
            format!("encode(convert_to({expression}::text, 'UTF8'), 'base64') AS {column}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let sentinel = COLUMNS[1..]
        .iter()
        .map(|column| format!("NULL::text AS {column}"))
        .collect::<Vec<_>>()
        .join(", ");
    // The form omits the table entirely for zero rows, hence the sentinel.
    format!(
        "SELECT * FROM ((SELECT g.id::text AS id, {fields} FROM gamelist g \
         LEFT JOIN brandlist b ON b.id = g.brandname \
         WHERE g.id > {after} ORDER BY g.id LIMIT {limit}) \
         UNION ALL SELECT '0' AS id, {sentinel}) AS results"
    )
}

fn parse_page(html: &str, after: i64) -> Result<Vec<CatalogGame>, String> {
    let mut games = parse_sql_rows(html, &COLUMNS, |id| id > after)?
        .into_iter()
        .map(|row| {
            let optional = |value: &str| {
                let value = value.trim();
                (!value.is_empty()).then(|| value.to_owned())
            };
            Ok(CatalogGame {
                id: row[0].parse::<i64>().map_err(|e| e.to_string())?,
                name: row[1].trim().to_owned(),
                brand: optional(&row[2]),
                release_date: optional(&row[3]).filter(|date| date != UNKNOWN_RELEASE_DATE),
                model: optional(&row[4]),
                erogame: match row[5].as_str() {
                    "" => None,
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => return Err("Invalid erogame value".to_owned()),
                },
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    games.sort_by_key(|game| game.id);
    Ok(games)
}

fn fetch_page(app: &tauri::AppHandle, after: i64) -> Result<Vec<CatalogGame>, String> {
    let url = Url::parse(BASE)
        .map_err(|e| e.to_string())?
        .join("sql_for_erogamer_form.php")
        .map_err(|e| e.to_string())?;
    let html = app.state::<ErogamescapeState>().request(
        url,
        Method::POST,
        Some(&page_sql(after, PAGE_SIZE)),
        Priority::Background,
    )?;
    let games = parse_page(&html, after)?;
    if games.len() > PAGE_SIZE {
        return Err("Too many catalog rows".into());
    }
    Ok(games)
}

#[derive(Debug, PartialEq)]
enum Step {
    /// Fetch the page after `after` for the full refresh numbered `refresh`.
    Full {
        refresh: i64,
        after: i64,
    },
    /// Fetch games added after the highest ID in the copy.
    NewGames {
        after: i64,
    },
    Done,
}

fn next_step(connection: &Connection, now: DateTime<Utc>) -> Result<Step, String> {
    let (refresh, cursor, refreshed_at, checked_at) = connection
        .query_row(
            "SELECT refresh, cursor, refreshed_at, checked_at FROM catalog_state WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;
    if let Some(after) = cursor {
        return Ok(Step::Full { refresh, after });
    }
    let older_than = |time: Option<String>, limit: chrono::Duration| {
        time.and_then(|time| DateTime::parse_from_rfc3339(&time).ok())
            .is_none_or(|time| now.signed_duration_since(time) >= limit)
    };
    if older_than(refreshed_at, chrono::Duration::days(FULL_REFRESH_DAYS)) {
        return Ok(Step::Full {
            refresh: refresh + 1,
            after: 0,
        });
    }
    if older_than(checked_at, chrono::Duration::hours(NEW_GAMES_CHECK_HOURS)) {
        let after = connection
            .query_row(
                "SELECT COALESCE(MAX(erogamescape_game_id), 0) FROM catalog_games",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        return Ok(Step::NewGames { after });
    }
    Ok(Step::Done)
}

fn save_games(
    transaction: &rusqlite::Transaction<'_>,
    games: &[CatalogGame],
    refresh: i64,
) -> Result<(), String> {
    let mut statement = transaction
        .prepare_cached(
            "INSERT INTO catalog_games (erogamescape_game_id, game_name, brand_name, release_date,
                 model, erogame, name_key, main_key, refresh)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (erogamescape_game_id) DO UPDATE SET game_name = excluded.game_name,
                 brand_name = excluded.brand_name, release_date = excluded.release_date,
                 model = excluded.model, erogame = excluded.erogame,
                 name_key = excluded.name_key, main_key = excluded.main_key,
                 refresh = excluded.refresh",
        )
        .map_err(|e| e.to_string())?;
    for game in games {
        statement
            .execute(params![
                game.id,
                game.name,
                game.brand,
                game.release_date,
                game.model,
                game.erogame,
                search_key(&game.name),
                search_key(without_subtitle(&game.name)),
                refresh,
            ])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Fetches pages until the copy is up to date. Each page is saved on its own, so a failure
/// keeps the pages saved before it.
fn sync(
    connection: &mut Connection,
    now: impl Fn() -> DateTime<Utc>,
    page_size: usize,
    mut fetch: impl FnMut(i64) -> Result<Vec<CatalogGame>, String>,
) -> Result<(), String> {
    loop {
        let step = next_step(connection, now())?;
        let after = match step {
            Step::Full { after, .. } | Step::NewGames { after } => after,
            Step::Done => return Ok(()),
        };
        let games = fetch(after)?;
        if games.iter().any(|game| game.id <= after) {
            return Err("Catalog page went backwards".into());
        }
        let last = games.last().map(|game| game.id);
        let complete = games.len() < page_size;
        let time = now().to_rfc3339();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        match step {
            Step::Full { refresh, .. } => {
                save_games(&transaction, &games, refresh)?;
                if complete {
                    transaction
                        .execute(
                            "DELETE FROM catalog_games WHERE refresh < ?1",
                            params![refresh],
                        )
                        .and_then(|_| {
                            transaction.execute(
                                "UPDATE catalog_state SET refresh = ?1, cursor = NULL,
                                     refreshed_at = ?2, checked_at = ?2 WHERE id = 1",
                                params![refresh, time],
                            )
                        })
                        .map_err(|e| e.to_string())?;
                } else {
                    transaction
                        .execute(
                            "UPDATE catalog_state SET refresh = ?1, cursor = ?2 WHERE id = 1",
                            params![refresh, last],
                        )
                        .map_err(|e| e.to_string())?;
                }
            }
            Step::NewGames { .. } => {
                let refresh: i64 = transaction
                    .query_row(
                        "SELECT refresh FROM catalog_state WHERE id = 1",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(|e| e.to_string())?;
                save_games(&transaction, &games, refresh)?;
                if complete {
                    transaction
                        .execute(
                            "UPDATE catalog_state SET checked_at = ?1 WHERE id = 1",
                            params![time],
                        )
                        .map_err(|e| e.to_string())?;
                }
            }
            Step::Done => unreachable!(),
        }
        transaction.commit().map_err(|e| e.to_string())?;
    }
}

/// Characters left out when comparing titles. The long vowel mark `ー` is part of words and
/// stays.
fn is_ignored_symbol(c: char) -> bool {
    c.is_ascii_punctuation() || "・☆★♡♥♪†～〜…‥「」『』【】《》〈〉、。♀♂◆◇■□●○※―‐–—".contains(c)
}

const ROMAN_NUMERALS: [&str; 20] = [
    "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii", "xiii", "xiv", "xv",
    "xvi", "xvii", "xviii", "xix", "xx",
];

/// The form a title is compared in: full-width ASCII as half-width, lower case, Roman numerals
/// as digits, and no spaces or symbols. Window titles and ErogameScape often differ in exactly
/// these, as in `風の灯台３` and `風の灯台III`.
fn search_key(title: &str) -> String {
    let chars: Vec<char> = title
        .chars()
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            c => c,
        })
        .flat_map(char::to_lowercase)
        .collect();
    let mut key = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let 'ⅰ'..='ⅻ' = c {
            key.push_str(&(c as u32 - 'ⅰ' as u32 + 1).to_string());
            i += 1;
        } else if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            // Only a numeral on its own: not one that starts the title, or ends a word.
            let numeral = (start > 0 && !chars[start - 1].is_ascii_alphanumeric())
                .then(|| ROMAN_NUMERALS.iter().position(|numeral| *numeral == word))
                .flatten();
            match numeral {
                Some(position) => key.push_str(&(position + 1).to_string()),
                None => key.push_str(&word),
            }
        } else {
            if !c.is_whitespace() && !is_ignored_symbol(c) {
                key.push(c);
            }
            i += 1;
        }
    }
    key
}

fn subtitle_family(c: char) -> Option<u8> {
    match c {
        '～' | '〜' | '~' => Some(0),
        '-' | '－' | '―' => Some(1),
        _ => None,
    }
}

/// The title without a subtitle at its end wrapped in `～…～` or `-…-`, as in
/// `タイトル ～サブタイトル～`. Returns the title as it is when it has no such subtitle, or when
/// nothing would be left.
fn without_subtitle(title: &str) -> &str {
    let title = title.trim();
    let mut chars = title.char_indices().rev();
    let Some((end, family)) = chars
        .next()
        .and_then(|(end, c)| Some((end, subtitle_family(c)?)))
    else {
        return title;
    };
    for (start, c) in chars {
        if subtitle_family(c) == Some(family) {
            let main = title[..start].trim_end();
            if start + c.len_utf8() == end || search_key(main).is_empty() {
                return title;
            }
            return main;
        }
    }
    title
}

/// Orders newer releases first and unknown dates last.
fn newest_first(game: &SearchResult) -> (bool, Reverse<&str>) {
    (
        game.release_date.is_empty(),
        Reverse(game.release_date.as_str()),
    )
}

/// The adjacent character pairs of a key, sorted, to compare with `similarity`.
fn character_pairs(key: &str) -> Vec<(char, char)> {
    let chars: Vec<char> = key.chars().collect();
    let mut pairs: Vec<_> = chars.windows(2).map(|pair| (pair[0], pair[1])).collect();
    pairs.sort_unstable();
    pairs
}

/// How alike two keys are, from 0 to 1 000 000, given their `character_pairs`: the share of
/// adjacent character pairs they have in common (the Sørensen–Dice coefficient).
fn similarity(a: &[(char, char)], b: &[(char, char)]) -> u32 {
    let total = a.len() + b.len();
    if total == 0 {
        return 0;
    }
    let (mut i, mut j, mut shared) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    (shared as u64 * 2_000_000 / total as u64) as u32
}

struct KeyedGame {
    result: SearchResult,
    erogame: Option<bool>,
    name_key: String,
    main_key: String,
    name_pairs: Vec<(char, char)>,
    main_pairs: Vec<(char, char)>,
}

struct Candidate<'a> {
    /// The game's position in the games searched.
    index: usize,
    rank: u8,
    order: i64,
    /// The part of the game's name found in the query, for rank 4.
    covered: Option<&'a str>,
    /// Found because its name contains the name of another candidate.
    related: bool,
    /// How alike the game's name and the query are.
    similarity: u32,
}

fn label(model: Option<&str>, erogame: Option<bool>) -> Option<String> {
    match model.map(str::trim) {
        Some(model) if !model.is_empty() && model != "PC" => Some(format!("({model})")),
        Some("PC") if erogame == Some(false) => Some("(非18禁)".into()),
        _ => None,
    }
}

fn digits(key: &str) -> String {
    key.chars().filter(char::is_ascii_digit).collect()
}

/// Searches the copy for the query, as `rank_games` describes; `None` when no full copy has
/// been saved yet or the query has nothing to compare.
fn search_in(connection: &Connection, query: &str) -> Result<Option<Vec<SearchResult>>, String> {
    let complete: bool = connection
        .query_row(
            "SELECT refreshed_at IS NOT NULL FROM catalog_state WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !complete {
        return Ok(None);
    }
    let games = load_games(connection)?;
    let Some(order) = rank_games(&games, query) else {
        return Ok(None);
    };
    let mut games: Vec<Option<KeyedGame>> = games.into_iter().map(Some).collect();
    Ok(Some(
        order
            .into_iter()
            .filter_map(|index| games[index].take())
            .map(|game| game.result)
            .collect(),
    ))
}

/// Reads the games searched. Only games played on a PC are searched: the models named in
/// `PC_MODELS`, and games with no model. Console, handheld and smartphone versions are left
/// out, so a new model is too.
fn load_games(connection: &Connection) -> Result<Vec<KeyedGame>, String> {
    connection
        .prepare(
            "SELECT erogamescape_game_id, game_name, brand_name, release_date, model, erogame,
                 name_key, main_key FROM catalog_games
             WHERE model IS NULL OR trim(model) IN ('', ?1, ?2)",
        )
        .and_then(|mut statement| {
            statement
                .query_map(params![PC_MODELS[0], PC_MODELS[1]], |row| {
                    let model: Option<String> = row.get(4)?;
                    let erogame: Option<bool> = row.get(5)?;
                    let name_key: String = row.get(6)?;
                    let main_key: String = row.get(7)?;
                    Ok(KeyedGame {
                        erogame,
                        result: SearchResult {
                            id: row.get(0)?,
                            title: row.get(1)?,
                            label: label(model.as_deref(), erogame),
                            brand: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                            release_date: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        },
                        name_pairs: character_pairs(&name_key),
                        main_pairs: character_pairs(&main_key),
                        name_key,
                        main_key,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| e.to_string())
}

/// Finds games whose names contain the query. When there are none, finds games whose names are
/// nearly the same as the query, contain the query without its subtitle, or are part of the
/// query: a window title often adds a version, an edition or a subtitle written another way, or
/// spells the name a little differently. Returns the positions of the games found, the best
/// first, or `None` when the query has nothing to compare.
///
/// Ranks, the best first: 0 the same name, 1 a name containing the query, 2 a nearly identical
/// name, 3 a name containing the query without its subtitle, 4 a name found in the query.
fn rank_games(games: &[KeyedGame], query: &str) -> Option<Vec<usize>> {
    let key = search_key(query);
    if key.is_empty() {
        return None;
    }
    let main = search_key(without_subtitle(query));
    let (key_pairs, main_pairs) = (character_pairs(&key), character_pairs(&main));
    let length = |key: &str| key.chars().count();
    let mut candidates = Vec::new();
    for (index, game) in games.iter().enumerate() {
        let (name_key, main_key) = (game.name_key.as_str(), game.main_key.as_str());
        let (rank, order, covered) = if name_key.contains(&key) {
            let rank = if name_key == key { 0 } else { 1 };
            (rank, length(name_key) as i64, None)
        } else if main != key && !main.is_empty() && name_key.contains(&main) {
            (3, length(name_key) as i64, None)
        } else if length(main_key) >= MIN_CONTAINED_NAME_CHARS && key.contains(main_key) {
            // Prefer the names that cover more of the query.
            let covered = if key.contains(name_key) {
                name_key
            } else {
                main_key
            };
            (4, -(length(covered) as i64), Some(covered))
        } else {
            continue;
        };
        candidates.push(Candidate {
            index,
            rank,
            order,
            covered,
            related: false,
            similarity: similarity(&key_pairs, &game.name_pairs),
        });
    }
    if candidates.iter().any(|candidate| candidate.rank <= 1) {
        candidates.retain(|candidate| candidate.rank <= 1);
    } else if let Some(best) = candidates
        .iter()
        .filter(|candidate| candidate.rank == 4)
        .map(|candidate| candidate.order)
        .min()
    {
        // A window title often names the first release of a game that has since had a
        // remaster or another edition, and the player may have that one: offer the games whose
        // names contain the name that covers the most of the query, right after it.
        let names: HashSet<&str> = candidates
            .iter()
            .filter(|candidate| candidate.rank == 4 && candidate.order == best)
            .filter_map(|candidate| candidate.covered)
            .collect();
        let found: HashSet<usize> = candidates.iter().map(|candidate| candidate.index).collect();
        for (index, game) in games.iter().enumerate() {
            if !found.contains(&index) && names.iter().any(|name| game.name_key.contains(name)) {
                candidates.push(Candidate {
                    index,
                    rank: 4,
                    order: best,
                    covered: None,
                    related: true,
                    similarity: similarity(&key_pairs, &game.name_pairs),
                });
            }
        }
    }
    if candidates.iter().all(|candidate| candidate.rank > 1) && length(&key) >= MIN_NEAR_CHARS {
        // A window title may spell the name a little differently, or use a look-alike
        // character: offer the names nearly the same as the query before the looser matches.
        // Names are compared whole and without their subtitles, as a window title often leaves
        // the subtitle out. The digits must be the same, or another volume of a series would
        // count.
        let positions: HashMap<usize, usize> = candidates
            .iter()
            .enumerate()
            .map(|(position, candidate)| (candidate.index, position))
            .collect();
        let key_digits = digits(&key);
        for (index, game) in games.iter().enumerate() {
            let alike = similarity(&key_pairs, &game.name_pairs);
            let score = alike.max(similarity(&main_pairs, &game.main_pairs));
            if score < NEAR_SIMILARITY || key_digits != digits(&game.name_key) {
                continue;
            }
            let near = Candidate {
                index,
                rank: 2,
                order: -i64::from(score),
                covered: None,
                related: false,
                similarity: alike,
            };
            match positions.get(&index) {
                Some(&position) => candidates[position] = near,
                None => candidates.push(near),
            }
        }
    }
    // Among names that match alike, the names most like the query first, as when only the series
    // name matched; then adult releases before all-ages ones of the same game, and newer
    // releases first.
    candidates.sort_by(|a, b| {
        let (first, second) = (&games[a.index], &games[b.index]);
        (a.rank, a.order, a.related, Reverse(a.similarity))
            .cmp(&(b.rank, b.order, b.related, Reverse(b.similarity)))
            .then_with(|| (second.erogame == Some(true)).cmp(&(first.erogame == Some(true))))
            .then_with(|| newest_first(&first.result).cmp(&newest_first(&second.result)))
            .then_with(|| first.result.id.cmp(&second.result.id))
    });
    Some(
        candidates
            .iter()
            .take(RESULT_LIMIT)
            .map(|candidate| candidate.index)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn database() -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        prepare(&mut connection).unwrap();
        connection
    }

    fn game(id: i64, name: &str) -> CatalogGame {
        CatalogGame {
            id,
            name: name.into(),
            brand: Some("Brand".into()),
            release_date: Some(format!("2020-01-{:02}", id % 28 + 1)),
            model: Some("PC".into()),
            erogame: Some(true),
        }
    }

    fn at(day: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
            + chrono::Duration::days(day)
    }

    fn catalog(names: &[&str]) -> Connection {
        let mut connection = database();
        let games: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, name)| game(i as i64 + 1, name))
            .collect();
        sync(
            &mut connection,
            || at(0),
            1000,
            |after| Ok(games.iter().filter(|g| g.id > after).cloned().collect()),
        )
        .unwrap();
        connection
    }

    fn titles(connection: &Connection, query: &str) -> Vec<String> {
        search_in(connection, query)
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|result| result.title)
            .collect()
    }

    fn ids(connection: &Connection) -> Vec<i64> {
        let mut statement = connection
            .prepare("SELECT erogamescape_game_id FROM catalog_games ORDER BY 1")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn search_key_folds_width_case_spaces_and_symbols() {
        assert_eq!(
            search_key("１／２の約束　MINI FAN DISC"),
            "12の約束minifandisc"
        );
        assert_eq!(search_key("ほしぞらーめん！"), "ほしぞらーめん");
        assert_eq!(search_key("Morning＊Glory"), "morningglory");
        assert_eq!(search_key("夕焼け♡～"), "夕焼け");
        assert_eq!(search_key("!!! ～"), "");
    }

    #[test]
    fn roman_numerals_on_their_own_become_digits() {
        for (title, key) in [
            ("風の灯台III", "風の灯台3"),
            ("風の灯台３", "風の灯台3"),
            ("風の灯台Ⅲ", "風の灯台3"),
            ("Quest IX 序章", "quest9序章"),
            ("S.T.III DASH", "st3dash"),
            ("ＸＸ", "xx"),
            ("Navi Vivid", "navivivid"),
            ("Mix XXI", "mixxxi"),
        ] {
            assert_eq!(search_key(title), key, "{title}");
        }
    }

    #[test]
    fn version_one_keys_are_computed_again() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO catalog_games VALUES (1, '風の灯台III ～副題～', NULL, NULL, 'PC', 1,
                     'old', 'old', 0);
                 UPDATE catalog_state SET refreshed_at = '2026-01-01T00:00:00+00:00';
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        prepare(&mut connection).unwrap();
        assert_eq!(
            connection
                .query_row(
                    "SELECT name_key, main_key FROM catalog_games",
                    [],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                )
                .unwrap(),
            ("風の灯台3副題".into(), "風の灯台3".into())
        );
        assert_eq!(titles(&connection, "風の灯台３"), ["風の灯台III ～副題～"]);
    }

    #[test]
    fn games_of_the_same_name_list_adult_then_newer_releases_first() {
        let mut connection = database();
        let games = vec![
            CatalogGame {
                release_date: Some("2010-01-01".into()),
                ..game(1, "春待ちカフェ!")
            },
            CatalogGame {
                release_date: None,
                ..game(2, "春待ちカフェ!")
            },
            CatalogGame {
                release_date: Some("2020-01-01".into()),
                ..game(3, "春待ちカフェ!")
            },
            CatalogGame {
                release_date: Some("2022-01-01".into()),
                erogame: Some(false),
                ..game(4, "春待ちカフェ!")
            },
        ];
        sync(&mut connection, || at(0), 10, |_| Ok(games.clone())).unwrap();
        let ids: Vec<_> = search_in(&connection, "春待ちカフェ！")
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|result| result.id)
            .collect();
        assert_eq!(ids, [3, 1, 2, 4]);
    }

    #[test]
    fn names_most_like_the_query_come_first_when_only_the_series_matches() {
        let mut connection = database();
        let games = vec![
            CatalogGame {
                release_date: Some("2020-12-05".into()),
                ..game(1, "星降る宿のカルテット ～Vol.1 First Days～")
            },
            CatalogGame {
                release_date: Some("2021-05-14".into()),
                ..game(2, "星降る宿のカルテット 〜Vol.3 Last Days〜")
            },
        ];
        sync(&mut connection, || at(0), 10, |_| Ok(games.clone())).unwrap();
        assert_eq!(
            titles(
                &connection,
                "星降る宿のカルテット First Days - Ver1.0.0H"
            ),
            [
                "星降る宿のカルテット ～Vol.1 First Days～",
                "星降る宿のカルテット 〜Vol.3 Last Days〜"
            ]
        );
    }

    #[test]
    fn names_spelled_a_little_differently_are_offered_first() {
        let connection = catalog(&[
            "ツキノWaltz ～月明かりの舞踏会～",
            "Re VALON ～Gentle Healing～",
            "Heal",
            "風の灯台II",
            "Abcd",
        ]);
        assert_eq!(
            titles(&connection, "ツキノWalts"),
            ["ツキノWaltz ～月明かりの舞踏会～"]
        );
        assert_eq!(
            titles(&connection, "ＲｅＶΛＬＯＮ　～GentleHealing～"),
            ["Re VALON ～Gentle Healing～", "Heal"]
        );
        // Another volume of a series, and names only somewhat alike, are not offered.
        assert!(titles(&connection, "風の灯台IV").is_empty());
        assert!(titles(&connection, "Abce").is_empty());
    }

    #[test]
    fn similarity_counts_shared_character_pairs() {
        let alike = |a: &str, b: &str| similarity(&character_pairs(a), &character_pairs(b));
        assert_eq!(alike("abc", "abc"), 1_000_000);
        assert_eq!(alike("abcd", "abxy"), 333_333);
        assert_eq!(alike("aaab", "aab"), 800_000);
        assert_eq!(alike("a", "a"), 0);
    }

    #[test]
    fn editions_of_the_game_named_in_the_window_title_follow_it() {
        let connection = catalog(&[
            "CastleRealm -キャッスルレルム-",
            "CastleRealm -キャッスルレルム- フルHDリマスター",
            "REAL",
            "Morning＊Glory",
            "Morning*Glory フルHDリマスター",
            "Glory",
            "Realm of Stars",
        ]);
        assert_eq!(
            titles(&connection, "CastleRealm フルHDリマスター Ver1.00＋α"),
            [
                "CastleRealm -キャッスルレルム-",
                "CastleRealm -キャッスルレルム- フルHDリマスター",
                "REAL"
            ]
        );
        assert_eq!(
            titles(&connection, "MorningGlory Ver1.00＋α"),
            ["Morning＊Glory", "Morning*Glory フルHDリマスター", "Glory"]
        );
    }

    #[test]
    fn subtitles_at_the_end_are_removed() {
        for (title, main) in [
            ("はなまる ～春の大掃除～", "はなまる"),
            ("ユキノ歌 -白い森の上を舞う-", "ユキノ歌"),
            ("Rain letter －あまやどり－", "Rain letter"),
            ("Seven ~七番目の星と〜", "Seven"),
            ("ここカフェ - KOKO CAFE -", "ここカフェ"),
            ("ふわ～っと日和", "ふわ～っと日和"),
            ("ぼくらの約束-Re", "ぼくらの約束-Re"),
            ("～放課後将棋～", "～放課後将棋～"),
            ("A --", "A --"),
        ] {
            assert_eq!(without_subtitle(title), main, "{title}");
        }
    }

    #[test]
    fn names_containing_the_query_come_first_and_exclude_looser_matches() {
        let connection = catalog(&[
            "LANTERN FULL VOICE",
            "LANTERN",
            "ANTE",
            "LANTERN 光る坂道で",
        ]);
        assert_eq!(
            titles(&connection, "lantern"),
            ["LANTERN", "LANTERN 光る坂道で", "LANTERN FULL VOICE"]
        );
    }

    #[test]
    fn window_titles_with_extra_text_find_the_game() {
        let connection = catalog(&[
            "となりの席が変なんです! -春の転校生-",
            "となり町のパン屋さん ～焼きたてですよ先輩♡～",
            "1/2の約束",
            "1/2の約束 MINI FAN DISC",
            "Morning＊Glory",
            "Glory",
            "ユキノ歌 -白い森の上を舞う-",
            "ユキノ歌 冬ノ空",
            "箱",
        ]);
        for (query, expected) in [
            (
                "となりの席が変なんです！～春の転校生～　Ver1.00",
                &["となりの席が変なんです! -春の転校生-"][..],
            ),
            (
                "となり町のパン屋さん～焼きたてですよ先輩～",
                &["となり町のパン屋さん ～焼きたてですよ先輩♡～"],
            ),
            (
                "１／２の約束　MINI FAN DISC  Ver1.00＋α",
                &["1/2の約束 MINI FAN DISC", "1/2の約束"],
            ),
            ("MorningGlory Ver1.00＋α", &["Morning＊Glory", "Glory"]),
            (
                "ユキノ歌 －白い森の上を舞う－ 体験版",
                &["ユキノ歌 -白い森の上を舞う-"],
            ),
            (
                // Without their subtitles, the query and the first name are the same.
                "ユキノ歌 ～別の副題～",
                &["ユキノ歌 -白い森の上を舞う-", "ユキノ歌 冬ノ空"],
            ),
        ] {
            assert_eq!(titles(&connection, query), expected, "{query}");
        }
    }

    #[test]
    fn search_is_unavailable_until_a_full_copy_is_saved() {
        let mut connection = database();
        assert!(search_in(&connection, "A").unwrap().is_none());
        let _ = sync(
            &mut connection,
            || at(0),
            2,
            |after| {
                if after == 0 {
                    Ok(vec![game(1, "Alpha"), game(2, "Beta")])
                } else {
                    Err("offline".into())
                }
            },
        );
        assert!(search_in(&connection, "Alpha").unwrap().is_none());
        assert!(search_in(&catalog(&["Alpha"]), "!!!").unwrap().is_none());
    }

    #[test]
    fn results_carry_labels_brands_and_dates() {
        let mut connection = database();
        let games = vec![
            CatalogGame {
                model: Some("BROWSER".into()),
                ..game(1, "Title")
            },
            CatalogGame {
                erogame: Some(false),
                brand: None,
                release_date: None,
                ..game(2, "Title 2")
            },
        ];
        sync(&mut connection, || at(0), 10, |_| Ok(games.clone())).unwrap();
        let results = search_in(&connection, "title").unwrap().unwrap();
        assert_eq!(results[0].label.as_deref(), Some("(BROWSER)"));
        assert_eq!(results[0].brand, "Brand");
        assert_eq!(results[1].label.as_deref(), Some("(非18禁)"));
        assert_eq!(results[1].brand, "");
        assert_eq!(results[1].release_date, "");
    }

    #[test]
    fn console_handheld_and_smartphone_versions_are_left_out() {
        let mut connection = database();
        let games: Vec<_> = [
            (1, Some("PC")),
            (2, Some("PS4")),
            (3, Some("PSV")),
            (4, Some("NS")),
            (5, Some("Android")),
            (6, Some("iPhone")),
            (7, Some("PC-FX")),
            (8, Some("BROWSER")),
            (9, None),
            (10, Some("")),
        ]
        .into_iter()
        .map(|(id, model)| CatalogGame {
            model: model.map(str::to_owned),
            ..game(id, &format!("Title {id:02}"))
        })
        .collect();
        sync(&mut connection, || at(0), 20, |_| Ok(games.clone())).unwrap();
        let mut found = titles(&connection, "title");
        found.sort();
        assert_eq!(found, ["Title 01", "Title 08", "Title 09", "Title 10"]);
        assert!(titles(&connection, "Title 02").is_empty());
    }

    #[test]
    fn full_refresh_resumes_after_a_failure_and_removes_missing_games() {
        let mut connection = catalog(&["Old 1", "Old 2", "Old 3"]);
        let remote = [game(2, "New 2"), game(4, "New 4"), game(5, "New 5")];
        let requests = RefCell::new(Vec::new());
        let fail = RefCell::new(true);
        let mut fetch = |after: i64| {
            requests.borrow_mut().push(after);
            if after > 0 && fail.replace(false) {
                return Err("offline".to_owned());
            }
            Ok(remote
                .iter()
                .filter(|g| g.id > after)
                .take(2)
                .cloned()
                .collect())
        };
        assert!(sync(&mut connection, || at(30), 2, &mut fetch).is_err());
        assert_eq!(ids(&connection), [1, 2, 3, 4]);
        sync(&mut connection, || at(30), 2, &mut fetch).unwrap();
        assert_eq!(*requests.borrow(), [0, 4, 4]);
        assert_eq!(ids(&connection), [2, 4, 5]);
        assert_eq!(titles(&connection, "new"), ["New 5", "New 4", "New 2"]);
    }

    #[test]
    fn new_games_are_fetched_daily_and_full_refresh_monthly() {
        let mut connection = catalog(&["One", "Two"]);
        let requests = RefCell::new(Vec::new());
        let mut fetch = |after: i64| {
            requests.borrow_mut().push(after);
            Ok(if after < 3 {
                vec![game(3, "Three")]
            } else {
                Vec::new()
            })
        };
        sync(&mut connection, || at(0), 1, &mut fetch).unwrap();
        assert!(requests.borrow().is_empty());
        sync(&mut connection, || at(1), 1, &mut fetch).unwrap();
        assert_eq!(*requests.borrow(), [2, 3]);
        assert_eq!(ids(&connection), [1, 2, 3]);
        requests.borrow_mut().clear();
        sync(&mut connection, || at(30), 1, &mut fetch).unwrap();
        assert_eq!(*requests.borrow(), [0, 3]);
        assert_eq!(ids(&connection), [3]);
    }

    #[test]
    fn pages_that_go_backwards_are_rejected() {
        let mut connection = catalog(&["One", "Two"]);
        assert!(sync(&mut connection, || at(1), 10, |_| Ok(vec![game(1, "One")])).is_err());
    }

    #[test]
    fn other_schema_versions_are_recreated() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE catalog_games (x); PRAGMA user_version = 7;")
            .unwrap();
        prepare(&mut connection).unwrap();
        assert!(ids(&connection).is_empty());
        assert_eq!(
            next_step(&connection, at(0)).unwrap(),
            Step::Full {
                refresh: 1,
                after: 0
            }
        );
    }

    #[test]
    fn page_rows_are_parsed_and_checked() {
        use base64::Engine;
        let encode = |value: &str| base64::engine::general_purpose::STANDARD.encode(value);
        let row = |id: &str, name: &str, date: &str, erogame: &str| {
            format!(
                "<tr><td>{id}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                encode(name),
                encode("Brand"),
                encode(date),
                encode("PC"),
                encode(erogame)
            )
        };
        let html = |rows: &str| {
            format!(
                "<div id='query_result_main'><table><tr><th>id</th><th>gamename</th><th>brandname</th><th>sellday</th><th>model</th><th>erogame</th></tr>{rows}<tr><td>0</td><td></td><td></td><td></td><td></td><td></td></tr></table></div>"
            )
        };
        let games = parse_page(
            &html(
                &(row("12", "B & C", UNKNOWN_RELEASE_DATE, "false")
                    + &row("11", "A", "2020-01-02", "true")),
            ),
            10,
        )
        .unwrap();
        assert_eq!(games.iter().map(|g| g.id).collect::<Vec<_>>(), [11, 12]);
        assert_eq!(games[0].release_date.as_deref(), Some("2020-01-02"));
        assert_eq!(games[1].release_date, None);
        assert_eq!(games[1].erogame, Some(false));
        assert!(parse_page(&html(&row("10", "A", "", "true")), 10).is_err());
        assert!(parse_page(&html(&row("11", "A", "", "maybe")), 10).is_err());
        assert!(parse_page(&html(""), 10).unwrap().is_empty());
        assert!(page_sql(10, 5000).contains("WHERE g.id > 10 ORDER BY g.id LIMIT 5000"));
    }

    #[test]
    #[ignore = "requires ErogameScape network access"]
    fn live_page_is_readable() {
        let state = ErogamescapeState {
            client: reqwest::blocking::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap(),
            gate: super::super::RequestGate::default(),
            coordinator: crate::bulk_update::Coordinator::default(),
        };
        let url = Url::parse(BASE)
            .unwrap()
            .join("sql_for_erogamer_form.php")
            .unwrap();
        let html = state
            .request(url, Method::POST, Some(&page_sql(3453, 3)), Priority::User)
            .unwrap();
        let games = parse_page(&html, 3453).unwrap();
        assert_eq!(games.len(), 3);
        assert_eq!(
            games[0],
            CatalogGame {
                id: 3454,
                name: "LANTERN".into(),
                brand: Some("Key".into()),
                release_date: Some("2004-04-28".into()),
                model: Some("PC".into()),
                erogame: Some(false),
            }
        );
    }
}
