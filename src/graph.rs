use thiserror::Error;

#[derive(Debug, Error)]
pub enum GraphError {
    #[error("dimension mismatch: expected {expected}x{expected} liabilities matrix, got {actual}")]
    DimensionMismatch { expected: usize, actual: usize },
    #[error("self-loop liability detected at diagonal index {index}")]
    SelfLiability { index: usize },
    #[error("negative weight detected at ({row}, {col}): {value}")]
    NegativeWeight { row: usize, col: usize, value: f64 },
}

/// Directed weighted interbank obligation graph `G = (V, E, L)`.
/// Convention (Eisenberg & Noe, 2001): `liabilities[i * n + j]` = nominal obligation `i` owes `j`.
/// Solvency contagion travels directly along `i -> j` when debtor `i` fails to pay creditor `j`.
#[derive(Debug, Clone)]
pub struct DirectedObligationGraph {
    pub n: usize,
    pub external_assets: Vec<f64>,
    pub senior_deposits: Vec<f64>,
    pub liabilities: Vec<f64>,
}

impl DirectedObligationGraph {
    pub fn new(
        external_assets: Vec<f64>,
        senior_deposits: Vec<f64>,
        liabilities: Vec<f64>,
    ) -> Result<Self, GraphError> {
        let n = external_assets.len();
        if senior_deposits.len() != n || liabilities.len() != n * n {
            return Err(GraphError::DimensionMismatch {
                expected: n,
                actual: liabilities.len(),
            });
        }
        for i in 0..n {
            for j in 0..n {
                let v = liabilities[i * n + j];
                if v < 0.0 {
                    return Err(GraphError::NegativeWeight {
                        row: i,
                        col: j,
                        value: v,
                    });
                }
                if i == j && v > 0.0 {
                    return Err(GraphError::SelfLiability { index: i });
                }
            }
        }
        Ok(Self {
            n,
            external_assets,
            senior_deposits,
            liabilities,
        })
    }

    #[inline]
    pub fn liability(&self, debtor: usize, creditor: usize) -> f64 {
        self.liabilities[debtor * self.n + creditor]
    }

    /// Total nominal interbank obligation owed by `debtor` (`\bar{p}_i`).
    pub fn total_interbank_liability(&self, debtor: usize) -> f64 {
        let start = debtor * self.n;
        self.liabilities[start..start + self.n].iter().sum()
    }

    /// Total nominal interbank claim owed to `creditor` by all other institutions.
    pub fn total_interbank_asset(&self, creditor: usize) -> f64 {
        (0..self.n).map(|i| self.liability(i, creditor)).sum()
    }

    /// Initial book equity `E_i = a_i + \sum_k L_{ki} - d_i - \sum_j L_{ij}`.
    pub fn initial_equity(&self) -> Vec<f64> {
        (0..self.n)
            .map(|i| {
                self.external_assets[i] + self.total_interbank_asset(i)
                    - self.senior_deposits[i]
                    - self.total_interbank_liability(i)
            })
            .collect()
    }
}
