//! Every acceptance criterion of plan 002 from end to end: a balance sheet goes in as text, and networks or an error come
//! out. Only the public API is used. AC-016 is not here: the generator is not public, and its test is in `src/ensemble.rs`.

use std::collections::HashSet;

use finnet_core::contracts::{InstitutionMarginSnapshot, SnapshotError};
use finnet_core::ensemble::{
    Band, EnsembleNetworkSummary, NetworkFigures, NetworkMethod, NetworkSampler, NetworkSettings,
};
use finnet_core::reconstruct::{
    reconstruct_dense, ReconstructedNetwork, ReconstructionError, MAX_TOLERANCE,
};
use serde_json::{json, Value};

const EXAMPLE: &str = include_str!("fixtures/institution-margin-snapshot.example.json");
const NEW_AMOUNTS: [&str; 8] = [
    "private_credit",
    "public_sector_loans",
    "central_bank_reserves",
    "foreign_currency_liquid_assets",
    "foreign_currency_central_bank_reserves",
    "foreign_currency_deposits",
    "sovereign_securities_at_cost",
    "central_bank_puts",
];
/// What each bank borrowed and lent. 91 borrowed and 95 lent, so 4 come from outside.
const TEN_BANKS: [(f64, f64); 10] = [
    (30.0, 0.0),
    (0.0, 25.0),
    (12.5, 4.0),
    (3.0, 18.0),
    (0.5, 0.25),
    (20.0, 9.0),
    (0.0, 31.0),
    (15.0, 1.0),
    (7.0, 6.5),
    (3.0, 0.25),
];
const CHAIN: [(f64, f64); 3] = [(20.0, 0.0), (15.0, 20.0), (0.0, 15.0)];

fn example() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

/// A snapshot in which bank `i` borrowed `banks[i].0` and lent `banks[i].1`. The rest makes it add up.
fn snapshot(banks: &[(f64, f64)]) -> Value {
    let mut document = example();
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

fn settings(target_density: f64, ensemble_size: usize) -> NetworkSettings {
    NetworkSettings {
        seed: 42,
        ensemble_size,
        method: NetworkMethod::Sparse { target_density },
        tolerance: 1e-9,
        max_iterations: 200,
    }
}

fn sampler(
    banks: &[(f64, f64)],
    settings: NetworkSettings,
) -> Result<NetworkSampler, ReconstructionError> {
    NetworkSampler::new(
        &read(&snapshot(banks)).unwrap().margins().unwrap(),
        settings,
    )
}

fn dense(banks: &[(f64, f64)], tolerance: f64) -> ReconstructedNetwork {
    let margins = read(&snapshot(banks)).unwrap().margins().unwrap();
    reconstruct_dense(&margins, tolerance, 1_000).unwrap()
}

fn owes(network: &ReconstructedNetwork, debtor: usize, creditor: usize) -> f64 {
    network.liabilities[debtor * network.size + creditor]
}

/// The largest error of a bank against its own total, added up apart from the engine.
fn worst_error(network: &ReconstructedNetwork, banks: &[(f64, f64)]) -> f64 {
    let mut worst = 0.0_f64;
    for (i, (borrowed, lent)) in banks.iter().enumerate() {
        let row: f64 = (0..network.size).map(|j| owes(network, i, j)).sum();
        let column: f64 = (0..network.size).map(|j| owes(network, j, i)).sum();
        for (sum, total) in [(row, *borrowed), (column, *lent)] {
            let error = (sum - total).abs();
            worst = worst.max(if total > 0.0 { error / total } else { error });
        }
    }
    worst
}

fn bits(network: &ReconstructedNetwork) -> Vec<u64> {
    let amounts = network.liabilities.iter();
    amounts.map(|amount| amount.to_bits()).collect()
}

fn all_bits(sampler: &NetworkSampler, threads: usize) -> Vec<Vec<u64>> {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
    let networks = pool
        .unwrap()
        .install(|| sampler.run(|_, network| bits(network)));
    networks.into_iter().map(Result::unwrap).collect()
}

#[test]
fn ac_001_the_example_is_read_and_version_1_0_is_not() {
    assert!(InstitutionMarginSnapshot::from_json(EXAMPLE).is_ok());
    let mut old = example();
    old["schema_version"] = json!("1.0");
    let message = read(&old).unwrap_err().to_string();
    assert!(
        message.contains("schema_version") && message.contains("1.0"),
        "{message}"
    );
}

#[test]
fn ac_002_each_new_amount_is_required_and_has_to_be_an_amount() {
    for field in NEW_AMOUNTS {
        let mut missing = example();
        missing["institutions"][1]
            .as_object_mut()
            .unwrap()
            .remove(field);
        let mut negative = example();
        negative["institutions"][1][field] = json!(-1.0);
        let mut text = example();
        text["institutions"][1][field] = json!("1.0");
        for (document, bank) in [(missing, "[1]"), (negative, "[B2]"), (text, "[1]")] {
            let error = read(&document).unwrap_err();
            assert_eq!(error.code(), "SCHEMA_INVALID");
            let expected = format!("institutions{bank}.{field}");
            assert!(error.to_string().starts_with(&expected), "{error}");
        }
    }
}

#[test]
fn ac_003_a_part_may_equal_its_total_and_not_exceed_it() {
    // Bank B2: external assets of 100 with 85 in holdings, deposits of 98, securities of 10, and liquid assets of 20.
    for (part, limit, code) in [
        ("private_credit", 65.0, "HOLDINGS_EXCEED_ASSETS"),
        ("foreign_currency_deposits", 98.0, "PART_EXCEEDS_TOTAL"),
        ("sovereign_securities_at_cost", 10.0, "PART_EXCEEDS_TOTAL"),
        (
            "foreign_currency_central_bank_reserves",
            6.0,
            "PART_EXCEEDS_TOTAL",
        ),
        ("central_bank_reserves", 18.0, "PART_EXCEEDS_TOTAL"),
    ] {
        let mut document = example();
        document["institutions"][1][part] = json!(limit);
        assert!(read(&document).is_ok(), "{part}");
        document["institutions"][1][part] = json!(limit + 0.5);
        let error = read(&document).unwrap_err();
        assert_eq!(error.code(), code, "{part}");
        let message = error.to_string();
        assert!(
            message.contains("B2") && message.contains("0.5"),
            "{message}"
        );
    }
}

#[test]
fn ac_004_puts_above_the_securities_are_accepted() {
    let mut document = example();
    document["institutions"][1]["central_bank_puts"] = json!(1_000.0);
    assert!(read(&document).is_ok());
}

#[test]
fn ac_005_the_network_of_finding_009_is_right_for_the_small_banks() {
    let banks = [(999.0, 0.0), (0.5, 500.0), (0.5, 500.0)];
    let network = dense(&banks, MAX_TOLERANCE);
    assert!(worst_error(&network, &banks) <= 1.01e-6);
    assert!((owes(&network, 1, 2) - 0.5).abs() < 1e-6 && (owes(&network, 2, 1) - 0.5).abs() < 1e-6);
}

#[test]
fn ac_006_the_loosest_tolerance_is_one_in_a_million() {
    let with = |tolerance: f64| NetworkSettings {
        tolerance,
        ..settings(0.3, 1)
    };
    assert!(sampler(&TEN_BANKS, with(1e-6)).is_ok());
    let error = sampler(&TEN_BANKS, with(1.01e-6)).err();
    assert_eq!(
        error,
        Some(ReconstructionError::InvalidSettings {
            setting: "tolerance"
        })
    );
}

#[test]
fn ac_007_the_report_has_the_errors_that_the_matrix_has() {
    let network = dense(&TEN_BANKS, MAX_TOLERANCE);
    let worst = worst_error(&network, &TEN_BANKS);
    assert!(
        worst > 1e-10,
        "a loose tolerance leaves an error to compare"
    );
    // The external node may be the worst of all, and here it is left out.
    assert!(network.report.max_error_vs_own_margin >= worst * (1.0 - 1e-6));
    let vs_total = network
        .report
        .max_row_error
        .max(network.report.max_column_error);
    assert!(vs_total > 0.0 && vs_total <= network.report.max_error_vs_own_margin);
}

#[test]
fn ac_008_fifty_networks_of_ten_banks_meet_the_totals() {
    let sampler = sampler(&TEN_BANKS, settings(0.3, 50)).unwrap();
    for replica in 0..50 {
        let network = sampler.network(replica).unwrap();
        // The smallest total is 1/380 of the network's, so the floor adds 4e-10 to its share.
        assert!(worst_error(&network, &TEN_BANKS) <= 1.4e-9);
        assert!(network.liabilities.iter().all(|amount| *amount >= 0.0));
        assert!((0..network.size).all(|i| owes(&network, i, i) == 0.0));
    }
}

#[test]
fn ac_009_the_links_between_banks_are_those_of_the_density() {
    let sampler = sampler(&TEN_BANKS, settings(0.3, 50)).unwrap();
    for replica in 0..50 {
        let network = sampler.network(replica).unwrap();
        let links = (0..10)
            .flat_map(|i| (0..10).map(move |j| (i, j)))
            .filter(|(i, j)| owes(&network, *i, *j) > 0.0)
            .count();
        // 0.3 of 90 pairs.
        assert_eq!((links, network.shape.links), (27, 27));
        assert_eq!(network.shape.density, 0.3);
    }
}

#[test]
fn ac_010_a_density_of_zero_uses_the_minimum_and_says_so() {
    let network = sampler(&TEN_BANKS, settings(0.0, 1))
        .unwrap()
        .network(0)
        .unwrap();
    assert!(network.shape.at_minimum_density);
    // 8 debtors, 9 creditors and the external node.
    assert!(
        (1..=18).contains(&network.shape.links),
        "{:?}",
        network.shape
    );
}

#[test]
fn ac_011_at_the_limit_there_is_one_network_and_above_it_an_error() {
    let chain = sampler(&CHAIN, settings(0.04, 10)).unwrap();
    for replica in 0..10 {
        let network = chain.network(replica).unwrap();
        assert_eq!((owes(&network, 0, 1), owes(&network, 1, 2)), (20.0, 15.0));
        assert_eq!(network.liabilities.iter().sum::<f64>(), 35.0);
    }
    let error = sampler(&[(5.0, 4.0), (10.0, 11.0)], settings(0.04, 10))
        .err()
        .unwrap();
    let message = error.to_string();
    for part in ["node 1", "10", "11", "15"] {
        assert!(message.contains(part), "{message}");
    }
}

#[test]
fn ac_012_a_bank_just_below_the_limit_never_fails() {
    let banks = [
        (500_000.0, 499_999.0),
        (300_000.0, 250_000.0),
        (200_000.0, 250_001.0),
    ];
    let results = sampler(&banks, settings(0.04, 1_000))
        .unwrap()
        .run(|_, network| worst_error(network, &banks));
    assert_eq!(results.len(), 1_000);
    assert!(results.into_iter().all(|error| error.unwrap() <= 1.01e-9));
}

#[test]
fn ac_013_the_threads_do_not_change_a_bit() {
    let sampler = sampler(&TEN_BANKS, settings(0.3, 200)).unwrap();
    let alone = all_bits(&sampler, 1);
    for threads in [2, 3, 8] {
        assert!(all_bits(&sampler, threads) == alone, "{threads} threads");
    }
}

#[test]
fn ac_014_network_999_alone_is_the_one_in_the_set() {
    let set = sampler(&TEN_BANKS, settings(0.3, 1_000)).unwrap();
    let networks = all_bits(&set, 8);
    assert_eq!(networks[999], bits(&set.network(999).unwrap()));
    let smaller = sampler(&TEN_BANKS, settings(0.3, 100)).unwrap();
    assert!(all_bits(&smaller, 8) == networks[..100]);
}

#[test]
fn ac_015_two_seeds_share_no_network() {
    let set = |seed: u64| {
        let settings = NetworkSettings {
            seed,
            ..settings(0.3, 200)
        };
        all_bits(&sampler(&TEN_BANKS, settings).unwrap(), 8)
    };
    let different: HashSet<_> = set(42).into_iter().chain(set(43)).collect();
    assert_eq!(different.len(), 400);
}

/// Enough steps for some of the networks and not for the others.
fn some_fail() -> NetworkSampler {
    let settings = NetworkSettings {
        max_iterations: 4,
        ..settings(0.2, 100)
    };
    sampler(&TEN_BANKS, settings).unwrap()
}

#[test]
fn ac_017_each_failure_comes_with_its_number_and_in_order() {
    let results = some_fail().run(|replica, _| replica);
    let failed = results.iter().filter(|result| result.is_err()).count();
    assert!((1..100).contains(&failed), "{failed}");
    for (replica, result) in results.iter().enumerate() {
        match result {
            Ok(number) => assert_eq!(*number, replica),
            Err(error) => {
                assert_eq!(error.replica, replica);
                assert!(error.to_string().contains("after 4 iterations"), "{error}");
            }
        }
    }
}

#[test]
fn ac_018_and_ac_019_the_summary_is_that_of_the_networks() {
    let results = some_fail().run(|_, network| NetworkFigures::of(network));
    let summary = EnsembleNetworkSummary::of(&results).unwrap();
    let json = serde_json::to_value(&summary).unwrap();
    let completed: Vec<_> = results.iter().flatten().collect();
    let failed = 100 - completed.len();
    assert_eq!(
        json["replicas"],
        json!({"requested": 100, "completed": completed.len(), "failed": failed})
    );
    assert_eq!(json["convergence"]["unconverged_replicas"], json!(failed));
    assert_eq!(json["network"]["active_institutions"], json!(10));
    assert_eq!(
        json["network"]["density"],
        json!({"p02_5": 0.2, "median": 0.2, "p97_5": 0.2})
    );

    // The band, apart from the engine: sorted, and between the two nearest values.
    let mut sorted: Vec<f64> = completed.iter().map(|n| n.shape.reciprocity).collect();
    sorted.sort_by(f64::total_cmp);
    let at = |share: f64| {
        let position = share * (sorted.len() - 1) as f64;
        let low = position as usize;
        let high = (low + 1).min(sorted.len() - 1);
        sorted[low] * (1.0 - position.fract()) + sorted[high] * position.fract()
    };
    let Band {
        p02_5,
        median,
        p97_5,
    } = summary.network.reciprocity;
    for (value, share) in [(p02_5, 0.025), (median, 0.5), (p97_5, 0.975)] {
        assert!((value - at(share)).abs() <= 1e-12, "{share}: {value}");
    }
}

#[test]
fn ac_020_the_dense_method_is_the_network_of_plan_001_and_only_one() {
    let with = |ensemble_size: usize| NetworkSettings {
        method: NetworkMethod::Dense,
        ..settings(0.0, ensemble_size)
    };
    let network = sampler(&TEN_BANKS, with(1)).unwrap().network(0).unwrap();
    assert_eq!(network, dense(&TEN_BANKS, 1e-9));
    let error = sampler(&TEN_BANKS, with(2)).err();
    assert_eq!(
        error,
        Some(ReconstructionError::InvalidSettings {
            setting: "ensemble_size"
        })
    );
}
