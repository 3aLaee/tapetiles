use std::io::{self, Write};
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

mod inspect;
mod pack;
mod serve;
mod text;
mod verify;

/// Map tiles for market data
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Pack(Box<pack::PackArgs>),
    Verify(verify::VerifyArgs),
    Inspect(inspect::InspectArgs),
    Serve(serve::ServeArgs),
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("Error: {}", text::one_line(&format!("{error:#}")));
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Pack(args) => pack::run(*args)?,
        Command::Verify(args) => return verify::run(&args),
        Command::Inspect(args) => inspect::run(&args)?,
        Command::Serve(args) => serve::run(&args)?,
    }
    Ok(ExitCode::SUCCESS)
}

/// Prints to standard output. A reader that stops early, such as `head`, is not an error.
fn print(text: &str) -> io::Result<()> {
    match io::stdout().write_all(text.as_bytes()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}
