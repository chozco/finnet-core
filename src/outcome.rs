//! What happens on one network: both channels, without what was already broken before the shock.

use crate::clearing::{clear, owed_to_others, Books, Clearing, Limits};
use crate::contracts::InstitutionMarginSnapshot;
use crate::debtrank::debtrank;
use crate::reconstruct::{ReconstructedNetwork, MARGIN_FLOOR};
use crate::spec::LiabilitiesRank;
use crate::stress::ChannelError;

/// The banks before and after their losses. It is the same for every network.
#[derive(Debug)]
pub(crate) struct Banks {
    assets: Vec<f64>,
    assets_left: Vec<f64>,
    deposits: Vec<f64>,
    other_liabilities: Vec<f64>,
    rank: LiabilitiesRank,
    pub(crate) equity: Vec<f64>,
    /// The share of its equity that each bank loses by itself, from 0 to 1. It is 0 if it had none.
    pub(crate) initial_damage: Vec<f64>,
}

/// What the shock causes on one network. The amounts of each bank are for adding them up, never for publishing them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NetworkOutcome {
    /// Banks with equity that cannot pay everything they owe, and could without the shock.
    pub(crate) defaults: Vec<bool>,
    /// What the banks stop paying to others because of the shock, over everything that they owe to others. It counts the
    /// ones without equity too: they are no default, but whoever lent to them still collects less.
    pub(crate) unpaid_interbank_ratio: f64,
    /// The equity that each bank loses because of the others.
    pub(crate) network_loss: Vec<f64>,
    /// The largest error of the three calculations.
    pub(crate) max_residual: f64,
}

impl Banks {
    pub(crate) fn new(
        snapshot: &InstitutionMarginSnapshot,
        losses: &[f64],
        rank: LiabilitiesRank,
    ) -> Self {
        let institutions = &snapshot.institutions;
        let with_loss = || institutions.iter().zip(losses);
        Self {
            assets: institutions.iter().map(|i| i.external_assets).collect(),
            assets_left: with_loss()
                .map(|(i, loss)| i.external_assets - loss)
                .collect(),
            deposits: institutions.iter().map(|i| i.external_deposits).collect(),
            other_liabilities: institutions.iter().map(|i| i.other_liabilities).collect(),
            rank,
            equity: institutions.iter().map(|i| i.equity).collect(),
            initial_damage: with_loss()
                .map(|(i, loss)| {
                    if i.equity > 0.0 {
                        (loss / i.equity).min(1.0)
                    } else {
                        0.0
                    }
                })
                .collect(),
        }
    }

    pub(crate) fn outcome(
        &self,
        network: &ReconstructedNetwork,
        limits: Limits,
    ) -> Result<NetworkOutcome, ChannelError> {
        let owed = owed_to_others(network);
        let clear = |assets: &[f64]| -> Result<(Clearing, Vec<bool>), ChannelError> {
            let books = Books {
                assets,
                deposits: &self.deposits,
                other_liabilities: &self.other_liabilities,
                rank: self.rank,
            };
            let clearing = clear(network, &books, limits)?;
            let floor = MARGIN_FLOOR * network.report.total;
            let falls_short = |i: usize| {
                let due = self.deposits[i] + self.other_liabilities[i] + owed[i];
                due - assets[i] - clearing.collected[i] > limits.tolerance * due + floor
            };
            let defaults = (0..owed.len()).map(falls_short).collect();
            Ok((clearing, defaults))
        };
        let (before, broken) = clear(&self.assets)?;
        let (after, defaults) = clear(&self.assets_left)?;
        let rank = debtrank(
            network,
            &self.equity,
            &self.initial_damage,
            limits.max_iterations,
        )?;

        let shares = before.paid_share.iter().zip(&after.paid_share);
        let unpaid = owed.iter().zip(shares);
        // Both stop within the tolerance, so a difference below zero is only that.
        let unpaid: f64 = unpaid
            .map(|(owed, (before, after))| owed * (before - after).max(0.0))
            .sum();
        let total: f64 = owed.iter().sum();
        let damages = self
            .initial_damage
            .iter()
            .zip(&rank.damage)
            .zip(&self.equity);
        Ok(NetworkOutcome {
            defaults: defaults
                .iter()
                .zip(&broken)
                .zip(&self.equity)
                .map(|((defaults, was_broken), equity)| *defaults && !was_broken && *equity > 0.0)
                .collect(),
            unpaid_interbank_ratio: if total > 0.0 { unpaid / total } else { 0.0 },
            network_loss: damages
                .map(|((initial, damage), equity)| (damage - initial) * equity.max(0.0))
                .collect(),
            max_residual: before
                .max_residual
                .max(after.max_residual)
                .max(rank.max_residual),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand_solved::{assert_close, case, cases, network, Case, LIMITS};

    fn banks(case: &Case) -> Banks {
        Banks {
            assets: case.assets.clone(),
            assets_left: case.assets_left(),
            deposits: case.deposits.clone(),
            other_liabilities: case.other_liabilities.clone(),
            rank: case.rank,
            equity: case.equity(),
            initial_damage: case.initial_damage(),
        }
    }

    fn outcome(case: &Case) -> NetworkOutcome {
        banks(case).outcome(&case.network(), LIMITS).unwrap()
    }

    fn count(outcome: &NetworkOutcome) -> usize {
        outcome
            .defaults
            .iter()
            .filter(|defaults| **defaults)
            .count()
    }

    #[test]
    fn ac_009_ac_015_both_channels_of_each_case() {
        for case in cases() {
            let outcome = outcome(&case);
            assert_eq!(count(&outcome), case.defaults, "{}", case.name);
            assert_close(case.name, &[outcome.unpaid_interbank_ratio], &[case.unpaid]);
            let equity: f64 = case.equity().iter().map(|equity| equity.max(0.0)).sum();
            // In B3 nobody has equity, and nothing is lost.
            let equity = if equity > 0.0 { equity } else { 1.0 };
            let network: f64 = outcome.network_loss.iter().sum();
            assert_close(case.name, &[network / equity], &[case.network_loss]);
            let initial = case.initial_damage().into_iter().zip(case.equity());
            let initial: f64 = initial.map(|(damage, equity)| damage * equity).sum();
            assert_close(case.name, &[initial / equity], &[case.initial_loss]);
        }
    }

    #[test]
    fn ac_013_what_was_broken_is_not_the_shocks_doing() {
        let broken = case("A4");
        assert_eq!(broken.equity(), [-25.0, 7.0, 10.0]);
        let without = outcome(&broken);
        assert_eq!(without.defaults, [false; 3]);
        assert_eq!(without.unpaid_interbank_ratio, 0.0);
        assert_eq!(without.network_loss, [0.0; 3]);
        // B2 pays only 2 of its 15. Losing 1 more, it pays 1: that is all that the shock changes.
        let hit = Case {
            losses: vec![0.0, 1.0, 0.0],
            ..broken
        };
        let hit = outcome(&hit);
        assert_eq!(hit.defaults, [false; 3]);
        assert_close("unpaid", &[hit.unpaid_interbank_ratio], &[1.0 / 35.0]);
        assert_close("losses", &hit.network_loss, &[0.0, 0.0, 15.0 / 7.0]);
    }

    /// A bank that owes 4 to another one and 12 to its depositors, and has 17.
    fn just_enough(loss: f64) -> Case {
        Case {
            assets: vec![17.0, 100.0],
            deposits: vec![12.0, 0.0],
            debts: vec![(0, 1, 4.0)],
            losses: vec![loss, 0.0],
            ..case("E1")
        }
    }

    #[test]
    fn ac_014_short_by_the_allowance_is_not_a_default_and_by_more_it_is() {
        // 2^-20 of the 16 that it owes is 2^-16. The network's total is 4, and its floor, 4e-12.
        let limits = Limits {
            tolerance: 2.0_f64.powi(-20),
            ..LIMITS
        };
        let allowance = 2.0_f64.powi(-16);
        for (short, defaults) in [(allowance, 0), (allowance * (1.0 + 1e-6), 1)] {
            let case = just_enough(1.0 + short);
            let outcome = banks(&case).outcome(&case.network(), limits).unwrap();
            assert_eq!(count(&outcome), defaults, "{short}");
        }
        assert_eq!(count(&outcome(&just_enough(1.0))), 0);
    }

    #[test]
    fn ac_014_the_floor_of_the_network_is_part_of_the_allowance() {
        // Two more banks owe each other so much that the floor is a little over 1.
        let large = 2.0_f64.powi(40);
        for (short, defaults) in [(1.0, 0), (1.2, 1)] {
            let few = just_enough(1.0 + short);
            let case = Case {
                assets: vec![17.0, 100.0, 1.0, 1.0],
                deposits: vec![12.0, 0.0, 0.0, 0.0],
                other_liabilities: vec![0.0; 4],
                debts: vec![(0, 1, 4.0), (2, 3, large / 2.0), (3, 2, large / 2.0)],
                losses: vec![1.0 + short, 0.0, 0.0, 0.0],
                ..few
            };
            let limits = Limits {
                tolerance: 1e-15,
                ..LIMITS
            };
            let outcome = banks(&case).outcome(&case.network(), limits).unwrap();
            assert_eq!(count(&outcome), defaults, "{short}");
        }
    }

    #[test]
    fn a_bank_without_equity_is_never_a_default_of_the_shock() {
        // With an equity of 0 it still pays, and losing 1 it no longer does.
        for (assets, defaults) in [(95.0, 0), (95.5, 1)] {
            let case = Case {
                assets: vec![assets, 100.0, 100.0],
                losses: vec![1.0, 0.0, 0.0],
                ..case("A1")
            };
            assert_eq!(case.equity()[0], assets - 95.0);
            let outcome = outcome(&case);
            assert_eq!(count(&outcome), defaults, "{assets}");
            assert!(outcome.unpaid_interbank_ratio > 0.0);
        }
    }

    #[test]
    fn a_shock_does_not_reach_who_has_nothing_to_do_with_it() {
        // Two pairs that owe each other 1,000. The first is short by less than the tolerance, and would take millions of rounds
        // to stop paying. The second one is hit, and takes thousands.
        let pairs = Case {
            assets: vec![9.9995, 10.0001, 11.0, 10.01],
            deposits: vec![10.0; 4],
            other_liabilities: vec![0.0; 4],
            debts: vec![(0, 1, 1e3), (1, 0, 1e3), (2, 3, 1e3), (3, 2, 1e3)],
            losses: vec![0.0, 0.0, 2.0, 0.0],
            ..case("E1")
        };
        let limits = Limits {
            tolerance: 1e-6,
            ..LIMITS
        };
        let outcome = banks(&pairs).outcome(&pairs.network(), limits).unwrap();
        assert_eq!(outcome.defaults, [false, false, true, true]);
        assert!((outcome.unpaid_interbank_ratio - 0.5).abs() < 1e-3);
    }

    #[test]
    fn ec_002_nobody_has_equity() {
        let case = Case {
            assets: vec![70.0, 50.0, 60.0],
            losses: vec![7.0, 5.0, 6.0],
            ..case("A4")
        };
        assert!(case.equity().iter().all(|equity| *equity <= 0.0));
        let outcome = outcome(&case);
        assert_eq!(outcome.network_loss, [0.0; 3]);
        assert!(outcome
            .network_loss
            .iter()
            .all(|loss| loss.is_sign_positive()));
        assert_eq!(count(&outcome), 0);
    }

    #[test]
    fn ec_003_ec_005_a_bank_that_only_owes_deposits_can_default() {
        // Nobody borrowed, and the first bank loses more than its equity of 5.
        let mut case = Case {
            debts: vec![],
            ..just_enough(6.0)
        };
        assert_eq!(network(2, &[]).liabilities, [0.0; 9]);
        let result = outcome(&case);
        assert_eq!(result.defaults, [true, false]);
        assert_eq!(result.unpaid_interbank_ratio, 0.0);
        assert_eq!(result.network_loss, [0.0; 2]);
        case.losses[0] = 3.0;
        assert_eq!(count(&outcome(&case)), 0);
    }

    #[test]
    fn a_calculation_that_does_not_end_gives_no_outcome() {
        let case = case("B1");
        let limits = Limits {
            max_iterations: 3,
            ..LIMITS
        };
        let error = banks(&case).outcome(&case.network(), limits).unwrap_err();
        assert!(error
            .to_string()
            .starts_with("DebtRank did not settle after 3 iterations"));
    }

    mod properties {
        use proptest::prelude::*;
        use proptest::test_runner::FileFailurePersistence;

        use super::*;
        use crate::spec::LiabilitiesRank::{PariPassu, Senior};

        /// From 1 to 10^10, with as many small ones as large ones.
        fn uneven() -> impl Strategy<Value = f64> {
            (0.0..10.0).prop_map(|power: f64| 10_f64.powf(power))
        }

        /// Banks of very different sizes with any debts between them and with the external node, and a loss for each one.
        /// The equity goes from a ten-thousandth of the debts to ten times them, and one bank in ten has none.
        fn market() -> impl Strategy<Value = Case> {
            let bank = || {
                (
                    uneven(),
                    uneven(),
                    -4.0..1.0,
                    0..10_u8,
                    prop_oneof![Just(0.0), 0.0..3.0],
                )
            };
            let debts = |banks: usize| {
                let link = (0..=banks, 0..=banks, uneven());
                prop::collection::vec(link, 0..3 * banks)
            };
            (2..=8_usize)
                .prop_flat_map(move |banks| {
                    let banks_strategy = prop::collection::vec(bank(), banks);
                    (banks_strategy, debts(banks), any::<bool>())
                })
                .prop_map(|(banks, debts, is_senior)| {
                    let external = banks.len();
                    let is_a_debt = |debt: &(usize, usize, f64)| {
                        debt.0 != debt.1 && debt.0.min(debt.1) != external
                    };
                    let mut debts: Vec<_> = debts.into_iter().filter(is_a_debt).collect();
                    // The external node is on one side only.
                    let borrows = debts.iter().any(|debt| debt.0 == external);
                    debts.retain(|debt| !(borrows && debt.1 == external));
                    let (mut assets, mut deposits, mut others) = (vec![], vec![], vec![]);
                    let mut losses = vec![];
                    for (i, (deposit, other, power, luck, loss)) in banks.into_iter().enumerate() {
                        let owed: f64 = debts.iter().filter(|d| d.0 == i).map(|d| d.2).sum();
                        let lent: f64 = debts.iter().filter(|d| d.1 == i).map(|d| d.2).sum();
                        let size = (owed + lent + 1.0) * 10_f64.powf(power);
                        let equity = if luck == 0 { -size } else { size };
                        // Enough deposits for the assets not to be negative.
                        let deposit = deposit + lent + size;
                        assets.push(equity + deposit + other + owed - lent);
                        losses.push((loss * size).min(assets[i]));
                        deposits.push(deposit);
                        others.push(other);
                    }
                    Case {
                        assets,
                        deposits,
                        other_liabilities: others,
                        debts,
                        losses,
                        rank: if is_senior { Senior } else { PariPassu },
                        ..case("E1")
                    }
                })
        }

        fn config() -> ProptestConfig {
            let regressions = "src/outcome.proptest-regressions";
            ProptestConfig {
                cases: 10_000,
                failure_persistence: Some(Box::new(FileFailurePersistence::Direct(regressions))),
                ..ProptestConfig::default()
            }
        }

        /// The debts of a market always add up: its totals are taken from them.
        fn payments(case: &Case, network: &ReconstructedNetwork) -> Option<(Vec<f64>, Vec<f64>)> {
            let assets = case.assets_left();
            let clearing = clear(network, &case.books(&assets), LIMITS).ok()?;
            let owed = owed_to_others(network);
            let paid = owed
                .iter()
                .zip(&clearing.paid_share)
                .map(|(owed, share)| owed * share);
            Some((paid.collect(), clearing.collected))
        }

        proptest! {
            #![proptest_config(config())]

            #[test]
            fn sc_002_each_bank_pays_what_it_can_and_somebody_receives_it(case in market()) {
                let network = case.network();
                let Some((paid, collected)) = payments(&case, &network) else { return Ok(()) };
                let external = network.external_index();
                let from_external: f64 = network.liabilities[external * network.size..].iter().sum();
                let (given, received): (f64, f64) = (paid.iter().sum::<f64>() + from_external, collected.iter().sum());
                prop_assert!((given - received).abs() <= 1e-9 * given.max(1.0), "{given} {received}");
                let owed = owed_to_others(&network);
                for i in 0..external {
                    let others = case.other_liabilities[i];
                    let (first, shared) = match case.rank {
                        Senior => (case.deposits[i] + others, owed[i]),
                        PariPassu => (case.deposits[i], owed[i] + others),
                    };
                    let left = (case.assets_left()[i] + collected[i] - first).max(0.0);
                    let expected = if shared > 0.0 { owed[i] * (left / shared).min(1.0) } else { 0.0 };
                    let slack = 1e-9 * (first + shared) + 1e-9 * network.report.total;
                    prop_assert!((paid[i] - expected).abs() <= slack, "{i}: {} {expected}", paid[i]);
                }
            }

            #[test]
            fn ac_017_a_larger_shock_never_pays_more_nor_loses_less(
                case in market(), more in prop::collection::vec(prop_oneof![Just(0.0), 0.0..2.0], 8),
            ) {
                let network = case.network();
                let mut larger = case.clone();
                for ((loss, more), assets) in larger.losses.iter_mut().zip(more).zip(&case.assets) {
                    *loss = (*loss * (1.0 + more) + more).min(*assets);
                }
                if let (Some((paid, _)), Some((less, _))) = (payments(&case, &network), payments(&larger, &network)) {
                    for (paid, less) in paid.iter().zip(&less) {
                        prop_assert!(*less <= paid + 1e-7 * network.report.total, "{less} {paid}");
                    }
                }
                let damage = |case: &Case| {
                    debtrank(&network, &case.equity(), &case.initial_damage(), LIMITS.max_iterations).map(|rank| rank.damage)
                };
                if let (Ok(damage), Ok(more)) = (damage(&case), damage(&larger)) {
                    for (damage, more) in damage.iter().zip(&more) {
                        prop_assert!(*more >= damage - 1e-7, "{more} {damage}");
                    }
                }
            }

            #[test]
            fn sc_002_the_losses_are_parts_of_the_equity(case in market()) {
                let Ok(outcome) = banks(&case).outcome(&case.network(), LIMITS) else { return Ok(()) };
                prop_assert!((0.0..=1.0).contains(&outcome.unpaid_interbank_ratio));
                let equity = case.equity();
                for (i, initial) in case.initial_damage().into_iter().enumerate() {
                    let network = outcome.network_loss[i];
                    prop_assert!(network >= 0.0 && network.is_sign_positive());
                    prop_assert!(initial * equity[i] + network <= equity[i].max(0.0) * (1.0 + 1e-12));
                }
            }
        }
    }
}
