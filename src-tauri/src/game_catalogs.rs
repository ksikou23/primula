//! Chooses between the local copies of ErogameScape's and VNDB's game lists.

use tauri::Manager;

use crate::{erogamescape, vndb};

/// Brings the copies up to date in the background: ErogameScape's for people who read Japanese,
/// VNDB's for the others, and either once it has been used.
pub(crate) fn refresh(app: &tauri::AppHandle) {
    let result = (|| {
        let japanese = app
            .state::<crate::settings::SettingsState>()
            .get()?
            .shows_japanese();
        if japanese || erogamescape::catalog::exists(app)? {
            erogamescape::catalog::ensure_fresh(app);
        }
        if !japanese || vndb::catalog::exists(app)? {
            vndb::catalog::ensure_fresh(app);
        }
        Ok::<_, String>(())
    })();
    if let Err(error) = result {
        eprintln!("Failed to update the game lists: {error}");
    }
}

/// The position of the first title that is exactly a game's, as `exact_title` of either copy
/// describes. VNDB's is asked only where ErogameScape's cannot answer, as outside Japan.
pub(crate) fn exact_title(
    app: &tauri::AppHandle,
    titles: &[String],
    single_words: bool,
) -> Result<Option<usize>, String> {
    if erogamescape::catalog::is_available(app)? {
        erogamescape::catalog::exact_title(app, titles, single_words)
    } else {
        vndb::catalog::exact_title(app, titles, single_words)
    }
}

/// The title to suggest for a game, or `None` when the copies cannot tell.
pub(crate) fn suggested_title(
    app: &tauri::AppHandle,
    candidates: &[String],
    dlsite_ids: &[String],
) -> Result<Option<String>, String> {
    if erogamescape::catalog::is_available(app)? {
        return erogamescape::catalog::suggested_title(app, candidates, dlsite_ids);
    }
    // It is known to be a game here, so a single word names it well enough.
    Ok(vndb::catalog::exact_title(app, candidates, true)?.map(|index| candidates[index].clone()))
}
