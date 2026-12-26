use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Why a snapshot was rejected. [`SnapshotError::code`] gives the code of the contract.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SnapshotError {
    #[error("{field}: {reason}")]
    SchemaInvalid { field: String, reason: String },
    #[error("{institution_id} on {period_date}: assets and liabilities differ by {difference}")]
    IdentityMismatch {
        institution_id: String,
        period_date: String,
        difference: f64,
    },
    #[error(
        "{institution_id}: its liquid assets and securities exceed its external assets by {excess}"
    )]
    HoldingsExceedAssets { institution_id: String, excess: f64 },
    #[error("{institution_id} appears more than once")]
    DuplicateInstitution { institution_id: String },
}

impl SnapshotError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::SchemaInvalid { .. } => "SCHEMA_INVALID",
            Self::IdentityMismatch { .. } => "IDENTITY_MISMATCH",
            Self::HoldingsExceedAssets { .. } => "HOLDINGS_EXCEED_ASSETS",
            Self::DuplicateInstitution { .. } => "DUPLICATE_INSTITUTION",
        }
    }

    pub(crate) fn schema(field: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::SchemaInvalid {
            field: field.into(),
            reason: reason.into(),
        }
    }
}

/// The balance sheets of every institution of a system on one date. Contract 1.0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstitutionMarginSnapshot {
    pub schema_version: String,
    /// `YYYY-MM-DD`.
    pub period_date: String,
    pub currency: String,
    /// How many units of `currency` a 1 stands for.
    pub amount_unit: u64,
    /// How far a balance sheet may be from adding up, in the unit of the file.
    pub identity_tolerance: f64,
    pub source: SnapshotSource,
    pub institutions: Vec<InstitutionBalance>,
}

/// Where the snapshot comes from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotSource {
    pub name: String,
    pub reference: String,
    /// `YYYY-MM-DD`.
    pub retrieved_on: String,
    pub sha256: String,
}

/// The balance sheet of one institution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstitutionBalance {
    pub institution_id: String,
    pub institution_group: String,
    /// Everything that is not an interbank loan. It includes the three holdings below.
    pub external_assets: f64,
    pub interbank_assets_total: f64,
    pub external_deposits: f64,
    pub other_liabilities: f64,
    pub interbank_liabilities_total: f64,
    /// The only amount that may be negative.
    pub equity: f64,
    pub liquid_assets: f64,
    pub sovereign_securities: f64,
    pub central_bank_securities: f64,
}

impl InstitutionMarginSnapshot {
    /// Reads a snapshot and validates it: what comes back meets every rule of the contract.
    pub fn from_json(text: &str) -> Result<Self, SnapshotError> {
        require_objects(text)?;
        let snapshot: Self = serde_json::from_str(text).map_err(|error| {
            SnapshotError::schema(blamed_field(text, &error), error.to_string())
        })?;
        snapshot.validate()?;
        Ok(snapshot)
    }
}

/// serde also fills a struct from a list, by position. The contract only accepts objects.
fn require_objects(text: &str) -> Result<(), SnapshotError> {
    let document: Value = serde_json::from_str(text)
        .map_err(|error| SnapshotError::schema("document", error.to_string()))?;
    let must_be_object = |value: &Value, field: String| match value {
        Value::Array(_) => Err(SnapshotError::schema(
            field,
            "must be an object, not a list",
        )),
        _ => Ok(()),
    };
    must_be_object(&document, "document".into())?;
    must_be_object(&document["source"], "source".into())?;
    for (index, institution) in document["institutions"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        must_be_object(institution, format!("institutions[{index}]"))?;
    }
    Ok(())
}

/// serde names the field it misses, repeats or does not know. For a wrong type it gives only the position, and the
/// field is the last key before it.
fn blamed_field(text: &str, error: &serde_json::Error) -> String {
    let message = error.to_string();
    let named = ["missing field `", "unknown field `", "duplicate field `"]
        .iter()
        .find_map(|start| message.strip_prefix(start)?.split('`').next());
    if let Some(field) = named {
        return field.to_string();
    }
    let line_start: usize = text
        .split_inclusive('\n')
        .take(error.line() - 1)
        .map(str::len)
        .sum();
    let before = text.get(..line_start + error.column()).unwrap_or(text);
    before
        .match_indices(':')
        .rev()
        .find_map(|(colon, _)| {
            before[..colon]
                .trim_end()
                .strip_suffix('"')?
                .rsplit('"')
                .next()
        })
        .unwrap_or("document")
        .to_string()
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
