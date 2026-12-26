//! SC-003 of plan 001: every month of the BCRA's panel gives a network. The data is not in the repository.

use std::path::PathBuf;

use finnet_core::contracts::InstitutionMarginSnapshot;
use finnet_core::reconstruct::reconstruct_dense;

const TOLERANCE: f64 = 1e-9;
/// January 2011 to October 2026.
const MONTHS: usize = 190;
/// The most that phase 0 needed.
const MOST_ITERATIONS: usize = 7;

/// `FINNET_PANEL_DIR=<folder with one snapshot per month> cargo test --release --test panel -- --ignored --nocapture`
#[test]
#[ignore = "needs FINNET_PANEL_DIR, a local folder with one snapshot per month"]
fn sc_003_every_month_of_the_panel_has_a_network() {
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

    let (mut failed, mut most_iterations, mut worst_error) = (Vec::new(), 0, 0.0_f64);
    println!("month        institutions  iterations  error    gap");
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        let network = InstitutionMarginSnapshot::from_json(&text)
            .and_then(|snapshot| snapshot.margins())
            .map_err(|error| error.to_string())
            .and_then(|margins| {
                reconstruct_dense(&margins, TOLERANCE, 1_000).map_err(|error| error.to_string())
            });
        let month = file.file_stem().unwrap().to_string_lossy();
        match network {
            Ok(network) => {
                let report = &network.report;
                let error = report.max_row_error.max(report.max_column_error);
                let gap = report
                    .interbank_gap_ratio
                    .map_or("none".into(), |gap| format!("{:.1} %", 100.0 * gap));
                println!(
                    "{month:11}  {:12}  {:10}  {error:.0e}  {gap}",
                    network.external_index(),
                    report.iterations
                );
                most_iterations = most_iterations.max(report.iterations);
                worst_error = worst_error.max(error);
            }
            Err(error) => failed.push(format!("{month}: {error}")),
        }
    }
    println!(
        "{} of {} months with a network, at most {most_iterations} iterations, worst error {worst_error:.1e}",
        files.len() - failed.len(),
        files.len()
    );
    assert!(failed.is_empty(), "months without a network: {failed:#?}");
    assert!(worst_error <= TOLERANCE);
    assert!(most_iterations <= MOST_ITERATIONS);
}
