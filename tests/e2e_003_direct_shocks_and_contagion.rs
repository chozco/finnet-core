//! The 22 criteria of plan 003, from end to end and using only what is public. AC-012 and AC-014 are inside the crate: from
//! outside nobody chooses the network, nor sees by how much a bank is short.

#[path = "common/banks.rs"]
mod banks;

use banks::{bank, chain, loss_of, read, run_of, snapshot};
use finnet_core::contracts::{InstitutionBalance, InstitutionMarginSnapshot};
use finnet_core::ensemble::Band;
use finnet_core::spec::{SpecError, StressSpec};
use finnet_core::stress::{Flag, StressError, StressRun, StressSummary};
use serde_json::{json, Value};

const SPECS: [&str; 3] = [
    include_str!("fixtures/stress-spec.example.json"),
    include_str!("fixtures/stress-spec-quita-y-retiro.example.json"),
    include_str!("fixtures/stress-spec-corte-del-call.example.json"),
];
const SNAPSHOT: &str = include_str!("fixtures/institution-margin-snapshot.example.json");
const SUMMARY: &str = include_str!("fixtures/ensemble-contagion-summary.example.json");

fn run(banks: Vec<InstitutionBalance>, spec: &Value) -> StressSummary {
    let run = StressRun::new(&snapshot(banks), &read(spec)).unwrap();
    run.run().unwrap()
}

fn is_accepted(spec: &Value) -> bool {
    StressSpec::from_json(&spec.to_string()).is_ok()
}

fn close(value: f64, expected: f64) -> bool {
    (value - expected).abs() <= 1e-9
}

/// The figures of a hand-solved case: initial loss, what the network adds, defaults and unpaid share.
fn assert_case(name: &str, summary: &StressSummary, expected: (f64, f64, f64, f64)) {
    let (initial, added, defaults, unpaid) = expected;
    let found = summary.direct.initial_loss_ratio;
    assert!(close(found, initial), "{name}, initial loss: {found}");
    let contagion = &summary.contagion;
    for (what, band, expected) in [
        ("network", contagion.debtrank_ratio, added),
        ("defaults", contagion.defaults, defaults),
        ("unpaid", contagion.unpaid_interbank_ratio, unpaid),
    ] {
        let Band {
            p02_5,
            median,
            p97_5,
        } = band;
        let is_right = [p02_5, median, p97_5]
            .iter()
            .all(|value| close(*value, expected));
        assert!(is_right, "{name}, {what}: {band:?}, not {expected}");
    }
}

/// U owes 10 to V, with the holdings of section E of the hand-solved cases.
fn u_and_v() -> Vec<InstitutionBalance> {
    let mut u = bank("A", 100.0, 70.0, 10.0, 0.0);
    u.sovereign_securities = 20.0;
    u.central_bank_securities = 20.0;
    u.private_credit = 30.0;
    u.public_sector_loans = 10.0;
    let mut v = bank("A", 50.0, 40.0, 0.0, 10.0);
    v.sovereign_securities = 20.0;
    v.private_credit = 20.0;
    vec![u, v]
}

fn credit(fraction: f64) -> Value {
    json!({"type": "private_credit_loss", "target": {"scope": "all"}, "fraction": fraction})
}

fn haircuts(with_loans: bool) -> Value {
    json!([
        {"type": "security_haircut", "fraction": 0.25, "include_public_sector_loans": with_loans},
        {"type": "central_bank_haircut", "fraction": 0.5}
    ])
}

#[test]
fn ac_001_the_contracts_examples_are_read_and_one_runs() {
    let snapshot = InstitutionMarginSnapshot::from_json(SNAPSHOT).unwrap();
    let ends = SPECS.map(|text| {
        let spec = StressSpec::from_json(text).unwrap();
        let run = StressRun::new(&snapshot, &spec);
        run.map(|_| ()).map_err(|error| error.to_string())
    });
    let not_yet = |shock: &str| Err(format!("{shock} is not supported yet"));
    let expected = [
        Ok(()),
        not_yet("deposit_withdrawal"),
        not_yet("interbank_funding_cut"),
    ];
    assert_eq!(ends, expected);
}

#[test]
fn ac_002_to_ac_004_a_run_that_is_not_complete_is_rejected() {
    for text in SPECS {
        let spec: Value = serde_json::from_str(text).unwrap();
        for field in spec.as_object().unwrap().keys() {
            let mut incomplete = spec.clone();
            incomplete.as_object_mut().unwrap().remove(field);
            let error = StressSpec::from_json(&incomplete.to_string()).unwrap_err();
            assert_eq!(error.to_string(), format!("{field}: is missing"));
        }
        let mut more = spec.clone();
        more["comment"] = json!("");
        assert!(!is_accepted(&more));
    }
    let with = |field: &str, value: Value| {
        let mut spec = run_of(haircuts(true));
        spec[field] = value;
        is_accepted(&spec)
    };
    assert!(with("tolerance", json!(1e-6)) && !with("tolerance", json!(1.000001e-6)));
    assert!(with("ensemble_size", json!(1)) && !with("ensemble_size", json!(0)));
    assert!(!with("price_impact", Value::Null));
    assert!(!with("exercise_central_bank_puts", Value::Null));
    assert!(is_accepted(&run_of(json!([credit(1.0)]))));
    assert!(!is_accepted(&run_of(json!([credit(1.0 + f64::EPSILON)]))));
    let mut needless = run_of(json!([credit(1.0)]));
    needless["price_impact"] = json!({"per_fraction_sold": 0.3});
    assert!(!is_accepted(&needless));
}

#[test]
fn ac_005_a_run_for_other_balance_sheets_is_rejected() {
    let code = |spec: &Value| match StressRun::new(&snapshot(u_and_v()), &read(spec)) {
        Err(StressError::Spec(error)) => error.code(),
        other => panic!("expected a SpecError, got {other:?}"),
    };
    let mut other_date = run_of(json!([]));
    other_date["snapshot_date"] = json!("2026-09-30");
    assert_eq!(code(&other_date), "DATE_MISMATCH");
    assert_eq!(code(&run_of(json!([loss_of("B9", 1.0)]))), "UNKNOWN_TARGET");
    // 40 of securities in thousands, at 1,000 for a dollar, are 40 dollars.
    let fall = |per_usd_sold: f64| {
        let mut spec = run_of(haircuts(true));
        spec["price_impact"] = json!({"per_usd_sold": per_usd_sold, "exchange_rate": 1_000.0});
        StressRun::new(&snapshot(u_and_v()), &read(&spec)).map(|_| ())
    };
    assert_eq!(fall(1.0 / 40.0), Ok(()));
    let error = StressError::Spec(SpecError::ImpactOutOfRange { fall: 2.0 });
    assert_eq!(fall(1.0 / 20.0), Err(error));
}

#[test]
fn ac_006_ac_009_ac_015_the_hand_solved_cases() {
    for (name, loss, expected) in [
        ("A1", 4.0, (2.0 / 11.0, 17.0 / 22.0, 0.0, 0.0)),
        ("A2", 15.0, (5.0 / 22.0, 17.0 / 22.0, 2.0, 13.0 / 35.0)),
    ] {
        let summary = run(chain(), &run_of(json!([loss_of("B1", loss)])));
        assert_case(name, &summary, expected);
    }

    // The core owes 10 to B2 and 10 to B3. B4 and B5 owe it 10 each.
    let star = || {
        vec![
            bank("A", 100.0, 80.0, 20.0, 20.0),
            bank("A", 40.0, 40.0, 0.0, 10.0),
            bank("A", 40.0, 40.0, 0.0, 10.0),
            bank("A", 50.0, 30.0, 10.0, 0.0),
            bank("A", 50.0, 30.0, 10.0, 0.0),
        ]
    };
    for (name, bank, loss, expected) in [
        ("C1", "B1", 32.0, (1.0 / 3.0, 1.0 / 3.0, 1.0, 0.3)),
        ("C2", "B4", 15.0, (1.0 / 6.0, 1.0 / 3.0, 1.0, 0.125)),
    ] {
        let summary = run(star(), &run_of(json!([loss_of(bank, loss)])));
        assert_case(name, &summary, expected);
    }

    for (name, shocks, expected) in [
        (
            "E1",
            json!([credit(1.0 / 3.0)]),
            (5.0 / 12.0, 0.125, 0.0, 0.0),
        ),
        ("E2", haircuts(true), (9.0 / 16.0, 7.0 / 32.0, 0.0, 0.0)),
        ("E2 bis", haircuts(false), (0.5, 3.0 / 16.0, 0.0, 0.0)),
    ] {
        assert_case(name, &run(u_and_v(), &run_of(shocks)), expected);
    }
}

#[test]
fn ac_007_nobody_loses_more_than_it_has() {
    let mut w = bank("A", 10.0, 5.0, 15.0, 20.0);
    w.private_credit = 5.0;
    let banks = vec![
        bank("A", 50.0, 20.0, 20.0, 0.0),
        w,
        bank("A", 10.0, 10.0, 0.0, 15.0),
    ];
    let target = json!({"scope": "institution", "institution_id": "B2"});
    let all_the_credit = json!({"type": "private_credit_loss", "target": target, "fraction": 1.0});
    let summary = run(banks, &run_of(json!([loss_of("B2", 10.0), all_the_credit])));
    assert_case("E3", &summary, (2.0 / 7.0, 3.0 / 7.0, 0.0, 0.0));
}

#[test]
fn ac_007_shocks_on_one_asset_take_that_asset_at_most() {
    // Two of 60 % take the 30 of credit and not 36, out of an equity of 40.
    let mut lender = bank("A", 100.0, 60.0, 0.0, 0.0);
    lender.private_credit = 30.0;
    let twice = json!([credit(0.6), credit(0.6)]);
    let summary = run(vec![lender.clone(), lender], &run_of(twice));
    assert_eq!(summary.direct.initial_loss_ratio, 0.75);
}

#[test]
fn ac_008_ac_019_only_the_group_that_is_hit_loses() {
    // 5, 3, 2 and 1 banks, and nobody borrows.
    let groups = [("Big", 5), ("Hit", 3), ("Few", 2), ("Lone", 1)];
    let banks = groups
        .iter()
        .flat_map(|(name, size)| vec![bank(name, 10.0, 6.0, 0.0, 0.0); *size]);
    let target = json!({"scope": "group", "institution_group": "Hit"});
    let shock = json!({"type": "external_asset_loss", "target": target, "fraction": 0.1});
    let summary = run(banks.collect(), &run_of(json!([shock])));
    let found: Vec<(&str, usize, f64)> = summary
        .groups
        .iter()
        .map(|group| {
            (
                group.institution_group.as_str(),
                group.institutions,
                group.initial_loss_ratio,
            )
        })
        .collect();
    assert_eq!(
        found,
        [("Big", 5, 0.0), ("Hit", 3, 0.25), ("Otros", 3, 0.0)]
    );
}

#[test]
fn ac_019_a_group_with_one_bank_with_equity_is_not_published() {
    let mut banks = vec![bank("Big", 10.0, 6.0, 0.0, 0.0); 4];
    banks.extend(vec![bank("Next", 10.0, 6.0, 0.0, 0.0); 3]);
    // Three banks, and only the last one has equity: the others have exactly 0.
    banks.extend(vec![bank("Alone", 10.0, 10.0, 0.0, 0.0); 2]);
    banks.push(bank("Alone", 10.0, 8.0, 0.0, 0.0));
    let summary = run(banks, &run_of(json!([loss_of("B10", 1.0)])));
    let found: Vec<(&str, usize, f64)> = summary
        .groups
        .iter()
        .map(|g| {
            (
                g.institution_group.as_str(),
                g.institutions,
                g.initial_loss_ratio,
            )
        })
        .collect();
    // 1 over the 2 of that bank and the 12 of the three that join it.
    assert_eq!(found, [("Big", 4, 0.0), ("Otros", 6, 1.0 / 14.0)]);
    assert_eq!(summary.direct.insolvent_before_shock, 2);
}

#[test]
fn ac_010_the_rank_of_the_other_liabilities_decides_who_falls() {
    let mut banks = chain();
    banks[0].external_deposits = 65.0;
    banks[0].other_liabilities = 10.0;
    for (rank, expected) in [
        ("pari_passu", (5.0 / 22.0, 17.0 / 22.0, 1.0, 4.0 / 21.0)),
        ("senior", (5.0 / 22.0, 17.0 / 22.0, 2.0, 13.0 / 35.0)),
    ] {
        let mut spec = run_of(json!([loss_of("B1", 15.0)]));
        spec["other_liabilities_rank"] = json!(rank);
        assert_case(rank, &run(banks.clone(), &spec), expected);
    }
}

#[test]
fn ac_011_the_external_node_always_pays() {
    // B2 lent 10. B1 took 4, and nobody else borrowed.
    let banks = vec![
        bank("A", 20.0, 10.0, 4.0, 0.0),
        bank("A", 10.0, 15.0, 0.0, 10.0),
    ];
    let summary = run(banks, &run_of(json!([loss_of("B1", 8.0)])));
    assert_case("F1", &summary, (6.0 / 11.0, 4.0 / 11.0, 1.0, 0.5));
}

#[test]
fn ac_013_ac_016_what_was_broken_is_not_the_shocks_doing() {
    let mut banks = chain();
    banks[0].external_assets = 70.0;
    let without = run(banks.clone(), &run_of(json!([])));
    assert_case("A4", &without, (0.0, 0.0, 0.0, 0.0));
    assert_eq!(without.direct.insolvent_before_shock, 1);
    // A blow on the bank without equity changes nothing: it already paid nothing.
    let hit = run(banks, &run_of(json!([loss_of("B1", 5.0)])));
    assert_case("A4 with a blow on B1", &hit, (0.0, 0.0, 0.0, 0.0));
}

#[test]
fn ac_017_a_larger_shock_never_loses_less() {
    let lost = |amount: f64| {
        let summary = run(chain(), &run_of(json!([loss_of("B1", amount)])));
        summary.direct.initial_loss_ratio + summary.contagion.debtrank_ratio.median
    };
    let losses: Vec<f64> = (1..=10).map(|step| lost(f64::from(step) * 0.6)).collect();
    assert!(
        losses.windows(2).all(|pair| pair[1] >= pair[0] - 1e-9),
        "{losses:?}"
    );
    assert!(losses[0] < losses[9]);
}

#[test]
fn ac_018_the_summary_of_the_contracts_example() {
    let snapshot = InstitutionMarginSnapshot::from_json(SNAPSHOT).unwrap();
    let spec = StressSpec::from_json(SPECS[0]).unwrap();
    let summary = StressRun::new(&snapshot, &spec).unwrap().run().unwrap();
    // The example has the last digit rounded in the same way after being read twice.
    let expected: Value = serde_json::from_str(SUMMARY).unwrap();
    let summary = serde_json::to_value(summary).unwrap();
    let read_again: Value = serde_json::from_str(&summary.to_string()).unwrap();
    for (block, value) in read_again.as_object().unwrap() {
        assert_eq!(value, &expected[block], "{block}");
    }
    assert_eq!(read_again.as_object().unwrap().len(), 8);
}

#[test]
fn ac_020_the_flags_are_where_they_belong() {
    let flags = |lent: f64, networks: usize| {
        let banks = vec![
            bank("A", 90.0, 10.0, 8.0, 0.0),
            bank("A", 90.0, 10.0, 0.0, lent / 2.0),
            bank("A", 90.0, 10.0, 0.0, lent / 2.0),
        ];
        let mut spec = run_of(json!([]));
        spec["ensemble_size"] = json!(networks);
        run(banks, &spec).flags
    };
    assert_eq!(flags(10.0, 1_000), []);
    assert_eq!(flags(10.0, 999), [Flag::EnsembleBelow1000]);
    assert_eq!(flags(10.5, 1_000), [Flag::InterbankGapAbove25Percent]);
}

/// Twelve banks of different sizes, half of them borrowers and half lenders.
fn twelve_banks() -> Vec<InstitutionBalance> {
    let of = |i: usize| {
        let size = 3.0_f64.powi((i * 5 % 12) as i32 / 2) + i as f64;
        let (owed, lent) = if i % 2 == 0 { (size, 0.0) } else { (0.0, size) };
        bank("A", 3.0 * size, 2.5 * size - owed + lent, owed, lent)
    };
    (0..12).map(of).collect()
}

#[test]
fn ac_021_the_same_bytes_with_any_number_of_threads() {
    let shock =
        json!({"type": "external_asset_loss", "target": {"scope": "all"}, "fraction": 0.02});
    let mut spec = run_of(json!([shock, loss_of("B1", 1.0)]));
    spec["ensemble_size"] = json!(300);
    spec["network"]["target_density"] = json!(0.2);
    let written = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
        let summary = pool.unwrap().install(|| run(twelve_banks(), &spec));
        serde_json::to_string(&summary).unwrap()
    };
    let alone = written(1);
    for threads in [2, 3, 8] {
        assert_eq!(written(threads), alone, "{threads} threads");
    }
}

#[test]
fn ac_022_the_networks_that_do_not_finish_are_counted() {
    let mut spec = run_of(json!([loss_of("B1", 1.0)]));
    spec["ensemble_size"] = json!(300);
    spec["network"]["target_density"] = json!(0.2);
    let mut some = (1..60).filter_map(|rounds| {
        spec["max_iterations"] = json!(rounds);
        let run = StressRun::new(&snapshot(twelve_banks()), &read(&spec)).unwrap();
        run.run().ok().filter(|summary| summary.replicas.failed > 0)
    });
    let summary = some.next().unwrap();
    assert!((1..300).contains(&summary.replicas.failed));
    assert_eq!(summary.replicas.completed + summary.replicas.failed, 300);
    assert_eq!(
        summary.convergence.networks.unconverged_replicas,
        summary.replicas.failed
    );
    assert!(summary.flags.contains(&Flag::FailedReplicas));
}
