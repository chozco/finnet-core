//! The second channel: how much equity is lost because the debtors are worth less (DebtRank, Bardoscia et al., 2015).

use crate::reconstruction::ReconstructedNetwork;
use crate::stress::{Channel, ChannelError};

#[derive(Debug)]
pub(crate) struct DebtRank {
    /// The share of its equity that each bank loses, from 0 to 1.
    pub(crate) damage: Vec<f64>,
    /// How much the damage of a bank was still changing at the end.
    pub(crate) max_residual: f64,
}

/// A smaller change is only rounding. The tolerance of the run is not enough here: if two banks lent each other more than their
/// equity, a loss grows each time that it goes around, and one that starts below the tolerance ends up taking everything.
const ROUNDING: f64 = 1e-15;

/// The damage of each bank is the one of its own loss, plus what it lent to each debtor times the damage of that debtor, over
/// its equity. This finds the smallest solution, which is where passing on every new loss ends.
///
/// The limit of 1 is on the damage and not on what was lent. A bank without equity has no damage and passes nothing on, and
/// neither does the external node.
pub(crate) fn debtrank(
    network: &ReconstructedNetwork,
    equity: &[f64],
    initial: &[f64],
    max_iterations: usize,
) -> Result<DebtRank, ChannelError> {
    let mut damage = initial.to_vec();
    let mut iterations = 0;
    loop {
        let mut max_residual = 0.0_f64;
        for creditor in (0..equity.len()).filter(|bank| equity[*bank] > 0.0) {
            let lent = network.liabilities[creditor..].iter().step_by(network.size);
            let lost: f64 = damage
                .iter()
                .zip(lent)
                .map(|(damage, debt)| damage * debt)
                .sum();
            let next = (initial[creditor] + lost / equity[creditor]).min(1.0);
            max_residual = max_residual.max((next - damage[creditor]).abs());
            // The banks that come after already see it, which takes about half the rounds.
            damage[creditor] = next;
        }
        if max_residual <= ROUNDING {
            return Ok(DebtRank {
                damage,
                max_residual,
            });
        }
        if iterations == max_iterations {
            return Err(ChannelError::NotConverged {
                channel: Channel::DebtRank,
                iterations,
                residual: max_residual,
            });
        }
        iterations += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand_solved::{assert_close, case, cases, network, LIMITS};

    #[test]
    fn ac_015_the_damage_of_each_case() {
        for case in cases() {
            let initial = case.initial_damage();
            let rank = debtrank(
                &case.network(),
                &case.equity(),
                &initial,
                LIMITS.max_iterations,
            )
            .unwrap();
            assert_close(case.name, &rank.damage, &case.damage);
            assert!(rank.max_residual <= ROUNDING);
        }
    }

    #[test]
    fn ac_015_a_loss_goes_around_the_ring_more_than_once() {
        let case = case("B1");
        let rank = debtrank(
            &case.network(),
            &case.equity(),
            &case.initial_damage(),
            LIMITS.max_iterations,
        );
        let first = rank.unwrap().damage[0];
        assert!(
            (first - 32.0 / 75.0).abs() < 1e-9,
            "{first}, and 17/40 if it went around once"
        );
    }

    #[test]
    fn ac_015_the_exposure_is_not_capped() {
        // B2 lent 20 with an equity of 7. Capped at 1, its damage would be the 4/5 of B1.
        let case = case("A1");
        let rank = debtrank(
            &case.network(),
            &case.equity(),
            &case.initial_damage(),
            LIMITS.max_iterations,
        );
        assert_close("A1", &rank.unwrap().damage, &[0.8, 1.0, 1.0]);
    }

    #[test]
    fn ac_016_without_equity_nothing_is_passed_on() {
        // The second bank lent to the first, and borrowed from the third.
        let network = network(3, &[(0, 1, 1.0), (1, 2, 1.0)]);
        let damage = |equity: f64| {
            debtrank(
                &network,
                &[1.0, equity, 1.0],
                &[0.5, 0.0, 0.0],
                LIMITS.max_iterations,
            )
            .unwrap()
            .damage
        };
        assert_eq!(damage(0.0), [0.5, 0.0, 0.0]);
        assert_eq!(damage(-1.0), [0.5, 0.0, 0.0]);
        assert_eq!(damage(f64::MIN_POSITIVE), [0.5, 1.0, 1.0]);
    }

    #[test]
    fn the_external_node_passes_nothing_on() {
        // G lent 6 to the external node and 4 to H, and only H is damaged.
        let case = case("F1");
        let rank = debtrank(
            &case.network(),
            &case.equity(),
            &case.initial_damage(),
            LIMITS.max_iterations,
        );
        assert_close("F1", &rank.unwrap().damage, &[1.0, 0.8]);
    }

    #[test]
    fn rounds_that_run_out_are_an_error() {
        let case = case("B1");
        let rank = debtrank(&case.network(), &case.equity(), &case.initial_damage(), 1);
        let ChannelError::NotConverged {
            channel,
            iterations,
            residual,
        } = rank.unwrap_err();
        assert_eq!((channel, iterations), (Channel::DebtRank, 1));
        // The first damage goes around the whole ring in a round, and in the second a sixteenth of it comes back.
        assert!((residual - 0.4 / 16.0).abs() < 1e-12, "{residual}");
    }

    #[test]
    fn a_loss_that_grows_is_followed_to_the_end() {
        // G and H lent each other three times their equity, so each time around the loss is nine times larger. It starts in a
        // ten-millionth of it.
        let equity = [1.0, 1e7, 1e7];
        let network = network(3, &[(0, 1, 1.0), (1, 2, 3e7), (2, 1, 3e7)]);
        let rank = debtrank(&network, &equity, &[1.0, 0.0, 0.0], 100).unwrap();
        assert_eq!(rank.damage, [1.0; 3]);
        // Lending each other half of it, almost nothing is lost.
        let network = self::network(3, &[(0, 1, 1.0), (1, 2, 5e6), (2, 1, 5e6)]);
        let rank = debtrank(&network, &equity, &[1.0, 0.0, 0.0], 100).unwrap();
        assert_close("half", &rank.damage, &[1.0, 1e-7 / 0.75, 0.5e-7 / 0.75]);
        assert!(
            (rank.damage[1] - 1e-7 / 0.75).abs() < 1e-15,
            "{:?}",
            rank.damage
        );
    }
}
