//! The `manifest.json` that ties a dataset's files together.

use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};

use crate::decimal::MAX_DECIMALS;
use crate::layout::{FORMAT, MAX_INTEGER, MAX_TIME, VERSION};
use crate::timeframe::Timeframe;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub version: u32,
    pub generator: String,
    pub symbol: String,
    #[serde(deserialize_with = "nullable")]
    pub base: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub quote: Option<String>,
    pub price_decimals: u8,
    pub qty_decimals: u8,
    pub first: i64,
    pub last: i64,
    pub trades: Trades,
    pub levels: Vec<Level>,
    #[serde(deserialize_with = "nullable")]
    pub bins: Option<Bins>,
    #[serde(deserialize_with = "complete_gaps")]
    pub gaps: Vec<Gap>,
    pub source: Source,
}

/// Reads a key that may be null but must be there. Serde would take a missing key for null.
fn nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer)
}

/// Reads the gaps of a manifest, where `note` must be there. A list of gaps written by hand may
/// leave it out.
fn complete_gaps<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Gap>, D::Error> {
    #[derive(Deserialize)]
    struct Complete {
        from: i64,
        to: i64,
        kind: GapKind,
        #[serde(deserialize_with = "nullable")]
        note: Option<String>,
    }
    let gaps = Vec::<Complete>::deserialize(deserializer)?.into_iter();
    Ok(gaps
        .map(|gap| Gap {
            from: gap.from,
            to: gap.to,
            kind: gap.kind,
            note: gap.note,
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trades {
    pub rows: u64,
    pub has_ids: bool,
    pub files: Vec<DataFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Level {
    pub name: String,
    pub step: i64,
    pub rows: u64,
    pub files: Vec<DataFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bins {
    pub step: i64,
    pub bin_size: i64,
    pub rows: u64,
    pub files: Vec<DataFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataFile {
    pub path: String,
    pub sha256: String,
    pub rows: u64,
    pub first: i64,
    pub last: i64,
    pub bytes: u64,
    pub footer_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GapKind {
    Halt,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    pub from: i64,
    /// The first microsecond after the gap.
    pub to: i64,
    pub kind: GapKind,
    pub note: Option<String>,
}

/// Checks that gaps have valid times, are in time order and do not overlap.
///
/// # Errors
/// Returns the first problem found.
pub fn validate_gaps(gaps: &[Gap]) -> Result<(), ManifestError> {
    for &Gap { from, to, .. } in gaps {
        ensure(0 <= from && from < to && to <= MAX_TIME, || {
            format!("a gap has an invalid time range {from}..{to}")
        })?;
    }
    match gaps.windows(2).find(|pair| pair[0].to > pair[1].from) {
        None => Ok(()),
        Some(pair) => Err(ManifestError::Invalid(format!(
            "the gap from {} starts before the gap listed before it ends at {}",
            pair[1].from, pair[0].to
        ))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub name: String,
    /// The trades were generated and never happened.
    pub synthetic: bool,
    #[serde(deserialize_with = "nullable")]
    pub url: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub licence: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub attribution: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub changes: Option<String>,
    pub inputs: Vec<Input>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    pub name: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("not a TapeTiles manifest (format is {0:?})")]
    Format(String),
    #[error("layout version {0} is not supported; this build reads version {VERSION}")]
    Version(u32),
    #[error("{0}")]
    Invalid(String),
}

impl Manifest {
    /// Checks everything that can be checked without opening the data files.
    ///
    /// # Errors
    /// Returns the first problem found.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.format != FORMAT {
            return Err(ManifestError::Format(self.format.clone()));
        }
        if self.version != VERSION {
            return Err(ManifestError::Version(self.version));
        }
        ensure(!self.symbol.is_empty(), || "symbol is empty".into())?;
        ensure(
            self.price_decimals.max(self.qty_decimals) <= MAX_DECIMALS,
            || format!("more than {MAX_DECIMALS} decimals"),
        )?;
        check_range("dataset", self.first, self.last)?;

        let mut paths = HashSet::new();
        let trades = &self.trades;
        check_files("trades", trades.rows, &trades.files, &mut paths)?;
        ensure(
            trades.files.first().map(|file| file.first) == Some(self.first),
            || "first does not match the first trade file".into(),
        )?;
        ensure(
            trades.files.last().map(|file| file.last) == Some(self.last),
            || "last does not match the last trade file".into(),
        )?;
        self.check_levels(&mut paths)?;
        if let Some(bins) = &self.bins {
            ensure(bins.step == Timeframe::MINUTE.step(), || {
                "bins must use a 1m step".into()
            })?;
            ensure((1..=MAX_INTEGER).contains(&bins.bin_size), || {
                format!("bin_size {} is outside 1..=2^53-1", bins.bin_size)
            })?;
            check_files("bins/1m", bins.rows, &bins.files, &mut paths)?;
        }
        validate_gaps(&self.gaps)?;
        for input in &self.source.inputs {
            ensure(is_hex(&input.sha256, 64), || {
                format!("input {:?} has a malformed sha256", input.name)
            })?;
            ensure(input.bytes <= MAX_INTEGER.cast_unsigned(), || {
                format!("input {:?} has more than 2^53-1 bytes", input.name)
            })?;
        }
        Ok(())
    }

    fn check_levels<'a>(&'a self, paths: &mut HashSet<&'a str>) -> Result<(), ManifestError> {
        let mut previous: Option<Timeframe> = None;
        for level in &self.levels {
            let timeframe: Timeframe = level
                .name
                .parse()
                .map_err(|error| ManifestError::Invalid(format!("{error}")))?;
            ensure(!level.name.starts_with('0'), || {
                format!("level {} starts with a zero", level.name)
            })?;
            ensure(timeframe.step() == level.step, || {
                format!("level {} has step {}", level.name, level.step)
            })?;
            ensure(
                previous.is_none_or(|finer| timeframe > finer && timeframe.is_multiple_of(finer)),
                || {
                    format!(
                        "level {} is not a multiple of the level before it",
                        level.name
                    )
                },
            )?;
            previous = Some(timeframe);
            let folder = format!("bars/{}", level.name);
            check_files(&folder, level.rows, &level.files, paths)?;
            // Trades and bins can split many rows with the same time over two files.
            // A time has only one bar.
            ensure(
                level
                    .files
                    .windows(2)
                    .all(|pair| pair[0].last < pair[1].first),
                || format!("two files of {folder} hold the same bar"),
            )?;
        }
        ensure(
            self.levels
                .iter()
                .any(|level| level.step == Timeframe::MINUTE.step()),
            || "level 1m is missing".into(),
        )
    }
}

fn ensure(ok: bool, message: impl FnOnce() -> String) -> Result<(), ManifestError> {
    if ok {
        Ok(())
    } else {
        Err(ManifestError::Invalid(message()))
    }
}

fn check_range(what: &str, first: i64, last: i64) -> Result<(), ManifestError> {
    ensure(0 <= first && first <= last && last <= MAX_TIME, || {
        format!("{what} has an invalid time range {first}..{last}")
    })
}

/// Checks the files of one folder against each other and the total number of rows.
fn check_files<'a>(
    folder: &str,
    rows: u64,
    files: &'a [DataFile],
    paths: &mut HashSet<&'a str>,
) -> Result<(), ManifestError> {
    ensure(!files.is_empty(), || format!("{folder} has no files"))?;
    let mut total: u64 = 0;
    for file in files {
        ensure(is_data_path(&file.path, folder), || {
            format!("{folder} has a file with an invalid path {:?}", file.path)
        })?;
        ensure(paths.insert(&file.path), || {
            format!("{} is listed twice", file.path)
        })?;
        ensure(is_hex(&file.sha256, 64), || {
            format!("{} has a malformed sha256", file.path)
        })?;
        ensure(file.rows > 0, || format!("{} has no rows", file.path))?;
        ensure(file.bytes <= MAX_INTEGER.cast_unsigned(), || {
            format!("{} has more than 2^53-1 bytes", file.path)
        })?;
        ensure(
            0 < file.footer_bytes && file.footer_bytes < file.bytes,
            || format!("{} has an invalid footer size", file.path),
        )?;
        check_range(&file.path, file.first, file.last)?;
        total = total.saturating_add(file.rows);
    }
    ensure(total == rows, || {
        format!("{folder} lists {rows} rows but its files hold {total}")
    })?;
    ensure(rows <= MAX_INTEGER.cast_unsigned(), || {
        format!("{folder} has more than 2^53-1 rows")
    })?;
    ensure(
        files.windows(2).all(|pair| pair[0].last <= pair[1].first),
        || format!("the files of {folder} are not in time order"),
    )
}

/// Whether `path` is `<folder>/<partition>-<part>-<hash>.parquet`.
///
/// A manifest may come from anywhere. Such a path cannot leave the dataset's folder.
fn is_data_path(path: &str, folder: &str) -> bool {
    let is_number = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    let parts = path
        .strip_prefix(folder)
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(|name| name.strip_suffix(".parquet"))
        .and_then(|name| name.rsplit_once('-'))
        .and_then(|(rest, hash)| Some((rest.rsplit_once('-')?, hash)));
    let Some(((partition, part), hash)) = parts else {
        return false;
    };
    let is_partition = match partition.split_once('-') {
        Some((year, month)) => {
            year.len() == 4 && month.len() == 2 && is_number(year) && is_number(month)
        }
        None => partition == "all" || (partition.len() == 4 && is_number(partition)),
    };
    is_partition && part.len() >= 3 && is_number(part) && is_hex(hash, 16)
}

/// Whether `text` is exactly this many lowercase hexadecimal digits.
fn is_hex(text: &str, digits: usize) -> bool {
    text.len() == digits
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(folder: &str, part: u8, rows: u64, first: i64, last: i64) -> DataFile {
        DataFile {
            path: format!("{folder}/1970-01-{part:03}-0123456789abcdef.parquet"),
            sha256: "0".repeat(64),
            rows,
            first,
            last,
            bytes: 1_000,
            footer_bytes: 100,
        }
    }

    fn gap(from: i64, to: i64) -> Gap {
        Gap {
            from,
            to,
            kind: GapKind::Halt,
            note: None,
        }
    }

    fn manifest() -> Manifest {
        Manifest {
            format: FORMAT.into(),
            version: VERSION,
            generator: "test".into(),
            symbol: "ETH-USDC".into(),
            base: None,
            quote: None,
            price_decimals: 2,
            qty_decimals: 6,
            first: 5,
            last: 90_000_000,
            trades: Trades {
                rows: 5,
                has_ids: false,
                files: vec![
                    file("trades", 0, 3, 5, 9),
                    file("trades", 1, 2, 9, 90_000_000),
                ],
            },
            levels: vec![Level {
                name: "1m".into(),
                step: 60_000_000,
                rows: 2,
                files: vec![
                    file("bars/1m", 0, 1, 0, 0),
                    file("bars/1m", 1, 1, 60_000_000, 60_000_000),
                ],
            }],
            bins: Some(Bins {
                step: 60_000_000,
                bin_size: 10,
                rows: 4,
                files: vec![
                    file("bins/1m", 0, 2, 0, 0),
                    file("bins/1m", 1, 2, 0, 60_000_000),
                ],
            }),
            gaps: vec![gap(10, 20), gap(20, 30)],
            source: Source {
                name: "test".into(),
                synthetic: true,
                url: None,
                licence: None,
                attribution: None,
                changes: None,
                inputs: vec![Input {
                    name: "trades.csv".into(),
                    sha256: "0".repeat(64),
                    bytes: 1,
                }],
            },
        }
    }

    #[test]
    fn json_round_trips_and_ignores_unknown_fields() {
        let mut json = serde_json::to_value(manifest()).unwrap();
        assert_eq!(json["gaps"][0]["kind"], "halt");
        json["added_later"] = true.into();
        let parsed: Manifest = serde_json::from_value(json).unwrap();
        assert_eq!(parsed, manifest());
        assert_eq!(parsed.validate(), Ok(()));
    }

    #[test]
    fn rejects_other_formats_and_versions() {
        let other = Manifest {
            format: "pmtiles".into(),
            ..manifest()
        };
        assert!(matches!(other.validate(), Err(ManifestError::Format(_))));
        let newer = Manifest {
            version: 2,
            ..manifest()
        };
        assert_eq!(newer.validate(), Err(ManifestError::Version(2)));
    }

    /// Neighbouring files may share a boundary time, and a gap may start where another ends.
    #[test]
    fn accepts_shared_boundaries() {
        let manifest = manifest();
        let bins = &manifest.bins.as_ref().unwrap().files;
        assert_eq!(
            manifest.trades.files[0].last,
            manifest.trades.files[1].first
        );
        assert_eq!(bins[0].last, bins[1].first);
        assert_eq!(manifest.gaps[0].to, manifest.gaps[1].from);
        assert_eq!(manifest.validate(), Ok(()));
    }

    #[test]
    fn accepts_the_names_the_layout_describes() {
        for name in ["2023-03-000", "2023-000", "all-000", "all-1000"] {
            let path = format!("trades/{name}-0123456789abcdef.parquet");
            assert!(is_data_path(&path, "trades"), "{path:?} was refused");
        }
    }

    #[test]
    fn rejects_other_paths() {
        for path in [
            "",
            "../a",
            "/etc/passwd",
            "C:/a",
            "https://x.test/a",
            "trades",
            "trades/a.parquet",
            "trades/../2023-03-000-0123456789abcdef.parquet",
            "trades//2023-03-000-0123456789abcdef.parquet",
            "trades\\2023-03-000-0123456789abcdef.parquet",
            "/trades/2023-03-000-0123456789abcdef.parquet",
            "bars/1m/2023-03-000-0123456789abcdef.parquet",
            "trades/2023-3-000-0123456789abcdef.parquet",
            "trades/2023-03-00-0123456789abcdef.parquet",
            "trades/2023-03--0123456789abcdef.parquet",
            "trades/every-000-0123456789abcdef.parquet",
            "trades/2023-03-000-0123456789ABCDEF.parquet",
            "trades/2023-03-000-0123456789abcde.parquet",
            "trades/2023-03-000-0123456789abcdef.parquet?a",
            "trades/2023-03-000-0123456789abcdef.csv",
        ] {
            let mut bad = manifest();
            bad.trades.files[0].path = path.into();
            assert!(bad.validate().is_err(), "{path:?} was accepted");
        }
    }

    #[test]
    fn rejects_inconsistent_contents() {
        type Breaker = fn(&mut Manifest);
        let breakers: [(&str, Breaker); 23] = [
            ("row total", |m| m.trades.rows = 6),
            ("file order", |m| m.trades.files.swap(0, 1)),
            ("duplicate path", |m| {
                m.trades.files[1].path = m.trades.files[0].path.clone();
            }),
            ("first", |m| m.first = 4),
            ("last", |m| m.last = 1),
            ("level step", |m| m.levels[0].step = 1),
            ("missing 1m", |m| m.levels.clear()),
            ("footer size", |m| m.trades.files[0].footer_bytes = 1_000),
            ("gap range", |m| m.gaps[0].to = 1),
            ("empty gap", |m| m.gaps[0].to = m.gaps[0].from),
            ("short sha256", |m| m.trades.files[0].sha256 = "abc".into()),
            ("uppercase sha256", |m| {
                m.trades.files[0].sha256 = "A".repeat(64);
            }),
            ("more rows than JavaScript can count", |m| {
                m.trades.files[0].rows = 1 << 53;
                m.trades.rows = (1 << 53) + 2;
            }),
            ("more bytes than JavaScript can count", |m| {
                m.trades.files[0].bytes = 1 << 53;
            }),
            ("level name with a zero", |m| {
                m.levels[0].name = "01m".into();
                for file in &mut m.levels[0].files {
                    file.path = file.path.replace("1m", "01m");
                }
            }),
            ("bar in two files", |m| m.levels[0].files[1].first = 0),
            ("bin file order", |m| {
                m.bins.as_mut().unwrap().files[0].last = 1;
            }),
            ("bin size of zero", |m| {
                m.bins.as_mut().unwrap().bin_size = 0;
            }),
            ("large bin size", |m| {
                m.bins.as_mut().unwrap().bin_size = 1 << 53;
            }),
            ("overlapping gaps", |m| m.gaps[1].from = 19),
            ("gap order", |m| m.gaps.swap(0, 1)),
            ("input sha256", |m| {
                m.source.inputs[0].sha256 = "NOT-A-HASH".into();
            }),
            ("large input", |m| m.source.inputs[0].bytes = 1 << 53),
        ];
        let accepted = breakers.iter().filter(|(_, break_it)| {
            let mut bad = manifest();
            break_it(&mut bad);
            bad.validate().is_ok()
        });
        let accepted: Vec<&str> = accepted.map(|(name, _)| *name).collect();
        assert!(accepted.is_empty(), "accepted {accepted:?}");
    }
}
