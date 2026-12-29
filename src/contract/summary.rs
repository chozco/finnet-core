//! What comes out of a run: contract `EnsembleContagionSummary` 1.1.

use serde::{Deserialize, Serialize};

use super::spec::StressSpec;

/// The `EnsembleContagionSummary` 1.1: the result of a run, with what is needed to repeat it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct EnsembleContagionSummary {
    pub schema_version: &'static str,
    /// The version of this crate.
    pub engine_version: &'static str,
    pub debtrank_version: &'static str,
    pub snapshot: SnapshotReference,
    pub spec: StressSpec,
    #[serde(flatten)]
    pub result: StressSummary,
}

/// Which balance sheets were used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SnapshotReference {
    /// `YYYY-MM-DD`.
    pub period_date: String,
    /// The fingerprint of the bytes as they came.
    pub sha256: String,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ReplicaCounts {
    pub requested: usize,
    pub completed: usize,
    pub failed: usize,
}

/// The bands are over the networks that came out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NetworkSummary {
    pub active_institutions: usize,
    pub density: Band,
    pub reciprocity: Band,
    pub replicas_at_minimum_density: usize,
    pub interbank_gap_ratio: Option<f64>,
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

/// The errors are the largest of the networks that came out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ConvergenceSummary {
    /// Networks that failed because the steps were not enough.
    pub unconverged_replicas: usize,
    pub max_error_vs_total: f64,
    pub max_error_vs_own_margin: f64,
    pub institutions_below_floor: usize,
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

/// The middle of some values, and the range that leaves out 2.5 % of them on each side.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub p02_5: f64,
    pub median: f64,
    pub p97_5: f64,
}

impl Band {
    /// Interpolates between the two nearest values, as NumPy does by default. `None` if there are no values or one of them is
    /// not finite.
    pub fn of(values: &[f64]) -> Option<Self> {
        if values.is_empty() || values.iter().any(|value| !value.is_finite()) {
            return None;
        }
        let mut sorted = values.to_vec();
        sorted.sort_by(f64::total_cmp);
        let at = |share: f64| {
            let position = share * (sorted.len() - 1) as f64;
            let (low, high) = (position.floor(), position.ceil());
            let (below, above) = (sorted[low as usize], sorted[high as usize]);
            below + (above - below) * (position - low)
        };
        Some(Self {
            p02_5: at(0.025),
            median: at(0.5),
            p97_5: at(0.975),
        })
    }
}
