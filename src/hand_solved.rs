//! The hand-solved cases of the logbook, `knowledge/Contagion/casos-a-mano.md`, on the network that each one gives.
//!
//! Every expected value is the fraction of that document.

use crate::clearing::{Books, Limits};
use crate::reconstruct::{Margins, Problem, ReconstructedNetwork};
use crate::spec::LiabilitiesRank::{self, PariPassu, Senior};

/// Far below what the results are compared with.
pub(crate) const LIMITS: Limits = Limits {
    tolerance: 1e-12,
    max_iterations: 10_000,
};

#[derive(Debug, Clone)]
pub(crate) struct Case {
    pub(crate) name: &'static str,
    pub(crate) assets: Vec<f64>,
    pub(crate) deposits: Vec<f64>,
    pub(crate) other_liabilities: Vec<f64>,
    /// Debtor, creditor and amount. The number after the last bank is the external node.
    pub(crate) debts: Vec<(usize, usize, f64)>,
    pub(crate) losses: Vec<f64>,
    pub(crate) rank: LiabilitiesRank,
    /// What each bank pays to the others.
    pub(crate) paid: Vec<f64>,
    pub(crate) defaults: usize,
    pub(crate) unpaid: f64,
    pub(crate) damage: Vec<f64>,
    pub(crate) initial_loss: f64,
    pub(crate) network_loss: f64,
}

impl Case {
    pub(crate) fn network(&self) -> ReconstructedNetwork {
        network(self.assets.len(), &self.debts)
    }

    pub(crate) fn equity(&self) -> Vec<f64> {
        let banks = 0..self.assets.len();
        let total = |of: &dyn Fn(&(usize, usize, f64)) -> bool| -> f64 {
            let debts = self.debts.iter().filter(|debt| of(debt));
            debts.map(|(.., amount)| amount).sum()
        };
        let equity = |i: usize| {
            let (owed, lent) = (total(&|debt| debt.0 == i), total(&|debt| debt.1 == i));
            self.assets[i] + lent - self.deposits[i] - self.other_liabilities[i] - owed
        };
        banks.map(equity).collect()
    }

    pub(crate) fn initial_damage(&self) -> Vec<f64> {
        let banks = self.losses.iter().zip(self.equity());
        banks
            .map(|(loss, equity)| {
                if equity > 0.0 {
                    (loss / equity).min(1.0)
                } else {
                    0.0
                }
            })
            .collect()
    }

    pub(crate) fn assets_left(&self) -> Vec<f64> {
        let banks = self.assets.iter().zip(&self.losses);
        banks.map(|(assets, loss)| assets - loss).collect()
    }

    pub(crate) fn books<'a>(&'a self, assets: &'a [f64]) -> Books<'a> {
        Books {
            assets,
            deposits: &self.deposits,
            other_liabilities: &self.other_liabilities,
            rank: self.rank,
        }
    }
}

/// The network of these debts, if they add up.
pub(crate) fn network(banks: usize, debts: &[(usize, usize, f64)]) -> ReconstructedNetwork {
    let size = banks + 1;
    let mut liabilities = vec![0.0; size * size];
    let (mut owed, mut lent) = (vec![0.0; banks], vec![0.0; banks]);
    for (debtor, creditor, amount) in debts {
        liabilities[debtor * size + creditor] += amount;
        for (total, node) in [(&mut owed, debtor), (&mut lent, creditor)] {
            if let Some(total) = total.get_mut(*node) {
                *total += amount;
            }
        }
    }
    let margins = Margins::new(owed, lent).unwrap();
    let problem = Problem::with_external_node(&margins);
    problem.prove(liabilities, 0, 1e-9).unwrap()
}

pub(crate) fn assert_close(name: &str, values: &[f64], expected: &[f64]) {
    assert_eq!(values.len(), expected.len(), "{name}");
    for (value, expected) in values.iter().zip(expected) {
        assert!((value - expected).abs() <= 1e-9, "{name}: {values:?}");
    }
}

/// B1 owes 20 to B2, and B2 owes 15 to B3.
fn chain(name: &'static str, loss: f64) -> Case {
    Case {
        name,
        assets: vec![100.0; 3],
        deposits: vec![75.0, 98.0, 105.0],
        other_liabilities: vec![0.0; 3],
        debts: vec![(0, 1, 20.0), (1, 2, 15.0)],
        losses: vec![loss, 0.0, 0.0],
        rank: PariPassu,
        paid: vec![20.0, 15.0, 0.0],
        defaults: 0,
        unpaid: 0.0,
        damage: vec![1.0; 3],
        initial_loss: 5.0 / 22.0,
        network_loss: 17.0 / 22.0,
    }
}

/// Each of the four owes 10 to the next one.
fn ring(name: &'static str, assets: f64, loss: f64) -> Case {
    Case {
        name,
        assets: vec![assets; 4],
        deposits: vec![30.0; 4],
        other_liabilities: vec![0.0; 4],
        debts: (0..4).map(|i| (i, (i + 1) % 4, 10.0)).collect(),
        losses: vec![loss, 0.0, 0.0, 0.0],
        rank: PariPassu,
        paid: vec![10.0; 4],
        defaults: 0,
        unpaid: 0.0,
        damage: vec![0.0; 4],
        initial_loss: 0.0,
        network_loss: 0.0,
    }
}

/// The core owes 10 to P1 and 10 to P2. P3 and P4 owe it 10 each.
fn star(name: &'static str, losses: [f64; 5]) -> Case {
    Case {
        name,
        assets: vec![100.0, 40.0, 40.0, 50.0, 50.0],
        deposits: vec![80.0, 40.0, 40.0, 30.0, 30.0],
        other_liabilities: vec![0.0; 5],
        debts: vec![(0, 1, 10.0), (0, 2, 10.0), (3, 0, 10.0), (4, 0, 10.0)],
        losses: losses.to_vec(),
        rank: PariPassu,
        paid: vec![],
        defaults: 1,
        unpaid: 0.0,
        damage: vec![],
        initial_loss: 1.0 / 3.0,
        network_loss: 1.0 / 3.0,
    }
}

/// U owes 10 to V.
fn pair(name: &'static str, losses: [f64; 2]) -> Case {
    Case {
        name,
        assets: vec![100.0, 50.0],
        deposits: vec![70.0, 40.0],
        other_liabilities: vec![0.0; 2],
        debts: vec![(0, 1, 10.0)],
        losses: losses.to_vec(),
        rank: PariPassu,
        paid: vec![10.0, 0.0],
        defaults: 0,
        unpaid: 0.0,
        damage: vec![],
        initial_loss: 0.0,
        network_loss: 0.0,
    }
}

pub(crate) fn cases() -> Vec<Case> {
    let third_kind = |name: &'static str, rank: LiabilitiesRank| Case {
        deposits: vec![65.0, 98.0, 105.0],
        other_liabilities: vec![10.0, 0.0, 0.0],
        rank,
        ..chain(name, 15.0)
    };
    vec![
        Case {
            damage: vec![0.8, 1.0, 1.0],
            initial_loss: 2.0 / 11.0,
            ..chain("A1", 4.0)
        },
        Case {
            paid: vec![10.0, 12.0, 0.0],
            defaults: 2,
            unpaid: 13.0 / 35.0,
            ..chain("A2", 15.0)
        },
        Case {
            paid: vec![40.0 / 3.0, 15.0, 0.0],
            defaults: 1,
            unpaid: 4.0 / 21.0,
            ..third_kind("A3 with the call", PariPassu)
        },
        Case {
            paid: vec![10.0, 12.0, 0.0],
            defaults: 2,
            unpaid: 13.0 / 35.0,
            ..third_kind("A3 before the call", Senior)
        },
        // It already paid nothing, so nothing of it is the shock's doing.
        Case {
            assets: vec![70.0, 100.0, 100.0],
            paid: vec![0.0, 2.0, 0.0],
            damage: vec![0.0; 3],
            initial_loss: 0.0,
            network_loss: 0.0,
            ..chain("A4", 0.0)
        },
        Case {
            damage: [32.0, 16.0, 8.0, 4.0].map(|part| part / 75.0).to_vec(),
            initial_loss: 0.1,
            network_loss: 0.1,
            ..ring("B1", 50.0, 8.0)
        },
        Case {
            paid: vec![5.0, 10.0, 10.0, 10.0],
            defaults: 1,
            unpaid: 0.125,
            damage: vec![1.0, 0.5, 0.25, 0.125],
            initial_loss: 0.25,
            network_loss: 7.0 / 32.0,
            ..ring("B2", 50.0, 25.0)
        },
        ring("B3", 30.0, 0.0),
        Case {
            paid: vec![8.0, 0.0, 0.0, 10.0, 10.0],
            unpaid: 0.3,
            damage: vec![1.0, 1.0, 1.0, 0.0, 0.0],
            ..star("C1", [32.0, 0.0, 0.0, 0.0, 0.0])
        },
        Case {
            paid: vec![20.0, 0.0, 0.0, 5.0, 10.0],
            unpaid: 0.125,
            damage: vec![0.5, 0.5, 0.5, 1.0, 0.0],
            initial_loss: 1.0 / 6.0,
            ..star("C2", [0.0, 0.0, 0.0, 15.0, 0.0])
        },
        Case {
            damage: vec![0.5, 7.0 / 12.0],
            initial_loss: 5.0 / 12.0,
            network_loss: 0.125,
            ..pair("E1", [10.0, 20.0 / 3.0])
        },
        Case {
            damage: vec![0.875, 11.0 / 16.0],
            initial_loss: 9.0 / 16.0,
            network_loss: 7.0 / 32.0,
            ..pair("E2", [17.5, 5.0])
        },
        Case {
            damage: vec![0.75, 0.625],
            initial_loss: 0.5,
            network_loss: 3.0 / 16.0,
            ..pair("E2 without the loans", [15.0, 5.0])
        },
        // W is left without assets, and pays with what X owes it.
        Case {
            assets: vec![50.0, 10.0, 10.0],
            deposits: vec![20.0, 5.0, 10.0],
            debts: vec![(0, 1, 20.0), (1, 2, 15.0)],
            losses: vec![0.0, 10.0, 0.0],
            damage: vec![0.0, 1.0, 1.0],
            initial_loss: 2.0 / 7.0,
            network_loss: 3.0 / 7.0,
            ..chain("E3", 0.0)
        },
        // G lent 10. H took 4 of them and the external node the other 6.
        Case {
            assets: vec![20.0, 10.0],
            deposits: vec![10.0, 15.0],
            debts: vec![(0, 1, 4.0), (2, 1, 6.0)],
            paid: vec![2.0, 0.0],
            defaults: 1,
            unpaid: 0.5,
            damage: vec![1.0, 0.8],
            initial_loss: 6.0 / 11.0,
            network_loss: 4.0 / 11.0,
            ..pair("F1", [8.0, 0.0])
        },
    ]
}

pub(crate) fn case(name: &str) -> Case {
    let mut cases = cases().into_iter();
    cases.find(|case| case.name == name).unwrap()
}
