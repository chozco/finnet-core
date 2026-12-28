//! User stories 2, 3 and 4 of plan 002: sparse networks that are always possible, the same ones in every run, and what they
//! look like.

mod common;

use std::collections::HashSet;

use finnet_core::contract::{Band, NetworkMethod};
use finnet_core::ensemble::{
    EnsembleNetworkSummary, NetworkFigures, NetworkSampler, NetworkSettings, ReplicaError,
    SummaryError, MAX_ENSEMBLE_SIZE,
};
use finnet_core::reconstruct::{
    reconstruct_dense, Margins, ReconstructedNetwork, ReconstructionError, MARGIN_FLOOR,
};
use serde_json::Value;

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
    let external = owed.len();
    assert_eq!(size, external + 1);
    let (borrowed, given): (f64, f64) = (owed.iter().sum(), lent.iter().sum());
    let total = borrowed.max(given);
    let is_dropped = |amount: &&f64| **amount > 0.0 && **amount < MARGIN_FLOOR * total;
    let dropped = owed.iter().chain(lent).filter(is_dropped).count();
    let owed = [owed, &[(given - borrowed).max(0.0)]].concat();
    let lent = [lent, &[(borrowed - given).max(0.0)]].concat();
    // Each node by its own total, plus the floor and what adding up in another order may round. A total below the floor
    // counts as zero, and the external node is left without it.
    let slack = |node: usize, margin: f64| {
        let floors = if node == external { 1 + dropped } else { 1 };
        TOLERANCE * margin + 1.1 * MARGIN_FLOOR * total * floors as f64
    };
    for i in 0..size {
        let row: f64 = (0..size).map(|j| network.liabilities[i * size + j]).sum();
        let column: f64 = (0..size).map(|j| network.liabilities[j * size + i]).sum();
        assert!((row - owed[i]).abs() <= slack(i, owed[i]), "row {i}: {row}");
        assert!(
            (column - lent[i]).abs() <= slack(i, lent[i]),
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
    for (target_density, links) in [
        (86.5 / 870.0, 87),
        (87.4 / 870.0, 87),
        (87.5 / 870.0, 88),
        (87.6 / 870.0, 88),
    ] {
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
fn ac_011_a_bank_above_the_limit_by_less_than_the_floor_is_accepted() {
    // Bank 2 exceeds the total by 1 and the floor is a hair more than 1. The gap of 1 is below the floor, and bank 2 needs it:
    // the dense network accepts these totals, and the sparse one too.
    let (owed, lent) = (
        [185_438_773_947.0, 814_561_226_052.0, 2.0],
        [0.0, 0.0, 1e12],
    );
    let sampler = sampler(&owed, &lent, sparse(0.04, 1)).unwrap();
    assert_meets(&sampler.network(0).unwrap(), &owed, &lent);
}

#[test]
fn ac_011_the_dense_network_decides_what_is_possible() {
    // Bank 1 exceeds the total by a hair less than the floor. Leaving out the last amount, 1e-16 of the total, is enough to
    // make it a hair more.
    let owed = [
        1136.0000000000312,
        1.8540518111764053e-9,
        5.663768284455131e-13,
    ];
    let lent = [0.0, 1136.0000000011673, 0.0];
    let margins = Margins::new(owed.to_vec(), lent.to_vec()).unwrap();
    assert!(reconstruct_dense(&margins, TOLERANCE, 1).is_ok());
    let sampler = sampler(&owed, &lent, sparse(0.04, 1)).unwrap();
    assert_meets(&sampler.network(0).unwrap(), &owed, &lent);
}

#[test]
fn ac_011_a_bank_that_needs_those_below_the_floor_has_them() {
    // Bank 3 is at the limit, and the floor is 98.2. Without the 82 and the 66, nobody could owe it its 99.
    let owed = [0.0, 0.0, 0.0, 98_159_553_742_665.0];
    let lent = [82.0, 98_159_553_742_517.0, 66.0, 99.0];
    let sampler = sampler(&owed, &lent, sparse(0.0, 1)).unwrap();
    let network = sampler.network(0).unwrap();
    assert_eq!(
        network.liabilities[3 * 5..4 * 5],
        [82.0, lent[1], 66.0, 0.0, 0.0]
    );
    assert_eq!(network.liabilities[4 * 5..], [0.0, 0.0, 0.0, 99.0, 0.0]);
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
fn ac_012_no_replica_fails_with_banks_of_very_different_sizes() {
    // Some banks close among themselves to the last peso, so a link from one group to another could only carry 0.
    let markets: [(&[f64], &[f64], f64); 2] = [
        (
            &[3.0, 15_162_308_257.0, 0.0, 2_851.0, 0.0, 234_397_482.0],
            &[0.0, 0.0, 124.0, 48.0, 234_397_310.0, 15_162_311_108.0],
            0.28,
        ),
        (
            &[8_986_275_215.0, 8.0, 5.0, 854_507_170_471.0, 948_281_992.0],
            &[
                0.0,
                463_036_268.0,
                18_445.0,
                485_227_279.0,
                863_493_445_686.0,
            ],
            0.4,
        ),
    ];
    // Groups that close except for 2 units, joined by a link of 3e-14 of the total.
    let almost_closed: (&[f64], &[f64], f64) = (
        &[
            62_159_352_905_469.0,
            19_766_050_454.0,
            171.0,
            149.0,
            39.0,
            6_663_019_023_909.0,
            2.0,
        ],
        &[
            19_766_050_452.0,
            62_159_352_905_469.0,
            149.0,
            39.0,
            171.0,
            2.0,
            6_663_019_023_909.0,
        ],
        0.04,
    );
    // Groups joined by links of 1e-14 of the total, that can only carry rounding.
    let rounding: (&[f64], &[f64], f64) = (
        &[
            211_733_159_935.0,
            0.0,
            48_908.0,
            37_907.16056537358,
            37_603.0,
            521_284_008_646.0,
            2_572_275_383_685.0,
            53.015294362714634,
            0.013658439588358703,
        ],
        &[
            53.0,
            211_733_159_935.0,
            0.0,
            48_908.0,
            37_907.0,
            37_603.031149126444,
            521_284_008_646.0,
            2_572_275_383_685.0,
            0.0,
        ],
        0.47,
    );
    // A bank at the limit, and others with less than what the draw takes for rounding.
    let crumbs: (&[f64], &[f64], f64) = (
        &[
            13_715_276_034_663.0,
            0.0,
            11_364.259457127126,
            3.1586063751216464,
            0.0,
            9.838360577334074,
            8.896859085845634,
        ],
        &[
            11_365.437159458188,
            0.043398821924989076,
            13_715_276_034_661.78,
            0.0,
            0.0,
            9.104857004616063,
            0.0,
        ],
        0.04,
    );
    for (owed, lent, target_density) in markets.into_iter().chain([almost_closed, crumbs, rounding])
    {
        let settings = sparse(target_density, 2_000);
        let max_iterations = 200;
        let settings = NetworkSettings {
            max_iterations,
            ..settings
        };
        for network in sampler(owed, lent, settings)
            .unwrap()
            .run(|_, network| network.clone())
        {
            assert_meets(&network.unwrap(), owed, lent);
        }
    }
}

/// The smallest amount above zero.
fn smallest_debt(network: &ReconstructedNetwork) -> f64 {
    let debts = network
        .liabilities
        .iter()
        .copied()
        .filter(|amount| *amount > 0.0);
    debts.fold(f64::INFINITY, f64::min)
}

#[test]
fn ac_009_every_link_that_counts_carries_something() {
    // Whole amounts: with these totals a link carries a good part of a unit, or it can only carry 0.
    let (owed, lent) = ([9.0, 6.0, 0.0, 5.0], [2.0, 3.0, 8.0, 7.0]);
    let sampler = sampler(&owed, &lent, sparse(0.5, 1_000)).unwrap();
    for network in sampler.run(|_, network| network.clone()) {
        let network = network.unwrap();
        assert_eq!(network.shape.links, 6);
        assert!(smallest_debt(&network) > 1e-3, "{:?}", network.liabilities);
        assert_meets(&network, &owed, &lent);
    }
}

#[test]
fn ac_009_three_equal_banks_have_three_links_or_six() {
    // What one owes another decides the rest, and all are above zero or half of them are not.
    let equal = [5.0; 3];
    for (target, links) in [(3, 3), (4, 3), (5, 3), (6, 6)] {
        let sampler = sampler(&equal, &equal, sparse(f64::from(target) / 6.0, 100)).unwrap();
        for network in sampler.run(|_, network| network.clone()) {
            let network = network.unwrap();
            assert_eq!(network.shape.links, links, "target {target}");
            assert!(smallest_debt(&network) > 1.0);
            assert_meets(&network, &equal, &equal);
        }
    }
}

#[test]
fn ac_009_without_the_exact_number_it_is_the_closest_below() {
    // These totals allow 3, 4 or 6 links. A draw that asks for 5 ends in 3 or in 4.
    let sampler = sampler(&[2.0, 1.0, 1.0], &[1.0, 2.0, 1.0], sparse(5.0 / 6.0, 200)).unwrap();
    for links in sampler.run(|_, network| network.shape.links) {
        assert_eq!(links, Ok(4));
    }
}

#[test]
fn ac_009_a_draw_that_ends_short_starts_again() {
    // Trying every set of links finds one with this number. A single draw ends one link short in part of the replicas.
    let markets: [(&[f64], &[f64], usize); 4] = [
        (&[3.0; 4], &[3.0; 4], 9),
        (&[1.0, 0.0, 5.0, 5.0], &[5.0, 1.0, 0.0, 5.0], 4),
        (&[2.0, 5.0, 5.0, 4.0], &[4.0, 2.0, 5.0, 5.0], 5),
        // One draw of every hundred reaches it.
        (&[3.0, 98.0, 7_422.0], &[7_422.0, 3.0, 98.0], 5),
    ];
    for (owed, lent, links) in markets {
        let pairs = owed.len() * (owed.len() - 1);
        let settings = sparse(links as f64 / pairs as f64, 1_000);
        let sampler = sampler(owed, lent, settings).unwrap();
        for shape in sampler.run(|_, network| network.shape.clone()) {
            let shape = shape.unwrap();
            assert!(shape.links >= links, "{} of {links}, {owed:?}", shape.links);
            assert_eq!(shape.at_minimum_density, shape.links > links);
        }
    }
}

#[test]
fn ec_003_a_gap_just_below_the_floor_does_not_use_up_the_iterations() {
    let markets: [(&[f64], &[f64]); 4] = [
        (
            &[6e11, 3e11, 1e11, 0.0],
            &[0.0, 5e11, 5e11 - 1e3, 1e3 + 0.9],
        ),
        (
            &[6e14, 4e14 - 1_000.0, 1_000.0, 0.0, 0.0],
            &[0.0, 0.0, 0.0, 5e14, 5e14 - 995.0],
        ),
        (
            &[0.4 + 8e-13, 0.3, 0.2, 0.0999, 0.0001],
            &[0.2, 0.2, 0.3, 0.2999, 0.0001],
        ),
        // The last bank is a hair below the floor, so it is left out.
        (
            &[0.4, 0.3, 0.2, 0.0999, 0.0001, 9e-13],
            &[0.2, 0.2, 0.3, 0.2999, 0.0001, 0.0],
        ),
    ];
    for (owed, lent) in markets {
        for target_density in [0.04, 0.3, 0.5] {
            let sampler = sampler(owed, lent, sparse(target_density, 1_000)).unwrap();
            for network in sampler.run(|_, network| network.clone()) {
                let network = network.unwrap();
                assert!(
                    network.report.iterations < 50,
                    "{}",
                    network.report.iterations
                );
                assert_meets(&network, owed, lent);
            }
        }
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
fn ec_006_a_set_that_would_run_out_of_memory_is_an_error() {
    assert_eq!(MAX_ENSEMBLE_SIZE, 1_000_000);
    let largest = sparse(0.04, MAX_ENSEMBLE_SIZE);
    assert!(sampler(&[1.0, 0.0], &[0.0, 1.0], largest).is_ok());
    for ensemble_size in [MAX_ENSEMBLE_SIZE + 1, 4_294_967_295, usize::MAX] {
        assert_eq!(rejected(sparse(0.04, ensemble_size)), "ensemble_size");
    }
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

// ---- US3: the set

/// Runs `work` in a pool of its own. RAYON_NUM_THREADS is read once per process and would not change anything here.
fn with_threads<T: Send>(threads: usize, work: impl FnOnce() -> T + Send) -> T {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
        .install(work)
}

fn all_bits(sampler: &NetworkSampler) -> Vec<Vec<u64>> {
    let networks = sampler.run(|_, network| bits(network));
    networks.into_iter().map(Result::unwrap).collect()
}

#[test]
fn ac_013_the_bits_do_not_depend_on_the_threads() {
    let (owed, lent) = thirty_banks();
    let sampler = sampler(&owed, &lent, sparse(0.1, 200)).unwrap();
    let alone = with_threads(1, || all_bits(&sampler));
    assert_eq!(alone.len(), 200);
    for threads in [2, 3, 8] {
        assert!(
            with_threads(threads, || all_bits(&sampler)) == alone,
            "{threads} threads"
        );
    }
}

#[test]
fn ac_013_the_summary_does_not_depend_on_the_threads() {
    let (owed, lent) = thirty_banks();
    let sampler = sampler(&owed, &lent, sparse(0.0, 200)).unwrap();
    let written = || {
        let summary = EnsembleNetworkSummary::of(&figures(&sampler)).unwrap();
        serde_json::to_string(&summary).unwrap()
    };
    let alone = with_threads(1, written);
    for threads in [2, 3, 8] {
        assert_eq!(with_threads(threads, written), alone, "{threads} threads");
    }
}

#[test]
fn ac_014_network_999_alone_is_the_one_in_the_set() {
    let (owed, lent) = thirty_banks();
    let sampler = sampler(&owed, &lent, sparse(0.1, 1_000)).unwrap();
    let set = all_bits(&sampler);
    assert_eq!(set[999], bits(&sampler.network(999).unwrap()));
}

#[test]
fn ac_014_a_larger_set_only_adds() {
    let (owed, lent) = thirty_banks();
    let set = |size: usize| all_bits(&sampler(&owed, &lent, sparse(0.1, size)).unwrap());
    assert!(set(1_000)[..100] == set(100));
}

#[test]
fn ac_015_neighbouring_seeds_share_no_network() {
    let (owed, lent) = thirty_banks();
    let set = |seed: u64| {
        let settings = NetworkSettings {
            seed,
            ..sparse(0.1, 500)
        };
        all_bits(&sampler(&owed, &lent, settings).unwrap())
    };
    let networks: HashSet<Vec<u64>> = set(42).into_iter().chain(set(43)).collect();
    assert_eq!(networks.len(), 1_000);
}

#[test]
fn ac_017_failures_come_in_order_with_their_reason() {
    let (owed, lent) = thirty_banks();
    // Enough steps for some networks and not for others.
    let settings = NetworkSettings {
        max_iterations: 5,
        ..sparse(0.05, 200)
    };
    let sampler = sampler(&owed, &lent, settings).unwrap();
    let run = || sampler.run(|replica, network| (replica, network.report.iterations));
    let first = with_threads(1, run);
    let failed = first.iter().filter(|result| result.is_err()).count();
    assert!((20..=180).contains(&failed), "{failed} of 200");
    for (replica, result) in first.iter().enumerate() {
        match result {
            Ok((number, steps)) => assert!(*number == replica && *steps <= 5),
            Err(error) => {
                assert_eq!(error.replica, replica);
                assert_eq!(error.source, sampler.network(replica).unwrap_err());
                assert!(matches!(
                    &error.source,
                    ReconstructionError::NotConverged { .. }
                ));
                assert!(error
                    .to_string()
                    .starts_with(&format!("network {replica}: ")));
            }
        }
    }
    for _ in 0..20 {
        assert_eq!(with_threads(8, run), first);
    }
}

// ---- US4: what the networks look like

fn assert_band(values: &[f64], expected: [f64; 3]) {
    let band = Band::of(values).unwrap();
    for (value, expected) in [band.p02_5, band.median, band.p97_5].iter().zip(expected) {
        assert!((value - expected).abs() <= 1e-12, "{values:?}: {band:?}");
    }
}

#[test]
fn ac_019_the_band_is_the_one_of_numpy() {
    // numpy.percentile(values, [2.5, 50, 97.5])
    assert_band(&[1.0, 2.0, 3.0, 4.0], [1.075, 2.5, 3.925]);
    assert_band(&[0.1, 0.4, 0.2, 0.9, 0.7], [0.11, 0.4, 0.88]);
    assert_band(&[5.0], [5.0, 5.0, 5.0]);
}

#[test]
fn ac_019_there_is_no_band_without_values_or_with_one_that_is_not_a_number() {
    for values in [vec![], vec![1.0, f64::NAN], vec![f64::INFINITY]] {
        assert_eq!(Band::of(&values), None, "{values:?}");
    }
}

fn figures(sampler: &NetworkSampler) -> Vec<Result<NetworkFigures, ReplicaError>> {
    sampler.run(|_, network| NetworkFigures::of(network))
}

#[test]
fn ac_018_the_names_are_those_of_the_contract() {
    const EXAMPLE: &str = include_str!("fixtures/ensemble-contagion-summary.example.json");
    let example: Value = serde_json::from_str(EXAMPLE).unwrap();
    // The example is the three-bank chain, 1,000 times at 4 %.
    let chain = sampler(&[20.0, 15.0, 0.0], &[0.0, 20.0, 15.0], sparse(0.04, 1_000)).unwrap();
    let summary = EnsembleNetworkSummary::of(&figures(&chain)).unwrap();
    let summary = serde_json::to_value(summary).unwrap();
    assert_eq!(summary["replicas"], example["replicas"]);
    assert_eq!(summary["network"], example["network"]);
    let mut convergence = example["convergence"].clone();
    // It belongs to the channels of plan 003.
    assert!(convergence
        .as_object_mut()
        .unwrap()
        .remove("max_residual")
        .is_some());
    let names =
        |block: &Value| -> Vec<String> { block.as_object().unwrap().keys().cloned().collect() };
    assert_eq!(names(&summary["convergence"]), names(&convergence));
    assert_eq!(summary.as_object().unwrap().len(), 3);
}

#[test]
fn ac_018_a_failed_network_is_counted_and_leaves_the_bands() {
    let (owed, lent) = thirty_banks();
    let settings = NetworkSettings {
        max_iterations: 5,
        ..sparse(0.05, 200)
    };
    let results = figures(&sampler(&owed, &lent, settings).unwrap());
    let summary = EnsembleNetworkSummary::of(&results).unwrap();
    let completed: Vec<&NetworkFigures> = results.iter().flatten().collect();
    assert_eq!(summary.replicas.requested, 200);
    assert_eq!(summary.replicas.completed, completed.len());
    assert_eq!(summary.replicas.failed, 200 - completed.len());
    assert_eq!(
        summary.convergence.unconverged_replicas,
        summary.replicas.failed
    );

    let list = |value: fn(&NetworkFigures) -> f64| -> Vec<f64> {
        completed.iter().map(|network| value(network)).collect()
    };
    let largest = |values: Vec<f64>| values.into_iter().fold(0.0, f64::max);
    let reciprocity = list(|network| network.shape.reciprocity);
    assert!(reciprocity.iter().any(|share| *share > 0.0));
    assert_eq!(Some(summary.network.reciprocity), Band::of(&reciprocity));
    let own = largest(list(|network| network.report.max_error_vs_own_margin));
    assert_eq!(summary.convergence.max_error_vs_own_margin, own);
    let rows = largest(list(|network| network.report.max_row_error));
    let columns = largest(list(|network| network.report.max_column_error));
    assert_eq!(summary.convergence.max_error_vs_total, rows.max(columns));
    assert_eq!(summary.network.active_institutions, 30);
    assert_eq!(summary.network.replicas_at_minimum_density, 0);
}

#[test]
fn ac_018_the_values_that_no_draw_changes_and_the_band_of_the_density() {
    let (mut owed, lent) = thirty_banks();
    owed[0] = 1e-13 * owed.iter().sum::<f64>();
    // At the minimum, each network has its own number of links.
    let results = figures(&sampler(&owed, &lent, sparse(0.0, 200)).unwrap());
    let summary = EnsembleNetworkSummary::of(&results).unwrap();
    let densities: Vec<f64> = results.iter().flatten().map(|n| n.shape.density).collect();
    let band = Band::of(&densities).unwrap();
    assert!(band.p02_5 < band.p97_5, "{band:?}");
    assert_eq!(summary.network.density, band);
    assert_eq!(summary.network.replicas_at_minimum_density, 200);
    assert_eq!(summary.convergence.institutions_below_floor, 1);
    let (borrowed, given): (f64, f64) = (owed.iter().sum(), lent.iter().sum());
    let gap = summary.network.interbank_gap_ratio.unwrap();
    assert!((gap - (given - borrowed) / borrowed).abs() < 1e-12, "{gap}");
}

#[test]
fn ec_001_without_a_market_the_gap_of_the_summary_is_null() {
    let empty = sampler(&[0.0; 3], &[0.0; 3], sparse(0.04, 2)).unwrap();
    let summary = EnsembleNetworkSummary::of(&figures(&empty)).unwrap();
    let summary = serde_json::to_value(summary).unwrap();
    assert_eq!(summary["network"]["interbank_gap_ratio"], Value::Null);
}

#[test]
fn ac_018_another_error_is_a_failure_and_not_a_lack_of_convergence() {
    let chain = sampler(&[20.0, 15.0, 0.0], &[0.0, 20.0, 15.0], sparse(0.04, 1)).unwrap();
    let mut results = figures(&chain);
    results.push(Err(ReplicaError {
        replica: 1,
        source: ReconstructionError::InvalidSettings { setting: "replica" },
    }));
    let summary = EnsembleNetworkSummary::of(&results).unwrap();
    assert_eq!(summary.replicas.failed, 1);
    assert_eq!(summary.convergence.unconverged_replicas, 0);
}

#[test]
fn ec_007_a_set_without_networks_has_no_summary() {
    let (owed, lent) = thirty_banks();
    let settings = NetworkSettings {
        max_iterations: 1,
        ..sparse(0.05, 5)
    };
    let results = figures(&sampler(&owed, &lent, settings).unwrap());
    let error = EnsembleNetworkSummary::of(&results).unwrap_err();
    assert!(error.to_string().contains("network 0: "), "{error}");
    let first = results.into_iter().next().unwrap().unwrap_err();
    assert_eq!(error, SummaryError::NoNetwork { first });
    assert_eq!(EnsembleNetworkSummary::of(&[]), Err(SummaryError::Empty));
}

// ---- SC-002: 10,000 random markets for each property

mod properties {
    use proptest::prelude::*;

    use super::common::{as_f64, config, totals, uneven_totals, Totals};
    use super::*;

    fn draw(
        totals: &Totals,
        unit: f64,
        target_density: f64,
        replica: usize,
    ) -> Result<ReconstructedNetwork, ReconstructionError> {
        let settings = sparse(target_density, replica + 1);
        let (owed, lent) = (as_f64(&totals.0, unit), as_f64(&totals.1, unit));
        sampler(&owed, &lent, settings)?.network(replica)
    }

    proptest! {
        #![proptest_config(config("tests/ensemble.proptest-regressions"))]

        #[test]
        fn sc_002_totals_with_a_solution_always_give_a_network(
            totals in totals(30), density in 0.0..=1.0, replica in 0..1_000_usize,
        ) {
            match draw(&totals, 1.0, density, replica) {
                Ok(network) => {
                    assert_meets(&network, &as_f64(&totals.0, 1.0), &as_f64(&totals.1, 1.0));
                    let shape = &network.shape;
                    let banks = shape.active_institutions as f64;
                    let target = (density * banks * (banks - 1.0)).round() as usize;
                    // Without room for the target there are fewer, and with a larger minimum it says so.
                    prop_assert_eq!(shape.at_minimum_density, shape.links > target);
                }
                Err(error) => {
                    let is_infeasible = matches!(error, ReconstructionError::Infeasible { .. });
                    prop_assert!(is_infeasible, "{error}");
                }
            }
        }

        #[test]
        fn sc_002_banks_of_very_different_sizes_always_give_a_network(
            totals in uneven_totals(12), density in 0.0..=1.0, replica in 0..1_000_usize,
        ) {
            let (owed, lent) = (as_f64(&totals.0, 1.0), as_f64(&totals.1, 1.0));
            match draw(&totals, 1.0, density, replica) {
                Ok(network) => {
                    assert_meets(&network, &owed, &lent);
                    prop_assert!(network.report.iterations < 100, "{}", network.report.iterations);
                }
                Err(error) => {
                    let is_infeasible = matches!(error, ReconstructionError::Infeasible { .. });
                    prop_assert!(is_infeasible, "{error}");
                }
            }
        }

        #[test]
        fn sc_002_infeasible_in_the_same_cases_as_the_dense_network(totals in prop_oneof![totals(30), uneven_totals(12)]) {
            let settings = sparse(0.04, 1);
            let (owed, lent) = (as_f64(&totals.0, 1.0), as_f64(&totals.1, 1.0));
            let margins = Margins::new(owed.clone(), lent.clone()).unwrap();
            // One round is enough to know whether there is a network.
            let dense = match reconstruct_dense(&margins, TOLERANCE, 1).err() {
                Some(ReconstructionError::NotConverged { .. }) => None,
                other => other,
            };
            prop_assert_eq!(sampler(&owed, &lent, settings).err(), dense);
        }

        #[test]
        fn sc_002_the_unit_of_the_amounts_does_not_matter(
            totals in totals(30), density in 0.0..=1.0, replica in 0..1_000_usize,
        ) {
            // 1,024 is a power of two, so nothing is rounded and both runs have to match exactly.
            let (network, scaled) = (draw(&totals, 1.0, density, replica), draw(&totals, 1_024.0, density, replica));
            match (network, scaled) {
                (Ok(network), Ok(scaled)) => {
                    let expected: Vec<f64> = network.liabilities.iter().map(|amount| amount * 1_024.0).collect();
                    prop_assert_eq!(scaled.liabilities, expected);
                    prop_assert_eq!(scaled.shape, network.shape);
                }
                (Err(error), Err(scaled)) => {
                    prop_assert_eq!(std::mem::discriminant(&error), std::mem::discriminant(&scaled));
                }
                (one, other) => prop_assert!(false, "{one:?} against {other:?}"),
            }
        }
    }
}
