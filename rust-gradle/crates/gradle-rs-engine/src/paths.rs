use crate::BuildError;
use std::fs::{self, Metadata};
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) fn valid_project_name(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with(' ')
        || name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|ch| ch.is_control() || "<>:\"/\\|?*".contains(ch))
    {
        return false;
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let stem = stem.to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub(crate) fn project_root(path: &Path) -> Result<PathBuf, BuildError> {
    let path: PathBuf = path.components().collect();
    let mut current = path.clone();
    loop {
        let metadata =
            fs::symlink_metadata(&current).map_err(|error| path_io("inspect", &current, error))?;
        check_entry(&current, &metadata, Kind::Directory)?;
        let Some(parent) = current.parent() else {
            break;
        };
        if parent == current || parent.as_os_str().is_empty() {
            break;
        }
        current = parent.to_path_buf();
    }
    fs::canonicalize(&path).map_err(|error| path_io("canonicalize", &path, error))
}
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Directory,
    File,
}

// Check each entry before descending, including dangling links and Windows junctions.
pub(crate) fn checked_path(
    root: &Path,
    path: &Path,
    kind: Kind,
) -> Result<Option<PathBuf>, BuildError> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| outside_root(root, path))?;
    if !relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(outside_root(root, path));
    }
    let mut current = root.to_path_buf();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        current.push(part.as_os_str());
        let expected = if parts.peek().is_none() {
            kind
        } else {
            Kind::Directory
        };
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(path_io("inspect", &current, error)),
        };
        check_entry(&current, &metadata, expected)?;
    }
    let canonical =
        fs::canonicalize(&path).map_err(|error| path_io("canonicalize", &path, error))?;
    if !canonical.starts_with(root) {
        return Err(outside_root(root, &canonical));
    }
    Ok(Some(canonical))
}

fn outside_root(root: &Path, path: &Path) -> BuildError {
    BuildError::new(format!(
        "path {} is outside {}",
        path.display(),
        root.display()
    ))
}

fn check_entry(path: &Path, metadata: &Metadata, kind: Kind) -> Result<(), BuildError> {
    #[cfg(windows)]
    let reparse_point = {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    };
    #[cfg(not(windows))]
    let reparse_point = false;
    if metadata.file_type().is_symlink() || reparse_point {
        return Err(BuildError::new(format!(
            "path {} cannot be a symbolic link or reparse point",
            path.display()
        )));
    }
    let expected = match kind {
        Kind::Directory if metadata.is_dir() => return Ok(()),
        Kind::File if metadata.is_file() => return Ok(()),
        Kind::Directory => "directory",
        Kind::File => "regular file",
    };
    Err(BuildError::new(format!(
        "path {} is not a {expected}",
        path.display()
    )))
}

pub(crate) fn output_files(project: &Path, dir: &Path) -> Result<Vec<PathBuf>, BuildError> {
    let mut files = Vec::new();
    if checked_path(project, dir, Kind::Directory)?.is_some() {
        walk_outputs(dir, &mut files)?;
        files.sort();
    }
    Ok(files)
}

fn walk_outputs(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), BuildError> {
    for entry in fs::read_dir(dir).map_err(|error| path_io("read", dir, error))? {
        let entry = entry.map_err(|error| path_io("read directory entry in", dir, error))?;
        let path = entry.path();
        let metadata =
            fs::symlink_metadata(&path).map_err(|error| path_io("inspect", &path, error))?;
        if metadata.is_dir() {
            check_entry(&path, &metadata, Kind::Directory)?;
            walk_outputs(&path, files)?;
        } else {
            check_entry(&path, &metadata, Kind::File)?;
            files.push(path);
        }
    }
    Ok(())
}

pub(crate) fn path_io(action: &str, path: &Path, error: io::Error) -> BuildError {
    BuildError::new(format!("{action} {}: {error}", path.display()))
}

pub(crate) fn create_dir(path: &Path) -> Result<(), BuildError> {
    fs::create_dir_all(path).map_err(|error| path_io("create directory", path, error))
}

fn ensure_directory(root: &Path, path: &Path) -> Result<bool, BuildError> {
    if checked_path(root, path, Kind::Directory)?.is_some() {
        return Ok(false);
    }
    ensure_directory(root, path.parent().expect("directory below project root"))?;
    let created = match fs::create_dir(path) {
        Ok(()) => true,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
        Err(error) => return Err(path_io("create directory", path, error)),
    };
    checked_path(root, path, Kind::Directory)?
        .ok_or_else(|| BuildError::new(format!("directory disappeared: {}", path.display())))?;
    Ok(created)
}

// A fresh directory on the same filesystem allows rename to replace an output
// file entry without truncating any existing hard-linked file.
pub(crate) struct Stage {
    path: PathBuf,
    preserve: bool,
}

impl Stage {
    pub(crate) fn new(root: &Path, parent: &Path) -> Result<Self, BuildError> {
        ensure_directory(root, parent)?;
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".gradle-rs-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        preserve: false,
                    })
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(path_io("create staging directory", &path, error)),
            }
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn publish_tree(&self, project: &Path, output_dir: &Path) -> Result<(), BuildError> {
        let destinations = output_files(project, self.path())?
            .into_iter()
            .map(|file| {
                let relative = file.strip_prefix(self.path()).expect("staged file");
                let destination = output_dir.join(relative);
                checked_path(project, &destination, Kind::File)?;
                Ok((file, destination))
            })
            .collect::<Result<Vec<_>, BuildError>>()?;
        let mut backup = Stage::new(
            project,
            output_dir.parent().expect("output directory parent"),
        )?;
        let output_created = ensure_directory(project, output_dir)?;
        let mut entries = Vec::with_capacity(destinations.len());
        let result = (|| {
            for (file, destination) in destinations {
                let relative = destination
                    .strip_prefix(output_dir)
                    .expect("output destination");
                let backup_path = backup.path().join(relative);
                ensure_directory(project, destination.parent().expect("output file parent"))?;
                entries.push(PublishedFile {
                    destination,
                    old_output: None,
                    published: false,
                });
                let entry = entries.last_mut().expect("publication entry");
                if checked_path(project, &entry.destination, Kind::File)?.is_some() {
                    create_dir(backup_path.parent().expect("backup file parent"))?;
                    fs::rename(&entry.destination, &backup_path)
                        .map_err(|error| path_io("stage old output", &entry.destination, error))?;
                    entry.old_output = Some(backup_path);
                }
                fs::rename(&file, &entry.destination)
                    .map_err(|error| path_io("publish output", &entry.destination, error))?;
                entry.published = true;
            }
            Ok::<(), BuildError>(())
        })();
        if let Err(error) = result {
            return match rollback_published(&entries) {
                Ok(()) => {
                    if output_created {
                        let _ = fs::remove_dir(output_dir);
                    }
                    Err(error)
                }
                Err(rollback) => {
                    backup.preserve = true;
                    Err(BuildError::new(format!(
                        "{error}; rollback failed: {rollback}; backup retained at {}",
                        backup.path().display()
                    )))
                }
            };
        }
        Ok(())
    }
}

struct PublishedFile {
    destination: PathBuf,
    old_output: Option<PathBuf>,
    published: bool,
}

fn rollback_published(entries: &[PublishedFile]) -> Result<(), String> {
    let mut errors = Vec::new();
    for entry in entries.iter().rev() {
        if let Some(old_output) = &entry.old_output {
            if let Err(error) = fs::rename(old_output, &entry.destination) {
                errors.push(format!("restore {}: {error}", entry.destination.display()));
            }
        } else if entry.published {
            if let Err(error) = fs::remove_file(&entry.destination) {
                if error.kind() != ErrorKind::NotFound {
                    errors.push(format!("remove {}: {error}", entry.destination.display()));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.preserve {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

pub(crate) fn publish_file(
    project: &Path,
    staged: &Path,
    destination: &Path,
) -> Result<(), BuildError> {
    checked_path(project, staged, Kind::File)?;
    checked_path(project, destination, Kind::File)?;
    fs::rename(staged, destination).map_err(|error| path_io("publish output", destination, error))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;

    fn hold_without_delete_sharing(path: &Path) -> File {
        const FILE_SHARE_READ: u32 = 0x0001;
        const FILE_SHARE_WRITE: u32 = 0x0002;
        OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(path)
            .unwrap()
    }

    #[test]
    fn restores_backup_when_staged_file_cannot_move() {
        let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
        let fixture = Stage::new(&temp, &temp).unwrap();
        let project = fixture.path();
        let output = project.join("output");
        let stage = Stage::new(project, project).unwrap();
        fs::create_dir(&output).unwrap();
        for name in ["first.txt", "last.txt"] {
            fs::write(output.join(name), b"old output").unwrap();
            fs::write(stage.path().join(name), b"new output").unwrap();
        }
        let _locked = hold_without_delete_sharing(&stage.path().join("last.txt"));

        let error = stage.publish_tree(project, &output).unwrap_err();
        assert!(error.message.contains("publish output"), "{error}");
        assert_eq!(fs::read(output.join("first.txt")).unwrap(), b"old output");
        assert_eq!(fs::read(output.join("last.txt")).unwrap(), b"old output");
    }

    #[test]
    fn leaves_locked_archive_intact() {
        let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
        let fixture = Stage::new(&temp, &temp).unwrap();
        let project = fixture.path();
        let archive = project.join("output.jar");
        let staged = project.join("staged.jar");
        fs::write(&archive, b"old archive").unwrap();
        fs::write(&staged, b"new archive").unwrap();
        let _locked = hold_without_delete_sharing(&archive);

        let error = publish_file(project, &staged, &archive).unwrap_err();
        assert!(error.message.contains("publish output"), "{error}");
        assert_eq!(fs::read(&archive).unwrap(), b"old archive");
    }
}
