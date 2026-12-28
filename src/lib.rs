pub mod contagion;
pub mod contracts;
pub mod ensemble;
pub mod graph;
mod newton;
pub mod reconstruct;
pub mod snapshot;
mod sparse;
pub mod spec;

/// Compiles and runs the example of the README with `cargo test`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;
