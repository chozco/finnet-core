//! What defines a run of the stress test, apart from the balance sheets: contract `StressSpec` 1.1.
//!
//! No field has a default. One that is missing is an error, even if it may be `null`: a value that nobody wrote would pass
//! for a decision.

use std::fmt;

use serde::de::{Deserialize, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};
use thiserror::Error;

use super::snapshot::{is_date, rounding, InstitutionMarginSnapshot};

const SCHEMA_VERSION: &str = "1.1";

/// The loosest tolerance accepted, as a share of each node's own total. The `StressSpec` contract sets it.
pub const MAX_TOLERANCE: f64 = 1e-6;

/// Why a run was rejected. [`SpecError::code`] gives the code of the contract.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum SpecError {
    #[error("{field}: {reason}")]
    SchemaInvalid { field: String, reason: String },
    #[error("the run is for {spec} and the balance sheets are of {snapshot}")]
    DateMismatch { spec: String, snapshot: String },
    #[error("{target} is not in the balance sheets")]
    UnknownTarget { target: String },
    #[error("selling every security would make the price fall by {fall} times its value")]
    ImpactOutOfRange { fall: f64 },
}

impl SpecError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::SchemaInvalid { .. } => "SCHEMA_INVALID",
            Self::DateMismatch { .. } => "DATE_MISMATCH",
            Self::UnknownTarget { .. } => "UNKNOWN_TARGET",
            Self::ImpactOutOfRange { .. } => "IMPACT_OUT_OF_RANGE",
        }
    }

    pub(crate) fn schema(field: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::SchemaInvalid {
            field: field.into(),
            reason: reason.into(),
        }
    }
}

/// It is written with the names and the order of the contract, and what is read back is the same run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StressSpec {
    pub schema_version: String,
    /// `YYYY-MM-DD`, the date of the balance sheets.
    pub snapshot_date: String,
    pub seed: u64,
    pub ensemble_size: usize,
    pub network: NetworkMethod,
    pub other_liabilities_rank: LiabilitiesRank,
    /// Empty is valid: it is the run to compare with.
    pub shocks: Vec<Shock>,
    /// Required if some shock may force a bank to sell, and `None` if not. The same for the puts.
    pub price_impact: Option<PriceImpact>,
    pub exercise_central_bank_puts: Option<bool>,
    /// The error accepted in each bank, as a share of its own total.
    pub tolerance: f64,
    /// The most rounds of each calculation.
    pub max_iterations: usize,
}

/// How the links of a network are chosen.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "method", rename_all = "snake_case")]
#[non_exhaustive]
pub enum NetworkMethod {
    /// Few links: those of a first allocation that meets the totals, and then more until `target_density`, a share from 0 to
    /// 1 of the pairs of active banks. The links with the external node do not count, and every other one carries something.
    ///
    /// With 0 there are only the first ones. They are few, at most one per debtor and one per creditor, and not the fewest
    /// that there could be. If no draw reaches the exact number, because the totals do not allow
    /// it or, seldom, by chance, it has the closest one below.
    Sparse { target_density: f64 },
    /// Every debtor owes every creditor. There is only one, so the set has to be of 1.
    Dense,
}

/// When the liabilities that are neither deposits nor interbank debt are paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiabilitiesRank {
    /// With the interbank debt.
    PariPassu,
    /// Before it.
    Senior,
}

/// How far the price falls.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PriceImpact {
    /// The fall if every security were sold.
    PerFractionSold(f64),
    #[serde(untagged)]
    PerUsdSold {
        per_usd_sold: f64,
        /// Units of the currency of the balance sheets for a dollar.
        exchange_rate: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Target {
    All,
    Group(String),
    Institution(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LossSize {
    Fraction(f64),
    /// In the unit of the balance sheets. Only for one institution.
    Amount(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DepositCurrency {
    Local,
    Foreign,
    All,
}

/// How much of the reserves at the central bank a withdrawal sets free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReserveRelease {
    Proportional,
    Full,
}

/// What hits the banks. Every `fraction` is above 0 and up to 1.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Shock {
    ExternalAssetLoss {
        target: Target,
        #[serde(flatten)]
        size: LossSize,
    },
    PrivateCreditLoss {
        target: Target,
        fraction: f64,
    },
    SecurityHaircut {
        fraction: f64,
        include_public_sector_loans: bool,
    },
    CentralBankHaircut {
        fraction: f64,
    },
    DepositWithdrawal {
        target: Target,
        fraction: f64,
        currency: DepositCurrency,
        reserve_release: ReserveRelease,
    },
    InterbankFundingCut {
        target: Target,
        fraction: f64,
    },
}

impl Shock {
    /// Its `type` in the contract.
    pub fn name(&self) -> &'static str {
        match self {
            Self::ExternalAssetLoss { .. } => "external_asset_loss",
            Self::PrivateCreditLoss { .. } => "private_credit_loss",
            Self::SecurityHaircut { .. } => "security_haircut",
            Self::CentralBankHaircut { .. } => "central_bank_haircut",
            Self::DepositWithdrawal { .. } => "deposit_withdrawal",
            Self::InterbankFundingCut { .. } => "interbank_funding_cut",
        }
    }

    fn target(&self) -> Option<&Target> {
        match self {
            Self::ExternalAssetLoss { target, .. }
            | Self::PrivateCreditLoss { target, .. }
            | Self::DepositWithdrawal { target, .. }
            | Self::InterbankFundingCut { target, .. } => Some(target),
            Self::SecurityHaircut { .. } | Self::CentralBankHaircut { .. } => None,
        }
    }

    fn may_force_a_sale(&self) -> bool {
        match self {
            Self::SecurityHaircut { .. }
            | Self::DepositWithdrawal { .. }
            | Self::InterbankFundingCut { .. } => true,
            Self::ExternalAssetLoss { .. }
            | Self::PrivateCreditLoss { .. }
            | Self::CentralBankHaircut { .. } => false,
        }
    }
}

impl Serialize for Target {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(tag = "scope", rename_all = "snake_case")]
        enum Named<'a> {
            All,
            Group { institution_group: &'a str },
            Institution { institution_id: &'a str },
        }
        let named = match self {
            Self::All => Named::All,
            Self::Group(institution_group) => Named::Group { institution_group },
            Self::Institution(institution_id) => Named::Institution { institution_id },
        };
        named.serialize(serializer)
    }
}

impl StressSpec {
    /// Reads a run and checks everything that the schema of the contract checks.
    pub fn from_json(text: &str) -> Result<Self, SpecError> {
        let Strict(document) = serde_json::from_str(text)
            .map_err(|error| SpecError::schema("document", error.to_string()))?;
        let spec = Self::read(&document)?;
        spec.validate()?;
        Ok(spec)
    }

    fn read(document: &Value) -> Result<Self, SpecError> {
        let fields = Fields::of(
            document,
            "",
            &[
                "schema_version",
                "snapshot_date",
                "seed",
                "ensemble_size",
                "network",
                "other_liabilities_rank",
                "shocks",
                "price_impact",
                "exercise_central_bank_puts",
                "tolerance",
                "max_iterations",
            ],
        )?;
        let shocks = fields.value("shocks").as_array();
        let shocks = shocks.ok_or_else(|| fields.must_be("shocks", "a list"))?;
        Ok(Self {
            schema_version: fields.text("schema_version")?,
            snapshot_date: fields.text("snapshot_date")?,
            seed: fields.whole("seed")?,
            ensemble_size: fields.count("ensemble_size")?,
            network: read_network(fields.value("network"))?,
            other_liabilities_rank: fields.one_of(
                "other_liabilities_rank",
                &[
                    ("pari_passu", LiabilitiesRank::PariPassu),
                    ("senior", LiabilitiesRank::Senior),
                ],
            )?,
            shocks: shocks
                .iter()
                .enumerate()
                .map(|(index, shock)| read_shock(shock, &format!("shocks[{index}]")))
                .collect::<Result<_, _>>()?,
            price_impact: match fields.value("price_impact") {
                Value::Null => None,
                impact => Some(read_impact(impact)?),
            },
            exercise_central_bank_puts: match fields.value("exercise_central_bank_puts") {
                Value::Null => None,
                _ => Some(fields.boolean("exercise_central_bank_puts")?),
            },
            tolerance: fields.number("tolerance")?,
            max_iterations: fields.count("max_iterations")?,
        })
    }

    /// Checks the range of each value, and the ones that depend on another. The first that fails is reported.
    pub fn validate(&self) -> Result<(), SpecError> {
        let check = |holds: bool, field: &str, reason: &str| {
            holds
                .then_some(())
                .ok_or_else(|| SpecError::schema(field, reason))
        };
        check(
            self.schema_version == SCHEMA_VERSION,
            "schema_version",
            &format!("must be {SCHEMA_VERSION}, and is {}", self.schema_version),
        )?;
        let is_a_date = is_date(&self.snapshot_date);
        check(is_a_date, "snapshot_date", "must be a date, YYYY-MM-DD")?;
        check(
            self.ensemble_size >= 1,
            "ensemble_size",
            "must be at least 1",
        )?;
        match self.network {
            NetworkMethod::Dense => check(
                self.ensemble_size == 1,
                "ensemble_size",
                "must be 1 with the dense method",
            )?,
            NetworkMethod::Sparse { target_density } => check(
                (0.0..=1.0).contains(&target_density),
                "network.target_density",
                "must be from 0 to 1",
            )?,
        }
        for (index, shock) in self.shocks.iter().enumerate() {
            shock.validate(&format!("shocks[{index}]"))?;
        }
        self.validate_sales()?;
        check(
            self.tolerance > 0.0 && self.tolerance <= MAX_TOLERANCE,
            "tolerance",
            "must be above 0 and up to 1e-6",
        )?;
        check(
            self.max_iterations >= 1,
            "max_iterations",
            "must be at least 1",
        )
    }

    fn validate_sales(&self) -> Result<(), SpecError> {
        let forces = self.shocks.iter().find(|shock| shock.may_force_a_sale());
        let answers = [
            ("price_impact", self.price_impact.is_some()),
            (
                "exercise_central_bank_puts",
                self.exercise_central_bank_puts.is_some(),
            ),
        ];
        for (field, is_there) in answers {
            let reason = match (forces, is_there) {
                (Some(shock), false) => format!("cannot be null with {}", shock.name()),
                (None, true) => "must be null: no shock may force a sale".into(),
                _ => continue,
            };
            return Err(SpecError::schema(field, reason));
        }
        let is_positive = |value: f64| value > 0.0 && value.is_finite();
        let (holds, field, reason) = match self.price_impact {
            None => return Ok(()),
            Some(PriceImpact::PerFractionSold(fall)) => (
                (0.0..=1.0).contains(&fall),
                "price_impact.per_fraction_sold",
                "must be from 0 to 1",
            ),
            Some(PriceImpact::PerUsdSold { per_usd_sold, .. }) if !is_positive(per_usd_sold) => {
                (false, "price_impact.per_usd_sold", "must be above 0")
            }
            Some(PriceImpact::PerUsdSold { exchange_rate, .. }) => (
                is_positive(exchange_rate),
                "price_impact.exchange_rate",
                "must be above 0",
            ),
        };
        if holds {
            return Ok(());
        }
        Err(SpecError::schema(field, reason))
    }

    /// Checks what the schema cannot see, because it is in the balance sheets.
    pub fn validate_against(&self, snapshot: &InstitutionMarginSnapshot) -> Result<(), SpecError> {
        if self.snapshot_date != snapshot.period_date {
            return Err(SpecError::DateMismatch {
                spec: self.snapshot_date.clone(),
                snapshot: snapshot.period_date.clone(),
            });
        }
        for target in self.shocks.iter().filter_map(Shock::target) {
            let (name, is_there) = match target {
                Target::All => continue,
                Target::Group(name) => (
                    name,
                    snapshot
                        .institutions
                        .iter()
                        .any(|i| i.institution_group == *name),
                ),
                Target::Institution(name) => (
                    name,
                    snapshot
                        .institutions
                        .iter()
                        .any(|i| i.institution_id == *name),
                ),
            };
            if !is_there {
                return Err(SpecError::UnknownTarget {
                    target: name.clone(),
                });
            }
        }
        let fall = self.fall_if_everything_is_sold(snapshot);
        if fall > 1.0 + rounding(1.0) {
            return Err(SpecError::ImpactOutOfRange { fall });
        }
        Ok(())
    }

    /// How far the price falls if every bank sells all its public debt, at its value before any shock. 0 without an impact.
    pub(crate) fn fall_if_everything_is_sold(&self, snapshot: &InstitutionMarginSnapshot) -> f64 {
        match self.price_impact {
            None => 0.0,
            Some(PriceImpact::PerFractionSold(fall)) => fall,
            Some(PriceImpact::PerUsdSold {
                per_usd_sold,
                exchange_rate,
            }) => {
                let securities = snapshot.institutions.iter().map(|i| i.sovereign_securities);
                let in_dollars =
                    securities.sum::<f64>() * snapshot.amount_unit as f64 / exchange_rate;
                per_usd_sold * in_dollars
            }
        }
    }
}

impl Shock {
    fn validate(&self, path: &str) -> Result<(), SpecError> {
        let (size, size_name, most) = match self {
            Self::ExternalAssetLoss {
                target,
                size: LossSize::Amount(amount),
            } => {
                if !matches!(target, Target::Institution(_)) {
                    let reason = "an amount is only for one institution";
                    return Err(SpecError::schema(format!("{path}.amount"), reason));
                }
                (*amount, "amount", f64::MAX)
            }
            Self::ExternalAssetLoss {
                size: LossSize::Fraction(fraction),
                ..
            }
            | Self::PrivateCreditLoss { fraction, .. }
            | Self::SecurityHaircut { fraction, .. }
            | Self::CentralBankHaircut { fraction }
            | Self::DepositWithdrawal { fraction, .. }
            | Self::InterbankFundingCut { fraction, .. } => (*fraction, "fraction", 1.0),
        };
        if !(size > 0.0 && size <= most) {
            let reason = match size_name {
                "amount" => "must be above 0",
                _ => "must be above 0 and up to 1",
            };
            return Err(SpecError::schema(format!("{path}.{size_name}"), reason));
        }
        let empty = match self.target() {
            Some(Target::Group(name)) if name.is_empty() => "institution_group",
            Some(Target::Institution(name)) if name.is_empty() => "institution_id",
            _ => return Ok(()),
        };
        let field = format!("{path}.target.{empty}");
        Err(SpecError::schema(field, "must not be empty"))
    }
}

fn read_network(value: &Value) -> Result<NetworkMethod, SpecError> {
    match named(value, "network", "method")? {
        "sparse" => {
            let fields = Fields::of(value, "network", &["method", "target_density"])?;
            Ok(NetworkMethod::Sparse {
                target_density: fields.number("target_density")?,
            })
        }
        "dense" => {
            Fields::of(value, "network", &["method"])?;
            Ok(NetworkMethod::Dense)
        }
        other => Err(unknown_name("network.method", other)),
    }
}

fn read_impact(value: &Value) -> Result<PriceImpact, SpecError> {
    const PATH: &str = "price_impact";
    if value.get("per_fraction_sold").is_some() {
        let fields = Fields::of(value, PATH, &["per_fraction_sold"])?;
        return Ok(PriceImpact::PerFractionSold(
            fields.number("per_fraction_sold")?,
        ));
    }
    let fields = Fields::of(value, PATH, &["per_usd_sold", "exchange_rate"])?;
    Ok(PriceImpact::PerUsdSold {
        per_usd_sold: fields.number("per_usd_sold")?,
        exchange_rate: fields.number("exchange_rate")?,
    })
}

fn read_shock(value: &Value, path: &str) -> Result<Shock, SpecError> {
    let with = |names: &'static [&'static str]| Fields::of(value, path, names);
    let target = |fields: &Fields| read_target(fields.value("target"), &fields.path("target"));
    match named(value, path, "type")? {
        "external_asset_loss" if value.get("amount").is_some() => {
            let fields = with(&["type", "target", "amount"])?;
            Ok(Shock::ExternalAssetLoss {
                target: target(&fields)?,
                size: LossSize::Amount(fields.number("amount")?),
            })
        }
        "external_asset_loss" => {
            let fields = with(&["type", "target", "fraction"])?;
            Ok(Shock::ExternalAssetLoss {
                target: target(&fields)?,
                size: LossSize::Fraction(fields.number("fraction")?),
            })
        }
        "private_credit_loss" => {
            let fields = with(&["type", "target", "fraction"])?;
            Ok(Shock::PrivateCreditLoss {
                target: target(&fields)?,
                fraction: fields.number("fraction")?,
            })
        }
        "security_haircut" => {
            let fields = with(&["type", "fraction", "include_public_sector_loans"])?;
            Ok(Shock::SecurityHaircut {
                fraction: fields.number("fraction")?,
                include_public_sector_loans: fields.boolean("include_public_sector_loans")?,
            })
        }
        "central_bank_haircut" => {
            let fields = with(&["type", "fraction"])?;
            Ok(Shock::CentralBankHaircut {
                fraction: fields.number("fraction")?,
            })
        }
        "deposit_withdrawal" => {
            let fields = with(&["type", "target", "fraction", "currency", "reserve_release"])?;
            Ok(Shock::DepositWithdrawal {
                target: target(&fields)?,
                fraction: fields.number("fraction")?,
                currency: fields.one_of(
                    "currency",
                    &[
                        ("local", DepositCurrency::Local),
                        ("foreign", DepositCurrency::Foreign),
                        ("all", DepositCurrency::All),
                    ],
                )?,
                reserve_release: fields.one_of(
                    "reserve_release",
                    &[
                        ("proportional", ReserveRelease::Proportional),
                        ("full", ReserveRelease::Full),
                    ],
                )?,
            })
        }
        "interbank_funding_cut" => {
            let fields = with(&["type", "target", "fraction"])?;
            Ok(Shock::InterbankFundingCut {
                target: target(&fields)?,
                fraction: fields.number("fraction")?,
            })
        }
        other => Err(unknown_name(&format!("{path}.type"), other)),
    }
}

fn read_target(value: &Value, path: &str) -> Result<Target, SpecError> {
    match named(value, path, "scope")? {
        "all" => {
            Fields::of(value, path, &["scope"])?;
            Ok(Target::All)
        }
        "group" => {
            let fields = Fields::of(value, path, &["scope", "institution_group"])?;
            Ok(Target::Group(fields.text("institution_group")?))
        }
        "institution" => {
            let fields = Fields::of(value, path, &["scope", "institution_id"])?;
            Ok(Target::Institution(fields.text("institution_id")?))
        }
        other => Err(unknown_name(&format!("{path}.scope"), other)),
    }
}

/// The field that says which kind of object it is.
fn named<'a>(value: &'a Value, path: &str, name: &str) -> Result<&'a str, SpecError> {
    let object = value
        .as_object()
        .ok_or_else(|| SpecError::schema(path, "must be an object"))?;
    let kind = object.get(name).ok_or_else(|| missing(path, name))?;
    kind.as_str()
        .ok_or_else(|| SpecError::schema(join(path, name), "must be text"))
}

fn unknown_name(field: &str, name: &str) -> SpecError {
    SpecError::schema(field, format!("{name} is not one of the contract"))
}

fn missing(path: &str, name: &str) -> SpecError {
    SpecError::schema(join(path, name), "is missing")
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.into()
    } else {
        format!("{path}.{name}")
    }
}

/// An object that has the fields of the contract, all of them and no other.
struct Fields<'a> {
    object: &'a Map<String, Value>,
    path: &'a str,
}

impl<'a> Fields<'a> {
    fn of(value: &'a Value, path: &'a str, names: &[&str]) -> Result<Self, SpecError> {
        let whole = if path.is_empty() { "document" } else { path };
        let object = value
            .as_object()
            .ok_or_else(|| SpecError::schema(whole, "must be an object"))?;
        if let Some(name) = names.iter().find(|name| !object.contains_key(**name)) {
            return Err(missing(path, name));
        }
        let unknown = |name: &&String| !names.contains(&name.as_str());
        if let Some(name) = object.keys().find(unknown) {
            return Err(SpecError::schema(join(path, name), "is not a field here"));
        }
        Ok(Self { object, path })
    }

    fn path(&self, name: &str) -> String {
        join(self.path, name)
    }

    fn value(&self, name: &str) -> &'a Value {
        &self.object[name]
    }

    fn must_be(&self, name: &str, what: &str) -> SpecError {
        SpecError::schema(self.path(name), format!("must be {what}"))
    }

    fn text(&self, name: &str) -> Result<String, SpecError> {
        let text = self.value(name).as_str().map(str::to_string);
        text.ok_or_else(|| self.must_be(name, "text"))
    }

    fn boolean(&self, name: &str) -> Result<bool, SpecError> {
        let value = self.value(name).as_bool();
        value.ok_or_else(|| self.must_be(name, "true or false"))
    }

    fn number(&self, name: &str) -> Result<f64, SpecError> {
        let value = self.value(name);
        let number = value.as_f64();
        let number = number.ok_or_else(|| self.must_be(name, "a number"))?;
        // Above 2^53 not every whole number has its place, and the run has to come back as it was.
        let is_kept = |whole: u64| number as u128 == u128::from(whole);
        if value.as_u64().is_some_and(|whole| !is_kept(whole)) {
            return Err(self.must_be(name, "a number with fewer digits"));
        }
        Ok(number)
    }

    /// For JSON Schema a whole number may be written `42.0`.
    fn whole(&self, name: &str) -> Result<u64, SpecError> {
        let value = self.value(name);
        let from_decimal = || {
            let number = value.as_f64()?;
            // Up to 2^53 every whole number is exact.
            let is_whole =
                number.fract() == 0.0 && (0.0..=9_007_199_254_740_992.0).contains(&number);
            is_whole.then_some(number as u64)
        };
        let whole = value.as_u64().or_else(from_decimal);
        whole.ok_or_else(|| {
            self.must_be(
                name,
                "a whole number that fits in 64 bits, written with its digits",
            )
        })
    }

    fn count(&self, name: &str) -> Result<usize, SpecError> {
        let whole = usize::try_from(self.whole(name)?);
        whole.map_err(|_| self.must_be(name, "smaller"))
    }

    fn one_of<T: Copy>(&self, name: &str, options: &[(&str, T)]) -> Result<T, SpecError> {
        let text = self.text(name)?;
        let option = options.iter().find(|(option, _)| *option == text);
        option
            .map(|(_, value)| *value)
            .ok_or_else(|| unknown_name(&self.path(name), &text))
    }
}

/// A JSON document where no object repeats a field. `Value` alone would keep the last one and say nothing.
struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AnyValue;

        impl<'de> Visitor<'de> for AnyValue {
            type Value = Strict;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON value")
            }

            fn visit_unit<E>(self) -> Result<Strict, E> {
                Ok(Strict(Value::Null))
            }

            fn visit_bool<E>(self, value: bool) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_str<E>(self, value: &str) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Strict, A::Error> {
                let mut values = Vec::new();
                while let Some(Strict(value)) = list.next_element()? {
                    values.push(value);
                }
                Ok(Strict(values.into()))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<Strict, A::Error> {
                let mut fields = Map::new();
                while let Some((name, Strict(value))) = object.next_entry::<String, Strict>()? {
                    let repeated = format!("the field {name} is repeated");
                    if fields.insert(name, value).is_some() {
                        return Err(A::Error::custom(repeated));
                    }
                }
                Ok(Strict(fields.into()))
            }
        }

        deserializer.deserialize_any(AnyValue)
    }
}

#[cfg(test)]
mod tests {
    use serde::de::value::{BytesDeserializer, Error};

    use super::*;

    #[test]
    fn what_is_not_a_json_value_says_what_was_expected() {
        let error = Strict::deserialize(BytesDeserializer::<Error>::new(b"1")).err();
        let message = error.unwrap().to_string();
        assert!(message.ends_with("expected a JSON value"), "{message}");
    }
}
