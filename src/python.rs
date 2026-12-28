//! The module `finnet_core` of Python. It only checks the types and calls [`report`]: `finnet_core.pyi` says what it has.

use std::process;
use std::sync::OnceLock;

use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyString};

use crate::report::{report, ReportError};

create_exception!(
    finnet_core,
    FinnetError,
    PyException,
    "Why there is no summary. `code` is the one of the contract, and `message` says what is wrong."
);

/// Runs a stress test on the balance sheets of a system.
///
/// `snapshot` is an InstitutionMarginSnapshot 1.1, in the bytes of its file: the summary carries their fingerprint. `spec` is a
/// StressSpec 1.1. Both are JSON, and so is the EnsembleContagionSummary 1.1 that comes back.
///
/// Raises FinnetError if there is no summary, and RuntimeError in a process forked from one that already ran it.
#[pyfunction]
fn run(py: Python<'_>, snapshot: &Bound<'_, PyAny>, spec: &Bound<'_, PyAny>) -> PyResult<String> {
    // By hand: the conversion of PyO3 also takes a list of numbers as bytes.
    let must_be = |name: &str, types: &str, value: &Bound<'_, PyAny>| -> PyErr {
        let found = value.get_type().name().map(|name| name.to_string());
        let found = found.unwrap_or_else(|_| "another type".into());
        PyTypeError::new_err(format!("{name} must be {types}, not {found}"))
    };
    let Ok(snapshot) = snapshot.downcast::<PyBytes>() else {
        return Err(must_be("snapshot", "bytes", snapshot));
    };
    let spec = if let Ok(bytes) = spec.downcast::<PyBytes>() {
        bytes.as_bytes().to_vec()
    } else if let Ok(text) = spec.downcast::<PyString>() {
        // Python lets a text have half of a character, which is not UTF-8.
        let Ok(text) = text.to_str() else {
            return Err(exception(py, &ReportError::NotText { document: "spec" }));
        };
        text.as_bytes().to_vec()
    } else {
        return Err(must_be("spec", "bytes or str", spec));
    };
    // The threads of the engine are not copied to a process made with `fork`, and waiting for them would never end.
    static OWNER: OnceLock<u32> = OnceLock::new();
    if *OWNER.get_or_init(process::id) != process::id() {
        return Err(PyRuntimeError::new_err(
            "the engine already ran in the process that this one was forked from: start it with \"spawn\" or \"forkserver\"",
        ));
    }
    // A copy, because the other threads work while the engine runs.
    let snapshot = snapshot.as_bytes().to_vec();
    let result = py.allow_threads(|| report(&snapshot, &spec));
    result.map_err(|error| exception(py, &error))
}

fn exception(py: Python<'_>, error: &ReportError) -> PyErr {
    let message = error.to_string();
    let exception = FinnetError::new_err(message.clone());
    let value = exception.value(py);
    let is_set = value
        .setattr("code", error.code())
        .and_then(|()| value.setattr("message", message));
    match is_set {
        Ok(()) => exception,
        Err(error) => error,
    }
}

#[pymodule]
fn finnet_core(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    module.add("FinnetError", module.py().get_type::<FinnetError>())?;
    module.add_function(wrap_pyfunction!(run, module)?)
}
