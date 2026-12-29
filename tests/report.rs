//! User story 1 of plan 005: from the two documents to the whole summary.

#[allow(dead_code)] // It is shared, and this one does not need all of it.
#[path = "common/banks.rs"]
mod banks;

use banks::{bank, loss_of, run_of, snapshot};
use finnet_core::{report, EnsembleContagionSummary};
use serde_json::{json, Value};

const SNAPSHOT: &str = include_str!("fixtures/institution-margin-snapshot.example.json");
const LOSS: &str = include_str!("fixtures/stress-spec.example.json");
const WITHDRAWAL: &str = include_str!("fixtures/stress-spec-quita-y-retiro.example.json");
const SUMMARY: &str = include_str!("fixtures/ensemble-contagion-summary.example.json");
const EVERY_SHOCK_REFERENCE: &str = include_str!("fixtures/every-shock-summary.reference.json");

/// Fixture with LF line endings, independent of git autocrlf on Windows checkouts.
fn balances() -> String {
    SNAPSHOT.replace("\r\n", "\n")
}

fn summary_of(snapshot: &str, spec: &str) -> Value {
    serde_json::from_str(&report(snapshot.as_bytes(), spec.as_bytes()).unwrap()).unwrap()
}

/// The code and the message.
fn error_of(snapshot: &[u8], spec: &[u8]) -> (&'static str, String) {
    let error = report(snapshot, spec).unwrap_err();
    (error.code(), error.to_string())
}

fn assert_close(found: &Value, expected: &Value, path: &str) {
    match (found, expected) {
        (Value::Number(found), Value::Number(expected)) => {
            let (found, expected) = (found.as_f64().unwrap(), expected.as_f64().unwrap());
            assert!(
                (found - expected).abs() <= 1e-9,
                "{path}: {found}, not {expected}"
            );
        }
        (Value::Object(found), Value::Object(expected)) => {
            let names = |object: &serde_json::Map<String, Value>| -> Vec<String> {
                object.keys().cloned().collect()
            };
            assert_eq!(names(found), names(expected), "{path}");
            for (name, expected) in expected {
                assert_close(&found[name], expected, &format!("{path}.{name}"));
            }
        }
        (Value::Array(found), Value::Array(expected)) => {
            assert_eq!(found.len(), expected.len(), "{path}");
            for (found, expected) in found.iter().zip(expected) {
                assert_close(found, expected, path);
            }
        }
        _ => assert_eq!(found, expected, "{path}"),
    }
}

/// Every field of a document in the order in which it is written, which reading it as JSON would lose.
fn names_in_order(text: &str) -> Vec<&str> {
    let parts: Vec<&str> = text.split('"').collect();
    let is_name = |after: &str| after.trim_start().starts_with(':');
    let texts = (1..parts.len()).step_by(2);
    texts
        .filter(|i| is_name(parts[i + 1]))
        .map(|i| parts[i])
        .collect()
}

#[test]
fn ac_001_the_summary_of_the_example() {
    let text = report(balances().as_bytes(), LOSS.as_bytes()).unwrap();
    assert!(!text.contains('\n'));
    let mut expected: Value = serde_json::from_str(SUMMARY).unwrap();
    expected["engine_version"] = json!(env!("CARGO_PKG_VERSION"));
    // Precomputed SHA-256 of `institution-margin-snapshot.example.json` with LF line endings.
    let sha256 = "3efa0eea7ac02361b86c8e9e4b311a9a91e909942631670759b14747049a07ea";
    expected["snapshot"]["sha256"] = json!(sha256);
    let found: Value = serde_json::from_str(&text).unwrap();
    assert_close(&found, &expected, "summary");

    assert_eq!(names_in_order(&text), names_in_order(SUMMARY));
}

#[test]
fn ac_001_from_rust_it_is_a_type() {
    let summary = EnsembleContagionSummary::of(SNAPSHOT.as_bytes(), LOSS.as_bytes()).unwrap();
    assert_eq!(summary.snapshot.period_date, "2026-10-31");
    assert_eq!(summary.spec.seed, 42);
    assert_eq!(summary.result.replicas.completed, 1_000);
}

#[test]
fn ac_002_other_line_endings_are_another_fingerprint_and_the_same_result() {
    let unix = summary_of(&balances(), LOSS);
    let mut windows = summary_of(&balances().replace('\n', "\r\n"), LOSS);
    assert_ne!(windows["snapshot"]["sha256"], unix["snapshot"]["sha256"]);
    windows["snapshot"] = unix["snapshot"].clone();
    assert_eq!(windows, unix);
}

#[test]
fn ac_003_the_run_comes_back_inside_the_summary() {
    let mut spec: Value = serde_json::from_str(WITHDRAWAL).unwrap();
    // It has 17 digits, and used to come back with another last one.
    spec["shocks"][0]["fraction"] = json!(0.22931038504253454);
    spec["tolerance"] = json!(1.2345678901234567e-9);
    let summary = report(SNAPSHOT.as_bytes(), spec.to_string().as_bytes()).unwrap();
    for number in [&spec["shocks"][0]["fraction"], &spec["tolerance"]] {
        assert!(summary.contains(&number.to_string()), "{number}");
    }
    let summary: Value = serde_json::from_str(&summary).unwrap();
    assert_eq!(summary["spec"], spec);
}

/// The example with the value at `pointer` replaced.
fn with(document: &str, pointer: &str, value: Value) -> String {
    let mut document: Value = serde_json::from_str(document).unwrap();
    *document.pointer_mut(pointer).unwrap() = value;
    document.to_string()
}

#[test]
fn ac_005_each_error_has_its_code() {
    let first =
        |field: &str, value: Value| with(SNAPSHOT, &format!("/institutions/0/{field}"), value);
    let spec = |pointer: &str, value: Value| with(LOSS, pointer, value);
    let target = json!({"scope": "institution", "institution_id": "ZZ"});
    let impact = with(
        WITHDRAWAL,
        "/price_impact",
        json!({"per_usd_sold": 1e9, "exchange_rate": 1.0}),
    );
    for (snapshot, run, code, start) in [
        (
            with(SNAPSHOT, "/schema_version", json!("1.0")),
            LOSS.into(),
            "SCHEMA_INVALID",
            "snapshot: schema_version",
        ),
        (
            first("equity", json!(1e6)),
            LOSS.into(),
            "IDENTITY_MISMATCH",
            "snapshot: ",
        ),
        (
            first("private_credit", json!(1e6)),
            LOSS.into(),
            "HOLDINGS_EXCEED_ASSETS",
            "snapshot: ",
        ),
        (
            first("foreign_currency_deposits", json!(1e6)),
            LOSS.into(),
            "PART_EXCEEDS_TOTAL",
            "snapshot: ",
        ),
        (
            first("institution_id", json!("B2")),
            LOSS.into(),
            "DUPLICATE_INSTITUTION",
            "snapshot: ",
        ),
        (
            SNAPSHOT.into(),
            spec("/tolerance", json!(1.0)),
            "SCHEMA_INVALID",
            "spec: tolerance",
        ),
        (
            SNAPSHOT.into(),
            spec("/snapshot_date", json!("2026-09-30")),
            "DATE_MISMATCH",
            "spec: ",
        ),
        (
            SNAPSHOT.into(),
            spec("/shocks/0/target", target),
            "UNKNOWN_TARGET",
            "spec: ",
        ),
        (SNAPSHOT.into(), impact, "IMPACT_OUT_OF_RANGE", "spec: "),
    ] {
        let (found, message) = error_of(snapshot.as_bytes(), run.as_bytes());
        assert_eq!(found, code, "{message}");
        assert!(message.starts_with(start), "{message}");
    }
}

#[test]
fn ac_005_the_balance_sheet_goes_first() {
    let (_, message) = error_of(b"{}", b"{}");
    assert!(message.starts_with("snapshot: "), "{message}");
    let (_, message) = error_of(SNAPSHOT.as_bytes(), b"{}");
    assert!(message.starts_with("spec: "), "{message}");
    // Also what only the engine cannot take.
    let large = vec![bank("A", 9e307, 1.0, 0.0, 0.0); 3];
    let many = vec![bank("A", 10.0, 1.0, 0.0, 0.0); 2_001];
    for banks in [large, many] {
        let balances = serde_json::to_vec(&snapshot(banks)).unwrap();
        let (_, message) = error_of(&balances, b"{}");
        assert!(message.starts_with("snapshot: institutions: "), "{message}");
    }
}

#[test]
fn ec_001_what_is_not_a_document() {
    for broken in [&b""[..], b"[]", b"{", b"\xff\xfe{\0}\0", b"\xef\xbb\xbf"] {
        let (code, message) = error_of(broken, LOSS.as_bytes());
        assert!(
            code == "SCHEMA_INVALID" && message.starts_with("snapshot: document: "),
            "{message}"
        );
        let (code, message) = error_of(SNAPSHOT.as_bytes(), broken);
        assert!(
            code == "SCHEMA_INVALID" && message.starts_with("spec: document: "),
            "{message}"
        );
    }
}

#[test]
fn ec_002_a_byte_order_mark_is_not_read_and_counts() {
    let marked = |text: &str| format!("\u{feff}{text}");
    let plain = summary_of(&balances(), LOSS);
    assert_eq!(summary_of(&balances(), &marked(LOSS)), plain);
    let mut other = summary_of(&marked(&balances()), LOSS);
    assert_ne!(other["snapshot"]["sha256"], plain["snapshot"]["sha256"]);
    other["snapshot"] = plain["snapshot"].clone();
    assert_eq!(other, plain);
}

#[test]
fn ec_005_no_network_gives_a_result() {
    let mut spec = run_of(json!([loss_of("B1", 4.0)]));
    spec["max_iterations"] = json!(1);
    // Two banks that owe each other: there is no other network, and the damage goes around more than once.
    let pair = vec![bank("A", 50.0, 30.0, 10.0, 10.0); 2];
    let balances = serde_json::to_vec(&snapshot(pair)).unwrap();
    let (code, message) = error_of(&balances, spec.to_string().as_bytes());
    assert_eq!(code, "NO_RESULT");
    assert!(
        message.contains("DebtRank did not settle after 1"),
        "{message}"
    );
}

#[test]
fn ec_006_totals_without_a_network() {
    // B1 owes and is owed more than there is.
    let banks = vec![
        bank("A", 10.0, 1.0, 10.0, 9.0),
        bank("A", 10.0, 1.0, 1.0, 2.0),
    ];
    let balances = serde_json::to_vec(&snapshot(banks)).unwrap();
    let (code, message) = error_of(&balances, run_of(json!([])).to_string().as_bytes());
    assert_eq!(code, "INFEASIBLE");
    assert!(message.starts_with("no network is possible"), "{message}");
}

#[test]
fn ec_007_a_set_that_does_not_fit() {
    let spec = with(LOSS, "/ensemble_size", json!(1_000_001));
    let (code, message) = error_of(SNAPSHOT.as_bytes(), spec.as_bytes());
    assert_eq!(code, "SCHEMA_INVALID");
    assert_eq!(
        message,
        "spec: ensemble_size: is more than the engine can take"
    );
}

#[test]
fn ec_007_amounts_that_cannot_be_added_up() {
    let banks = (0..3).map(|_| bank("A", 9e307, 1.0, 0.0, 0.0)).collect();
    let balances = serde_json::to_vec(&snapshot(banks)).unwrap();
    let (code, message) = error_of(&balances, run_of(json!([])).to_string().as_bytes());
    assert_eq!(code, "SCHEMA_INVALID");
    assert!(message.starts_with("snapshot: institutions: "), "{message}");
}

fn assert_reference_close(found: &Value, expected: &Value, path: &str) {
    match (found, expected) {
        (Value::Number(found), Value::Number(expected))
            if expected.is_i64() || expected.is_u64() =>
        {
            assert_eq!(found, expected, "{path}: integer count changed");
        }
        (Value::Number(found), Value::Number(expected)) => {
            let (found, expected) = (found.as_f64().unwrap(), expected.as_f64().unwrap());
            let limit = if path.contains(".convergence.") {
                1e-7
            } else {
                1e-12
            };
            assert!(
                (found - expected).abs() <= limit,
                "{path}: {found}, expected {expected} within {limit}"
            );
        }
        (Value::Object(found), Value::Object(expected)) => {
            let names = |object: &serde_json::Map<String, Value>| -> Vec<String> {
                object.keys().cloned().collect()
            };
            assert_eq!(names(found), names(expected), "{path}");
            for (name, expected) in expected {
                assert_reference_close(&found[name], expected, &format!("{path}.{name}"));
            }
        }
        (Value::Array(found), Value::Array(expected)) => {
            assert_eq!(found.len(), expected.len(), "{path}");
            for (index, (found, expected)) in found.iter().zip(expected).enumerate() {
                assert_reference_close(found, expected, &format!("{path}[{index}]"));
            }
        }
        _ => assert_eq!(found, expected, "{path}"),
    }
}

#[test]
fn plan_010_ac_004_every_shock_matches_reference_across_platforms() {
    let mut expected: Value = serde_json::from_str(EVERY_SHOCK_REFERENCE).unwrap();
    let spec = expected["spec"].to_string();
    expected["engine_version"] = json!(env!("CARGO_PKG_VERSION"));
    let text = report(balances().as_bytes(), spec.as_bytes()).unwrap();
    let found: Value = serde_json::from_str(&text).unwrap();
    assert_reference_close(&found, &expected, "summary");
}
