use std::io::{self, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{Manager, State};

use crate::playtime::PlaytimeSettings;

const SETTINGS_FILE: &str = "settings.json";

fn default_remote_port() -> NonZeroU16 {
    NonZeroU16::new(10039).expect("default remote port is nonzero")
}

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

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ThumbnailSource {
    Fanza,
    Booth,
    Dlsite,
    Steam,
    Vndb,
    Exe,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GameSort {
    RecentlyRegistered,
    #[default]
    RecentlyPlayed,
    TitleAscending,
    Furigana,
    ReleaseDateDescending,
    TotalPlaytimeDescending,
}

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum StartupBehavior {
    #[default]
    ShowWindow,
    StartInTray,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LinkSite {
    Erogamescape,
    Vndb,
}

fn valid_thumbnail_priority(sources: &[ThumbnailSource]) -> bool {
    sources.len() == 6
        && sources
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>()
            .len()
            == 6
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UiSettings {
    language: Language,
    theme: Theme,
    accent_color: String,
    auto_refresh: bool,
    erogamescape_on_registration: bool,
    /// The site the link dialog starts on. Until one is chosen, the display language decides.
    main_link_site: Option<LinkSite>,
    thumbnail_priority: Vec<ThumbnailSource>,
    #[serde(default)]
    game_sort: GameSort,
    #[serde(default)]
    game_sort_reversed: bool,
    #[serde(default)]
    startup_behavior: StartupBehavior,
    prioritize_running_games: bool,
    hidden_executables: Vec<String>,
    /// Whether games found in front that are not registered are registered provisionally.
    #[serde(default = "default_detect_games")]
    detect_games: bool,
    /// Whether the window opens where it was and as large as it was when last used.
    #[serde(default = "default_remember_window")]
    remember_window: bool,
}

fn default_remember_window() -> bool {
    true
}

fn default_detect_games() -> bool {
    true
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            language: Language::default(),
            theme: Theme::default(),
            accent_color: "#8563d6".to_owned(),
            auto_refresh: true,
            erogamescape_on_registration: true,
            main_link_site: None,
            thumbnail_priority: vec![
                ThumbnailSource::Fanza,
                ThumbnailSource::Booth,
                ThumbnailSource::Dlsite,
                ThumbnailSource::Steam,
                ThumbnailSource::Vndb,
                ThumbnailSource::Exe,
            ],
            game_sort: GameSort::default(),
            game_sort_reversed: false,
            startup_behavior: StartupBehavior::default(),
            prioritize_running_games: false,
            hidden_executables: [
                // This app
                "primula.exe",
                // Windows
                "explorer.exe",
                "taskmgr.exe",
                "systemsettings.exe",
                "windowsterminal.exe",
                "applicationframehost.exe",
                "textinputhost.exe",
                "sndvol.exe",
                "notepad.exe",
                "calculatorapp.exe",
                "snippingtool.exe",
                "mspaint.exe",
                "photos.exe",
                // Browsers
                "msedge.exe",
                "chrome.exe",
                "brave.exe",
                "firefox.exe",
                "vivaldi.exe",
                "opera.exe",
                // Microsoft Office
                "winword.exe",
                "excel.exe",
                "powerpnt.exe",
                "outlook.exe",
                "olk.exe",
                "onenote.exe",
                "msaccess.exe",
                "mspub.exe",
                // Video and music
                "vlc.exe",
                "mpc-hc64.exe",
                "mpc-be64.exe",
                "potplayermini64.exe",
                "wmplayer.exe",
                "itunes.exe",
                "spotify.exe",
                "foobar2000.exe",
                // Chat and meetings
                "discord.exe",
                "slack.exe",
                "ms-teams.exe",
                "zoom.exe",
                // Files and documents
                "7zfm.exe",
                "winrar.exe",
                "everything.exe",
                "acrobat.exe",
                // Development and editing
                "code.exe",
                "devenv.exe",
                "notepad++.exe",
                "winmergeu.exe",
                "winscp.exe",
                "ttermpro.exe",
                // Game launchers and tools
                "steamwebhelper.exe",
                "epicgameslauncher.exe",
                "obs64.exe",
                "sandman.exe",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            detect_games: default_detect_games(),
            remember_window: default_remember_window(),
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct BackgroundMuteSettings {
    enabled: bool,
    delay_seconds: u8,
    skip_streaming_games: bool,
}

impl Default for BackgroundMuteSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            delay_seconds: 5,
            skip_streaming_games: true,
        }
    }
}

impl BackgroundMuteSettings {
    pub(crate) fn enabled(self) -> bool {
        self.enabled
    }

    pub(crate) fn delay_seconds(self) -> u8 {
        self.delay_seconds
    }

    pub(crate) fn skip_streaming_games(self) -> bool {
        self.skip_streaming_games
    }

    fn validate(&self) -> Result<(), String> {
        if self.delay_seconds > 60 {
            return Err("invalid_delay_seconds".to_owned());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct SandboxieSettings {
    pub(crate) enabled: bool,
    pub(crate) install_dir: Option<String>,
    pub(crate) default_box: String,
    /// Remembers the volume of sandboxed games, which Windows forgets between launches.
    pub(crate) keep_volume: bool,
    /// Where snapshots of boxes are kept, on this PC or in a shared folder such as on a NAS, from
    /// which other PCs may retrieve the boxes. Snapshots are not taken until it is set.
    pub(crate) archive_folder: Option<String>,
    /// Takes the first snapshot of a newly registered game's own box once the game has first
    /// ended. Boxes that have a snapshot are saved after their games end either way.
    pub(crate) snapshot_new_games: bool,
}

impl Default for SandboxieSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            install_dir: None,
            default_box: "DefaultBox".to_owned(),
            keep_volume: true,
            archive_folder: None,
            snapshot_new_games: false,
        }
    }
}

impl SandboxieSettings {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !valid_sandboxie_box_name(&self.default_box) {
            return Err("invalid_default_box".to_owned());
        }
        if let Some(dir) = &self.install_dir {
            if dir.trim().is_empty() || dir.contains('\0') || !Path::new(dir).is_absolute() {
                return Err("invalid_install_dir".to_owned());
            }
            if self.enabled && !Path::new(dir).is_dir() {
                return Err("install_dir_not_found".to_owned());
            }
        }
        // The folder is not required to exist, as a shared folder may be offline for a while.
        if let Some(folder) = &self.archive_folder
            && (folder.trim().is_empty()
                || folder.contains('\0')
                || !Path::new(folder).is_absolute())
        {
            return Err("invalid_archive_folder".to_owned());
        }
        Ok(())
    }
}

pub(crate) fn valid_sandboxie_box_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && !name.contains('\0') && !name.eq_ignore_ascii_case("__ask__")
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteSettings {
    pub(crate) enabled: bool,
    pub(crate) origin: String,
    /// Shows a notification on the PC when a paired device connects.
    #[serde(default = "default_notify_connections")]
    pub(crate) notify_connections: bool,
    /// Shares only other PCs' games, as their hub, and not this PC's.
    #[serde(default)]
    pub(crate) hub_only: bool,
    /// Ends a stream after this long without input from a device; 0 never does.
    #[serde(default)]
    pub(crate) idle_stop_minutes: u32,
}

fn default_notify_connections() -> bool {
    true
}

impl Default for RemoteSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            origin: String::new(),
            notify_connections: default_notify_connections(),
            hub_only: false,
            idle_stop_minutes: 0,
        }
    }
}

/// Keeps the streamed game silent on the PC by routing it to a dedicated, muted output.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct RemoteAudioSettings {
    pub(crate) isolate: bool,
    pub(crate) device_id: Option<String>,
}

impl RemoteAudioSettings {
    fn validate(&self) -> Result<(), String> {
        match &self.device_id {
            Some(id) if id.trim().is_empty() || id.contains('\0') => {
                Err("invalid_device_id".to_owned())
            }
            None if self.isolate => Err("missing_device_id".to_owned()),
            _ => Ok(()),
        }
    }
}

/// A key with modifiers, named by the `code` of the browser's keyboard events, such as `KeyS`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Hotkey {
    pub(crate) ctrl: bool,
    pub(crate) alt: bool,
    pub(crate) shift: bool,
    pub(crate) key: String,
}

impl Hotkey {
    /// The Windows virtual-key code of the key.
    pub(crate) fn virtual_key(&self) -> Option<u32> {
        let key = self.key.as_str();
        if let Some(letter) = key.strip_prefix("Key")
            && let [byte @ b'A'..=b'Z'] = letter.as_bytes()
        {
            return Some(u32::from(*byte));
        }
        if let Some(digit) = key.strip_prefix("Digit")
            && let [byte @ b'0'..=b'9'] = digit.as_bytes()
        {
            return Some(u32::from(*byte));
        }
        if let Some(digit) = key.strip_prefix("Numpad")
            && let [byte @ b'0'..=b'9'] = digit.as_bytes()
        {
            return Some(0x60 + u32::from(byte - b'0'));
        }
        if let Some(text) = key.strip_prefix('F')
            && !text.starts_with('0')
            && let Ok(number @ 1..=24) = text.parse::<u32>()
        {
            return Some(0x6f + number);
        }
        Some(match key {
            "PrintScreen" => 0x2c,
            "Pause" => 0x13,
            "ScrollLock" => 0x91,
            "Insert" => 0x2d,
            "Delete" => 0x2e,
            "Home" => 0x24,
            "End" => 0x23,
            "PageUp" => 0x21,
            "PageDown" => 0x22,
            _ => return None,
        })
    }

    /// Keys that type text or move in games need a modifier, so that they still reach the game.
    fn needs_modifier(&self) -> bool {
        ["Key", "Digit", "Numpad"]
            .iter()
            .any(|prefix| self.key.starts_with(prefix))
            || matches!(
                self.key.as_str(),
                "Insert" | "Delete" | "Home" | "End" | "PageUp" | "PageDown"
            )
    }

    fn validate(&self) -> Result<(), String> {
        if self.virtual_key().is_none() {
            return Err("invalid_hotkey".to_owned());
        }
        if self.needs_modifier() && !(self.ctrl || self.alt || self.shift) {
            return Err("hotkey_needs_modifier".to_owned());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ScreenshotSettings {
    /// Where the folders of each game's screenshots are made; the Pictures folder when not set.
    pub(crate) folder: Option<String>,
    /// Takes a screenshot of the game in front; registered only while a game is in front.
    pub(crate) hotkey: Option<Hotkey>,
}

impl ScreenshotSettings {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Some(folder) = &self.folder
            && (folder.trim().is_empty()
                || folder.contains('\0')
                || !Path::new(folder).is_absolute())
        {
            return Err("invalid_screenshot_folder".to_owned());
        }
        if let Some(hotkey) = &self.hotkey {
            hotkey.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppSettings {
    pub(crate) tray_enabled: bool,
    pub(crate) playtime: PlaytimeSettings,
    #[serde(default)]
    pub(crate) background_mute: BackgroundMuteSettings,
    #[serde(default)]
    pub(crate) sandboxie: SandboxieSettings,
    #[serde(default = "default_remote_port")]
    pub(crate) remote_port: NonZeroU16,
    #[serde(default)]
    pub(crate) remote: RemoteSettings,
    #[serde(default)]
    pub(crate) remote_audio: RemoteAudioSettings,
    #[serde(default)]
    pub(crate) screenshots: ScreenshotSettings,
    ui: UiSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            tray_enabled: true,
            playtime: PlaytimeSettings::default(),
            background_mute: BackgroundMuteSettings::default(),
            sandboxie: SandboxieSettings::default(),
            remote_port: default_remote_port(),
            remote: RemoteSettings::default(),
            remote_audio: RemoteAudioSettings::default(),
            screenshots: ScreenshotSettings::default(),
            ui: UiSettings::default(),
        }
    }
}

impl AppSettings {
    pub(crate) fn thumbnail_priority(&self) -> &[ThumbnailSource] {
        &self.ui.thumbnail_priority
    }

    pub(crate) fn hidden_executables(&self) -> &[String] {
        &self.ui.hidden_executables
    }

    pub(crate) fn shows_japanese(&self) -> bool {
        match self.ui.language {
            Language::System => windows_is_japanese(),
            Language::En => false,
            Language::Ja => true,
        }
    }

    pub(crate) fn detect_games(&self) -> bool {
        self.ui.detect_games
    }
}

#[derive(Deserialize)]
#[serde(tag = "key", content = "value", rename_all = "camelCase")]
pub(crate) enum UiSetting {
    Language(Language),
    Theme(Theme),
    AccentColor(String),
    AutoRefresh(bool),
    ErogamescapeOnRegistration(bool),
    MainLinkSite(LinkSite),
    ThumbnailPriority(Vec<ThumbnailSource>),
    GameSort(GameSort),
    GameSortReversed(bool),
    StartupBehavior(StartupBehavior),
    PrioritizeRunningGames(bool),
    HiddenExecutables(Vec<String>),
    DetectGames(bool),
    RememberWindow(bool),
}

pub(crate) struct SettingsState {
    path: PathBuf,
    settings: Mutex<Result<AppSettings, String>>,
}

#[cfg(target_os = "windows")]
fn windows_is_japanese() -> bool {
    const LANG_JAPANESE: u16 = 0x11;
    let language = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    language & 0x3ff == LANG_JAPANESE
}

#[cfg(not(target_os = "windows"))]
fn windows_is_japanese() -> bool {
    false
}

/// The settings of a new installation. Outside Japan the Japanese stores may not be reachable, so
/// the sources that are come first there.
fn new_settings(japanese: bool) -> AppSettings {
    let mut settings = AppSettings::default();
    if !japanese {
        settings.ui.thumbnail_priority = vec![
            ThumbnailSource::Vndb,
            ThumbnailSource::Steam,
            ThumbnailSource::Booth,
            ThumbnailSource::Dlsite,
            ThumbnailSource::Fanza,
            ThumbnailSource::Exe,
        ];
    }
    settings
}

fn load_settings(path: &Path) -> io::Result<AppSettings> {
    let mut value: serde_json::Value = match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(new_settings(windows_is_japanese()));
        }
        Err(error) => return Err(error),
    };
    let migrated = if let Some(ui) = value
        .get_mut("ui")
        .and_then(serde_json::Value::as_object_mut)
    {
        if !ui.contains_key("thumbnailPriority") {
            ui.insert(
                "thumbnailPriority".to_owned(),
                serde_json::to_value(UiSettings::default().thumbnail_priority)
                    .map_err(io::Error::other)?,
            );
            true
        } else if let Some(priority) = ui
            .get_mut("thumbnailPriority")
            .and_then(serde_json::Value::as_array_mut)
        {
            let previous: Result<Vec<ThumbnailSource>, _> =
                serde_json::from_value(serde_json::Value::Array(priority.clone()));
            if let Ok(previous) = previous {
                let mut sources = previous.clone();
                if !sources.contains(&ThumbnailSource::Exe) {
                    sources.push(ThumbnailSource::Exe);
                }
                if !sources.contains(&ThumbnailSource::Vndb) {
                    let exe = sources
                        .iter()
                        .position(|source| *source == ThumbnailSource::Exe);
                    sources.insert(exe.unwrap_or(sources.len()), ThumbnailSource::Vndb);
                }
                if sources != previous {
                    *priority = sources
                        .iter()
                        .map(serde_json::to_value)
                        .collect::<Result<_, _>>()
                        .map_err(io::Error::other)?;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };
    let settings: AppSettings = serde_json::from_value(value.clone()).map_err(io::Error::other)?;
    if !valid_color(&settings.ui.accent_color) {
        return Err(io::Error::other("Invalid accent color"));
    }
    if !valid_thumbnail_priority(&settings.ui.thumbnail_priority) {
        return Err(io::Error::other("Invalid thumbnail priority"));
    }
    if migrated {
        save_json(path, &value)?;
    }
    Ok(settings)
}

fn save_settings(path: &Path, settings: &AppSettings) -> io::Result<()> {
    save_json(path, settings)
}

fn save_json(path: &Path, settings: &impl Serialize) -> io::Result<()> {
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
    if result.is_err()
        && temporary.exists()
        && let Err(error) = std::fs::remove_file(temporary)
    {
        eprintln!("Failed to remove temporary settings: {error}");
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

    pub(crate) fn remember_window(&self) -> Result<bool, String> {
        Ok(self.get()?.ui.remember_window)
    }

    pub(crate) fn start_in_tray_on_startup(&self) -> Result<bool, String> {
        let settings = self.get()?;
        Ok(settings.tray_enabled && settings.ui.startup_behavior == StartupBehavior::StartInTray)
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
pub(crate) fn open_settings_folder(state: State<'_, SettingsState>) -> Result<(), String> {
    let folder = state
        .path
        .parent()
        .ok_or_else(|| "Missing settings directory".to_owned())?;
    std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    tauri_plugin_opener::open_path(folder, None::<&str>).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn get_default_hidden_executables() -> Vec<String> {
    UiSettings::default().hidden_executables
}

#[tauri::command]
pub(crate) fn set_ui_setting(
    app: tauri::AppHandle,
    state: State<'_, SettingsState>,
    setting: UiSetting,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let priority_changed = match &setting {
        UiSetting::ThumbnailPriority(value) => {
            if !valid_thumbnail_priority(value) {
                return Err("Invalid thumbnail priority".to_owned());
            }
            true
        }
        _ => false,
    };
    let update = || {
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
                UiSetting::ErogamescapeOnRegistration(value) => {
                    settings.ui.erogamescape_on_registration = value
                }
                UiSetting::MainLinkSite(value) => settings.ui.main_link_site = Some(value),
                UiSetting::ThumbnailPriority(value) => {
                    if !valid_thumbnail_priority(&value) {
                        return Err("Invalid thumbnail priority".to_owned());
                    }
                    settings.ui.thumbnail_priority = value;
                }
                UiSetting::GameSort(value) => {
                    settings.ui.game_sort = value;
                    settings.ui.game_sort_reversed = false;
                }
                UiSetting::GameSortReversed(value) => settings.ui.game_sort_reversed = value,
                UiSetting::StartupBehavior(value) => settings.ui.startup_behavior = value,
                UiSetting::PrioritizeRunningGames(value) => {
                    settings.ui.prioritize_running_games = value
                }
                UiSetting::HiddenExecutables(value) => settings.ui.hidden_executables = value,
                UiSetting::DetectGames(value) => settings.ui.detect_games = value,
                UiSetting::RememberWindow(value) => settings.ui.remember_window = value,
            }
            Ok(())
        })
    };
    #[cfg(target_os = "windows")]
    {
        if priority_changed {
            return crate::erogamescape::thumbnail::with_invalidated_cache(&app, None, update);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = app;
    update()
}

#[tauri::command]
pub(crate) fn get_background_mute_settings(
    state: State<'_, SettingsState>,
) -> Result<BackgroundMuteSettings, String> {
    Ok(state.get()?.background_mute)
}

#[tauri::command]
pub(crate) fn set_background_mute_settings(
    state: State<'_, SettingsState>,
    settings: BackgroundMuteSettings,
) -> Result<(), String> {
    settings.validate()?;
    state.update(|current| {
        current.background_mute = settings;
        Ok(())
    })
}

#[tauri::command]
pub(crate) fn get_remote_audio_settings(
    state: State<'_, SettingsState>,
) -> Result<RemoteAudioSettings, String> {
    Ok(state.get()?.remote_audio)
}

#[tauri::command]
pub(crate) fn set_remote_audio_settings(
    state: State<'_, SettingsState>,
    settings: RemoteAudioSettings,
) -> Result<(), String> {
    settings.validate()?;
    state.update(|current| {
        current.remote_audio = settings;
        Ok(())
    })
}

#[tauri::command]
pub(crate) fn get_remote_port(state: State<'_, SettingsState>) -> Result<NonZeroU16, String> {
    Ok(state.get()?.remote_port)
}

#[tauri::command]
pub(crate) fn get_remote_settings(
    state: State<'_, SettingsState>,
) -> Result<RemoteSettings, String> {
    Ok(state.get()?.remote)
}

#[tauri::command]
pub(crate) fn set_remote_connection_notifications(
    state: State<'_, SettingsState>,
    enabled: bool,
) -> Result<(), String> {
    state.update(|current| {
        current.remote.notify_connections = enabled;
        Ok(())
    })
}

/// Takes effect the next time a stream starts.
#[tauri::command]
pub(crate) fn set_remote_idle_stop_minutes(
    state: State<'_, SettingsState>,
    minutes: u32,
) -> Result<(), String> {
    state.update(|current| {
        current.remote.idle_stop_minutes = minutes;
        Ok(())
    })
}

/// Takes effect the next time the remote starts.
#[tauri::command]
pub(crate) fn set_remote_hub_only(
    state: State<'_, SettingsState>,
    hub_only: bool,
) -> Result<(), String> {
    state.update(|current| {
        current.remote.hub_only = hub_only;
        Ok(())
    })
}

#[tauri::command]
pub(crate) fn set_remote_port(
    state: State<'_, SettingsState>,
    port: NonZeroU16,
) -> Result<(), String> {
    state.update(|current| {
        current.remote_port = port;
        Ok(())
    })
}

#[tauri::command]
pub(crate) fn get_sandboxie_settings(
    state: State<'_, SettingsState>,
) -> Result<SandboxieSettings, String> {
    Ok(state.get()?.sandboxie)
}

#[tauri::command]
pub(crate) fn set_sandboxie_settings(
    app: tauri::AppHandle,
    state: State<'_, SettingsState>,
    settings: SandboxieSettings,
) -> Result<(), String> {
    settings.validate()?;
    state.update(|current| {
        current.sandboxie = settings;
        Ok(())
    })?;
    #[cfg(target_os = "windows")]
    {
        app.state::<crate::games::sandboxie_monitor::SandboxieNotices>()
            .settings_changed();
        crate::running_games::request_refresh(&app);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = app;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hotkey(ctrl: bool, key: &str) -> Hotkey {
        Hotkey {
            ctrl,
            alt: false,
            shift: false,
            key: key.to_owned(),
        }
    }

    #[test]
    fn maps_hotkeys_to_virtual_keys() {
        assert_eq!(hotkey(true, "KeyS").virtual_key(), Some(0x53));
        assert_eq!(hotkey(true, "Digit0").virtual_key(), Some(0x30));
        assert_eq!(hotkey(true, "Numpad5").virtual_key(), Some(0x65));
        assert_eq!(hotkey(false, "F1").virtual_key(), Some(0x70));
        assert_eq!(hotkey(false, "F24").virtual_key(), Some(0x87));
        assert_eq!(hotkey(false, "PrintScreen").virtual_key(), Some(0x2c));
        for key in ["F0", "F25", "F01", "Keys", "KeyAB", "Space", ""] {
            assert_eq!(hotkey(false, key).virtual_key(), None, "{key}");
        }
    }

    #[test]
    fn screenshot_settings_validation() {
        let loaded: AppSettings = serde_json::from_value({
            let mut old = serde_json::to_value(AppSettings::default()).unwrap();
            old.as_object_mut().unwrap().remove("screenshots");
            old
        })
        .unwrap();
        assert_eq!(loaded.screenshots, ScreenshotSettings::default());

        let mut settings = ScreenshotSettings {
            folder: Some(r"C:\Pictures".to_owned()),
            hotkey: Some(hotkey(false, "F12")),
        };
        assert_eq!(settings.validate(), Ok(()));
        settings.hotkey = Some(hotkey(false, "KeyS"));
        assert_eq!(settings.validate(), Err("hotkey_needs_modifier".to_owned()));
        settings.hotkey = Some(hotkey(true, "KeyS"));
        assert_eq!(settings.validate(), Ok(()));
        settings.hotkey = Some(hotkey(true, "Space"));
        assert_eq!(settings.validate(), Err("invalid_hotkey".to_owned()));
        settings.hotkey = None;
        settings.folder = Some("Pictures".to_owned());
        assert_eq!(
            settings.validate(),
            Err("invalid_screenshot_folder".to_owned())
        );
    }

    #[test]
    fn sandboxie_defaults_and_validation() {
        let mut old = serde_json::to_value(AppSettings::default()).unwrap();
        old.as_object_mut().unwrap().remove("sandboxie");
        let loaded: AppSettings = serde_json::from_value(old).unwrap();
        assert!(!loaded.sandboxie.enabled);
        assert!(loaded.sandboxie.install_dir.is_none());
        assert_eq!(loaded.sandboxie.default_box, "DefaultBox");
        let partial: SandboxieSettings =
            serde_json::from_value(serde_json::json!({"enabled": true})).unwrap();
        assert!(partial.enabled);
        assert_eq!(partial.default_box, "DefaultBox");
        assert!(partial.validate().is_ok());
        let mut settings = SandboxieSettings {
            default_box: "  ".to_owned(),
            ..Default::default()
        };
        assert_eq!(settings.validate(), Err("invalid_default_box".to_owned()));
        settings.default_box = "DefaultBox".to_owned();
        settings.install_dir = Some("relative".to_owned());
        assert_eq!(settings.validate(), Err("invalid_install_dir".to_owned()));
        settings.install_dir = Some(
            std::env::current_dir()
                .unwrap()
                .join("nonexistent-sandboxie-test-folder")
                .to_string_lossy()
                .into_owned(),
        );
        assert!(settings.validate().is_ok());
        settings.enabled = true;
        assert_eq!(settings.validate(), Err("install_dir_not_found".to_owned()));
        settings.install_dir = Some(
            std::env::current_dir()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        );
        assert!(settings.validate().is_ok());
        settings.archive_folder = Some("archive".to_owned());
        assert_eq!(
            settings.validate(),
            Err("invalid_archive_folder".to_owned())
        );
        settings.archive_folder = Some(r"\\nas\primula".to_owned());
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn sandboxie_settings_round_trip_without_changing_other_settings() {
        let directory = std::env::current_dir()
            .unwrap()
            .join(format!(".sandboxie-settings-test-{}", uuid::Uuid::new_v4()));
        let path = directory.join(SETTINGS_FILE);
        let state = SettingsState {
            path: path.clone(),
            settings: Mutex::new(Ok(AppSettings::default())),
        };
        let settings = SandboxieSettings {
            enabled: true,
            install_dir: None,
            default_box: "Games".to_owned(),
            keep_volume: false,
            archive_folder: Some(r"\\nas\primula".to_owned()),
            snapshot_new_games: true,
        };
        settings.validate().unwrap();
        state
            .update(|current| {
                current.sandboxie = settings;
                Ok(())
            })
            .unwrap();
        let loaded = load_settings(&path).unwrap();
        assert!(loaded.sandboxie.enabled);
        assert_eq!(loaded.sandboxie.default_box, "Games");
        assert!(loaded.sandboxie.install_dir.is_none());
        assert!(!loaded.sandboxie.keep_volume);
        assert_eq!(
            loaded.sandboxie.archive_folder.as_deref(),
            Some(r"\\nas\primula")
        );
        let missing: SandboxieSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(missing.keep_volume);
        assert!(loaded.sandboxie.snapshot_new_games);
        assert!(!missing.snapshot_new_games);
        assert!(loaded.tray_enabled);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn remote_port_is_persisted_and_rejects_invalid_values() {
        let directory =
            std::env::temp_dir().join(format!("primula-remote-port-{}", uuid::Uuid::new_v4()));
        let path = directory.join(SETTINGS_FILE);
        let state = SettingsState {
            path: path.clone(),
            settings: Mutex::new(Ok(AppSettings::default())),
        };
        assert_eq!(state.get().unwrap().remote_port.get(), 10039);
        state
            .update(|settings| {
                settings.remote_port = NonZeroU16::new(4321).unwrap();
                Ok(())
            })
            .unwrap();
        assert_eq!(load_settings(&path).unwrap().remote_port.get(), 4321);
        assert!(serde_json::from_str::<NonZeroU16>("0").is_err());
        assert!(serde_json::from_str::<NonZeroU16>("65536").is_err());
        let mut existing = serde_json::to_value(AppSettings::default()).unwrap();
        existing.as_object_mut().unwrap().remove("remotePort");
        let existing: AppSettings = serde_json::from_value(existing).unwrap();
        assert_eq!(existing.remote_port.get(), 10039);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn remote_enabled_state_and_origin_are_persisted() {
        let directory =
            std::env::temp_dir().join(format!("primula-remote-settings-{}", uuid::Uuid::new_v4()));
        let path = directory.join(SETTINGS_FILE);
        let state = SettingsState {
            path: path.clone(),
            settings: Mutex::new(Ok(AppSettings::default())),
        };
        assert!(!state.get().unwrap().remote.enabled);
        state
            .update(|settings| {
                settings.remote.enabled = true;
                settings.remote.origin = "https://device.tailnet.ts.net".to_owned();
                Ok(())
            })
            .unwrap();
        let loaded = load_settings(&path).unwrap();
        assert!(loaded.remote.enabled);
        assert_eq!(loaded.remote.origin, "https://device.tailnet.ts.net");
        state
            .update(|settings| {
                settings.remote.enabled = false;
                Ok(())
            })
            .unwrap();
        let loaded = load_settings(&path).unwrap();
        assert!(!loaded.remote.enabled);
        assert_eq!(loaded.remote.origin, "https://device.tailnet.ts.net");
        assert!(loaded.remote.notify_connections);
        state
            .update(|settings| {
                settings.remote.notify_connections = false;
                Ok(())
            })
            .unwrap();
        assert!(!load_settings(&path).unwrap().remote.notify_connections);
        assert!(!load_settings(&path).unwrap().remote.hub_only);
        state
            .update(|settings| {
                settings.remote.hub_only = true;
                Ok(())
            })
            .unwrap();
        assert!(load_settings(&path).unwrap().remote.hub_only);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn thumbnail_priority_must_contain_each_source_once() {
        let defaults = UiSettings::default().thumbnail_priority;
        assert!(valid_thumbnail_priority(&defaults));
        assert!(!valid_thumbnail_priority(&defaults[..3]));
        let mut duplicate = defaults;
        duplicate[0] = duplicate[1];
        assert!(!valid_thumbnail_priority(&duplicate));
    }

    #[test]
    fn new_settings_outside_japan_start_with_the_sources_reachable_there() {
        let overseas = new_settings(false).ui.thumbnail_priority;
        assert!(valid_thumbnail_priority(&overseas));
        assert_eq!(overseas[0], ThumbnailSource::Vndb);
        assert_eq!(
            new_settings(true).ui.thumbnail_priority,
            UiSettings::default().thumbnail_priority
        );
    }

    #[test]
    fn settings_saved_before_the_main_link_site_leave_it_unchosen() {
        let mut old = serde_json::to_value(UiSettings::default()).unwrap();
        old.as_object_mut().unwrap().remove("mainLinkSite");
        let settings: UiSettings = serde_json::from_value(old).unwrap();
        assert_eq!(settings.main_link_site, None);
    }

    #[test]
    fn missing_thumbnail_priority_is_migrated_without_losing_other_settings() {
        let path =
            std::env::temp_dir().join(format!("primula-settings-{}.json", uuid::Uuid::new_v4()));
        let mut old = serde_json::to_value(AppSettings::default()).unwrap();
        old["trayEnabled"] = serde_json::json!(false);
        old["ui"]["language"] = serde_json::json!("ja");
        old["ui"]["futureValue"] = serde_json::json!("preserved");
        old["ui"]
            .as_object_mut()
            .unwrap()
            .remove("thumbnailPriority");
        old["ui"].as_object_mut().unwrap().remove("gameSort");
        old["ui"]
            .as_object_mut()
            .unwrap()
            .remove("gameSortReversed");
        std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();

        let settings = load_settings(&path).unwrap();
        assert!(!settings.tray_enabled);
        assert!(matches!(settings.ui.language, Language::Ja));
        assert_eq!(
            settings.ui.thumbnail_priority,
            UiSettings::default().thumbnail_priority
        );
        assert!(matches!(settings.ui.game_sort, GameSort::RecentlyPlayed));
        assert!(!settings.ui.game_sort_reversed);
        assert!(matches!(
            settings.ui.startup_behavior,
            StartupBehavior::ShowWindow
        ));
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["ui"]["futureValue"], "preserved");
        assert_eq!(
            saved["ui"]["thumbnailPriority"],
            serde_json::json!(["fanza", "booth", "dlsite", "steam", "vndb", "exe"])
        );
        assert!(!load_settings(&path).unwrap().tray_enabled);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn startup_behavior_only_starts_in_tray_when_tray_is_enabled() {
        let mut settings = AppSettings::default();
        settings.ui.startup_behavior = StartupBehavior::StartInTray;
        let state = SettingsState {
            path: PathBuf::new(),
            settings: Mutex::new(Ok(settings.clone())),
        };
        assert!(state.start_in_tray_on_startup().unwrap());

        settings.tray_enabled = false;
        let state = SettingsState {
            path: PathBuf::new(),
            settings: Mutex::new(Ok(settings)),
        };
        assert!(!state.start_in_tray_on_startup().unwrap());
    }

    #[test]
    fn invalid_existing_settings_are_not_migrated() {
        let path =
            std::env::temp_dir().join(format!("primula-settings-{}.json", uuid::Uuid::new_v4()));
        let mut old = serde_json::to_value(AppSettings::default()).unwrap();
        old["ui"]["accentColor"] = serde_json::json!("invalid");
        old["ui"]
            .as_object_mut()
            .unwrap()
            .remove("thumbnailPriority");
        let bytes = serde_json::to_vec(&old).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        assert!(load_settings(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn existing_thumbnail_priority_is_preserved_when_sources_are_added() {
        let path =
            std::env::temp_dir().join(format!("primula-settings-{}.json", uuid::Uuid::new_v4()));
        let mut old = serde_json::to_value(AppSettings::default()).unwrap();
        old["ui"]["thumbnailPriority"] = serde_json::json!(["steam", "dlsite", "fanza", "booth"]);
        std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let loaded = load_settings(&path).unwrap();
        assert_eq!(
            loaded.ui.thumbnail_priority,
            [
                ThumbnailSource::Steam,
                ThumbnailSource::Dlsite,
                ThumbnailSource::Fanza,
                ThumbnailSource::Booth,
                ThumbnailSource::Vndb,
                ThumbnailSource::Exe,
            ]
        );
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            saved["ui"]["thumbnailPriority"],
            serde_json::json!(["steam", "dlsite", "fanza", "booth", "vndb", "exe"])
        );
        std::fs::remove_file(path).unwrap();
    }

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
                        settings.ui.game_sort = GameSort::Furigana;
                        settings.ui.game_sort_reversed = true;
                        settings.ui.prioritize_running_games = true;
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
        assert!(matches!(loaded.ui.game_sort, GameSort::Furigana));
        assert!(loaded.ui.game_sort_reversed);
        assert!(loaded.ui.prioritize_running_games);
        assert_eq!(loaded.ui.accent_color, "#8563d6");
        assert!(loaded.ui.auto_refresh);
        assert!(loaded.ui.detect_games);
        assert!(loaded.ui.remember_window);
        assert!(!loaded.ui.hidden_executables.is_empty());
        assert!(!loaded.background_mute.enabled);
        assert_eq!(loaded.background_mute.delay_seconds, 5);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn background_mute_delay_is_limited_to_zero_through_sixty_seconds() {
        for delay_seconds in [0, 60] {
            assert!(
                BackgroundMuteSettings {
                    enabled: false,
                    delay_seconds,
                    skip_streaming_games: true,
                }
                .validate()
                .is_ok()
            );
        }
        assert_eq!(
            BackgroundMuteSettings {
                enabled: true,
                delay_seconds: 61,
                skip_streaming_games: true,
            }
            .validate(),
            Err("invalid_delay_seconds".to_owned())
        );
    }

    #[test]
    fn remote_audio_settings_require_a_device_when_isolating() {
        let settings = |isolate, device_id: Option<&str>| RemoteAudioSettings {
            isolate,
            device_id: device_id.map(str::to_owned),
        };
        assert!(settings(false, None).validate().is_ok());
        assert!(settings(false, Some("display")).validate().is_ok());
        assert_eq!(
            settings(true, None).validate(),
            Err("missing_device_id".to_owned())
        );
        assert_eq!(
            settings(true, Some(" ")).validate(),
            Err("invalid_device_id".to_owned())
        );
        assert!(settings(true, Some("display")).validate().is_ok());

        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value.as_object_mut().unwrap().remove("remoteAudio");
        let loaded: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(loaded.remote_audio, RemoteAudioSettings::default());
    }

    #[test]
    fn streams_never_stop_for_lack_of_input_unless_set_to() {
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value["remote"]
            .as_object_mut()
            .unwrap()
            .remove("idleStopMinutes")
            .unwrap();
        let loaded: AppSettings = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(loaded.remote.idle_stop_minutes, 0);
        value["remote"]["idleStopMinutes"] = serde_json::json!(30);
        let loaded: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(loaded.remote.idle_stop_minutes, 30);
    }

    #[test]
    fn missing_background_mute_values_use_defaults() {
        let defaults = serde_json::to_value(AppSettings::default()).unwrap();
        let mut settings_without_background_mute = defaults.clone();
        settings_without_background_mute
            .as_object_mut()
            .unwrap()
            .remove("backgroundMute");

        let loaded: AppSettings = serde_json::from_value(settings_without_background_mute).unwrap();
        assert!(!loaded.background_mute.enabled);
        assert_eq!(loaded.background_mute.delay_seconds, 5);
        assert!(loaded.background_mute.skip_streaming_games);

        let mut settings_with_partial_background_mute = defaults;
        settings_with_partial_background_mute["backgroundMute"] =
            serde_json::json!({ "enabled": true });

        let loaded: AppSettings =
            serde_json::from_value(settings_with_partial_background_mute).unwrap();
        assert!(loaded.background_mute.enabled);
        assert_eq!(loaded.background_mute.delay_seconds, 5);
        assert!(loaded.background_mute.skip_streaming_games);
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
        let setting: UiSetting =
            serde_json::from_str(r#"{"key":"erogamescapeOnRegistration","value":false}"#).unwrap();
        assert!(matches!(
            setting,
            UiSetting::ErogamescapeOnRegistration(false)
        ));
        let setting: UiSetting =
            serde_json::from_str(r#"{"key":"mainLinkSite","value":"vndb"}"#).unwrap();
        assert!(matches!(setting, UiSetting::MainLinkSite(LinkSite::Vndb)));
        let setting: UiSetting =
            serde_json::from_str(r#"{"key":"gameSort","value":"recently_played"}"#).unwrap();
        assert!(matches!(
            setting,
            UiSetting::GameSort(GameSort::RecentlyPlayed)
        ));
        let setting: UiSetting =
            serde_json::from_str(r#"{"key":"gameSort","value":"release_date_descending"}"#)
                .unwrap();
        assert!(matches!(
            setting,
            UiSetting::GameSort(GameSort::ReleaseDateDescending)
        ));
        assert_eq!(
            serde_json::to_value(GameSort::ReleaseDateDescending).unwrap(),
            "release_date_descending"
        );
        let mut saved = AppSettings::default();
        saved.ui.game_sort = GameSort::ReleaseDateDescending;
        saved.ui.game_sort_reversed = true;
        let restored: AppSettings =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(matches!(
            restored.ui.game_sort,
            GameSort::ReleaseDateDescending
        ));
        assert!(restored.ui.game_sort_reversed);
        let setting: UiSetting =
            serde_json::from_str(r#"{"key":"gameSortReversed","value":true}"#).unwrap();
        assert!(matches!(setting, UiSetting::GameSortReversed(true)));
        let setting: UiSetting =
            serde_json::from_str(r#"{"key":"prioritizeRunningGames","value":true}"#).unwrap();
        assert!(matches!(setting, UiSetting::PrioritizeRunningGames(true)));
        let setting: UiSetting =
            serde_json::from_str(r#"{"key":"detectGames","value":false}"#).unwrap();
        assert!(matches!(setting, UiSetting::DetectGames(false)));
        let setting: UiSetting =
            serde_json::from_str(r#"{"key":"rememberWindow","value":false}"#).unwrap();
        assert!(matches!(setting, UiSetting::RememberWindow(false)));
        assert!(
            serde_json::from_str::<UiSetting>(r#"{"key":"language","value":"unsupported"}"#)
                .is_err()
        );
    }
}
