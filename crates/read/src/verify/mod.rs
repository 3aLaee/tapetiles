//! Checks a whole dataset against the layout and against its own trades.

mod contents;
mod files;

use std::fmt;

use crate::dataset::Dataset;
use crate::error::Error;
use crate::time::format_utc;

/// One damaged file can cause millions of wrong bars. The first few are enough to act on.
const MAX_PROBLEMS: usize = 20;

/// One thing that is wrong with a dataset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Path of the file inside the dataset, or `manifest.json`.
    pub file: String,
    /// Time of the row concerned, in microseconds.
    pub time: Option<i64>,
    pub what: String,
    /// The expected and the actual value, when the problem is a difference between two.
    pub values: Option<(String, String)>,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", self.file)?;
        if let Some(time) = self.time {
            write!(f, "{}: ", format_utc(time))?;
        }
        f.write_str(&self.what)?;
        match &self.values {
            Some((expected, actual)) => write!(f, ": expected {expected}, found {actual}"),
            None => Ok(()),
        }
    }
}

impl From<Error> for Problem {
    fn from(error: Error) -> Self {
        let mut what = String::new();
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            what = format!("{what}: {cause}");
            source = cause.source();
        }
        let (file, what) = match error {
            Error::Io { file, .. } => (file, format!("cannot be read{what}")),
            Error::Json { file, .. } | Error::Manifest { file, .. } => {
                (file, format!("is not valid{what}"))
            }
            Error::Parquet {
                file, what: part, ..
            } => (file, format!("{part} cannot be decoded{what}")),
            Error::Layout { file, reason } => (file, reason),
            Error::Row { file, row, reason } => (file, format!("row {row}: {reason}")),
            error @ (Error::Bar { .. } | Error::NoBins) => {
                (String::from("manifest.json"), format!("{error}{what}"))
            }
        };
        Self {
            file,
            time: None,
            what,
            values: None,
        }
    }
}

/// What a verification looked at and what it found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub problems: Vec<Problem>,
    /// Checking stopped early because there were too many problems to list.
    pub gave_up: bool,
    /// Whether bars and bins were compared with the trades. This is skipped when a file is
    /// damaged, because the comparison would only repeat that damage many times over.
    pub compared: bool,
    pub files: u64,
    pub trades: u64,
    pub bars: u64,
    pub bins: u64,
}

impl Report {
    /// Whether every file is intact and every bar and bin matches the trades.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.problems.is_empty() && self.compared && !self.gave_up
    }

    fn add(&mut self, problem: Problem) {
        if self.problems.len() < MAX_PROBLEMS {
            self.problems.push(problem);
        } else {
            self.gave_up = true;
        }
    }
}

/// Checks every file of a dataset, then recomputes every bar and bin from the trades.
#[must_use]
pub fn verify(dataset: &Dataset) -> Report {
    let mut report = Report {
        problems: Vec::new(),
        gave_up: false,
        compared: false,
        files: 0,
        trades: 0,
        bars: 0,
        bins: 0,
    };
    files::check(dataset, &mut report);
    if report.problems.is_empty() {
        report.compared = contents::compare(dataset, &mut report);
    }
    report
}
