//! The Parquet columns and limits that the layout fixes for each kind of file.

use std::fmt;

use parquet::basic::{LogicalType, Repetition, TimeUnit, Type as Physical};
use parquet::schema::types::ColumnDescriptor;
use tapetiles_core::layout::{
    BAR_GROUPS_PER_FILE, BAR_ROWS_PER_GROUP, BIN_GROUPS_PER_FILE, BIN_ROWS_PER_GROUP,
    TRADE_GROUPS_PER_FILE, TRADE_ROWS_PER_GROUP,
};
use tapetiles_core::manifest::Manifest;

use crate::thrift::PageKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Time,
    /// `DECIMAL(18)` with this scale.
    Decimal(u8),
    Count,
    Side,
    /// `DECIMAL(38)` with this scale.
    Notional(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Column {
    pub name: &'static str,
    pub kind: Kind,
}

/// A page the layout allows in a column chunk, with the encodings it may use.
pub(crate) struct ExpectedPage {
    pub kind: PageKind,
    pub encoding: &'static str,
    /// Codes from `parquet.thrift`. Dictionary encodings have an old and a new code.
    pub codes: &'static [i64],
}

const fn page(kind: PageKind, encoding: &'static str, codes: &'static [i64]) -> ExpectedPage {
    ExpectedPage {
        kind,
        encoding,
        codes,
    }
}

impl Column {
    pub(crate) const fn pages(self) -> &'static [ExpectedPage] {
        match self.kind {
            Kind::Time | Kind::Decimal(_) | Kind::Count => {
                const { &[page(PageKind::Data, "DELTA_BINARY_PACKED", &[5])] }
            }
            Kind::Notional(_) => const { &[page(PageKind::Data, "BYTE_STREAM_SPLIT", &[9])] },
            Kind::Side => {
                const {
                    &[
                        page(PageKind::Dictionary, "PLAIN", &[0, 2]),
                        page(PageKind::Data, "RLE_DICTIONARY", &[8, 2]),
                    ]
                }
            }
        }
    }

    pub(crate) const fn physical(self) -> Physical {
        match self.kind {
            Kind::Time | Kind::Decimal(_) | Kind::Count => Physical::INT64,
            Kind::Side => Physical::INT32,
            Kind::Notional(_) => Physical::FIXED_LEN_BYTE_ARRAY,
        }
    }

    fn logical(self) -> Option<LogicalType> {
        match self.kind {
            Kind::Time => Some(LogicalType::timestamp(true, TimeUnit::MICROS)),
            Kind::Decimal(scale) => Some(LogicalType::decimal(scale.into(), 18)),
            Kind::Notional(scale) => Some(LogicalType::decimal(scale.into(), 38)),
            Kind::Count | Kind::Side => None,
        }
    }

    /// Whether a stored column has exactly this name, type and annotation.
    pub(crate) fn matches(self, found: &ColumnDescriptor) -> bool {
        // A signed integer annotation of the full width says nothing new, so it is equal to none.
        let is_plain = |logical: &LogicalType| match self.kind {
            Kind::Count => *logical == LogicalType::integer(64, true),
            Kind::Side => *logical == LogicalType::integer(32, true),
            _ => false,
        };
        let logical = found
            .logical_type_ref()
            .filter(|logical| !is_plain(logical));
        let wide = matches!(self.kind, Kind::Notional(_));
        found.name() == self.name
            && found.physical_type() == self.physical()
            && (!wide || found.type_length() == 16)
            && logical == self.logical().as_ref()
            && found.self_type().get_basic_info().repetition() == Repetition::REQUIRED
    }
}

impl fmt::Display for Column {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} REQUIRED {}", self.name, self.physical())?;
        write_annotation(f, self.logical().as_ref())
    }
}

/// Describes a stored column the way [`Column`] prints.
pub(crate) struct Found<'a>(pub &'a ColumnDescriptor);

impl fmt::Display for Found<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let repetition = self.0.self_type().get_basic_info().repetition();
        write!(
            f,
            "{:?} {repetition} {}",
            self.0.name(),
            self.0.physical_type()
        )?;
        write_annotation(f, self.0.logical_type_ref())
    }
}

fn write_annotation(f: &mut fmt::Formatter<'_>, logical: Option<&LogicalType>) -> fmt::Result {
    match logical {
        None => Ok(()),
        Some(LogicalType::Decimal(decimal)) => {
            write!(f, " DECIMAL({}, {})", decimal.precision, decimal.scale)
        }
        Some(LogicalType::Timestamp(time)) => {
            let zone = if time.is_adjusted_to_u_t_c {
                "UTC"
            } else {
                "local"
            };
            write!(f, " TIMESTAMP({:?}, {zone})", time.unit)
        }
        Some(other) => write!(f, " {other:?}"),
    }
}

/// What every file of one kind must look like.
#[derive(Debug, Clone)]
pub(crate) struct Table {
    pub columns: Vec<Column>,
    pub rows_per_group: usize,
    pub groups_per_file: usize,
}

const fn column(name: &'static str, kind: Kind) -> Column {
    Column { name, kind }
}

impl Table {
    pub(crate) fn trades(manifest: &Manifest) -> Self {
        let mut columns = vec![
            column("ts", Kind::Time),
            column("price", Kind::Decimal(manifest.price_decimals)),
            column("qty", Kind::Decimal(manifest.qty_decimals)),
            column("side", Kind::Side),
        ];
        if manifest.trades.has_ids {
            columns.push(column("id", Kind::Count));
        }
        Self {
            columns,
            rows_per_group: TRADE_ROWS_PER_GROUP,
            groups_per_file: TRADE_GROUPS_PER_FILE,
        }
    }

    pub(crate) fn bars(manifest: &Manifest) -> Self {
        let price = Kind::Decimal(manifest.price_decimals);
        let volume = Kind::Decimal(manifest.qty_decimals);
        let notional = Kind::Notional(manifest.price_decimals + manifest.qty_decimals);
        Self {
            columns: vec![
                column("ts", Kind::Time),
                column("open", price),
                column("high", price),
                column("low", price),
                column("close", price),
                column("volume_buy", volume),
                column("volume_sell", volume),
                column("volume_unknown", volume),
                column("count", Kind::Count),
                column("notional", notional),
            ],
            rows_per_group: BAR_ROWS_PER_GROUP,
            groups_per_file: BAR_GROUPS_PER_FILE,
        }
    }

    pub(crate) fn bins(manifest: &Manifest) -> Self {
        let volume = Kind::Decimal(manifest.qty_decimals);
        Self {
            columns: vec![
                column("ts", Kind::Time),
                column("price", Kind::Decimal(manifest.price_decimals)),
                column("volume_buy", volume),
                column("volume_sell", volume),
                column("volume_unknown", volume),
                column("count", Kind::Count),
            ],
            rows_per_group: BIN_ROWS_PER_GROUP,
            groups_per_file: BIN_GROUPS_PER_FILE,
        }
    }
}
