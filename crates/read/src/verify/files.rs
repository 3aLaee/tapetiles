//! Names, checksums and Parquet structure of each file.

use std::io::{self, Read};

use sha2::{Digest, Sha256};
use tapetiles_core::Timeframe;
use tapetiles_core::layout::{LEVELS, MANIFEST_FILE};
use tapetiles_core::manifest::DataFile;

use super::{Problem, Report};
use crate::dataset::Dataset;
use crate::error::Error;
use crate::file::{ParquetFile, open_sized};
use crate::schema::Table;
use crate::time::date;

pub(super) fn check(dataset: &Dataset, report: &mut Report) {
    let manifest = dataset.manifest();
    check_levels(dataset, report);
    let trades = &manifest.trades.files;
    check_files(
        dataset,
        "trades",
        Partition::Month,
        &dataset.trade_table,
        trades,
        report,
    );
    for (level, &timeframe) in manifest.levels.iter().zip(&dataset.timeframes) {
        let folder = format!("bars/{}", level.name);
        let partition = Partition::of_bars(timeframe);
        check_files(
            dataset,
            &folder,
            partition,
            &dataset.bar_table,
            &level.files,
            report,
        );
    }
    if let Some(bins) = &manifest.bins {
        check_files(
            dataset,
            "bins/1m",
            Partition::Month,
            &dataset.bin_table,
            &bins.files,
            report,
        );
    }
}

/// `1m` and every coarser standard level must be there, and nothing but standard levels.
fn check_levels(dataset: &Dataset, report: &mut Report) {
    let mut add = |what: String| {
        report.add(Problem {
            file: MANIFEST_FILE.into(),
            time: None,
            what,
            values: None,
        });
    };
    for level in LEVELS {
        if level >= Timeframe::MINUTE && !dataset.timeframes.contains(&level) {
            add(format!("level {level} is missing"));
        }
    }
    for (level, timeframe) in dataset.manifest().levels.iter().zip(&dataset.timeframes) {
        if !LEVELS.contains(timeframe) || level.name != timeframe.to_string() {
            add(format!("level {} is not a standard level", level.name));
        }
    }
}

/// How the layout splits a kind of data into files.
///
/// The packer has its own version of this and of the calendar in `time.rs`. They are kept apart on
/// purpose: with shared code, `verify` would repeat a mistake of the packer instead of finding it.
#[derive(Debug, Clone, Copy)]
enum Partition {
    Month,
    Year,
    All,
}

impl Partition {
    fn of_bars(timeframe: Timeframe) -> Self {
        if timeframe <= Timeframe::MINUTE {
            Self::Month
        } else if timeframe <= Timeframe::seconds(30 * 60) {
            Self::Year
        } else {
            Self::All
        }
    }

    fn name(self, ts: i64) -> String {
        let (year, month, _) = date(ts);
        match self {
            Self::Month => format!("{year:04}-{month:02}"),
            Self::Year => format!("{year:04}"),
            Self::All => "all".into(),
        }
    }
}

fn check_files(
    dataset: &Dataset,
    folder: &str,
    partition: Partition,
    table: &Table,
    files: &[DataFile],
    report: &mut Report,
) {
    let full_part = (table.rows_per_group * table.groups_per_file) as u64;
    let mut previous: Option<(String, &DataFile)> = None;
    let mut part = 0;
    for entry in files {
        if report.gave_up {
            return;
        }
        report.files += 1;
        let mut differs = |what: &str, expected: String, actual: String| {
            report.add(Problem {
                file: entry.path.clone(),
                time: None,
                what: what.into(),
                values: Some((expected, actual)),
            });
        };

        let name = partition.name(entry.first);
        let last_name = partition.name(entry.last);
        if last_name != name {
            differs(
                "the last row belongs to another file",
                name.clone(),
                last_name,
            );
        }
        part = match &previous {
            Some((before, file)) if *before == name => {
                if file.rows != full_part {
                    differs(
                        "the part before this one is not full",
                        format!("{full_part} rows"),
                        format!("{} rows", file.rows),
                    );
                }
                part + 1
            }
            _ => 0,
        };
        previous = Some((name.clone(), entry));

        match sha256(dataset, entry) {
            Err(error) => report.add(error.into()),
            Ok(digest) if digest != entry.sha256 => {
                differs("the SHA-256 is wrong", entry.sha256.clone(), digest);
            }
            Ok(digest) => {
                let expected = format!("{folder}/{name}-{part:03}-{}.parquet", &digest[..16]);
                if entry.path != expected {
                    differs("the file name is wrong", expected, entry.path.clone());
                }
                let structure = ParquetFile::open(&dataset.path_of(entry), entry, table)
                    .and_then(|file| file.check_pages());
                if let Err(error) = structure {
                    report.add(error.into());
                }
            }
        }
    }
}

/// Hashes a file without holding it in memory.
fn sha256(dataset: &Dataset, entry: &DataFile) -> Result<String, Error> {
    let mut file = open_sized(&dataset.path_of(entry), entry)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => hasher.update(&buffer[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(source) => {
                return Err(Error::Io {
                    file: entry.path.clone(),
                    source,
                });
            }
        }
    }
    Ok(format!("{:x}", hasher.finalize()))
}
