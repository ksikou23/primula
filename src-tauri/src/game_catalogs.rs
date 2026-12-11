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
