//! User story 5 of plan 003: the result of a run as a range.

#[path = "common/banks.rs"]
mod banks;

use banks::{bank, chain, loss_of, read, run_of, snapshot};
use finnet_core::contracts::{InstitutionBalance, InstitutionMarginSnapshot};
use finnet_core::ensemble::Band;
use finnet_core::reconstruct::ReconstructionError;
use finnet_core::spec::StressSpec;
use finnet_core::stress::{
    Channel, ChannelError, Flag, GroupSummary, NetworkFailure, StressError, StressRun,
    StressSummary,
};
use serde_json::{json, Value};

const EXAMPLE: &str = include_str!("fixtures/ensemble-contagion-summary.example.json");
const SNAPSHOT: &str = include_str!("fixtures/institution-margin-snapshot.example.json");
const LOSS: &str = include_str!("fixtures/stress-spec.example.json");
const WITHDRAWAL: &str = include_str!("fixtures/stress-spec-quita-y-retiro.example.json");
const FUNDING_CUT: &str = include_str!("fixtures/stress-spec-corte-del-call.example.json");

fn example() -> InstitutionMarginSnapshot {
    InstitutionMarginSnapshot::from_json(SNAPSHOT).unwrap()
}

fn run(banks: Vec<InstitutionBalance>, spec: &Value) -> Result<StressSummary, StressError> {
    StressRun::new(&snapshot(banks), &read(spec))?.run()
}

fn point(value: f64) -> Band {
    Band {
        p02_5: value,
        median: value,
        p97_5: value,
    }
}

fn assert_point(band: Band, value: f64) {
    for number in [band.p02_5, band.median, band.p97_5] {
        assert!((number - value).abs() <= 1e-9, "{band:?}, not {value}");
    }
}

/// Thirty banks of very different sizes in three groups, that borrow and lend.
fn thirty_banks() -> Vec<InstitutionBalance> {
    let size = |i: usize| 1.5_f64.powi((i * 7 % 30) as i32) + i as f64;
    let of = |i: usize| {
        let owed = if i % 3 == 0 { 0.0 } else { size(i) };
        let lent = if i % 3 == 1 { 0.0 } else { size(i + 4) };
        let equity = 2.0 * (owed + lent) + 1.0;
        let assets = 3.0 * (owed + lent) + 10.0;
        let group = ["Public", "Private", "Foreign"][i % 3];
        bank(group, assets, assets + lent - owed - equity, owed, lent)
    };
    (0..30).map(of).collect()
}

fn everybody_loses(fraction: f64) -> Value {
    json!([{"type": "external_asset_loss", "target": {"scope": "all"}, "fraction": fraction}])
}

// ---- The whole set

#[test]
fn ac_001_a_withdrawal_and_a_funding_cut_are_not_supported_yet() {
    for (text, shock) in [
        (WITHDRAWAL, "deposit_withdrawal"),
        (FUNDING_CUT, "interbank_funding_cut"),
    ] {
        let spec = StressSpec::from_json(text).unwrap();
        let error = StressRun::new(&example(), &spec).unwrap_err();
        assert_eq!(error, StressError::NotSupportedYet { shock });
        assert_eq!(error.to_string(), format!("{shock} is not supported yet"));
    }
}

#[test]
fn ac_001_what_is_wrong_is_said_before_drawing() {
    let mut broken = example();
    broken.institutions[0].equity += 1.0;
    let spec = StressSpec::from_json(LOSS).unwrap();
    let error = StressRun::new(&broken, &spec).unwrap_err();
    assert!(matches!(error, StressError::Snapshot(_)), "{error}");

    let mut spec = StressSpec::from_json(LOSS).unwrap();
    spec.tolerance = 1.0;
    let error = StressRun::new(&example(), &spec).unwrap_err();
    assert!(matches!(error, StressError::Spec(_)), "{error}");
    spec.tolerance = 1e-9;
    spec.snapshot_date = "2026-09-30".into();
    let error = StressRun::new(&example(), &spec).unwrap_err();
    assert!(matches!(error, StressError::Spec(_)), "{error}");

    let banks = (0..3).map(|_| bank("A", 9e307, 1.0, 0.0, 0.0)).collect();
    let error = run(banks, &run_of(json!([]))).unwrap_err();
    assert!(error.to_string().contains("too large to add up"), "{error}");

    // B1 owes and is owed more than there is.
    let banks = vec![
        bank("A", 10.0, 1.0, 10.0, 9.0),
        bank("A", 10.0, 1.0, 1.0, 2.0),
    ];
    let error = run(banks, &run_of(json!([]))).unwrap_err();
    let is_infeasible = matches!(
        error,
        StressError::Reconstruction(ReconstructionError::Infeasible { .. })
    );
    assert!(is_infeasible, "{error}");
}

#[test]
fn ac_021_the_bytes_do_not_depend_on_the_threads() {
    let mut spec = run_of(everybody_loses(0.05));
    spec["ensemble_size"] = json!(200);
    spec["network"]["target_density"] = json!(0.1);
    let run = StressRun::new(&snapshot(thirty_banks()), &read(&spec)).unwrap();
    let written = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
        let summary = pool.unwrap().install(|| run.run().unwrap());
        serde_json::to_string(&summary).unwrap()
    };
    let alone = written(1);
    for threads in [2, 3, 8] {
        assert_eq!(written(threads), alone, "{threads} threads");
    }
    let summary = run.run().unwrap();
    let added = summary.contagion.debtrank_ratio;
    assert!(added.p02_5 < added.p97_5, "the networks differ: {added:?}");
}

#[test]
fn ac_022_a_network_that_does_not_finish_is_counted_and_leaves_the_ranges() {
    let mut spec = run_of(everybody_loses(0.05));
    spec["ensemble_size"] = json!(200);
    spec["network"]["target_density"] = json!(0.05);
    let complete = run(thirty_banks(), &spec).unwrap();
    assert_eq!(
        (complete.replicas.completed, complete.replicas.failed),
        (200, 0)
    );
    // The rounds that are enough for some networks and not for others.
    let some_fail = (1..50).find_map(|rounds| {
        spec["max_iterations"] = json!(rounds);
        let summary = run(thirty_banks(), &spec).ok()?;
        (summary.replicas.failed > 0).then_some(summary)
    });
    let summary = some_fail.unwrap();
    let replicas = &summary.replicas;
    assert!(replicas.completed > 0);
    assert_eq!(replicas.completed + replicas.failed, 200);
    assert_eq!(replicas.requested, 200);
    // More than a fortieth failed. Counted as zeros, they would be the low end of the ranges.
    assert!(replicas.failed > 200 / 20, "{replicas:?}");
    assert!(summary.contagion.debtrank_ratio.p02_5 > 0.0);
    let networks = &summary.convergence.networks;
    assert_eq!(networks.unconverged_replicas, replicas.failed);
    for flag in [Flag::UnconvergedReplicas, Flag::FailedReplicas] {
        assert!(summary.flags.contains(&flag) && !complete.flags.contains(&flag));
    }
}

#[test]
fn ac_022_a_failed_network_does_not_dilute_the_others() {
    // Everybody loses almost everything, so in every network somebody defaults.
    let mut spec = run_of(everybody_loses(0.9));
    spec["ensemble_size"] = json!(1_000);
    spec["network"]["target_density"] = json!(0.05);
    let mut some_fail = (1..50).filter_map(|rounds| {
        spec["max_iterations"] = json!(rounds);
        let summary = run(thirty_banks(), &spec).ok()?;
        (summary.replicas.failed > 0).then_some(summary)
    });
    let summary = some_fail.next().unwrap();
    assert!(summary.replicas.completed < 1_000);
    assert_eq!(summary.contagion.any_default_share, 1.0);
    assert!(summary.replicas.failed > 1_000 / 20);
    assert!(summary.contagion.defaults.p02_5 > 0.0);
    // The warning is about the networks that were asked for.
    assert!(!summary.flags.contains(&Flag::EnsembleBelow1000));
}

#[test]
fn ac_018_the_largest_error_is_that_of_the_payments() {
    // Each one owes 10 to the other and 10 to somebody else, and is left with 5. They end up paying half, and in each round
    // half of what was missing is still missing.
    let one = || InstitutionBalance {
        other_liabilities: 10.0,
        ..bank("A", 15.0, 0.0, 10.0, 10.0)
    };
    for tolerance in [1e-6, 1e-9] {
        let mut spec = run_of(json!([loss_of("B1", 10.0), loss_of("B2", 10.0)]));
        spec["tolerance"] = json!(tolerance);
        let summary = run(vec![one(), one()], &spec).unwrap();
        let error = summary.convergence.max_residual;
        assert!(
            error <= 1.01 * tolerance && error > tolerance / 2.01,
            "{error} with {tolerance}"
        );
        let unpaid = summary.contagion.unpaid_interbank_ratio.median;
        assert!((unpaid - 0.5).abs() <= 2.1 * tolerance, "{unpaid}");
    }
}

/// Two banks that owe 1,000 to each other. If the first one loses 2, they are short by half a unit each time around.
fn slow_ring() -> Vec<InstitutionBalance> {
    vec![
        bank("A", 10.0, 9.0, 1_000.0, 1_000.0),
        bank("A", 10.0, 9.5, 1_000.0, 1_000.0),
    ]
}

#[test]
fn ec_006_no_network_no_summary() {
    let mut spec = run_of(json!([loss_of("B1", 2.0)]));
    spec["max_iterations"] = json!(100);
    let error = run(slow_ring(), &spec).unwrap_err();
    let StressError::NoNetwork { replica, source } = &error else {
        panic!("expected NoNetwork, got {error:?}")
    };
    assert_eq!(*replica, 0);
    let NetworkFailure::Channel(ChannelError::NotConverged {
        channel,
        iterations,
        ..
    }) = source
    else {
        panic!("expected a channel, got {source:?}")
    };
    assert_eq!((*channel, *iterations), (Channel::Payments, 100));
    let message = error.to_string();
    assert!(
        message.contains("network 0: the payments did not settle"),
        "{message}"
    );
    spec["max_iterations"] = json!(10_000);
    let summary = run(slow_ring(), &spec).unwrap();
    assert_point(summary.contagion.defaults, 2.0);
    // The second one ends up paying the half unit that it has left, out of the 2,000.
    assert_point(
        summary.contagion.unpaid_interbank_ratio,
        1.0 - 0.5 / 2_000.0,
    );
}

#[test]
fn ec_006_a_network_that_cannot_be_built_is_the_reason_too() {
    let mut spec = run_of(json!([]));
    spec["max_iterations"] = json!(1);
    spec["network"] = json!({"method": "dense"});
    spec["ensemble_size"] = json!(1);
    let error = run(thirty_banks(), &spec).unwrap_err();
    let is_the_network = matches!(
        error,
        StressError::NoNetwork {
            source: NetworkFailure::Network(ReconstructionError::NotConverged { .. }),
            ..
        }
    );
    assert!(is_the_network, "{error}");
}

// ---- The summary

/// The same names and the same values. `serde_json` may read the last digit of a long decimal one step off.
fn assert_same(path: &str, value: &Value, expected: &Value) {
    match (value, expected) {
        (Value::Object(fields), Value::Object(others)) => {
            let names = |fields: &serde_json::Map<String, Value>| -> Vec<String> {
                fields.keys().cloned().collect()
            };
            assert_eq!(names(fields), names(others), "{path}");
            for (name, field) in fields {
                assert_same(&format!("{path}.{name}"), field, &others[name]);
            }
        }
        (Value::Array(values), Value::Array(others)) => {
            assert_eq!(values.len(), others.len(), "{path}");
            for (value, other) in values.iter().zip(others) {
                assert_same(path, value, other);
            }
        }
        (Value::Number(number), Value::Number(other)) if number.is_f64() && other.is_f64() => {
            let difference = number.as_f64().unwrap() - other.as_f64().unwrap();
            assert!(difference.abs() <= 1e-15, "{path}: {number}, not {other}");
        }
        _ => assert_eq!(value, expected, "{path}"),
    }
}

#[test]
fn ac_018_the_summary_of_the_example() {
    let spec = StressSpec::from_json(LOSS).unwrap();
    let summary = StressRun::new(&example(), &spec).unwrap().run().unwrap();
    let summary = serde_json::to_value(summary).unwrap();
    let mut expected: Value = serde_json::from_str(EXAMPLE).unwrap();
    let envelope = [
        "schema_version",
        "engine_version",
        "debtrank_version",
        "snapshot",
        "spec",
    ];
    for field in envelope {
        assert!(expected.as_object_mut().unwrap().remove(field).is_some());
    }
    assert_same("", &summary, &expected);
}

#[test]
fn ac_018_a_group_loses_over_its_own_equity() {
    // Three more banks that neither borrow nor lend, with an equity of 2 each.
    let mut banks = chain();
    banks.extend((0..3).map(|_| bank("Apart", 10.0, 8.0, 0.0, 0.0)));
    let target = json!({"scope": "group", "institution_group": "Apart"});
    let apart = json!({"type": "external_asset_loss", "target": target, "fraction": 0.1});
    let summary = run(banks, &run_of(json!([loss_of("B1", 15.0), apart]))).unwrap();
    let [apart, chain] = summary.groups.as_slice() else {
        panic!("{:?}", summary.groups)
    };
    assert_eq!(
        (apart.institution_group.as_str(), apart.institutions),
        ("Apart", 3)
    );
    assert!((apart.initial_loss_ratio - 0.5).abs() < 1e-12);
    assert_eq!(
        (apart.debtrank_ratio, apart.defaults),
        (point(0.0), point(0.0))
    );
    assert_eq!(
        (chain.institution_group.as_str(), chain.institutions),
        ("Chain", 3)
    );
    assert!((chain.initial_loss_ratio - 5.0 / 22.0).abs() < 1e-12);
    assert_point(chain.debtrank_ratio, 17.0 / 22.0);
    assert_eq!(chain.defaults, point(2.0));
    assert!((summary.direct.initial_loss_ratio - 8.0 / 28.0).abs() < 1e-12);
    assert_point(summary.contagion.debtrank_ratio, 17.0 / 28.0);
    assert_eq!(summary.contagion.any_default_share, 1.0);
}

#[test]
fn ac_013_ec_001_without_shocks_nothing_is_lost() {
    // B1 already had no equity, and pays nothing.
    let mut banks = chain();
    banks[0].external_assets = 70.0;
    let summary = run(banks, &run_of(json!([]))).unwrap();
    assert_eq!(summary.direct.insolvent_before_shock, 1);
    assert_eq!(summary.direct.initial_loss_ratio, 0.0);
    let contagion = &summary.contagion;
    assert_eq!(contagion.debtrank_ratio, point(0.0));
    assert_eq!(contagion.defaults, point(0.0));
    assert_eq!(contagion.any_default_share, 0.0);
    assert_eq!(contagion.unpaid_interbank_ratio, point(0.0));
    assert!(summary.flags.contains(&Flag::InsolventBeforeShock));
    // An equity of exactly 0 is no equity.
    let mut banks = chain();
    banks[0].external_assets = 95.0;
    let summary = run(banks, &run_of(json!([]))).unwrap();
    assert_eq!(summary.direct.insolvent_before_shock, 1);
}

/// Four banks where two borrowed `borrowed` in all and two lent `lent`.
fn with_gap(borrowed: f64, lent: f64) -> Vec<InstitutionBalance> {
    let half = |total: f64| total / 2.0;
    vec![
        bank("A", 1_000.0, 100.0, half(borrowed), 0.0),
        bank("A", 1_000.0, 100.0, half(borrowed), 0.0),
        bank("A", 1_000.0, 100.0, 0.0, half(lent)),
        bank("A", 1_000.0, 100.0, 0.0, half(lent)),
    ]
}

#[test]
fn ac_020_each_flag_at_its_limit_and_past_it() {
    let flags = |banks: Vec<InstitutionBalance>, networks: usize| {
        let mut spec = run_of(json!([]));
        spec["ensemble_size"] = json!(networks);
        run(banks, &spec).unwrap().flags
    };
    assert_eq!(flags(with_gap(100.0, 100.0), 1_000), []);
    assert_eq!(
        flags(with_gap(100.0, 100.0), 999),
        [Flag::EnsembleBelow1000]
    );
    let gap = [Flag::InterbankGapAbove25Percent];
    assert_eq!(flags(with_gap(100.0, 125.0), 1_000), []);
    assert_eq!(flags(with_gap(100.0, 126.0), 1_000), gap);
    assert_eq!(flags(with_gap(100.0, 75.0), 1_000), []);
    assert_eq!(flags(with_gap(100.0, 74.0), 1_000), gap);
    // Nobody borrowed, so the gap has no ratio.
    assert_eq!(flags(with_gap(0.0, 100.0), 1_000), gap);
    assert_eq!(flags(with_gap(0.0, 0.0), 1_000), []);
    let mut tiny = with_gap(100.0, 100.0);
    tiny[2].interbank_liabilities_total = 1e-11;
    assert_eq!(flags(tiny, 1_000), [Flag::InstitutionsBelowFloor]);
}

#[test]
fn ac_020_the_flags_have_the_names_of_the_contract() {
    let all = [
        Flag::EnsembleBelow1000,
        Flag::InterbankGapAbove25Percent,
        Flag::UnconvergedReplicas,
        Flag::FailedReplicas,
        Flag::InsolventBeforeShock,
        Flag::InstitutionsBelowFloor,
    ];
    let names = json!([
        "ensemble_below_1000",
        "interbank_gap_above_25_percent",
        "unconverged_replicas",
        "failed_replicas",
        "insolvent_before_shock",
        "institutions_below_floor"
    ]);
    assert_eq!(serde_json::to_value(all).unwrap(), names);
}

#[test]
fn ec_007_the_dense_method_gives_a_point() {
    let mut spec = run_of(everybody_loses(0.05));
    spec["network"] = json!({"method": "dense"});
    spec["ensemble_size"] = json!(1);
    let summary = run(thirty_banks(), &spec).unwrap();
    let added = summary.contagion.debtrank_ratio;
    assert!(added.median > 0.0);
    assert_eq!(added, point(added.median));
    assert_eq!(
        summary.contagion.defaults,
        point(summary.contagion.defaults.median)
    );
}

#[test]
fn ec_008_a_group_without_equity_is_counted_with_others() {
    // Three banks without equity, three that nobody hits, and the chain.
    let mut banks = chain();
    banks.extend((0..3).map(|_| bank("Apart", 10.0, 12.0, 0.0, 0.0)));
    banks.extend((0..4).map(|_| bank("Safe", 10.0, 8.0, 0.0, 0.0)));
    let summary = run(banks, &run_of(json!([loss_of("B1", 4.0)]))).unwrap();
    let [safe, others] = summary.groups.as_slice() else {
        panic!("{:?}", summary.groups)
    };
    assert_eq!(
        (safe.institution_group.as_str(), safe.institutions),
        ("Safe", 4)
    );
    assert_eq!(safe.initial_loss_ratio, 0.0);
    // The three without equity are counted, and add neither losses nor equity.
    assert_eq!(
        (others.institution_group.as_str(), others.institutions),
        ("Otros", 6)
    );
    assert!((others.initial_loss_ratio - 4.0 / 22.0).abs() < 1e-12);
    assert_point(others.debtrank_ratio, 17.0 / 22.0);
    assert_eq!(others.defaults, point(0.0));
    assert_eq!(summary.direct.insolvent_before_shock, 3);
}

#[test]
fn ec_002_a_system_without_equity_loses_nothing() {
    let banks = vec![bank("Apart", 10.0, 12.0, 0.0, 0.0); 3];
    let summary = run(banks, &run_of(everybody_loses(0.5))).unwrap();
    assert_eq!(summary.direct.initial_loss_ratio, 0.0);
    assert_eq!(summary.contagion.debtrank_ratio, point(0.0));
    let [others] = summary.groups.as_slice() else {
        panic!("{:?}", summary.groups)
    };
    assert_eq!(
        (others.institution_group.as_str(), others.institutions),
        ("Otros", 3)
    );
    assert_eq!(others.initial_loss_ratio, 0.0);
    assert_eq!(
        (others.debtrank_ratio, others.defaults),
        (point(0.0), point(0.0))
    );
}

// ---- SC-002: random balance sheets

mod properties {
    use proptest::prelude::*;
    use proptest::test_runner::FileFailurePersistence;

    use super::*;

    /// Whole amounts from 1 to 10^9, with as many small ones as large ones.
    fn uneven() -> impl Strategy<Value = f64> {
        (0.0..9.0).prop_map(|power: f64| 10_f64.powf(power).floor())
    }

    /// Banks of very different sizes. One in five does not borrow, one in five does not lend, and some have no equity.
    fn market() -> impl Strategy<Value = Vec<InstitutionBalance>> {
        let amount = || prop_oneof![1 => Just(0.0), 4 => uneven()];
        let bank = (uneven(), uneven(), amount(), amount(), uneven(), 0..4_usize);
        prop::collection::vec(bank, 2..=12).prop_map(|banks| {
            let one = |(assets, deposits, owed, lent, credit, group): (
                f64,
                f64,
                f64,
                f64,
                f64,
                usize,
            )| {
                let mut one = bank_of(group, assets + deposits + owed, deposits, owed, lent);
                one.private_credit = credit.min(one.external_assets);
                one
            };
            banks.into_iter().map(one).collect()
        })
    }

    fn bank_of(
        group: usize,
        assets: f64,
        deposits: f64,
        owed: f64,
        lent: f64,
    ) -> InstitutionBalance {
        bank(
            ["Public", "Private", "Foreign", "Other"][group],
            assets - lent.min(assets),
            deposits,
            owed,
            lent,
        )
    }

    /// How many had equity in this group of the summary. A name that is not there is part of `Otros`.
    fn banks_with_equity(
        banks: &[InstitutionBalance],
        groups: &[GroupSummary],
        name: &str,
    ) -> usize {
        let is_there = |bank: &str| groups.iter().any(|g| g.institution_group == bank);
        let is_in = |bank: &str| bank == name || (name == "Otros" && !is_there(bank));
        let all = snapshot(banks.to_vec()).institutions;
        let of_the_group = all.iter().filter(|b| is_in(&b.institution_group));
        of_the_group.filter(|b| b.equity > 0.0).count()
    }

    fn config() -> ProptestConfig {
        let regressions = "tests/stress.proptest-regressions";
        ProptestConfig {
            cases: 10_000,
            failure_persistence: Some(Box::new(FileFailurePersistence::Direct(regressions))),
            ..ProptestConfig::default()
        }
    }

    proptest! {
        #![proptest_config(config())]

        #[test]
        fn sc_002_a_summary_adds_up_and_the_unit_does_not_matter(
            banks in market(), fraction in 0.001..=1.0, density in 0.0..=1.0,
        ) {
            let shock = json!({"type": "private_credit_loss", "target": {"scope": "all"}, "fraction": fraction});
            let mut spec = run_of(json!([shock]));
            spec["ensemble_size"] = json!(3);
            spec["tolerance"] = json!(1e-9);
            spec["network"]["target_density"] = json!(density);
            let summary = match run(banks.clone(), &spec) {
                Ok(summary) => summary,
                Err(StressError::Reconstruction(ReconstructionError::Infeasible { .. })) => return Ok(()),
                Err(error) => return Err(TestCaseError::fail(error.to_string())),
            };
            let (direct, contagion) = (&summary.direct, &summary.contagion);
            prop_assert!(direct.initial_loss_ratio + contagion.debtrank_ratio.p97_5 <= 1.0 + 1e-12);
            let institutions: usize = summary.groups.iter().map(|group| group.institutions).sum();
            prop_assert_eq!(institutions, banks.len());
            for group in &summary.groups {
                let with_equity = banks_with_equity(&banks, &summary.groups, &group.institution_group);
                prop_assert!(with_equity >= 3 || summary.groups.len() == 1, "{group:?}");
            }
            let defaults: f64 = summary.groups.iter().map(|group| group.defaults.median).sum();
            prop_assert!(summary.groups.len() > 1 || defaults == contagion.defaults.median);
            for band in [contagion.debtrank_ratio, contagion.unpaid_interbank_ratio] {
                prop_assert!(0.0 <= band.p02_5 && band.p02_5 <= band.median);
                prop_assert!(band.median <= band.p97_5 && band.p97_5 <= 1.0);
            }

            // 1,024 is a power of two, so nothing is rounded and both runs have to match exactly.
            let scaled = banks.into_iter().map(|bank| InstitutionBalance {
                external_assets: bank.external_assets * 1_024.0,
                interbank_assets_total: bank.interbank_assets_total * 1_024.0,
                external_deposits: bank.external_deposits * 1_024.0,
                interbank_liabilities_total: bank.interbank_liabilities_total * 1_024.0,
                private_credit: bank.private_credit * 1_024.0,
                ..bank
            });
            prop_assert_eq!(run(scaled.collect(), &spec).unwrap(), summary);
        }
    }
}
