//! The balance sheets of a system on one date: contract `InstitutionMarginSnapshot` 1.1, and its rules that types cannot express.

use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

const SCHEMA_VERSION: &str = "1.1";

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

impl InstitutionMarginSnapshot {
    /// Checks every rule of the contract and reports the first institution of the file that breaks one.
    pub fn validate(&self) -> Result<(), SnapshotError> {
        self.validate_envelope()?;
        // Only asked whether it holds a code: its iteration order never reaches the result.
        let mut seen = HashSet::with_capacity(self.institutions.len());
        for (index, institution) in self.institutions.iter().enumerate() {
            institution.validate_fields(index)?;
            if !seen.insert(institution.institution_id.as_str()) {
                return Err(SnapshotError::DuplicateInstitution {
                    institution_id: institution.institution_id.clone(),
                });
            }
            institution.validate_holdings()?;
            institution.validate_parts()?;
            self.validate_identity(institution)?;
        }
        Ok(())
    }

    fn validate_envelope(&self) -> Result<(), SnapshotError> {
        let source = &self.source;
        let tolerance = self.identity_tolerance;
        let is_currency =
            self.currency.len() == 3 && self.currency.bytes().all(|b| b.is_ascii_uppercase());
        let is_sha256 = source.sha256.len() == 64
            && source
                .sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if self.schema_version != SCHEMA_VERSION {
            let reason = format!("must be {SCHEMA_VERSION}, and is {}", self.schema_version);
            return Err(SnapshotError::schema("schema_version", reason));
        }
        let rules = [
            (
                is_date(&self.period_date),
                "period_date",
                "must be a date, YYYY-MM-DD",
            ),
            (is_currency, "currency", "must be three capital letters"),
            (self.amount_unit >= 1, "amount_unit", "must be at least 1"),
            (
                tolerance.is_finite() && tolerance >= 0.0,
                "identity_tolerance",
                "must be a number, 0 or more",
            ),
            (!source.name.is_empty(), "source.name", "must not be empty"),
            (
                !source.reference.is_empty(),
                "source.reference",
                "must not be empty",
            ),
            (
                is_date(&source.retrieved_on),
                "source.retrieved_on",
                "must be a date, YYYY-MM-DD",
            ),
            (
                is_sha256,
                "source.sha256",
                "must be 64 lowercase hexadecimal digits",
            ),
            (
                self.institutions.len() >= 2,
                "institutions",
                "must have at least two",
            ),
        ];
        match rules.iter().find(|(holds, ..)| !holds) {
            Some((_, field, reason)) => Err(SnapshotError::schema(*field, *reason)),
            None => Ok(()),
        }
    }

    fn validate_identity(&self, institution: &InstitutionBalance) -> Result<(), SnapshotError> {
        let assets = institution.external_assets + institution.interbank_assets_total;
        let liabilities = institution.external_deposits
            + institution.other_liabilities
            + institution.interbank_liabilities_total;
        let difference = assets - liabilities - institution.equity;
        let size = assets + liabilities + institution.equity.abs();
        if difference.abs() <= self.identity_tolerance + rounding(size) {
            return Ok(());
        }
        Err(SnapshotError::IdentityMismatch {
            institution_id: institution.institution_id.clone(),
            period_date: self.period_date.clone(),
            difference,
        })
    }
}

impl InstitutionBalance {
    fn validate_fields(&self, index: usize) -> Result<(), SnapshotError> {
        if self.institution_id.is_empty() {
            let field = format!("institutions[{index}].institution_id");
            return Err(SnapshotError::schema(field, "must not be empty"));
        }
        let invalid = |field: &str, reason: &str| {
            SnapshotError::schema(
                format!("institutions[{}].{field}", self.institution_id),
                reason,
            )
        };
        if self.institution_group.is_empty() {
            return Err(invalid("institution_group", "must not be empty"));
        }
        for (field, amount) in [
            ("external_assets", self.external_assets),
            ("interbank_assets_total", self.interbank_assets_total),
            ("external_deposits", self.external_deposits),
            ("other_liabilities", self.other_liabilities),
            (
                "interbank_liabilities_total",
                self.interbank_liabilities_total,
            ),
            ("liquid_assets", self.liquid_assets),
            ("sovereign_securities", self.sovereign_securities),
            ("central_bank_securities", self.central_bank_securities),
            ("private_credit", self.private_credit),
            ("public_sector_loans", self.public_sector_loans),
            ("central_bank_reserves", self.central_bank_reserves),
            (
                "foreign_currency_liquid_assets",
                self.foreign_currency_liquid_assets,
            ),
            (
                "foreign_currency_central_bank_reserves",
                self.foreign_currency_central_bank_reserves,
            ),
            ("foreign_currency_deposits", self.foreign_currency_deposits),
            (
                "sovereign_securities_at_cost",
                self.sovereign_securities_at_cost,
            ),
            ("central_bank_puts", self.central_bank_puts),
        ] {
            if !amount.is_finite() || amount < 0.0 {
                return Err(invalid(
                    field,
                    &format!("must be a number, 0 or more, and is {amount}"),
                ));
            }
        }
        if !self.equity.is_finite() {
            return Err(invalid(
                "equity",
                &format!("must be a number, and is {}", self.equity),
            ));
        }
        Ok(())
    }

    fn validate_holdings(&self) -> Result<(), SnapshotError> {
        let holdings = self.liquid_assets
            + self.sovereign_securities
            + self.central_bank_securities
            + self.private_credit
            + self.public_sector_loans;
        if holdings <= self.external_assets + rounding(self.external_assets) {
            return Ok(());
        }
        Err(SnapshotError::HoldingsExceedAssets {
            institution_id: self.institution_id.clone(),
            excess: holdings - self.external_assets,
        })
    }

    /// Rules 5, 6 and 7 of the contract, in that order.
    fn validate_parts(&self) -> Result<(), SnapshotError> {
        let dollar_reserves = self.foreign_currency_central_bank_reserves;
        let dollar_cash = self.foreign_currency_liquid_assets;
        // The dollars at the central bank are in both amounts, and count once.
        let cash = (self.central_bank_reserves - dollar_reserves) + dollar_cash;
        let parts = [
            (
                "foreign_currency_deposits",
                self.foreign_currency_deposits,
                self.external_deposits,
            ),
            (
                "sovereign_securities_at_cost",
                self.sovereign_securities_at_cost,
                self.sovereign_securities,
            ),
            (
                "foreign_currency_central_bank_reserves",
                dollar_reserves,
                self.central_bank_reserves.min(dollar_cash),
            ),
            ("liquid_assets", cash, self.liquid_assets),
        ];
        match parts
            .iter()
            .find(|(_, part, total)| *part > total + rounding(*total))
        {
            Some((field, part, total)) => Err(SnapshotError::PartExceedsTotal {
                institution_id: self.institution_id.clone(),
                field: (*field).to_string(),
                excess: part - total,
            }),
            None => Ok(()),
        }
    }
}

/// What adding a few amounts of this size may lose. Decimals such as 0.01 are not exact in binary, so without it a balance
/// sheet that is off by exactly the tolerance would be rejected.
pub(crate) fn rounding(size: f64) -> f64 {
    8.0 * f64::EPSILON * size
}

/// A day of the calendar written `YYYY-MM-DD`.
pub(crate) fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digits = |from: usize, to: usize| {
        bytes[from..to].iter().try_fold(0_u32, |value, b| {
            b.is_ascii_digit().then(|| value * 10 + u32::from(b - b'0'))
        })
    };
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let (Some(year), Some(month), Some(day)) = (digits(0, 4), digits(5, 7), digits(8, 10)) else {
        return false;
    };
    let is_leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + u32::from(is_leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    (1..=days).contains(&day)
}
