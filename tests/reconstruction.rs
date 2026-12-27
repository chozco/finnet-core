//! A network comes with its proof, and an impossible one is declared: user stories 2 and 3 of plan 001. Plan 002 measures
//! each bank against its own totals: the tests that come from it say so.

use finnet_core::reconstruct::{
    reconstruct_dense, MarginSide, Margins, ReconstructedNetwork, ReconstructionError,
    MARGIN_FLOOR, MAX_TOLERANCE,
};

const TOLERANCE: f64 = 1e-9;
const MAX_ITERATIONS: usize = 1_000;

fn solve(owed: &[f64], lent: &[f64]) -> Result<ReconstructedNetwork, ReconstructionError> {
    let margins = Margins::new(owed.to_vec(), lent.to_vec())?;
    reconstruct_dense(&margins, TOLERANCE, MAX_ITERATIONS)
}

/// Adds up rows and columns apart from the engine. `owed` and `lent` include the external node.
fn assert_meets(network: &ReconstructedNetwork, owed: &[f64], lent: &[f64], total: f64) {
    let size = network.size;
    assert_eq!((size, size), (owed.len(), lent.len()));
    assert_eq!(network.liabilities.len(), size * size);
    // Each node by its own total, plus the floor and what adding up in another order may round.
    let slack = |margin: f64| TOLERANCE * margin + 1.1 * MARGIN_FLOOR * total;
    for i in 0..size {
        let row: f64 = (0..size).map(|j| network.liabilities[i * size + j]).sum();
        let column: f64 = (0..size).map(|j| network.liabilities[j * size + i]).sum();
        assert!(
            (row - owed[i]).abs() <= slack(owed[i]),
            "row {i}: {row} against {}",
            owed[i]
        );
        assert!(
            (column - lent[i]).abs() <= slack(lent[i]),
            "column {i}: {column} against {}",
            lent[i]
        );
        assert_eq!(network.liabilities[i * size + i], 0.0);
    }
    assert!(network.liabilities.iter().all(|amount| *amount >= 0.0));
    assert_no_negative_zero(network);
}

/// `-0.0` equals `0.0` and is written differently in JSON.
fn assert_no_negative_zero(network: &ReconstructedNetwork) {
    assert!(network
        .liabilities
        .iter()
        .all(|amount| amount.is_sign_positive()));
}

// ---- US3: what cannot be is declared

#[test]
fn ec_004_two_lengths_are_an_error() {
    let error = Margins::new(vec![1.0, 2.0], vec![3.0]).unwrap_err();
    assert_eq!(
        error,
        ReconstructionError::LengthMismatch { owed: 2, lent: 1 }
    );
}

#[test]
fn ec_004_a_margin_that_is_not_an_amount_is_an_error() {
    for bad in [-1.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        for side in [MarginSide::Owed, MarginSide::Lent] {
            let (mut owed, mut lent) = (vec![1.0, 1.0], vec![1.0, 1.0]);
            match side {
                MarginSide::Owed => owed[1] = bad,
                MarginSide::Lent => lent[1] = bad,
            }
            match Margins::new(owed, lent).unwrap_err() {
                ReconstructionError::InvalidMargin {
                    side: blamed,
                    node,
                    value,
                } => {
                    assert_eq!((blamed, node), (side, 1));
                    assert_eq!(value.to_bits(), bad.to_bits());
                }
                other => panic!("expected InvalidMargin, got {other:?}"),
            }
        }
    }
}

#[test]
fn ec_004_the_message_says_which_side_and_which_node() {
    let owed = Margins::new(vec![1.0, -2.5], vec![0.0, 0.0]).unwrap_err();
    assert!(
        owed.to_string().contains("total owed by node 1 is -2.5"),
        "{owed}"
    );
    let lent = Margins::new(vec![0.0], vec![-2.5]).unwrap_err();
    assert!(
        lent.to_string().contains("total lent by node 0 is -2.5"),
        "{lent}"
    );
}

#[test]
fn ec_004_margins_that_overflow_when_added_are_an_error() {
    let error = Margins::new(vec![f64::MAX, f64::MAX], vec![0.0, 0.0]).unwrap_err();
    assert!(matches!(
        error,
        ReconstructionError::InvalidMargin {
            side: MarginSide::Owed,
            node: 1,
            ..
        }
    ));
}

#[test]
fn ec_005_a_tolerance_out_of_range_is_an_error() {
    let margins = Margins::new(vec![1.0, 0.0], vec![0.0, 1.0]).unwrap();
    for tolerance in [0.0, -1e-9, 1.1e-6, 1e-3, f64::INFINITY, f64::NAN] {
        let error = reconstruct_dense(&margins, tolerance, MAX_ITERATIONS).unwrap_err();
        assert!(
            matches!(
                error,
                ReconstructionError::InvalidSettings {
                    setting: "tolerance"
                }
            ),
            "{tolerance}: {error:?}"
        );
    }
}

#[test]
fn plan_002_ac_006_the_loosest_tolerance_is_one_in_a_million() {
    assert_eq!(MAX_TOLERANCE, 1e-6);
    let margins = Margins::new(vec![1.0, 0.0], vec![0.0, 1.0]).unwrap();
    assert!(reconstruct_dense(&margins, 1e-6, MAX_ITERATIONS).is_ok());
    let error = reconstruct_dense(&margins, 1e-6 + 1e-21, MAX_ITERATIONS).unwrap_err();
    assert_eq!(
        error,
        ReconstructionError::InvalidSettings {
            setting: "tolerance"
        }
    );
}

#[test]
fn ec_005_no_iterations_is_an_error() {
    let margins = Margins::new(vec![1.0, 0.0], vec![0.0, 1.0]).unwrap();
    let error = reconstruct_dense(&margins, TOLERANCE, 0).unwrap_err();
    assert_eq!(
        error,
        ReconstructionError::InvalidSettings {
            setting: "max_iterations"
        }
    );
}

#[test]
fn ec_003_a_single_bank_lending_to_itself_is_infeasible() {
    let error = solve(&[10.0, 0.0], &[10.0, 0.0]).unwrap_err();
    assert_eq!(
        error,
        ReconstructionError::Infeasible {
            node: 0,
            owed: 10.0,
            lent: 10.0,
            total: 10.0
        }
    );
}

#[test]
fn ac_008_above_the_limit_names_the_node() {
    let error = solve(&[5.0, 10.0], &[4.0, 11.0]).unwrap_err();
    assert_eq!(
        error,
        ReconstructionError::Infeasible {
            node: 1,
            owed: 10.0,
            lent: 11.0,
            total: 15.0
        }
    );
    let message = error.to_string();
    for part in ["node 1", "10", "11", "15"] {
        assert!(message.contains(part), "{message}");
    }
}

// ---- US2: a network with its proof

#[test]
fn ac_007_the_three_bank_chain_is_exact() {
    let network = solve(&[20.0, 15.0, 0.0], &[0.0, 20.0, 15.0]).unwrap();
    #[rustfmt::skip]
    let expected = [
        0.0, 20.0,  0.0, 0.0,
        0.0,  0.0, 15.0, 0.0,
        0.0,  0.0,  0.0, 0.0,
        0.0,  0.0,  0.0, 0.0,
    ];
    assert_eq!(network.liabilities, expected);
    assert_no_negative_zero(&network);
    assert_eq!(network.external_index(), 3);
    assert_eq!(network.report.iterations, 0);
    assert_eq!(
        (
            network.report.max_row_error,
            network.report.max_column_error
        ),
        (0.0, 0.0)
    );
    assert_eq!(network.report.total, 35.0);
    assert_eq!(network.report.interbank_gap_ratio, Some(0.0));
}

#[test]
fn ac_008_at_the_limit_returns_the_only_network() {
    // Node 1 owes 6 and is owed 4, and the total is 10: everything goes through it.
    let network = solve(&[1.0, 6.0, 3.0], &[2.0, 4.0, 4.0]).unwrap();
    #[rustfmt::skip]
    let expected = [
        0.0, 1.0, 0.0, 0.0,
        2.0, 0.0, 4.0, 0.0,
        0.0, 3.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0,
    ];
    assert_eq!(network.liabilities, expected);
    assert_eq!(network.report.iterations, 0);
}

#[test]
fn ac_008_a_step_to_each_side_of_the_limit() {
    // Node 0 owes 10 and is owed `lent`, and the total is 20 in the three cases.
    let owed = [10.0, 10.0];
    let just_below = solve(&owed, &[9.0, 11.0]).unwrap_err();
    assert!(
        matches!(just_below, ReconstructionError::Infeasible { node: 1, .. }),
        "{just_below:?}"
    );
    assert_eq!(solve(&owed, &[10.0, 10.0]).unwrap().report.iterations, 0);

    // With a third bank there is room below the limit, and RAS does the work.
    let below = solve(&[10.0, 5.0, 5.0], &[8.0, 6.0, 6.0]).unwrap();
    assert!(below.report.iterations > 0);
    let above = solve(&[10.0, 5.0, 5.0], &[10.0 + 1e-6, 5.0 - 1e-6, 5.0]).unwrap_err();
    assert!(
        matches!(above, ReconstructionError::Infeasible { node: 0, .. }),
        "{above:?}"
    );
    // An excess that the tolerance covers is the limit, not an error: decimals do not add up exactly.
    assert!(solve(&[10.0, 5.0, 5.0], &[10.0 + 1e-9, 5.0 - 1e-9, 5.0]).is_ok());
}

/// Two banks where the only network leaves bank 0 short by `gap`. The total is 10^12, so the floor is exactly 1, and what
/// is lent by bank 0 is 5 * 2^20, so a tolerance of 2^-20 of it is exactly 5: the error allowed is 6.
fn off_by(gap: f64) -> Result<ReconstructedNetwork, ReconstructionError> {
    let (total, lent) = (1e12, 5.0 * 1_048_576.0);
    let margins = Margins::new(
        vec![total - lent + gap, lent - gap],
        vec![lent, total - lent],
    )?;
    reconstruct_dense(&margins, 1.0 / 1_048_576.0, 1)
}

#[test]
fn plan_002_ac_005_an_error_equal_to_the_allowance_passes() {
    let network = off_by(6.0).unwrap();
    let column: f64 = (0..3).map(|i| network.liabilities[i * 3]).sum();
    assert_eq!(column, 5.0 * 1_048_576.0 - 6.0);
    assert_eq!(network.report.max_column_error, 6.0 / 1e12);
}

#[test]
fn plan_002_ac_005_a_larger_error_does_not() {
    for gap in [6.0 + 1.0 / 1024.0, 7.0] {
        let error = off_by(gap).unwrap_err();
        assert!(
            matches!(error, ReconstructionError::Infeasible { node: 0, .. }),
            "{error:?}"
        );
    }
}

#[test]
fn plan_002_ac_005_a_small_bank_that_is_wrong_is_not_approved() {
    // Finding 009. Banks 1 and 2 owe 0.5 each and can only owe it to each other: against the total of 1,000 nobody
    // sees it when it is missing.
    let (owed, lent) = ([999.0, 0.5, 0.5], [0.0, 500.0, 500.0]);
    let margins = Margins::new(owed.to_vec(), lent.to_vec()).unwrap();
    let network = reconstruct_dense(&margins, 1e-6, MAX_ITERATIONS).unwrap();
    for (i, expected) in [(1, 999.0 / 2.0), (2, 999.0 / 2.0), (6, 0.5), (9, 0.5)] {
        assert!((network.liabilities[i] - expected).abs() <= 1e-6 * expected);
    }
    assert!(network.report.max_error_vs_own_margin <= 1e-6 + 2e-9);
}

#[test]
fn ac_008_a_hair_below_the_limit_is_the_limit() {
    // Node 0 is 1e-8 short of the total of 20, inside the tolerance. RAS would not get there.
    let network = solve(&[10.0, 5.0, 5.0], &[10.0 - 1e-8, 5.0 + 1e-8, 5.0]).unwrap();
    assert_eq!(network.report.iterations, 0);
}

#[test]
fn ec_001_no_market_returns_an_empty_network() {
    for banks in [0, 1, 3] {
        let network = solve(&vec![0.0; banks], &vec![0.0; banks]).unwrap();
        assert_eq!(network.size, banks + 1);
        assert_eq!(network.liabilities, vec![0.0; (banks + 1) * (banks + 1)]);
        assert_eq!(
            (
                network.report.max_row_error,
                network.report.max_column_error
            ),
            (0.0, 0.0)
        );
        assert_eq!(
            (network.report.iterations, network.report.total.to_bits()),
            (0, 0)
        );
        assert_eq!(network.report.interbank_gap_ratio, None);
    }
}

#[test]
fn ec_002_nobody_borrowed_has_no_gap_ratio() {
    let network = solve(&[0.0, 0.0], &[4.0, 6.0]).unwrap();
    assert_eq!(
        network.liabilities,
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 4.0, 6.0, 0.0]
    );
    assert_eq!(network.report.iterations, 0);
    assert_eq!(network.report.interbank_gap_ratio, None);
}

#[test]
fn sc_002_phase0_case_a_the_chain_is_finished() {
    let network = solve(&[20.0, 15.0, 0.0], &[0.0, 20.0, 15.0]).unwrap();
    assert_meets(
        &network,
        &[20.0, 15.0, 0.0, 0.0],
        &[0.0, 20.0, 15.0, 0.0],
        35.0,
    );
}

#[test]
fn sc_002_phase0_case_b_a_matrix_of_zeros_is_an_error() {
    let error = solve(&[10.0, 0.0, 0.0], &[10.0, 0.0, 0.0]).unwrap_err();
    assert!(
        matches!(error, ReconstructionError::Infeasible { node: 0, .. }),
        "{error:?}"
    );
}

#[test]
fn sc_002_phase0_case_c_the_difference_goes_to_the_external_node() {
    let network = solve(&[10.0, 5.0, 0.0], &[5.0, 5.0, 0.0]).unwrap();
    #[rustfmt::skip]
    let expected = [
        0.0, 5.0, 0.0, 5.0,
        5.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0,
    ];
    assert_eq!(network.liabilities, expected);
}

#[test]
fn ac_005_rows_and_columns_add_up() {
    let network = solve(&[30.0, 20.0, 0.0, 50.0], &[25.0, 25.0, 40.0, 10.0]).unwrap();
    assert_meets(
        &network,
        &[30.0, 20.0, 0.0, 50.0, 0.0],
        &[25.0, 25.0, 40.0, 10.0, 0.0],
        100.0,
    );
    assert!(network.report.iterations > 0);
    // 10 is the smallest total, so the floor adds up to 1e-11 to its share.
    assert!(network.report.max_error_vs_own_margin <= TOLERANCE + 1e-11);
}

#[test]
fn ac_005_equal_banks_share_evenly() {
    // By hand: three equal banks that owe 10 each leave 5 for each of the other two.
    let network = solve(&[10.0; 3], &[10.0; 3]).unwrap();
    for i in 0..3 {
        for j in (0..3).filter(|j| *j != i) {
            assert!((network.liabilities[i * 4 + j] - 5.0).abs() < 1e-9);
        }
    }
}

#[test]
fn plan_002_ac_007_the_report_has_both_errors() {
    let (owed, lent) = ([30.0, 20.0, 0.0, 55.0, 0.0], [25.0, 25.0, 40.0, 10.0, 5.0]);
    let margins = Margins::new(owed[..4].to_vec(), lent[..4].to_vec()).unwrap();
    let network = reconstruct_dense(&margins, MAX_TOLERANCE, MAX_ITERATIONS).unwrap();
    let owes = |i: usize, j: usize| network.liabilities[i * 5 + j];
    let rows: [f64; 5] = std::array::from_fn(|i| (0..5).map(|j| owes(i, j)).sum::<f64>() - owed[i]);
    let columns: [f64; 5] =
        std::array::from_fn(|j| (0..5).map(|i| owes(i, j)).sum::<f64>() - lent[j]);
    let worst = |errors: &[f64; 5], size: &dyn Fn(usize) -> f64| {
        (0..5)
            .filter(|i| size(*i) > 0.0)
            .map(|i| errors[i].abs() / size(i))
            .fold(0.0, f64::max)
    };
    let (row, column) = (worst(&rows, &|_| 105.0), worst(&columns, &|_| 105.0));
    let own = worst(&rows, &|i| owed[i]).max(worst(&columns, &|j| lent[j]));
    assert!(
        own > 1e-9,
        "a loose tolerance has to leave an error to report"
    );
    assert!((network.report.max_row_error - row).abs() < 1e-15);
    assert!((network.report.max_column_error - column).abs() < 1e-15);
    assert!((network.report.max_error_vs_own_margin - own).abs() < 1e-14);
    assert_eq!(network.report.institutions_below_floor, 0);
}

#[test]
fn ac_005_a_row_that_adds_up_to_nothing_counts_in_the_error() {
    // Phase 0 skipped it. Node 0 owes 5e-12, and nobody is left to owe it to. It is below the floor, 1e-11 here.
    let network = solve(&[5e-12, 10.0], &[10.0 + 5e-12, 0.0]).unwrap();
    assert_eq!(network.liabilities[..3], [0.0; 3]);
    assert!((network.report.max_row_error - 5e-13).abs() < 1e-15);
    // A bank below the floor is counted, and it is not measured against itself: it would be 100 % wrong.
    assert_eq!(network.report.institutions_below_floor, 1);
    assert!(network.report.max_error_vs_own_margin < 1e-12);
    // Above the floor, there is no network.
    let error = solve(&[5e-9, 10.0], &[10.0 + 5e-9, 0.0]).unwrap_err();
    assert!(
        matches!(error, ReconstructionError::Infeasible { node: 0, .. }),
        "{error:?}"
    );
}

#[test]
fn plan_002_a_total_at_the_floor_is_not_below_it() {
    // The total is 10^12, so the floor is exactly 1.
    let below = |amount: f64| {
        let network = solve(&[1e12 - amount, 0.0, amount], &[0.0, 1e12, 0.0]).unwrap();
        network.report.institutions_below_floor
    };
    assert_eq!((below(1.0), below(0.5), below(0.0)), (0, 1, 0));
}

#[test]
fn ac_005_the_tolerance_is_the_limit_of_what_comes_back() {
    // After some rounds that leave an error of e, a tolerance of e needs no more of them and a tighter one does.
    let margins = Margins::new(vec![30.0, 20.0, 0.0, 50.0], vec![25.0, 25.0, 40.0, 10.0]).unwrap();
    let run = |tolerance: f64| {
        reconstruct_dense(&margins, tolerance, MAX_ITERATIONS)
            .unwrap()
            .report
    };
    let loose = run(MAX_TOLERANCE);
    let error = loose.max_error_vs_own_margin;
    assert_eq!(run(error), loose);
    assert_eq!(run(error * 0.99).iterations, loose.iterations + 1);
}

#[test]
fn ac_006_what_was_borrowed_in_excess_is_owed_to_the_external_node() {
    let network = solve(&[9.0, 6.0, 0.0], &[2.0, 3.0, 5.0]).unwrap();
    assert_meets(&network, &[9.0, 6.0, 0.0, 0.0], &[2.0, 3.0, 5.0, 5.0], 15.0);
    assert_eq!(network.report.total, 15.0);
    assert_eq!(network.report.interbank_gap_ratio, Some(-5.0 / 15.0));
}

#[test]
fn ac_006_what_was_lent_in_excess_is_owed_by_the_external_node() {
    let network = solve(&[2.0, 3.0, 5.0], &[9.0, 6.0, 0.0]).unwrap();
    assert_meets(&network, &[2.0, 3.0, 5.0, 5.0], &[9.0, 6.0, 0.0, 0.0], 15.0);
    assert_eq!(network.report.interbank_gap_ratio, Some(0.5));
}

#[test]
fn ac_009_one_iteration_is_not_enough_and_returns_no_matrix() {
    let margins = Margins::new(vec![30.0, 20.0, 0.0, 50.0], vec![25.0, 25.0, 40.0, 10.0]).unwrap();
    let error = reconstruct_dense(&margins, TOLERANCE, 1).unwrap_err();
    assert!(error.to_string().contains("1 iteration"), "{error}");
    let ReconstructionError::NotConverged { report } = error else {
        panic!("expected NotConverged, got {error:?}")
    };
    assert_eq!((report.iterations, report.total), (1, 100.0));
    assert!(report.max_row_error.max(report.max_column_error) > TOLERANCE);
}

#[test]
fn ac_010_two_runs_are_bitwise_equal() {
    let run = || solve(&[30.1, 20.7, 0.0, 50.3], &[25.9, 25.2, 40.4, 10.6]).unwrap();
    let bits = |network: &ReconstructedNetwork| -> Vec<u64> {
        network
            .liabilities
            .iter()
            .map(|amount| amount.to_bits())
            .collect()
    };
    let (first, second) = (run(), run());
    assert_eq!(bits(&first), bits(&second));
    assert_eq!(first.report, second.report);
}

#[test]
fn a_negative_zero_margin_does_not_reach_the_network() {
    assert_no_negative_zero(&solve(&[-0.0, 5.0], &[5.0, -0.0]).unwrap());
    assert_no_negative_zero(&solve(&[-0.0, -0.0], &[-0.0, -0.0]).unwrap());
}

#[test]
fn amounts_that_break_the_arithmetic_are_never_returned_as_a_network() {
    // From 1e300 to 1e-300 the scaling factors overflow or vanish on the way.
    for tiny in [1e-300, 5e-324] {
        match solve(&[1e300, tiny, 1.0], &[tiny, 1.0, 1e300]) {
            Ok(network) => assert_meets(
                &network,
                &[1e300, tiny, 1.0, 0.0],
                &[tiny, 1.0, 1e300, 0.0],
                1e300,
            ),
            Err(error) => assert!(
                matches!(error, ReconstructionError::NotConverged { .. }),
                "{error:?}"
            ),
        }
    }
}

// ---- The shape of a network, plan 002. Every case is counted by hand

/// Active banks, links between them, links with the external node, density and reciprocity.
fn shape(owed: &[f64], lent: &[f64]) -> (usize, usize, usize, f64, f64) {
    let shape = solve(owed, lent).unwrap().shape;
    assert!(!shape.at_minimum_density);
    (
        shape.active_institutions,
        shape.links,
        shape.external_links,
        shape.density,
        shape.reciprocity,
    )
}

#[test]
fn plan_002_the_shape_of_the_three_bank_chain() {
    let chain = shape(&[20.0, 15.0, 0.0], &[0.0, 20.0, 15.0]);
    assert_eq!(chain, (3, 2, 0, 2.0 / 6.0, 0.0));
}

#[test]
fn plan_002_the_shape_of_three_equal_banks() {
    assert_eq!(shape(&[10.0; 3], &[10.0; 3]), (3, 6, 0, 1.0, 1.0));
}

#[test]
fn plan_002_the_external_node_does_not_count_in_the_density() {
    // Nine debts among three banks and the external node. With all of them counted, the density would be 9 / 6.
    assert_eq!(shape(&[10.0; 3], &[9.0; 3]), (3, 6, 3, 1.0, 1.0));
    assert_eq!(shape(&[9.0; 3], &[10.0; 3]), (3, 6, 3, 1.0, 1.0));
    // Banks 0 and 1 owe each other, both owe bank 2 and both owe the external node.
    let gap = shape(&[9.0, 6.0, 0.0], &[2.0, 3.0, 5.0]);
    assert_eq!(gap, (3, 4, 2, 4.0 / 6.0, 0.5));
}

#[test]
fn plan_002_a_bank_below_the_floor_does_not_count_in_the_density() {
    // Bank 3 owes a tenth of the floor and is owed nothing: the other three are the network.
    let dust = shape(&[10.0, 10.0, 10.0, 3e-12], &[10.0, 10.0, 10.0, 0.0]);
    assert_eq!((dust.0, dust.1, dust.3), (3, 6, 1.0));
}

#[test]
fn plan_002_ec_001_an_empty_network_has_no_density() {
    for banks in [0, 1, 3] {
        let empty = shape(&vec![0.0; banks], &vec![0.0; banks]);
        assert_eq!(empty, (0, 0, 0, 0.0, 0.0));
    }
}

#[test]
fn plan_002_ec_004_one_active_bank_does_not_divide_by_zero() {
    assert_eq!(shape(&[10.0, 0.0], &[0.0, 0.0]), (1, 0, 1, 0.0, 0.0));
}

// ---- SC-001: 10,000 random networks for each property

mod properties {
    use proptest::prelude::*;
    use proptest::test_runner::FileFailurePersistence;

    use super::*;

    /// Whole amounts, up to 10^12: their sums are exact, so the test can decide without rounding.
    type Totals = (Vec<u64>, Vec<u64>);

    fn amount() -> impl Strategy<Value = u64> {
        prop_oneof![1 => Just(0), 2 => 0..=1_000_000_000_000_u64]
    }

    fn side(banks: std::ops::RangeInclusive<usize>) -> impl Strategy<Value = Totals> {
        banks.prop_flat_map(|n| {
            (
                prop::collection::vec(amount(), n),
                prop::collection::vec(amount(), n),
            )
        })
    }

    /// Any network of 2 to 50 banks, with or without a gap between both sides.
    fn any_totals() -> impl Strategy<Value = Totals> {
        (side(2..=50), any::<bool>()).prop_map(|((mut owed, mut lent), balanced)| {
            if balanced {
                let (borrowed, given) = (owed.iter().sum::<u64>(), lent.iter().sum::<u64>());
                owed[0] += given.saturating_sub(borrowed);
                lent[1] += borrowed.saturating_sub(given);
            }
            (owed, lent)
        })
    }

    /// A bank that owes and is owed almost the whole total: at the limit, a hair away or some way below it.
    fn totals_near_the_limit() -> impl Strategy<Value = Totals> {
        let step = prop_oneof![
            3 => Just(0_i64),
            2 => -3..=3_i64,
            2 => -1_000_000..=1_000_000_i64,
            2 => -100_000_000_000..=0_i64,
        ];
        (side(1..=6), step.clone(), step).prop_map(|((mut owed, mut lent), to_owed, to_lent)| {
            let hub_owed = lent.iter().sum::<u64>().saturating_add_signed(to_owed);
            let hub_lent = owed.iter().sum::<u64>().saturating_add_signed(to_lent);
            owed.push(hub_owed);
            lent.push(hub_lent);
            (owed, lent)
        })
    }

    fn totals() -> impl Strategy<Value = Totals> {
        prop_oneof![3 => any_totals(), 1 => totals_near_the_limit()]
    }

    fn as_f64(side: &[u64], scale: f64) -> Vec<f64> {
        side.iter().map(|amount| *amount as f64 * scale).collect()
    }

    /// The total, and the bank that owes and is owed the most.
    fn total_and_hub((owed, lent): &Totals) -> (u64, usize) {
        let total = owed.iter().sum::<u64>().max(lent.iter().sum());
        let hub = (0..owed.len()).rev().max_by_key(|i| owed[*i] + lent[*i]);
        (total, hub.unwrap())
    }

    fn config() -> ProptestConfig {
        ProptestConfig {
            cases: 10_000,
            failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
                "tests/reconstruction.proptest-regressions",
            ))),
            ..ProptestConfig::default()
        }
    }

    proptest! {
        #![proptest_config(config())]

        #[test]
        fn sc_001_a_network_that_comes_back_meets_its_totals(totals in totals()) {
            let (owed, lent) = (as_f64(&totals.0, 1.0), as_f64(&totals.1, 1.0));
            if let Ok(network) = solve(&owed, &lent) {
                let (borrowed, given): (f64, f64) = (owed.iter().sum(), lent.iter().sum());
                let owed = [owed, vec![(given - borrowed).max(0.0)]].concat();
                let lent = [lent, vec![(borrowed - given).max(0.0)]].concat();
                assert_meets(&network, &owed, &lent, borrowed.max(given));
            }
        }

        #[test]
        fn sc_001_infeasible_if_and_only_if_a_bank_exceeds_the_total(totals in totals()) {
            let (total, hub) = total_and_hub(&totals);
            let (owed, lent) = (totals.0[hub], totals.1[hub]);
            // The only network of the limit misses both totals of that bank by the same: what it exceeds, or falls short.
            let allowance = TOLERANCE * owed.min(lent) as f64 + MARGIN_FLOOR * total as f64;
            let excess = (owed + lent) as f64 - total as f64;
            prop_assume!((excess.abs() - allowance).abs() > 1e-3);
            match solve(&as_f64(&totals.0, 1.0), &as_f64(&totals.1, 1.0)) {
                Err(ReconstructionError::Infeasible { node, .. }) => {
                    prop_assert!(excess > allowance);
                    prop_assert_eq!(node, hub);
                }
                Err(ReconstructionError::NotConverged { .. }) => {
                    // That close to the limit there is always an answer, and far from it too.
                    prop_assert!(-excess > allowance, "{excess} of {total}");
                    prop_assert!(-excess < 0.05 * total as f64, "{excess} of {total}");
                }
                Err(other) => prop_assert!(false, "{other:?}"),
                Ok(_) => prop_assert!(excess <= allowance),
            }
        }

        #[test]
        fn sc_001_the_unit_of_the_amounts_does_not_matter(totals in totals()) {
            // 1,024 is a power of two, so nothing is rounded and both runs have to match exactly.
            let network = solve(&as_f64(&totals.0, 1.0), &as_f64(&totals.1, 1.0));
            let scaled = solve(&as_f64(&totals.0, 1024.0), &as_f64(&totals.1, 1024.0));
            match (network, scaled) {
                (Ok(network), Ok(scaled)) => {
                    let expected: Vec<f64> = network.liabilities.iter().map(|amount| amount * 1024.0).collect();
                    prop_assert_eq!(scaled.liabilities, expected);
                    prop_assert_eq!(scaled.report.iterations, network.report.iterations);
                }
                (Err(error), Err(scaled)) => {
                    prop_assert_eq!(std::mem::discriminant(&error), std::mem::discriminant(&scaled));
                }
                (one, other) => prop_assert!(false, "{one:?} against {other:?}"),
            }
        }
    }
}
