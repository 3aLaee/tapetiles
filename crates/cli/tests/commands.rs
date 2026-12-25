//! Runs the built program as a user would.

#![allow(clippy::unwrap_used, reason = "a failed helper should fail the test")]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures/synthetic")
}

fn program(command: &str, folder: &Path) -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_tapetiles"));
    program.arg(command).arg(folder);
    program
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn run(command: &str, folder: &Path) -> Output {
    program(command, folder).output().unwrap()
}

/// Copies the manifest alone, so every data file is missing.
fn only_manifest(change: impl FnOnce(String) -> String) -> TempDir {
    let folder = TempDir::new().unwrap();
    let manifest = fs::read_to_string(fixture().join("manifest.json")).unwrap();
    fs::write(folder.path().join("manifest.json"), change(manifest)).unwrap();
    folder
}

#[test]
fn verify_passes_the_fixture() {
    let output = run("verify", &fixture());
    assert!(output.status.success(), "{}", text(&output.stdout));
    assert_eq!(
        text(&output.stdout),
        "OK: 21 files are intact, and 31,788 bars and 29,747 bins match 96,751 trades\n"
    );
}

#[test]
fn verify_fails_a_damaged_dataset() {
    let folder = only_manifest(|manifest| manifest);
    let output = run("verify", folder.path());
    assert_eq!(output.status.code(), Some(1));
    let found = text(&output.stdout);
    assert!(found.contains("trades/2023-12-000-c30d6b327f71094e.parquet: cannot be read: "));
    assert!(
        found.contains("were not compared") || found.contains("more problems"),
        "{found}"
    );
    assert!(found.ends_with("FAILED: 20 problems\n"), "{found}");
}

#[test]
fn errors_are_one_line_with_the_cause() {
    let folder = TempDir::new().unwrap();
    for command in ["verify", "inspect", "serve"] {
        let output = run(command, folder.path());
        assert_eq!(output.status.code(), Some(1), "{command}");
        let error = text(&output.stderr);
        assert_eq!(error.lines().count(), 1, "{error}");
        assert!(error.starts_with("Error: "), "{error}");
        assert!(error.contains("manifest.json"), "{error}");
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn inspect_describes_the_fixture() {
    let output = run("inspect", &fixture());
    assert!(output.status.success(), "{}", text(&output.stderr));
    let found = text(&output.stdout);
    for part in [
        "SYNTH-USD\n",
        "2023-12-30T00:00:00Z to 2024-02-02T23:55:52.929642Z",
        "price 2, quantity 6",
        "source    Synthetic trades",
        "synthetic data, not a real market",
        "licence   CC0-1.0",
        "            rows             bytes   share\n  trades           96,751           635,633   35.3%\n",
        "Zoom levels use 46.3% of 1,803,185 bytes",
        "1 known gap\n",
        "2024-01-10T06:00:00Z to 2024-01-10T09:00:00Z  halt: Synthetic halt",
        "0.50 wide",
    ] {
        assert!(found.contains(part), "{part:?} is missing from\n{found}");
    }
}

#[test]
fn inspect_adds_up_the_sizes() {
    let output = program("inspect", &fixture())
        .arg("--json")
        .output()
        .unwrap();
    let found: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let on_disk = |folder: &str| -> u64 { size(&fixture().join(folder)) };
    assert_eq!(found["trades"]["bytes"], on_disk("trades"));
    assert_eq!(found["zoom_bytes"], on_disk("bars"));
    assert_eq!(found["bins"]["bytes"], on_disk("bins"));
    assert_eq!(found["levels"][6]["bytes"], on_disk("bars/1d"));
    let total = on_disk("trades") + on_disk("bars") + on_disk("bins");
    assert_eq!(found["total_bytes"], total);
    assert_eq!(found["first"], 1_703_894_400_000_000_i64);
    assert_eq!(found["gaps"][0]["kind"], "halt");
}

fn size(path: &Path) -> u64 {
    if path.is_file() {
        return fs::metadata(path).unwrap().len();
    }
    fs::read_dir(path)
        .unwrap()
        .map(|entry| size(&entry.unwrap().path()))
        .sum()
}

#[test]
fn text_from_a_manifest_cannot_control_the_terminal() {
    let folder = only_manifest(|text| text.replace("Synthetic halt", "\\u001b[2J\\nfake line"));
    let found = text(&run("inspect", folder.path()).stdout);
    assert!(!found.contains('\u{1b}'));
    assert!(found.contains("halt:  [2J fake line\n"), "{found}");
}

#[test]
fn serve_prints_an_address_that_works() {
    let mut server = program("serve", &fixture())
        .args(["--port", "0"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut output = BufReader::new(server.stdout.take().unwrap());
    output.read_line(&mut line).unwrap();
    let address = line
        .trim()
        .strip_prefix("Serving http://")
        .and_then(|rest| rest.strip_suffix("/manifest.json"));
    let answer = address.and_then(|address| {
        let mut stream = TcpStream::connect(address).ok()?;
        let request = "GET /manifest.json HTTP/1.1\r\nHost: local\r\nConnection: close\r\n\r\n";
        stream.write_all(request.as_bytes()).ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).ok()?;
        Some(answer)
    });
    // Stop the server before checking anything, so a failure does not leave it running.
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(line.starts_with("Serving http://127.0.0.1:"), "{line}");
    assert!(answer.unwrap().starts_with("HTTP/1.1 200 OK\r\n"));
}
