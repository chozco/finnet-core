//! Invented balance sheets that add up, and runs on them.

use finnet_core::contracts::{InstitutionBalance, InstitutionMarginSnapshot};
use finnet_core::spec::StressSpec;
use serde_json::{json, Value};

const SNAPSHOT: &str = include_str!("../fixtures/institution-margin-snapshot.example.json");
const SPEC: &str = include_str!("../fixtures/stress-spec.example.json");

/// A bank with what it has, what it owes to its depositors, and what it owes and is owed in the interbank market.
pub fn bank(group: &str, assets: f64, deposits: f64, owed: f64, lent: f64) -> InstitutionBalance {
    let example = InstitutionMarginSnapshot::from_json(SNAPSHOT).unwrap();
    InstitutionBalance {
        institution_group: group.into(),
        external_assets: assets,
        interbank_assets_total: lent,
        external_deposits: deposits,
        other_liabilities: 0.0,
        interbank_liabilities_total: owed,
        liquid_assets: 0.0,
        sovereign_securities: 0.0,
        central_bank_securities: 0.0,
        private_credit: 0.0,
        public_sector_loans: 0.0,
        central_bank_reserves: 0.0,
        foreign_currency_liquid_assets: 0.0,
        foreign_currency_central_bank_reserves: 0.0,
        foreign_currency_deposits: 0.0,
        sovereign_securities_at_cost: 0.0,
        central_bank_puts: 0.0,
        ..example.institutions[0].clone()
    }
}

/// The balance sheets of these banks, called B1, B2 and so on. The equity is what is left.
pub fn snapshot(banks: Vec<InstitutionBalance>) -> InstitutionMarginSnapshot {
    let mut snapshot = InstitutionMarginSnapshot::from_json(SNAPSHOT).unwrap();
    snapshot.institutions = banks;
    for (index, bank) in snapshot.institutions.iter_mut().enumerate() {
        bank.institution_id = format!("B{}", index + 1);
        bank.equity = bank.external_assets + bank.interbank_assets_total
            - bank.external_deposits
            - bank.other_liabilities
            - bank.interbank_liabilities_total;
    }
    snapshot
}

/// B1 owes 20 to B2, and B2 owes 15 to B3. The totals allow no other network.
pub fn chain() -> Vec<InstitutionBalance> {
    vec![
        bank("Chain", 100.0, 75.0, 20.0, 0.0),
        bank("Chain", 100.0, 98.0, 15.0, 20.0),
        bank("Chain", 100.0, 105.0, 0.0, 15.0),
    ]
}

/// Ten networks at 4 %, with these shocks and a tolerance far below what the results are compared with.
pub fn run_of(shocks: Value) -> Value {
    let mut spec: Value = serde_json::from_str(SPEC).unwrap();
    let may_sell = |shock: &Value| {
        let kind = shock["type"].as_str().unwrap();
        [
            "security_haircut",
            "deposit_withdrawal",
            "interbank_funding_cut",
        ]
        .contains(&kind)
    };
    if shocks.as_array().unwrap().iter().any(may_sell) {
        spec["price_impact"] = json!({"per_fraction_sold": 0.3});
        spec["exercise_central_bank_puts"] = json!(false);
    }
    spec["shocks"] = shocks;
    spec["ensemble_size"] = json!(10);
    spec["tolerance"] = json!(1e-12);
    spec
}

pub fn read(spec: &Value) -> StressSpec {
    StressSpec::from_json(&spec.to_string()).unwrap()
}

/// Takes this much from the external assets of one bank.
pub fn loss_of(bank: &str, amount: f64) -> Value {
    let target = json!({"scope": "institution", "institution_id": bank});
    json!({"type": "external_asset_loss", "target": target, "amount": amount})
}
