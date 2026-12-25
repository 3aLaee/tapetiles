use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::Args;
use tapetiles_read::{Dataset, Report};

use crate::text::{grouped, one_line};

/// Check every file of a dataset, and every bar and bin against its trades
#[derive(Debug, Args)]
pub struct VerifyArgs {
    /// Dataset folder
    #[arg(value_name = "FOLDER")]
    folder: PathBuf,
}

pub fn run(args: &VerifyArgs) -> Result<ExitCode> {
    let report = tapetiles_read::verify(&Dataset::open(&args.folder)?);
    crate::print(&describe(&report))?;
    Ok(if report.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn describe(report: &Report) -> String {
    if report.passed() {
        return format!(
            "OK: {} files are intact, and {} bars and {} bins match {} trades\n",
            grouped(report.files),
            grouped(report.bars),
            grouped(report.bins),
            grouped(report.trades)
        );
    }
    let mut text = String::new();
    for problem in &report.problems {
        text += &one_line(&problem.to_string());
        text.push('\n');
    }
    if report.gave_up {
        text += "There are more problems than the ones listed here\n";
    } else if !report.compared {
        text += "Bars and bins were not compared with the trades, because files are damaged\n";
    }
    let count = report.problems.len();
    let noun = if count == 1 { "problem" } else { "problems" };
    text + &format!("FAILED: {count} {noun}\n")
}
