use std::fs::File;
use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};

use tapetiles_core::layout::{MANIFEST_FILE, MAX_TIME};
use tapetiles_core::manifest::{DataFile, Level, Manifest, ManifestError};
use tapetiles_core::{Bar, BarBuilder, Bin, Timeframe, Trade};

use crate::error::Error;
use crate::rows::Rows;
use crate::schema::Table;

/// Even decades of trades need only a few megabytes of manifest.
const MAX_MANIFEST_BYTES: u64 = 64 << 20;

/// A dataset folder with a valid manifest.
///
/// Data files are opened and checked when their rows are read. Use [`verify`](crate::verify) to
/// check all of them.
#[derive(Debug)]
pub struct Dataset {
    root: PathBuf,
    manifest: Manifest,
    manifest_bytes: Vec<u8>,
    /// Timeframe of each manifest level.
    pub(crate) timeframes: Vec<Timeframe>,
    pub(crate) trade_table: Table,
    pub(crate) bar_table: Table,
    pub(crate) bin_table: Table,
}

/// Turns a manifest path into a path on this computer.
pub(crate) fn local_path(root: &Path, path: &str) -> PathBuf {
    root.join(path.split('/').collect::<PathBuf>())
}

impl Dataset {
    /// Opens the dataset in a local folder.
    ///
    /// # Errors
    /// Fails if `manifest.json` cannot be read or breaks the layout's rules.
    pub fn open(folder: impl Into<PathBuf>) -> Result<Self, Error> {
        let root = folder.into();
        let file = root.join(MANIFEST_FILE).display().to_string();
        let manifest_bytes =
            read_limited(&root.join(MANIFEST_FILE)).map_err(|source| Error::Io {
                file: file.clone(),
                source,
            })?;
        let manifest: Manifest =
            serde_json::from_slice(&manifest_bytes).map_err(|source| Error::Json {
                file: file.clone(),
                source,
            })?;
        manifest.validate().map_err(|source| Error::Manifest {
            file: file.clone(),
            source,
        })?;
        let timeframes = manifest
            .levels
            .iter()
            .map(|level| level.name.parse())
            .collect::<Result<_, _>>()
            .map_err(|error| Error::Manifest {
                file,
                source: ManifestError::Invalid(format!("{error}")),
            })?;
        Ok(Self {
            trade_table: Table::trades(&manifest),
            bar_table: Table::bars(&manifest),
            bin_table: Table::bins(&manifest),
            root,
            manifest,
            manifest_bytes,
            timeframes,
        })
    }

    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The bytes of `manifest.json` that this dataset was opened from.
    #[must_use]
    pub fn manifest_bytes(&self) -> &[u8] {
        &self.manifest_bytes
    }

    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.root
    }

    /// Where a file listed in the manifest is on this computer.
    #[must_use]
    pub fn path_of(&self, file: &DataFile) -> PathBuf {
        local_path(&self.root, &file.path)
    }

    /// Trades with `range.start <= ts < range.end`, in source order.
    ///
    /// Reads one row group at a time. Each row group is checked before any of its rows is
    /// returned, and the iterator ends after the first error.
    #[must_use]
    pub fn trades(&self, range: Range<i64>) -> Trades<'_> {
        Trades(self.trade_rows(range))
    }

    /// Bars whose start lies in `range.start..range.end`. A bar always covers its whole step, so
    /// the last one may include trades at or after `range.end`.
    ///
    /// Bars come from [`source_level`](Self::source_level) when there is one, else from trades.
    /// The result is exact either way.
    #[must_use]
    pub fn bars(&self, timeframe: Timeframe, range: Range<i64>) -> Bars<'_> {
        let source = whole_bars(timeframe, &range);
        let source = match self.source_index(timeframe) {
            Some(level) => Source::Bars(self.level_rows(level, source)),
            None => Source::Trades(self.trade_rows(source)),
        };
        Bars {
            source,
            builder: Some(BarBuilder::new(timeframe)),
            timeframe,
        }
    }

    /// Price bins whose minute starts in `range.start..range.end`.
    ///
    /// # Errors
    /// Fails if the dataset was written without bins.
    pub fn bins(&self, range: Range<i64>) -> Result<Bins<'_>, Error> {
        self.bin_rows(range).map(Bins).ok_or(Error::NoBins)
    }

    /// The coarsest stored level that `timeframe` can be built from.
    #[must_use]
    pub fn source_level(&self, timeframe: Timeframe) -> Option<&Level> {
        self.manifest.levels.get(self.source_index(timeframe)?)
    }

    fn source_index(&self, timeframe: Timeframe) -> Option<usize> {
        self.timeframes
            .iter()
            .rposition(|&level| timeframe.is_multiple_of(level))
    }

    pub(crate) fn trade_rows(&self, range: Range<i64>) -> Rows<'_, Trade> {
        let files = &self.manifest.trades.files;
        Rows::new(&self.root, &self.trade_table, (), files, range)
    }

    /// Rows of the level at `index` in the manifest.
    pub(crate) fn level_rows(&self, index: usize, range: Range<i64>) -> Rows<'_, Bar> {
        let files = &self.manifest.levels[index].files;
        let timeframe = self.timeframes[index];
        Rows::new(&self.root, &self.bar_table, timeframe, files, range)
    }

    pub(crate) fn bin_rows(&self, range: Range<i64>) -> Option<Rows<'_, Bin>> {
        let bins = self.manifest.bins.as_ref()?;
        Some(Rows::new(
            &self.root,
            &self.bin_table,
            bins.bin_size,
            &bins.files,
            range,
        ))
    }
}

fn read_limited(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(std::io::Error::other("the manifest is over 64 MiB"));
    }
    Ok(bytes)
}

/// The times covered by every bar that starts inside `range`.
fn whole_bars(timeframe: Timeframe, range: &Range<i64>) -> Range<i64> {
    // Times outside the layout's limits hold no data, and clamping them rules out overflow.
    let start = range.start.clamp(0, MAX_TIME + 1);
    let end = range.end.clamp(0, MAX_TIME + 1);
    let step = timeframe.step();
    let first = timeframe.floor(start + step - 1);
    if first >= end {
        return 0..0;
    }
    first..timeframe.floor(end - 1) + step
}

/// Iterator over trades. See [`Dataset::trades`].
#[derive(Debug)]
pub struct Trades<'a>(Rows<'a, Trade>);

impl Iterator for Trades<'_> {
    type Item = Result<Trade, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
}

/// Iterator over price bins. See [`Dataset::bins`].
#[derive(Debug)]
pub struct Bins<'a>(Rows<'a, Bin>);

impl Iterator for Bins<'_> {
    type Item = Result<Bin, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
}

/// Iterator over bars. See [`Dataset::bars`].
#[derive(Debug)]
pub struct Bars<'a> {
    source: Source<'a>,
    /// `None` once the last bar was returned or an error ended the iteration.
    builder: Option<BarBuilder>,
    timeframe: Timeframe,
}

#[derive(Debug)]
enum Source<'a> {
    Bars(Rows<'a, Bar>),
    Trades(Rows<'a, Trade>),
}

impl Iterator for Bars<'_> {
    type Item = Result<Bar, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        while let Some(builder) = &mut self.builder {
            let next = match &mut self.source {
                Source::Bars(rows) => rows.next(),
                // A single trade is a bar of its own, so both sources merge the same way.
                Source::Trades(rows) => rows
                    .next()
                    .map(|trade| trade.map(|trade| Bar::from_trade(trade.ts, &trade))),
            };
            let finished = match next {
                None => return self.builder.take()?.finish().map(Ok),
                Some(Ok(piece)) => builder.push_bar(&piece).map_err(|source| Error::Bar {
                    timeframe: self.timeframe,
                    ts: self.timeframe.floor(piece.ts),
                    source,
                }),
                Some(Err(error)) => Err(error),
            };
            match finished {
                Ok(None) => {}
                Ok(Some(bar)) => return Some(Ok(bar)),
                Err(error) => {
                    self.builder = None;
                    return Some(Err(error));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_bars_start_inside_the_range() {
        let minute = Timeframe::seconds(60);
        let step = minute.step();
        assert_eq!(whole_bars(minute, &(0..1)), 0..step);
        assert_eq!(whole_bars(minute, &(1..step)), 0..0);
        assert_eq!(whole_bars(minute, &(1..step + 1)), step..2 * step);
        assert_eq!(whole_bars(minute, &(5..5)), 0..0);
        let reversed = Range { start: 9, end: 1 };
        assert_eq!(whole_bars(minute, &reversed), 0..0);
        assert_eq!(whole_bars(minute, &(i64::MIN..0)), 0..0);
        let all = whole_bars(minute, &(i64::MIN..i64::MAX));
        assert!(all.start == 0 && all.end > MAX_TIME);
        assert_eq!(whole_bars(minute, &(i64::MAX - 1..i64::MAX)), 0..0);
    }
}
