//! The hand-solved cases of the logbook, `knowledge/Contagion/casos-a-mano.md`, on the network that each one gives.
//!
//! Every expected value is the fraction of that document.

use crate::clearing::{Books, Limits};
use crate::contracts::{InstitutionBalance, InstitutionMarginSnapshot};
use crate::ensemble::NetworkMethod;
use crate::reconstruct::{Margins, Problem, ReconstructedNetwork};
use crate::spec::LiabilitiesRank::{self, PariPassu, Senior};
use crate::spec::{
    DepositCurrency, LossSize, PriceImpact, ReserveRelease, Shock, StressSpec, Target,
};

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

// ---- The cases of liquidity: D, and G to K

const SNAPSHOT: &str = include_str!("../tests/fixtures/institution-margin-snapshot.example.json");

/// A case where banks have to pay in cash, with what each one does and what the system loses.
#[derive(Debug, Clone)]
pub(crate) struct LiquidityCase {
    pub(crate) name: &'static str,
    pub(crate) institutions: Vec<InstitutionBalance>,
    /// Debtor, creditor and amount, as in [`Case`].
    pub(crate) debts: Vec<(usize, usize, f64)>,
    pub(crate) shocks: Vec<Shock>,
    pub(crate) impact: PriceImpact,
    pub(crate) uses_puts: bool,
    /// What each bank sells, gives to the central bank and pays of the cut.
    pub(crate) sold: Vec<f64>,
    pub(crate) put: Vec<f64>,
    pub(crate) of_the_cut: Vec<f64>,
    pub(crate) fall: f64,
    pub(crate) initial_loss: f64,
    pub(crate) sales_loss: f64,
    pub(crate) sales_loss_at_book: f64,
    pub(crate) network_loss: f64,
    pub(crate) short: usize,
    pub(crate) defaults: usize,
    pub(crate) cut_unpaid: f64,
}

impl LiquidityCase {
    pub(crate) fn network(&self) -> ReconstructedNetwork {
        network(self.institutions.len(), &self.debts)
    }

    pub(crate) fn snapshot(&self) -> InstitutionMarginSnapshot {
        let mut snapshot = InstitutionMarginSnapshot::from_json(SNAPSHOT).unwrap();
        snapshot.institutions = self.institutions.clone();
        for (i, bank) in snapshot.institutions.iter_mut().enumerate() {
            bank.institution_id = i.to_string();
            let total = |of: &dyn Fn(&(usize, usize, f64)) -> bool| -> f64 {
                let debts = self.debts.iter().filter(|debt| of(debt));
                debts.map(|(.., amount)| amount).sum()
            };
            bank.interbank_liabilities_total = total(&|debt| debt.0 == i);
            bank.interbank_assets_total = total(&|debt| debt.1 == i);
            bank.equity = bank.external_assets + bank.interbank_assets_total
                - bank.external_deposits
                - bank.other_liabilities
                - bank.interbank_liabilities_total;
        }
        snapshot.validate().unwrap();
        snapshot
    }

    pub(crate) fn spec(&self) -> StressSpec {
        StressSpec {
            schema_version: "1.1".into(),
            snapshot_date: self.snapshot().period_date,
            seed: 42,
            ensemble_size: 1,
            network: NetworkMethod::Dense,
            other_liabilities_rank: PariPassu,
            shocks: self.shocks.clone(),
            price_impact: Some(self.impact),
            exercise_central_bank_puts: Some(self.uses_puts),
            tolerance: LIMITS.tolerance,
            max_iterations: LIMITS.max_iterations,
        }
    }
}

/// What a bank has, in the order of the tables: free pesos, reserves in pesos, free dollars, reserves in dollars, the central
/// bank's securities, public debt and other assets. And its deposits in pesos and in dollars.
pub(crate) fn balance(assets: [f64; 7], deposits: [f64; 2]) -> InstitutionBalance {
    let [pesos, reserves, dollars, foreign_reserves, central_bank, securities, other] = assets;
    let example = InstitutionMarginSnapshot::from_json(SNAPSHOT).unwrap();
    let liquid = pesos + reserves + dollars + foreign_reserves;
    InstitutionBalance {
        external_assets: liquid + central_bank + securities + other,
        external_deposits: deposits[0] + deposits[1],
        other_liabilities: 0.0,
        liquid_assets: liquid,
        sovereign_securities: securities,
        central_bank_securities: central_bank,
        private_credit: 0.0,
        public_sector_loans: 0.0,
        central_bank_reserves: reserves + foreign_reserves,
        foreign_currency_liquid_assets: dollars + foreign_reserves,
        foreign_currency_central_bank_reserves: foreign_reserves,
        foreign_currency_deposits: deposits[1],
        sovereign_securities_at_cost: 0.0,
        central_bank_puts: 0.0,
        ..example.institutions[0].clone()
    }
}

/// Only free pesos, public debt and other assets, and deposits in pesos.
fn simple(pesos: f64, securities: f64, other: f64, deposits: f64) -> InstitutionBalance {
    balance(
        [pesos, 0.0, 0.0, 0.0, 0.0, securities, other],
        [deposits, 0.0],
    )
}

fn withdraw(bank: usize, fraction: f64, reserve_release: ReserveRelease) -> Shock {
    Shock::DepositWithdrawal {
        target: Target::Institution(bank.to_string()),
        fraction,
        currency: DepositCurrency::All,
        reserve_release,
    }
}

fn cut(target: Target) -> Shock {
    Shock::InterbankFundingCut {
        target,
        fraction: 1.0,
    }
}

fn lose(bank: usize, amount: f64) -> Shock {
    Shock::ExternalAssetLoss {
        target: Target::Institution(bank.to_string()),
        size: LossSize::Amount(amount),
    }
}

fn quarter_haircut() -> Shock {
    Shock::SecurityHaircut {
        fraction: 0.25,
        include_public_sector_loans: false,
    }
}

/// Nothing happens in it. The impact is 1/2, as in almost every case.
pub(crate) fn quiet(name: &'static str, institutions: Vec<InstitutionBalance>) -> LiquidityCase {
    let banks = institutions.len();
    LiquidityCase {
        name,
        institutions,
        debts: vec![],
        shocks: vec![],
        impact: PriceImpact::PerFractionSold(0.5),
        uses_puts: true,
        sold: vec![0.0; banks],
        put: vec![0.0; banks],
        of_the_cut: vec![0.0; banks],
        fall: 0.0,
        initial_loss: 0.0,
        sales_loss: 0.0,
        sales_loss_at_book: 0.0,
        network_loss: 0.0,
        short: 0,
        defaults: 0,
        cut_unpaid: 0.0,
    }
}

/// One bank sells 20 of the 100 that there are, and the price falls a tenth.
fn a_fifth_sold(
    name: &'static str,
    institutions: Vec<InstitutionBalance>,
    seller: usize,
) -> LiquidityCase {
    let mut case = quiet(name, institutions);
    case.sold[seller] = 20.0;
    case.fall = 0.1;
    case
}

pub(crate) fn liquidity_cases() -> Vec<LiquidityCase> {
    use ReserveRelease::{Full, Proportional};
    let d = |first: f64| {
        vec![
            simple(first, 40.0, 60.0 - first, 80.0),
            simple(30.0, 40.0, 30.0, 80.0),
            simple(10.0, 20.0, 70.0, 90.0),
        ]
    };
    let leaves = |bank, fraction| withdraw(bank, fraction, Proportional);
    let everybody = || vec![leaves(0, 0.25), leaves(1, 0.25), leaves(2, 1.0 / 9.0)];
    let n = || simple(0.0, 60.0, 0.0, 40.0);
    let m = || balance([1.0, 30.0, 20.0, 10.0, 2.0, 40.0, 47.0], [100.0, 30.0]);
    let with_puts = |bank: InstitutionBalance, puts: f64, at_cost: f64| InstitutionBalance {
        central_bank_puts: puts,
        sovereign_securities_at_cost: at_cost,
        ..bank
    };
    let t_and_a = || vec![simple(10.0, 0.0, 30.0, 25.0), simple(0.0, 0.0, 20.0, 20.0)];
    let m_and_y = || vec![simple(0.0, 100.0, 50.0, 100.0), simple(0.0, 0.0, 50.0, 0.0)];
    vec![
        LiquidityCase {
            shocks: everybody(),
            sales_loss: 0.2,
            sales_loss_at_book: 0.2,
            ..a_fifth_sold("D1", d(2.0), 0)
        },
        LiquidityCase {
            shocks: [vec![quarter_haircut()], everybody()].concat(),
            initial_loss: 0.5,
            sales_loss: 0.15,
            sales_loss_at_book: 0.15,
            ..a_fifth_sold("D2", d(6.5), 0)
        },
        LiquidityCase {
            shocks: vec![leaves(0, 0.625)],
            sold: vec![40.0, 0.0, 0.0],
            fall: 0.2,
            sales_loss: 0.4,
            sales_loss_at_book: 0.4,
            short: 1,
            ..quiet("D3", d(2.0))
        },
        LiquidityCase {
            shocks: vec![leaves(0, 0.3)],
            sales_loss: 0.25,
            sales_loss_at_book: 0.25,
            ..a_fifth_sold("G1", vec![m(), n()], 0)
        },
        LiquidityCase {
            shocks: vec![withdraw(0, 0.3, Full)],
            ..quiet("G2", vec![m(), n()])
        },
        LiquidityCase {
            shocks: vec![leaves(0, 0.3)],
            sold: vec![40.0, 0.0],
            fall: 0.2,
            sales_loss: 0.5,
            sales_loss_at_book: 0.5,
            short: 1,
            ..quiet(
                "G3",
                vec![
                    balance([1.0, 30.0, 7.0, 10.0, 2.0, 40.0, 130.0], [100.0, 100.0]),
                    n(),
                ],
            )
        },
        LiquidityCase {
            shocks: vec![leaves(0, 0.3)],
            put: vec![10.0, 0.0],
            sales_loss: 9.0 / 40.0,
            sales_loss_at_book: 1.0 / 20.0,
            ..a_fifth_sold(
                "H1",
                vec![
                    with_puts(simple(2.0, 40.0, 78.0, 100.0), 10.0, 16.0),
                    with_puts(n(), 0.0, 60.0),
                ],
                0,
            )
        },
        LiquidityCase {
            shocks: vec![quarter_haircut(), leaves(0, 0.3)],
            put: vec![10.0, 0.0],
            initial_loss: 5.0 / 8.0,
            sales_loss: 27.0 / 160.0,
            sales_loss_at_book: 27.0 / 160.0,
            ..a_fifth_sold(
                "H2",
                vec![
                    with_puts(
                        balance([7.5, 0.0, 1.5, 0.0, 0.0, 40.0, 71.0], [50.0, 50.0]),
                        30.0,
                        0.0,
                    ),
                    n(),
                ],
                0,
            )
        },
        LiquidityCase {
            debts: vec![(0, 1, 10.0)],
            shocks: vec![
                cut(Target::Institution("0".into())),
                leaves(1, 0.2),
                leaves(2, 0.2),
            ],
            put: vec![0.0, 10.0, 0.0],
            of_the_cut: vec![10.0, 0.0, 0.0],
            sales_loss: 0.15,
            sales_loss_at_book: 0.15,
            ..a_fifth_sold(
                "H3",
                vec![
                    simple(10.0, 0.0, 20.0, 0.0),
                    with_puts(simple(0.0, 40.0, 20.0, 50.0), 10.0, 0.0),
                    simple(2.0, 60.0, 58.0, 100.0),
                ],
                2,
            )
        },
        // T, U, A and C.
        LiquidityCase {
            debts: vec![(0, 2, 10.0), (1, 2, 10.0), (2, 3, 33.0)],
            shocks: vec![cut(Target::All), lose(1, 5.0)],
            of_the_cut: vec![10.0, 5.0, 33.0, 0.0],
            initial_loss: 1.0 / 11.0,
            sales_loss: 2.0 / 11.0,
            sales_loss_at_book: 2.0 / 11.0,
            network_loss: 1.0 / 11.0,
            short: 1,
            cut_unpaid: 5.0 / 53.0,
            ..a_fifth_sold(
                "I1",
                vec![
                    simple(10.0, 0.0, 15.0, 5.0),
                    simple(5.0, 0.0, 25.0, 15.0),
                    simple(0.0, 40.0, 23.0, 30.0),
                    simple(0.0, 60.0, 7.0, 80.0),
                ],
                2,
            )
        },
        LiquidityCase {
            debts: vec![(0, 1, 10.0), (1, 2, 10.0), (2, 0, 10.0)],
            shocks: vec![cut(Target::All)],
            of_the_cut: vec![10.0; 3],
            ..quiet("I2", vec![simple(0.0, 0.0, 30.0, 20.0); 3])
        },
        LiquidityCase {
            debts: vec![(0, 1, 5.0)],
            shocks: vec![cut(Target::All), leaves(0, 0.2)],
            of_the_cut: vec![2.0, 0.0],
            short: 1,
            cut_unpaid: 0.6,
            ..quiet(
                "I3",
                vec![
                    balance([12.0, 0.0, 5.0, 0.0, 0.0, 0.0, 48.0], [50.0, 0.0]),
                    simple(0.0, 0.0, 15.0, 10.0),
                ],
            )
        },
        LiquidityCase {
            debts: vec![(0, 1, 10.0)],
            shocks: vec![lose(0, 5.0)],
            initial_loss: 1.0 / 3.0,
            network_loss: 2.0 / 3.0,
            ..quiet("I4 without the cut", t_and_a())
        },
        LiquidityCase {
            debts: vec![(0, 1, 10.0)],
            shocks: vec![lose(0, 5.0), cut(Target::All)],
            of_the_cut: vec![10.0, 0.0],
            initial_loss: 1.0 / 3.0,
            ..quiet("I4 with the cut", t_and_a())
        },
        LiquidityCase {
            shocks: vec![leaves(0, 0.21)],
            impact: PriceImpact::PerFractionSold(1.0),
            sold: vec![30.0, 0.0],
            fall: 0.3,
            sales_loss: 0.3,
            sales_loss_at_book: 0.3,
            ..quiet("J1", m_and_y())
        },
        LiquidityCase {
            shocks: vec![leaves(0, 0.26)],
            impact: PriceImpact::PerFractionSold(1.0),
            sold: vec![100.0, 0.0],
            fall: 1.0,
            sales_loss: 0.5,
            sales_loss_at_book: 0.5,
            short: 1,
            defaults: 1,
            ..quiet("J2", m_and_y())
        },
        // M, T and N. T owes to M and nothing happens to it.
        LiquidityCase {
            debts: vec![(1, 0, 56.0)],
            shocks: vec![lose(0, 55.0), leaves(0, 0.3)],
            sold: vec![10.0, 0.0, 0.0],
            fall: 0.1,
            initial_loss: 11.0 / 24.0,
            sales_loss: 17.0 / 480.0,
            sales_loss_at_book: 67.0 / 2400.0,
            ..quiet(
                "K1",
                vec![
                    with_puts(
                        balance([8.0, 8.0, 2.0, 2.0, 10.0, 30.0, 40.0], [81.0, 0.0]),
                        0.0,
                        12.0,
                    ),
                    simple(0.0, 0.0, 96.0, 0.0),
                    simple(0.0, 20.0, 5.0, 20.0),
                ],
            )
        },
    ]
}

pub(crate) fn liquidity_case(name: &str) -> LiquidityCase {
    let mut cases = liquidity_cases().into_iter();
    cases.find(|case| case.name == name).unwrap()
}
