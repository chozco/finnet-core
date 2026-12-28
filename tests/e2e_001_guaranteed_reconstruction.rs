//! Every acceptance criterion of plan 001 from end to end: a snapshot goes in as text, a network or an error comes out.
//! Only the public API is used.

use finnet_core::contract::{InstitutionMarginSnapshot, SnapshotError};
use finnet_core::reconstruction::{reconstruct_dense, ReconstructedNetwork, ReconstructionError};
use serde_json::{json, Value};

const EXAMPLE: &str = include_str!("fixtures/institution-margin-snapshot.example.json");

/// A snapshot in which bank `i` borrowed `banks[i].0` and lent `banks[i].1`. The rest makes it add up.
fn snapshot(banks: &[(f64, f64)]) -> Value {
    let mut document: Value = serde_json::from_str(EXAMPLE).unwrap();
    let template = document["institutions"][0].clone();
    let institutions = banks.iter().enumerate().map(|(i, (borrowed, lent))| {
        let mut bank = template.clone();
        bank["institution_id"] = json!(format!("B{}", i + 1));
        bank["interbank_liabilities_total"] = json!(borrowed);
        bank["interbank_assets_total"] = json!(lent);
        bank["equity"] = json!(100.0 + lent - 75.0 - borrowed);
        bank
    });
    document["institutions"] = institutions.collect();
    document
}

fn read(document: &Value) -> Result<InstitutionMarginSnapshot, SnapshotError> {
    InstitutionMarginSnapshot::from_json(&document.to_string())
}

fn network(
    document: &Value,
    max_iterations: usize,
) -> Result<ReconstructedNetwork, ReconstructionError> {
    let margins = read(document).unwrap().margins().unwrap();
    reconstruct_dense(&margins, 1e-9, max_iterations)
}

fn owes(network: &ReconstructedNetwork, debtor: usize, creditor: usize) -> f64 {
    network.liabilities[debtor * network.size + creditor]
}

#[test]
fn ac_001_the_contract_example_is_accepted() {
    assert!(InstitutionMarginSnapshot::from_json(EXAMPLE).is_ok());
}

#[test]
fn ac_002_a_gap_is_accepted_up_to_the_tolerance() {
    let mut document = snapshot(&[(10.0, 0.0), (0.0, 10.0)]);
    document["identity_tolerance"] = json!(0.25);
    document["institutions"][1]["equity"] = json!(35.25);
    assert!(read(&document).is_ok());
    document["institutions"][1]["equity"] = json!(35.5);
    let message = read(&document).unwrap_err().to_string();
    for part in ["B2", "2026-10-31", "-0.5"] {
        assert!(message.contains(part), "{message}");
    }
}

#[test]
fn ac_003_holdings_above_the_assets_name_the_institution() {
    let mut document = snapshot(&[(10.0, 0.0), (0.0, 10.0)]);
    document["institutions"][1]["sovereign_securities"] = json!(80.5);
    let error = read(&document).unwrap_err();
    assert_eq!(error.code(), "HOLDINGS_EXCEED_ASSETS");
    assert!(error.to_string().contains("B2"), "{error}");
}

#[test]
fn ac_004_each_broken_snapshot_says_what_is_wrong() {
    let good = snapshot(&[(10.0, 0.0), (0.0, 10.0)]);
    for (pointer, value, expected) in [
        ("/institutions/1/institution_id", json!("B1"), "B1"),
        (
            "/institutions/1/external_deposits",
            json!(-1.0),
            "external_deposits",
        ),
        ("/schema_version", json!("2.0"), "schema_version"),
    ] {
        let mut document = good.clone();
        *document.pointer_mut(pointer).unwrap() = value;
        let message = read(&document).unwrap_err().to_string();
        assert!(message.contains(expected), "{message}");
    }
    let mut document = good;
    document["comment"] = json!("x");
    assert!(read(&document).unwrap_err().to_string().contains("comment"));
}

#[test]
fn ac_005_rows_and_columns_give_the_totals() {
    let example = (
        serde_json::from_str(EXAMPLE).unwrap(),
        vec![(20.0, 0.0), (15.0, 20.0), (0.0, 15.0)],
    );
    let banks = vec![(30.0, 25.0), (20.0, 25.0), (0.0, 40.0), (50.0, 10.0)];
    for (document, banks) in [example, (snapshot(&banks), banks)] {
        let network = network(&document, 1_000).unwrap();
        for (i, (borrowed, lent)) in banks.iter().enumerate() {
            let row: f64 = (0..network.size).map(|j| owes(&network, i, j)).sum();
            let column: f64 = (0..network.size).map(|j| owes(&network, j, i)).sum();
            assert!((row - borrowed).abs() <= 1.0001e-7 && (column - lent).abs() <= 1.0001e-7);
            assert_eq!(owes(&network, i, i), 0.0);
        }
        assert!(network.liabilities.iter().all(|amount| *amount >= 0.0));
    }
}

#[test]
fn ac_006_the_external_node_is_owed_the_difference() {
    let network = network(&snapshot(&[(9.0, 2.0), (6.0, 3.0), (0.0, 5.0)]), 1_000).unwrap();
    let external = network.external_index();
    let received: f64 = (0..external).map(|i| owes(&network, i, external)).sum();
    assert!((received - 5.0).abs() <= 1e-7, "{received}");
    assert_eq!(network.report.interbank_gap_ratio, Some(-5.0 / 15.0));
}

#[test]
fn ac_007_the_contract_example_is_the_three_bank_chain() {
    let network = network(&serde_json::from_str(EXAMPLE).unwrap(), 1).unwrap();
    assert_eq!((owes(&network, 0, 1), owes(&network, 1, 2)), (20.0, 15.0));
    assert_eq!(
        network
            .liabilities
            .iter()
            .filter(|amount| **amount != 0.0)
            .count(),
        2
    );
}

#[test]
fn ac_008_at_the_limit_there_is_one_network_and_above_it_an_error() {
    let at_the_limit = network(&snapshot(&[(1.0, 2.0), (6.0, 4.0), (3.0, 4.0)]), 1).unwrap();
    assert_eq!(
        (owes(&at_the_limit, 1, 0), owes(&at_the_limit, 1, 2)),
        (2.0, 4.0)
    );
    let message = network(&snapshot(&[(5.0, 4.0), (10.0, 11.0)]), 1)
        .unwrap_err()
        .to_string();
    for part in ["node 1", "10", "11", "15"] {
        assert!(message.contains(part), "{message}");
    }
}

#[test]
fn ac_009_too_few_iterations_give_a_report_and_no_network() {
    let document = snapshot(&[(30.0, 25.0), (20.0, 25.0), (0.0, 40.0), (50.0, 10.0)]);
    let Err(ReconstructionError::NotConverged { report }) = network(&document, 1) else {
        panic!("expected NotConverged")
    };
    assert_eq!(report.iterations, 1);
    assert!(report.max_row_error > 1e-9);
}

#[test]
fn ac_010_the_same_totals_give_the_same_bits() {
    let document = snapshot(&[(30.5, 25.25), (20.0, 25.0), (0.0, 40.0), (50.0, 10.125)]);
    let bits = || -> Vec<u64> {
        let network = network(&document, 1_000).unwrap();
        network
            .liabilities
            .iter()
            .map(|amount| amount.to_bits())
            .collect()
    };
    assert_eq!(bits(), bits());
}
