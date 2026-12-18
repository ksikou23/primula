use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum BrandSelection {
    Auto,
    Local {
        id: String,
    },
    Erogamescape {
        id: String,
    },
    /// Only ever the automatic brand of a game, never chosen by hand.
    Vndb {
        id: String,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Brand {
    kind: &'static str,
    id: String,
    name: Option<String>,
    /// The name for people who do not read Japanese, when it differs from `name`.
    romanized_name: Option<String>,
    furigana: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameBrand {
    game_id: String,
    selection: BrandSelection,
    effective: Option<BrandSelection>,
    /// The brand for people who do not read Japanese, when it differs from `effective`.
    romanized_effective: Option<BrandSelection>,
}

#[derive(Serialize)]
pub(crate) struct BrandSnapshot {
    brands: Vec<Brand>,
    games: Vec<GameBrand>,
}

impl BrandSnapshot {
    /// The game's brand, and the one for people who do not read Japanese when it is another.
    pub(crate) fn into_game_brands(self, game_id: &str) -> (Option<Brand>, Option<Brand>) {
        let Some(game) = self.games.into_iter().find(|game| game.game_id == game_id) else {
            return (None, None);
        };
        let is = |brand: &Brand, selection: &Option<BrandSelection>| match selection {
            Some(BrandSelection::Local { id }) => brand.kind == "local" && brand.id == *id,
            Some(BrandSelection::Erogamescape { id }) => {
                brand.kind == "erogamescape" && brand.id == *id
            }
            Some(BrandSelection::Vndb { id }) => brand.kind == "vndb" && brand.id == *id,
            Some(BrandSelection::Auto) | None => false,
        };
        let (mut effective, mut romanized) = (None, None);
        for brand in self.brands {
            if is(&brand, &game.effective) {
                effective = Some(brand);
            } else if is(&brand, &game.romanized_effective) {
                romanized = Some(brand);
            }
        }
        (effective, romanized)
    }
}

#[cfg(target_os = "windows")]
pub(crate) mod storage {
    use super::{Brand, BrandSelection, BrandSnapshot, GameBrand};
    use rusqlite::{Connection, TransactionBehavior, params};

    fn error(error: impl std::fmt::Display) -> String {
        eprintln!("Brand database operation failed: {error}");
        "database_error".to_owned()
    }

    fn name_and_key(name: &str) -> Result<(String, String), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("invalid_name".to_owned());
        }
        Ok((name.to_owned(), name.to_ascii_lowercase()))
    }

    fn normalized_reading(furigana: &str) -> Option<&str> {
        let trimmed = furigana.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    }

    pub(super) fn snapshot(connection: &mut Connection) -> Result<BrandSnapshot, String> {
        let transaction = connection.transaction().map_err(error)?;
        let result = read_snapshot(&transaction)?;
        transaction.commit().map_err(error)?;
        Ok(result)
    }

    pub(crate) fn read_snapshot(connection: &Connection) -> Result<BrandSnapshot, String> {
        let mut brands = Vec::new();
        let mut local = connection
            .prepare("SELECT brand_id, name, furigana FROM local_brands")
            .map_err(error)?;
        for row in local
            .query_map([], |row| {
                Ok(Brand {
                    kind: "local",
                    id: row.get(0)?,
                    name: row.get(1)?,
                    romanized_name: None,
                    furigana: row.get(2)?,
                })
            })
            .map_err(error)?
        {
            brands.push(row.map_err(error)?);
        }
        let mut remote = connection
            .prepare("SELECT erogamescape_brand_id, brand_name, furigana FROM erogamescape_brands")
            .map_err(error)?;
        for row in remote
            .query_map([], |row| {
                Ok(Brand {
                    kind: "erogamescape",
                    id: row.get::<_, i64>(0)?.to_string(),
                    name: row.get(1)?,
                    romanized_name: None,
                    furigana: row.get(2)?,
                })
            })
            .map_err(error)?
        {
            brands.push(row.map_err(error)?);
        }
        let mut vndb = connection
            .prepare("SELECT id, name, original FROM vndb_producers")
            .map_err(error)?;
        for row in vndb
            .query_map([], |row| {
                let name: String = row.get(1)?;
                let original: Option<String> = row.get(2)?;
                let (name, romanized_name) = match original {
                    Some(original) if original != name => (original, Some(name)),
                    _ => (name, None),
                };
                Ok(Brand {
                    kind: "vndb",
                    id: row.get(0)?,
                    name: Some(name),
                    romanized_name,
                    furigana: None,
                })
            })
            .map_err(error)?
        {
            brands.push(row.map_err(error)?);
        }
        let mut statement = connection.prepare(
            "SELECT g.game_id, o.local_brand_id, o.erogamescape_brand_id, e.erogamescape_brand_id,
                    v.developer_id
             FROM games g
             LEFT JOIN game_brand_overrides o ON o.game_id = g.game_id
             LEFT JOIN game_erogamescape_links l ON l.game_id = g.game_id
             LEFT JOIN erogamescape_games e ON e.erogamescape_game_id = l.erogamescape_game_id
             LEFT JOIN game_vndb_links d ON d.game_id = g.game_id
             LEFT JOIN vndb_vn v ON v.id = COALESCE(d.vndb_id, e.vndb_id)"
        ).map_err(error)?;
        let games = statement
            .query_map([], |row| {
                let local: Option<String> = row.get(1)?;
                let manual: Option<i64> = row.get(2)?;
                let automatic: Option<i64> = row.get(3)?;
                let developer = row
                    .get::<_, Option<String>>(4)?
                    .map(|id| BrandSelection::Vndb { id });
                let selection = if let Some(id) = local {
                    BrandSelection::Local { id }
                } else if let Some(id) = manual {
                    BrandSelection::Erogamescape { id: id.to_string() }
                } else {
                    BrandSelection::Auto
                };
                let (effective, romanized_effective) = match &selection {
                    BrandSelection::Auto => (
                        automatic
                            .map(|id| BrandSelection::Erogamescape { id: id.to_string() })
                            .or_else(|| developer.clone()),
                        developer,
                    ),
                    other => (Some(other.clone()), None),
                };
                Ok(GameBrand {
                    game_id: row.get(0)?,
                    selection,
                    romanized_effective: romanized_effective
                        .filter(|brand| effective.as_ref() != Some(brand)),
                    effective,
                })
            })
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        Ok(BrandSnapshot { brands, games })
    }

    pub(super) fn save(
        connection: &mut Connection,
        id: Option<&str>,
        name: &str,
        furigana: &str,
    ) -> Result<(), String> {
        let (name, key) = name_and_key(name)?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        let duplicate: bool = transaction
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM local_brands WHERE name_key = ?1 AND brand_id != ?2)",
                params![key, id.unwrap_or("")],
                |row| row.get(0),
            )
            .map_err(error)?;
        if duplicate {
            return Err("duplicate_name".to_owned());
        }
        match id {
            Some(id) => {
                let updated = transaction.execute(
                    "UPDATE local_brands SET name = ?1, name_key = ?2, furigana = ?3 WHERE brand_id = ?4",
                    params![name, key, normalized_reading(furigana), id],
                ).map_err(error)?;
                if updated == 0 {
                    return Err("not_found".to_owned());
                }
            }
            None => {
                transaction.execute(
                    "INSERT INTO local_brands (brand_id, name, name_key, furigana) VALUES (?1, ?2, ?3, ?4)",
                    params![uuid::Uuid::new_v4().to_string(), name, key, normalized_reading(furigana)],
                ).map_err(error)?;
            }
        }
        transaction.commit().map_err(error)
    }

    pub(super) fn delete(connection: &mut Connection, id: &str) -> Result<(), String> {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        let used: bool = transaction
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM game_brand_overrides WHERE local_brand_id = ?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(error)?;
        if used {
            return Err("brand_in_use".to_owned());
        }
        if transaction
            .execute("DELETE FROM local_brands WHERE brand_id = ?1", [id])
            .map_err(error)?
            == 0
        {
            return Err("not_found".to_owned());
        }
        transaction.commit().map_err(error)
    }

    pub(super) fn assign(
        connection: &mut Connection,
        game_id: &str,
        selection: BrandSelection,
    ) -> Result<(), String> {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        let exists: bool = transaction
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM games WHERE game_id = ?1)",
                [game_id],
                |row| row.get(0),
            )
            .map_err(error)?;
        if !exists {
            return Err("not_found".to_owned());
        }
        match selection {
            BrandSelection::Vndb { .. } => return Err("invalid_brand".to_owned()),
            BrandSelection::Auto => {
                transaction
                    .execute(
                        "DELETE FROM game_brand_overrides WHERE game_id = ?1",
                        [game_id],
                    )
                    .map_err(error)?;
            }
            BrandSelection::Local { id } => {
                let exists: bool = transaction
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM local_brands WHERE brand_id = ?1)",
                        [&id],
                        |row| row.get(0),
                    )
                    .map_err(error)?;
                if !exists {
                    return Err("not_found".to_owned());
                }
                transaction.execute(
                    "INSERT INTO game_brand_overrides (game_id, local_brand_id, erogamescape_brand_id) VALUES (?1, ?2, NULL)
                     ON CONFLICT(game_id) DO UPDATE SET local_brand_id = excluded.local_brand_id, erogamescape_brand_id = NULL",
                    params![game_id, id],
                ).map_err(error)?;
            }
            BrandSelection::Erogamescape { id } => {
                let id = id.parse::<i64>().map_err(|_| "invalid_brand".to_owned())?;
                let exists: bool = transaction.query_row("SELECT EXISTS(SELECT 1 FROM erogamescape_brands WHERE erogamescape_brand_id = ?1)", [id], |row| row.get(0)).map_err(error)?;
                if !exists {
                    return Err("not_found".to_owned());
                }
                transaction.execute(
                    "INSERT INTO game_brand_overrides (game_id, local_brand_id, erogamescape_brand_id) VALUES (?1, NULL, ?2)
                     ON CONFLICT(game_id) DO UPDATE SET local_brand_id = NULL, erogamescape_brand_id = excluded.erogamescape_brand_id",
                    params![game_id, id],
                ).map_err(error)?;
            }
        }
        transaction.commit().map_err(error)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn database() -> Connection {
            let db = Connection::open_in_memory().unwrap();
            db.execute_batch(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE games (game_id TEXT PRIMARY KEY);
                 CREATE TABLE erogamescape_brands (erogamescape_brand_id INTEGER PRIMARY KEY, brand_name TEXT, furigana TEXT);
                 CREATE TABLE erogamescape_games (erogamescape_game_id INTEGER PRIMARY KEY, erogamescape_brand_id INTEGER, vndb_id TEXT);
                 CREATE TABLE vndb_vn (id TEXT PRIMARY KEY, developer_id TEXT);
                 CREATE TABLE vndb_producers (id TEXT PRIMARY KEY, name TEXT NOT NULL, original TEXT);
                 CREATE TABLE game_erogamescape_links (game_id TEXT PRIMARY KEY, erogamescape_game_id INTEGER);
                 CREATE TABLE game_vndb_links (game_id TEXT PRIMARY KEY, vndb_id TEXT);
                 CREATE TABLE local_brands (brand_id TEXT PRIMARY KEY, name TEXT NOT NULL, name_key TEXT NOT NULL UNIQUE, furigana TEXT);
                 CREATE TABLE game_brand_overrides (
                   game_id TEXT PRIMARY KEY, local_brand_id TEXT, erogamescape_brand_id INTEGER,
                   CHECK ((local_brand_id IS NOT NULL) != (erogamescape_brand_id IS NOT NULL)),
                   FOREIGN KEY (game_id) REFERENCES games(game_id) ON DELETE CASCADE,
                   FOREIGN KEY (local_brand_id) REFERENCES local_brands(brand_id) ON DELETE RESTRICT,
                   FOREIGN KEY (erogamescape_brand_id) REFERENCES erogamescape_brands(erogamescape_brand_id) ON DELETE RESTRICT);
                 INSERT INTO games VALUES ('linked'), ('unlinked');
                 INSERT INTO erogamescape_brands VALUES (1, 'External', NULL), (2, 'Other', NULL);
                 INSERT INTO erogamescape_games VALUES (10, 1, NULL);
                 INSERT INTO game_erogamescape_links VALUES ('linked', 10);"
            ).unwrap();
            db
        }

        #[test]
        fn local_names_are_trimmed_and_unique_case_insensitively() {
            let mut db = database();
            assert_eq!(save(&mut db, None, "　 ", ""), Err("invalid_name".into()));
            save(&mut db, None, " Brand ", " よみ ").unwrap();
            assert_eq!(
                save(&mut db, None, "brand", ""),
                Err("duplicate_name".into())
            );
            save(&mut db, None, "Ｂｒａｎｄ", "").unwrap();
            let (id, name, reading): (String, String, String) = db
                .query_row(
                    "SELECT brand_id, name, furigana FROM local_brands WHERE name_key = 'brand'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!((name.as_str(), reading.as_str()), ("Brand", "よみ"));
            save(&mut db, Some(&id), "BRAND", "").unwrap();
            assert_eq!(
                save(&mut db, Some(&id), "Ｂｒａｎｄ", ""),
                Err("duplicate_name".into())
            );
        }

        #[test]
        fn manual_brands_override_automatic_and_survive_unlinking() {
            let mut db = database();
            save(&mut db, None, "Local", "").unwrap();
            let local: String = db
                .query_row("SELECT brand_id FROM local_brands", [], |row| row.get(0))
                .unwrap();
            assign(
                &mut db,
                "unlinked",
                BrandSelection::Erogamescape { id: "2".into() },
            )
            .unwrap();
            assign(
                &mut db,
                "linked",
                BrandSelection::Local { id: local.clone() },
            )
            .unwrap();
            let state = snapshot(&mut db).unwrap();
            let linked = state
                .games
                .iter()
                .find(|game| game.game_id == "linked")
                .unwrap();
            assert_eq!(
                linked.effective,
                Some(BrandSelection::Local { id: local.clone() })
            );
            let unlinked = state
                .games
                .iter()
                .find(|game| game.game_id == "unlinked")
                .unwrap();
            assert_eq!(
                unlinked.effective,
                Some(BrandSelection::Erogamescape { id: "2".into() })
            );
            assert_eq!(delete(&mut db, &local), Err("brand_in_use".into()));
            db.execute(
                "DELETE FROM game_erogamescape_links WHERE game_id = 'linked'",
                [],
            )
            .unwrap();
            assert_eq!(
                snapshot(&mut db)
                    .unwrap()
                    .games
                    .iter()
                    .find(|game| game.game_id == "linked")
                    .unwrap()
                    .effective,
                Some(BrandSelection::Local { id: local.clone() })
            );
            assign(&mut db, "linked", BrandSelection::Auto).unwrap();
            assert_eq!(
                snapshot(&mut db)
                    .unwrap()
                    .games
                    .iter()
                    .find(|game| game.game_id == "linked")
                    .unwrap()
                    .effective,
                None
            );
            delete(&mut db, &local).unwrap();
            assert!(
                assign(
                    &mut db,
                    "unlinked",
                    BrandSelection::Erogamescape { id: "999".into() }
                )
                .is_err()
            );
            assert_eq!(
                snapshot(&mut db)
                    .unwrap()
                    .games
                    .iter()
                    .find(|game| game.game_id == "unlinked")
                    .unwrap()
                    .effective,
                Some(BrandSelection::Erogamescape { id: "2".into() })
            );
        }

        #[test]
        fn vndb_developers_stand_in_for_missing_brands_and_name_them_in_latin_script() {
            let mut db = database();
            db.execute_batch(
                "INSERT INTO vndb_producers VALUES ('p1', 'Brand', 'ブランド');
                 INSERT INTO vndb_vn VALUES ('v1', 'p1');
                 UPDATE erogamescape_games SET vndb_id = 'v1';",
            )
            .unwrap();
            let vndb = Some(BrandSelection::Vndb { id: "p1".into() });
            let linked = |db: &mut Connection| {
                snapshot(db)
                    .unwrap()
                    .games
                    .into_iter()
                    .find(|game| game.game_id == "linked")
                    .unwrap()
            };
            let game = linked(&mut db);
            assert_eq!(
                game.effective,
                Some(BrandSelection::Erogamescape { id: "1".into() })
            );
            assert_eq!(game.romanized_effective, vndb);
            let brands = snapshot(&mut db).unwrap().brands;
            let brand = brands.iter().find(|brand| brand.kind == "vndb").unwrap();
            assert_eq!(brand.name.as_deref(), Some("ブランド"));
            assert_eq!(brand.romanized_name.as_deref(), Some("Brand"));

            db.execute(
                "UPDATE erogamescape_games SET erogamescape_brand_id = NULL",
                [],
            )
            .unwrap();
            let game = linked(&mut db);
            assert_eq!(game.effective, vndb);
            assert_eq!(game.romanized_effective, None);

            assign(
                &mut db,
                "linked",
                BrandSelection::Erogamescape { id: "2".into() },
            )
            .unwrap();
            assert_eq!(linked(&mut db).romanized_effective, None);
            assert!(assign(&mut db, "linked", BrandSelection::Vndb { id: "p1".into() }).is_err());
        }

        #[test]
        fn automatic_brands_follow_remote_changes_and_game_deletion_clears_override() {
            let mut db = database();
            assert_eq!(
                snapshot(&mut db)
                    .unwrap()
                    .games
                    .iter()
                    .find(|game| game.game_id == "linked")
                    .unwrap()
                    .effective,
                Some(BrandSelection::Erogamescape { id: "1".into() })
            );
            db.execute("UPDATE erogamescape_games SET erogamescape_brand_id = 2 WHERE erogamescape_game_id = 10", []).unwrap();
            assert_eq!(
                snapshot(&mut db)
                    .unwrap()
                    .games
                    .iter()
                    .find(|game| game.game_id == "linked")
                    .unwrap()
                    .effective,
                Some(BrandSelection::Erogamescape { id: "2".into() })
            );
            save(&mut db, None, "Local", "").unwrap();
            let id: String = db
                .query_row("SELECT brand_id FROM local_brands", [], |row| row.get(0))
                .unwrap();
            assign(&mut db, "linked", BrandSelection::Local { id: id.clone() }).unwrap();
            db.execute("DELETE FROM games WHERE game_id = 'linked'", [])
                .unwrap();
            delete(&mut db, &id).unwrap();
        }
    }
}

#[cfg(target_os = "windows")]
fn database(app: &tauri::AppHandle) -> Result<rusqlite::Connection, String> {
    let path = crate::games::storage::database_path(app).map_err(|error| error.to_string())?;
    crate::games::storage::open_existing_database(&path)
        .map(|(connection, _)| connection)
        .map_err(|error| {
            eprintln!("Failed to open brand database: {error}");
            "database_error".to_owned()
        })
}

#[tauri::command]
pub(crate) async fn get_brands(app: tauri::AppHandle) -> Result<BrandSnapshot, String> {
    #[cfg(target_os = "windows")]
    {
        storage::snapshot(&mut database(&app)?)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn save_local_brand(
    app: tauri::AppHandle,
    id: Option<String>,
    name: String,
    furigana: String,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        storage::save(&mut database(&app)?, id.as_deref(), &name, &furigana)?;
        crate::games::notify_game_data_changed(&app);
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, id, name, furigana);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn delete_local_brand(app: tauri::AppHandle, id: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        storage::delete(&mut database(&app)?, &id)?;
        crate::games::notify_game_data_changed(&app);
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, id);
        Err("unsupported_platform".to_owned())
    }
}

#[tauri::command]
pub(crate) async fn set_game_brand(
    app: tauri::AppHandle,
    game_id: String,
    selection: BrandSelection,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        storage::assign(&mut database(&app)?, &game_id, selection)?;
        crate::games::notify_game_data_changed(&app);
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, game_id, selection);
        Err("unsupported_platform".to_owned())
    }
}
