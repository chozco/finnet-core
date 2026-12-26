pub mod contagion;
pub mod contracts;
pub mod graph;
pub mod reconstruct;
pub mod snapshot;

/// Compiles and runs the example of the README with `cargo test`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;
