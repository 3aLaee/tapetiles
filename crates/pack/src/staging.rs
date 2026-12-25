use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::TempDir;

use crate::error::{Error, Result};

const DATA: &str = "data";

/// The folder a dataset is built in, next to its target.
///
/// The target only appears once everything is written. A failed run deletes this
/// folder; a killed one leaves it behind under a name that starts with a dot.
pub(crate) struct Staging {
    /// Holds [`DATA`] instead of being the dataset itself, because temporary folders
    /// are private to the user on Unix and a dataset must be readable by a web server.
    temporary: TempDir,
    data: PathBuf,
    target: PathBuf,
}

impl Staging {
    pub fn create(target: &Path) -> Result<Self> {
        let (parent, prefix) = place(target)?;
        ensure_replaceable(target)?;
        fs::create_dir_all(parent).map_err(Error::io(parent))?;
        let temporary = tempfile::Builder::new()
            .prefix(&prefix)
            .tempdir_in(parent)
            .map_err(Error::io(parent))?;
        let data = temporary.path().join(DATA);
        fs::create_dir(&data).map_err(Error::io(&data))?;
        Ok(Self {
            temporary,
            data,
            target: target.to_owned(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.data
    }

    /// Moves the finished dataset to its target in one step.
    ///
    /// The target was replaceable when the run began. If that has changed, the dataset
    /// stays where it is, because it may have taken hours to build.
    pub fn publish(self) -> Result<()> {
        let moved = patiently(|| match fs::remove_dir(&self.target) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => fs::rename(&self.data, &self.target),
        });
        moved.map_err(|source| {
            let finished = self.temporary.keep().join(DATA);
            Error::NotMoved {
                finished,
                target: self.target,
                source,
            }
        })
    }
}

/// Lists the working folders of other runs with the same target. They were left behind
/// by runs that did not finish, or belong to one that is still going.
///
/// # Errors
/// Fails if `target` does not name a folder or the folder around it cannot be read.
pub fn unfinished_runs(target: &Path) -> Result<Vec<PathBuf>> {
    let (parent, prefix) = place(target)?;
    let entries = match fs::read_dir(parent) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.map_err(Error::io(parent))?,
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(Error::io(parent))?;
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

/// The folder around a target, and how the names of its working folders start.
fn place(target: &Path) -> Result<(&Path, String)> {
    let name = target
        .file_name()
        .ok_or_else(|| Error::Option(format!("{} does not name a new folder", target.display())))?;
    let parent = match target.parent() {
        Some(parent) if parent != Path::new("") => parent,
        _ => Path::new("."),
    };
    Ok((parent, format!(".{}.partial-", name.to_string_lossy())))
}

/// Finds out before any work is done whether the target can be replaced at the end.
fn ensure_replaceable(target: &Path) -> Result<()> {
    let metadata = match fs::symlink_metadata(target) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        metadata => metadata.map_err(Error::io(target))?,
    };
    // Windows junctions and mounted volumes count as links here.
    if metadata.is_symlink() {
        return Err(Error::Option(format!(
            "{} is a link or a mount point; name the folder it leads to, or a new one",
            target.display()
        )));
    }
    let mut entries = fs::read_dir(target).map_err(Error::io(target))?;
    if entries.next().is_some() {
        return Err(Error::TargetNotEmpty(target.to_owned()));
    }
    drop(entries);
    // Only trying it shows whether another program is using the folder.
    fs::remove_dir(target)
        .and_then(|()| patiently(|| fs::create_dir(target)))
        .map_err(|source| Error::TargetInUse {
            target: target.to_owned(),
            source,
        })
}

/// Windows refuses to replace a folder while a virus scanner still has it or one of its
/// new files open. That passes within moments, so it must not cost a long run.
fn patiently(action: impl Fn() -> io::Result<()>) -> io::Result<()> {
    const WAITS: [u64; 6] = [50, 100, 250, 500, 1_000, 2_000];
    for wait in WAITS {
        match action() {
            Err(error) if cfg!(windows) && error.kind() == io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(wait));
            }
            result => return result,
        }
    }
    action()
}
