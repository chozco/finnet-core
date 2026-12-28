//! The dense network that meets every institution's totals, or the reason why there is none.
//!
//! The matrix has a zero diagonal and one more node than the institutions: the external node, always the last one. It
//! takes the difference between what was borrowed and what was lent.

use std::fmt;

use thiserror::Error;

use crate::contract::{
    InstitutionBalance, InstitutionMarginSnapshot, SnapshotError, MAX_TOLERANCE,
};

/// An error that is always accepted, as a share of the network's total. Below it, an amount is only rounding.
pub const MARGIN_FLOOR: f64 = 1e-12;

/// What is left of an amount after subtracting, as a share of the total, when it is only rounding.
pub(crate) const CRUMB: f64 = 1e-14;

/// Which of the two lists of totals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarginSide {
    Owed,
    Lent,
}

impl fmt::Display for MarginSide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Owed => "owed",
            Self::Lent => "lent",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum ReconstructionError {
    #[error(
        "{owed} totals owed and {lent} totals lent: there must be one of each per institution"
    )]
    LengthMismatch { owed: usize, lent: usize },
    #[error("the total {side} by node {node} is {value}: it must be a number, 0 or more, that can be added up")]
    InvalidMargin {
        side: MarginSide,
        node: usize,
        value: f64,
    },
    #[error("{setting} is out of range")]
    InvalidSettings { setting: &'static str },
    #[error("no network is possible: node {node} owes {owed} and is owed {lent}, more than the total of {total}")]
    Infeasible {
        node: usize,
        owed: f64,
        lent: f64,
        total: f64,
    },
    #[error("the network did not meet its totals after {} iterations", .report.iterations)]
    NotConverged { report: ReconstructionReport },
}

/// What each institution owes and is owed in the interbank market. Every value is finite and not negative.
///
/// The `node` of a [`ReconstructionError`] is a position in these lists, the order of the snapshot. The one after the last
/// is the external node.
#[derive(Debug, Clone, PartialEq)]
pub struct Margins {
    owed: Vec<f64>,
    lent: Vec<f64>,
}

impl Margins {
    pub fn new(owed: Vec<f64>, lent: Vec<f64>) -> Result<Self, ReconstructionError> {
        if owed.len() != lent.len() {
            return Err(ReconstructionError::LengthMismatch {
                owed: owed.len(),
                lent: lent.len(),
            });
        }
        Ok(Self {
            owed: checked(owed, MarginSide::Owed)?,
            lent: checked(lent, MarginSide::Lent)?,
        })
    }

    pub fn owed(&self) -> &[f64] {
        &self.owed
    }

    pub fn lent(&self) -> &[f64] {
        &self.lent
    }
}

impl InstitutionMarginSnapshot {
    /// What each institution owes and is owed in the interbank market. It validates first, so a snapshot that does not
    /// add up never reaches a reconstruction.
    pub fn margins(&self) -> Result<Margins, SnapshotError> {
        self.validate()?;
        let side =
            |amount: fn(&InstitutionBalance) -> f64| self.institutions.iter().map(amount).collect();
        Margins::new(
            side(|institution| institution.interbank_liabilities_total),
            side(|institution| institution.interbank_assets_total),
        )
        .map_err(|error| SnapshotError::schema("institutions", error.to_string()))
    }
}

fn checked(mut margins: Vec<f64>, side: MarginSide) -> Result<Vec<f64>, ReconstructionError> {
    let mut sum = 0.0;
    for (node, value) in margins.iter_mut().enumerate() {
        sum += *value;
        if *value < 0.0 || !sum.is_finite() {
            return Err(ReconstructionError::InvalidMargin {
                side,
                node,
                value: *value,
            });
        }
        // Turns -0.0 into 0.0, which is written differently in JSON.
        *value += 0.0;
    }
    Ok(margins)
}

/// How well a matrix meets its totals, measured on the finished matrix.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ReconstructionReport {
    /// The largest error of a row, as a fraction of `total`.
    pub max_row_error: f64,
    /// The largest error of a column, as a fraction of `total`.
    pub max_column_error: f64,
    /// The largest error of a node, as a fraction of what it owes or is owed. Totals below the floor are not counted.
    pub max_error_vs_own_margin: f64,
    /// Institutions that owe or are owed something, and less than [`MARGIN_FLOOR`] of `total`.
    pub institutions_below_floor: usize,
    /// Rounds of RAS. 0 when the only possible network was written directly.
    pub iterations: usize,
    /// Everything owed in the network, with the external node.
    pub total: f64,
    /// (lent - borrowed) / borrowed. `None` if nobody borrowed, or so little that the ratio is not finite.
    pub interbank_gap_ratio: Option<f64>,
}

/// Which banks deal with which. The external node is not a bank: its links are counted apart, so the density is always a
/// share of the pairs of banks.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct NetworkShape {
    /// Banks that owe or are owed at least [`MARGIN_FLOOR`] of the network's total: `n`.
    pub active_institutions: usize,
    /// Debts between two active banks.
    pub links: usize,
    /// Debts between an active bank and the external node.
    pub external_links: usize,
    /// `links / (n (n - 1))`, from 0 to 1. It is 0 with fewer than two active banks.
    pub density: f64,
    /// Share of `links` that have one back. It is 0 if there are none.
    pub reciprocity: f64,
    /// A sparse network that asked for fewer links than its first allocation has. Always false in the dense one.
    pub at_minimum_density: bool,
}

/// A network that meets its totals: no row and no column misses by more than `tolerance` times its own total plus
/// [`MARGIN_FLOOR`] of the network's. Only this module builds one.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ReconstructedNetwork {
    /// The institutions and the external node.
    pub size: usize,
    /// Row-major: `liabilities[i * size + j]` is what `i` owes `j`.
    pub liabilities: Vec<f64>,
    pub report: ReconstructionReport,
    pub shape: NetworkShape,
}

impl ReconstructedNetwork {
    /// The position of the external node, always the last one.
    pub fn external_index(&self) -> usize {
        self.size.saturating_sub(1)
    }
}

/// Builds the dense network of `margins`: every debtor owes every creditor, as evenly as the totals allow.
///
/// # Errors
///
/// [`ReconstructionError::InvalidSettings`] if `tolerance` is not above 0 and up to [`MAX_TOLERANCE`],
/// [`ReconstructionError::Infeasible`] if an institution would have to lend to itself, and
/// [`ReconstructionError::NotConverged`], without the matrix, if `max_iterations` were not enough to reach `tolerance`.
pub fn reconstruct_dense(
    margins: &Margins,
    tolerance: f64,
    max_iterations: usize,
) -> Result<ReconstructedNetwork, ReconstructionError> {
    check_settings(tolerance, max_iterations)?;
    let problem = Problem::with_external_node(margins);
    match problem.at_the_limit(tolerance)? {
        Some(network) => Ok(network),
        None => problem.ras(tolerance, max_iterations),
    }
}

pub(crate) fn check_settings(
    tolerance: f64,
    max_iterations: usize,
) -> Result<(), ReconstructionError> {
    let in_range = |holds: bool, setting: &'static str| {
        holds
            .then_some(())
            .ok_or(ReconstructionError::InvalidSettings { setting })
    };
    in_range(tolerance > 0.0 && tolerance <= MAX_TOLERANCE, "tolerance")?;
    in_range(max_iterations > 0, "max_iterations")
}

/// The totals with the external node in, so that both sides add up to `total`.
#[derive(Debug)]
pub(crate) struct Problem {
    pub(crate) owed: Vec<f64>,
    pub(crate) lent: Vec<f64>,
    pub(crate) total: f64,
    interbank_gap_ratio: Option<f64>,
    /// A smaller amount is not placed in the network. It is still measured.
    smallest_placed: f64,
}

impl Problem {
    pub(crate) fn with_external_node(margins: &Margins) -> Self {
        let borrowed: f64 = margins.owed.iter().sum();
        let lent: f64 = margins.lent.iter().sum();
        let with = |side: &[f64], external: f64| [side, &[external]].concat();
        Self {
            owed: with(&margins.owed, (lent - borrowed).max(0.0)),
            lent: with(&margins.lent, (borrowed - lent).max(0.0)),
            // The sum of an empty list is -0.0.
            total: borrowed.max(lent) + 0.0,
            interbank_gap_ratio: Some((lent - borrowed) / borrowed).filter(|gap| gap.is_finite()),
            smallest_placed: 0.0,
        }
    }

    /// For a network with few links: what is below the floor is not placed, neither a bank nor the gap between both sides.
    /// Rounding alone would create an external node that nobody can serve.
    ///
    /// A bank with almost the whole market may need what those amounts leave room for. Then only what the draw takes for
    /// rounding stays out.
    pub(crate) fn for_a_sparse_network(margins: &Margins) -> Self {
        let problem = Self::placing_from(margins, MARGIN_FLOOR);
        let (borrowed, lent) = problem.placed_sums();
        let node = problem.largest_node();
        if problem.placed(problem.owed[node]) + problem.placed(problem.lent[node])
            > borrowed.max(lent)
        {
            return Self::placing_from(margins, 2.0 * CRUMB);
        }
        problem
    }

    /// Leaves out the amounts below `smallest`, a share of the total, and gives the external node the gap between the rest.
    fn placing_from(margins: &Margins, smallest: f64) -> Self {
        let mut problem = Self::with_external_node(margins);
        problem.smallest_placed = smallest * problem.total;
        let external = margins.owed.len();
        (problem.owed[external], problem.lent[external]) = (0.0, 0.0);
        let (borrowed, lent) = problem.placed_sums();
        problem.owed[external] = problem.placed((lent - borrowed).max(0.0));
        problem.lent[external] = problem.placed((borrowed - lent).max(0.0));
        problem
    }

    /// Everything owed and everything lent, without what is not placed.
    pub(crate) fn placed_sums(&self) -> (f64, f64) {
        let sum = |side: &[f64]| side.iter().map(|amount| self.placed(*amount)).sum();
        (sum(&self.owed), sum(&self.lent))
    }

    /// The amount, or 0 if it is too small to be placed.
    pub(crate) fn placed(&self, amount: f64) -> f64 {
        if amount >= self.smallest_placed {
            amount
        } else {
            0.0
        }
    }

    pub(crate) fn active_institutions(&self) -> usize {
        self.active_banks().count()
    }

    pub(crate) fn active_banks(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.owed.len() - 1)
            .filter(|i| self.is_active(self.owed[*i]) || self.is_active(self.lent[*i]))
    }

    /// The node that owes and is owed the most. No one lends to itself, so if this one fits, there is a network.
    fn largest_node(&self) -> usize {
        let weight = |node: usize| self.owed[node] + self.lent[node];
        (1..self.owed.len()).fold(0, |largest, node| {
            if weight(node) > weight(largest) {
                node
            } else {
                largest
            }
        })
    }

    /// At the limit there is only one network, and no method gets there step by step. Below it, that network misses its
    /// totals and this is `None`; above it, there is none.
    pub(crate) fn at_the_limit(
        &self,
        tolerance: f64,
    ) -> Result<Option<ReconstructedNetwork>, ReconstructionError> {
        let node = self.largest_node();
        if let Ok(network) = self.prove(self.only_solution(node), 0, tolerance) {
            return Ok(Some(network));
        }
        let (owed, lent, total) = (self.owed[node], self.lent[node], self.total);
        if owed + lent > total {
            return Err(ReconstructionError::Infeasible {
                node,
                owed,
                lent,
                total,
            });
        }
        Ok(None)
    }

    /// When `hub` owes and is owed the whole total, every debt has it on one side.
    fn only_solution(&self, hub: usize) -> Vec<f64> {
        let size = self.owed.len();
        let mut matrix = vec![0.0; size * size];
        for node in (0..size).filter(|node| *node != hub) {
            matrix[hub * size + node] = self.placed(self.lent[node]);
            matrix[node * size + hub] = self.placed(self.owed[node]);
        }
        matrix
    }

    /// Scales rows and columns in turn until both meet their totals.
    fn ras(
        &self,
        tolerance: f64,
        max_iterations: usize,
    ) -> Result<ReconstructedNetwork, ReconstructionError> {
        let size = self.owed.len();
        let mut matrix = vec![0.0; size * size];
        for i in 0..size {
            for j in 0..size {
                if i != j && self.owed[i] > 0.0 && self.lent[j] > 0.0 {
                    matrix[i * size + j] = 1.0;
                }
            }
        }
        let mut iterations = 0;
        loop {
            iterations += 1;
            for (row, owed) in matrix.chunks_exact_mut(size).zip(&self.owed) {
                let sum: f64 = row.iter().sum();
                if sum > 0.0 {
                    row.iter_mut().for_each(|amount| *amount *= owed / sum);
                }
            }
            for (sum, (j, lent)) in column_sums(&matrix, size)
                .iter()
                .zip(self.lent.iter().enumerate())
            {
                if *sum > 0.0 {
                    matrix[j..]
                        .iter_mut()
                        .step_by(size)
                        .for_each(|amount| *amount *= lent / sum);
                }
            }
            let (report, meets) = self.measure(&matrix, iterations, tolerance);
            if meets {
                return Ok(self.network(matrix, report));
            }
            if iterations == max_iterations {
                return Err(ReconstructionError::NotConverged { report });
            }
        }
    }

    /// The only way out for a matrix: measured, and back only if every node meets its total.
    pub(crate) fn prove(
        &self,
        liabilities: Vec<f64>,
        iterations: usize,
        tolerance: f64,
    ) -> Result<ReconstructedNetwork, ReconstructionError> {
        let (report, meets) = self.measure(&liabilities, iterations, tolerance);
        if !meets {
            return Err(ReconstructionError::NotConverged { report });
        }
        Ok(self.network(liabilities, report))
    }

    fn network(&self, liabilities: Vec<f64>, report: ReconstructionReport) -> ReconstructedNetwork {
        ReconstructedNetwork {
            size: self.owed.len(),
            shape: self.shape(&liabilities),
            liabilities,
            report,
        }
    }

    fn shape(&self, matrix: &[f64]) -> NetworkShape {
        let size = self.owed.len();
        let external = size - 1;
        let active: Vec<usize> = self.active_banks().collect();
        let owes = |debtor: usize, creditor: usize| matrix[debtor * size + creditor] > 0.0;
        let (mut links, mut returned, mut external_links) = (0, 0, 0);
        for &i in &active {
            external_links += usize::from(owes(i, external)) + usize::from(owes(external, i));
            for &j in active.iter().filter(|j| owes(i, **j)) {
                links += 1;
                returned += usize::from(owes(j, i));
            }
        }
        NetworkShape {
            active_institutions: active.len(),
            links,
            external_links,
            density: share(links, pairs(active.len())),
            reciprocity: share(returned, links),
            at_minimum_density: false,
        }
    }

    fn measure(
        &self,
        matrix: &[f64],
        iterations: usize,
        tolerance: f64,
    ) -> (ReconstructionReport, bool) {
        let size = self.owed.len();
        let sums: Vec<f64> = matrix
            .chunks_exact(size)
            .map(|row| row.iter().sum())
            .collect();
        let rows = self.measure_side(&sums, &self.owed, tolerance);
        let columns = self.measure_side(&column_sums(matrix, size), &self.lent, tolerance);
        let report = ReconstructionReport {
            max_row_error: rows.vs_total,
            max_column_error: columns.vs_total,
            max_error_vs_own_margin: worst(rows.vs_own_margin, columns.vs_own_margin),
            institutions_below_floor: self.institutions_below_floor(),
            iterations,
            total: self.total,
            interbank_gap_ratio: self.interbank_gap_ratio,
        };
        (report, rows.meets && columns.meets)
    }

    fn measure_side(&self, sums: &[f64], totals: &[f64], tolerance: f64) -> SideError {
        let mut side = SideError {
            vs_total: 0.0,
            vs_own_margin: 0.0,
            meets: true,
        };
        for (sum, own) in sums.iter().zip(totals) {
            let error = (sum - own).abs();
            // False for a NaN, so a matrix that broke down never passes.
            side.meets &= error <= tolerance * own + self.floor();
            if self.total > 0.0 {
                side.vs_total = worst(side.vs_total, error / self.total);
            }
            if self.is_active(*own) {
                side.vs_own_margin = worst(side.vs_own_margin, error / own);
            }
        }
        side
    }

    fn floor(&self) -> f64 {
        MARGIN_FLOOR * self.total
    }

    /// Whether an amount is more than rounding.
    fn is_active(&self, amount: f64) -> bool {
        amount > 0.0 && amount >= self.floor()
    }

    fn institutions_below_floor(&self) -> usize {
        let below = |amount: f64| amount > 0.0 && !self.is_active(amount);
        let external = self.owed.len() - 1;
        (0..external)
            .filter(|i| below(self.owed[*i]) || below(self.lent[*i]))
            .count()
    }
}

/// How many debts are possible between `banks` banks.
pub(crate) fn pairs(banks: usize) -> usize {
    banks * banks.saturating_sub(1)
}

fn share(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

struct SideError {
    vs_total: f64,
    vs_own_margin: f64,
    meets: bool,
}

/// The larger of two errors. A NaN stays: `f64::max` would drop it and report a perfect matrix.
fn worst(largest: f64, error: f64) -> f64 {
    if error.is_nan() || error > largest {
        error
    } else {
        largest
    }
}

fn column_sums(matrix: &[f64], size: usize) -> Vec<f64> {
    let mut sums = vec![0.0; size];
    for row in matrix.chunks_exact(size) {
        for (sum, amount) in sums.iter_mut().zip(row) {
            *sum += amount;
        }
    }
    sums
}
