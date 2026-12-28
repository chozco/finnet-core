//! The first channel: what each bank ends up paying (Eisenberg and Noe, 2001).

use crate::contract::LiabilitiesRank;
use crate::reconstruction::{ReconstructedNetwork, MARGIN_FLOOR};
use crate::stress::{Channel, ChannelError};

/// What a bank has and owes outside the interbank market, one of each per bank.
pub(crate) struct Books<'a> {
    pub(crate) assets: &'a [f64],
    pub(crate) deposits: &'a [f64],
    pub(crate) other_liabilities: &'a [f64],
    pub(crate) rank: LiabilitiesRank,
}

/// When a calculation stops: with each bank missing its own equation by a share `tolerance` of its amount at most, or after
/// `max_iterations`. It does not promise that the exact answer is that close.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) tolerance: f64,
    pub(crate) max_iterations: usize,
}

#[derive(Debug)]
pub(crate) struct Clearing {
    /// The share of its interbank debt that each node pays. The external node, the last one, always pays everything.
    pub(crate) paid_share: Vec<f64>,
    /// What each node collects from the others.
    pub(crate) collected: Vec<f64>,
    /// The largest error of a bank, as a share of what it shares out.
    pub(crate) max_residual: f64,
}

/// The payments when every bank pays what it can: deposits first, and then its debts in proportion.
///
/// It starts from full payment and a bank only goes down. If there is more than one solution, that gives the one where the most is
/// paid.
pub(crate) fn clear(
    network: &ReconstructedNetwork,
    books: &Books,
    limits: Limits,
) -> Result<Clearing, ChannelError> {
    let floor = MARGIN_FLOOR * network.report.total;
    let owed = owed_to_others(network);
    let banks = network.external_index();
    let (first, shared): (Vec<f64>, Vec<f64>) = (0..banks)
        .map(|i| match books.rank {
            LiabilitiesRank::PariPassu => (books.deposits[i], owed[i] + books.other_liabilities[i]),
            LiabilitiesRank::Senior => (books.deposits[i] + books.other_liabilities[i], owed[i]),
        })
        .unzip();
    let mut paid_share = vec![1.0; network.size];
    let mut iterations = 0;
    loop {
        let collected = collect(network, &paid_share);
        let mut next = paid_share.clone();
        let (mut max_residual, mut is_met) = (0.0_f64, true);
        for i in (0..banks).filter(|i| shared[*i] > 0.0) {
            let left = books.assets[i] + collected[i] - first[i];
            let payable = (left / shared[i]).max(0.0);
            let error = paid_share[i] - payable;
            // A bank that is close enough stays where it is. If it moved while others settle, how long they take would
            // decide what it pays, even if they have nothing to do with it.
            if error * shared[i] > limits.tolerance * shared[i] + floor {
                is_met = false;
                next[i] = payable;
            }
            max_residual = max_residual.max(error);
        }
        if is_met {
            return Ok(Clearing {
                paid_share,
                collected,
                max_residual,
            });
        }
        if iterations == limits.max_iterations {
            return Err(ChannelError::NotConverged {
                channel: Channel::Payments,
                iterations,
                residual: max_residual,
            });
        }
        iterations += 1;
        paid_share = next;
    }
}

/// What each bank owes the others and the external node.
pub(crate) fn owed_to_others(network: &ReconstructedNetwork) -> Vec<f64> {
    let rows = network.liabilities.chunks_exact(network.size);
    rows.take(network.external_index())
        .map(|row| row.iter().sum::<f64>() + 0.0)
        .collect()
}

fn collect(network: &ReconstructedNetwork, paid_share: &[f64]) -> Vec<f64> {
    let mut collected = vec![0.0; network.size];
    for (row, share) in network
        .liabilities
        .chunks_exact(network.size)
        .zip(paid_share)
    {
        for (sum, debt) in collected.iter_mut().zip(row) {
            *sum += share * debt;
        }
    }
    collected
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand_solved::{assert_close, case, cases, network, Case, LIMITS};

    fn clear_case(case: &Case) -> Clearing {
        let assets = case.assets_left();
        clear(&case.network(), &case.books(&assets), LIMITS).unwrap()
    }

    fn paid(case: &Case) -> Vec<f64> {
        let clearing = clear_case(case);
        let owed = owed_to_others(&case.network());
        owed.iter()
            .zip(clearing.paid_share)
            .map(|(owed, share)| owed * share)
            .collect()
    }

    #[test]
    fn ac_009_the_payments_of_each_case() {
        for case in cases() {
            assert_close(case.name, &paid(&case), &case.paid);
        }
    }

    #[test]
    fn ac_010_the_rank_of_the_other_liabilities_decides_who_falls() {
        assert_close(
            "with",
            &paid(&case("A3 with the call")),
            &[40.0 / 3.0, 15.0, 0.0],
        );
        assert_close(
            "before",
            &paid(&case("A3 before the call")),
            &[10.0, 12.0, 0.0],
        );
    }

    #[test]
    fn ac_011_the_external_node_always_pays() {
        let clearing = clear_case(&case("F1"));
        assert_eq!(clearing.paid_share[2], 1.0);
        assert_close("F1", &clearing.collected, &[0.0, 8.0, 0.0]);
    }

    #[test]
    fn ac_012_the_solution_is_the_highest() {
        // Everybody can pay exactly what it collects, so paying nothing is a solution too.
        let clearing = clear_case(&case("B3"));
        assert_eq!(clearing.paid_share, [1.0; 5]);
        assert_eq!(clearing.max_residual, 0.0);
    }

    #[test]
    fn what_is_paid_is_what_is_received() {
        for case in cases() {
            let network = case.network();
            let clearing = clear_case(&case);
            let external: f64 = network.liabilities[network.external_index() * network.size..]
                .iter()
                .sum();
            let paid: f64 = paid(&case).iter().sum::<f64>() + external;
            let collected: f64 = clearing.collected.iter().sum();
            assert!(
                (paid - collected).abs() < 1e-9,
                "{}: {paid} {collected}",
                case.name
            );
        }
    }

    #[test]
    fn ec_004_a_bank_without_assets_pays_with_what_it_collects() {
        let case = case("E3");
        assert_eq!(case.assets_left()[1], 0.0);
        assert_eq!(clear_case(&case).paid_share, [1.0; 4]);
    }

    /// Two banks that owe 1,000 to each other. Each round, one is short by one more.
    fn slow_ring() -> (ReconstructedNetwork, [f64; 2], [f64; 2]) {
        let network = network(2, &[(0, 1, 1_000.0), (1, 0, 1_000.0)]);
        (network, [9.0, 10.0], [10.0, 10.0])
    }

    #[test]
    fn rounds_that_run_out_are_an_error() {
        let (network, assets, deposits) = slow_ring();
        let books = Books {
            assets: &assets,
            deposits: &deposits,
            other_liabilities: &[0.0; 2],
            rank: LiabilitiesRank::PariPassu,
        };
        let with = |max_iterations: usize| {
            clear(
                &network,
                &books,
                Limits {
                    max_iterations,
                    ..LIMITS
                },
            )
        };
        let ChannelError::NotConverged {
            channel,
            iterations,
            residual,
        } = with(100).unwrap_err();
        assert_eq!((channel, iterations), (Channel::Payments, 100));
        assert!((residual - 1e-3).abs() < 1e-9, "{residual}");
        // It ends when nobody pays anything.
        assert_eq!(with(3_000).unwrap().paid_share, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn the_rounds_stop_at_exactly_what_the_limits_allow() {
        // The bank is short by a quarter of what it owes, and nobody owes it anything.
        let network = network(2, &[(0, 1, 4.0)]);
        let books = Books {
            assets: &[3.0, 0.0],
            deposits: &[0.0; 2],
            other_liabilities: &[0.0; 2],
            rank: LiabilitiesRank::PariPassu,
        };
        let allowed = 0.25 - MARGIN_FLOOR;
        for (tolerance, paid) in [(allowed, 1.0), (allowed - 1e-9, 0.75)] {
            let limits = Limits {
                tolerance,
                max_iterations: 10,
            };
            let clearing = clear(&network, &books, limits).unwrap();
            assert_eq!(clearing.paid_share[0], paid, "{tolerance}");
        }
    }
}
