//! Streams rows of a time range out of a list of files, one row group at a time.

use std::ops::Range;
use std::path::Path;
use std::slice;
use std::vec;

use tapetiles_core::layout::{INT64_DECIMAL_LIMIT, MAX_TIME, NOTIONAL_LIMIT};
use tapetiles_core::manifest::DataFile;
use tapetiles_core::{Bar, Bin, Side, Timeframe, Trade};

use crate::dataset::local_path;
use crate::error::Error;
use crate::file::{Columns, Group, ParquetFile};
use crate::schema::Table;

/// A row type, with the layout rules a stored row must keep.
pub(crate) trait Record: Copy {
    /// What the rules depend on besides the row itself.
    type Rules: Copy;

    /// Builds rows from decoded columns, or reports the first impossible value.
    fn from_columns(columns: Columns) -> Result<Vec<Self>, (usize, String)>;
    fn ts(&self) -> i64;
    fn check(&self, rules: Self::Rules) -> Result<(), String>;
    fn check_order(&self, previous: &Self) -> Result<(), String>;
}

/// The schema fixes the number of columns before anything is decoded.
fn int64_columns<const N: usize>(columns: Vec<Vec<i64>>) -> Result<[Vec<i64>; N], (usize, String)> {
    columns
        .try_into()
        .map_err(|_| (0, "has an unexpected number of columns".into()))
}

impl Record for Trade {
    type Rules = ();

    fn from_columns(columns: Columns) -> Result<Vec<Self>, (usize, String)> {
        let mut int64 = columns.int64;
        let ids = if int64.len() == 4 { int64.pop() } else { None };
        let [ts, price, qty] = int64_columns(int64)?;
        columns
            .side
            .iter()
            .enumerate()
            .map(|(row, &code)| {
                let side = Side::from_code(code)
                    .ok_or_else(|| (row, format!("side {code} is not 0, 1 or 2")))?;
                Ok(Self {
                    ts: ts[row],
                    price: price[row],
                    qty: qty[row],
                    side,
                    id: ids.as_ref().map(|ids| ids[row]),
                })
            })
            .collect()
    }

    fn ts(&self) -> i64 {
        self.ts
    }

    fn check(&self, (): ()) -> Result<(), String> {
        self.validate().map_err(|error| error.to_string())
    }

    fn check_order(&self, previous: &Self) -> Result<(), String> {
        if self.ts < previous.ts {
            return Err(format!(
                "ts {} is before the previous {}",
                self.ts, previous.ts
            ));
        }
        match (previous.id, self.id) {
            (Some(before), Some(id)) if id <= before => {
                Err(format!("id {id} does not follow the previous id {before}"))
            }
            _ => Ok(()),
        }
    }
}

fn check_start(ts: i64, step: Timeframe) -> Result<(), String> {
    if !(0..=MAX_TIME).contains(&ts) {
        Err(format!("ts {ts} is outside 0..=2^53-1"))
    } else if step.floor(ts) != ts {
        Err(format!("ts {ts} is not the start of a {step} step"))
    } else {
        Ok(())
    }
}

fn check_totals(volumes: [i64; 3], count: i64) -> Result<(), String> {
    if !volumes
        .iter()
        .all(|volume| (0..INT64_DECIMAL_LIMIT).contains(volume))
    {
        Err(format!("volumes {volumes:?} are not all from 0 to 10^18"))
    } else if !(1..INT64_DECIMAL_LIMIT).contains(&count) {
        Err(format!("count {count} is not from 1 to 10^18"))
    } else {
        Ok(())
    }
}

impl Record for Bar {
    type Rules = Timeframe;

    fn from_columns(columns: Columns) -> Result<Vec<Self>, (usize, String)> {
        let [
            ts,
            open,
            high,
            low,
            close,
            volume_buy,
            volume_sell,
            volume_unknown,
            count,
        ] = int64_columns(columns.int64)?;
        Ok(columns
            .notional
            .iter()
            .enumerate()
            .map(|(row, &notional)| Self {
                ts: ts[row],
                open: open[row],
                high: high[row],
                low: low[row],
                close: close[row],
                volume_buy: volume_buy[row],
                volume_sell: volume_sell[row],
                volume_unknown: volume_unknown[row],
                count: count[row],
                notional,
            })
            .collect())
    }

    fn ts(&self) -> i64 {
        self.ts
    }

    fn check(&self, timeframe: Timeframe) -> Result<(), String> {
        check_start(self.ts, timeframe)?;
        check_totals(
            [self.volume_buy, self.volume_sell, self.volume_unknown],
            self.count,
        )?;
        let (open, high, low, close) = (self.open, self.high, self.low, self.close);
        if low < 1 || high >= INT64_DECIMAL_LIMIT {
            return Err(format!("prices {low} to {high} are not from 1 to 10^18"));
        }
        if !(low..=high).contains(&open) || !(low..=high).contains(&close) {
            return Err(format!(
                "open {open} or close {close} is outside low {low} to high {high}"
            ));
        }
        if !(0..NOTIONAL_LIMIT).contains(&self.notional) {
            return Err(format!("notional {} is not from 0 to 10^38", self.notional));
        }
        Ok(())
    }

    fn check_order(&self, previous: &Self) -> Result<(), String> {
        if self.ts > previous.ts {
            Ok(())
        } else {
            Err(format!(
                "ts {} does not follow the previous {}",
                self.ts, previous.ts
            ))
        }
    }
}

impl Record for Bin {
    /// The bin size.
    type Rules = i64;

    fn from_columns(columns: Columns) -> Result<Vec<Self>, (usize, String)> {
        let [ts, price, volume_buy, volume_sell, volume_unknown, count] =
            int64_columns(columns.int64)?;
        Ok((0..ts.len())
            .map(|row| Self {
                ts: ts[row],
                price: price[row],
                volume_buy: volume_buy[row],
                volume_sell: volume_sell[row],
                volume_unknown: volume_unknown[row],
                count: count[row],
            })
            .collect())
    }

    fn ts(&self) -> i64 {
        self.ts
    }

    fn check(&self, bin_size: i64) -> Result<(), String> {
        check_start(self.ts, Timeframe::MINUTE)?;
        check_totals(
            [self.volume_buy, self.volume_sell, self.volume_unknown],
            self.count,
        )?;
        // The lowest bin starts at zero although no price can be zero.
        if !(0..INT64_DECIMAL_LIMIT).contains(&self.price) || self.price % bin_size != 0 {
            return Err(format!(
                "price {} is not the lower edge of a bin of size {bin_size}",
                self.price
            ));
        }
        Ok(())
    }

    fn check_order(&self, previous: &Self) -> Result<(), String> {
        if (self.ts, self.price) > (previous.ts, previous.price) {
            Ok(())
        } else {
            Err(format!(
                "ts {} and price {} do not follow the previous ts {} and price {}",
                self.ts, self.price, previous.ts, previous.price
            ))
        }
    }
}

/// Rows of one table whose `ts` lies in a half-open range. Ends after the first error.
#[derive(Debug)]
pub(crate) struct Rows<'a, R: Record> {
    root: &'a Path,
    table: &'a Table,
    rules: R::Rules,
    range: Range<i64>,
    files: slice::Iter<'a, DataFile>,
    open: Option<OpenFile<'a>>,
    path: Option<&'a str>,
    rows: vec::IntoIter<R>,
    /// Last row of the row group read before, for checking order across groups and files.
    previous: Option<R>,
}

#[derive(Debug)]
struct OpenFile<'a> {
    file: ParquetFile<'a>,
    next_group: usize,
}

impl<'a, R: Record> Rows<'a, R> {
    pub(crate) fn new(
        root: &'a Path,
        table: &'a Table,
        rules: R::Rules,
        files: &'a [DataFile],
        range: Range<i64>,
    ) -> Self {
        Self {
            root,
            table,
            rules,
            range,
            files: files.iter(),
            open: None,
            path: None,
            rows: Vec::new().into_iter(),
            previous: None,
        }
    }

    /// The file that the latest row came from.
    pub(crate) fn path(&self) -> Option<&'a str> {
        self.path
    }

    /// Whether anything between two inclusive times can be in the range.
    fn wants(&self, first: i64, last: i64) -> bool {
        first < self.range.end && last >= self.range.start
    }

    /// Loads the next row group that overlaps the range. Returns false when there is none.
    fn load(&mut self) -> Result<bool, Error> {
        loop {
            while let Some((index, group)) = self.next_group() {
                if self.wants(group.first, group.last) {
                    self.rows = self.read(index, group)?.into_iter();
                    return Ok(true);
                }
            }
            let Some(entry) = self.files.next() else {
                return Ok(false);
            };
            if self.wants(entry.first, entry.last) {
                self.path = Some(&entry.path);
                let path = local_path(self.root, &entry.path);
                self.open = Some(OpenFile {
                    file: ParquetFile::open(&path, entry, self.table)?,
                    next_group: 0,
                });
            }
        }
    }

    /// Steps to the next row group of the open file, and closes the file after its last one.
    fn next_group(&mut self) -> Option<(usize, Group)> {
        let open = self.open.as_mut()?;
        let index = open.next_group;
        let group = open.file.groups().get(index).copied();
        open.next_group += 1;
        if group.is_none() {
            self.open = None;
        }
        group.map(|group| (index, group))
    }

    /// Decodes a row group, checks all of it and keeps the rows inside the range.
    fn read(&mut self, index: usize, group: Group) -> Result<Vec<R>, Error> {
        let Some(open) = &self.open else {
            return Ok(Vec::new());
        };
        let bad_row = |(row, reason): (usize, String)| Error::Row {
            file: self.path.unwrap_or_default().into(),
            row: group.offset + row as u64,
            reason,
        };
        let mut rows = R::from_columns(open.file.read_group(index)?).map_err(bad_row)?;
        let mut previous = self.previous;
        for (index, row) in rows.iter().enumerate() {
            row.check(self.rules)
                .and_then(|()| previous.map_or(Ok(()), |previous| row.check_order(&previous)))
                .map_err(|reason| bad_row((index, reason)))?;
            previous = Some(*row);
        }
        // Readers skip row groups by these statistics, so wrong ones would hide rows.
        for (row, listed) in [(0, group.first), (group.rows - 1, group.last)] {
            let ts = rows.get(row).map(R::ts);
            if ts != Some(listed) {
                let reason = format!("ts statistics say {listed} but the row has {ts:?}");
                return Err(bad_row((row, reason)));
            }
        }
        self.previous = previous;
        rows.truncate(rows.partition_point(|row| row.ts() < self.range.end));
        rows.drain(..rows.partition_point(|row| row.ts() < self.range.start));
        Ok(rows)
    }

    fn stop(&mut self) {
        self.open = None;
        self.files = [].iter();
        self.rows = Vec::new().into_iter();
    }
}

impl<R: Record> Iterator for Rows<'_, R> {
    type Item = Result<R, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(row) = self.rows.next() {
                return Some(Ok(row));
            }
            match self.load() {
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => {
                    self.stop();
                    return Some(Err(error));
                }
            }
        }
    }
}
