//! Who may owe whom: the networks that meet what each institution owes and is owed. It only uses the contracts.
//!
//! Every matrix has a zero diagonal and one more node than the institutions: the external node, always the last one. It takes the
//! difference between what was borrowed and what was lent.
//!
//! In a set, each network is drawn from its own random stream. The same binary on the same machine gives the same bits with any
//! number of threads.

mod ensemble;
mod newton;
mod ras;
mod sparse;

pub use ensemble::{
    EnsembleNetworkSummary, NetworkFigures, NetworkSampler, NetworkSettings, ReplicaError,
    SummaryError, MAX_ENSEMBLE_SIZE,
};
#[cfg(test)]
pub(crate) use ras::Problem;
pub use ras::{
    reconstruct_dense, MarginSide, Margins, NetworkShape, ReconstructedNetwork,
    ReconstructionError, ReconstructionReport, MARGIN_FLOOR,
};
