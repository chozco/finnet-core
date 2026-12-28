//! The criteria of plan 005 from end to end, through the command line. The ones of Python (AC-004 and AC-012 to AC-016) are in
//! `tests/python`, on the installed wheel; what `tests/manifest.rs` reads of the package
//! (AC-018 and AC-019) is checked by hand with the commands of the quickstart.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const SNAPSHOT: &str = "tests/fixtures/institution-margin-snapshot.example.json";
const LOSS: &str = "tests/fixtures/stress-spec.example.json";
const WITHDRAWAL: &str = "tests/fixtures/stress-spec-quita-y-retiro.example.json";
const CUT: &str = "tests/fixtures/stress-spec-corte-del-call.example.json";
const SUMMARY: &str = "tests/fixtures/ensemble-contagion-summary.example.json";

fn read(file: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

/// A document in a file that goes away with it.
struct Document(PathBuf);

impl Document {
    fn new(name: &str, text: &str) -> Self {
        let file = std::env::temp_dir().join(format!("e2e 005 {} {name}.json", std::process::id()));
        fs::write(&file, text).unwrap();
        Self(file)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Document {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn cli(arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_finnet-cli"));
    command.args(arguments).stdin(Stdio::null());
    command.output().unwrap()
}

fn summary_of(snapshot: &str, spec: &str) -> Value {
    let output = cli(&["--snapshot", snapshot, "--spec", spec]);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn code_of(arguments: &[&str]) -> String {
    let output = cli(arguments);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert!(error["message"].is_string());
    error["code"].as_str().unwrap().into()
}

#[test]
fn ac_001_ac_002_the_example_and_its_fingerprint() {
    let (found, expected) = (summary_of(SNAPSHOT, LOSS), read(SUMMARY));
    let names =
        |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
    assert_eq!(names(&found), names(&expected));
    for block in [
        "schema_version",
        "debtrank_version",
        "spec",
        "replicas",
        "flags",
    ] {
        assert_eq!(found[block], expected[block], "{block}");
    }
    let added = |summary: &Value| {
        summary["contagion"]["debtrank_ratio"]["median"]
            .as_f64()
            .unwrap()
    };
    assert!((added(&found) - added(&expected)).abs() <= 1e-9);

    let text = fs::read_to_string(SNAPSHOT).unwrap().replace("\r\n", "\n");
    let unix = Document::new("unix", &text);
    let windows = Document::new("windows", &text.replace('\n', "\r\n"));
    let (unix, windows) = (
        summary_of(unix.path(), LOSS),
        summary_of(windows.path(), LOSS),
    );
    assert_ne!(unix["snapshot"]["sha256"], windows["snapshot"]["sha256"]);
    assert_eq!(unix["contagion"], windows["contagion"]);
}

#[test]
fn ac_003_every_run_comes_back() {
    for spec in [LOSS, WITHDRAWAL, CUT] {
        assert_eq!(summary_of(SNAPSHOT, spec)["spec"], read(spec));
    }
    let mut spec = read(CUT);
    spec["price_impact"] =
        json!({"per_usd_sold": 1.0123456789012345e-7, "exchange_rate": 1537.3000000000002});
    spec["shocks"][1]["fraction"] = json!(0.049_999_999_999_999_996);
    let file = Document::new("digits", &spec.to_string());
    assert_eq!(summary_of(SNAPSHOT, file.path())["spec"], spec);
}

#[test]
fn ac_005_ac_009_ac_010_every_kind_of_error() {
    let edited = |file: &str, pointer: &str, value: Value| {
        let mut document = read(file);
        *document.pointer_mut(pointer).unwrap() = value;
        Document::new(&pointer.replace('/', " "), &document.to_string())
    };
    let equity = edited(SNAPSHOT, "/institutions/0/equity", json!(1e6));
    let date = edited(LOSS, "/snapshot_date", json!("2026-09-30"));
    let set = edited(LOSS, "/ensemble_size", json!(1e12));
    let mut full = read(SNAPSHOT);
    // Each of two banks owes and is owed something, and the first one more than there is.
    full["institutions"].as_array_mut().unwrap().truncate(2);
    for (index, owed, lent) in [(0, 10.0, 9.0), (1, 1.0, 2.0)] {
        let bank = &mut full["institutions"][index];
        bank["interbank_liabilities_total"] = json!(owed);
        bank["interbank_assets_total"] = json!(lent);
        let amount = |name: &str| bank[name].as_f64().unwrap();
        let equity = amount("external_assets") + lent
            - amount("external_deposits")
            - amount("other_liabilities")
            - owed;
        bank["equity"] = json!(equity);
    }
    let full = Document::new("full", &full.to_string());
    for (arguments, code) in [
        (&["--snapshot", LOSS, "--spec", LOSS][..], "SCHEMA_INVALID"),
        (
            &["--snapshot", equity.path(), "--spec", LOSS],
            "IDENTITY_MISMATCH",
        ),
        (
            &["--snapshot", SNAPSHOT, "--spec", date.path()],
            "DATE_MISMATCH",
        ),
        (
            &["--snapshot", SNAPSHOT, "--spec", set.path()],
            "SCHEMA_INVALID",
        ),
        (&["--snapshot", full.path(), "--spec", LOSS], "INFEASIBLE"),
        (&["--snapshot", "nothing here.json"], "IO_ERROR"),
        (&["--spec", LOSS], "CLI_USAGE"),
        (&["--anything"], "CLI_USAGE"),
    ] {
        assert_eq!(code_of(arguments), code, "{arguments:?}");
    }
}

#[test]
fn ac_007_ac_008_the_same_bytes_to_a_file() {
    let file = Document::new("output", "");
    for spec in [LOSS, WITHDRAWAL, CUT] {
        let to_a_file = cli(&[
            "--snapshot",
            SNAPSHOT,
            "--spec",
            spec,
            "--output",
            file.path(),
        ]);
        assert!(
            to_a_file.status.success()
                && to_a_file.stdout.is_empty()
                && to_a_file.stderr.is_empty()
        );
        let printed = cli(&["--snapshot", SNAPSHOT, "--spec", spec]);
        assert_eq!(fs::read(&file.0).unwrap(), printed.stdout);
    }
}

#[test]
fn ac_011_ac_017_one_version() {
    let version = env!("CARGO_PKG_VERSION");
    let said = String::from_utf8(cli(&["--version"]).stdout).unwrap();
    assert_eq!(said.trim_end(), format!("finnet-cli {version}"));
    assert_eq!(summary_of(SNAPSHOT, LOSS)["engine_version"], version);
    assert!(cli(&["--help"]).status.success());
}
