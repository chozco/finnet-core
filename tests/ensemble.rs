//! User stories 2, 3 and 4 of plan 002: sparse networks that are always possible, the same ones in every run, and what they
//! look like.

use finnet_core::ensemble::{NetworkMethod, NetworkSampler, NetworkSettings};
use finnet_core::reconstruct::{
    reconstruct_dense, Margins, ReconstructedNetwork, ReconstructionError, MARGIN_FLOOR,
};

const TOLERANCE: f64 = 1e-9;

fn sparse(target_density: f64, ensemble_size: usize) -> NetworkSettings {
    NetworkSettings {
        seed: 42,
        ensemble_size,
        method: NetworkMethod::Sparse { target_density },
        tolerance: TOLERANCE,
        max_iterations: 1_000,
    }
}

fn sampler(
    owed: &[f64],
    lent: &[f64],
    settings: NetworkSettings,
) -> Result<NetworkSampler, ReconstructionError> {
    NetworkSampler::new(&Margins::new(owed.to_vec(), lent.to_vec())?, settings)
}

/// Adds up rows and columns apart from the engine. The external node takes the difference.
fn assert_meets(network: &ReconstructedNetwork, owed: &[f64], lent: &[f64]) {
    let size = network.size;
    assert_eq!(size, owed.len() + 1);
    let (borrowed, given): (f64, f64) = (owed.iter().sum(), lent.iter().sum());
    let total = borrowed.max(given);
    let owed = [owed, &[(given - borrowed).max(0.0)]].concat();
    let lent = [lent, &[(borrowed - given).max(0.0)]].concat();
    // Each node by its own total, plus the floor and what adding up in another order may round.
    let slack = |margin: f64| TOLERANCE * margin + 1.1 * MARGIN_FLOOR * total;
    for i in 0..size {
        let row: f64 = (0..size).map(|j| network.liabilities[i * size + j]).sum();
        let column: f64 = (0..size).map(|j| network.liabilities[j * size + i]).sum();
        assert!((row - owed[i]).abs() <= slack(owed[i]), "row {i}: {row}");
        assert!(
            (column - lent[i]).abs() <= slack(lent[i]),
            "column {i}: {column}"
        );
        assert_eq!(network.liabilities[i * size + i], 0.0);
    }
    assert!(network
        .liabilities
        .iter()
        .all(|amount| *amount >= 0.0 && amount.is_sign_positive()));
    assert!((0.0..=1.0).contains(&network.shape.density));
}

fn bits(network: &ReconstructedNetwork) -> Vec<u64> {
    network
        .liabilities
        .iter()
        .map(|amount| amount.to_bits())
        .collect()
}

/// Thirty banks of very different sizes. A third only lends, a third only borrows and the rest does both.
fn thirty_banks() -> (Vec<f64>, Vec<f64>) {
    let size = |i: usize| 1.5_f64.powi((i * 7 % 30) as i32) + i as f64;
    let owed = (0..30).map(|i| if i % 3 == 0 { 0.0 } else { size(i) });
    let lent = (0..30).map(|i| if i % 3 == 1 { 0.0 } else { size(i + 4) });
    (owed.collect(), lent.collect())
}

// ---- US2: one sparse network

#[test]
fn ac_008_rows_and_columns_add_up() {
    let (owed, lent) = thirty_banks();
    let sampler = sampler(&owed, &lent, sparse(0.1, 200)).unwrap();
    for replica in 0..200 {
        let network = sampler.network(replica).unwrap();
        assert_meets(&network, &owed, &lent);
        // 30 banks, 870 pairs.
        assert_eq!(
            (network.shape.active_institutions, network.shape.links),
            (30, 87)
        );
        assert_eq!(network.shape.density, 87.0 / 870.0);
        assert!(network.shape.external_links > 0);
        assert!(!network.shape.at_minimum_density);
    }
}

#[test]
fn ac_009_the_target_is_rounded_to_the_nearest_link() {
    let (owed, lent) = thirty_banks();
    // 0.1 of 870 is 87. Less than half a link goes down, half or more goes up.
    for (target_density, links) in [(87.4 / 870.0, 87), (87.6 / 870.0, 88)] {
        let sampler = sampler(&owed, &lent, sparse(target_density, 1)).unwrap();
        assert_eq!(sampler.network(0).unwrap().shape.links, links);
    }
}

#[test]
fn ac_010_a_density_below_the_minimum_uses_the_minimum_and_says_so() {
    let (owed, lent) = thirty_banks();
    for target_density in [0.0, 0.01] {
        let sampler = sampler(&owed, &lent, sparse(target_density, 20)).unwrap();
        for replica in 0..20 {
            let network = sampler.network(replica).unwrap();
            assert!(network.shape.at_minimum_density);
            assert!(network.shape.links > 9);
            assert_meets(&network, &owed, &lent);
        }
    }
}

#[test]
fn ac_011_the_chain_is_the_same_in_every_replica() {
    #[rustfmt::skip]
    let chain = [
        0.0, 20.0,  0.0, 0.0,
        0.0,  0.0, 15.0, 0.0,
        0.0,  0.0,  0.0, 0.0,
        0.0,  0.0,  0.0, 0.0,
    ];
    // Two links of six pairs: at 4 % they are more than the target, and at 100 % there is no other to add.
    for (target_density, is_minimum) in [(0.04, true), (1.0, false)] {
        let settings = sparse(target_density, 10);
        let sampler = sampler(&[20.0, 15.0, 0.0], &[0.0, 20.0, 15.0], settings).unwrap();
        for replica in 0..10 {
            let network = sampler.network(replica).unwrap();
            assert_eq!(network.liabilities, chain);
            assert_eq!(network.shape.links, 2);
            assert_eq!(network.shape.at_minimum_density, is_minimum);
        }
    }
}

#[test]
fn ac_011_above_the_limit_names_the_bank() {
    let error = sampler(&[5.0, 10.0], &[4.0, 11.0], sparse(0.04, 10)).err();
    assert_eq!(
        error,
        Some(ReconstructionError::Infeasible {
            node: 1,
            owed: 10.0,
            lent: 11.0,
            total: 15.0
        })
    );
}

#[test]
fn ac_012_no_replica_fails_just_below_the_limit() {
    // Bank 0 owes and is owed 0.999999 of the total.
    let (owed, lent) = (
        [500_000.0, 300_000.0, 200_000.0],
        [499_999.0, 250_000.0, 250_001.0],
    );
    let sampler = sampler(&owed, &lent, sparse(0.04, 1_000)).unwrap();
    for replica in 0..1_000 {
        assert_meets(&sampler.network(replica).unwrap(), &owed, &lent);
    }
}

#[test]
fn ac_020_dense_is_the_network_of_plan_001() {
    let (owed, lent) = thirty_banks();
    let settings = NetworkSettings {
        method: NetworkMethod::Dense,
        ..sparse(0.0, 1)
    };
    let network = sampler(&owed, &lent, settings).unwrap().network(0).unwrap();
    let margins = Margins::new(owed, lent).unwrap();
    assert_eq!(
        network,
        reconstruct_dense(&margins, TOLERANCE, 1_000).unwrap()
    );
}

/// The setting that a sampler of a valid market is rejected for.
fn rejected(settings: NetworkSettings) -> &'static str {
    match sampler(&[1.0, 0.0], &[0.0, 1.0], settings).err() {
        Some(ReconstructionError::InvalidSettings { setting }) => setting,
        other => panic!("expected InvalidSettings, got {other:?}"),
    }
}

#[test]
fn ac_020_dense_needs_a_set_of_one() {
    for ensemble_size in [0, 2, 1_000] {
        let settings = NetworkSettings {
            method: NetworkMethod::Dense,
            ..sparse(0.0, ensemble_size)
        };
        assert_eq!(rejected(settings), "ensemble_size");
    }
}

#[test]
fn ec_006_a_set_of_zero_is_an_error() {
    assert_eq!(rejected(sparse(0.04, 0)), "ensemble_size");
}

#[test]
fn ec_006_a_density_out_of_range_is_an_error() {
    for density in [-0.01, 1.01, f64::NAN, f64::INFINITY] {
        assert_eq!(rejected(sparse(density, 1)), "target_density", "{density}");
    }
    for density in [0.0, 1.0] {
        assert!(sampler(&[1.0, 0.0], &[0.0, 1.0], sparse(density, 1)).is_ok());
    }
}

#[test]
fn ec_006_the_other_settings_have_their_range_too() {
    let settings = NetworkSettings {
        tolerance: 1.1e-6,
        ..sparse(0.04, 1)
    };
    assert_eq!(rejected(settings), "tolerance");
    let settings = NetworkSettings {
        max_iterations: 0,
        ..sparse(0.04, 1)
    };
    assert_eq!(rejected(settings), "max_iterations");
}

#[test]
fn a_number_outside_the_set_is_an_error() {
    let sampler = sampler(&[1.0, 0.0], &[0.0, 1.0], sparse(0.04, 3)).unwrap();
    assert!(sampler.network(2).is_ok());
    assert_eq!(
        sampler.network(3).unwrap_err(),
        ReconstructionError::InvalidSettings { setting: "replica" }
    );
}

#[test]
fn ec_001_no_market_gives_empty_networks() {
    let sampler = sampler(&[0.0; 3], &[0.0; 3], sparse(0.04, 2)).unwrap();
    let network = sampler.network(1).unwrap();
    assert_eq!(network.liabilities, [0.0; 16]);
    assert_eq!(
        (network.shape.density, network.shape.reciprocity),
        (0.0, 0.0)
    );
    assert_eq!(network.report.interbank_gap_ratio, None);
}

#[test]
fn ec_002_a_bank_below_the_floor_is_left_out_and_counted() {
    let (mut owed, lent) = thirty_banks();
    owed[0] = 1e-13 * owed.iter().sum::<f64>();
    let network = sampler(&owed, &lent, sparse(0.1, 1))
        .unwrap()
        .network(0)
        .unwrap();
    assert!(network.liabilities[..31]
        .iter()
        .all(|amount| *amount == 0.0));
    assert_eq!(network.report.institutions_below_floor, 1);
    assert_meets(&network, &owed, &lent);
}

#[test]
fn ec_003_a_gap_made_of_rounding_never_blocks_the_draw() {
    let (owed, lent) = ([0.1, 0.2, 0.3, 0.0], [0.0, 0.3, 0.2, 0.1]);
    assert_ne!(owed.iter().sum::<f64>(), lent.iter().sum::<f64>());
    let sampler = sampler(&owed, &lent, sparse(0.3, 200)).unwrap();
    for replica in 0..200 {
        let network = sampler.network(replica).unwrap();
        assert_eq!(network.shape.external_links, 0);
        assert_meets(&network, &owed, &lent);
    }
}

#[test]
fn ec_004_one_bank_deals_only_with_the_external_node() {
    let sampler = sampler(&[10.0, 0.0], &[0.0, 0.0], sparse(0.5, 2)).unwrap();
    let network = sampler.network(1).unwrap();
    assert_eq!(network.liabilities[2], 10.0);
    assert_eq!((network.shape.links, network.shape.external_links), (0, 1));
    assert_eq!(network.shape.density, 0.0);
}

#[test]
fn ec_005_the_whole_market_is_used_and_the_density_is_the_real_one() {
    // 20 debtors by 20 creditors, less the 10 that are the same bank: 390 of 870 pairs.
    let (owed, lent) = thirty_banks();
    let network = sampler(&owed, &lent, sparse(1.0, 1))
        .unwrap()
        .network(0)
        .unwrap();
    assert_eq!(network.shape.links, 390);
    assert_eq!(network.shape.density, 390.0 / 870.0);
    assert_meets(&network, &owed, &lent);
}

#[test]
fn too_few_steps_return_the_errors_and_no_network() {
    let (owed, lent) = thirty_banks();
    let settings = NetworkSettings {
        max_iterations: 1,
        ..sparse(0.05, 1)
    };
    let error = sampler(&owed, &lent, settings)
        .unwrap()
        .network(0)
        .unwrap_err();
    let ReconstructionError::NotConverged { report } = error else {
        panic!("expected NotConverged, got {error:?}")
    };
    assert_eq!(report.iterations, 1);
    assert!(report.max_error_vs_own_margin > TOLERANCE);
}

#[test]
fn two_replicas_are_two_networks() {
    let (owed, lent) = thirty_banks();
    let sampler = sampler(&owed, &lent, sparse(0.1, 2)).unwrap();
    let (first, second) = (sampler.network(0).unwrap(), sampler.network(1).unwrap());
    assert_ne!(bits(&first), bits(&second));
    assert_eq!(bits(&first), bits(&sampler.network(0).unwrap()));
}
