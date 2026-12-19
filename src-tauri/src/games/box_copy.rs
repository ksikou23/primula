//! Copying the folder of a game that has no installer into a box. The files are written from
//! outside the box, so they may come from the network.

use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

const BUFFER_SIZE: usize = 1 << 20;

/// Told the bytes copied so far and those to copy in all. Returns false to stop.
pub(super) type Progress<'a> = dyn FnMut(u64, u64) -> bool + 'a;

/// Copies a folder's contents into a new folder.
pub(super) fn copy(
    source: &Path,
    destination: &Path,
    progress: &mut Progress<'_>,
) -> Result<(), String> {
    std::fs::create_dir_all(destination).map_err(|error| io_error(&error))?;
    // Written as Windows tells the path, which may then be longer than 260 characters.
    let destination = std::fs::canonicalize(destination).map_err(|error| io_error(&error))?;
    let source = std::fs::canonicalize(source).map_err(|error| io_error(&error))?;
    let mut files = Vec::new();
    let mut folders = vec![PathBuf::new()];
    let mut next = 0;
    while let Some(folder) = folders.get(next).cloned() {
        next += 1;
        let entries = std::fs::read_dir(source.join(&folder)).map_err(|error| io_error(&error))?;
        for entry in entries {
            let entry = entry.map_err(|error| io_error(&error))?;
            let kind = entry.file_type().map_err(|error| io_error(&error))?;
            let relative = folder.join(entry.file_name());
            if kind.is_dir() {
                folders.push(relative);
            } else if let Ok(metadata) = std::fs::metadata(entry.path())
                // Links to folders are left out, as they may lead round in circles.
                && metadata.is_file()
            {
                files.push((relative, metadata));
            }
        }
    }
    for folder in &folders {
        std::fs::create_dir_all(destination.join(folder)).map_err(|error| io_error(&error))?;
    }
    let total = files.iter().map(|(_, metadata)| metadata.len()).sum();
    let mut done = 0;
    for (relative, metadata) in files {
        let mut input = File::open(source.join(&relative)).map_err(|error| io_error(&error))?;
        let mut output =
            File::create(destination.join(&relative)).map_err(|error| io_error(&error))?;
        copy_data(&mut input, &mut output, &mut done, total, progress)?;
        if let Ok(modified) = metadata.modified()
            && let Err(error) = output.set_modified(modified)
        {
            eprintln!("Failed to keep the time of a copied file: {error}");
        }
    }
    progress(total, total);
    Ok(())
}

fn copy_data(
    input: &mut impl Read,
    output: &mut impl Write,
    done: &mut u64,
    total: u64,
    progress: &mut Progress<'_>,
) -> Result<(), String> {
    let mut buffer = vec![0; BUFFER_SIZE];
    loop {
        if !progress(*done, total) {
            return Err("cancelled".to_owned());
        }
        let read = match input.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(io_error(&error)),
        };
        output
            .write_all(&buffer[..read])
            .map_err(|error| io_error(&error))?;
        *done += read as u64;
    }
}

fn io_error(error: &std::io::Error) -> String {
    eprintln!("Failed to copy a game into a box: {error}");
    match error.kind() {
        ErrorKind::StorageFull => "disk_full",
        ErrorKind::NotFound => "file_not_found",
        _ => "copy_failed",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("primula-box-copy-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn copies_a_folder_with_writable_files() {
        let test = TestFolder::new();
        let source = test.0.join("タイトル");
        std::fs::create_dir_all(source.join("data/empty")).unwrap();
        std::fs::write(source.join("game.exe"), "game").unwrap();
        std::fs::write(source.join("data/a.dat"), "data").unwrap();
        let mut permissions = std::fs::metadata(source.join("game.exe"))
            .unwrap()
            .permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(source.join("game.exe"), permissions.clone()).unwrap();

        let destination = test.0.join("box/Games/タイトル");
        let mut last = (0, 0);
        copy(&source, &destination, &mut |done, total| {
            last = (done, total);
            true
        })
        .unwrap();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(source.join("game.exe"), permissions).unwrap();
        assert_eq!(last, (8, 8));
        assert!(destination.join("data/empty").is_dir());
        assert_eq!(
            std::fs::read(destination.join("data/a.dat")).unwrap(),
            b"data"
        );
        let copied = std::fs::metadata(destination.join("game.exe")).unwrap();
        assert!(!copied.permissions().readonly());
        assert_eq!(
            copied.modified().unwrap(),
            std::fs::metadata(source.join("game.exe"))
                .unwrap()
                .modified()
                .unwrap()
        );
    }

    #[test]
    fn stops_when_told() {
        let test = TestFolder::new();
        let source = test.0.join("title");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("game.exe"), "game").unwrap();
        assert_eq!(
            copy(&source, &test.0.join("out"), &mut |_, _| false),
            Err("cancelled".to_owned())
        );
    }
}
