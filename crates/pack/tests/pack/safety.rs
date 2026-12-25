//! A run that does not finish must leave nothing that looks finished.

use std::cell::Cell;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use tapetiles_core::Side;
use tapetiles_core::manifest::{Gap, GapKind};
use tapetiles_pack::{
    ColumnMap, CsvSource, Error, PackOptions, Position, RawTrade, Result, TradeSource, Visitor,
    pack, read_gaps, unfinished_runs,
};

use crate::support::*;

const GOOD: &str = "time,price,qty\n1704067200,1,1\n1704067260,2,1\n";

fn csv(file: PathBuf) -> CsvSource {
    CsvSource::new(vec![file], ColumnMap::default())
}

fn gap(from: i64, to: i64) -> Gap {
    Gap {
        from,
        to,
        kind: GapKind::Missing,
        note: None,
    }
}

fn names_in(folder: &Path) -> Vec<String> {
    fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn a_failed_run_leaves_nothing_behind() {
    let inputs = Inputs::new();
    let bad = csv(inputs.file("bad.csv", format!("{GOOD}1704067320,oops,1\n")));
    let output = tempfile::tempdir().unwrap();
    for decimals in [None, Some(0)] {
        // With decimals given there is one pass, so files are already being written.
        let options = PackOptions {
            price_decimals: decimals,
            qty_decimals: decimals,
            ..options()
        };
        let error = pack(&bad, &options, &output.path().join("out"), &mut |_| {}).unwrap_err();
        assert!(matches!(error, Error::Row { row: 4, .. }), "{error}");
        assert_eq!(names_in(output.path()), Vec::<String>::new());
    }
}

/// Looks at the output folder from inside a run, which is what is left if it is killed.
struct Watched<'a> {
    output: &'a Path,
    looked: Cell<bool>,
}

impl TradeSource for Watched<'_> {
    fn name(&self) -> &str {
        "watched"
    }

    fn files(&self) -> &[PathBuf] {
        &[]
    }

    fn has_ids(&self) -> bool {
        false
    }

    fn read(&self, visit: &mut Visitor<'_>) -> Result<()> {
        // Enough trades for several finished row groups and two finished months.
        for (row, index) in (1..).zip(0..40_000) {
            let nanos = (YEAR_2024 + index * 120) * 1_000_000_000;
            let trade = RawTrade {
                nanos,
                price: "1",
                qty: "1",
                side: Side::Buy,
                id: None,
            };
            visit(
                Position {
                    file: "watched",
                    row,
                },
                trade,
            )?;
        }
        let names = names_in(self.output);
        assert!(
            matches!(names.as_slice(), [name] if name.starts_with(".out.partial-")),
            "{names:?}"
        );
        let files = snapshot(self.output);
        assert!(files.len() > 2, "the run should have written files by now");
        assert!(files.keys().all(|path| !path.ends_with("manifest.json")));
        self.looked.set(true);
        Ok(())
    }
}

#[test]
fn an_interrupted_run_has_no_target_and_no_manifest() {
    let output = tempfile::tempdir().unwrap();
    let source = Watched {
        output: output.path(),
        looked: Cell::new(false),
    };
    let options = PackOptions {
        price_decimals: Some(0),
        qty_decimals: Some(0),
        ..options()
    };
    pack(&source, &options, &output.path().join("out"), &mut |_| {}).unwrap();
    assert!(source.looked.get());
    assert_eq!(names_in(output.path()), ["out"]);
}

#[test]
fn an_existing_dataset_is_never_overwritten() {
    let inputs = Inputs::new();
    let source = csv(inputs.file("good.csv", GOOD));
    let output = tempfile::tempdir().unwrap();
    let target = output.path().join("out");
    fs::create_dir(&target).unwrap();
    pack(&source, &options(), &target, &mut |_| {}).expect("an empty folder is fine");

    let before = snapshot(output.path());
    let error = pack(&source, &options(), &target, &mut |_| {}).unwrap_err();
    assert!(matches!(error, Error::TargetNotEmpty(_)), "{error}");
    assert!(before == snapshot(output.path()));

    let file = inputs.file("a-file", "not a folder");
    assert!(pack(&source, &options(), &file, &mut |_| {}).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"not a folder");
}

/// An input that must not be read, because the run cannot succeed.
struct Untouched;

impl TradeSource for Untouched {
    fn name(&self) -> &str {
        "untouched"
    }

    fn files(&self) -> &[PathBuf] {
        &[]
    }

    fn has_ids(&self) -> bool {
        false
    }

    fn read(&self, _: &mut Visitor<'_>) -> Result<()> {
        panic!("work was done for a run that cannot succeed");
    }
}

#[test]
fn gaps_out_of_order_are_refused_before_any_work() {
    let output = tempfile::tempdir().unwrap();
    let options = PackOptions {
        gaps: vec![gap(1, 5), gap(4, 8)],
        ..options()
    };
    let result = pack(
        &Untouched,
        &options,
        &output.path().join("out"),
        &mut |_| {},
    );
    assert!(matches!(result, Err(Error::Option(_))));
    assert_eq!(names_in(output.path()), Vec::<String>::new());
}

/// A junction on Windows, because creating a symbolic link needs special rights there.
fn link_folder(from: &Path, to: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, from).unwrap();
    #[cfg(windows)]
    assert!(
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([from, to])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn a_target_that_is_a_link_is_refused_before_any_work() {
    let output = tempfile::tempdir().unwrap();
    let real = output.path().join("real");
    let link = output.path().join("link");
    fs::create_dir(&real).unwrap();
    link_folder(&link, &real);
    let error = pack(&Untouched, &options(), &link, &mut |_| {}).unwrap_err();
    assert!(error.to_string().contains("is a link"), "{error}");
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(names_in(&real), Vec::<String>::new());
}

#[cfg(windows)]
#[test]
fn a_target_in_use_is_refused_before_any_work() {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_SHARE_READ_WRITE: u32 = 3;
    let output = tempfile::tempdir().unwrap();
    let target = output.path().join("out");
    fs::create_dir(&target).unwrap();
    // What Windows does for a program's working folder.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(&target)
        .unwrap();
    let error = pack(&Untouched, &options(), &target, &mut |_| {}).unwrap_err();
    assert!(matches!(error, Error::TargetInUse { .. }), "{error}");
    drop(held);
    assert_eq!(names_in(output.path()), ["out"]);
}

/// Puts a file into the target while the run is going.
struct Meddling<'a> {
    csv: CsvSource,
    target: &'a Path,
}

impl TradeSource for Meddling<'_> {
    fn name(&self) -> &str {
        "meddling"
    }

    fn files(&self) -> &[PathBuf] {
        self.csv.files()
    }

    fn has_ids(&self) -> bool {
        false
    }

    fn read(&self, visit: &mut Visitor<'_>) -> Result<()> {
        self.csv.read(visit)?;
        fs::write(self.target.join("notes.txt"), "mine").unwrap();
        Ok(())
    }
}

#[test]
fn a_finished_dataset_is_kept_if_it_cannot_be_moved() {
    let inputs = Inputs::new();
    let output = tempfile::tempdir().unwrap();
    let target = output.path().join("out");
    fs::create_dir(&target).unwrap();
    let source = Meddling {
        csv: csv(inputs.file("good.csv", GOOD)),
        target: &target,
    };
    let error = pack(&source, &options(), &target, &mut |_| {}).unwrap_err();
    let message = error.to_string();
    let Error::NotMoved { finished, .. } = error else {
        panic!("expected a dataset that was not moved, got {message}");
    };
    assert!(
        message.contains(&finished.display().to_string()),
        "{message}"
    );
    assert_eq!(manifest_of(&finished).trades.rows, 2);
    assert_eq!(names_in(&target), ["notes.txt"]);
}

#[test]
fn folders_of_other_runs_are_listed_and_left_alone() {
    let inputs = Inputs::new();
    let source = csv(inputs.file("good.csv", GOOD));
    let output = tempfile::tempdir().unwrap();
    let target = output.path().join("out");
    let left = output.path().join(".out.partial-abc123");
    for folder in [&left, &output.path().join(".outer.partial-abc123")] {
        fs::create_dir(folder).unwrap();
    }
    assert_eq!(
        unfinished_runs(&target).unwrap(),
        std::slice::from_ref(&left)
    );
    pack(&source, &options(), &target, &mut |_| {}).unwrap();
    assert_eq!(unfinished_runs(&target).unwrap(), [left]);

    let nowhere = output.path().join("missing/out");
    assert_eq!(unfinished_runs(&nowhere).unwrap(), Vec::<PathBuf>::new());
}

#[test]
fn missing_parent_folders_are_created() {
    let inputs = Inputs::new();
    let target = inputs.path("a/b/out");
    pack(
        &csv(inputs.file("good.csv", GOOD)),
        &options(),
        &target,
        &mut |_| {},
    )
    .unwrap();
    manifest_of(&target);
}

#[test]
fn an_input_without_trades_is_an_error() {
    let inputs = Inputs::new();
    let source = csv(inputs.file("none.csv", "time,price,qty\n"));
    assert!(matches!(
        pack_new(&source, &options()),
        Err(Error::NoTrades)
    ));
}

#[test]
fn wrong_options_are_refused() {
    let inputs = Inputs::new();
    let source = csv(inputs.file("t.csv", "time,price,qty\n1704067200,1.25,1\n"));
    let bin = |size: &str| Some(size.to_owned());
    for (options, reason) in [
        (
            PackOptions {
                symbol: String::new(),
                ..options()
            },
            "symbol is empty",
        ),
        (
            PackOptions {
                price_decimals: Some(19),
                ..options()
            },
            "at most 18 price decimals",
        ),
        (
            PackOptions {
                bin_size: bin("0"),
                ..options()
            },
            "greater than 0",
        ),
        (
            PackOptions {
                bin_size: bin("-1"),
                ..options()
            },
            "greater than 0",
        ),
        (
            PackOptions {
                bin_size: bin("wide"),
                ..options()
            },
            "bin size \"wide\"",
        ),
        (
            PackOptions {
                bin_size: bin("0.125"),
                ..options()
            },
            "needs 3 decimals",
        ),
        (
            PackOptions {
                price_decimals: Some(18),
                bin_size: bin("0.01"),
                ..options()
            },
            "too large with 18 price decimals",
        ),
        (
            PackOptions {
                gaps: vec![gap(5, 4)],
                ..options()
            },
            "invalid time range 5..4",
        ),
        (
            PackOptions {
                gaps: vec![gap(-1, 4)],
                ..options()
            },
            "invalid time range",
        ),
        (
            PackOptions {
                gaps: vec![gap(5, 8), gap(1, 2)],
                ..options()
            },
            "gap from 1 starts before",
        ),
        (
            PackOptions {
                gaps: vec![gap(1, 5), gap(4, 8)],
                ..options()
            },
            "gap from 4 starts before",
        ),
    ] {
        assert_error(pack_new(&source, &options), reason);
    }
}

#[test]
fn totals_past_the_limit_name_the_row() {
    let inputs = Inputs::new();
    let huge = "600000000000000000";
    let text = format!("time,price,qty\n1704067200,1,{huge}\n1704067200,1,{huge}\n");
    let source = csv(inputs.file("t.csv", text));
    let bar = "1s bar starting at 2024-01-01T00:00:00Z: the volume has too many digits";
    assert_row_error(pack_new(&source, &options()), "t.csv", 3, bar);

    // In different minutes only the 5m bar overflows, which shows up after the last row.
    let bar = "5m bar starting at 2024-01-01T00:00:00Z: the volume has too many digits";
    let text = format!("time,price,qty\n1704067210,1,{huge}\n1704067260,1,{huge}\n");
    let source = csv(inputs.file("t.csv", &text));
    let result = pack_new(&source, &options());
    assert!(matches!(result, Err(Error::Total(_))));
    assert_error(result, bar);

    // Later trades complete the bars below it one level at a time, so it shows during reading.
    let later = "1704067320,1,1\n1704067380,1,1\n1704067440,1,1\n";
    let source = csv(inputs.file("t.csv", format!("{text}{later}")));
    assert_row_error(pack_new(&source, &options()), "t.csv", 6, bar);

    // Bins see every trade, so they notice before the 10s bar is complete.
    let text = format!("time,price,qty\n1704067262,1,{huge}\n1704067263,1,{huge}\n");
    let source = csv(inputs.file("t.csv", text));
    let options = PackOptions {
        bin_size: Some("1".into()),
        ..options()
    };
    let bin = "1m bin starting at 2024-01-01T00:01:00Z: the volume has too many digits";
    assert_row_error(pack_new(&source, &options), "t.csv", 3, bin);
}

#[test]
fn gaps_are_read_from_json() {
    let inputs = Inputs::new();
    let json = r#"[{ "from": 1, "to": 2, "kind": "halt", "note": "Upgrade" },
                   { "from": 3, "to": 4, "kind": "missing" }]"#;
    let gaps = read_gaps(&inputs.file("gaps.json", json)).unwrap();
    assert_eq!(
        gaps[0],
        Gap {
            from: 1,
            to: 2,
            kind: GapKind::Halt,
            note: Some("Upgrade".into())
        }
    );
    assert_eq!(
        gaps[1],
        Gap {
            from: 3,
            to: 4,
            kind: GapKind::Missing,
            note: None
        }
    );

    let bad = inputs.file("bad.json", r#"[{ "from": 1, "to": 2, "kind": "closed" }]"#);
    let error = read_gaps(&bad).unwrap_err().to_string();
    assert!(
        error.contains("bad.json") && error.contains("closed"),
        "{error}"
    );

    let overlap =
        r#"[{ "from": 1, "to": 5, "kind": "halt" }, { "from": 4, "to": 6, "kind": "halt" }]"#;
    let error = read_gaps(&inputs.file("overlap.json", overlap)).unwrap_err();
    let error = error.to_string();
    assert!(
        error.contains("overlap.json") && error.contains("gap from 4 starts before"),
        "{error}"
    );
}

/// Appends a row to its own input on every read, like a download still in progress.
struct Growing {
    csv: CsvSource,
}

impl TradeSource for Growing {
    fn name(&self) -> &str {
        "growing"
    }

    fn files(&self) -> &[PathBuf] {
        self.csv.files()
    }

    fn has_ids(&self) -> bool {
        false
    }

    fn read(&self, visit: &mut Visitor<'_>) -> Result<()> {
        self.csv.read(visit)?;
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&self.files()[0])
            .unwrap();
        file.write_all(b"1704067320,3,1\n").unwrap();
        Ok(())
    }
}

#[test]
fn an_input_that_changes_during_the_run_is_refused() {
    let inputs = Inputs::new();
    let source = Growing {
        csv: csv(inputs.file("growing.csv", GOOD)),
    };
    assert_error(pack_new(&source, &options()), "growing.csv");
    assert_error(pack_new(&source, &options()), "changed");
}
