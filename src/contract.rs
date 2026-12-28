//! What goes in and what comes out: the three contracts of the engine, with their rules. It uses nothing else of the crate.
//!
//! No field of a run has a default. One that is missing is an error, even if it may be `null`: a value that nobody wrote would
//! pass for a decision.

mod snapshot;
mod spec;
mod summary;

pub(crate) use snapshot::rounding;
pub use snapshot::{InstitutionBalance, InstitutionMarginSnapshot, SnapshotError, SnapshotSource};
pub use spec::{
    DepositCurrency, LiabilitiesRank, LossSize, NetworkMethod, PriceImpact, ReserveRelease, Shock,
    SpecError, StressSpec, Target, MAX_TOLERANCE,
};
pub use summary::{
    Band, ContagionSummary, ConvergenceSummary, DirectSummary, EnsembleContagionSummary, Flag,
    GroupSummary, LiquiditySummary, NetworkSummary, ReplicaCounts, SnapshotReference,
    StressConvergence, StressSummary,
};
