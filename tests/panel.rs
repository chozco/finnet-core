//! Every month of the BCRA's panel gives its networks: SC-003 of plan 001, and SC-001 and SC-003 of plan 002. The data is not
//! in the repository.
//!
//! `FINNET_PANEL_DIR=<folder with one snapshot per month> cargo test --release --test panel -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::Instant;

use finnet_core::contracts::InstitutionMarginSnapshot;
use finnet_core::ensemble::{NetworkFigures, NetworkMethod, NetworkSampler, NetworkSettings};
use finnet_core::reconstruct::{reconstruct_dense, Margins};

const TOLERANCE: f64 = 1e-9;
/// January 2011 to October 2026.
const MONTHS: usize = 190;
/// The most that phase 0 needed.
const MOST_ITERATIONS: usize = 7;
/// Of each month in the sparse test.
const NETWORKS: usize = 100;

/// The totals of each month, in order. A snapshot that is not valid stops the test.
fn panel() -> Vec<(String, Margins)> {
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
            let margins = InstitutionMarginSnapshot::from_json(&text)
                .and_then(|snapshot| snapshot.margins())
                .unwrap_or_else(|error| panic!("{month}: {error}"));
            (month, margins)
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
