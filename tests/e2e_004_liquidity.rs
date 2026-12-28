//! The 24 criteria of plan 004, from end to end and using only what is public. The ring of the cut (case I2) is inside the
//! crate: from outside nobody chooses the network.

#[path = "common/banks.rs"]
mod banks;
#[path = "common/cash.rs"]
mod cash;

use banks::{bank, chain, loss_of, read, run_of, snapshot};
use cash::{cut, withdrawal};
use finnet_core::contracts::{InstitutionBalance, InstitutionMarginSnapshot};
use finnet_core::ensemble::Band;
use finnet_core::spec::StressSpec;
use finnet_core::stress::{Flag, StressError, StressRun, StressSummary};
use serde_json::{json, Value};

const SNAPSHOT: &str = include_str!("fixtures/institution-margin-snapshot.example.json");
const LOSS: &str = include_str!("fixtures/stress-spec.example.json");
const WITHDRAWAL: &str = include_str!("fixtures/stress-spec-quita-y-retiro.example.json");
const CUT: &str = include_str!("fixtures/stress-spec-corte-del-call.example.json");
const SUMMARY: &str = include_str!("fixtures/ensemble-contagion-summary.example.json");

/// A run with puts and, unless it says another one, an impact of 1/2.
fn spec_of(shocks: Value) -> Value {
    let mut spec = run_of(shocks);
    spec["price_impact"] = json!({"per_fraction_sold": 0.5});
    spec["exercise_central_bank_puts"] = json!(true);
    spec
}

fn run(banks: Vec<InstitutionBalance>, spec: &Value) -> StressSummary {
    let run = StressRun::new(&snapshot(banks), &read(spec)).unwrap();
    run.run().unwrap()
}

fn only(bank: &str, mut shock: Value) -> Value {
    shock["target"] = json!({"scope": "institution", "institution_id": bank});
    shock
}

fn haircut() -> Value {
    json!({"type": "security_haircut", "fraction": 0.25, "include_public_sector_loans": false})
}

/// What a bank has: free pesos, reserves in pesos, free dollars, reserves in dollars, the central bank's securities, public
/// debt and the rest. And its deposits in pesos and in dollars, and what it owes and is owed.
fn balance(assets: [f64; 7], deposits: [f64; 2], call: [f64; 2]) -> InstitutionBalance {
    let mut one = bank(
        "A",
        assets.iter().sum(),
        deposits[0] + deposits[1],
        call[0],
        call[1],
    );
    one.liquid_assets = assets[..4].iter().sum();
    one.central_bank_reserves = assets[1] + assets[3];
    one.foreign_currency_liquid_assets = assets[2] + assets[3];
    one.foreign_currency_central_bank_reserves = assets[3];
    one.central_bank_securities = assets[4];
    one.sovereign_securities = assets[5];
    one.foreign_currency_deposits = deposits[1];
    one
}

fn simple(
    pesos: f64,
    securities: f64,
    rest: f64,
    deposits: f64,
    call: [f64; 2],
) -> InstitutionBalance {
    balance(
        [pesos, 0.0, 0.0, 0.0, 0.0, securities, rest],
        [deposits, 0.0],
        call,
    )
}

const NO_CALL: [f64; 2] = [0.0, 0.0];

/// N of the cases G and H: 60 of public debt and 20 of equity.
fn n() -> InstitutionBalance {
    simple(0.0, 60.0, 0.0, 40.0, NO_CALL)
}

struct Figures {
    initial: f64,
    sales: f64,
    book: f64,
    network: f64,
    sold: f64,
    price: f64,
    puts: f64,
    short: f64,
    cut_unpaid: f64,
    defaults: f64,
}

/// Everything at zero, to write only what is not.
const NONE: Figures = Figures {
    initial: 0.0,
    sales: 0.0,
    book: 0.0,
    network: 0.0,
    sold: 0.0,
    price: 0.0,
    puts: 0.0,
    short: 0.0,
    cut_unpaid: 0.0,
    defaults: 0.0,
};

fn assert_case(name: &str, summary: &StressSummary, expected: Figures) {
    let (liquidity, contagion) = (&summary.liquidity, &summary.contagion);
    let initial = summary.direct.initial_loss_ratio;
    assert!(
        (initial - expected.initial).abs() <= 1e-9,
        "{name}, initial: {initial}"
    );
    for (what, band, expected) in [
        ("sales", liquidity.fire_sale_loss_ratio, expected.sales),
        (
            "at book",
            liquidity.fire_sale_loss_ratio_at_book,
            expected.book,
        ),
        ("network", contagion.debtrank_ratio, expected.network),
        ("sold", liquidity.fraction_sold, expected.sold),
        ("price", liquidity.price_change, expected.price),
        ("puts", liquidity.puts_exercised_ratio, expected.puts),
        (
            "short",
            liquidity.institutions_short_of_cash,
            expected.short,
        ),
        (
            "cut",
            liquidity.funding_cut_unpaid_ratio,
            expected.cut_unpaid,
        ),
        ("defaults", contagion.defaults, expected.defaults),
    ] {
        let Band {
            p02_5,
            median,
            p97_5,
        } = band;
        for value in [p02_5, median, p97_5] {
            assert!(
                (value - expected).abs() <= 1e-9,
                "{name}, {what}: {band:?}, not {expected}"
            );
        }
    }
}

/// D1 to D3: the pesos of the first bank.
fn case_d(pesos: f64) -> Vec<InstitutionBalance> {
    vec![
        simple(pesos, 40.0, 60.0 - pesos, 80.0, NO_CALL),
        simple(30.0, 40.0, 30.0, 80.0, NO_CALL),
        simple(10.0, 20.0, 70.0, 90.0, NO_CALL),
    ]
}

fn withdrawals_of_d1() -> Vec<Value> {
    let of = |bank, fraction| only(bank, withdrawal(fraction));
    vec![of("B1", 0.25), of("B2", 0.25), of("B3", 1.0 / 9.0)]
}

fn m_of_g1() -> InstitutionBalance {
    balance(
        [1.0, 30.0, 20.0, 10.0, 2.0, 40.0, 47.0],
        [100.0, 30.0],
        NO_CALL,
    )
}

fn g3() -> StressSummary {
    let m = balance(
        [1.0, 30.0, 7.0, 10.0, 2.0, 40.0, 130.0],
        [100.0, 100.0],
        NO_CALL,
    );
    run(vec![m, n()], &spec_of(json!([only("B1", withdrawal(0.3))])))
}

/// M and Y, with an impact of 100 %.
fn case_j(leaves: f64) -> StressSummary {
    let mut spec = spec_of(json!([only("B1", withdrawal(leaves))]));
    spec["price_impact"] = json!({"per_fraction_sold": 1.0});
    let banks = vec![
        simple(0.0, 100.0, 50.0, 100.0, NO_CALL),
        simple(0.0, 0.0, 50.0, 0.0, NO_CALL),
    ];
    run(banks, &spec)
}

/// T, U, A and C.
fn i1() -> StressSummary {
    let banks = vec![
        simple(10.0, 0.0, 15.0, 5.0, [10.0, 0.0]),
        simple(5.0, 0.0, 25.0, 15.0, [10.0, 0.0]),
        simple(0.0, 40.0, 23.0, 30.0, [33.0, 20.0]),
        simple(0.0, 60.0, 7.0, 80.0, [0.0, 33.0]),
    ];
    run(banks, &spec_of(json!([cut(1.0), loss_of("B2", 5.0)])))
}

#[test]
fn ac_001_the_examples_with_cash_shocks_are_run() {
    let snapshot = InstitutionMarginSnapshot::from_json(SNAPSHOT).unwrap();
    for text in [WITHDRAWAL, CUT] {
        let spec = StressSpec::from_json(text).unwrap();
        let summary = StressRun::new(&snapshot, &spec).unwrap().run().unwrap();
        assert_eq!(summary.replicas.completed, 1_000);
        // The block has the seven names of the contract.
        let expected: Value = serde_json::from_str(SUMMARY).unwrap();
        let names =
            |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
        let found = serde_json::to_value(&summary.liquidity).unwrap();
        assert_eq!(names(&found), names(&expected["liquidity"]));
    }
}

#[test]
fn ac_002_ac_020_a_loss_that_reaches_the_cash_and_the_securities() {
    let mut m = balance(
        [8.0, 8.0, 2.0, 2.0, 10.0, 30.0, 40.0],
        [81.0, 0.0],
        [0.0, 56.0],
    );
    m.sovereign_securities_at_cost = 12.0;
    let banks = vec![
        m,
        simple(0.0, 0.0, 96.0, 0.0, [56.0, 0.0]),
        simple(0.0, 20.0, 5.0, 20.0, NO_CALL),
    ];
    let spec = spec_of(json!([loss_of("B1", 55.0), only("B1", withdrawal(0.3))]));
    let expected = Figures {
        initial: 11.0 / 24.0,
        sales: 17.0 / 480.0,
        book: 67.0 / 2400.0,
        sold: 0.2,
        price: -0.1,
        ..NONE
    };
    assert_case("K1", &run(banks, &spec), expected);
}

#[test]
fn ac_003_ac_005_the_reserves_and_the_dollars() {
    let of = |release: &str| {
        let mut leaves = only("B1", withdrawal(0.3));
        leaves["reserve_release"] = json!(release);
        run(vec![m_of_g1(), n()], &spec_of(json!([leaves])))
    };
    let expected = Figures {
        sales: 0.25,
        book: 0.25,
        sold: 0.2,
        price: -0.1,
        ..NONE
    };
    assert_case("G1", &of("proportional"), expected);
    assert_case("G2", &of("full"), NONE);
}

#[test]
fn ac_004_two_withdrawals_of_sixty_are_one_of_a_hundred() {
    let result = |shocks: Value| run(vec![m_of_g1(), n()], &spec_of(shocks));
    let twice = result(json!([withdrawal(0.6), withdrawal(0.6)]));
    assert_eq!(twice, result(json!([withdrawal(1.0)])));
    assert_ne!(twice, result(json!([withdrawal(0.6)])));
}

#[test]
fn ac_005_ac_018_short_of_dollars_and_no_default() {
    let expected = Figures {
        sales: 0.5,
        book: 0.5,
        sold: 0.4,
        price: -0.2,
        short: 1.0,
        ..NONE
    };
    assert_case("G3", &g3(), expected);
}

#[test]
fn ac_006_ac_020_the_puts() {
    let mut m = simple(2.0, 40.0, 78.0, 100.0, NO_CALL);
    (m.central_bank_puts, m.sovereign_securities_at_cost) = (10.0, 16.0);
    let holder = InstitutionBalance {
        sovereign_securities_at_cost: 60.0,
        ..n()
    };
    let mut spec = spec_of(json!([only("B1", withdrawal(0.3))]));
    let banks = vec![m, holder];
    let expected = Figures {
        sales: 9.0 / 40.0,
        book: 1.0 / 20.0,
        sold: 0.2,
        price: -0.1,
        puts: 0.1,
        ..NONE
    };
    assert_case("H1", &run(banks.clone(), &spec), expected);
    spec["exercise_central_bank_puts"] = json!(false);
    let without = run(banks, &spec).liquidity;
    assert_eq!(without.puts_exercised_ratio.median, 0.0);
    assert!(without.fraction_sold.median > 0.3);

    let mut m = balance([7.5, 0.0, 1.5, 0.0, 0.0, 40.0, 71.0], [50.0, 50.0], NO_CALL);
    m.central_bank_puts = 30.0;
    let spec = spec_of(json!([haircut(), only("B1", withdrawal(0.3))]));
    let expected = Figures {
        initial: 0.625,
        sales: 27.0 / 160.0,
        book: 27.0 / 160.0,
        sold: 0.2,
        price: -0.1,
        puts: 0.1,
        ..NONE
    };
    assert_case("H2", &run(vec![m, n()], &spec), expected);
}

#[test]
fn ac_007_the_put_goes_before_what_was_collected() {
    let mut m = simple(0.0, 40.0, 20.0, 50.0, [0.0, 10.0]);
    m.central_bank_puts = 10.0;
    let banks = vec![
        simple(10.0, 0.0, 20.0, 0.0, [10.0, 0.0]),
        m,
        simple(2.0, 60.0, 58.0, 100.0, NO_CALL),
    ];
    let spec = spec_of(json!([cut(1.0), withdrawal(0.2)]));
    let expected = Figures {
        // 1/6 if the bank used first what it collects.
        sales: 0.15,
        book: 0.15,
        sold: 0.2,
        price: -0.1,
        puts: 0.1,
        ..NONE
    };
    assert_case("H3", &run(banks, &spec), expected);
}

#[test]
fn ac_008_deposits_go_before_the_cut() {
    let banks = vec![
        balance(
            [12.0, 0.0, 5.0, 0.0, 0.0, 0.0, 48.0],
            [50.0, 0.0],
            [5.0, 0.0],
        ),
        simple(0.0, 0.0, 15.0, 10.0, [0.0, 5.0]),
    ];
    let spec = spec_of(json!([cut(1.0), only("B1", withdrawal(0.2))]));
    let expected = Figures {
        short: 1.0,
        cut_unpaid: 0.6,
        ..NONE
    };
    assert_case("I3", &run(banks, &spec), expected);
}

#[test]
fn ac_009_exactly_enough_and_one_less() {
    let sold = |pesos: f64| {
        let first = simple(pesos, 40.0, 60.0, 80.0, NO_CALL);
        let spec = spec_of(json!([only("B1", withdrawal(0.25))]));
        run(vec![first, n()], &spec).liquidity.fraction_sold.median
    };
    assert_eq!(sold(20.0), 0.0);
    // x (1 - x / 200) = 1.
    assert!((sold(19.0) * 100.0 - (100.0 - 9_800.0_f64.sqrt())).abs() <= 1e-9);
}

#[test]
fn ac_010_ac_013_the_forced_sales() {
    let d1 = || Figures {
        sales: 0.2,
        book: 0.2,
        sold: 0.2,
        price: -0.1,
        ..NONE
    };
    let mut spec = spec_of(json!(withdrawals_of_d1()));
    assert_case("D1", &run(case_d(2.0), &spec), d1());
    // 100 securities of 1,000 pesos, at 1,000 pesos for a dollar.
    spec["price_impact"] = json!({"per_usd_sold": 0.005, "exchange_rate": 1000.0});
    assert_case("D1 per dollar", &run(case_d(2.0), &spec), d1());

    let mut shocks = withdrawals_of_d1();
    shocks.push(haircut());
    let expected = Figures {
        initial: 0.5,
        sales: 0.15,
        book: 0.15,
        ..d1()
    };
    assert_case("D2", &run(case_d(6.5), &spec_of(json!(shocks))), expected);

    let spec = spec_of(json!([only("B1", withdrawal(0.625))]));
    let expected = Figures {
        sales: 0.4,
        book: 0.4,
        sold: 0.4,
        price: -0.2,
        short: 1.0,
        ..NONE
    };
    assert_case("D3", &run(case_d(2.0), &spec), expected);
}

#[test]
fn ac_011_ac_015_the_cut_is_collected_and_what_is_left_is_owed() {
    let expected = Figures {
        initial: 1.0 / 11.0,
        sales: 2.0 / 11.0,
        book: 2.0 / 11.0,
        network: 1.0 / 11.0,
        sold: 0.2,
        price: -0.1,
        short: 1.0,
        cut_unpaid: 5.0 / 53.0,
        ..NONE
    };
    assert_case("I1", &i1(), expected);
}

#[test]
fn ac_012_ac_018_the_fewest_sales_and_a_price_of_zero() {
    let expected = Figures {
        sales: 0.3,
        book: 0.3,
        sold: 0.3,
        price: -0.3,
        ..NONE
    };
    assert_case("J1", &case_j(0.21), expected);
    let expected = Figures {
        sales: 0.5,
        book: 0.5,
        sold: 1.0,
        price: -1.0,
        short: 1.0,
        defaults: 1.0,
        ..NONE
    };
    assert_case("J2", &case_j(0.26), expected);
}

/// Banks of three groups that borrow and lend, with little cash.
fn market() -> Vec<InstitutionBalance> {
    let one = |i: usize| {
        let size = 10.0 + (i * 7 % 24) as f64;
        let owed = if i % 3 == 0 { 0.0 } else { size };
        let lent = if i % 3 == 1 { 0.0 } else { size };
        let mut one = balance(
            [
                size / 8.0,
                size / 8.0,
                size / 16.0,
                size / 16.0,
                0.0,
                size * (i % 4) as f64 / 2.0,
                3.0 * size,
            ],
            [2.0 * size, size],
            [owed, lent],
        );
        one.institution_group = ["Public", "Private", "Foreign"][i / 8].into();
        one.sovereign_securities_at_cost = one.sovereign_securities / 2.0;
        one.central_bank_puts = one.sovereign_securities / 8.0;
        one
    };
    (0..24).map(one).collect()
}

#[test]
fn ac_014_the_networks_that_do_not_settle_are_counted() {
    let run_within = |most: usize| {
        let mut spec = spec_of(json!([cut(1.0), withdrawal(0.4)]));
        spec["ensemble_size"] = json!(60);
        spec["max_iterations"] = json!(most);
        StressRun::new(&snapshot(market()), &read(&spec))
            .unwrap()
            .run()
    };
    assert!(matches!(run_within(2), Err(StressError::NoNetwork { .. })));
    let some = (3..300).find_map(|most| run_within(most).ok()).unwrap();
    let replicas = &some.replicas;
    assert!(
        replicas.failed > 0 && replicas.completed > 0,
        "{replicas:?}"
    );
    assert_eq!(replicas.failed + replicas.completed, 60);
    assert!(some.flags.contains(&Flag::UnconvergedReplicas));
}

#[test]
fn ac_015_a_larger_cut_can_lose_less() {
    let banks = || {
        vec![
            simple(10.0, 0.0, 30.0, 25.0, [10.0, 0.0]),
            simple(0.0, 0.0, 20.0, 20.0, [0.0, 10.0]),
        ]
    };
    let expected = |network| Figures {
        initial: 1.0 / 3.0,
        network,
        ..NONE
    };
    let without = run(banks(), &run_of(json!([loss_of("B1", 5.0)])));
    assert_case("I4", &without, expected(2.0 / 3.0));
    let with = run(banks(), &spec_of(json!([loss_of("B1", 5.0), cut(1.0)])));
    assert_case("I4 with the cut", &with, expected(0.0));
}

#[test]
fn ac_016_the_three_losses_are_parts_of_the_equity() {
    let everybody = json!({"scope": "all"});
    for size in [0.1, 0.5, 1.0] {
        let shocks = json!([
            haircut(),
            {"type": "external_asset_loss", "target": everybody, "fraction": size},
            withdrawal(size),
            cut(size)
        ]);
        let summary = run(market(), &spec_of(shocks));
        let total = summary.direct.initial_loss_ratio
            + summary.liquidity.fire_sale_loss_ratio.p97_5
            + summary.contagion.debtrank_ratio.p97_5;
        assert!(total <= 1.0 + 1e-12, "{size}: {total}");
    }
}

#[test]
fn ac_017_a_bank_without_equity_moves_the_price_and_does_not_count() {
    let mut banks = case_d(2.0);
    // 20 less of the rest, and its equity is exactly 0.
    banks[0].external_assets -= 20.0;
    let summary = run(banks, &spec_of(json!(withdrawals_of_d1())));
    assert_eq!(summary.direct.insolvent_before_shock, 1);
    // The others lose 4 and 2 of their 30.
    let expected = Figures {
        sales: 0.2,
        book: 0.2,
        sold: 0.2,
        price: -0.1,
        ..NONE
    };
    assert_case("D1", &summary, expected);
}

#[test]
fn ac_021_each_group_loses_over_its_own_equity() {
    let banks = snapshot(market()).institutions;
    let equity = |group: &str| -> f64 {
        let of_it = banks.iter().filter(|bank| bank.institution_group == group);
        of_it.map(|bank| bank.equity.max(0.0)).sum()
    };
    // Without a cut every network gives the same, so the medians add up.
    let spec = spec_of(json!([withdrawal(0.15)]));
    let summary = run(market(), &spec);
    assert_eq!(summary.groups.len(), 3);
    let lost = |group: &finnet_core::stress::GroupSummary| {
        assert!(group.fire_sale_loss_ratio.median > 0.0);
        group.fire_sale_loss_ratio.median * equity(&group.institution_group)
    };
    let groups: f64 = summary.groups.iter().map(lost).sum();
    let all: f64 = banks.iter().map(|bank| bank.equity.max(0.0)).sum();
    let system = summary.liquidity.fire_sale_loss_ratio.median * all;
    assert!((groups - system).abs() <= 1e-9, "{groups} {system}");
}

#[test]
fn ac_019_ranges_with_a_cut_and_points_without_it() {
    let liquidity = |shocks: Value| run(market(), &spec_of(shocks)).liquidity;
    let with = liquidity(json!([cut(0.3), withdrawal(0.15)]));
    for band in [
        with.fraction_sold,
        with.price_change,
        with.fire_sale_loss_ratio,
    ] {
        assert!(
            band.p02_5 < band.median && band.median < band.p97_5,
            "{band:?}"
        );
    }
    let without = liquidity(json!([withdrawal(0.15)]));
    for band in [
        without.fraction_sold,
        without.price_change,
        without.fire_sale_loss_ratio,
    ] {
        assert!(band.p02_5 == band.p97_5 && band.median != 0.0, "{band:?}");
    }
}

#[test]
fn ac_022_the_same_bytes_with_any_number_of_threads() {
    let mut spec = spec_of(json!([haircut(), cut(0.3), withdrawal(0.15)]));
    spec["ensemble_size"] = json!(64);
    let bytes = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
        let summary = pool.build().unwrap().install(|| run(market(), &spec));
        serde_json::to_string(&summary).unwrap()
    };
    let one = bytes(1);
    assert!([2, 3, 8].iter().all(|threads| bytes(*threads) == one));
}

#[test]
fn ac_023_the_example_without_cash_shocks_is_the_one_of_the_contract() {
    let snapshot = InstitutionMarginSnapshot::from_json(SNAPSHOT).unwrap();
    let spec = StressSpec::from_json(LOSS).unwrap();
    let summary = StressRun::new(&snapshot, &spec).unwrap().run().unwrap();
    let expected = Figures {
        initial: 4.0 / 22.0,
        network: 17.0 / 22.0,
        ..NONE
    };
    assert_case("A1", &summary, expected);
    // And a haircut makes nobody sell.
    let mut banks = chain();
    banks[0].sovereign_securities = 8.0;
    let summary = run(banks, &spec_of(json!([haircut()])));
    assert_eq!(summary.liquidity.fraction_sold.median, 0.0);
    assert!(summary.direct.initial_loss_ratio > 0.0);
}

#[test]
fn ac_024_a_larger_impact_never_loses_less() {
    let lost = |tenths: u32| {
        let mut spec = spec_of(json!(withdrawals_of_d1()));
        spec["price_impact"] = json!({"per_fraction_sold": f64::from(tenths) / 10.0});
        let summary = run(case_d(2.0), &spec);
        summary.liquidity.fire_sale_loss_ratio.median
    };
    let losses: Vec<f64> = (0..=10).map(lost).collect();
    assert!(losses.is_sorted_by(|less, more| less < more), "{losses:?}");
}
