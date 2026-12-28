//! What the command line and Python hand over: from the two documents to the whole summary of the contract.
//!
//! Neither door does anything of this by itself, so both give the same bytes and the same errors.

use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::contracts::{InstitutionMarginSnapshot, SnapshotError};
use crate::reconstruct::ReconstructionError;
use crate::spec::{SpecError, StressSpec};
use crate::stress::{check_size, StressError, StressRun, StressSummary};

/// The `EnsembleContagionSummary` 1.1: the result of a run, with what is needed to repeat it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct EnsembleContagionSummary {
    pub schema_version: &'static str,
    /// The version of this crate.
    pub engine_version: &'static str,
    pub debtrank_version: &'static str,
    pub snapshot: SnapshotReference,
    pub spec: StressSpec,
    #[serde(flatten)]
    pub result: StressSummary,
}

/// Which balance sheets were used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SnapshotReference {
    /// `YYYY-MM-DD`.
    pub period_date: String,
    /// The fingerprint of the bytes as they came.
    pub sha256: String,
}

/// Why there is no summary. Its text starts with the document that is wrong, if it is one.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ReportError {
    #[error("{document}: document: is not UTF-8")]
    NotText { document: &'static str },
    #[error("snapshot: {0}")]
    Snapshot(#[from] SnapshotError),
    #[error("spec: {0}")]
    Spec(#[from] SpecError),
    /// The totals of the balance sheets have no network.
    #[error("{0}")]
    Infeasible(ReconstructionError),
    /// No network gave a result.
    #[error("{0}")]
    NoResult(StressError),
    #[error("the summary could not be written: {0}")]
    NotWritten(#[from] serde_json::Error),
}

impl ReportError {
    /// The code of the contract.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotText { .. } => "SCHEMA_INVALID",
            Self::Snapshot(error) => error.code(),
            Self::Spec(error) => error.code(),
            Self::Infeasible(_) => "INFEASIBLE",
            Self::NoResult(_) | Self::NotWritten(_) => "NO_RESULT",
        }
    }
}

/// Every one is named, so that a new error of the engine does not get a code by accident.
impl From<StressError> for ReportError {
    fn from(error: StressError) -> Self {
        let reconstruction = match error {
            StressError::Snapshot(error) => return error.into(),
            StressError::Spec(error) => return error.into(),
            StressError::NoNetwork { .. } => return Self::NoResult(error),
            StressError::Reconstruction(error) => error,
        };
        match reconstruction {
            ReconstructionError::Infeasible { .. } => Self::Infeasible(reconstruction),
            // The contract accepts it and the engine cannot: a set that does not fit in memory.
            ReconstructionError::InvalidSettings { setting } => {
                SpecError::schema(setting, "is more than the engine can take").into()
            }
            ReconstructionError::LengthMismatch { .. }
            | ReconstructionError::InvalidMargin { .. } => {
                SnapshotError::schema("institutions", reconstruction.to_string()).into()
            }
            ReconstructionError::NotConverged { .. } => {
                Self::NoResult(StressError::Reconstruction(reconstruction))
            }
        }
    }
}

impl EnsembleContagionSummary {
    /// Reads both documents and runs. Everything that can be wrong with the balance sheets is said before reading the run.
    ///
    /// # Errors
    ///
    /// The first thing that is wrong, with its [`ReportError::code`].
    pub fn of(snapshot: &[u8], spec: &[u8]) -> Result<Self, ReportError> {
        let sha256 = hexadecimal(&Sha256::digest(snapshot));
        let snapshot = InstitutionMarginSnapshot::from_json(text_of("snapshot", snapshot)?)?;
        check_size(&snapshot)?;
        let spec = StressSpec::from_json(text_of("spec", spec)?)?;
        let result = StressRun::new(&snapshot, &spec)?.run()?;
        Ok(Self {
            schema_version: "1.1",
            engine_version: env!("CARGO_PKG_VERSION"),
            debtrank_version: "bardoscia_2015",
            snapshot: SnapshotReference {
                period_date: snapshot.period_date,
                sha256,
            },
            spec,
            result,
        })
    }
}

/// The summary of a run as JSON, in one line and without an end of line.
///
/// # Errors
///
/// The ones of [`EnsembleContagionSummary::of`].
pub fn report(snapshot: &[u8], spec: &[u8]) -> Result<String, ReportError> {
    let summary = EnsembleContagionSummary::of(snapshot, spec)?;
    Ok(serde_json::to_string(&summary)?)
}

/// Without the byte order mark that some programs of Windows put first.
fn text_of<'a>(document: &'static str, bytes: &'a [u8]) -> Result<&'a str, ReportError> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    std::str::from_utf8(bytes).map_err(|_| ReportError::NotText { document })
}

fn hexadecimal(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reconstruct::{reconstruct_dense, MarginSide, Margins};

    #[test]
    fn ac_005_what_the_engine_says_gets_its_code() {
        let of = |error: ReconstructionError| ReportError::from(StressError::from(error));
        let lengths = ReconstructionError::LengthMismatch { owed: 1, lent: 2 };
        let margin = ReconstructionError::InvalidMargin {
            side: MarginSide::Owed,
            node: 0,
            value: -1.0,
        };
        let setting = "ensemble_size";
        let settings = ReconstructionError::InvalidSettings { setting };
        for (error, code, start) in [
            (lengths, "SCHEMA_INVALID", "snapshot: institutions: "),
            (margin, "SCHEMA_INVALID", "snapshot: institutions: "),
            (settings, "SCHEMA_INVALID", "spec: ensemble_size: "),
        ] {
            let error = of(error);
            assert_eq!(error.code(), code);
            assert!(error.to_string().starts_with(start), "{error}");
        }
        // A chain of three banks, with fewer rounds than its dense network needs.
        let margins = Margins::new(vec![20.0, 15.0, 0.0], vec![1.0, 19.0, 15.0]).unwrap();
        let not_settled = reconstruct_dense(&margins, 1e-9, 1).unwrap_err();
        assert!(
            matches!(not_settled, ReconstructionError::NotConverged { .. }),
            "{not_settled}"
        );
        assert_eq!(of(not_settled).code(), "NO_RESULT");
        let not_read = serde_json::from_str::<u8>("").unwrap_err();
        assert_eq!(ReportError::from(not_read).code(), "NO_RESULT");
    }
}
