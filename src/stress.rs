//! A run of the stress test: the shocks, the sales and the two channels on every network of the set, and the summary.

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
use crate::spec::{SpecError, StressSpec};

const FEW_NETWORKS: usize = 1_000;
const WIDE_GAP: f64 = 0.25;
/// The most banks of a run. Each network takes 8 bytes for each pair, and running out of memory ends the process without an
/// error.
pub const MAX_INSTITUTIONS: usize = 2_000;
/// The most banks times networks: what is kept of each bank on each network is about 40 bytes.
const MOST_OUTCOMES: usize = 50_000_000;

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
    #[error(transparent)]
    Reconstruction(#[from] ReconstructionError),
    #[error("no network gave a result. The first error was in network {replica}: {source}")]
    NoNetwork {
        replica: usize,
        source: NetworkFailure,
    },
}

/// What the contract accepts and the engine cannot take.
pub(crate) fn check_size(snapshot: &InstitutionMarginSnapshot) -> Result<(), SnapshotError> {
    let error = |reason: &str| Err(SnapshotError::schema("institutions", reason));
    let institutions = &snapshot.institutions;
    if institutions.len() > MAX_INSTITUTIONS {
        return error("are more than the engine can take");
    }
    let amounts = institutions.iter();
    let everything: f64 = amounts
        .map(|i| i.external_assets + i.interbank_assets_total + i.equity.abs())
        .sum();
    if !everything.is_finite() {
        return error("their amounts are too large to add up");
    }
    Ok(())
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
    /// The first thing that is wrong with the balance sheets or with the run.
    pub fn new(
        snapshot: &InstitutionMarginSnapshot,
        spec: &StressSpec,
    ) -> Result<Self, StressError> {
        check_size(snapshot)?;
        let margins = snapshot.margins()?;
        spec.validate()?;
        spec.validate_against(snapshot)?;
        let outcomes = snapshot
            .institutions
            .len()
            .saturating_mul(spec.ensemble_size);
        if outcomes > MOST_OUTCOMES {
            let reason = "is more than the engine can take with these institutions";
            return Err(SpecError::schema("ensemble_size", reason).into());
        }
        let settings = NetworkSettings {
            seed: spec.seed,
            ensemble_size: spec.ensemble_size,
            method: spec.network,
            tolerance: spec.tolerance,
            max_iterations: spec.max_iterations,
        };
        let sum = |amounts: &[f64]| amounts.iter().sum::<f64>();
        let (borrowed, lent) = (sum(margins.owed()), sum(margins.lent()));
        let institutions = snapshot.institutions.iter();
        Ok(Self {
            sampler: NetworkSampler::new(&margins, settings)?,
            banks: Banks::new(snapshot, spec),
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

    /// Draws the networks, runs the three calculations on each one and summarizes. The same bits with any number of threads.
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
        let liquidity = LiquiditySummary {
            fire_sale_loss_ratio: self.loss_band(&outcomes, &everyone, |o| &o.sales_loss),
            fire_sale_loss_ratio_at_book: self
                .loss_band(&outcomes, &everyone, |o| &o.sales_loss_at_book),
            fraction_sold: band(&outcomes, |outcome| outcome.fraction_sold),
            price_change: band(&outcomes, |outcome| outcome.price_change),
            puts_exercised_ratio: band(&outcomes, |outcome| outcome.puts_exercised_ratio),
            institutions_short_of_cash: band(&outcomes, |outcome| count(&outcome.short_of_cash)),
            funding_cut_unpaid_ratio: band(&outcomes, |outcome| outcome.funding_cut_unpaid_ratio),
        };
        let any = |outcome: &&NetworkOutcome| outcome.defaults.contains(&true);
        let any = outcomes.iter().filter(any).count();
        let contagion = ContagionSummary {
            debtrank_ratio: self.loss_band(&outcomes, &everyone, |o| &o.network_loss),
            defaults: band(&outcomes, |outcome| count(&outcome.defaults)),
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
            liquidity,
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
            fire_sale_loss_ratio: self.loss_band(outcomes, members, |o| &o.sales_loss),
            debtrank_ratio: self.loss_band(outcomes, members, |o| &o.network_loss),
            defaults: band(outcomes, defaults),
        }
    }

    fn initial_loss_ratio(&self, banks: &[usize]) -> f64 {
        let loss = |bank: usize| self.banks.initial_damage[bank] * self.banks.equity[bank];
        self.over_equity(banks, loss)
    }

    /// One of the losses of some banks, on every network.
    fn loss_band(
        &self,
        outcomes: &[NetworkOutcome],
        banks: &[usize],
        loss: impl Fn(&NetworkOutcome) -> &[f64],
    ) -> Band {
        band(outcomes, |outcome| {
            self.over_equity(banks, |bank| loss(outcome)[bank])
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
            // Rounding may leave it a hair above, and the contract does not accept it.
            (lost / equity).min(1.0)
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

fn count(banks: &[bool]) -> f64 {
    banks.iter().filter(|bank| **bank).count() as f64
}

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

/// How the banks got the cash that they had to pay, and what it cost. Without a cut of interbank funding it is the same on
/// every network.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LiquiditySummary {
    /// What the fall of the price adds to the initial loss. Every security loses, sold or not, except the ones that the
    /// central bank bought.
    pub fire_sale_loss_ratio: Band,
    /// The same, if the securities at cost lose only when they are sold.
    pub fire_sale_loss_ratio_at_book: Band,
    /// Over the public debt before any shock, and so are the puts.
    pub fraction_sold: Band,
    /// Because of the sales, without the haircut. Zero or below.
    pub price_change: Band,
    pub puts_exercised_ratio: Band,
    /// Banks that sold everything and did not get all the cash that they had to pay. It is not a default.
    pub institutions_short_of_cash: Band,
    pub funding_cut_unpaid_ratio: Band,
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
    /// The largest error of a bank in the liquidity, in the payments and in DebtRank, as a share of its own amount. It is how
    /// far each one is from its own equation, and not from the exact answer.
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
