//! The channel before the other two: how each bank gets the cash that it has to pay, and how far the price falls because of it.

use crate::clearing::{owed_to_others, Limits};
use crate::contracts::InstitutionMarginSnapshot;
use crate::reconstruct::{ReconstructedNetwork, MARGIN_FLOOR};
use crate::shocks::AfterShocks;
use crate::snapshot::rounding;
use crate::spec::{Shock, StressSpec};
use crate::stress::{Channel, ChannelError};

/// What decides the price of public debt. It is the same for every network.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Prices {
    /// What is left of each peso of public debt after the haircut.
    pub(crate) after_haircut: f64,
    /// How far the price falls if everything is sold.
    pub(crate) impact: f64,
    /// The public debt of every bank before any shock.
    pub(crate) securities: f64,
}

impl Prices {
    pub(crate) fn new(snapshot: &InstitutionMarginSnapshot, spec: &StressSpec) -> Self {
        let haircut = |shock: &Shock| match shock {
            Shock::SecurityHaircut { fraction, .. } => *fraction,
            _ => 0.0,
        };
        let haircuts: f64 = spec.shocks.iter().map(haircut).sum();
        let institutions = snapshot.institutions.iter();
        Self {
            after_haircut: 1.0 - haircuts.min(1.0),
            impact: spec.fall_if_everything_is_sold(snapshot),
            securities: institutions.map(|i| i.sovereign_securities).sum(),
        }
    }

    /// How far the price falls, from 0 to 1. The contract accepts an impact of 100 % that rounding took a hair above.
    fn fall(&self, sold: f64) -> f64 {
        if self.securities > 0.0 {
            (self.impact * sold / self.securities).min(1.0)
        } else {
            0.0
        }
    }
}

/// How one bank pays. The securities are at their value before the haircut.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Settled {
    /// Securities that the central bank buys.
    pub(crate) put: f64,
    /// Securities sold in the market.
    pub(crate) sold: f64,
    pub(crate) to_depositors: f64,
    pub(crate) of_the_cut: f64,
}

impl Settled {
    /// How much money is between two ways of paying. Securities that are worth nothing still count, one by one: a bank gives
    /// them up all the same.
    fn distance_to(&self, other: &Self, after_haircut: f64) -> f64 {
        let securities = (other.sold - self.sold).abs() + (other.put - self.put).abs();
        let worth = if after_haircut > 0.0 {
            after_haircut
        } else {
            1.0
        };
        securities * worth
            + (other.to_depositors - self.to_depositors).abs()
            + (other.of_the_cut - self.of_the_cut).abs()
    }
}

/// What all the banks do on one network.
#[derive(Debug)]
pub(crate) struct Liquidity {
    pub(crate) settled: Vec<Settled>,
    /// What each one collects from the debts that were cut, added up from what is paid.
    pub(crate) collected: Vec<f64>,
    /// What each one has to pay: the withdrawals and the part of its debt that was cut.
    pub(crate) demanded: Vec<f64>,
    pub(crate) fall: f64,
    /// The part of the error accepted in each bank that does not depend on it: a share of what everybody has to pay. The
    /// total of the network is no use here, because nobody may owe anything to other banks.
    floor: f64,
    /// The largest error of a bank, as a share of what it has to pay. It is never above the tolerance.
    pub(crate) max_residual: f64,
}

impl Liquidity {
    /// Whether a bank misses what it has to pay by more than the tolerance.
    pub(crate) fn is_short(&self, bank: usize, tolerance: f64) -> bool {
        let Settled {
            to_depositors,
            of_the_cut,
            ..
        } = self.settled[bank];
        let missing = self.demanded[bank] - to_depositors - of_the_cut;
        missing > tolerance * self.demanded[bank] + self.floor
    }
}

/// The sales, the price and what is paid of the cut, that hold for every bank at once.
///
/// It starts with nothing sold and everything paid. Each round sells the same or more and pays the same or less, so if there
/// is more than one solution it goes to the one with the fewest sales and the most payments.
///
/// It stops with each bank missing its own equation by a share `tolerance` of what it has to pay at most. The answer is not
/// always that close: if a little more to pay would sink the price, it may stop just before that.
pub(crate) fn liquidity(
    network: &ReconstructedNetwork,
    banks: &[AfterShocks],
    prices: &Prices,
    limits: Limits,
) -> Result<Liquidity, ChannelError> {
    let owed = owed_to_others(network);
    let cuts: Vec<f64> = banks.iter().zip(&owed).map(|(b, o)| b.cut * o).collect();
    let demanded: Vec<f64> = banks
        .iter()
        .zip(&cuts)
        .map(|(bank, cut)| bank.withdrawn_pesos + bank.withdrawn_dollars + cut)
        .collect();
    let mut settled: Vec<Settled> = banks
        .iter()
        .zip(&cuts)
        .map(|(bank, cut)| Settled {
            to_depositors: bank.withdrawn_pesos + bank.withdrawn_dollars,
            of_the_cut: *cut,
            ..Settled::default()
        })
        .collect();
    let floor = MARGIN_FLOOR * demanded.iter().sum::<f64>();
    let mut iterations = 0;
    loop {
        let fall = prices.fall(settled.iter().map(|bank| bank.sold).sum());
        let collected = collect(network, &owed, &settled);
        let mut next = settled.clone();
        let (mut max_residual, mut is_met) = (0.0_f64, true);
        for (i, bank) in banks.iter().enumerate() {
            let now = settled[i];
            let then = settle(bank, prices.after_haircut, fall, collected[i], cuts[i]);
            let error = now.distance_to(&then, prices.after_haircut);
            // A bank that is close enough stays where it is. If it moved while others settle, how long they take would
            // decide what it pays, even if they have nothing to do with it.
            if error > limits.tolerance * demanded[i] + floor {
                is_met = false;
                next[i] = then;
            }
            // Over the smallest amount that counts, if the bank has to pay less than that.
            let amount = demanded[i] + floor / limits.tolerance;
            if amount > 0.0 {
                max_residual = max_residual.max(error / amount);
            }
        }
        if is_met {
            return Ok(Liquidity {
                settled,
                collected,
                demanded,
                fall,
                floor,
                max_residual,
            });
        }
        if iterations == limits.max_iterations {
            return Err(ChannelError::NotConverged {
                channel: Channel::Liquidity,
                iterations,
                residual: max_residual,
            });
        }
        iterations += 1;
        settled = next;
    }
}

/// Each creditor gets its part of what its debtor pays, the external node included. The debts of that node are not cut.
fn collect(network: &ReconstructedNetwork, owed: &[f64], settled: &[Settled]) -> Vec<f64> {
    let mut collected = vec![0.0; network.size];
    let rows = network.liabilities.chunks_exact(network.size);
    for ((row, owed), bank) in rows.zip(owed).zip(settled) {
        if bank.of_the_cut > 0.0 {
            let share = bank.of_the_cut / owed;
            for (sum, debt) in collected.iter_mut().zip(row) {
                *sum += share * debt;
            }
        }
    }
    collected
}

/// What one bank gives up and pays, if the price falls this much and it collects this. Deposits in pesos are paid first, then
/// the ones in dollars, and then the cut.
fn settle(bank: &AfterShocks, after_haircut: f64, fall: f64, collected: f64, cut: f64) -> Settled {
    let mut holdings = Holdings {
        securities: bank.securities,
        puts: bank.puts,
        after_haircut,
        price: after_haircut * (1.0 - fall),
        nothing: rounding(bank.size + collected + cut),
        settled: Settled::default(),
    };
    let (mut pesos, mut dollars) = (bank.pesos, bank.dollars);

    let mut missing_pesos = bank.withdrawn_pesos;
    spend(&mut pesos, &mut missing_pesos);
    holdings.use_puts(&mut missing_pesos);
    // The puts go before what the bank collects, which it does not have yet. The other way around, collecting less could mean
    // selling less, and the rounds of `liquidity` would go back.
    pesos += collected;
    spend(&mut pesos, &mut missing_pesos);
    holdings.sell(&mut missing_pesos);

    let mut missing_dollars = bank.withdrawn_dollars;
    spend(&mut dollars, &mut missing_dollars);
    holdings.sell(&mut missing_dollars);

    let mut missing_cut = cut;
    spend(&mut pesos, &mut missing_cut);
    holdings.use_puts(&mut missing_cut);
    holdings.sell(&mut missing_cut);

    Settled {
        to_depositors: (bank.withdrawn_pesos - missing_pesos)
            + (bank.withdrawn_dollars - missing_dollars),
        of_the_cut: cut - missing_cut,
        ..holdings.settled
    }
}

/// Pays what it can. One of the two ends at exactly 0.
fn spend(cash: &mut f64, missing: &mut f64) {
    let paid = cash.min(*missing);
    *cash -= paid;
    *missing -= paid;
}

/// The public debt that a bank still has while it pays.
struct Holdings {
    securities: f64,
    puts: f64,
    after_haircut: f64,
    price: f64,
    /// A shortage up to this is only rounding, and nothing is sold for it. A tiny sale is not harmless: the network can make it
    /// grow, and if the price is 0 everything goes.
    nothing: f64,
    settled: Settled,
}

impl Holdings {
    /// The central bank pays the price after the haircut, and only pesos.
    fn use_puts(&mut self, missing: &mut f64) {
        let most = self.puts.min(self.securities);
        let given = self.raise(missing, self.after_haircut, most);
        self.puts -= given;
        self.securities -= given;
        self.settled.put += given;
    }

    fn sell(&mut self, missing: &mut f64) {
        let given = self.raise(missing, self.price, self.securities);
        self.securities -= given;
        self.settled.sold += given;
    }

    /// Gives up securities for what is missing, and says how many. If they are not worth enough, all of them, even for nothing.
    fn raise(&self, missing: &mut f64, price: f64, securities: f64) -> f64 {
        if *missing <= self.nothing {
            *missing = 0.0;
            return 0.0;
        }
        if *missing < price * securities {
            let given = (*missing / price).min(securities);
            *missing = 0.0;
            given
        } else {
            *missing -= price * securities;
            securities
        }
    }
}

/// Another solution, if there is one: the rounds from everything sold and nothing paid. `None` if they do not settle.
#[cfg(test)]
pub(crate) fn from_the_other_end(
    network: &ReconstructedNetwork,
    banks: &[AfterShocks],
    prices: &Prices,
    rounds: usize,
) -> Option<Vec<Settled>> {
    let owed = owed_to_others(network);
    let mut settled: Vec<Settled> = banks
        .iter()
        .map(|bank| Settled {
            sold: bank.securities,
            ..Settled::default()
        })
        .collect();
    for _ in 0..rounds {
        let fall = prices.fall(settled.iter().map(|bank| bank.sold).sum());
        let collected = collect(network, &owed, &settled);
        let next: Vec<Settled> = (0..banks.len())
            .map(|i| {
                let cut = banks[i].cut * owed[i];
                settle(&banks[i], prices.after_haircut, fall, collected[i], cut)
            })
            .collect();
        let moved = settled.iter().zip(&next);
        let moved: f64 = moved
            .map(|(now, next)| {
                (now.sold - next.sold).abs() + (now.of_the_cut - next.of_the_cut).abs()
            })
            .sum();
        settled = next;
        if moved <= 1e-12 {
            return Some(settled);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand_solved::{
        assert_close, liquidity_case, liquidity_cases, network, LiquidityCase, LIMITS,
    };
    use crate::shocks::after_shocks;
    use crate::spec::PriceImpact;

    fn after(case: &LiquidityCase) -> Vec<AfterShocks> {
        after_shocks(&case.snapshot(), &case.shocks, case.uses_puts)
    }

    fn solve_within(case: &LiquidityCase, limits: Limits) -> Result<Liquidity, ChannelError> {
        let prices = Prices::new(&case.snapshot(), &case.spec());
        liquidity(&case.network(), &after(case), &prices, limits)
    }

    fn solve(case: &LiquidityCase) -> Liquidity {
        solve_within(case, LIMITS).unwrap()
    }

    /// The first bank of a case at its own price, collecting this and with this much cut.
    fn first_bank(case: &LiquidityCase, collected: f64, cut: f64) -> Settled {
        let prices = Prices::new(&case.snapshot(), &case.spec());
        settle(
            &after(case)[0],
            prices.after_haircut,
            case.fall,
            collected,
            cut,
        )
    }

    fn is_close(value: f64, expected: f64) -> bool {
        (value - expected).abs() <= 1e-9
    }

    // ---- One bank at a price

    #[test]
    fn ac_005_dollars_do_not_pay_pesos() {
        // It has 14 dollars left, and sells what is worth 18 pesos.
        let m = first_bank(&liquidity_case("G1"), 0.0, 0.0);
        assert!(
            is_close(m.sold, 20.0) && is_close(m.to_depositors, 39.0),
            "{m:?}"
        );
    }

    #[test]
    fn ac_005_pesos_go_first() {
        let case = liquidity_case("G3");
        // The 40 raise 32: 18 for the pesos, and 14 of the 20 dollars that are missing.
        let m = first_bank(&case, 0.0, 0.0);
        assert!(m.sold == 40.0 && is_close(m.to_depositors, 54.0), "{m:?}");
        // With puts for everything that is missing in pesos, 18 go to them and 22 raise 17.6 dollars.
        let mut bank = after(&case).remove(0);
        bank.puts = 40.0;
        let m = settle(&bank, 1.0, 0.2, 0.0, 0.0);
        assert_eq!((m.put, m.sold), (18.0, 22.0));
        assert!(is_close(m.to_depositors, 57.6), "{m:?}");
    }

    #[test]
    fn ac_006_a_put_pays_the_price_after_the_haircut() {
        let m = first_bank(&liquidity_case("H1"), 0.0, 0.0);
        assert!(m.put == 10.0 && is_close(m.sold, 20.0), "{m:?}");
        // 10 at 3/4 are the 7.5 pesos that are missing. The puts that are left give no dollars.
        let m = first_bank(&liquidity_case("H2"), 0.0, 0.0);
        assert!(m.put == 10.0 && is_close(m.sold, 20.0), "{m:?}");
        assert!(is_close(m.to_depositors, 30.0), "{m:?}");
    }

    #[test]
    fn ac_006_without_puts_everything_is_sold() {
        let case = LiquidityCase {
            uses_puts: false,
            ..liquidity_case("H1")
        };
        let m = first_bank(&case, 0.0, 0.0);
        // 28 at 9/10.
        assert!(m.put == 0.0 && is_close(m.sold, 28.0 / 0.9), "{m:?}");
    }

    #[test]
    fn ac_006_the_puts_that_are_left_pay_the_cut() {
        let mut bank = after(&liquidity_case("H2")).remove(0);
        bank.withdrawn_dollars = 0.0;
        // 7.5 for the withdrawal, 15 for the cut with the puts that are left, and the other 4.5 in the market.
        let m = settle(&bank, 0.75, 0.2, 0.0, 19.5);
        assert!(is_close(m.put, 30.0) && is_close(m.sold, 7.5), "{m:?}");
        assert_eq!(m.of_the_cut, 19.5);
    }

    #[test]
    fn ac_007_the_put_goes_before_what_was_collected() {
        let case = liquidity_case("H3");
        let bank = &after(&case)[1];
        let m = settle(bank, 1.0, 0.1, 10.0, 0.0);
        assert_eq!((m.put, m.sold, m.to_depositors), (10.0, 0.0, 10.0));
        // What it collects is used before selling.
        let more = AfterShocks {
            withdrawn_pesos: 15.0,
            ..bank.clone()
        };
        let m = settle(&more, 1.0, 0.1, 5.0, 0.0);
        assert_eq!((m.put, m.sold, m.to_depositors), (10.0, 0.0, 15.0));
        // And what is left of it pays the cut.
        let m = settle(bank, 1.0, 0.1, 10.0, 10.0);
        assert_eq!((m.put, m.sold, m.of_the_cut), (10.0, 0.0, 10.0));
    }

    #[test]
    fn ac_008_deposits_go_before_the_cut() {
        let x = first_bank(&liquidity_case("I3"), 0.0, 5.0);
        // Its 5 dollars are of no use.
        assert_eq!((x.to_depositors, x.of_the_cut), (10.0, 2.0));
    }

    #[test]
    fn ac_009_just_enough_sells_nothing() {
        let bank = AfterShocks {
            pesos: 10.0,
            dollars: 4.0,
            withdrawn_pesos: 8.0,
            withdrawn_dollars: 4.0,
            securities: 100.0,
            ..AfterShocks::default()
        };
        let exact = settle(&bank, 1.0, 0.5, 1.0, 3.0);
        assert_eq!((exact.sold, exact.of_the_cut), (0.0, 3.0));
        // One more, at a price of 1/2.
        assert_eq!(settle(&bank, 1.0, 0.5, 1.0, 4.0).sold, 2.0);
        for (pesos, dollars) in [(9.0, 4.0), (10.0, 3.0)] {
            let less = AfterShocks {
                pesos,
                dollars,
                ..bank.clone()
            };
            assert_eq!(settle(&less, 1.0, 0.5, 1.0, 3.0).sold, 2.0);
        }
        // Everything that it has is exactly enough.
        let all = AfterShocks {
            withdrawn_pesos: 60.0,
            ..bank
        };
        let all = settle(&all, 1.0, 0.5, 0.0, 0.0);
        assert_eq!((all.sold, all.to_depositors), (100.0, 64.0));
    }

    #[test]
    fn ec_001_without_securities_it_is_short() {
        let mut case = liquidity_case("G1");
        for bank in &mut case.institutions {
            bank.sovereign_securities = 0.0;
        }
        let solved = solve(&case);
        assert_eq!((solved.fall, solved.settled[0].sold), (0.0, 0.0));
        // 12 of the 30 pesos, and the 9 dollars.
        assert!(is_close(solved.settled[0].to_depositors, 21.0));
        assert!(solved.is_short(0, 1e-9) && !solved.is_short(1, 1e-9));
    }

    #[test]
    fn ec_005_a_price_of_zero_gives_nothing() {
        let bank = AfterShocks {
            withdrawn_pesos: 1.0,
            securities: 100.0,
            puts: 30.0,
            ..AfterShocks::default()
        };
        let m = settle(&bank, 0.0, 0.0, 0.0, 0.0);
        assert_eq!((m.put, m.sold, m.to_depositors), (30.0, 70.0, 0.0));
    }

    // ---- Every bank at once

    #[test]
    fn ac_010_the_price_of_each_case() {
        for case in liquidity_cases() {
            let solved = solve(&case);
            let each =
                |of: fn(&Settled) -> f64| -> Vec<f64> { solved.settled.iter().map(of).collect() };
            assert_close(case.name, &each(|bank| bank.sold), &case.sold);
            assert_close(case.name, &each(|bank| bank.put), &case.put);
            assert_close(case.name, &each(|bank| bank.of_the_cut), &case.of_the_cut);
            assert_close(case.name, &[solved.fall], &[case.fall]);
            let short = (0..case.sold.len()).filter(|bank| solved.is_short(*bank, 1e-9));
            assert_eq!(short.count(), case.short, "{}", case.name);
        }
    }

    #[test]
    fn ac_011_each_creditor_collects_its_part() {
        // A gets the 10 of T and the 5 of U, and C the 33 of A.
        let solved = solve(&liquidity_case("I1"));
        assert_close("I1", &solved.collected, &[0.0, 0.0, 15.0, 33.0, 0.0]);
        // Half of what the first one owes, and it can pay 3 of those 6.
        let mut case = liquidity_case("I3");
        case.institutions.push(case.institutions[1].clone());
        case.debts = vec![(0, 1, 4.0), (0, 2, 8.0)];
        case.institutions[0].external_deposits = 60.0;
        let Shock::InterbankFundingCut { fraction, .. } = &mut case.shocks[0] else {
            panic!("{:?}", case.shocks)
        };
        *fraction = 0.5;
        case.institutions[0].liquid_assets = 20.0;
        case.institutions[0].external_assets = 68.0;
        let solved = solve(&case);
        // 15 pesos, and 12 leave.
        assert_close("half", &[solved.settled[0].of_the_cut], &[3.0]);
        assert_close("half", &solved.collected, &[0.0, 1.0, 2.0, 0.0]);
        assert_eq!(solved.demanded, [18.0, 0.0, 0.0]);
    }

    #[test]
    fn ac_011_a_ring_without_cash_pays_everything() {
        let solved = solve(&liquidity_case("I2"));
        assert!(solved.settled.iter().all(|bank| bank.of_the_cut == 10.0));
        assert_eq!(solved.max_residual, 0.0);
    }

    #[test]
    fn ac_012_the_one_with_fewer_sales() {
        // Selling 70 raises 21 too.
        let case = liquidity_case("J1");
        let at_70 = settle(&after(&case)[0], 1.0, 0.7, 0.0, 0.0);
        assert!(is_close(at_70.sold, 70.0), "{at_70:?}");
        assert!(is_close(solve(&case).settled[0].sold, 30.0));
    }

    #[test]
    fn ac_012_everything_is_sold_for_nothing() {
        let solved = solve(&liquidity_case("J2"));
        assert_eq!((solved.fall, solved.settled[0].sold), (1.0, 100.0));
        assert_eq!(solved.settled[0].to_depositors, 0.0);
    }

    #[test]
    fn ac_013_the_impact_per_dollar_is_the_same() {
        // 100 securities of 1,000 pesos are 100 dollars.
        let mut case = liquidity_case("D2");
        assert_eq!(case.snapshot().amount_unit, 1_000);
        case.impact = PriceImpact::PerUsdSold {
            per_usd_sold: 0.005,
            exchange_rate: 1_000.0,
        };
        let solved = solve(&case);
        assert_close("D2", &[solved.settled[0].sold, solved.fall], &[20.0, 0.1]);
    }

    #[test]
    fn ac_014_short_by_the_allowance_is_not_short() {
        // 2^-20 of the 16 that leave is 2^-16, and the floor adds 1.6e-11.
        let tolerance = 2.0_f64.powi(-20);
        let allowance = 2.0_f64.powi(-16);
        for (missing, is_short) in [(allowance, false), (allowance * (1.0 + 1e-5), true)] {
            let bank = AfterShocks {
                withdrawn_pesos: 16.0,
                pesos: 16.0 - missing,
                ..AfterShocks::default()
            };
            let prices = Prices {
                after_haircut: 1.0,
                impact: 0.5,
                securities: 0.0,
            };
            let banks = [bank, AfterShocks::default()];
            let solved = liquidity(&network(2, &[]), &banks, &prices, LIMITS).unwrap();
            assert_eq!(solved.is_short(0, tolerance), is_short, "{missing}");
            assert!(!solved.is_short(1, tolerance));
        }
    }

    #[test]
    fn ac_014_the_floor_is_a_share_of_what_everybody_pays() {
        // The second one has to pay 10^12, so the floor is 1.
        let bank = |withdrawn_pesos: f64, pesos: f64| AfterShocks {
            withdrawn_pesos,
            pesos,
            ..AfterShocks::default()
        };
        let prices = Prices {
            after_haircut: 1.0,
            impact: 0.5,
            securities: 0.0,
        };
        for (missing, is_short) in [(0.9, false), (1.1, true)] {
            let banks = [bank(4.0, 4.0 - missing), bank(1e12, 1e12)];
            let solved = liquidity(&network(2, &[]), &banks, &prices, LIMITS).unwrap();
            assert_eq!(solved.is_short(0, 1e-9), is_short, "{missing}");
        }
    }

    #[test]
    fn ac_014_rounds_that_run_out_are_an_error() {
        let limits = Limits {
            max_iterations: 2,
            ..LIMITS
        };
        let ChannelError::NotConverged {
            channel,
            iterations,
            residual,
        } = solve_within(&liquidity_case("D1"), limits).unwrap_err();
        assert_eq!((channel, iterations), (Channel::Liquidity, 2));
        assert!(residual > 0.0 && residual < 0.1, "{residual}");
        let error = solve_within(&liquidity_case("D1"), limits).unwrap_err();
        assert!(error
            .to_string()
            .starts_with("the liquidity did not settle after 2"));
    }

    #[test]
    fn ec_003_nobody_borrowed() {
        let mut case = liquidity_case("G1");
        case.shocks.push(liquidity_case("I2").shocks[0].clone());
        let solved = solve(&case);
        assert!(is_close(solved.settled[0].sold, 20.0));
        assert_eq!(solved.collected, [0.0; 3]);
    }

    #[test]
    fn ec_004_without_impact_nobody_loses() {
        let case = LiquidityCase {
            impact: PriceImpact::PerFractionSold(0.0),
            ..liquidity_case("D1")
        };
        let solved = solve(&case);
        assert_eq!((solved.fall, solved.settled[0].sold), (0.0, 18.0));
    }

    #[test]
    fn ec_006_the_external_node_collects_and_is_not_cut() {
        // X owes 5 to the external node, and pays 2 of them.
        let lent = LiquidityCase {
            debts: vec![(0, 2, 5.0)],
            ..liquidity_case("I3")
        };
        assert_eq!(solve(&lent).collected, [0.0, 0.0, 2.0]);
        // The external node owes 5 to X, and nothing is asked of it.
        let borrowed = LiquidityCase {
            debts: vec![(2, 0, 5.0)],
            ..liquidity_case("I3")
        };
        let solved = solve(&borrowed);
        assert_eq!(solved.collected, [0.0; 3]);
        assert_eq!(solved.demanded, [10.0, 0.0]);
    }

    #[test]
    fn ec_008_only_borrowers_are_cut() {
        // A borrowed 33 and lent 20. Only what it borrowed is cut.
        let mut case = liquidity_case("I1");
        case.shocks = vec![Shock::InterbankFundingCut {
            target: crate::spec::Target::Institution("2".into()),
            fraction: 1.0,
        }];
        let solved = solve(&case);
        assert_eq!(solved.demanded, [0.0, 0.0, 33.0, 0.0]);
        assert_eq!(solved.collected[2], 0.0);
    }

    // ---- What the review found

    /// Banks without securities that have this many pesos, and what each one has to pay them for.
    fn bank(pesos: f64, withdrawn_pesos: f64) -> AfterShocks {
        AfterShocks {
            pesos,
            withdrawn_pesos,
            cut: 1.0,
            ..AfterShocks::default()
        }
    }

    const NOTHING_TO_SELL: Prices = Prices {
        after_haircut: 1.0,
        impact: 0.0,
        securities: 0.0,
    };

    fn within(tolerance: f64) -> Limits {
        Limits {
            tolerance,
            ..LIMITS
        }
    }

    #[test]
    fn what_is_returned_is_what_was_checked() {
        // A owes a million to B and 10,000 to the external node, and B owes 1 to A. Nobody has cash, so in the end nobody pays.
        let network = network(2, &[(0, 1, 1e6), (0, 2, 1e4), (1, 0, 1.0)]);
        let banks = [bank(0.0, 0.0), bank(0.0, 0.0)];
        for tolerance in [1e-6, 1e-9] {
            let solved = liquidity(&network, &banks, &NOTHING_TO_SELL, within(tolerance)).unwrap();
            for (i, settled) in solved.settled.iter().enumerate() {
                let next = settle(
                    &banks[i],
                    1.0,
                    solved.fall,
                    solved.collected[i],
                    solved.demanded[i],
                );
                let error = (settled.of_the_cut - next.of_the_cut).abs();
                let allowance = tolerance * solved.demanded[i] + solved.floor;
                assert!(error <= allowance, "{tolerance}: {settled:?}, {next:?}");
            }
            assert!(solved.max_residual <= tolerance);
        }
    }

    #[test]
    fn a_bank_that_is_close_enough_does_not_move_while_others_settle() {
        // Two pairs that have nothing to do with each other. The first one is short of less than the tolerance.
        let network = network(4, &[(0, 1, 1e3), (1, 0, 1e3), (2, 3, 1e3), (3, 2, 1e3)]);
        for missing in [0.0, 0.2, 2.0] {
            let banks = [
                bank(9.9995, 10.0),
                bank(10.0001, 10.0),
                bank(10.0 - missing, 10.0),
                bank(10.0, 10.0),
            ];
            // The second pair needs a round for each 0.2 of its 2,000.
            let limits = Limits {
                max_iterations: 100_000,
                ..within(1e-6)
            };
            let solved = liquidity(&network, &banks, &NOTHING_TO_SELL, limits).unwrap();
            assert_eq!(solved.settled[0].of_the_cut, 1e3, "{missing}");
            assert_eq!(solved.settled[1].of_the_cut, 1e3, "{missing}");
            assert!(
                !solved.is_short(0, 1e-6) && !solved.is_short(1, 1e-6),
                "{missing}"
            );
            assert_eq!(solved.is_short(2, 1e-6), missing > 0.0);
        }
    }

    #[test]
    fn ac_009_rounding_does_not_make_a_bank_sell() {
        // 0.7 and 0.2 that are freed do not add up to 0.9 in binary. With a price of 0 it would sell everything.
        for (pesos, after_haircut) in [(0.7 + 0.2, 1.0), (0.7 + 0.2, 0.0)] {
            assert!(pesos < 0.9);
            let bank = AfterShocks {
                securities: 10.0,
                puts: 5.0,
                size: 0.9,
                ..bank(pesos, 0.9)
            };
            let settled = settle(&bank, after_haircut, 0.0, 0.0, 0.0);
            assert_eq!((settled.sold, settled.put), (0.0, 0.0));
            assert_eq!(settled.to_depositors, 0.9);
            // The amounts that the pesos come from may be much larger than them.
            let bank = AfterShocks {
                size: 1e9,
                pesos: 0.9 - 1e-7,
                ..bank
            };
            assert_eq!(settle(&bank, after_haircut, 0.0, 0.0, 0.0).sold, 0.0);
        }
    }

    #[test]
    fn the_floor_is_a_share_of_what_everybody_pays_also_to_stop() {
        // The first one sells everything in the end. The second one pays 10^14 with its cash, so what the first one does is
        // too little to count, and the residual says so.
        let seller = AfterShocks {
            securities: 2.0,
            ..bank(0.0, 1.0)
        };
        let prices = Prices {
            after_haircut: 1.0,
            impact: 0.6,
            securities: 2.0,
        };
        let solve = |large: f64| {
            let banks = [seller.clone(), bank(large, large)];
            liquidity(&network(2, &[]), &banks, &prices, within(1e-9)).unwrap()
        };
        assert_eq!(solve(0.0).settled[0].sold, 2.0);
        let solved = solve(1e14);
        assert!(solved.settled[0].sold < 2.0, "{:?}", solved.settled);
        assert!(solved.max_residual <= 1e-9, "{}", solved.max_residual);
    }

    #[test]
    fn the_price_does_not_go_below_zero() {
        // The contract accepts an impact a hair above 100 %.
        let prices = Prices {
            after_haircut: 1.0,
            impact: 1.0 + f64::EPSILON,
            securities: 100.0,
        };
        assert_eq!(prices.fall(100.0), 1.0);
        assert_eq!(prices.fall(50.0), 0.5 * (1.0 + f64::EPSILON));
    }

    #[test]
    fn ac_006_the_puts_are_used_also_when_they_give_nothing() {
        // H3 with a haircut of 100 %. What M collects is enough for its withdrawal, and its puts go first all the same.
        let mut case = liquidity_case("H3");
        case.shocks.push(Shock::SecurityHaircut {
            fraction: 1.0,
            include_public_sector_loans: false,
        });
        let m = solve(&case).settled[1];
        assert_eq!((m.put, m.sold, m.to_depositors), (10.0, 0.0, 10.0));
    }

    #[test]
    fn ac_008_dollars_go_before_the_cut() {
        let bank = AfterShocks {
            withdrawn_dollars: 20.0,
            securities: 40.0,
            ..AfterShocks::default()
        };
        let settled = settle(&bank, 1.0, 0.0, 0.0, 30.0);
        assert_eq!((settled.to_depositors, settled.of_the_cut), (20.0, 20.0));
    }

    #[test]
    fn ac_009_what_is_only_rounding_depends_on_what_is_collected_and_cut_too() {
        // It is short of a ten-millionth, and collects and owes a billion.
        let bank = AfterShocks {
            securities: 10.0,
            ..AfterShocks::default()
        };
        let sold = |collected: f64, cut: f64| settle(&bank, 1.0, 0.0, collected, cut).sold;
        assert_eq!(sold(1e9 - 1e-7, 1e9), 0.0);
        assert!(sold(1e9 - 1e-3, 1e9) > 0.0);
    }

    #[test]
    fn what_each_bank_has_to_pay() {
        // 30 pesos and 9 dollars.
        assert_close("G1", &solve(&liquidity_case("G1")).demanded, &[39.0, 0.0]);
        assert_close("I3", &solve(&liquidity_case("I3")).demanded, &[15.0, 0.0]);
    }

    #[test]
    fn the_distance_is_in_money() {
        let pays = |sold: f64, put: f64, to_depositors: f64, of_the_cut: f64| Settled {
            put,
            sold,
            to_depositors,
            of_the_cut,
        };
        let from = pays(1.0, 2.0, 30.0, 40.0);
        let to = pays(5.0, 10.0, 14.0, 8.0);
        // 12 securities, and 48 of money.
        for (after_haircut, distance) in [(1.0, 60.0), (0.25, 51.0), (0.0, 60.0)] {
            assert_eq!(from.distance_to(&to, after_haircut), distance);
            assert_eq!(to.distance_to(&from, after_haircut), distance);
        }
    }
}
