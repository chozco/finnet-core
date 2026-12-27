use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Why a snapshot was rejected. [`SnapshotError::code`] gives the code of the contract.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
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
        "{institution_id}: its liquid assets, securities and credit exceed its external assets by {excess}"
    )]
    HoldingsExceedAssets { institution_id: String, excess: f64 },
    #[error("{institution_id}: {field} does not fit with the total that contains it, by {excess}")]
    PartExceedsTotal {
        institution_id: String,
        field: String,
        excess: f64,
    },
    #[error("{institution_id} appears more than once")]
    DuplicateInstitution { institution_id: String },
}

impl SnapshotError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::SchemaInvalid { .. } => "SCHEMA_INVALID",
            Self::IdentityMismatch { .. } => "IDENTITY_MISMATCH",
            Self::HoldingsExceedAssets { .. } => "HOLDINGS_EXCEED_ASSETS",
            Self::PartExceedsTotal { .. } => "PART_EXCEEDS_TOTAL",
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

/// The balance sheets of every institution of a system on one date. Contract 1.1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstitutionMarginSnapshot {
    pub schema_version: String,
    /// `YYYY-MM-DD`.
    pub period_date: String,
    pub currency: String,
    /// How many units of `currency` a 1 stands for.
    #[serde(deserialize_with = "whole_number")]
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
    /// Everything that is not an interbank loan. It includes the holdings and the credit below.
    pub external_assets: f64,
    pub interbank_assets_total: f64,
    pub external_deposits: f64,
    pub other_liabilities: f64,
    pub interbank_liabilities_total: f64,
    /// The only amount that may be negative.
    pub equity: f64,
    /// Cash and accounts at the central bank, in every currency.
    pub liquid_assets: f64,
    pub sovereign_securities: f64,
    pub central_bank_securities: f64,
    pub private_credit: f64,
    pub public_sector_loans: f64,
    /// Part of `liquid_assets`, in every currency.
    pub central_bank_reserves: f64,
    /// Part of `liquid_assets`.
    pub foreign_currency_liquid_assets: f64,
    /// Part of `central_bank_reserves` and of `foreign_currency_liquid_assets`.
    pub foreign_currency_central_bank_reserves: f64,
    /// Part of `external_deposits`.
    pub foreign_currency_deposits: f64,
    /// Part of `sovereign_securities`: the ones that are not at market value.
    pub sovereign_securities_at_cost: f64,
    /// What the central bank has to buy if asked. It may exceed `sovereign_securities`.
    pub central_bank_puts: f64,
}

impl InstitutionMarginSnapshot {
    /// Reads a snapshot and validates it: what comes back meets every rule of the contract.
    pub fn from_json(text: &str) -> Result<Self, SnapshotError> {
        let document: Value = serde_json::from_str(text)
            .map_err(|error| SnapshotError::schema("document", error.to_string()))?;
        require_objects(&document)?;
        // From the text and not from `document`, which keeps only the last value of a repeated field.
        let snapshot: Self = serde_json::from_str(text).map_err(|error| {
            let field = blamed_field(text, &error);
            let owner = blamed_object(&document, &error.to_string());
            SnapshotError::schema(owner + &field, error.to_string())
        })?;
        snapshot.validate()?;
        Ok(snapshot)
    }
}

/// serde also fills a struct from a list, by position. The contract only accepts objects.
fn require_objects(document: &Value) -> Result<(), SnapshotError> {
    let must_be_object = |value: &Value, field: String| match value {
        Value::Array(_) => Err(SnapshotError::schema(
            field,
            "must be an object, not a list",
        )),
        _ => Ok(()),
    };
    must_be_object(document, "document".into())?;
    must_be_object(&document["source"], "source".into())?;
    for (index, institution) in institutions(document).enumerate() {
        must_be_object(institution, format!("institutions[{index}]"))?;
    }
    Ok(())
}

fn institutions(document: &Value) -> impl Iterator<Item = &Value> {
    document["institutions"].as_array().into_iter().flatten()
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
    let lines_before = error.line().saturating_sub(1);
    let line_start: usize = text
        .split_inclusive('\n')
        .take(lines_before)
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

/// Where the field is: `source.`, `institutions[2].` or nothing. It is the first object that fails alone with the same
/// message.
fn blamed_object(document: &Value, message: &str) -> String {
    let fails = |error: Option<serde_json::Error>| {
        error.is_some_and(|error| message.starts_with(&error.to_string()))
    };
    if fails(SnapshotSource::deserialize(&document["source"]).err()) {
        return "source.".into();
    }
    institutions(document)
        .position(|institution| fails(InstitutionBalance::deserialize(institution).err()))
        .map_or_else(String::new, |index| format!("institutions[{index}]."))
}

/// For JSON Schema an integer may be written `1000.0`.
fn whole_number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    let number = serde_json::Number::deserialize(deserializer)?;
    let from_decimal = || {
        let value = number.as_f64()?;
        // Up to 2^53 every whole number is exact.
        let is_whole = value.fract() == 0.0 && (0.0..=9_007_199_254_740_992.0).contains(&value);
        is_whole.then_some(value as u64)
    };
    number.as_u64().or_else(from_decimal).ok_or_else(|| {
        serde::de::Error::custom(format!("{number} is not a whole number, 0 or more"))
    })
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
