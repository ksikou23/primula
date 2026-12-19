//! Boxes in Sandboxie's settings. A box's section is read from Sandboxie.ini, which keeps any
//! text as written, and changed through SbieIni.exe, which has Sandboxie's service write the
//! settings and apply them at once.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const INI_NAME: &str = "Sandboxie.ini";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Sandboxie's limit on the length of a box name.
const MAX_BOX_NAME_LENGTH: usize = 32;

/// Whether Sandboxie accepts a name for a new box: letters, digits and underscores.
pub(crate) fn valid_box_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_BOX_NAME_LENGTH
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// The lines of a box's section, in order, or `None` if Sandboxie has no such box.
pub(crate) fn settings(
    install_dir: &Path,
    box_name: &str,
) -> Result<Option<Vec<(String, String)>>, String> {
    let path = ini_path(install_dir)?;
    let content = std::fs::read(&path)
        .map_err(|error| format!("Failed to read {}: {error}", path.display()))?;
    Ok(section(&decode(&content)?, box_name))
}

/// The boxes that Sandboxie has, in the order of its settings.
pub(crate) fn names(install_dir: &Path) -> Result<Vec<String>, String> {
    let path = ini_path(install_dir)?;
    let content = std::fs::read(&path)
        .map_err(|error| format!("Failed to read {}: {error}", path.display()))?;
    Ok(box_names(&decode(&content)?))
}

/// Gives a box another name in the settings, which may differ from the old one only in case. Its
/// files are left as they are, and the old name stays if this fails.
pub(crate) fn rename(
    install_dir: &Path,
    from: &str,
    to: &str,
    settings: &[(String, String)],
) -> Result<(), String> {
    if !from.eq_ignore_ascii_case(to) {
        register(install_dir, to, settings)?;
        return unregister(install_dir, from).inspect_err(|_| {
            if let Err(error) = unregister(install_dir, to) {
                eprintln!("Failed to remove the new name of a box not renamed: {error}");
            }
        });
    }
    // Sandboxie takes both names for the same box, so the old one has to go first.
    unregister(install_dir, from)?;
    register(install_dir, to, settings).inspect_err(|_| {
        if let Err(error) = register(install_dir, from, settings) {
            eprintln!("Failed to bring back a box not renamed: {error}");
        }
    })
}

/// Adds a box with the given lines, in order. Fails if the box exists.
pub(crate) fn register(
    install_dir: &Path,
    box_name: &str,
    settings: &[(String, String)],
) -> Result<(), String> {
    if !valid_box_name(box_name) {
        return Err(format!("Invalid box name: {box_name}"));
    }
    if self::settings(install_dir, box_name)?.is_some() {
        return Err(format!("The box {box_name} exists"));
    }
    let enabled = [("Enabled".to_owned(), "y".to_owned())];
    let settings = if settings.is_empty() {
        &enabled[..]
    } else {
        settings
    };
    for (name, value) in settings {
        if let Err(error) = sbie_ini(install_dir, &["append", box_name, name, value]) {
            // A box with only some of its settings would launch games with the wrong ones.
            if let Err(removal) = unregister(install_dir, box_name) {
                eprintln!("Failed to remove the partly added box {box_name}: {removal}");
            }
            return Err(error);
        }
    }
    Ok(())
}

/// Removes a box from Sandboxie's settings. Its files are left as they are.
pub(crate) fn unregister(install_dir: &Path, box_name: &str) -> Result<(), String> {
    // A setting named `*` with no value stands for the whole section.
    sbie_ini(install_dir, &["set", box_name, "*", ""])
}

/// Deletes the files of a box, which must have no programs running.
pub(crate) fn delete_contents(
    install_dir: &Path,
    box_name: &str,
    folder: &Path,
) -> Result<(), String> {
    let start = install_dir.join("Start.exe");
    let status = Command::new(&start)
        .arg(format!("/box:{box_name}"))
        .arg("delete_sandbox_silent")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|error| format!("Failed to run {}: {error}", start.display()))?;
    // Start.exe does not tell whether the deletion succeeded, so the folder is checked.
    if folder.exists() {
        return Err(format!(
            "The files of the box {box_name} remain after deleting them ({status})"
        ));
    }
    Ok(())
}

fn sbie_ini(install_dir: &Path, arguments: &[&str]) -> Result<(), String> {
    let program = install_dir.join("SbieIni.exe");
    let output = Command::new(&program)
        .args(arguments)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("Failed to run {}: {error}", program.display()))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "SbieIni.exe {} failed ({}): {}",
            arguments.first().unwrap_or(&""),
            output.status,
            String::from_utf8_lossy(&output.stdout).trim()
        ))
    }
}

/// Sandboxie reads its settings from the Windows folder if they are there, and otherwise from
/// its installation folder.
fn ini_path(install_dir: &Path) -> Result<PathBuf, String> {
    let windows = std::env::var_os("SystemRoot").map(|root| PathBuf::from(root).join(INI_NAME));
    windows
        .into_iter()
        .chain([install_dir.join(INI_NAME)])
        .find(|path| path.is_file())
        .ok_or_else(|| format!("{INI_NAME} was not found"))
}

/// Sandboxie.ini is UTF-16 with a byte order mark; other encodings are read as UTF-8.
fn decode(content: &[u8]) -> Result<String, String> {
    if let Some(content) = content.strip_prefix(&[0xFF, 0xFE]) {
        if content.len() % 2 != 0 {
            return Err(format!("{INI_NAME} is not valid UTF-16"));
        }
        let units: Vec<u16> = content
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        String::from_utf16(&units).map_err(|_| format!("{INI_NAME} is not valid UTF-16"))
    } else {
        let content = content.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(content);
        String::from_utf8(content.to_vec()).map_err(|_| format!("{INI_NAME} is not valid UTF-8"))
    }
}

/// The sections that are boxes, rather than global or user settings or templates.
fn box_names(ini: &str) -> Vec<String> {
    ini.lines()
        .filter_map(|line| line.trim().strip_prefix('[')?.strip_suffix(']'))
        .map(str::trim)
        .filter(|name| {
            valid_box_name(name)
                && !name.eq_ignore_ascii_case("GlobalSettings")
                && !["UserSettings_", "Template_"].iter().any(|prefix| {
                    name.get(..prefix.len())
                        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
                })
        })
        .map(str::to_owned)
        .collect()
}

fn section(ini: &str, box_name: &str) -> Option<Vec<(String, String)>> {
    let mut lines = None;
    for line in ini.lines() {
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            if lines.is_some() {
                break;
            }
            if name.trim().eq_ignore_ascii_case(box_name) {
                lines = Some(Vec::new());
            }
        } else if let (Some(lines), Some((name, value))) = (lines.as_mut(), line.split_once('=')) {
            lines.push((name.trim().to_owned(), value.to_owned()));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str) -> Vec<u8> {
        [0xFF, 0xFE]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect()
    }

    #[test]
    fn reads_a_box_section_in_order_with_repeated_settings() {
        let ini = decode(&utf16(
            "[GlobalSettings]\r\nFileRootPath=C:\\Sandbox\r\n\r\n[BoxA]\r\nEnabled=y\r\nClosedFilePath=C:\\ゲーム\\a\r\nClosedFilePath=b=c\r\n\r\n[BoxB]\r\nEnabled=y\r\n",
        ))
        .unwrap();
        assert_eq!(
            section(&ini, "boxa").unwrap(),
            [
                ("Enabled".to_owned(), "y".to_owned()),
                ("ClosedFilePath".to_owned(), "C:\\ゲーム\\a".to_owned()),
                ("ClosedFilePath".to_owned(), "b=c".to_owned()),
            ]
        );
        assert_eq!(section(&ini, "BoxB").unwrap().len(), 1);
        assert!(section(&ini, "BoxC").is_none());
        assert_eq!(box_names(&ini), ["BoxA", "BoxB"]);
        assert_eq!(
            box_names("[UserSettings_1D880000]\n[Template_Local_A]\n[DefaultBox]\nEnabled=y"),
            ["DefaultBox"]
        );
        assert_eq!(decode(b"[A]\nX=1").unwrap(), "[A]\nX=1");
        assert!(decode(&[0xFF, 0xFE, 0x00]).is_err());
    }

    #[test]
    fn accepts_box_names_that_sandboxie_accepts() {
        assert!(valid_box_name("Game_1"));
        assert!(!valid_box_name(""));
        assert!(!valid_box_name("Game 1"));
        assert!(!valid_box_name("ゲーム"));
        assert!(!valid_box_name(&"a".repeat(33)));
    }

    /// Adds, reads and removes the box named by `PRIMULA_SANDBOXIE_TEST_NEW_BOX`, which must
    /// not exist.
    #[test]
    #[ignore = "requires an installed, running Sandboxie and changes its settings"]
    fn registers_and_removes_a_live_box() {
        let box_name = std::env::var("PRIMULA_SANDBOXIE_TEST_NEW_BOX").unwrap();
        let start = crate::sandboxie::start_exe(None).unwrap();
        let install_dir = start.parent().unwrap();
        assert!(settings(install_dir, &box_name).unwrap().is_none());
        let lines = [
            ("Enabled".to_owned(), "y".to_owned()),
            (
                "ClosedFilePath".to_owned(),
                r"C:\Program Files\Primula Test\a".to_owned(),
            ),
            ("ClosedFilePath".to_owned(), r"C:\テスト\b".to_owned()),
            ("BorderColor".to_owned(), "#00FFFF,ttl,6".to_owned()),
        ];
        register(install_dir, &box_name, &lines).unwrap();
        let result = settings(install_dir, &box_name);
        unregister(install_dir, &box_name).unwrap();
        assert_eq!(result.unwrap().unwrap(), lines);
        assert!(settings(install_dir, &box_name).unwrap().is_none());
        assert!(register(install_dir, "Invalid Name", &lines).is_err());
    }
}
