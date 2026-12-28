//! Every month of the BCRA's panel gives its networks: SC-003 of plan 001, SC-001 and SC-003 of plan 002, and SC-001, SC-003
//! and SC-005 of plan 003. The data is not in the repository.
//!
//! `FINNET_PANEL_DIR=<folder with one snapshot per month> cargo test --release --test panel -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::Instant;

use finnet_core::contracts::InstitutionMarginSnapshot;
use finnet_core::ensemble::{Band, NetworkFigures, NetworkMethod, NetworkSampler, NetworkSettings};
use finnet_core::reconstruct::{reconstruct_dense, Margins};
use finnet_core::spec::StressSpec;
use finnet_core::stress::StressRun;
use serde_json::{json, Value};

const TOLERANCE: f64 = 1e-9;
/// January 2011 to October 2026.
const MONTHS: usize = 190;
/// The most that phase 0 needed.
const MOST_ITERATIONS: usize = 7;
/// Of each calculation after a shock, and more than the networks need.
const MOST_ROUNDS: usize = 50;
/// Of each month in the sparse test.
const NETWORKS: usize = 100;

/// The totals of each month, in order.
fn panel() -> Vec<(String, Margins)> {
    let margins = |snapshot: InstitutionMarginSnapshot| snapshot.margins().unwrap();
    let months = snapshots().into_iter();
    months
        .map(|(month, snapshot)| (month, margins(snapshot)))
        .collect()
}

/// The balance sheets of each month, in order. One that is not valid stops the test.
fn snapshots() -> Vec<(String, InstitutionMarginSnapshot)> {
    let folder = std::env::var("FINNET_PANEL_DIR")
        .expect("set FINNET_PANEL_DIR to the folder with the snapshots");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    files.sort();
    assert_eq!(files.len(), MONTHS, "snapshots in {folder}");
    files
        .iter()
        .map(|file| {
            let month = file.file_stem().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(file).unwrap();
            let snapshot = InstitutionMarginSnapshot::from_json(&text)
                .unwrap_or_else(|error| panic!("{month}: {error}"));
            (month, snapshot)
        })
        .collect()
}

fn sparse(target_density: f64, ensemble_size: usize) -> NetworkSettings {
    NetworkSettings {
        seed: 42,
        ensemble_size,
        method: NetworkMethod::Sparse { target_density },
        tolerance: TOLERANCE,
        max_iterations: 200,
    }
}

#[test]
#[ignore = "needs FINNET_PANEL_DIR, a local folder with one snapshot per month"]
fn sc_003_every_month_of_the_panel_has_a_network() {
    let (mut failed, mut most_iterations, mut worst_own) = (Vec::new(), 0, 0.0_f64);
    println!("month        institutions  iterations  vs total  vs own  gap");
    for (month, margins) in panel() {
        match reconstruct_dense(&margins, TOLERANCE, 1_000) {
            Ok(network) => {
                let report = &network.report;
                let gap = report
                    .interbank_gap_ratio
                    .map_or("none".into(), |gap| format!("{:.1} %", 100.0 * gap));
                println!(
                    "{month:11}  {:12}  {:10}  {:8.0e}  {:6.0e}  {gap}",
                    network.external_index(),
                    report.iterations,
                    report.max_row_error.max(report.max_column_error),
                    report.max_error_vs_own_margin,
                );
                most_iterations = most_iterations.max(report.iterations);
                worst_own = worst_own.max(report.max_error_vs_own_margin);
            }
            Err(error) => failed.push(format!("{month}: {error}")),
        }
    }
    println!(
        "{} of {MONTHS} months, at most {most_iterations} iterations, worst error of a bank {worst_own:.1e}",
        MONTHS - failed.len()
    );
    assert!(failed.is_empty(), "months without a network: {failed:#?}");
    assert!(most_iterations <= MOST_ITERATIONS);
}

#[test]
#[ignore = "needs FINNET_PANEL_DIR, a local folder with one snapshot per month"]
fn plan_002_sc_001_every_month_of_the_panel_has_its_sparse_networks() {
    let panel = panel();
    for target_density in [0.0, 0.04, 0.055] {
        let (mut failed, mut most_steps, mut at_minimum, mut densest) = (Vec::new(), 0, 0, 0.0_f64);
        println!("\ndensity {target_density}\nmonth        networks  steps  vs total  vs own  at the minimum");
        for (month, margins) in &panel {
            let sampler = NetworkSampler::new(margins, sparse(target_density, NETWORKS)).unwrap();
            let results = sampler.run(|_, network| NetworkFigures::of(network));
            let networks: Vec<_> = results.iter().flatten().collect();
            let largest = |error: fn(&NetworkFigures) -> f64| {
                networks.iter().map(|n| error(n)).fold(0.0, f64::max)
            };
            let steps = networks.iter().map(|n| n.report.iterations).max();
            let minimum = networks
                .iter()
                .filter(|n| n.shape.at_minimum_density)
                .count();
            println!(
                "{month:11}  {:8}  {:5}  {:8.0e}  {:6.0e}  {minimum}",
                networks.len(),
                steps.unwrap_or(0),
                largest(|n| n.report.max_row_error.max(n.report.max_column_error)),
                largest(|n| n.report.max_error_vs_own_margin),
            );
            most_steps = most_steps.max(steps.unwrap_or(0));
            at_minimum += usize::from(2 * minimum > NETWORKS);
            densest = densest.max(largest(|n| n.shape.density));
            failed.extend(
                results
                    .into_iter()
                    .filter_map(|result| Some(format!("{month}, {}", result.err()?))),
            );
        }
        println!(
            "{} of {} networks, at most {most_steps} steps, {at_minimum} months at the minimum, density up to {densest:.3}",
            MONTHS * NETWORKS - failed.len(),
            MONTHS * NETWORKS
        );
        assert!(failed.is_empty(), "networks that failed: {failed:#?}");
    }
}

#[test]
#[ignore = "needs FINNET_PANEL_DIR, a local folder with one snapshot per month"]
fn plan_002_sc_003_a_thousand_networks_of_the_largest_month_take_seconds() {
    let active = |margins: &Margins| {
        let banks = margins.owed().iter().zip(margins.lent());
        banks.filter(|(owed, lent)| **owed + **lent > 0.0).count()
    };
    let panel = panel();
    let (month, margins) = panel
        .iter()
        .max_by_key(|(_, margins)| active(margins))
        .unwrap();
    let sampler = NetworkSampler::new(margins, sparse(0.04, 1_000)).unwrap();
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build();
    let start = Instant::now();
    let results = pool
        .unwrap()
        .install(|| sampler.run(|_, network| network.shape.links));
    let seconds = start.elapsed().as_secs_f64();
    println!(
        "{month}, {} banks: 1,000 networks in {seconds:.2} s on one thread",
        active(margins)
    );
    assert!(results.iter().all(Result::is_ok));
    assert!(seconds < 10.0, "{seconds} s");
}

/// A run on one month. The haircut on public debt does not reach the loans to the public sector.
fn stress(snapshot: &InstitutionMarginSnapshot, shocks: &Value, networks: usize) -> StressRun {
    let is_haircut = |shock: &Value| shock["type"] == "security_haircut";
    let sells = shocks.as_array().unwrap().iter().any(is_haircut);
    let when = |value: Value| if sells { value } else { Value::Null };
    let spec = json!({
        "schema_version": "1.1",
        "snapshot_date": snapshot.period_date,
        "seed": 42,
        "ensemble_size": networks,
        "network": {"method": "sparse", "target_density": 0.04},
        "other_liabilities_rank": "pari_passu",
        "shocks": shocks,
        "price_impact": when(json!({"per_fraction_sold": 0.3})),
        "exercise_central_bank_puts": when(json!(false)),
        "tolerance": TOLERANCE,
        "max_iterations": MOST_ROUNDS,
    });
    let spec = StressSpec::from_json(&spec.to_string()).unwrap();
    StressRun::new(snapshot, &spec).unwrap()
}

fn credit(fraction: f64) -> Value {
    json!({"type": "private_credit_loss", "target": {"scope": "all"}, "fraction": fraction})
}

fn assets(fraction: f64) -> Value {
    json!({"type": "external_asset_loss", "target": {"scope": "all"}, "fraction": fraction})
}

fn treasury(fraction: f64) -> Value {
    json!({"type": "security_haircut", "fraction": fraction, "include_public_sector_loans": false})
}

fn central_bank(fraction: f64) -> Value {
    json!({"type": "central_bank_haircut", "fraction": fraction})
}

#[test]
#[ignore = "needs FINNET_PANEL_DIR, a local folder with one snapshot per month"]
fn plan_003_sc_001_every_month_stands_ten_shocks() {
    let shocks = [
        json!([credit(0.05)]),
        json!([credit(0.2)]),
        json!([credit(0.5)]),
        json!([credit(1.0)]),
        json!([treasury(0.25)]),
        json!([treasury(1.0)]),
        json!([treasury(0.5), central_bank(0.5)]),
        json!([assets(0.1)]),
        json!([assets(0.3)]),
        json!([assets(0.8)]),
    ];
    let snapshots = snapshots();
    println!("initial  network  residual  shocks, with the largest of the {MONTHS} months");
    for shocks in &shocks {
        let (mut initial, mut added, mut residual) = (0.0_f64, 0.0_f64, 0.0_f64);
        for (month, snapshot) in &snapshots {
            let summary = stress(snapshot, shocks, 20).run().unwrap();
            assert_eq!(summary.replicas.failed, 0, "{month}, {shocks}");
            initial = initial.max(summary.direct.initial_loss_ratio);
            added = added.max(summary.contagion.debtrank_ratio.p97_5);
            residual = residual.max(summary.convergence.max_residual);
        }
        println!("{initial:7.3}  {added:7.4}  {residual:8.0e}  {shocks}");
    }
}

#[test]
#[ignore = "needs FINNET_PANEL_DIR, a local folder with one snapshot per month"]
fn plan_003_sc_005_the_figures_are_those_of_the_prototype() {
    let snapshots = snapshots();
    let both = json!([treasury(0.5), central_bank(0.5)]);
    let shocks = [json!([credit(0.2)]), json!([treasury(0.25)]), both];
    // Evidence E32 of the logbook: the initial loss, what the network adds and the defaults.
    let expected = [
        (
            "201101",
            [
                (0.6410, [0.00933, 0.01072, 0.01234], [18.0, 18.0, 19.0]),
                (0.1428, [0.00096, 0.00111, 0.00122], [1.0; 3]),
                (0.6606, [0.00505, 0.00669, 0.00821], [13.0; 3]),
            ],
        ),
        (
            "201712",
            [
                (0.7193, [0.00949, 0.01021, 0.01080], [38.0; 3]),
                (0.1813, [0.00026, 0.00038, 0.00044], [0.0; 3]),
                (0.6523, [0.00226, 0.00314, 0.00374], [15.0; 3]),
            ],
        ),
        (
            "202312",
            [
                (0.1849, [0.00184, 0.00193, 0.00202], [1.0; 3]),
                (0.2339, [0.00008, 0.00011, 0.00016], [0.0; 3]),
                (0.8574, [0.00021, 0.00044, 0.00068], [25.0; 3]),
            ],
        ),
        (
            "202610",
            [
                (0.3651, [0.00697, 0.00718, 0.00749], [5.0, 5.0, 6.0]),
                (0.3061, [0.00143, 0.00148, 0.00153], [1.0; 3]),
                (0.6158, [0.00240, 0.00269, 0.00298], [8.0; 3]),
            ],
        ),
    ];
    let mut different = Vec::new();
    for (month, expected) in expected {
        let (_, snapshot) = snapshots
            .iter()
            .find(|(name, _)| name.contains(month))
            .unwrap();
        for (shocks, (initial, added, defaults)) in shocks.iter().zip(expected) {
            let summary = stress(snapshot, shocks, 1_000).run().unwrap();
            let numbers = |band: Band| [band.p02_5, band.median, band.p97_5];
            let network = numbers(summary.contagion.debtrank_ratio);
            let lost = summary.direct.initial_loss_ratio;
            let count = numbers(summary.contagion.defaults);
            println!("{month}  {lost:.4}  {network:.5?}  {count:?}  {shocks}");
            let is_equal = format!("{lost:.4}") == format!("{initial:.4}")
                && format!("{network:.5?}") == format!("{added:.5?}")
                && count == defaults;
            if !is_equal {
                different.push(format!("{month}, {shocks}"));
            }
        }
    }
    assert!(different.is_empty(), "{different:#?}");
}

#[test]
#[ignore = "needs FINNET_PANEL_DIR, a local folder with one snapshot per month"]
fn plan_003_sc_003_a_thousand_networks_with_a_shock_take_seconds() {
    let snapshots = snapshots();
    let active = |snapshot: &InstitutionMarginSnapshot| {
        let banks = snapshot.institutions.iter();
        banks
            .filter(|bank| bank.interbank_assets_total + bank.interbank_liabilities_total > 0.0)
            .count()
    };
    let largest = snapshots
        .iter()
        .max_by_key(|(_, snapshot)| active(snapshot));
    let (month, snapshot) = largest.unwrap();
    let run = stress(snapshot, &json!([credit(0.2)]), 1_000);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build();
    let start = Instant::now();
    let summary = pool.unwrap().install(|| run.run().unwrap());
    let seconds = start.elapsed().as_secs_f64();
    println!("{month}: 1,000 networks with a shock in {seconds:.2} s on one thread");
    assert_eq!(summary.replicas.completed, 1_000);
    assert!(seconds < 10.0, "{seconds} s");
}
