use std::cmp::Ordering;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::paths::{check_comparison, compare_paths, normalize_path};
use super::storage::{database_path, open_existing_database, read_games, update_latest_titles};
use super::{Game, GameResult, RunningGames};
use crate::windows::{ExecutablePathError, enumerate_windows, executable_path, processes};

pub(super) fn find_running_games(
    games: Vec<Game>,
    processes: &[processes::ProcessInfo],
    mut process_path: impl FnMut(u32) -> Result<String, ExecutablePathError>,
) -> GameResult<RunningGames> {
    let comparison_failed = AtomicBool::new(false);
    let names = games
        .iter()
        .map(|game| {
            Path::new(&game.executable_path)
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("Registered executable path has no valid file name")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut running = vec![false; games.len()];
    let mut uncertain = vec![false; games.len()];
    for process in processes {
        let candidates: Vec<usize> = names
            .iter()
            .enumerate()
            .filter_map(|(index, name)| {
                (!running[index]
                    && compare_paths(name, &process.name, &comparison_failed) == Ordering::Equal)
                    .then_some(index)
            })
            .collect();
        check_comparison(&comparison_failed)?;
        if candidates.is_empty() {
            continue;
        }

        let path = match process_path(process.id) {
            Ok(path) => normalize_path(&path)?,
            Err(ExecutablePathError::ProcessUnavailable) => continue,
            Err(error) => {
                eprintln!("Failed to inspect process {}: {error:?}", process.id);
                for index in candidates {
                    uncertain[index] = true;
                }
                continue;
            }
        };
        for index in candidates {
            if compare_paths(&games[index].executable_path, &path, &comparison_failed)
                == Ordering::Equal
            {
                running[index] = true;
            }
        }
        check_comparison(&comparison_failed)?;
    }
    let uncertain_game_ids = games
        .iter()
        .zip(uncertain.iter().zip(&running))
        .filter_map(|(game, (unknown, running))| {
            (*unknown && !running).then(|| game.game_id.clone())
        })
        .collect::<Vec<_>>();
    let incomplete = uncertain
        .iter()
        .zip(&running)
        .any(|(unknown, running)| *unknown && !running);
    Ok(RunningGames {
        games: games
            .into_iter()
            .zip(running)
            .filter_map(|(game, running)| running.then_some(game))
            .collect(),
        incomplete,
        title_update_failed: false,
        uncertain_game_ids,
    })
}

pub(super) fn list_running(app: &tauri::AppHandle) -> GameResult<RunningGames> {
    list_running_at(&database_path(app)?)
}

pub(super) fn list_running_at(path: &Path) -> GameResult<RunningGames> {
    if !path.try_exists()? {
        return Ok(RunningGames {
            games: Vec::new(),
            incomplete: false,
            title_update_failed: false,
            uncertain_game_ids: Vec::new(),
        });
    }
    let (connection, comparison_failed) = open_existing_database(path)?;
    let games = read_games(&connection)?;
    check_comparison(&comparison_failed)?;
    drop(connection);
    if games.is_empty() {
        return Ok(RunningGames {
            games,
            incomplete: false,
            title_update_failed: false,
            uncertain_game_ids: Vec::new(),
        });
    }
    let processes = processes::list_processes()?;
    let mut running = find_running_games(games, &processes, executable_path)?;
    if !running.games.is_empty() {
        let result = (|| -> GameResult<bool> {
            let windows = enumerate_windows().map_err(std::io::Error::other)?;
            let (mut connection, comparison_failed) = open_existing_database(path)?;
            update_latest_titles(
                &mut connection,
                &comparison_failed,
                &running.games,
                &windows,
                &processes,
            )
        })();
        match result {
            Ok(true) => {
                eprintln!("Could not inspect some windows for running games");
                running.title_update_failed = true;
            }
            Ok(false) => {}
            Err(error) => {
                eprintln!("Failed to update latest window titles: {error}");
                running.title_update_failed = true;
            }
        }
    }
    Ok(running)
}
