//! What happens on one network: the liquidity and then both channels, without what was already broken before the shock.

use std::borrow::Cow;

use super::clearing::{clear, owed_to_others, Books, Clearing, Limits};
use super::debtrank::debtrank;
use super::liquidity::{liquidity, Liquidity, Prices};
use super::shocks::{after_shocks, AfterShocks};
use super::ChannelError;
use crate::contract::{InstitutionMarginSnapshot, LiabilitiesRank, StressSpec};
use crate::reconstruction::{ReconstructedNetwork, MARGIN_FLOOR};

/// The banks before the shocks and right after them. It is the same for every network.
#[derive(Debug)]
pub(crate) struct Banks {
    assets: Vec<f64>,
    deposits: Vec<f64>,
    other_liabilities: Vec<f64>,
    rank: LiabilitiesRank,
    after: Vec<AfterShocks>,
    prices: Prices,
    pub(crate) equity: Vec<f64>,
    /// The share of its equity that each bank loses by itself, from 0 to 1. It is 0 if it had none.
    pub(crate) initial_damage: Vec<f64>,
}

/// What the shock causes on one network. The amounts of each bank are for adding them up, never for publishing them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NetworkOutcome {
    /// Banks with equity that cannot pay everything they owe, and could without the shock.
    pub(crate) defaults: Vec<bool>,
    /// Banks with equity that sold everything and did not get the cash that they had to pay.
    pub(crate) short_of_cash: Vec<bool>,
    /// What the banks stop paying to others because of the shock, over everything that they owed to others before it. It
    /// counts the ones without equity too: they are no default, but whoever lent to them still collects less.
    pub(crate) unpaid_interbank_ratio: f64,
    /// The equity that each bank loses because the price of public debt falls, on top of its own loss.
    pub(crate) sales_loss: Vec<f64>,
    /// The same, if the securities at cost lose only when they are sold.
    pub(crate) sales_loss_at_book: Vec<f64>,
    /// The equity that each bank loses because of the others, on top of both.
    pub(crate) network_loss: Vec<f64>,
    /// Over the public debt of every bank before any shock, and so are the puts.
    pub(crate) fraction_sold: f64,
    pub(crate) puts_exercised_ratio: f64,
    /// Zero or below, without the haircut.
    pub(crate) price_change: f64,
    pub(crate) funding_cut_unpaid_ratio: f64,
    /// The largest error of the four calculations.
    pub(crate) max_residual: f64,
}

/// What each bank has when the channels start.
struct Left {
    assets: Vec<f64>,
    deposits: Vec<f64>,
    sales_loss: Vec<f64>,
    sales_loss_at_book: Vec<f64>,
    /// The share of its interbank debt that each one paid back.
    paid_back: Vec<f64>,
}

impl Banks {
    pub(crate) fn new(snapshot: &InstitutionMarginSnapshot, spec: &StressSpec) -> Self {
        let institutions = &snapshot.institutions;
        let uses_puts = spec.exercise_central_bank_puts == Some(true);
        let after = after_shocks(snapshot, &spec.shocks, uses_puts);
        let equity: Vec<f64> = institutions.iter().map(|i| i.equity).collect();
        Self {
            assets: institutions.iter().map(|i| i.external_assets).collect(),
            deposits: institutions.iter().map(|i| i.external_deposits).collect(),
            other_liabilities: institutions.iter().map(|i| i.other_liabilities).collect(),
            rank: spec.other_liabilities_rank,
            initial_damage: after
                .iter()
                .zip(&equity)
                .map(|(bank, equity)| damage(bank.loss, *equity))
                .collect(),
            prices: Prices::new(snapshot, spec),
            after,
            equity,
        }
    }

    pub(crate) fn outcome(
        &self,
        network: &ReconstructedNetwork,
        limits: Limits,
    ) -> Result<NetworkOutcome, ChannelError> {
        let owed = owed_to_others(network);
        let liquidity = liquidity(network, &self.after, &self.prices, limits)?;
        let left = self.left(&liquidity, &owed);
        let network_left = without(network, &left.paid_back);

        let (before, broken) = self.clear(network, &self.assets, &self.deposits, limits)?;
        let (after, defaults) = self.clear(&network_left, &left.assets, &left.deposits, limits)?;
        let after_sales = |loss: &[f64]| -> Vec<f64> {
            let banks = self.after.iter().zip(loss).zip(&self.equity);
            banks
                .map(|((bank, sales), equity)| damage(bank.loss + sales, *equity))
                .collect()
        };
        let with_sales = after_sales(&left.sales_loss);
        let rank = debtrank(
            &network_left,
            &self.equity,
            &with_sales,
            limits.max_iterations,
        )?;

        // What was paid back is not owed any more. Without a cut, this is the difference between both shares.
        let unpaid = owed.iter().enumerate().map(|(i, owed)| {
            let (before, after) = (before.paid_share[i], after.paid_share[i]);
            // The payments stop within the tolerance, so a difference below zero may be only that.
            owed * ((before - after) - left.paid_back[i] * (1.0 - after)).max(0.0)
        });
        let unpaid: f64 = unpaid.sum();
        let has_equity = |bank: usize| self.equity[bank] > 0.0;
        let banks = 0..self.equity.len();
        let equity_lost = |from: &[f64], to: &[f64]| -> Vec<f64> {
            let damages = from.iter().zip(to).zip(&self.equity);
            damages
                .map(|((from, to), equity)| (to - from) * equity.max(0.0))
                .collect()
        };
        let cut: f64 = self.after.iter().zip(&owed).map(|(b, o)| b.cut * o).sum();
        let settled = &liquidity.settled;
        let paid_of_the_cut: f64 = settled.iter().map(|bank| bank.of_the_cut).sum();
        Ok(NetworkOutcome {
            defaults: banks
                .clone()
                .map(|bank| defaults[bank] && !broken[bank] && has_equity(bank))
                .collect(),
            short_of_cash: banks
                .map(|bank| liquidity.is_short(bank, limits.tolerance) && has_equity(bank))
                .collect(),
            unpaid_interbank_ratio: ratio(unpaid, owed.iter().sum()),
            sales_loss: equity_lost(&self.initial_damage, &with_sales),
            sales_loss_at_book: equity_lost(
                &self.initial_damage,
                &after_sales(&left.sales_loss_at_book),
            ),
            network_loss: equity_lost(&with_sales, &rank.damage),
            fraction_sold: ratio(
                settled.iter().map(|bank| bank.sold).sum(),
                self.prices.securities,
            ),
            puts_exercised_ratio: ratio(
                settled.iter().map(|bank| bank.put).sum(),
                self.prices.securities,
            ),
            // Not -0.0, which is written differently.
            price_change: -liquidity.fall + 0.0,
            funding_cut_unpaid_ratio: ratio((cut - paid_of_the_cut).max(0.0), cut),
            max_residual: liquidity
                .max_residual
                .max(before.max_residual)
                .max(after.max_residual)
                .max(rank.max_residual),
        })
    }

    /// The balance sheets after the withdrawals, the sales and the cut.
    fn left(&self, liquidity: &Liquidity, owed: &[f64]) -> Left {
        let mut left = Left {
            assets: vec![],
            deposits: vec![],
            sales_loss: vec![],
            sales_loss_at_book: vec![],
            paid_back: vec![],
        };
        // Every security loses this, sold or not, except the ones that the central bank bought.
        let lost = self.prices.after_haircut * liquidity.fall;
        for (i, (bank, settled)) in self.after.iter().zip(&liquidity.settled).enumerate() {
            let exposed = bank.securities - settled.put;
            // The ones at market value are the first to go.
            let still_at_cost = bank
                .securities_at_cost
                .min((exposed - settled.sold).max(0.0));
            let sales_loss = lost * exposed;
            left.assets.push(
                self.assets[i]
                    - bank.loss
                    - sales_loss
                    - settled.to_depositors
                    - settled.of_the_cut
                    + liquidity.collected[i],
            );
            left.deposits.push(self.deposits[i] - settled.to_depositors);
            left.sales_loss.push(sales_loss);
            left.sales_loss_at_book
                .push(lost * (exposed - still_at_cost));
            left.paid_back.push(ratio(settled.of_the_cut, owed[i]));
        }
        left
    }

    /// The payments, and who cannot pay everything that it owes.
    fn clear(
        &self,
        network: &ReconstructedNetwork,
        assets: &[f64],
        deposits: &[f64],
        limits: Limits,
    ) -> Result<(Clearing, Vec<bool>), ChannelError> {
        let books = Books {
            assets,
            deposits,
            other_liabilities: &self.other_liabilities,
            rank: self.rank,
        };
        let clearing = clear(network, &books, limits)?;
        let owed = owed_to_others(network);
        let floor = MARGIN_FLOOR * network.report.total;
        let falls_short = |i: usize| {
            let due = deposits[i] + self.other_liabilities[i] + owed[i];
            due - assets[i] - clearing.collected[i] > limits.tolerance * due + floor
        };
        let defaults = (0..owed.len()).map(falls_short).collect();
        Ok((clearing, defaults))
    }
}

/// The share of its equity that a bank loses, from 0 to 1. It is 0 if it had none.
fn damage(loss: f64, equity: f64) -> f64 {
    if equity > 0.0 {
        (loss / equity).min(1.0)
    } else {
        0.0
    }
}

/// From 0 to 1: a part that was added up in another order may be a hair above the whole, and the contract does not accept it. It is 0
/// if there is nothing to compare with.
fn ratio(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        (part / whole).min(1.0)
    } else {
        0.0
    }
}

/// The debts that are left when each bank paid back this share of its own. It keeps the report of the original network, so it
/// is only for the channels and never for handing over.
fn without<'a>(
    network: &'a ReconstructedNetwork,
    paid_back: &[f64],
) -> Cow<'a, ReconstructedNetwork> {
    if paid_back.iter().all(|share| *share == 0.0) {
        return Cow::Borrowed(network);
    }
    let mut left = network.clone();
    let rows = left.liabilities.chunks_exact_mut(network.size);
    for (row, share) in rows.zip(paid_back) {
        for debt in row {
            *debt *= 1.0 - share;
        }
    }
    Cow::Owned(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand_solved::{
        assert_close, case, cases, liquidity_case, liquidity_cases, network, Case, LiquidityCase,
        LIMITS,
    };

    fn banks(case: &Case) -> Banks {
        Banks {
            assets: case.assets.clone(),
            deposits: case.deposits.clone(),
            other_liabilities: case.other_liabilities.clone(),
            rank: case.rank,
            after: case
                .losses
                .iter()
                .map(|loss| AfterShocks {
                    loss: *loss,
                    ..AfterShocks::default()
                })
                .collect(),
            prices: Prices {
                after_haircut: 1.0,
                impact: 0.0,
                securities: 0.0,
            },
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

    // ---- After the liquidity

    fn liquid(case: &LiquidityCase) -> (Banks, NetworkOutcome) {
        let banks = Banks::new(&case.snapshot(), &case.spec());
        let outcome = banks.outcome(&case.network(), LIMITS).unwrap();
        (banks, outcome)
    }

    fn how_many(banks: &[bool]) -> usize {
        banks.iter().filter(|bank| **bank).count()
    }

    #[test]
    fn ac_015_to_ac_020_what_each_case_of_liquidity_loses() {
        for case in liquidity_cases() {
            let (banks, outcome) = liquid(&case);
            let equity: f64 = banks.equity.iter().map(|equity| equity.max(0.0)).sum();
            let initial = banks.initial_damage.iter().zip(&banks.equity);
            let initial: f64 = initial.map(|(damage, equity)| damage * equity).sum();
            let share = |losses: &[f64]| losses.iter().sum::<f64>() / equity;
            let found = [
                initial / equity,
                share(&outcome.sales_loss),
                share(&outcome.sales_loss_at_book),
                share(&outcome.network_loss),
                outcome.price_change,
                outcome.funding_cut_unpaid_ratio,
            ];
            let expected = [
                case.initial_loss,
                case.sales_loss,
                case.sales_loss_at_book,
                case.network_loss,
                -case.fall,
                case.cut_unpaid,
            ];
            assert_close(case.name, &found, &expected);
            let securities: f64 = case
                .institutions
                .iter()
                .map(|bank| bank.sovereign_securities)
                .sum();
            let of_all = |given: &[f64]| ratio(given.iter().sum(), securities);
            assert_close(
                case.name,
                &[outcome.fraction_sold, outcome.puts_exercised_ratio],
                &[of_all(&case.sold), of_all(&case.put)],
            );
            assert_eq!(
                how_many(&outcome.short_of_cash),
                case.short,
                "{}",
                case.name
            );
            assert_eq!(how_many(&outcome.defaults), case.defaults, "{}", case.name);
        }
    }

    #[test]
    fn ac_015_debtrank_uses_what_is_still_owed() {
        let (banks, outcome) = liquid(&liquidity_case("I1"));
        // U still owes 5 to A, which has 20 of equity. With the original 10 it would lose 10.
        assert_close("I1", &outcome.network_loss, &[0.0, 0.0, 5.0, 0.0]);
        assert_close("I1", &outcome.sales_loss, &[0.0, 0.0, 4.0, 6.0]);
        assert_eq!(banks.equity, [10.0, 5.0, 20.0, 20.0]);
        // U pays those 5 in the end, so nothing is unpaid.
        assert_eq!(outcome.unpaid_interbank_ratio, 0.0);
    }

    #[test]
    fn ac_015_a_larger_cut_can_lose_less() {
        let total = |name: &str| {
            let (_, outcome) = liquid(&liquidity_case(name));
            outcome.network_loss.iter().sum::<f64>()
        };
        assert_eq!(total("I4 without the cut"), 10.0);
        assert_eq!(total("I4 with the cut"), 0.0);
    }

    #[test]
    fn ac_015_half_a_cut_leaves_half_the_debt() {
        let mut case = liquidity_case("I4 with the cut");
        let crate::contract::Shock::InterbankFundingCut { fraction, .. } = &mut case.shocks[1]
        else {
            panic!("{:?}", case.shocks)
        };
        *fraction = 0.5;
        // A is still owed 5 by a bank that loses everything.
        assert_eq!(liquid(&case).1.network_loss, [0.0, 5.0]);
        // Of the 5 that are cut, T has only 3.
        case.institutions[0].liquid_assets = 3.0;
        let (_, outcome) = liquid(&case);
        assert_close("half", &[outcome.funding_cut_unpaid_ratio], &[0.4]);
        assert_close("half", &outcome.network_loss, &[0.0, 7.0]);
    }

    /// How far the balance sheet of each bank is from its equity less its losses, over what it has.
    fn balance_error(banks: &Banks, network: &ReconstructedNetwork, limits: Limits) -> f64 {
        let owed = owed_to_others(network);
        let solved = liquidity(network, &banks.after, &banks.prices, limits).unwrap();
        let left = banks.left(&solved, &owed);
        let after = without(network, &left.paid_back);
        let lent = |network: &ReconstructedNetwork, bank: usize| -> f64 {
            let debts = network.liabilities[bank..].iter().step_by(network.size);
            debts.sum()
        };
        let owed_after = owed_to_others(&after);
        let error = |i: usize| {
            let before = banks.assets[i] + lent(network, i) - banks.deposits[i] - owed[i];
            let now = left.assets[i] + lent(&after, i) - left.deposits[i] - owed_after[i];
            let size = banks.assets[i] + lent(network, i) + owed[i] + banks.deposits[i];
            (before - now - banks.after[i].loss - left.sales_loss[i]).abs() / size.max(1.0)
        };
        (0..owed.len()).map(error).fold(0.0, f64::max)
    }

    #[test]
    fn ac_016_the_balance_of_each_bank() {
        for case in liquidity_cases() {
            let banks = Banks::new(&case.snapshot(), &case.spec());
            let error = balance_error(&banks, &case.network(), LIMITS);
            assert!(error <= 1e-12, "{}: {error}", case.name);
        }
    }

    #[test]
    fn ac_017_a_bank_without_equity_moves_the_price_and_does_not_count() {
        // The first bank of G3 sells the 40 and is short. With 20 or 21 more of deposits in dollars it has no equity.
        for more in [20.0, 21.0] {
            let mut case = liquidity_case("G3");
            case.institutions[0].external_assets -= more;
            let (banks, outcome) = liquid(&case);
            assert_eq!(banks.equity, [20.0 - more, 20.0]);
            assert_close("G3", &[outcome.fraction_sold], &[0.4]);
            assert_close("G3", &[outcome.price_change], &[-0.2]);
            assert_close("G3", &outcome.sales_loss, &[0.0, 12.0]);
            assert_close("G3", &outcome.sales_loss_at_book, &[0.0, 12.0]);
            assert_eq!(outcome.short_of_cash, [false; 2]);
            assert_eq!(outcome.defaults, [false; 2]);
        }
    }

    #[test]
    fn ec_003_a_cut_when_nobody_borrowed_leaves_nothing_unpaid() {
        let mut case = liquidity_case("G1");
        case.shocks.push(liquidity_case("I2").shocks[0].clone());
        let (_, outcome) = liquid(&case);
        assert_eq!(outcome.funding_cut_unpaid_ratio, 0.0);
        assert_eq!(outcome.unpaid_interbank_ratio, 0.0);
    }

    #[test]
    fn what_was_sold_in_two_times_is_never_more_than_everything() {
        // 49.19 for the depositors and the rest for the cut, which is not enough. Added up, they are a hair above 880.58.
        let mut case = liquidity_case("I4 with the cut");
        case.impact = crate::contract::PriceImpact::PerFractionSold(0.0);
        case.debts = vec![(0, 1, 2000.0)];
        case.institutions[0].liquid_assets = 0.0;
        let mut found = 0;
        for cents in 1..=2_000 {
            let securities = 880.0 + f64::from(cents) / 100.0;
            case.institutions[0].sovereign_securities = securities;
            case.institutions[0].external_assets = securities + 5.0;
            case.institutions[0].external_deposits = 49.19;
            case.shocks = vec![
                crate::contract::Shock::InterbankFundingCut {
                    target: crate::contract::Target::All,
                    fraction: 1.0,
                },
                crate::contract::Shock::DepositWithdrawal {
                    target: crate::contract::Target::Institution("0".into()),
                    fraction: 1.0,
                    currency: crate::contract::DepositCurrency::All,
                    reserve_release: crate::contract::ReserveRelease::Proportional,
                },
            ];
            let (banks, outcome) = liquid(&case);
            assert_eq!(outcome.fraction_sold, 1.0, "{securities}");
            let solved = liquidity(&case.network(), &banks.after, &banks.prices, LIMITS).unwrap();
            found += usize::from(solved.settled[0].sold > securities);
        }
        assert!(found > 0, "no case needs the limit");
    }

    #[test]
    fn ac_017_a_bank_without_equity_passes_nothing_on() {
        // T of case I4, that owes 10 to A, with 5 or 6 more of deposits.
        for more in [5.0, 6.0] {
            let mut case = liquidity_case("I4 without the cut");
            case.institutions[0].external_deposits += more;
            let (banks, outcome) = liquid(&case);
            assert_eq!(banks.equity, [5.0 - more, 10.0]);
            assert_eq!(outcome.network_loss, [0.0, 0.0]);
        }
    }

    #[test]
    fn ac_018_short_of_cash_is_not_a_default() {
        let (_, outcome) = liquid(&liquidity_case("G3"));
        assert_eq!(outcome.short_of_cash, [true, false]);
        assert_eq!(outcome.defaults, [false; 2]);
        let (_, outcome) = liquid(&liquidity_case("J2"));
        assert_eq!(outcome.short_of_cash, [true, false]);
        assert_eq!(outcome.defaults, [true, false]);
    }

    #[test]
    fn ac_018_the_unpaid_share_is_over_the_original_debt() {
        // X pays 2 of the 5 that were cut. If it loses everything that it had left, the other 3 are never paid. If it loses
        // 11.5 it has 41.5 for its 40 of deposits, and pays half of them.
        for (loss, unpaid) in [(48.0, 0.6), (11.5, 0.3)] {
            let mut case = liquidity_case("I3");
            case.shocks.push(crate::contract::Shock::ExternalAssetLoss {
                target: crate::contract::Target::Institution("0".into()),
                size: crate::contract::LossSize::Amount(loss),
            });
            let (_, outcome) = liquid(&case);
            assert_close("I3", &[outcome.funding_cut_unpaid_ratio], &[0.6]);
            assert_close("I3", &[outcome.unpaid_interbank_ratio], &[unpaid]);
            assert_eq!(outcome.defaults, [true, false]);
        }
    }

    #[test]
    fn ac_018_what_was_not_paid_before_is_not_counted() {
        // B1 of case A4 pays nothing of its 20 with or without a cut, and B2 pays 2 of 15.
        let old = case("A4");
        let mut case = LiquidityCase {
            debts: old.debts.clone(),
            shocks: vec![crate::contract::Shock::InterbankFundingCut {
                target: crate::contract::Target::All,
                fraction: 1.0,
            }],
            ..liquidity_case("I2")
        };
        for (i, bank) in case.institutions.iter_mut().enumerate() {
            bank.external_assets = old.assets[i];
            bank.external_deposits = old.deposits[i];
        }
        let (_, outcome) = liquid(&case);
        assert_eq!(outcome.funding_cut_unpaid_ratio, 1.0);
        assert_eq!(outcome.unpaid_interbank_ratio, 0.0);
        assert_eq!(outcome.defaults, [false; 3]);
    }

    #[test]
    fn ac_020_the_loss_at_book_value() {
        let (_, outcome) = liquid(&liquidity_case("H1"));
        assert_close("H1", &outcome.sales_loss, &[3.0, 6.0]);
        assert_close("H1", &outcome.sales_loss_at_book, &[2.0, 0.0]);
        let (_, outcome) = liquid(&liquidity_case("K1"));
        assert_close("K1", &outcome.sales_loss, &[2.25, 0.0, 2.0]);
        assert_close("K1", &outcome.sales_loss_at_book, &[1.35, 0.0, 2.0]);
    }

    #[test]
    fn the_largest_error_includes_the_one_of_the_liquidity() {
        // Nobody owes anything to other banks and nobody has losses of its own, so it is the only one that is not 0.
        let case = liquidity_case("D1");
        let limits = Limits {
            tolerance: 1e-6,
            ..LIMITS
        };
        let banks = Banks::new(&case.snapshot(), &case.spec());
        let outcome = banks.outcome(&case.network(), limits).unwrap();
        let residual = outcome.max_residual;
        assert!(residual > 0.0 && residual <= 1e-6, "{residual}");
    }

    #[test]
    fn a_calculation_of_the_liquidity_that_does_not_settle_is_an_error() {
        let case = liquidity_case("D1");
        let limits = Limits {
            max_iterations: 2,
            ..LIMITS
        };
        let banks = Banks::new(&case.snapshot(), &case.spec());
        let error = banks.outcome(&case.network(), limits).unwrap_err();
        assert!(error.to_string().starts_with("the liquidity"), "{error}");
    }

    mod properties {
        use proptest::prelude::*;
        use proptest::test_runner::FileFailurePersistence;

        use super::*;
        use crate::contract::LiabilitiesRank::{PariPassu, Senior};
        use crate::contract::{
            DepositCurrency, LossSize, PriceImpact, ReserveRelease, Shock, Target,
        };
        use crate::hand_solved::{balance, quiet};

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

        /// Whole amounts, small enough for the banks to run short of everything: a few of them with both currencies, puts and
        /// securities at cost, that borrow from each other, some without equity. And every shock, or almost. The number says
        /// which one grows in AC-024.
        fn run_on_the_banks() -> impl Strategy<Value = (LiquidityCase, usize)> {
            let amount =
                |most: u32| prop_oneof![1 => Just(0.0), 2 => (0..=most).prop_map(f64::from)];
            let bank = (
                [
                    amount(12),
                    amount(6),
                    amount(8),
                    amount(3),
                    amount(8),
                    amount(50),
                    amount(30),
                ],
                (amount(20), amount(40), 0.0..=1.0, -3.0..20.0, 0.0..=1.0),
            );
            let debt = (0..4_usize, 0..=4_usize, 1..=20_u32);
            let size = || (1..=8_u32).prop_map(|eighths: u32| f64::from(eighths) / 8.0);
            let part = || prop_oneof![1 => Just(0.0), 2 => size()];
            let sizes = (
                [part(), part(), part(), part(), part()],
                size(),
                part(),
                any::<bool>(),
            );
            let banks = prop::collection::vec(bank, 2..=4);
            (banks, prop::collection::vec(debt, 0..8), sizes, 0..8_usize).prop_map(
                |(banks, debts, (sizes, cut, impact, uses_puts), which)| {
                    let external = banks.len();
                    let debts: Vec<_> = debts
                        .into_iter()
                        .map(|(i, j, amount)| (i % external, j % (external + 1), f64::from(amount)))
                        .filter(|(i, j, _)| i != j)
                        .collect();
                    let institutions = banks
                        .into_iter()
                        .enumerate()
                        .map(
                            |(i, (holdings, (credit, puts, at_cost, equity, dollars)))| {
                                let owed: f64 =
                                    debts.iter().filter(|d| d.0 == i).map(|d| d.2).sum();
                                let lent: f64 =
                                    debts.iter().filter(|d| d.1 == i).map(|d| d.2).sum();
                                let mut holdings = holdings;
                                holdings[6] += credit;
                                let total: f64 = holdings.iter().sum();
                                let deposits = f64::max(total + lent - owed - equity, 0.0);
                                // No more reserves than deposits, in each currency.
                                let [dollars, pesos] =
                                    [deposits * dollars, deposits * (1.0 - dollars)];
                                holdings[1] = f64::min(holdings[1], pesos);
                                holdings[3] = f64::min(holdings[3], dollars);
                                let mut bank = balance(holdings, [pesos, dollars]);
                                bank.private_credit = credit;
                                bank.central_bank_puts = puts;
                                bank.sovereign_securities_at_cost =
                                    bank.sovereign_securities * at_cost;
                                bank
                            },
                        )
                        .collect();
                    let [assets, credit, haircut, central_bank, leaves] = sizes;
                    let target = || Target::All;
                    let shocks = [
                        (
                            assets,
                            Shock::ExternalAssetLoss {
                                target: target(),
                                size: LossSize::Fraction(assets),
                            },
                        ),
                        (
                            credit,
                            Shock::PrivateCreditLoss {
                                target: target(),
                                fraction: credit,
                            },
                        ),
                        (
                            haircut,
                            Shock::SecurityHaircut {
                                fraction: haircut,
                                include_public_sector_loans: false,
                            },
                        ),
                        (
                            central_bank,
                            Shock::CentralBankHaircut {
                                fraction: central_bank,
                            },
                        ),
                        (
                            cut,
                            Shock::InterbankFundingCut {
                                target: target(),
                                fraction: cut,
                            },
                        ),
                    ];
                    let mut shocks: Vec<_> = shocks
                        .into_iter()
                        .filter(|(size, _)| *size > 0.0)
                        .map(|(_, shock)| shock)
                        .collect();
                    shocks.push(Shock::DepositWithdrawal {
                        target: target(),
                        fraction: leaves.max(0.125),
                        currency: DepositCurrency::All,
                        reserve_release: ReserveRelease::Proportional,
                    });
                    let case = LiquidityCase {
                        debts,
                        shocks,
                        impact: PriceImpact::PerFractionSold(impact),
                        uses_puts,
                        ..quiet("random", institutions)
                    };
                    (case, which)
                },
            )
        }

        #[test]
        fn the_random_banks_are_hard_enough() {
            use proptest::strategy::ValueTree;
            use proptest::test_runner::TestRunner;

            let (mut runner, markets) = (TestRunner::deterministic(), run_on_the_banks());
            let (mut in_part, mut puts, mut without_equity) = (0, 0, 0);
            const DRAWS: usize = 2_000;
            for _ in 0..DRAWS {
                let (case, _) = markets.new_tree(&mut runner).unwrap().current();
                let banks = Banks::new(&case.snapshot(), &case.spec());
                let outcome = banks.outcome(&case.network(), LIMITS).unwrap();
                let unpaid = outcome.funding_cut_unpaid_ratio;
                in_part += usize::from(unpaid > 0.0 && unpaid < 1.0);
                puts += usize::from(outcome.puts_exercised_ratio > 0.0);
                without_equity += usize::from(banks.equity.iter().any(|equity| *equity <= 0.0));
            }
            assert!(in_part >= DRAWS / 4, "{in_part}");
            assert!(
                puts >= DRAWS / 10 && without_equity >= DRAWS / 10,
                "{puts} {without_equity}"
            );
        }

        fn config() -> ProptestConfig {
            let regressions = "src/contagion/outcome.proptest-regressions";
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

            #[test]
            fn sc_002_the_liquidity_adds_up_on_every_bank((case, _) in run_on_the_banks()) {
                let (banks, network) = (Banks::new(&case.snapshot(), &case.spec()), case.network());
                let Ok(outcome) = banks.outcome(&network, LIMITS) else { return Ok(()) };
                let error = balance_error(&banks, &network, LIMITS);
                prop_assert!(error <= 1e-12, "{error}");
                let solved = liquidity(&network, &banks.after, &banks.prices, LIMITS).unwrap();
                let paid: f64 = solved.settled.iter().map(|bank| bank.of_the_cut).sum();
                let collected: f64 = solved.collected.iter().sum();
                prop_assert!((paid - collected).abs() <= 1e-12 * paid.max(1.0), "{paid} {collected}");
                for (i, equity) in banks.equity.iter().enumerate() {
                    let (sales, book) = (outcome.sales_loss[i], outcome.sales_loss_at_book[i]);
                    prop_assert!(0.0 <= book && book <= sales + 1e-12 * equity.abs(), "{book} {sales}");
                    let lost = banks.initial_damage[i] * equity.max(0.0) + sales + outcome.network_loss[i];
                    prop_assert!(lost <= equity.max(0.0) * (1.0 + 1e-12));
                }
                prop_assert!((0.0..=1.0).contains(&outcome.unpaid_interbank_ratio));
                prop_assert!((0.0..=1.0).contains(&outcome.funding_cut_unpaid_ratio));
            }

            #[test]
            fn sc_002_no_other_solution_sells_less_nor_pays_more((case, _) in run_on_the_banks()) {
                let (banks, network) = (Banks::new(&case.snapshot(), &case.spec()), case.network());
                let Ok(best) = liquidity(&network, &banks.after, &banks.prices, LIMITS) else { return Ok(()) };
                // From the other end: everything sold and nothing paid.
                let Some(other) = crate::contagion::liquidity::from_the_other_end(&network, &banks.after, &banks.prices, 5_000) else {
                    return Ok(());
                };
                let sold = |settled: &[crate::contagion::liquidity::Settled]| settled.iter().map(|bank| bank.sold).sum::<f64>();
                prop_assert!(sold(&best.settled) <= sold(&other) + 1e-6);
                for (best, other) in best.settled.iter().zip(&other) {
                    prop_assert!(best.of_the_cut >= other.of_the_cut - 1e-6, "{best:?} {other:?}");
                }
            }

            #[test]
            fn ac_024_a_larger_shock_loses_more_where_it_has_to((case, which) in run_on_the_banks()) {
                let mut case = case;
                case.uses_puts = false;
                case.shocks.retain(|shock| !matches!(shock, Shock::ExternalAssetLoss { .. }));
                let mut larger = case.clone();
                let grow = |fraction: &mut f64| *fraction = (*fraction + 0.125).min(1.0);
                if which == 0 {
                    let PriceImpact::PerFractionSold(impact) = &mut larger.impact else { return Ok(()) };
                    grow(impact);
                } else {
                    let index = (which - 1) % larger.shocks.len();
                    match &mut larger.shocks[index] {
                        Shock::PrivateCreditLoss { fraction, .. }
                        | Shock::SecurityHaircut { fraction, .. }
                        | Shock::CentralBankHaircut { fraction }
                        | Shock::DepositWithdrawal { fraction, .. } => grow(fraction),
                        // Case I4.
                        Shock::InterbankFundingCut { .. } | Shock::ExternalAssetLoss { .. } => return Ok(()),
                    }
                }
                let network = case.network();
                let solve = |case: &LiquidityCase| {
                    let banks = Banks::new(&case.snapshot(), &case.spec());
                    let outcome = banks.outcome(&network, LIMITS).ok()?;
                    let owed = owed_to_others(&network);
                    let solved = liquidity(&network, &banks.after, &banks.prices, LIMITS).ok()?;
                    let left = banks.left(&solved, &owed);
                    let after = without(&network, &left.paid_back);
                    let (clearing, _) = banks.clear(&after, &left.assets, &left.deposits, LIMITS).ok()?;
                    let paid: Vec<f64> = (0..owed.len())
                        .map(|i| owed[i] * (left.paid_back[i] + (1.0 - left.paid_back[i]) * clearing.paid_share[i]))
                        .collect();
                    let initial = banks.initial_damage.iter().zip(&banks.equity).map(|(d, e)| d * e.max(0.0));
                    let lost = initial.chain(outcome.sales_loss).chain(outcome.network_loss).sum::<f64>();
                    Some((lost, paid))
                };
                if let (Some((lost, paid)), Some((more, less))) = (solve(&case), solve(&larger)) {
                    prop_assert!(more >= lost - 1e-7, "{more} {lost}");
                    for (paid, less) in paid.iter().zip(&less) {
                        prop_assert!(*less <= paid + 1e-7, "{less} {paid}");
                    }
                }
            }
        }
    }
}
