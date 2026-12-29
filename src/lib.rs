//! An engine of financial contagion: the networks that may be behind some balance sheets, and what a shock does on each one.
//!
//! Each module uses only the ones before it: [`contract`], what goes in and what comes out; [`reconstruction`], who may owe whom;
//! and [`contagion`], what a shock does. [`report()`] goes the whole way, and it is what the command line and Python call.

pub mod contagion;
pub mod contract;
#[cfg(test)]
mod hand_solved;
#[cfg(feature = "python")]
mod python;
pub mod reconstruction;
mod report;

pub use contagion::StressRun;
pub use contract::{EnsembleContagionSummary, InstitutionMarginSnapshot, StressSpec};
pub use report::{report, ReportError};

/// Compiles and runs the example of the README with `cargo test`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;
