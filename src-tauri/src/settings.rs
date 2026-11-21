use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{Manager, State};

use crate::playtime::PlaytimeSettings;

const SETTINGS_FILE: &str = "settings.json";

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Language {
    #[default]
    System,
    En,
    Ja,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Theme {
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UiSettings {
    language: Language,
    theme: Theme,
    accent_color: String,
    auto_refresh: bool,
    hidden_executables: Vec<String>,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            language: Language::default(),
            theme: Theme::default(),
            accent_color: "#8563d6".to_owned(),
            auto_refresh: true,
            hidden_executables: [
                "primula.exe",
                "explorer.exe",
                "taskmgr.exe",
                "systemsettings.exe",
                "windowsterminal.exe",
                "notepad.exe",
                "msedge.exe",
                "chrome.exe",
                "brave.exe",
                "firefox.exe",
                "winword.exe",
                "excel.exe",
                "powerpnt.exe",
                "outlook.exe",
                "onenote.exe",
                "msaccess.exe",
                "mspub.exe",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppSettings {
    pub(crate) tray_enabled: bool,
    pub(crate) playtime: PlaytimeSettings,
    ui: UiSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            tray_enabled: true,
            playtime: PlaytimeSettings::default(),
            ui: UiSettings::default(),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "key", content = "value", rename_all = "camelCase")]
pub(crate) enum UiSetting {
    Language(Language),
    Theme(Theme),
    AccentColor(String),
    AutoRefresh(bool),
    HiddenExecutables(Vec<String>),
}

pub(crate) struct SettingsState {
    path: PathBuf,
    settings: Mutex<Result<AppSettings, String>>,
}

fn load_settings(path: &Path) -> io::Result<AppSettings> {
    let settings: AppSettings = match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(AppSettings::default()),
        Err(error) => return Err(error),
    };
    if !valid_color(&settings.ui.accent_color) {
        return Err(io::Error::other("Invalid accent color"));
    }
    Ok(settings)
}

fn save_settings(path: &Path, settings: &AppSettings) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing settings directory"))?;
    std::fs::create_dir_all(parent)?;
    let temporary = parent.join(format!(".settings-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        serde_json::to_writer_pretty(&mut file, settings).map_err(io::Error::other)?;
        writeln!(file)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() && temporary.exists() {
        if let Err(error) = std::fs::remove_file(temporary) {
            eprintln!("Failed to remove temporary settings: {error}");
        }
    }
    result
}

fn valid_color(color: &str) -> bool {
    color.len() == 7 && color.starts_with('#') && color[1..].bytes().all(|c| c.is_ascii_hexdigit())
}

impl SettingsState {
    pub(crate) fn get(&self) -> Result<AppSettings, String> {
        self.settings
            .lock()
            .map_err(|error| error.to_string())?
            .clone()
    }

    pub(crate) fn update(
        &self,
        change: impl FnOnce(&mut AppSettings) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut state = self.settings.lock().map_err(|error| error.to_string())?;
        let mut updated = state.as_ref().map_err(Clone::clone)?.clone();
        change(&mut updated)?;
        save_settings(&self.path, &updated).map_err(|error| error.to_string())?;
        *state = Ok(updated);
        Ok(())
    }
}

pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let path = app.path().app_config_dir()?.join(SETTINGS_FILE);
    let settings = load_settings(&path).map_err(|error| {
        eprintln!("Failed to load settings: {error}");
        error.to_string()
    });
    app.manage(SettingsState {
        path,
        settings: Mutex::new(settings),
    });
    Ok(())
}

#[tauri::command]
pub(crate) fn get_ui_settings(state: State<'_, SettingsState>) -> Result<UiSettings, String> {
    Ok(state.get()?.ui)
}

#[tauri::command]
pub(crate) fn get_default_hidden_executables() -> Vec<String> {
    UiSettings::default().hidden_executables
}

#[tauri::command]
pub(crate) fn set_ui_setting(
    state: State<'_, SettingsState>,
    setting: UiSetting,
) -> Result<(), String> {
    state.update(|settings| {
        match setting {
            UiSetting::Language(value) => settings.ui.language = value,
            UiSetting::Theme(value) => settings.ui.theme = value,
            UiSetting::AccentColor(value) => {
                if !valid_color(&value) {
                    return Err("Invalid accent color".to_owned());
                }
                settings.ui.accent_color = value;
            }
            UiSetting::AutoRefresh(value) => settings.ui.auto_refresh = value,
            UiSetting::HiddenExecutables(value) => settings.ui.hidden_executables = value,
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_updates_preserve_other_fields_and_persist() {
        let directory =
            std::env::temp_dir().join(format!("primula-settings-{}", uuid::Uuid::new_v4()));
        let path = directory.join(SETTINGS_FILE);
        let state = SettingsState {
            path: path.clone(),
            settings: Mutex::new(Ok(load_settings(&path).unwrap())),
        };
        std::thread::scope(|scope| {
            scope.spawn(|| {
                state
                    .update(|settings| {
                        settings.tray_enabled = false;
                        Ok(())
                    })
                    .unwrap()
            });
            scope.spawn(|| {
                state
                    .update(|settings| {
                        settings.ui.language = Language::Ja;
                        Ok(())
                    })
                    .unwrap()
            });
        });
        let loaded = load_settings(&path).unwrap();
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.starts_with("{\n  \"trayEnabled\": false,"));
        assert!(contents.contains("  \"ui\": {\n    \"language\": \"ja\","));
        assert!(contents.ends_with("}\n"));
        assert!(!loaded.tray_enabled);
        assert!(matches!(loaded.ui.language, Language::Ja));
        assert_eq!(loaded.ui.accent_color, "#8563d6");
        assert!(loaded.ui.auto_refresh);
        assert!(!loaded.ui.hidden_executables.is_empty());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn failed_write_does_not_change_in_memory_settings() {
        let path = std::env::temp_dir().join(format!("primula-settings-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"not a directory").unwrap();
        let state = SettingsState {
            path: path.join(SETTINGS_FILE),
            settings: Mutex::new(Ok(AppSettings::default())),
        };
        assert!(
            state
                .update(|settings| {
                    settings.tray_enabled = false;
                    Ok(())
                })
                .is_err()
        );
        assert!(state.get().unwrap().tray_enabled);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn invalid_settings_are_reported() {
        let path = std::env::temp_dir().join(format!("primula-settings-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"invalid").unwrap();
        assert!(load_settings(&path).is_err());
        let mut settings = AppSettings::default();
        settings.ui.accent_color = "invalid".to_owned();
        std::fs::write(&path, serde_json::to_vec(&settings).unwrap()).unwrap();
        assert!(load_settings(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn ui_setting_commands_accept_frontend_shapes() {
        let setting: UiSetting =
            serde_json::from_str(r##"{"key":"accentColor","value":"#8563d6"}"##).unwrap();
        assert!(matches!(setting, UiSetting::AccentColor(value) if value == "#8563d6"));
        let setting: UiSetting =
            serde_json::from_str(r#"{"key":"autoRefresh","value":false}"#).unwrap();
        assert!(matches!(setting, UiSetting::AutoRefresh(false)));
        assert!(
            serde_json::from_str::<UiSetting>(r#"{"key":"language","value":"unsupported"}"#)
                .is_err()
        );
    }
}
