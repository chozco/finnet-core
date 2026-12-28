//! The engine from a terminal. It only brings the documents in and takes the summary out: the rest is `finnet_core::report`.

use std::ffi::OsString;
use std::fmt::Display;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use finnet_core::report::{report, ReportError};
use serde_json::json;

const HELP: &str = r#"Runs a stress test on the balance sheets of a system, and gives its EnsembleContagionSummary.

finnet-cli --snapshot <file> [--spec <file>] [--output <file>]
finnet-cli --version | --help

  --snapshot  the balance sheets, an InstitutionMarginSnapshot
  --spec      the run, a StressSpec. Without it, it is read from the standard input
  --output    where to write the summary. Without it, it goes to the standard output

In PowerShell use the three files: < does not exist there, and a pipe can change the accents.

  finnet-cli --snapshot balances.json --spec run.json --output summary.json

An error is one line of JSON in the error output, with its code and its message, and the exit code is 1."#;

/// What goes to the error output.
struct Failure {
    code: &'static str,
    message: String,
}

enum Request {
    Version,
    Help,
    Run {
        snapshot: PathBuf,
        spec: Option<PathBuf>,
        output: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let Err(Failure { code, message }) = answer(std::env::args_os().skip(1)) else {
        return ExitCode::SUCCESS;
    };
    // `eprintln!` would panic if nobody reads. Then there is nobody to tell.
    let _ = writeln!(
        io::stderr(),
        "{}",
        json!({"code": code, "message": message})
    );
    ExitCode::FAILURE
}

fn answer(arguments: impl Iterator<Item = OsString>) -> Result<(), Failure> {
    let (snapshot, spec, output) = match read(arguments)? {
        Request::Version => return print(concat!("finnet-cli ", env!("CARGO_PKG_VERSION"))),
        Request::Help => return print(HELP),
        Request::Run {
            snapshot,
            spec,
            output,
        } => (snapshot, spec, output),
    };
    if let Some(output) = &output {
        check_output(output, &[Some(&snapshot), spec.as_ref()])?;
    }
    let snapshot = read_file(&snapshot)?;
    let spec = match spec {
        Some(path) => read_file(&path)?,
        None => {
            let mut bytes = Vec::new();
            let read = io::stdin().read_to_end(&mut bytes);
            read.map_err(|error| Failure::io("the standard input", error))?;
            bytes
        }
    };
    let summary = report(&snapshot, &spec)?;
    match output {
        Some(path) => fs::write(&path, summary + "\n").map_err(|e| Failure::io(path.display(), e)),
        None => print(&summary),
    }
}

/// What the options ask for. A path stays as the system gave it, because it may not be text.
fn read(mut arguments: impl Iterator<Item = OsString>) -> Result<Request, Failure> {
    let (mut snapshot, mut spec, mut output) = (None, None, None);
    while let Some(option) = arguments.next() {
        let name = option.to_string_lossy();
        let place = match &*name {
            "--version" => return Ok(Request::Version),
            "--help" => return Ok(Request::Help),
            "--snapshot" => &mut snapshot,
            "--spec" => &mut spec,
            "--output" => &mut output,
            _ => return Err(Failure::usage(format!("{name} is not an option"))),
        };
        let is_an_option = |value: &OsString| value.to_string_lossy().starts_with("--");
        let Some(value) = arguments.next().filter(|value| !is_an_option(value)) else {
            return Err(Failure::usage(format!("{name} needs a file")));
        };
        if place.replace(PathBuf::from(value)).is_some() {
            return Err(Failure::usage(format!("{name} is written twice")));
        }
    }
    let Some(snapshot) = snapshot else {
        return Err(Failure::usage("--snapshot is missing".into()));
    };
    Ok(Request::Run {
        snapshot,
        spec,
        output,
    })
}

/// Before a run that may take long: that there is a folder to write in, and that no document is written over. The same file
/// can have more than one path, so what is compared is where they lead.
fn check_output(output: &Path, inputs: &[Option<&PathBuf>]) -> Result<(), Failure> {
    let folder = match output.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    fs::read_dir(folder).map_err(|error| Failure::io(output.display(), error))?;
    // If it is not there yet, it is none of them.
    let Ok(place) = fs::canonicalize(output) else {
        return Ok(());
    };
    let is_it = |input: &&PathBuf| fs::canonicalize(input).is_ok_and(|input| input == place);
    match inputs.iter().flatten().find(|input| is_it(input)) {
        Some(input) => Err(Failure::usage(format!(
            "--output is the file {}, which would be lost",
            input.display()
        ))),
        None => Ok(()),
    }
}

fn read_file(path: &Path) -> Result<Vec<u8>, Failure> {
    fs::read(path).map_err(|error| Failure::io(path.display(), error))
}

/// `println!` would panic if whoever reads closes it before the end.
fn print(text: &str) -> Result<(), Failure> {
    let mut output = io::stdout().lock();
    let written = writeln!(output, "{text}").and_then(|()| output.flush());
    written.map_err(|error| Failure::io("the standard output", error))
}

impl Failure {
    fn usage(message: String) -> Self {
        Self {
            code: "CLI_USAGE",
            message: message + ". See finnet-cli --help",
        }
    }

    fn io(place: impl Display, error: io::Error) -> Self {
        Self {
            code: "IO_ERROR",
            message: format!("{place}: {error}"),
        }
    }
}

impl From<ReportError> for Failure {
    fn from(error: ReportError) -> Self {
        Self {
            code: error.code(),
            message: error.to_string(),
        }
    }
}
