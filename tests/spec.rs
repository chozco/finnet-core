//! User story 1 of plan 003: a run that says what is wrong with it.

use finnet_core::contracts::InstitutionMarginSnapshot;
use finnet_core::ensemble::NetworkMethod;
use finnet_core::spec::{
    DepositCurrency, LiabilitiesRank, LossSize, PriceImpact, ReserveRelease, Shock, SpecError,
    StressSpec, Target,
};
use serde_json::{json, Value};

const LOSS: &str = include_str!("fixtures/stress-spec.example.json");
const WITHDRAWAL: &str = include_str!("fixtures/stress-spec-quita-y-retiro.example.json");
const FUNDING_CUT: &str = include_str!("fixtures/stress-spec-corte-del-call.example.json");
const SNAPSHOT: &str = include_str!("fixtures/institution-margin-snapshot.example.json");

fn example() -> Value {
    serde_json::from_str(LOSS).unwrap()
}

/// One haircut on public debt, with what it asks for.
fn haircut() -> Value {
    let shock =
        json!({"type": "security_haircut", "fraction": 0.5, "include_public_sector_loans": true});
    let mut spec = example();
    spec["shocks"] = json!([shock]);
    spec["price_impact"] = json!({"per_fraction_sold": 0.3});
    spec["exercise_central_bank_puts"] = json!(false);
    spec
}

fn read(spec: &Value) -> Result<StressSpec, SpecError> {
    StressSpec::from_json(&spec.to_string())
}

/// The document with the value at `pointer` replaced.
fn with(mut document: Value, pointer: &str, value: Value) -> Value {
    *document.pointer_mut(pointer).unwrap() = value;
    document
}

/// The document without the field at `pointer`.
fn without(mut document: Value, pointer: &str) -> Value {
    let (parent, name) = pointer.rsplit_once('/').unwrap();
    let parent = document.pointer_mut(parent).unwrap();
    assert!(parent.as_object_mut().unwrap().remove(name).is_some());
    document
}

/// The field and the reason of a rejection by the schema.
fn rejected(spec: &Value) -> (String, String) {
    match read(spec) {
        Err(SpecError::SchemaInvalid { field, reason }) => (field, reason),
        other => panic!("expected SchemaInvalid, got {other:?} for {spec}"),
    }
}

fn rejected_field(spec: &Value) -> String {
    rejected(spec).0
}

#[test]
fn ac_001_the_three_examples_are_read() {
    let spec = StressSpec::from_json(LOSS).unwrap();
    assert_eq!(
        spec,
        StressSpec {
            schema_version: "1.1".into(),
            snapshot_date: "2026-10-31".into(),
            seed: 42,
            ensemble_size: 1_000,
            network: NetworkMethod::Sparse {
                target_density: 0.04
            },
            other_liabilities_rank: LiabilitiesRank::PariPassu,
            shocks: vec![Shock::ExternalAssetLoss {
                target: Target::Institution("B1".into()),
                size: LossSize::Amount(4.0),
            }],
            price_impact: None,
            exercise_central_bank_puts: None,
            tolerance: 1e-9,
            max_iterations: 10_000,
        }
    );

    let spec = StressSpec::from_json(WITHDRAWAL).unwrap();
    let shocks = [
        Shock::SecurityHaircut {
            fraction: 0.25,
            include_public_sector_loans: false,
        },
        Shock::DepositWithdrawal {
            target: Target::All,
            fraction: 0.18,
            currency: DepositCurrency::Local,
            reserve_release: ReserveRelease::Proportional,
        },
    ];
    assert_eq!(spec.shocks, shocks);
    assert_eq!(spec.price_impact, Some(PriceImpact::PerFractionSold(0.3)));
    assert_eq!(spec.exercise_central_bank_puts, Some(true));

    let spec = StressSpec::from_json(FUNDING_CUT).unwrap();
    assert!(spec
        .shocks
        .iter()
        .any(|shock| shock.name() == "interbank_funding_cut"));
}

#[test]
fn ac_001_every_word_of_the_contract_is_read() {
    let mut spec = haircut();
    let target = json!({"scope": "group", "institution_group": "Privados"});
    spec["shocks"] = json!([
        {"type": "external_asset_loss", "target": {"scope": "all"}, "fraction": 0.1},
        {"type": "private_credit_loss", "target": target, "fraction": 0.2},
        {"type": "central_bank_haircut", "fraction": 0.3},
        {"type": "deposit_withdrawal", "target": {"scope": "all"}, "fraction": 0.4, "currency": "foreign", "reserve_release": "full"},
        {"type": "deposit_withdrawal", "target": {"scope": "all"}, "fraction": 0.5, "currency": "all", "reserve_release": "full"},
    ]);
    spec["network"] = json!({"method": "dense"});
    spec["ensemble_size"] = json!(1.0);
    spec["other_liabilities_rank"] = json!("senior");
    spec["price_impact"] = json!({"per_usd_sold": 1e-13, "exchange_rate": 1537.3});
    let spec = read(&spec).unwrap();
    let withdrawal = |fraction: f64, currency: DepositCurrency| Shock::DepositWithdrawal {
        target: Target::All,
        fraction,
        currency,
        reserve_release: ReserveRelease::Full,
    };
    let shocks = [
        Shock::ExternalAssetLoss {
            target: Target::All,
            size: LossSize::Fraction(0.1),
        },
        Shock::PrivateCreditLoss {
            target: Target::Group("Privados".into()),
            fraction: 0.2,
        },
        Shock::CentralBankHaircut { fraction: 0.3 },
        withdrawal(0.4, DepositCurrency::Foreign),
        withdrawal(0.5, DepositCurrency::All),
    ];
    assert_eq!(spec.shocks, shocks);
    assert_eq!(spec.network, NetworkMethod::Dense);
    assert_eq!(spec.ensemble_size, 1, "1.0 is a whole number");
    assert_eq!(spec.other_liabilities_rank, LiabilitiesRank::Senior);
    let impact = PriceImpact::PerUsdSold {
        per_usd_sold: 1e-13,
        exchange_rate: 1537.3,
    };
    assert_eq!(spec.price_impact, Some(impact));
}

/// Every shock of the contract, alone, with the names of its fields.
fn each_shock() -> Vec<Value> {
    let all = json!({"scope": "all"});
    vec![
        json!({"type": "external_asset_loss", "target": all, "fraction": 0.1}),
        json!({"type": "private_credit_loss", "target": all, "fraction": 0.1}),
        json!({"type": "security_haircut", "fraction": 0.1, "include_public_sector_loans": true}),
        json!({"type": "central_bank_haircut", "fraction": 0.1}),
        json!({"type": "deposit_withdrawal", "target": all, "fraction": 0.1, "currency": "local", "reserve_release": "full"}),
        json!({"type": "interbank_funding_cut", "target": all, "fraction": 0.1}),
    ]
}

#[test]
fn ac_001_each_shock_has_the_name_of_the_contract() {
    for shock in each_shock() {
        let mut spec = haircut();
        spec["shocks"].as_array_mut().unwrap().push(shock.clone());
        assert_eq!(read(&spec).unwrap().shocks[1].name(), shock["type"]);
    }
}

#[test]
fn ac_002_each_field_is_required() {
    let fields = example();
    let fields: Vec<&String> = fields.as_object().unwrap().keys().collect();
    assert_eq!(fields.len(), 11);
    for field in fields {
        let (blamed, reason) = rejected(&without(example(), &format!("/{field}")));
        assert_eq!(
            (blamed.as_str(), reason.as_str()),
            (field.as_str(), "is missing")
        );
    }
    for shock in each_shock() {
        for field in shock.as_object().unwrap().keys() {
            let spec = with(haircut(), "/shocks", json!([shock]));
            let spec = without(spec, &format!("/shocks/0/{field}"));
            assert_eq!(
                rejected(&spec),
                (format!("shocks[0].{field}"), "is missing".into())
            );
        }
    }
    let group = with(example(), "/shocks/0/target", json!({"scope": "group"}));
    assert_eq!(rejected_field(&group), "shocks[0].target.institution_group");
    let institution = with(
        example(),
        "/shocks/0/target",
        json!({"scope": "institution"}),
    );
    assert_eq!(
        rejected_field(&institution),
        "shocks[0].target.institution_id"
    );
    let network = without(example(), "/network/target_density");
    assert_eq!(rejected_field(&network), "network.target_density");
    let impact = with(haircut(), "/price_impact", json!({"exchange_rate": 1.0}));
    assert_eq!(rejected_field(&impact), "price_impact.per_usd_sold");
}

#[test]
fn ac_002_null_is_not_missing() {
    for field in ["price_impact", "exercise_central_bank_puts"] {
        assert_eq!(example()[field], Value::Null);
        assert_eq!(
            rejected_field(&without(example(), &format!("/{field}"))),
            field
        );
    }
    assert!(read(&example()).is_ok());
}

#[test]
fn ac_002_an_unknown_field_is_rejected() {
    for (parent, blamed) in [
        ("", "extra"),
        ("/network", "network.extra"),
        ("/shocks/0", "shocks[0].extra"),
        ("/shocks/0/target", "shocks[0].target.extra"),
        ("/price_impact", "price_impact.extra"),
    ] {
        let mut spec = haircut();
        spec["shocks"][0] = json!({"type": "deposit_withdrawal", "target": {"scope": "all"}, "fraction": 0.1, "currency": "all", "reserve_release": "full"});
        spec.pointer_mut(parent).unwrap()["extra"] = json!(1);
        assert_eq!(
            rejected(&spec),
            (blamed.into(), "is not a field here".into())
        );
    }
    let dense = json!({"method": "dense", "target_density": 0.04});
    let spec = with(example(), "/network", dense);
    assert_eq!(rejected_field(&spec), "network.target_density");
}

#[test]
fn ac_002_a_value_of_another_kind_is_rejected() {
    for (pointer, value, blamed) in [
        ("/schema_version", json!(1.1), "schema_version"),
        ("/schema_version", json!("1.0"), "schema_version"),
        ("/snapshot_date", json!("2026-02-30"), "snapshot_date"),
        ("/seed", json!(-1), "seed"),
        ("/seed", json!(1.5), "seed"),
        ("/seed", json!("42"), "seed"),
        ("/ensemble_size", json!(true), "ensemble_size"),
        ("/network", json!("sparse"), "network"),
        ("/network/method", json!("ras"), "network.method"),
        ("/network/method", json!(1), "network.method"),
        (
            "/network/target_density",
            json!("4%"),
            "network.target_density",
        ),
        (
            "/other_liabilities_rank",
            json!("junior"),
            "other_liabilities_rank",
        ),
        ("/shocks", json!({}), "shocks"),
        ("/shocks/0", json!([]), "shocks[0]"),
        ("/shocks/0/type", json!("flood"), "shocks[0].type"),
        (
            "/shocks/0/target/scope",
            json!("some"),
            "shocks[0].target.scope",
        ),
        (
            "/shocks/0/target/institution_id",
            json!(7),
            "shocks[0].target.institution_id",
        ),
        ("/price_impact", json!(0.3), "price_impact"),
        (
            "/exercise_central_bank_puts",
            json!("no"),
            "exercise_central_bank_puts",
        ),
        ("/tolerance", json!(null), "tolerance"),
    ] {
        assert_eq!(rejected_field(&with(example(), pointer, value)), blamed);
    }
    assert_eq!(rejected_field(&json!([])), "document");
    let text = LOSS.replacen("\"seed\": 42", "\"seed\": 42, \"seed\": 43", 1);
    let error = StressSpec::from_json(&text).unwrap_err();
    assert!(error.to_string().contains("seed is repeated"), "{error}");
    assert_eq!(error.code(), "SCHEMA_INVALID");
    assert!(StressSpec::from_json("{").is_err());
}

#[test]
fn ac_003_each_range_at_its_limit_and_past_it() {
    let density = "network.target_density";
    let fall = "price_impact.per_fraction_sold";
    for (pointer, field, inside, outside) in [
        (
            "/shocks/0/fraction",
            "shocks[0].fraction",
            vec![1e-300, 1.0],
            vec![0.0, -0.1, 1.0 + f64::EPSILON],
        ),
        (
            "/tolerance",
            "tolerance",
            vec![1e-300, 1e-6],
            vec![0.0, -1e-9, 1.1e-6],
        ),
        (
            "/network/target_density",
            density,
            vec![0.0, 1.0],
            vec![-1e-9, 1.0 + f64::EPSILON],
        ),
        (
            "/price_impact/per_fraction_sold",
            fall,
            vec![0.0, 1.0],
            vec![-1e-9, 1.0 + f64::EPSILON],
        ),
        ("/ensemble_size", "ensemble_size", vec![1.0], vec![0.0]),
        ("/max_iterations", "max_iterations", vec![1.0], vec![0.0]),
    ] {
        for value in inside {
            let spec = read(&with(haircut(), pointer, json!(value)));
            assert!(spec.is_ok(), "{field} of {value}: {spec:?}");
        }
        for value in outside {
            assert_eq!(
                rejected_field(&with(haircut(), pointer, json!(value))),
                field,
                "{value}"
            );
        }
    }
    for shock in each_shock() {
        let spec = with(haircut(), "/shocks", json!([shock]));
        assert_eq!(
            rejected_field(&with(spec, "/shocks/0/fraction", json!(0.0))),
            "shocks[0].fraction"
        );
    }
    assert_eq!(
        rejected_field(&with(example(), "/shocks/0/amount", json!(0.0))),
        "shocks[0].amount"
    );
    assert!(read(&with(example(), "/shocks/0/amount", json!(1e300))).is_ok());
    let largest = read(&with(example(), "/seed", json!(u64::MAX))).unwrap();
    assert_eq!(largest.seed, u64::MAX);
    for (name, field) in [
        ("per_usd_sold", "price_impact.per_usd_sold"),
        ("exchange_rate", "price_impact.exchange_rate"),
    ] {
        let impact = json!({"per_usd_sold": 1.0, "exchange_rate": 1.0});
        let spec = with(haircut(), "/price_impact", impact);
        assert!(read(&spec).is_ok());
        assert_eq!(
            rejected_field(&with(spec, &format!("/price_impact/{name}"), json!(0.0))),
            field
        );
    }
    let dense = with(example(), "/network", json!({"method": "dense"}));
    assert_eq!(rejected_field(&dense), "ensemble_size");
}

#[test]
fn ac_003_an_external_loss_has_a_fraction_or_an_amount_and_not_both() {
    let mut both = example();
    both["shocks"][0]["fraction"] = json!(0.5);
    assert_eq!(rejected_field(&both), "shocks[0].fraction");
    // An amount says how much one institution loses. For several, it would not say how much each one does.
    let all = with(example(), "/shocks/0/target", json!({"scope": "all"}));
    assert_eq!(rejected_field(&all), "shocks[0].amount");
    for (scope, name) in [
        ("group", "institution_group"),
        ("institution", "institution_id"),
    ] {
        let mut spec = without(example(), "/shocks/0/amount");
        spec["shocks"][0]["fraction"] = json!(0.5);
        spec["shocks"][0]["target"] = json!({"scope": scope, name: ""});
        assert_eq!(rejected_field(&spec), format!("shocks[0].target.{name}"));
    }
}

#[test]
fn ac_004_a_haircut_needs_the_impact_and_the_puts() {
    assert!(read(&haircut()).is_ok());
    for shock in each_shock() {
        let name = shock["type"].as_str().unwrap().to_string();
        let forces = [
            "security_haircut",
            "deposit_withdrawal",
            "interbank_funding_cut",
        ];
        let spec = with(haircut(), "/shocks", json!([shock]));
        if !forces.contains(&name.as_str()) {
            assert_eq!(rejected_field(&spec), "price_impact", "{name}");
            continue;
        }
        assert!(read(&spec).is_ok(), "{name}");
        for field in ["price_impact", "exercise_central_bank_puts"] {
            let (blamed, reason) = rejected(&with(spec.clone(), &format!("/{field}"), json!(null)));
            assert_eq!(blamed, field);
            assert!(reason.contains(&name), "{reason}");
        }
    }
}

#[test]
fn ac_004_without_a_reason_both_are_null() {
    let puts = with(example(), "/exercise_central_bank_puts", json!(true));
    assert_eq!(rejected_field(&puts), "exercise_central_bank_puts");
    let impact = with(
        example(),
        "/price_impact",
        json!({"per_fraction_sold": 0.3}),
    );
    assert_eq!(rejected_field(&impact), "price_impact");
    let no_shocks = with(example(), "/shocks", json!([]));
    assert!(read(&no_shocks).is_ok());
}

fn snapshot() -> InstitutionMarginSnapshot {
    InstitutionMarginSnapshot::from_json(SNAPSHOT).unwrap()
}

fn against(spec: &Value) -> Result<(), SpecError> {
    read(spec).unwrap().validate_against(&snapshot())
}

#[test]
fn ac_005_another_date_is_rejected() {
    assert_eq!(against(&example()), Ok(()));
    let error = against(&with(example(), "/snapshot_date", json!("2026-09-30"))).unwrap_err();
    assert_eq!(error.code(), "DATE_MISMATCH");
    let message = error.to_string();
    assert!(
        message.contains("2026-09-30") && message.contains("2026-10-31"),
        "{message}"
    );
}

#[test]
fn ac_005_an_unknown_bank_and_an_unknown_group() {
    let group = snapshot().institutions[0].institution_group.clone();
    for (scope, name, known) in [
        ("group", "institution_group", group.as_str()),
        ("institution", "institution_id", "B3"),
    ] {
        for shock in each_shock()
            .into_iter()
            .filter(|shock| shock.get("target").is_some())
        {
            let mut spec = haircut();
            let mut shock = shock;
            shock["target"] = json!({"scope": scope, name: known});
            spec["shocks"].as_array_mut().unwrap().push(shock);
            assert_eq!(against(&spec), Ok(()));
            // The name of one kind is not the name of the other.
            let nobody = if scope == "group" {
                "B3"
            } else {
                group.as_str()
            };
            let error = against(&with(
                spec,
                &format!("/shocks/1/target/{name}"),
                json!(nobody),
            ))
            .unwrap_err();
            assert_eq!(
                error,
                SpecError::UnknownTarget {
                    target: nobody.into()
                }
            );
            assert_eq!(error.code(), "UNKNOWN_TARGET");
        }
    }
}

#[test]
fn ac_005_a_fall_of_exactly_everything_is_accepted_and_more_is_not() {
    let mut snapshot = snapshot();
    snapshot.amount_unit = 1_000;
    for (institution, securities) in snapshot.institutions.iter_mut().zip([6.0, 2.0, 0.0]) {
        institution.sovereign_securities = securities;
    }
    // 8 thousand at 500 for a dollar are 16 dollars, and a sixteenth for each one takes the whole price.
    let spec = |per_usd_sold: f64| {
        let impact = json!({"per_usd_sold": per_usd_sold, "exchange_rate": 500.0});
        read(&with(haircut(), "/price_impact", impact)).unwrap()
    };
    assert_eq!(spec(0.0625).validate_against(&snapshot), Ok(()));
    let error = spec(0.09375).validate_against(&snapshot).unwrap_err();
    assert_eq!(error, SpecError::ImpactOutOfRange { fall: 1.5 });
    assert_eq!(error.code(), "IMPACT_OUT_OF_RANGE");
    assert!(spec(0.0625 * (1.0 + 1e-9))
        .validate_against(&snapshot)
        .is_err());

    // In units instead of thousands, the same securities are a thousandth.
    snapshot.amount_unit = 1;
    assert_eq!(spec(62.5).validate_against(&snapshot), Ok(()));
    assert!(spec(93.75).validate_against(&snapshot).is_err());
    snapshot.amount_unit = 1_000;

    // 1 thousand at 29 for a dollar, and 0.029 for each one. In binary it is a hair above 1.
    snapshot.institutions[0].sovereign_securities = 1.0;
    snapshot.institutions[1].sovereign_securities = 0.0;
    let impact = json!({"per_usd_sold": 0.029, "exchange_rate": 29.0});
    let spec = read(&with(haircut(), "/price_impact", impact)).unwrap();
    assert_eq!(spec.validate_against(&snapshot), Ok(()));
}

// ---- User story 1 of plan 005: a run that comes back the same

#[test]
fn ac_003_a_number_of_17_digits_comes_back_the_same() {
    // Xorshift: numbers from 0 to 1 with every one of their digits.
    let mut state = 88_172_645_463_325_252_u64;
    let mut different = 0;
    for _ in 0..200_000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let number = (state >> 11) as f64 / (1_u64 << 53) as f64;
        let read: f64 = serde_json::from_str(&number.to_string()).unwrap();
        different += usize::from(read.to_bits() != number.to_bits());
    }
    assert_eq!(different, 0);
}

#[test]
fn ac_003_a_whole_number_that_would_change_is_rejected() {
    let amount = |amount: u64| with(example(), "/shocks/0/amount", json!(amount));
    // Above 2^53 not every whole number has its place.
    for exact in [4, 9_007_199_254_740_992, 9_007_199_254_740_994, 1 << 63] {
        let spec = read(&amount(exact)).unwrap();
        let size = LossSize::Amount(exact as f64);
        assert!(
            matches!(&spec.shocks[0], Shock::ExternalAssetLoss { size: found, .. } if *found == size)
        );
    }
    for changed in [9_007_199_254_740_993, 12_345_678_901_234_567, u64::MAX] {
        assert_eq!(
            rejected_field(&amount(changed)),
            "shocks[0].amount",
            "{changed}"
        );
    }
}

#[test]
fn ac_003_the_three_examples_come_back_equal() {
    for text in [LOSS, WITHDRAWAL, FUNDING_CUT] {
        let spec = StressSpec::from_json(text).unwrap();
        let written = serde_json::to_string(&spec).unwrap();
        let (expected, found): (Value, Value) = (
            serde_json::from_str(text).unwrap(),
            serde_json::from_str(&written).unwrap(),
        );
        assert_eq!(found, expected);
        // And in the same order.
        let place = |field: &str| written.find(&format!("\"{field}\":")).unwrap();
        let fields = [
            "schema_version",
            "seed",
            "network",
            "shocks",
            "price_impact",
            "tolerance",
        ];
        assert!(fields.is_sorted_by_key(|field| place(field)), "{written}");
    }
}

#[test]
fn ac_003_null_is_still_there() {
    let spec = read(&example()).unwrap();
    let written = serde_json::to_value(&spec).unwrap();
    let written = written.as_object().unwrap();
    for field in ["price_impact", "exercise_central_bank_puts"] {
        assert_eq!(written.get(field), Some(&Value::Null), "{field}");
    }
}

mod properties {
    use proptest::prelude::*;

    use super::*;

    fn target() -> impl Strategy<Value = Target> {
        prop_oneof![
            Just(Target::All),
            ".{1,12}".prop_map(Target::Group),
            ".{1,12}".prop_map(Target::Institution),
        ]
    }

    /// Above 0 and up to 1, with all its digits or with a few.
    fn part() -> impl Strategy<Value = f64> {
        prop_oneof![f64::MIN_POSITIVE..=1.0, Just(1.0), Just(0.18)]
    }

    fn shock() -> impl Strategy<Value = Shock> {
        let currency = prop_oneof![
            Just(DepositCurrency::Local),
            Just(DepositCurrency::Foreign),
            Just(DepositCurrency::All)
        ];
        let release = prop_oneof![
            Just(ReserveRelease::Proportional),
            Just(ReserveRelease::Full)
        ];
        prop_oneof![
            (target(), part()).prop_map(|(target, fraction)| {
                let size = LossSize::Fraction(fraction);
                Shock::ExternalAssetLoss { target, size }
            }),
            (".{1,12}", 1e-9..1e15).prop_map(|(name, amount)| Shock::ExternalAssetLoss {
                target: Target::Institution(name),
                size: LossSize::Amount(amount),
            }),
            (target(), part())
                .prop_map(|(target, fraction)| Shock::PrivateCreditLoss { target, fraction }),
            (part(), any::<bool>()).prop_map(|(fraction, include_public_sector_loans)| {
                Shock::SecurityHaircut {
                    fraction,
                    include_public_sector_loans,
                }
            }),
            part().prop_map(|fraction| Shock::CentralBankHaircut { fraction }),
            (target(), part(), currency, release).prop_map(
                |(target, fraction, currency, reserve_release)| Shock::DepositWithdrawal {
                    target,
                    fraction,
                    currency,
                    reserve_release,
                }
            ),
            (target(), part())
                .prop_map(|(target, fraction)| Shock::InterbankFundingCut { target, fraction }),
        ]
    }

    fn impact() -> impl Strategy<Value = PriceImpact> {
        prop_oneof![
            (0.0..=1.0).prop_map(PriceImpact::PerFractionSold),
            (1e-18..1e-9, 1e-3..1e6).prop_map(|(per_usd_sold, exchange_rate)| {
                PriceImpact::PerUsdSold {
                    per_usd_sold,
                    exchange_rate,
                }
            }),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 10_000, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn ac_003_any_run_comes_back(
            (seed, set, density) in (any::<u64>(), 1..=100_000_usize, prop::option::of(0.0..=1.0)),
            shocks in prop::collection::vec(shock(), 0..5),
            (impact, puts, is_senior) in (impact(), any::<bool>(), any::<bool>()),
            (tolerance, max_iterations) in (1e-15..=1e-6, 1..=100_000_usize),
        ) {
            let sells = shocks.iter().any(|shock| matches!(
                shock,
                Shock::SecurityHaircut { .. } | Shock::DepositWithdrawal { .. } | Shock::InterbankFundingCut { .. }
            ));
            let (network, ensemble_size) = match density {
                Some(target_density) => (NetworkMethod::Sparse { target_density }, set),
                None => (NetworkMethod::Dense, 1),
            };
            let spec = StressSpec {
                schema_version: "1.1".into(),
                snapshot_date: "2026-10-31".into(),
                seed,
                ensemble_size,
                network,
                other_liabilities_rank: if is_senior { LiabilitiesRank::Senior } else { LiabilitiesRank::PariPassu },
                shocks,
                price_impact: sells.then_some(impact),
                exercise_central_bank_puts: sells.then_some(puts),
                tolerance,
                max_iterations,
            };
            let written = serde_json::to_string(&spec).unwrap();
            prop_assert_eq!(StressSpec::from_json(&written).unwrap(), spec, "{}", written);
        }
    }
}
