//! A run of the stress test: the shocks, the two channels on every network of the set, and the summary.
//!
//! Withdrawals and funding cuts are not supported yet. No other shock makes a bank sell, so nothing is sold here.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::clearing::Limits;
use crate::contracts::{InstitutionMarginSnapshot, SnapshotError};
use crate::ensemble::{
    Band, ConvergenceSummary, EnsembleNetworkSummary, NetworkFigures, NetworkSampler,
    NetworkSettings, NetworkSummary, ReplicaCounts,
};
use crate::groups::{join_small, Group};
use crate::outcome::{Banks, NetworkOutcome};
use crate::reconstruct::ReconstructionError;
use crate::shocks::losses;
use crate::spec::{Shock, SpecError, StressSpec};

const FEW_NETWORKS: usize = 1_000;
const WIDE_GAP: f64 = 0.25;

/// One of the calculations that follow the shock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Channel {
    Payments,
    DebtRank,
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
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

/// Why one network of the set gave no result. The others are not affected.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum NetworkFailure {
    #[error(transparent)]
    Network(#[from] ReconstructionError),
    #[error(transparent)]
    Channel(#[from] ChannelError),
}

impl NetworkFailure {
    fn is_a_lack_of_convergence(&self) -> bool {
        match self {
            Self::Network(error) => matches!(error, ReconstructionError::NotConverged { .. }),
            Self::Channel(ChannelError::NotConverged { .. }) => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum StressError {
    #[error(transparent)]
    Snapshot(#[from] SnapshotError),
    #[error(transparent)]
    Spec(#[from] SpecError),
    #[error("{shock} is not supported yet")]
    NotSupportedYet { shock: &'static str },
    #[error(transparent)]
    Reconstruction(#[from] ReconstructionError),
    #[error("no network gave a result. The first error was in network {replica}: {source}")]
    NoNetwork {
        replica: usize,
        source: NetworkFailure,
    },
}

/// A run that is ready: everything that can be wrong with it was already checked.
#[derive(Debug)]
pub struct StressRun {
    sampler: NetworkSampler,
    banks: Banks,
    groups: Vec<Group>,
    limits: Limits,
    has_wide_gap: bool,
}

impl StressRun {
    /// # Errors
    ///
    /// The first thing that is wrong with the balance sheets or with the run, and [`StressError::NotSupportedYet`] if a shock
    /// takes out cash.
    pub fn new(
        snapshot: &InstitutionMarginSnapshot,
        spec: &StressSpec,
    ) -> Result<Self, StressError> {
        let margins = snapshot.margins()?;
        let amounts = snapshot.institutions.iter();
        let everything: f64 = amounts
            .map(|i| i.external_assets + i.interbank_assets_total + i.equity.abs())
            .sum();
        if !everything.is_finite() {
            let reason = "their amounts are too large to add up";
            return Err(SnapshotError::schema("institutions", reason).into());
        }
        spec.validate()?;
        spec.validate_against(snapshot)?;
        let takes_cash = |shock: &&Shock| {
            matches!(
                shock,
                Shock::DepositWithdrawal { .. } | Shock::InterbankFundingCut { .. }
            )
        };
        if let Some(shock) = spec.shocks.iter().find(takes_cash) {
            let shock = shock.name();
            return Err(StressError::NotSupportedYet { shock });
        }
        let settings = NetworkSettings {
            seed: spec.seed,
            ensemble_size: spec.ensemble_size,
            method: spec.network,
            tolerance: spec.tolerance,
            max_iterations: spec.max_iterations,
        };
        let losses = losses(snapshot, &spec.shocks);
        let sum = |amounts: &[f64]| amounts.iter().sum::<f64>();
        let (borrowed, lent) = (sum(margins.owed()), sum(margins.lent()));
        let institutions = snapshot.institutions.iter();
        Ok(Self {
            sampler: NetworkSampler::new(&margins, settings)?,
            banks: Banks::new(snapshot, &losses, spec.other_liabilities_rank),
            groups: join_small(
                institutions.map(|i| (i.institution_group.as_str(), i.equity > 0.0)),
            ),
            // If nobody borrowed, any loan is a gap.
            has_wide_gap: (lent - borrowed).abs() > WIDE_GAP * borrowed,
            limits: Limits {
                tolerance: spec.tolerance,
                max_iterations: spec.max_iterations,
            },
        })
    }

    /// Draws the networks, runs both channels on each one and summarizes. The same bits with any number of threads.
    ///
    /// # Errors
    ///
    /// [`StressError::NoNetwork`] if every network failed.
    pub fn run(&self) -> Result<StressSummary, StressError> {
        let results = self.sampler.run(|_, network| {
            let outcome = self.banks.outcome(network, self.limits)?;
            Ok((NetworkFigures::of(network), outcome))
        });
        let results = results.into_iter().map(|result| match result {
            Ok(result) => result,
            Err(error) => Err(NetworkFailure::Network(error.source)),
        });
        self.summarize(results.collect())
    }

    /// Everything is added up here, in the order of the networks and in one thread.
    fn summarize(
        &self,
        results: Vec<Result<(NetworkFigures, NetworkOutcome), NetworkFailure>>,
    ) -> Result<StressSummary, StressError> {
        let requested = results.len();
        let (mut figures, mut outcomes, mut failures) = (Vec::new(), Vec::new(), Vec::new());
        for (replica, result) in results.into_iter().enumerate() {
            match result {
                Ok((network, outcome)) => {
                    figures.push(Ok(network));
                    outcomes.push(outcome);
                }
                Err(failure) => failures.push((replica, failure)),
            }
        }
        let no_network = || {
            let (replica, source) = failures[0].clone();
            StressError::NoNetwork { replica, source }
        };
        let networks = EnsembleNetworkSummary::of(&figures).map_err(|_| no_network())?;
        let unconverged = failures
            .iter()
            .filter(|(_, f)| f.is_a_lack_of_convergence());
        let convergence = StressConvergence {
            networks: ConvergenceSummary {
                unconverged_replicas: unconverged.count(),
                ..networks.convergence
            },
            max_residual: outcomes.iter().map(|o| o.max_residual).fold(0.0, f64::max),
        };
        let replicas = ReplicaCounts {
            requested,
            completed: outcomes.len(),
            failed: failures.len(),
        };
        let everyone: Vec<usize> = (0..self.banks.equity.len()).collect();
        let had_no_equity = |bank: &&usize| self.banks.equity[**bank] <= 0.0;
        let direct = DirectSummary {
            insolvent_before_shock: everyone.iter().filter(had_no_equity).count(),
            initial_loss_ratio: self.initial_loss_ratio(&everyone),
        };
        let count = |outcome: &NetworkOutcome| -> usize {
            outcome
                .defaults
                .iter()
                .filter(|defaults| **defaults)
                .count()
        };
        let any = outcomes.iter().filter(|outcome| count(outcome) > 0).count();
        let contagion = ContagionSummary {
            debtrank_ratio: self.network_loss_band(&outcomes, &everyone),
            defaults: band(&outcomes, |outcome| count(outcome) as f64),
            any_default_share: any as f64 / outcomes.len() as f64,
            unpaid_interbank_ratio: band(&outcomes, |outcome| outcome.unpaid_interbank_ratio),
        };
        Ok(StressSummary {
            flags: flags(&replicas, self.has_wide_gap, &direct, &convergence),
            groups: self
                .groups
                .iter()
                .map(|group| self.summarize_group(group, &outcomes))
                .collect(),
            replicas,
            network: networks.network,
            direct,
            liquidity: LiquiditySummary::nothing_sold(),
            contagion,
            convergence,
        })
    }

    fn summarize_group(&self, group: &Group, outcomes: &[NetworkOutcome]) -> GroupSummary {
        let members = &group.members;
        let defaults = |outcome: &NetworkOutcome| {
            let defaults = members.iter().filter(|bank| outcome.defaults[**bank]);
            defaults.count() as f64
        };
        GroupSummary {
            institution_group: group.name.clone(),
            institutions: members.len(),
            initial_loss_ratio: self.initial_loss_ratio(members),
            fire_sale_loss_ratio: NOTHING,
            debtrank_ratio: self.network_loss_band(outcomes, members),
            defaults: band(outcomes, defaults),
        }
    }

    fn initial_loss_ratio(&self, banks: &[usize]) -> f64 {
        let loss = |bank: usize| self.banks.initial_damage[bank] * self.banks.equity[bank];
        self.over_equity(banks, loss)
    }

    fn network_loss_band(&self, outcomes: &[NetworkOutcome], banks: &[usize]) -> Band {
        band(outcomes, |outcome| {
            self.over_equity(banks, |bank| outcome.network_loss[bank])
        })
    }

    /// A loss of some banks over the equity of those that had it. It is 0 if none did.
    fn over_equity(&self, banks: &[usize], loss: impl Fn(usize) -> f64) -> f64 {
        let (mut lost, mut equity) = (0.0, 0.0);
        for bank in banks.iter().filter(|bank| self.banks.equity[**bank] > 0.0) {
            lost += loss(*bank);
            equity += self.banks.equity[*bank];
        }
        if equity > 0.0 {
            lost / equity
        } else {
            0.0
        }
    }
}

const NOTHING: Band = Band {
    p02_5: 0.0,
    median: 0.0,
    p97_5: 0.0,
};

/// There is at least one outcome and every value is finite: `summarize` stops before without them.
fn band(outcomes: &[NetworkOutcome], value: impl Fn(&NetworkOutcome) -> f64) -> Band {
    let values: Vec<f64> = outcomes.iter().map(value).collect();
    Band::of(&values).unwrap_or(NOTHING)
}

fn flags(
    replicas: &ReplicaCounts,
    has_wide_gap: bool,
    direct: &DirectSummary,
    convergence: &StressConvergence,
) -> Vec<Flag> {
    let networks = &convergence.networks;
    [
        (replicas.requested < FEW_NETWORKS, Flag::EnsembleBelow1000),
        (has_wide_gap, Flag::InterbankGapAbove25Percent),
        (networks.unconverged_replicas > 0, Flag::UnconvergedReplicas),
        (replicas.failed > 0, Flag::FailedReplicas),
        (
            direct.insolvent_before_shock > 0,
            Flag::InsolventBeforeShock,
        ),
        (
            networks.institutions_below_floor > 0,
            Flag::InstitutionsBelowFloor,
        ),
    ]
    .into_iter()
    .filter_map(|(is_on, flag)| is_on.then_some(flag))
    .collect()
}

/// The result of a run: the `EnsembleContagionSummary` 1.1 without its envelope, which belongs to whoever has the file.
///
/// The bands are over the networks that gave a result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct StressSummary {
    pub replicas: ReplicaCounts,
    pub network: NetworkSummary,
    pub direct: DirectSummary,
    pub liquidity: LiquiditySummary,
    pub contagion: ContagionSummary,
    pub groups: Vec<GroupSummary>,
    pub convergence: StressConvergence,
    pub flags: Vec<Flag>,
}

/// What does not depend on the network. The losses are over the equity of the banks that had it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DirectSummary {
    pub insolvent_before_shock: usize,
    pub initial_loss_ratio: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LiquiditySummary {
    pub fire_sale_loss_ratio: Band,
    pub fire_sale_loss_ratio_at_book: Band,
    pub fraction_sold: Band,
    pub price_change: Band,
    pub puts_exercised_ratio: Band,
    pub institutions_short_of_cash: Band,
    pub funding_cut_unpaid_ratio: Band,
}

impl LiquiditySummary {
    fn nothing_sold() -> Self {
        Self {
            fire_sale_loss_ratio: NOTHING,
            fire_sale_loss_ratio_at_book: NOTHING,
            fraction_sold: NOTHING,
            price_change: NOTHING,
            puts_exercised_ratio: NOTHING,
            institutions_short_of_cash: NOTHING,
            funding_cut_unpaid_ratio: NOTHING,
        }
    }
}

/// What the network adds. Banks that already could not pay are not counted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ContagionSummary {
    pub debtrank_ratio: Band,
    /// Banks that cannot pay everything they owe, by more than the tolerance of the run. The looser it is, the more a bank may
    /// leave unpaid without being one.
    pub defaults: Band,
    /// The share of the networks where at least one bank defaults.
    pub any_default_share: f64,
    /// Over what the banks owe in the interbank market. The debts of the external node are not there: it always pays.
    pub unpaid_interbank_ratio: Band,
}

/// A group of institutions, over its own equity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GroupSummary {
    pub institution_group: String,
    pub institutions: usize,
    pub initial_loss_ratio: f64,
    pub fire_sale_loss_ratio: Band,
    pub debtrank_ratio: Band,
    pub defaults: Band,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct StressConvergence {
    #[serde(flatten)]
    pub networks: ConvergenceSummary,
    /// The largest error of a bank in the payments and in DebtRank, as a share of its own amount. It is how far each one is
    /// from its own equation, and not from the exact answer.
    pub max_residual: f64,
}

/// Something that makes the result weaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Flag {
    #[serde(rename = "ensemble_below_1000")]
    EnsembleBelow1000,
    /// In either direction.
    #[serde(rename = "interbank_gap_above_25_percent")]
    InterbankGapAbove25Percent,
    UnconvergedReplicas,
    FailedReplicas,
    InsolventBeforeShock,
    InstitutionsBelowFloor,
}
