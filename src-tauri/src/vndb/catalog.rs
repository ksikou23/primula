//! A local copy of the games on VNDB, searched before VNDB itself: the search there finds
//! nothing once a window title adds a version to the name.
//!
//! Every game is fetched, in order of ID, and the ones that run only on other platforms are left
//! out here: asking VNDB for the Windows games leaves out those with only a demo, and those not
//! released yet. A full refresh resumes from the last page it saved. Games added later are
//! fetched every day, and a full refresh every 30 days picks up what changed.

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use tauri::Manager;

use super::{API_URL, FIELDS, REQUEST_INTERVAL, SearchResult, Vn, VndbState};
use crate::erogamescape::catalog::{
    KeyedGame, SearchHints, is_single_word, rank_games, search_key, without_subtitle,
};

const DATABASE_NAME: &str = "vndb-catalog.sqlite3";
const SCHEMA_VERSION: i64 = 2;
const PAGE_SIZE: usize = 100;
const FULL_REFRESH_DAYS: i64 = 30;
const NEW_GAMES_CHECK_HOURS: i64 = 24;
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(10 * 60);

const SCHEMA: &str = "
CREATE TABLE catalog_games (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    original_title TEXT,
    english_title TEXT,
    brand TEXT,
    original_brand TEXT,
    release_date TEXT,
    refresh INTEGER NOT NULL
);
CREATE TABLE catalog_names (
    id INTEGER NOT NULL,
    name_key TEXT NOT NULL,
    main_key TEXT NOT NULL,
    is_title INTEGER NOT NULL CHECK (is_title IN (0, 1)),
    PRIMARY KEY (id, name_key),
    FOREIGN KEY (id) REFERENCES catalog_games(id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX catalog_titles ON catalog_names (name_key) WHERE is_title = 1;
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

/// Fetches whatever the copy is missing, in the background, unless that is already under way
/// or failed a short while ago.
pub(crate) fn ensure_fresh(app: &tauri::AppHandle) {
    let state = app.state::<CatalogState>();
    match state.failed_at.lock() {
        Ok(failed_at) if failed_at.is_some_and(|at| at.elapsed() < RETRY_AFTER_FAILURE) => return,
        Ok(_) => {}
        Err(error) => {
            eprintln!("Failed to read VNDB catalog state: {error}");
            return;
        }
    }
    if state.syncing.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let vndb = app.state::<VndbState>();
        let result = open(&app).and_then(|mut connection| {
            sync(&mut connection, Utc::now, |after| {
                // Waits without holding the gate, so a search or a link gets its turn.
                std::thread::sleep(REQUEST_INTERVAL);
                fetch_page(&vndb, after)
            })
        });
        let state = app.state::<CatalogState>();
        match state.failed_at.lock() {
            Ok(mut failed_at) => *failed_at = result.as_ref().err().map(|_| Instant::now()),
            Err(error) => eprintln!("Failed to record VNDB catalog state: {error}"),
        }
        if let Err(error) = result {
            eprintln!("VNDB catalog update failed: {error}");
        }
        state.syncing.store(false, Ordering::Release);
    });
}

/// Whether a copy was ever wanted on this PC.
pub(crate) fn exists(app: &tauri::AppHandle) -> Result<bool, String> {
    database_path(app)?.try_exists().map_err(|e| e.to_string())
}

/// Searches the copy. `None` means it cannot answer: no full copy has been saved yet, or the
/// query has nothing to compare.
pub(crate) fn search(
    app: &tauri::AppHandle,
    query: &str,
    hints: &SearchHints,
) -> Result<Option<Vec<SearchResult>>, String> {
    if !exists(app)? {
        return Ok(None);
    }
    search_in(&open(app)?, query, hints)
}

/// The position of the first title that is exactly a game's title, besides spaces, symbols and
/// widths. Other names, such as abbreviations, are too often those of other programs, and so are
/// single English words, which only count with `single_words`. `None` when the copy cannot tell.
pub(crate) fn exact_title(
    app: &tauri::AppHandle,
    titles: &[String],
    single_words: bool,
) -> Result<Option<usize>, String> {
    if !exists(app)? {
        return Ok(None);
    }
    exact_title_in(&open(app)?, titles, single_words)
}

/// The titles of the games with the given IDs, the original one first, without the games the copy
/// does not have.
pub(crate) fn names(
    app: &tauri::AppHandle,
    ids: &[&str],
) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    if ids.is_empty() || !exists(app)? {
        return Ok(Default::default());
    }
    names_in(&open(app)?, ids)
}

fn names_in(
    connection: &Connection,
    ids: &[&str],
) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    let mut statement = connection
        .prepare("SELECT original_title, title, english_title FROM catalog_games WHERE id = ?1")
        .map_err(|e| e.to_string())?;
    let mut names = std::collections::HashMap::new();
    for id in ids {
        let titles = statement
            .query_row([number(id)?], |row| {
                Ok([row.get(0)?, row.get(1)?, row.get::<_, Option<String>>(2)?])
            })
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(titles) = titles {
            names.insert((*id).to_owned(), titles.into_iter().flatten().collect());
        }
    }
    Ok(names)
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
    let mut connection = Connection::open(path).map_err(|e| e.to_string())?;
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    prepare(&mut connection)?;
    Ok(connection)
}

/// Creates the tables. Those of any other version are recreated, as the copy can always be
/// fetched again.
fn prepare(connection: &mut Connection) -> Result<(), String> {
    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(|e| e.to_string())?;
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
    if version(&transaction)? != SCHEMA_VERSION {
        transaction
            .execute_batch(
                "DROP TABLE IF EXISTS catalog_names; DROP TABLE IF EXISTS catalog_games;
                 DROP TABLE IF EXISTS catalog_state;",
            )
            .and_then(|()| transaction.execute_batch(SCHEMA))
            .and_then(|()| transaction.pragma_update(None, "user_version", SCHEMA_VERSION))
            .map_err(|e| e.to_string())?;
    }
    transaction.commit().map_err(|e| e.to_string())
}

fn number(id: &str) -> Result<i64, String> {
    id.strip_prefix('v')
        .and_then(|number| number.parse().ok())
        .ok_or_else(|| format!("Invalid VNDB ID: {id}"))
}

/// Games VNDB lists no platform for have only a demo or are not released yet, and may be played
/// on a PC.
fn runs_on_pc(game: &Vn) -> bool {
    game.platforms.is_empty()
        || game
            .platforms
            .iter()
            .any(|platform| platform == "win" || platform == "web")
}

/// Fetches the games after the ID. Also tells whether more follow them.
fn fetch_page(state: &VndbState, after: i64) -> Result<(bool, Vec<Vn>), String> {
    let mut gate = state.gate.lock().map_err(|e| e.to_string())?;
    let body = serde_json::json!({
        // VNDB rejects "v0" as an ID, so the first ID wanted is named instead of the last one seen.
        "filters": ["id", ">=", format!("v{}", after + 1)],
        "fields": FIELDS,
        "sort": "id",
        "results": PAGE_SIZE,
    });
    state
        .post(&mut gate, &body, API_URL, super::parse_response)
        .map_err(|error| format!("{error:?}"))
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
        refresh: i64,
        after: i64,
    },
    Done,
}

fn next_step(connection: &Connection, now: DateTime<Utc>) -> Result<Step, String> {
    let (refresh, cursor, refreshed_at, checked_at, last) = connection
        .query_row(
            "SELECT refresh, cursor, refreshed_at, checked_at,
                 (SELECT COALESCE(MAX(id), 0) FROM catalog_games)
             FROM catalog_state WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)?,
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
        return Ok(Step::NewGames {
            refresh,
            after: last,
        });
    }
    Ok(Step::Done)
}

/// Fetches pages until the copy is up to date. Each page is saved on its own, so a failure
/// keeps the pages saved before it.
fn sync(
    connection: &mut Connection,
    now: impl Fn() -> DateTime<Utc>,
    mut fetch: impl FnMut(i64) -> Result<(bool, Vec<Vn>), String>,
) -> Result<(), String> {
    let mut new_after = None;
    loop {
        let step = next_step(connection, now())?;
        let (refresh, after, full) = match step {
            Step::Full { refresh, after } => (refresh, after, true),
            // The last games seen may all have been left out of the copy.
            Step::NewGames { refresh, after } => (refresh, new_after.unwrap_or(after), false),
            Step::Done => return Ok(()),
        };
        let (more, games) = fetch(after)?;
        let mut last = after;
        for game in &games {
            let id = number(&game.id)?;
            if id <= last {
                return Err("Catalog page went backwards".into());
            }
            last = id;
        }
        if more && games.is_empty() {
            return Err("Empty catalog page with more results".into());
        }
        let time = now().to_rfc3339();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        save_games(&transaction, &games, refresh)?;
        match (full, more) {
            (true, true) => transaction.execute(
                "UPDATE catalog_state SET refresh = ?1, cursor = ?2 WHERE id = 1",
                params![refresh, last],
            ),
            (true, false) => transaction
                .execute("DELETE FROM catalog_games WHERE refresh < ?1", [refresh])
                .and_then(|_| {
                    transaction.execute(
                        "UPDATE catalog_state SET refresh = ?1, cursor = NULL,
                             refreshed_at = ?2, checked_at = ?2 WHERE id = 1",
                        params![refresh, time],
                    )
                }),
            (false, true) => {
                new_after = Some(last);
                Ok(0)
            }
            (false, false) => transaction.execute(
                "UPDATE catalog_state SET checked_at = ?1 WHERE id = 1",
                [time],
            ),
        }
        .map_err(|e| e.to_string())?;
        transaction.commit().map_err(|e| e.to_string())?;
    }
}

fn save_games(transaction: &Transaction<'_>, games: &[Vn], refresh: i64) -> Result<(), String> {
    for game in games.iter().filter(|game| runs_on_pc(game)) {
        save_game(transaction, number(&game.id)?, game, refresh).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn save_game(
    transaction: &Transaction<'_>,
    id: i64,
    game: &Vn,
    refresh: i64,
) -> rusqlite::Result<()> {
    let result = SearchResult::from(game);
    // Its names go with it.
    transaction
        .prepare_cached("DELETE FROM catalog_games WHERE id = ?1")?
        .execute([id])?;
    transaction
        .prepare_cached(
            "INSERT INTO catalog_games (id, title, original_title, english_title, brand,
                 original_brand, release_date, refresh) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?
        .execute(params![
            id,
            result.title,
            result.original_title,
            result.english_title,
            result.brand,
            result.original_brand,
            result.release_date,
            refresh,
        ])?;
    // A name listed twice is kept as a title, as those come first.
    let titles = [
        Some(result.title.as_str()),
        result.original_title.as_deref(),
        result.english_title.as_deref(),
    ];
    let others = game
        .titles
        .iter()
        .flat_map(|title| std::iter::once(&title.title).chain(&title.latin))
        .chain(&game.aliases)
        .map(String::as_str);
    let names = titles
        .into_iter()
        .flatten()
        .map(|name| (name, true))
        .chain(others.map(|name| (name, false)));
    let mut statement = transaction.prepare_cached(
        "INSERT OR IGNORE INTO catalog_names (id, name_key, main_key, is_title)
             VALUES (?1, ?2, ?3, ?4)",
    )?;
    for (name, is_title) in names {
        let key = search_key(name);
        // A single character names too many things.
        if key.chars().count() > 1 {
            statement.execute(params![
                id,
                key,
                search_key(without_subtitle(name)),
                is_title
            ])?;
        }
    }
    Ok(())
}

fn is_complete(connection: &Connection) -> Result<bool, String> {
    connection
        .query_row(
            "SELECT refreshed_at IS NOT NULL FROM catalog_state WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())
}

/// Searches every name of the games, as `rank_games` describes; a game found by several of its
/// names is listed at the best of them.
fn search_in(
    connection: &Connection,
    query: &str,
    hints: &SearchHints,
) -> Result<Option<Vec<SearchResult>>, String> {
    if !is_complete(connection)? {
        return Ok(None);
    }
    let names = load_names(connection).map_err(|e| e.to_string())?;
    let Some(order) = rank_games(&names, query, hints) else {
        return Ok(None);
    };
    let mut seen = HashSet::new();
    let mut statement = connection
        .prepare(
            "SELECT title, original_title, english_title, brand, original_brand, release_date
             FROM catalog_games WHERE id = ?1",
        )
        .map_err(|e| e.to_string())?;
    order
        .into_iter()
        .map(|index| names[index].result.id)
        .filter(|id| seen.insert(*id))
        .map(|id| {
            statement.query_row([id], |row| {
                Ok(SearchResult {
                    id: format!("v{id}"),
                    title: row.get(0)?,
                    original_title: row.get(1)?,
                    english_title: row.get(2)?,
                    brand: row.get(3)?,
                    original_brand: row.get(4)?,
                    release_date: row.get(5)?,
                })
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
        .map_err(|e| e.to_string())
}

fn exact_title_in(
    connection: &Connection,
    titles: &[String],
    single_words: bool,
) -> Result<Option<usize>, String> {
    if !is_complete(connection)? {
        return Ok(None);
    }
    let mut statement = connection
        .prepare("SELECT EXISTS(SELECT 1 FROM catalog_names WHERE name_key = ?1 AND is_title = 1)")
        .map_err(|e| e.to_string())?;
    for (index, title) in titles.iter().enumerate() {
        if !single_words && is_single_word(title) {
            continue;
        }
        let found: bool = statement
            .query_row([search_key(title)], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        if found {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

fn load_names(connection: &Connection) -> rusqlite::Result<Vec<KeyedGame>> {
    connection
        .prepare(
            "SELECT n.id, COALESCE(g.original_brand, g.brand, ''), COALESCE(g.release_date, ''),
                 n.name_key, n.main_key
             FROM catalog_names n JOIN catalog_games g ON g.id = n.id",
        )?
        .query_map([], |row| {
            Ok(KeyedGame::new(
                crate::erogamescape::SearchResult {
                    id: row.get(0)?,
                    title: String::new(),
                    label: None,
                    brand: row.get(1)?,
                    release_date: row.get(2)?,
                },
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::{Producer, VnTitle};
    use super::*;
    use std::cell::RefCell;

    fn database() -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        prepare(&mut connection).unwrap();
        connection
    }

    fn game(id: i64, title: &str) -> Vn {
        Vn {
            id: format!("v{id}"),
            title: title.into(),
            alttitle: None,
            aliases: Vec::new(),
            titles: Vec::new(),
            released: None,
            length_minutes: None,
            platforms: vec!["win".into()],
            image: None,
            developers: Vec::new(),
        }
    }

    fn day(day: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(day * 24 * 60 * 60, 0).unwrap()
    }

    fn found(connection: &Connection, query: &str) -> Vec<String> {
        search_in(connection, query, &SearchHints::default())
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|game| game.id)
            .collect()
    }

    fn ids(connection: &Connection) -> Vec<i64> {
        connection
            .prepare("SELECT id FROM catalog_games ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn names_games_by_id_with_the_original_title_first() {
        let connection = database();
        connection
            .execute_batch(
                "INSERT INTO catalog_games (id, title, original_title, refresh)
                 VALUES (1, 'Game A', 'ゲームA', 1), (2, 'Game B', NULL, 1);",
            )
            .unwrap();
        let names = names_in(&connection, &["v1", "v2", "v9"]).unwrap();
        assert_eq!(names.len(), 2);
        assert_eq!(names["v1"], ["ゲームA", "Game A"]);
        assert_eq!(names["v2"], ["Game B"]);
    }

    #[test]
    fn games_are_found_once_by_any_of_their_names() {
        let mut db = database();
        sync(
            &mut db,
            || day(100),
            |_| {
                let mut first = game(1, "Kaze no Toudai");
                first.alttitle = Some("風の灯台".into());
                first.aliases = vec!["KazeTou".into(), "K".into()];
                first.titles = vec![VnTitle {
                    lang: "en".into(),
                    title: "Lighthouse of the Wind".into(),
                    latin: None,
                }];
                first.released = Some("2025-10".into());
                first.developers = vec![Producer {
                    id: "p1".into(),
                    name: "Brand".into(),
                    original: Some("ブランド".into()),
                }];
                Ok((false, vec![first, game(2, "Another Story")]))
            },
        )
        .unwrap();
        for query in [
            "風の灯台",
            "風の灯台 Ver1.02",
            "kaze no toudai",
            "Lighthouse of the Wind",
            "KazeTou",
        ] {
            assert_eq!(found(&db, query), ["v1"], "{query}");
        }
        let results = search_in(&db, "風の灯台", &SearchHints::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            results,
            [SearchResult {
                id: "v1".into(),
                title: "Kaze no Toudai".into(),
                original_title: Some("風の灯台".into()),
                english_title: Some("Lighthouse of the Wind".into()),
                brand: Some("Brand".into()),
                original_brand: Some("ブランド".into()),
                release_date: Some("2025-10".into()),
            }]
        );
    }

    #[test]
    fn exact_titles_leave_out_other_names_and_single_words() {
        let mut db = database();
        let exact = |db: &Connection, title: &str, single_words| {
            exact_title_in(db, &["Unknown".into(), title.into()], single_words).unwrap()
        };
        assert_eq!(exact(&db, "Kaze no Toudai", false), None);
        sync(
            &mut db,
            || day(100),
            |_| {
                let mut first = game(1, "Kaze no Toudai");
                first.alttitle = Some("風の灯台".into());
                first.titles = vec![VnTitle {
                    lang: "en".into(),
                    title: "Lighthouse of the Wind".into(),
                    latin: None,
                }];
                first.aliases = vec!["Kaze Tou".into(), "風の灯台".into()];
                Ok((false, vec![first, game(2, "Lantern")]))
            },
        )
        .unwrap();
        for title in ["KAZE no Toudai", "風の灯台", "Lighthouse of the Wind"] {
            assert_eq!(exact(&db, title, false), Some(1), "{title}");
        }
        assert_eq!(exact(&db, "Kaze Tou", false), None);
        assert_eq!(exact(&db, "Kaze no", false), None);
        assert_eq!(exact(&db, "Lantern", false), None);
        assert_eq!(exact(&db, "Lantern", true), Some(1));
    }

    #[test]
    fn only_games_for_other_platforms_are_left_out() {
        let mut db = database();
        sync(
            &mut db,
            || day(100),
            |_| {
                let mut unreleased = game(1, "Unreleased");
                unreleased.platforms = Vec::new();
                let mut console = game(2, "Console");
                console.platforms = vec!["swi".into(), "ps4".into()];
                let mut both = game(3, "Both");
                both.platforms = vec!["swi".into(), "win".into()];
                Ok((false, vec![unreleased, console, both]))
            },
        )
        .unwrap();
        assert_eq!(ids(&db), [1, 3]);
    }

    #[test]
    fn full_refresh_resumes_after_a_failure_and_removes_missing_games() {
        let mut db = database();
        let asked = RefCell::new(Vec::new());
        let result = sync(
            &mut db,
            || day(100),
            |after| {
                asked.borrow_mut().push(after);
                match after {
                    0 => Ok((true, vec![game(1, "First"), game(5, "Fifth")])),
                    _ => Err("offline".into()),
                }
            },
        );
        assert!(result.is_err());
        assert!(
            search_in(&db, "First", &SearchHints::default())
                .unwrap()
                .is_none()
        );
        sync(
            &mut db,
            || day(100),
            |after| {
                asked.borrow_mut().push(after);
                Ok((false, vec![game(7, "Seventh")]))
            },
        )
        .unwrap();
        assert_eq!(*asked.borrow(), [0, 5, 5]);
        assert_eq!(ids(&db), [1, 5, 7]);

        sync(
            &mut db,
            || day(130),
            |_| Ok((false, vec![game(5, "Renamed")])),
        )
        .unwrap();
        assert_eq!(ids(&db), [5]);
        assert_eq!(found(&db, "Renamed"), ["v5"]);
        assert!(found(&db, "Fifth").is_empty());
    }

    #[test]
    fn new_games_are_fetched_daily_past_games_left_out() {
        let mut db = database();
        sync(
            &mut db,
            || day(100),
            |_| Ok((false, vec![game(1, "First")])),
        )
        .unwrap();
        sync(&mut db, || day(100), |_| panic!("nothing is due")).unwrap();
        let asked = RefCell::new(Vec::new());
        sync(
            &mut db,
            || day(101),
            |after| {
                asked.borrow_mut().push(after);
                let mut console = game(2, "Console");
                console.platforms = vec!["swi".into()];
                Ok(match after {
                    1 => (true, vec![console]),
                    _ => (false, vec![game(3, "Third")]),
                })
            },
        )
        .unwrap();
        assert_eq!(*asked.borrow(), [1, 2]);
        assert_eq!(ids(&db), [1, 3]);
    }

    #[test]
    fn pages_that_go_backwards_are_rejected() {
        let mut db = database();
        let page = vec![game(2, "Second"), game(1, "First")];
        let mut page = Some(page);
        assert!(sync(&mut db, || day(100), |_| Ok((false, page.take().unwrap()))).is_err());
        assert!(sync(&mut db, || day(100), |_| Ok((true, Vec::new()))).is_err());
    }

    #[test]
    #[ignore = "reads VNDB"]
    fn live_pages_are_readable() {
        let state = super::super::tests::test_state();
        let (more, games) = fetch_page(&state, 0).unwrap();
        assert!(more);
        assert_eq!(games.len(), PAGE_SIZE);
        assert!(number(&games[0].id).unwrap() < number(&games[99].id).unwrap());
    }
}
