//! The dense network that meets every institution's totals, or the reason why there is none.
//!
//! The matrix has a zero diagonal and one more node than the institutions: the external node, always the last one. It
//! takes the difference between what was borrowed and what was lent.

use std::fmt;

use thiserror::Error;

/// The loosest tolerance accepted, the one the `StressSpec` contract allows.
const MAX_TOLERANCE: f64 = 1e-3;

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

/// How well a matrix meets its totals. The errors are a fraction of `total`, measured on the finished matrix.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ReconstructionReport {
    pub max_row_error: f64,
    pub max_column_error: f64,
    /// Rounds of RAS. 0 when the only possible network was written directly.
    pub iterations: usize,
    /// Everything owed in the network, with the external node.
    pub total: f64,
    /// (lent - borrowed) / borrowed. `None` if nobody borrowed.
    pub interbank_gap_ratio: Option<f64>,
}

/// A network that meets its totals within the tolerance asked for. Only this module builds one.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ReconstructedNetwork {
    /// The institutions and the external node.
    pub size: usize,
    /// Row-major: `liabilities[i * size + j]` is what `i` owes `j`.
    pub liabilities: Vec<f64>,
    pub report: ReconstructionReport,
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
/// [`ReconstructionError::Infeasible`] if an institution would have to lend to itself, and
/// [`ReconstructionError::NotConverged`], without the matrix, if `max_iterations` were not enough to reach `tolerance`.
pub fn reconstruct_dense(
    margins: &Margins,
    tolerance: f64,
    max_iterations: usize,
) -> Result<ReconstructedNetwork, ReconstructionError> {
    if !(tolerance > 0.0 && tolerance <= MAX_TOLERANCE) {
        return Err(ReconstructionError::InvalidSettings {
            setting: "tolerance",
        });
    }
    if max_iterations == 0 {
        return Err(ReconstructionError::InvalidSettings {
            setting: "max_iterations",
        });
    }
    let problem = Problem::with_external_node(margins);
    let size = problem.owed.len();
    if problem.total == 0.0 {
        return Ok(problem.network(vec![0.0; size * size], 0));
    }

    let node = problem.largest_node();
    let (owed, lent, total) = (problem.owed[node], problem.lent[node], problem.total);
    if owed + lent > total * (1.0 + tolerance) {
        return Err(ReconstructionError::Infeasible {
            node,
            owed,
            lent,
            total,
        });
    }
    // At the limit there is only one network, and RAS never gets there. Below it, this one misses its totals.
    let network = problem.network(problem.only_solution(node), 0);
    if network.report.meets(tolerance) {
        return Ok(network);
    }
    problem.ras(tolerance, max_iterations)
}

impl ReconstructionReport {
    /// False for a NaN, so a matrix that broke down never passes.
    fn meets(&self, tolerance: f64) -> bool {
        self.max_row_error <= tolerance && self.max_column_error <= tolerance
    }
}

/// The totals with the external node in, so that both sides add up to `total`.
struct Problem {
    owed: Vec<f64>,
    lent: Vec<f64>,
    total: f64,
    interbank_gap_ratio: Option<f64>,
}

impl Problem {
    fn with_external_node(margins: &Margins) -> Self {
        let borrowed: f64 = margins.owed.iter().sum();
        let lent: f64 = margins.lent.iter().sum();
        let with = |side: &[f64], external: f64| [side, &[external]].concat();
        Self {
            owed: with(&margins.owed, (lent - borrowed).max(0.0)),
            lent: with(&margins.lent, (borrowed - lent).max(0.0)),
            // The sum of an empty list is -0.0.
            total: borrowed.max(lent) + 0.0,
            interbank_gap_ratio: (borrowed > 0.0).then_some((lent - borrowed) / borrowed),
        }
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

    /// When `hub` owes and is owed the whole total, every debt has it on one side.
    fn only_solution(&self, hub: usize) -> Vec<f64> {
        let size = self.owed.len();
        let mut matrix = vec![0.0; size * size];
        for node in (0..size).filter(|node| *node != hub) {
            matrix[hub * size + node] = self.lent[node];
            matrix[node * size + hub] = self.owed[node];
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
            let report = self.measure(&matrix, iterations);
            if report.meets(tolerance) {
                return Ok(ReconstructedNetwork {
                    size,
                    liabilities: matrix,
                    report,
                });
            }
            if iterations == max_iterations {
                return Err(ReconstructionError::NotConverged { report });
            }
        }
    }

    fn network(&self, liabilities: Vec<f64>, iterations: usize) -> ReconstructedNetwork {
        ReconstructedNetwork {
            size: self.owed.len(),
            report: self.measure(&liabilities, iterations),
            liabilities,
        }
    }

    fn measure(&self, matrix: &[f64], iterations: usize) -> ReconstructionReport {
        let size = self.owed.len();
        let rows: Vec<f64> = matrix
            .chunks_exact(size)
            .map(|row| row.iter().sum())
            .collect();
        ReconstructionReport {
            max_row_error: self.largest_gap(&rows, &self.owed),
            max_column_error: self.largest_gap(&column_sums(matrix, size), &self.lent),
            iterations,
            total: self.total,
            interbank_gap_ratio: self.interbank_gap_ratio,
        }
    }

    /// As a fraction of the total. A NaN stays: `f64::max` would drop it and report a perfect matrix.
    fn largest_gap(&self, sums: &[f64], totals: &[f64]) -> f64 {
        if self.total == 0.0 {
            return 0.0;
        }
        sums.iter()
            .zip(totals)
            .fold(0.0, |largest: f64, (sum, total)| {
                let gap = (sum - total).abs() / self.total;
                if gap.is_nan() || gap > largest {
                    gap
                } else {
                    largest
                }
            })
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
