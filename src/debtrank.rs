//! The second channel: how much equity is lost because the debtors are worth less (DebtRank, Bardoscia et al., 2015).

use crate::clearing::Limits;
use crate::reconstruct::ReconstructedNetwork;
use crate::stress::{Channel, ChannelError};

#[derive(Debug)]
pub(crate) struct DebtRank {
    /// The share of its equity that each bank loses, from 0 to 1.
    pub(crate) damage: Vec<f64>,
    /// How much the damage of a bank was still changing at the end.
    pub(crate) max_residual: f64,
}

/// The damage of each bank is the one of its own loss, plus what it lent to each debtor times the damage of that debtor, over
/// its equity. This finds the smallest solution, which is where passing on every new loss ends.
///
/// The limit of 1 is on the damage and not on what was lent. A bank without equity has no damage and passes nothing on, and
/// neither does the external node.
pub(crate) fn debtrank(
    network: &ReconstructedNetwork,
    equity: &[f64],
    initial: &[f64],
    limits: Limits,
) -> Result<DebtRank, ChannelError> {
    let mut damage = initial.to_vec();
    let mut iterations = 0;
    loop {
        let mut next = initial.to_vec();
        for (debts, damage) in network.liabilities.chunks_exact(network.size).zip(&damage) {
            for ((next, debt), equity) in next.iter_mut().zip(debts).zip(equity) {
                if *equity > 0.0 {
                    *next += damage * debt / equity;
                }
            }
        }
        next.iter_mut().for_each(|damage| *damage = damage.min(1.0));
        let changes = next
            .iter()
            .zip(&damage)
            .map(|(next, now)| (next - now).abs());
        let max_residual = changes.fold(0.0, f64::max);
        if max_residual <= limits.tolerance {
            return Ok(DebtRank {
                damage,
                max_residual,
            });
        }
        if iterations == limits.max_iterations {
            return Err(ChannelError::NotConverged {
                channel: Channel::DebtRank,
                iterations,
                residual: max_residual,
            });
        }
        iterations += 1;
        damage = next;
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
            let rank = debtrank(&case.network(), &case.equity(), &initial, LIMITS).unwrap();
            assert_close(case.name, &rank.damage, &case.damage);
            assert!(rank.max_residual <= LIMITS.tolerance);
        }
    }

    #[test]
    fn ac_015_a_loss_goes_around_the_ring_more_than_once() {
        let case = case("B1");
        let rank = debtrank(
            &case.network(),
            &case.equity(),
            &case.initial_damage(),
            LIMITS,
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
            LIMITS,
        );
        assert_close("A1", &rank.unwrap().damage, &[0.8, 1.0, 1.0]);
    }

    #[test]
    fn ac_016_without_equity_nothing_is_passed_on() {
        // The second bank lent to the first, and borrowed from the third.
        let network = network(3, &[(0, 1, 1.0), (1, 2, 1.0)]);
        let damage = |equity: f64| {
            debtrank(&network, &[1.0, equity, 1.0], &[0.5, 0.0, 0.0], LIMITS)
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
            LIMITS,
        );
        assert_close("F1", &rank.unwrap().damage, &[1.0, 0.8]);
    }

    #[test]
    fn rounds_that_run_out_are_an_error() {
        let case = case("B1");
        let limits = Limits {
            max_iterations: 3,
            ..LIMITS
        };
        let rank = debtrank(
            &case.network(),
            &case.equity(),
            &case.initial_damage(),
            limits,
        );
        let ChannelError::NotConverged {
            channel,
            iterations,
            residual,
        } = rank.unwrap_err();
        assert_eq!((channel, iterations), (Channel::DebtRank, 3));
        // In the fourth round, a sixteenth of the first damage comes back.
        assert!((residual - 0.4 / 16.0).abs() < 1e-12, "{residual}");
    }
}
