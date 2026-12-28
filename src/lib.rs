mod clearing;
pub mod contract;
mod debtrank;
mod groups;
#[cfg(test)]
mod hand_solved;
mod liquidity;
mod outcome;
#[cfg(feature = "python")]
mod python;
pub mod reconstruction;
pub mod report;
mod shocks;
pub mod stress;

/// Compiles and runs the example of the README with `cargo test`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;
