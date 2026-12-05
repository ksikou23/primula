use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use tauri::Emitter;

use super::paths::{
    ExecutableIndex, check_comparison, compare_paths, normalize_path, path_in_directory,
};
use super::storage::{database_path, open_existing_database, read_games, update_latest_titles};
use super::{Game, GameResult, LaunchedProcesses, RunningGames};
use crate::windows::processes::launched_descendants;
use crate::windows::{
    ExecutablePathError, enumerate_windows, executable_path, process_creation_time, processes,
};

pub(super) fn find_running_games(
    games: Vec<Game>,
    processes: &[processes::ProcessInfo],
    mut process_path: impl FnMut(u32) -> Result<String, ExecutablePathError>,
) -> GameResult<RunningGames> {
    let comparison_failed = AtomicBool::new(false);
    let index = ExecutableIndex::new(games.iter().map(|game| game.executable_path.as_str()))?;
    let mut running = vec![false; games.len()];
    let mut uncertain = vec![false; games.len()];
    for process in processes {
        let candidates: Vec<usize> = index
            .names(&process.name)?
            .into_iter()
            .filter(|&index| !running[index])
            .collect();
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
        titles_changed: false,
        uncertain_game_ids,
        launched_processes: Default::default(),
    })
}

/// Finds the processes that running games started from their folders, such as the game
/// executable behind an Unreal Engine launcher, leaving out other programs they opened.
pub(super) fn find_launched_processes(
    running: &[Game],
    processes: &[processes::ProcessInfo],
    mut process_path: impl FnMut(u32) -> Result<String, ExecutablePathError>,
    mut created_at: impl FnMut(u32) -> Option<u64>,
) -> GameResult<LaunchedProcesses> {
    let index = ExecutableIndex::new(running.iter().map(|game| game.executable_path.as_str()))?;
    let mut roots = vec![Vec::new(); running.len()];
    let mut root_ids = HashSet::new();
    for process in processes {
        if index.names(&process.name)?.is_empty() {
            continue;
        }
        let Ok(path) = process_path(process.id) else {
            continue;
        };
        for game in index.paths(&path)? {
            roots[game].push(process.id);
            root_ids.insert(process.id);
        }
    }
    let mut launched = Vec::new();
    let mut found = HashSet::new();
    for (game, roots) in running.iter().zip(&roots) {
        let Some(directory) = Path::new(&game.executable_path)
            .parent()
            .and_then(|directory| directory.to_str())
        else {
            continue;
        };
        if roots.is_empty() {
            continue;
        }
        for process_id in launched_descendants(roots, processes, &mut created_at) {
            if root_ids.contains(&process_id) || found.contains(&process_id) {
                continue;
            }
            let Ok(path) = process_path(process_id) else {
                continue;
            };
            if path_in_directory(&path, directory)?
                && let Some(created) = created_at(process_id)
            {
                found.insert(process_id);
                launched.push((process_id, game.game_id.as_str(), created));
            }
        }
    }
    Ok(LaunchedProcesses::new(launched))
}

pub(super) fn list_running(app: &tauri::AppHandle) -> GameResult<RunningGames> {
    let result = list_running_at(&database_path(app)?)?;
    if result.titles_changed {
        if let Err(error) = app.emit("game-titles-changed", ()) {
            eprintln!("Failed to notify game title changes: {error}");
        }
    }
    Ok(result)
}

pub(super) fn list_running_at(path: &Path) -> GameResult<RunningGames> {
    if !path.try_exists()? {
        return Ok(RunningGames {
            games: Vec::new(),
            incomplete: false,
            title_update_failed: false,
            titles_changed: false,
            uncertain_game_ids: Vec::new(),
            launched_processes: Default::default(),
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
            titles_changed: false,
            uncertain_game_ids: Vec::new(),
            launched_processes: Default::default(),
        });
    }
    let processes = processes::list_processes()?;
    let mut running = find_running_games(games, &processes, executable_path)?;
    if !running.games.is_empty() {
        match find_launched_processes(
            &running.games,
            &processes,
            executable_path,
            process_creation_time,
        ) {
            Ok(launched) => running.launched_processes = launched,
            Err(error) => eprintln!("Failed to find processes launched by running games: {error}"),
        }
        let result = (|| -> GameResult<(bool, bool)> {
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
            Ok((incomplete, titles_changed)) => {
                if incomplete {
                    eprintln!("Could not inspect some windows for running games");
                    running.title_update_failed = true;
                }
                running.titles_changed = titles_changed;
            }
            Err(error) => {
                eprintln!("Failed to update latest window titles: {error}");
                running.title_update_failed = true;
            }
        }
    }
    Ok(running)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(id: u32, parent_id: u32, name: &str) -> processes::ProcessInfo {
        processes::ProcessInfo {
            id,
            parent_id,
            name: name.to_owned(),
        }
    }

    fn game(game_id: &str, executable_path: &str) -> Game {
        Game {
            game_id: game_id.to_owned(),
            title: None,
            executable_path: executable_path.to_owned(),
            linked_id: None,
            registered_at: String::new(),
        }
    }

    #[test]
    fn launched_processes_are_descendants_in_the_game_folder() {
        let processes = [
            process(10, 1, "Game.exe"),
            process(11, 10, "Game-Win64-Shipping.exe"),
            process(12, 11, "CrashReporter.exe"),
            process(13, 11, "browser.exe"),
            process(14, 10, "Stale.exe"),
            process(20, 1, "Game.exe"),
            process(21, 20, "Other.exe"),
            process(30, 1, "Other.exe"),
            process(31, 30, "Helper.exe"),
        ];
        let paths = |id| match id {
            10 => Ok(r"C:\Games\UE\Game.exe".to_owned()),
            11 => Ok(r"C:\Games\UE\Game\Binaries\Win64\Game-Win64-Shipping.exe".to_owned()),
            12 => Ok(r"C:\Games\UE\Engine\CrashReporter.exe".to_owned()),
            13 => Ok(r"C:\Browser\browser.exe".to_owned()),
            14 => Ok(r"C:\Games\UE\Stale.exe".to_owned()),
            20 => Ok(r"C:\Elsewhere\Game.exe".to_owned()),
            21 => Ok(r"C:\Elsewhere\Other.exe".to_owned()),
            30 => Ok(r"C:\Games\Other\Other.exe".to_owned()),
            31 => Ok(r"C:\Games\Other\Helper.exe".to_owned()),
            _ => Err(ExecutablePathError::ProcessUnavailable),
        };
        // 14 predates 10, so its parent ID belonged to an exited process.
        let created = |id| Some(if id == 14 { 5 } else { u64::from(id) * 10 });
        let running = [
            game("ue", r"C:\Games\UE\Game.exe"),
            game("other", r"C:\Games\Other\Other.exe"),
        ];
        let launched = find_launched_processes(&running, &processes, paths, created).unwrap();
        assert_eq!(
            launched,
            LaunchedProcesses::new([(11, "ue", 110), (12, "ue", 120), (31, "other", 310)])
        );
        assert_eq!(launched.game_id(11, || Some(110)), Some("ue"));
        assert_eq!(launched.game_id(11, || Some(111)), None);
        assert_eq!(launched.game_id(11, || None), None);
        assert_eq!(launched.game_id(10, || Some(100)), None);
    }
}
