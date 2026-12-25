use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Args;
use serde_json::{Value, json};
use tapetiles_core::decimal;
use tapetiles_core::manifest::{DataFile, GapKind, Manifest};
use tapetiles_read::{Dataset, format_utc};

use crate::text::{grouped, one_line, percent};

/// Show what a dataset holds, going by its manifest
#[derive(Debug, Args)]
pub struct InspectArgs {
    /// Dataset folder
    #[arg(value_name = "FOLDER")]
    folder: PathBuf,
    /// Print JSON, with times in microseconds since 1970 UTC
    #[arg(long)]
    json: bool,
}

pub fn run(args: &InspectArgs) -> Result<()> {
    let dataset = Dataset::open(&args.folder)?;
    let manifest = dataset.manifest();
    let sizes = Sizes::of(manifest).context("the sizes in the manifest are impossibly large")?;
    let text = if args.json {
        format!("{:#}\n", as_json(manifest, &sizes))
    } else {
        describe(manifest, &sizes)
    };
    crate::print(&text)?;
    Ok(())
}

/// Bytes used by each part of a dataset.
struct Sizes {
    trades: u64,
    levels: Vec<u64>,
    all_levels: u64,
    bins: u64,
    total: u64,
}

impl Sizes {
    /// Returns `None` if the sizes do not fit in 64 bits.
    fn of(manifest: &Manifest) -> Option<Self> {
        let trades = sum(bytes(&manifest.trades.files))?;
        let levels = manifest
            .levels
            .iter()
            .map(|level| sum(bytes(&level.files)))
            .collect::<Option<Vec<_>>>()?;
        let all_levels = sum(levels.iter().copied())?;
        let bins = sum(manifest.bins.iter().flat_map(|bins| bytes(&bins.files)))?;
        Some(Self {
            trades,
            levels,
            all_levels,
            bins,
            total: sum([trades, all_levels, bins])?,
        })
    }
}

fn bytes(files: &[DataFile]) -> impl Iterator<Item = u64> {
    files.iter().map(|file| file.bytes)
}

fn sum(numbers: impl IntoIterator<Item = u64>) -> Option<u64> {
    numbers.into_iter().try_fold(0, u64::checked_add)
}

fn describe(manifest: &Manifest, sizes: &Sizes) -> String {
    let mut lines = vec![
        manifest.symbol.clone(),
        format!(
            "  time      {} to {}",
            format_utc(manifest.first),
            format_utc(manifest.last)
        ),
        format!(
            "  decimals  price {}, quantity {}",
            manifest.price_decimals, manifest.qty_decimals
        ),
        format!("  source    {}", manifest.source.name),
        format!(
            "  licence   {}",
            manifest.source.licence.as_deref().unwrap_or("not stated")
        ),
    ];
    if manifest.source.synthetic {
        lines.push("  synthetic data, not a real market".into());
    }
    if let Some(attribution) = &manifest.source.attribution {
        lines.push(format!("  credit    {attribution}"));
    }

    lines.push(String::new());
    lines.push(table_row(["", "rows", "bytes", "share"]));
    let mut part = |name: &str, rows: u64, bytes: u64| {
        let share = percent(bytes, sizes.total);
        lines.push(table_row([name, &grouped(rows), &grouped(bytes), &share]));
    };
    part("trades", manifest.trades.rows, sizes.trades);
    for (level, &bytes) in manifest.levels.iter().zip(&sizes.levels) {
        part(&level.name, level.rows, bytes);
    }
    if let Some(bins) = &manifest.bins {
        part("bins", bins.rows, sizes.bins);
    }

    lines.push(String::new());
    lines.push(format!(
        "  Zoom levels use {} of {} bytes",
        percent(sizes.all_levels, sizes.total),
        grouped(sizes.total)
    ));
    if let Some(bins) = &manifest.bins {
        let size = decimal::format(bins.bin_size.into(), manifest.price_decimals.into());
        lines.push(format!("  Bins are 1m long and {size} wide"));
    }
    lines.push(match manifest.gaps.len() {
        0 => "  No known gaps".into(),
        1 => "  1 known gap".into(),
        count => format!("  {count} known gaps"),
    });
    for gap in &manifest.gaps {
        let kind = match gap.kind {
            GapKind::Halt => "halt",
            GapKind::Missing => "missing",
        };
        let note = gap.note.iter().map(|note| format!(": {note}"));
        lines.push(format!(
            "    {} to {}  {kind}{}",
            format_utc(gap.from),
            format_utc(gap.to),
            note.collect::<String>()
        ));
    }
    lines
        .iter()
        .map(|line| one_line(line).trim_end().to_owned() + "\n")
        .collect()
}

fn table_row([name, rows, bytes, share]: [&str; 4]) -> String {
    format!("  {name:<8}{rows:>15}{bytes:>18}{share:>8}")
}

fn as_json(manifest: &Manifest, sizes: &Sizes) -> Value {
    let levels: Vec<Value> = manifest
        .levels
        .iter()
        .zip(&sizes.levels)
        .map(|(level, bytes)| {
            json!({
                "name": level.name,
                "step": level.step,
                "rows": level.rows,
                "files": level.files.len(),
                "bytes": bytes,
            })
        })
        .collect();
    let bins = manifest.bins.as_ref().map(|bins| {
        json!({
            "step": bins.step,
            "bin_size": bins.bin_size,
            "rows": bins.rows,
            "files": bins.files.len(),
            "bytes": sizes.bins,
        })
    });
    json!({
        "symbol": manifest.symbol,
        "base": manifest.base,
        "quote": manifest.quote,
        "price_decimals": manifest.price_decimals,
        "qty_decimals": manifest.qty_decimals,
        "first": manifest.first,
        "last": manifest.last,
        "trades": {
            "rows": manifest.trades.rows,
            "has_ids": manifest.trades.has_ids,
            "files": manifest.trades.files.len(),
            "bytes": sizes.trades,
        },
        "levels": levels,
        "bins": bins,
        "zoom_bytes": sizes.all_levels,
        "total_bytes": sizes.total,
        "gaps": manifest.gaps,
        "source": manifest.source,
    })
}
