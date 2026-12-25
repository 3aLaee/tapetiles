use std::path::PathBuf;

use super::columns::ColumnMap;
use super::rows::{Rows, for_each_csv};
use super::{TradeSource, Visitor};
use crate::error::{Error, Result};

/// CSV files with a header row, plain or zipped.
///
/// Files are read in the order given, and files inside a `.zip` in archive order.
#[derive(Debug, Clone)]
pub struct CsvSource {
    files: Vec<PathBuf>,
    columns: ColumnMap,
}

impl CsvSource {
    #[must_use]
    pub const fn new(files: Vec<PathBuf>, columns: ColumnMap) -> Self {
        Self { files, columns }
    }

    fn read_rows(&self, rows: &mut Rows<'_>, visit: &mut Visitor<'_>) -> Result<()> {
        rows.first()?;
        let header: Vec<&str> = rows.cells().collect();
        let located = self
            .columns
            .locate(&header)
            .map_err(|reason| Error::input(rows.position().file, reason))?;
        while rows.advance()? {
            let position = rows.position();
            let cells = located.map(|&index| rows.cell(index));
            let trade = self
                .columns
                .trade(&cells, self.columns.time_unit)
                .map_err(|reason| position.error(reason))?;
            visit(position, trade)?;
        }
        Ok(())
    }
}

impl TradeSource for CsvSource {
    fn name(&self) -> &str {
        "CSV trades"
    }

    fn files(&self) -> &[PathBuf] {
        &self.files
    }

    fn has_ids(&self) -> bool {
        self.columns.id.is_some()
    }

    fn read(&self, visit: &mut Visitor<'_>) -> Result<()> {
        self.files
            .iter()
            .try_for_each(|file| for_each_csv(file, |rows| self.read_rows(rows, visit)))
    }
}
