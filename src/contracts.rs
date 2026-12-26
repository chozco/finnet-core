use serde::{Deserialize, Serialize};

/// Balance sheet node for institution `i` at a specific snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BankNode {
    pub id: String,
    pub group: String,
    pub external_assets: f64,
    pub external_deposits: f64,
    pub interbank_assets_total: f64,
    pub interbank_liabilities_total: f64,
    pub equity: f64,
}

/// Exogenous stress shock applied to external assets or deposits.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeShock {
    pub node_index: usize,
    pub external_asset_loss: f64,
}

/// Versioned cross-repo specification for a deterministic stress test run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StressSpec {
    pub schema_version: String,
    pub snapshot_date: String,
    pub seed: u64,
    pub ensemble_size: usize,
    pub target_density: Option<f64>,
    pub max_iterations: usize,
    pub tolerance: f64,
    pub shocks: Vec<NodeShock>,
}

/// Per-run systemic outcome under both Eisenberg-Noe and DebtRank.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContagionOutcome {
    pub clearing_payments: Vec<f64>,
    pub defaulted_count: usize,
    pub total_shortfall: f64,
    pub debtrank_stress: Vec<f64>,
    pub system_debtrank_loss_ratio: f64,
}
