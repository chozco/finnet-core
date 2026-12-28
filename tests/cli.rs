//! User story 2 of plan 005: the program itself, run as another process.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const SNAPSHOT: &str = "tests/fixtures/institution-margin-snapshot.example.json";
const LOSS: &str = "tests/fixtures/stress-spec.example.json";

/// A folder of its own for each test, with a name that is not easy to pass on.
struct Folder(PathBuf);

impl Folder {
    fn new(test: &str) -> Self {
        let name = format!("finnet cli {test} ñandú {}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        fs::write(self.file(name), text).unwrap();
        self.file(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_finnet-cli"));
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn run(command: &mut Command, input: &[u8]) -> Output {
    let mut child = command.spawn().unwrap();
    // It fails if the program ended without reading, which is what some tests look for.
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}

/// The summary of a run that went well.
fn summary(output: &Output) -> String {
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && errors.is_empty(), "{errors}");
    String::from_utf8(output.stdout.clone()).unwrap()
}

/// The code and the message, after checking that the error is one line of JSON and nothing else came out.
fn failure(output: &Output) -> (String, String) {
    let text = String::from_utf8(output.stderr.clone()).unwrap();
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(output.stdout.is_empty());
    assert!(text.ends_with('\n') && text.lines().count() == 1, "{text}");
    let error: Value = serde_json::from_str(&text).unwrap();
    let field = |name: &str| error[name].as_str().unwrap().to_string();
    assert_eq!(error.as_object().unwrap().len(), 2, "{text}");
    (field("code"), field("message"))
}

fn fail(arguments: &[&str]) -> (String, String) {
    failure(&run(cli().args(arguments), b""))
}

#[test]
fn ac_007_a_run_by_the_standard_input() {
    let spec = fs::read(LOSS).unwrap();
    let output = run(cli().args(["--snapshot", SNAPSHOT]), &spec);
    let text = summary(&output);
    assert!(text.ends_with("}\n") && text.lines().count() == 1);
    let summary: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(summary["replicas"]["completed"], 1_000);
}

#[test]
fn ac_008_with_files_the_bytes_are_the_same() {
    let folder = Folder::new("ac 008");
    let file = folder.file("summary.json");
    let by_output = run(
        cli()
            .args(["--spec", LOSS, "--snapshot", SNAPSHOT, "--output"])
            .arg(&file),
        b"this is not read",
    );
    assert_eq!(summary(&by_output), "");
    let by_input = run(
        cli().args(["--snapshot", SNAPSHOT]),
        &fs::read(LOSS).unwrap(),
    );
    assert_eq!(fs::read_to_string(file).unwrap(), summary(&by_input));
}

#[test]
fn ac_008_an_error_does_not_touch_the_output_file() {
    let folder = Folder::new("ac 008 error");
    let old = folder.write("old.json", "what was there");
    let new = folder.file("new.json");
    for file in [&old, &new] {
        let mut command = cli();
        command.args(["--snapshot", SNAPSHOT, "--output"]).arg(file);
        assert_eq!(failure(&run(&mut command, b"{}")).0, "SCHEMA_INVALID");
    }
    assert_eq!(fs::read_to_string(old).unwrap(), "what was there");
    assert!(!new.exists());
}

#[test]
fn ac_009_every_error_is_one_line_of_json() {
    let folder = Folder::new("ac 009");
    // The message repeats this name, with everything that JSON has to escape.
    let mut spec: Value = serde_json::from_str(&fs::read_to_string(LOSS).unwrap()).unwrap();
    let name = "a \"group\"\nof \\ banks";
    spec["shocks"][0] = json!({
        "type": "private_credit_loss",
        "target": {"scope": "group", "institution_group": name},
        "fraction": 0.5
    });
    let spec = folder.write("spec.json", &spec.to_string());
    let output = run(
        cli().args(["--snapshot", SNAPSHOT, "--spec"]).arg(spec),
        b"",
    );
    let (code, message) = failure(&output);
    assert_eq!(code, "UNKNOWN_TARGET");
    assert!(message.contains(name), "{message}");
    // The balance sheet instead of the run.
    let output = run(cli().args(["--snapshot", LOSS, "--spec", SNAPSHOT]), b"");
    let (code, message) = failure(&output);
    assert_eq!(code, "SCHEMA_INVALID");
    assert!(message.starts_with("snapshot: "), "{message}");
}

#[test]
fn ac_010_each_mistake_in_the_options() {
    for (arguments, said) in [
        (&[][..], "--snapshot is missing"),
        (&["--spec", LOSS], "--snapshot is missing"),
        (&["--snapshot"], "--snapshot needs a file"),
        (&["--snapshot", "--spec", LOSS], "--snapshot needs a file"),
        (
            &["--snapshot", SNAPSHOT, "--output"],
            "--output needs a file",
        ),
        (
            &["--snapshot", SNAPSHOT, "--snapshot", SNAPSHOT],
            "--snapshot is written twice",
        ),
        (&["--snapshto", SNAPSHOT], "--snapshto is not an option"),
        (&[SNAPSHOT], "example.json is not an option"),
        (
            &["--snapshot=balances.json"],
            "--snapshot=balances.json is not an option",
        ),
    ] {
        let (code, message) = fail(arguments);
        assert_eq!(code, "CLI_USAGE", "{message}");
        assert!(
            message.contains(said) && message.ends_with("--help"),
            "{message}"
        );
    }
}

#[test]
fn ac_010_a_file_that_cannot_be_read_or_written() {
    let folder = Folder::new("ac 010");
    let missing = folder.file("nothing").join("here.json");
    let missing = missing.to_str().unwrap();
    for arguments in [
        &["--snapshot", missing][..],
        &["--snapshot", SNAPSHOT, "--spec", missing],
        &["--snapshot", SNAPSHOT, "--spec", LOSS, "--output", missing],
    ] {
        let (code, message) = fail(arguments);
        assert_eq!(code, "IO_ERROR", "{message}");
        assert!(message.starts_with(missing), "{message}");
    }
}

#[test]
fn ac_011_the_version_and_the_help() {
    let version = summary(&run(cli().arg("--version"), b""));
    assert_eq!(
        version,
        format!("finnet-cli {}\n", env!("CARGO_PKG_VERSION"))
    );
    let help = summary(&run(cli().arg("--help"), b""));
    let powershell = "finnet-cli --snapshot balances.json --spec run.json --output summary.json";
    for text in ["--version", "In PowerShell", powershell] {
        assert!(help.contains(text), "{help}");
    }
}

#[test]
fn ec_003_a_group_with_an_accent() {
    let folder = Folder::new("ec 003");
    let mut spec: Value = serde_json::from_str(&fs::read_to_string(LOSS).unwrap()).unwrap();
    spec["shocks"][0] = json!({
        "type": "external_asset_loss",
        "target": {"scope": "group", "institution_group": "Sintético"},
        "fraction": 0.01
    });
    let spec = folder.write("corrida.json", &spec.to_string());
    let output = run(
        cli().args(["--snapshot", SNAPSHOT, "--spec"]).arg(spec),
        b"",
    );
    let summary: Value = serde_json::from_str(&summary(&output)).unwrap();
    assert_eq!(summary["groups"][0]["institution_group"], "Sintético");
}

#[test]
fn ec_004_a_path_with_spaces_and_accents_and_a_folder() {
    // The name of the folder has both.
    let folder = Folder::new("ec 004");
    let balances = folder.write(
        "balances de año.json",
        &fs::read_to_string(SNAPSHOT).unwrap(),
    );
    let output = run(
        cli().arg("--snapshot").arg(balances),
        &fs::read(LOSS).unwrap(),
    );
    assert!(!summary(&output).is_empty());
    let (code, _) = failure(&run(cli().arg("--snapshot").arg(&folder.0), b""));
    assert_eq!(code, "IO_ERROR");
}

#[test]
fn ec_008_an_output_that_was_closed() {
    let mut child = cli().args(["--snapshot", SNAPSHOT]).spawn().unwrap();
    drop(child.stdout.take());
    let spec = fs::read(Path::new(LOSS)).unwrap();
    child.stdin.take().unwrap().write_all(&spec).unwrap();
    let output = child.wait_with_output().unwrap();
    let (code, message) = failure(&output);
    assert_eq!(code, "IO_ERROR");
    assert!(message.starts_with("the standard output: "), "{message}");
}

// ---- What the review found

#[test]
fn the_output_is_never_one_of_the_inputs() {
    let folder = Folder::new("same file");
    let balances = fs::read_to_string(SNAPSHOT).unwrap();
    let snapshot = folder.write("balances.json", &balances);
    let spec = folder.write("run.json", &fs::read_to_string(LOSS).unwrap());
    // The same file with another path.
    let around = folder.file(".").join("run.json");
    for output in [&snapshot, &spec, &around] {
        let mut command = cli();
        command
            .arg("--snapshot")
            .arg(&snapshot)
            .arg("--spec")
            .arg(&spec);
        let (code, message) = failure(&run(command.arg("--output").arg(output), b""));
        assert_eq!(code, "CLI_USAGE", "{message}");
        assert!(message.contains("would be lost"), "{message}");
    }
    assert_eq!(fs::read_to_string(&snapshot).unwrap(), balances);
    assert_eq!(
        fs::read_to_string(&spec).unwrap(),
        fs::read_to_string(LOSS).unwrap()
    );
}

#[test]
fn a_folder_that_is_not_there_is_said_before_running() {
    let folder = Folder::new("no folder");
    let output = folder.file("nothing").join("summary.json");
    let mut command = cli();
    // The run is wrong too, and it would be said first if it had been read.
    command
        .args(["--snapshot", SNAPSHOT, "--output"])
        .arg(&output);
    let (code, message) = failure(&run(&mut command, b"{}"));
    assert_eq!(code, "IO_ERROR", "{message}");
    assert!(message.starts_with(output.to_str().unwrap()), "{message}");
}

#[test]
fn an_output_in_the_current_folder_needs_no_folder() {
    let name = format!("cli {}.json", std::process::id());
    let output = run(
        cli().args(["--snapshot", SNAPSHOT, "--spec", LOSS, "--output", &name]),
        b"",
    );
    let written = fs::read_to_string(&name);
    let _ = fs::remove_file(&name);
    assert_eq!(summary(&output), "");
    assert!(written.unwrap().ends_with("}\n"));
}

#[test]
fn ec_008_an_error_output_that_was_closed() {
    let mut child = cli().arg("--anything").spawn().unwrap();
    drop(child.stderr.take());
    // Nobody can be told, and it does not panic: that would be 101.
    assert_eq!(child.wait().unwrap().code(), Some(1));
}

/// Only where a folder can be opened as a file.
#[cfg(unix)]
#[test]
fn ac_010_a_standard_input_that_cannot_be_read() {
    let folder = fs::File::open(".").unwrap();
    let mut command = cli();
    command.args(["--snapshot", SNAPSHOT]).stdin(folder);
    let (code, message) = failure(&command.output().unwrap());
    assert_eq!(code, "IO_ERROR", "{message}");
    assert!(message.starts_with("the standard input: "), "{message}");
}
