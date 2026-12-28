//! The rules of the snapshot's contract that its types cannot express.

use std::collections::HashSet;

use crate::contracts::{InstitutionBalance, InstitutionMarginSnapshot, SnapshotError};
use crate::reconstruct::Margins;

const SCHEMA_VERSION: &str = "1.1";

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
