mod clearing;
pub mod contracts;
mod debtrank;
pub mod ensemble;
mod groups;
#[cfg(test)]
mod hand_solved;
mod liquidity;
mod newton;
mod outcome;
#[cfg(feature = "python")]
mod python;
pub mod reconstruct;
pub mod report;
mod shocks;
pub mod snapshot;
mod sparse;
pub mod spec;
pub mod stress;

/// Compiles and runs the example of the README with `cargo test`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;
