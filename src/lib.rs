pub mod contagion;
pub mod contract;
#[cfg(test)]
mod hand_solved;
#[cfg(feature = "python")]
mod python;
pub mod reconstruction;
pub mod report;

/// Compiles and runs the example of the README with `cargo test`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;
