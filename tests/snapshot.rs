//! User story 1 of plan 001: a snapshot that does not add up does not get in.

use finnet_core::contracts::{InstitutionMarginSnapshot, SnapshotError};
use serde_json::{json, Value};

/// Copy of the logbook's `contracts/institution-margin-snapshot.example.json`, contract 1.0.
const EXAMPLE: &str = include_str!("fixtures/institution-margin-snapshot.example.json");

fn example() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

fn read(value: &Value) -> Result<InstitutionMarginSnapshot, SnapshotError> {
    InstitutionMarginSnapshot::from_json(&value.to_string())
}

/// The example with the value at `pointer` replaced.
fn with(pointer: &str, value: Value) -> Value {
    let mut snapshot = example();
    *snapshot.pointer_mut(pointer).unwrap() = value;
    snapshot
}

/// The field a rejected snapshot is blamed on.
fn schema_field(value: &Value) -> String {
    match read(value) {
        Err(error @ SnapshotError::SchemaInvalid { .. }) => {
            assert_eq!(error.code(), "SCHEMA_INVALID");
            let SnapshotError::SchemaInvalid { field, reason } = error else {
                unreachable!()
            };
            assert!(!reason.is_empty());
            field
        }
        other => panic!("expected SchemaInvalid, got {other:?}"),
    }
}

#[test]
fn ac_001_the_contract_example_is_read() {
    let snapshot = InstitutionMarginSnapshot::from_json(EXAMPLE).unwrap();
    assert_eq!(snapshot.period_date, "2026-10-31");
    assert_eq!(snapshot.amount_unit, 1000);
    assert_eq!(snapshot.institutions.len(), 3);
    assert_eq!(snapshot.institutions[1].institution_id, "B2");
    assert_eq!(snapshot.institutions[1].interbank_assets_total, 20.0);
    // Nothing is lost or renamed on the way back.
    assert_eq!(serde_json::to_value(&snapshot).unwrap(), example());
}

#[test]
fn ac_004_an_extra_field_is_rejected_by_name() {
    let mut in_the_envelope = example();
    in_the_envelope["region"] = json!("AR");
    assert_eq!(schema_field(&in_the_envelope), "region");

    let mut in_an_institution = example();
    in_an_institution["institutions"][2]["rating"] = json!("A");
    assert_eq!(schema_field(&in_an_institution), "institutions[2].rating");
}

#[test]
fn ac_004_a_missing_field_is_rejected_by_name() {
    let mut snapshot = example();
    snapshot["institutions"][1]
        .as_object_mut()
        .unwrap()
        .remove("other_liabilities");
    assert_eq!(schema_field(&snapshot), "institutions[1].other_liabilities");
}

#[test]
fn ac_004_a_repeated_field_is_rejected_by_name() {
    let text = EXAMPLE.replacen("\"currency\"", "\"currency\": \"USD\", \"currency\"", 1);
    match InstitutionMarginSnapshot::from_json(&text) {
        Err(SnapshotError::SchemaInvalid { field, .. }) => assert_eq!(field, "currency"),
        other => panic!("expected SchemaInvalid, got {other:?}"),
    }
}

#[test]
fn ac_004_a_wrong_type_is_rejected_by_name() {
    for (pointer, value, field) in [
        ("/amount_unit", json!("1000"), "amount_unit"),
        ("/amount_unit", json!(-1), "amount_unit"),
        (
            "/institutions/1/equity",
            json!("7.0"),
            "institutions[1].equity",
        ),
        (
            "/institutions/0/institution_id",
            json!(7),
            "institutions[0].institution_id",
        ),
        ("/source/sha256", Value::Null, "source.sha256"),
        ("/amount_unit", json!(1000.5), "amount_unit"),
        ("/amount_unit", json!(-1000.0), "amount_unit"),
        ("/amount_unit", json!(1e30), "amount_unit"),
    ] {
        assert_eq!(schema_field(&with(pointer, value)), field, "{pointer}");
    }
}

#[test]
fn ac_004_a_broken_file_is_rejected_with_its_position() {
    for text in ["", "{", "not json"] {
        match InstitutionMarginSnapshot::from_json(text) {
            Err(SnapshotError::SchemaInvalid { field, reason }) => {
                assert_eq!(field, "document", "{text}");
                assert!(reason.contains("line"), "{reason}");
            }
            other => panic!("expected SchemaInvalid, got {other:?}"),
        }
    }
}

#[test]
fn ac_004_a_list_in_place_of_an_object_is_rejected() {
    // serde would fill the fields by position.
    let as_list = |object: &Value| Value::from_iter(object.as_object().unwrap().values().cloned());
    assert_eq!(schema_field(&json!([])), "document");
    let snapshot = example();
    assert_eq!(
        schema_field(&with("/source", as_list(&snapshot["source"]))),
        "source"
    );
    let institution = as_list(&snapshot["institutions"][1]);
    assert_eq!(
        schema_field(&with("/institutions/1", institution)),
        "institutions[1]"
    );
}

#[test]
fn ac_004_another_version_is_rejected() {
    for version in ["2.0", "1.1", "1", ""] {
        assert_eq!(
            schema_field(&with("/schema_version", json!(version))),
            "schema_version"
        );
    }
}

#[test]
fn ac_004_a_malformed_date_is_rejected() {
    for date in [
        "2026-13-01",
        "2026-00-10",
        "2026-10-32",
        "2026-10-00",
        "2026-09-31",
        "2023-02-29",
        "1900-02-29",
        "26-10-31",
        "2026/10/31",
        "2026/10-31",
        "2026-10/31",
        "2026-10-3a",
        "2026-10-31T00:00",
        "",
        "2026-1-031",
        "2026-10-ñ",
    ] {
        assert_eq!(
            schema_field(&with("/period_date", json!(date))),
            "period_date",
            "{date}"
        );
        assert_eq!(
            schema_field(&with("/source/retrieved_on", json!(date))),
            "source.retrieved_on",
            "{date}"
        );
    }
    for date in [
        "2024-02-29",
        "2000-02-29",
        "2023-02-28",
        "2026-04-30",
        "2026-12-31",
    ] {
        assert!(read(&with("/period_date", json!(date))).is_ok(), "{date}");
    }
}

#[test]
fn ac_004_every_other_limit_of_the_envelope_is_checked() {
    for (pointer, value, field) in [
        ("/currency", json!("ars"), "currency"),
        ("/currency", json!("ARSX"), "currency"),
        ("/amount_unit", json!(0), "amount_unit"),
        ("/identity_tolerance", json!(-1e-9), "identity_tolerance"),
        ("/source/name", json!(""), "source.name"),
        ("/source/reference", json!(""), "source.reference"),
        ("/source/sha256", json!("0".repeat(63)), "source.sha256"),
        ("/source/sha256", json!("A".repeat(64)), "source.sha256"),
        ("/institutions", json!([]), "institutions"),
    ] {
        assert_eq!(schema_field(&with(pointer, value)), field, "{pointer}");
    }
    let mut alone = example();
    alone["institutions"].as_array_mut().unwrap().truncate(1);
    assert_eq!(schema_field(&alone), "institutions");
}

#[test]
fn ac_004_an_institution_without_a_code_is_named_by_its_position() {
    let field = schema_field(&with("/institutions/2/institution_id", json!("")));
    assert_eq!(field, "institutions[2].institution_id");
    let field = schema_field(&with("/institutions/2/institution_group", json!("")));
    assert_eq!(field, "institutions[B3].institution_group");
}

#[test]
fn ac_004_a_negative_amount_names_the_institution_and_the_field() {
    for field in [
        "external_assets",
        "interbank_assets_total",
        "external_deposits",
        "other_liabilities",
        "interbank_liabilities_total",
        "liquid_assets",
        "sovereign_securities",
        "central_bank_securities",
    ] {
        let snapshot = with(&format!("/institutions/1/{field}"), json!(-1.0));
        assert_eq!(schema_field(&snapshot), format!("institutions[B2].{field}"));
    }
}

#[test]
fn ac_004_an_amount_that_is_not_a_number_is_rejected() {
    // JSON cannot carry one, but a caller in Rust can.
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut snapshot = InstitutionMarginSnapshot::from_json(EXAMPLE).unwrap();
        snapshot.institutions[0].equity = value;
        let SnapshotError::SchemaInvalid { field, .. } = snapshot.validate().unwrap_err() else {
            panic!("expected SchemaInvalid")
        };
        assert_eq!(field, "institutions[B1].equity");

        let mut snapshot = InstitutionMarginSnapshot::from_json(EXAMPLE).unwrap();
        snapshot.identity_tolerance = value;
        let SnapshotError::SchemaInvalid { field, .. } = snapshot.validate().unwrap_err() else {
            panic!("expected SchemaInvalid")
        };
        assert_eq!(field, "identity_tolerance");
    }
}

#[test]
fn ac_004_a_repeated_code_is_rejected() {
    let error = read(&with("/institutions/2/institution_id", json!("B1"))).unwrap_err();
    assert_eq!(error.code(), "DUPLICATE_INSTITUTION");
    assert_eq!(
        error,
        SnapshotError::DuplicateInstitution {
            institution_id: "B1".into()
        }
    );
}

/// The example with a tolerance of 0.5 and B2 off by `gap`. Every number is exact in binary.
fn off_by(gap: f64) -> Value {
    let mut snapshot = with("/identity_tolerance", json!(0.5));
    snapshot["institutions"][1]["equity"] = json!(7.0 - gap);
    snapshot
}

#[test]
fn ac_002_a_gap_equal_to_the_tolerance_is_accepted() {
    assert!(read(&off_by(0.5)).is_ok());
    assert!(read(&off_by(-0.5)).is_ok());
}

#[test]
fn ac_002_a_larger_gap_is_rejected() {
    for gap in [0.75, -0.75] {
        let error = read(&off_by(gap)).unwrap_err();
        assert_eq!(error.code(), "IDENTITY_MISMATCH");
        assert_eq!(
            error,
            SnapshotError::IdentityMismatch {
                institution_id: "B2".into(),
                period_date: "2026-10-31".into(),
                difference: gap,
            }
        );
        let message = error.to_string();
        assert!(
            message.contains("B2") && message.contains("2026-10-31") && message.contains("0.75"),
            "{message}"
        );
    }
}

#[test]
fn ac_003_holdings_above_external_assets_are_rejected() {
    // B2 holds 20 + 10 + 5 of its 100: 65 more is exactly all of it.
    assert!(read(&with("/institutions/1/liquid_assets", json!(85.0))).is_ok());
    let error = read(&with("/institutions/1/liquid_assets", json!(85.5))).unwrap_err();
    assert_eq!(error.code(), "HOLDINGS_EXCEED_ASSETS");
    assert_eq!(
        error,
        SnapshotError::HoldingsExceedAssets {
            institution_id: "B2".into(),
            excess: 0.5
        }
    );
}

#[test]
fn the_first_institution_of_the_file_that_fails_is_the_one_reported() {
    let mut snapshot = example();
    snapshot["institutions"][2]["liquid_assets"] = json!(-1.0);
    snapshot["institutions"][1]["equity"] = json!(0.0);
    assert_eq!(read(&snapshot).unwrap_err().code(), "IDENTITY_MISMATCH");
}
#[test]
fn the_margins_come_from_a_snapshot_that_was_validated() {
    let mut snapshot = InstitutionMarginSnapshot::from_json(EXAMPLE).unwrap();
    let margins = snapshot.margins().unwrap();
    assert_eq!(margins.owed(), [20.0, 15.0, 0.0]);
    assert_eq!(margins.lent(), [0.0, 20.0, 15.0]);

    snapshot.institutions[0].external_deposits = 0.0;
    assert_eq!(snapshot.margins().unwrap_err().code(), "IDENTITY_MISMATCH");
}

#[test]
fn margins_too_large_to_be_added_are_rejected() {
    let mut snapshot = InstitutionMarginSnapshot::from_json(EXAMPLE).unwrap();
    for institution in &mut snapshot.institutions {
        institution.external_assets = 1.7e308;
        institution.interbank_liabilities_total = 1.7e308;
        institution.interbank_assets_total = 0.0;
        institution.external_deposits = 0.0;
        institution.equity = 0.0;
    }
    assert!(snapshot.validate().is_ok());
    let SnapshotError::SchemaInvalid { field, reason } = snapshot.margins().unwrap_err() else {
        panic!("expected SchemaInvalid")
    };
    assert_eq!(field, "institutions");
    assert!(reason.contains("node 1"), "{reason}");
}

#[test]
fn ac_001_a_whole_number_may_be_written_with_a_decimal_point() {
    // For JSON Schema 1000.0 is an integer, and a producer in Python may write it.
    let text = EXAMPLE.replacen("\"amount_unit\": 1000", "\"amount_unit\": 1000.0", 1);
    assert_ne!(text, EXAMPLE);
    assert_eq!(
        InstitutionMarginSnapshot::from_json(&text)
            .unwrap()
            .amount_unit,
        1000
    );
}

#[test]
fn ac_002_the_limit_holds_for_decimals_too() {
    // 0.01 of difference in decimals, and 0.010000000000104592 in binary.
    let mut snapshot = with("/identity_tolerance", json!(0.01));
    snapshot["institutions"][1]["external_assets"] = json!(1000.07);
    snapshot["institutions"][1]["equity"] = json!(907.06);
    assert!(read(&snapshot).is_ok());
    snapshot["institutions"][1]["equity"] = json!(907.0599);
    assert_eq!(read(&snapshot).unwrap_err().code(), "IDENTITY_MISMATCH");
}

#[test]
fn ac_003_the_limit_holds_for_decimals_too() {
    // 0.1 + 0.2 is more than 0.3 in binary.
    let mut snapshot = with("/institutions/1/external_assets", json!(0.3));
    let bank = &mut snapshot["institutions"][1];
    (bank["liquid_assets"], bank["sovereign_securities"]) = (json!(0.1), json!(0.2));
    bank["central_bank_securities"] = json!(0.0);
    bank["equity"] = json!(0.3 + 20.0 - 98.0 - 15.0);
    assert!(read(&snapshot).is_ok());
    snapshot["institutions"][1]["liquid_assets"] = json!(0.1001);
    assert_eq!(
        read(&snapshot).unwrap_err().code(),
        "HOLDINGS_EXCEED_ASSETS"
    );
}

/// The example with B2 made of these amounts and nothing else, and a tolerance of 0.01.
fn only(external_assets: f64, deposits: f64, other_liabilities: f64, equity: f64) -> Value {
    let mut snapshot = with("/identity_tolerance", json!(0.01));
    let bank = snapshot["institutions"][1].as_object_mut().unwrap();
    for (_, amount) in bank.iter_mut().filter(|(_, value)| value.is_number()) {
        *amount = json!(0.0);
    }
    bank["external_assets"] = json!(external_assets);
    bank["external_deposits"] = json!(deposits);
    bank["other_liabilities"] = json!(other_liabilities);
    bank["equity"] = json!(equity);
    snapshot
}

#[test]
fn ac_002_every_term_of_the_identity_counts_with_its_sign() {
    let mut snapshot = only(100.0, 40.0, 25.0, 0.0);
    snapshot["institutions"][1]["interbank_assets_total"] = json!(7.0);
    snapshot["institutions"][1]["interbank_liabilities_total"] = json!(12.0);
    snapshot["institutions"][1]["equity"] = json!(30.0); // 100 + 7 - 40 - 25 - 12
    assert!(read(&snapshot).is_ok());
    for field in [
        "external_assets",
        "interbank_assets_total",
        "external_deposits",
        "other_liabilities",
        "interbank_liabilities_total",
        "equity",
    ] {
        let mut broken = snapshot.clone();
        broken["institutions"][1][field] =
            json!(snapshot["institutions"][1][field].as_f64().unwrap() + 1.0);
        let SnapshotError::IdentityMismatch { difference, .. } = read(&broken).unwrap_err() else {
            panic!("expected IdentityMismatch")
        };
        let expected = if field.contains("assets") { 1.0 } else { -1.0 };
        assert_eq!(difference, expected, "{field}");
    }
}

#[test]
fn ac_002_the_rounding_allowed_grows_with_the_amounts_and_no_more() {
    // Off by exactly 0.01 in decimals, with all the size on the liabilities or all on the equity.
    assert!(read(&only(1000.07, 1000.06, 0.0, 0.0)).is_ok());
    assert!(read(&only(1000.07, 0.0, 0.0, 1000.06)).is_ok());
    // A billion does not hide a cent.
    assert!(read(&only(1e9, 5e8, 0.0, 5e8 - 0.02)).is_err());
    assert!(read(&only(1e9, 1e9 - 0.02, 0.0, 0.0)).is_err());
}
