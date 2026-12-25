use std::io;
use std::path::{Path, PathBuf};

use tapetiles_core::manifest::ManifestError;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why a dataset could not be built. Nothing is left at the target when this is returned.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// One row of the input cannot be packed.
    #[error("{file}, row {row}: {reason}")]
    Row {
        file: String,
        /// Counted from 1.
        row: u64,
        reason: String,
    },
    /// A whole input file cannot be read.
    #[error("{file}: {reason}")]
    Input { file: String, reason: String },
    /// The cause is the error's source, not part of its text.
    #[error("cannot access {}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("cannot write {}: {reason}", path.display())]
    Write { path: PathBuf, reason: String },
    #[error("{0}")]
    Option(String),
    #[error("{} already exists and is not empty", .0.display())]
    TargetNotEmpty(PathBuf),
    #[error("{} cannot be replaced; it may be a mount point or in use by another program", target.display())]
    TargetInUse { target: PathBuf, source: io::Error },
    /// Everything was written, but something happened to the target during the run.
    #[error(
        "the dataset is finished but could not be moved to {}; it was kept in {}",
        target.display(),
        finished.display()
    )]
    NotMoved {
        finished: PathBuf,
        target: PathBuf,
        source: io::Error,
    },
    #[error("the input holds no trades")]
    NoTrades,
    /// A bar or bin has a total past the layout's limits. During reading this is reported
    /// as [`Error::Row`].
    #[error("{0}")]
    Total(String),
    #[error("the finished dataset is not valid")]
    Manifest(#[from] ManifestError),
}

impl Error {
    pub(crate) fn input(file: impl Into<String>, reason: impl ToString) -> Self {
        Self::Input {
            file: file.into(),
            reason: reason.to_string(),
        }
    }

    pub(crate) fn write(path: &Path, reason: impl ToString) -> Self {
        Self::Write {
            path: path.to_owned(),
            reason: reason.to_string(),
        }
    }

    /// For `map_err`: names the path an I/O error belongs to.
    pub(crate) fn io(path: &Path) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}
