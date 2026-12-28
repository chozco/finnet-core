//! What a shock does to the institutions and to the networks between them: the engines, in their order, and the run that calls them.

mod clearing;
mod debtrank;
mod groups;
mod liquidity;
mod outcome;
mod runner;
mod shocks;

use std::fmt;

use thiserror::Error;

#[cfg(test)]
pub(crate) use clearing::{Books, Limits};
pub(crate) use runner::check_size;
pub use runner::{NetworkFailure, StressError, StressRun, MAX_INSTITUTIONS};

/// One of the calculations that follow the shock, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Channel {
    Liquidity,
    Payments,
    DebtRank,
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Liquidity => "the liquidity",
            Self::Payments => "the payments",
            Self::DebtRank => "DebtRank",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum ChannelError {
    #[error(
        "{channel} did not settle after {iterations} iterations: a bank was off by {residual}"
    )]
    NotConverged {
        channel: Channel,
        iterations: usize,
        /// The largest error of a bank, as a share of its own amount.
        residual: f64,
    },
}
