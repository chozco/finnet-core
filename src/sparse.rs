//! Which bank owes which: a random set of links on which the totals can be met.
//!
//! First an allocation that already meets them, with as few links as it gets, and then more links up to the target. Nothing
//! here creates a generator: it is always handed one.

use rand::Rng;
use rand_chacha::ChaCha8Rng;

use crate::reconstruct::Problem;

/// What is left of an amount after subtracting, as a share of the total, when it is only rounding.
const CRUMB: f64 = 1e-14;

/// The nodes that have something to place, and how much, as a share of the total. A link is a position in a matrix of
/// debtors by creditors.
pub(crate) struct Draw {
    /// The node of each row and of each column.
    debtors: Vec<usize>,
    creditors: Vec<usize>,
    pub(crate) owed: Vec<f64>,
    pub(crate) lent: Vec<f64>,
    /// What the debtor owes times what the creditor is owed. 0 if they are the same bank.
    pub(crate) weights: Vec<f64>,
    /// The row and the column of each bank that is on both sides.
    on_both_sides: Vec<(usize, usize)>,
    external: usize,
}

/// The links of one network.
pub(crate) struct Links {
    pub(crate) exists: Vec<bool>,
    /// The allocation alone already had more links between banks than the target.
    pub(crate) at_minimum_density: bool,
}

impl Draw {
    pub(crate) fn new(problem: &Problem) -> Self {
        let side = |totals: &[f64]| -> (Vec<usize>, Vec<f64>) {
            totals
                .iter()
                .enumerate()
                .filter(|(_, amount)| problem.placed(**amount) > 0.0)
                .map(|(node, amount)| (node, amount / problem.total))
                .unzip()
        };
        let (debtors, owed) = side(&problem.owed);
        let (creditors, lent) = side(&problem.lent);
        let weights = debtors
            .iter()
            .zip(&owed)
            .flat_map(|(debtor, owes)| {
                creditors.iter().zip(&lent).map(move |(creditor, is_owed)| {
                    if debtor == creditor {
                        0.0
                    } else {
                        owes * is_owed
                    }
                })
            })
            .collect();
        let on_both_sides = debtors
            .iter()
            .enumerate()
            .filter_map(|(row, debtor)| {
                let column = creditors.iter().position(|creditor| creditor == debtor)?;
                Some((row, column))
            })
            .collect();
        Self {
            debtors,
            creditors,
            owed,
            lent,
            weights,
            on_both_sides,
            external: problem.owed.len() - 1,
        }
    }

    /// The debtor and the creditor of a link.
    pub(crate) fn nodes(&self, link: usize) -> (usize, usize) {
        let columns = self.creditors.len();
        (self.debtors[link / columns], self.creditors[link % columns])
    }

    /// Draws a network with `target` links between banks, or with the fewest that meet the totals if those are more.
    pub(crate) fn links(&self, target: usize, rng: &mut ChaCha8Rng) -> Links {
        let mut exists: Vec<bool> = self
            .allocate(rng)
            .iter()
            .map(|amount| *amount > 0.0)
            .collect();
        let at_first = self.add_links(&mut exists, target, rng);
        Links {
            exists,
            at_minimum_density: at_first > target,
        }
    }

    /// Hands out every total, one random pair at a time and as much as possible to each pair.
    ///
    /// The last amount could be left to a bank against itself. It never is, because no amount leaves another bank with more
    /// to place than what remains: a bank that reaches that point takes part in every pair from then on.
    fn allocate(&self, rng: &mut ChaCha8Rng) -> Vec<f64> {
        let columns = self.creditors.len();
        let (mut owed, mut lent) = (self.owed.clone(), self.lent.clone());
        let mut amounts = vec![0.0; self.weights.len()];
        loop {
            let left = owed.iter().sum::<f64>().min(lent.iter().sum());
            let room = |(row, column): (usize, usize)| left - (owed[row] + lent[column]);
            let full = self.on_both_sides.iter().copied().find(|bank| {
                let has_something = owed[bank.0] + lent[bank.1] > 0.0;
                has_something && room(*bank) <= CRUMB
            });
            let open: Vec<f64> = self
                .weights
                .iter()
                .enumerate()
                .map(|(link, weight)| {
                    let (i, j) = (link / columns, link % columns);
                    let is_open = owed[i] > 0.0
                        && lent[j] > 0.0
                        && full.is_none_or(|(row, column)| row == i || column == j);
                    if is_open {
                        *weight
                    } else {
                        0.0
                    }
                })
                .collect();
            let Some(link) = pick(&open, rng) else {
                return amounts;
            };
            let (i, j) = (link / columns, link % columns);
            let mut amount = owed[i].min(lent[j]);
            if full.is_none() {
                amount = self
                    .on_both_sides
                    .iter()
                    .filter(|(row, column)| *row != i && *column != j)
                    .fold(amount, |amount, bank| amount.min(room(*bank)));
            }
            amounts[link] += amount;
            for rest in [&mut owed[i], &mut lent[j]] {
                *rest -= amount;
                if *rest <= CRUMB {
                    *rest = 0.0;
                }
            }
        }
    }

    /// Adds links until there are `target` between banks, or no pair of banks is left. Returns how many there were at first.
    ///
    /// A large bank is more likely to get one, and less than in proportion to its size.
    fn add_links(&self, exists: &mut [bool], target: usize, rng: &mut ChaCha8Rng) -> usize {
        let middle = median(&self.weights);
        let mut open: Vec<f64> = self
            .weights
            .iter()
            .zip(exists.iter())
            .map(|(weight, exists)| {
                if *exists || *weight == 0.0 {
                    0.0
                } else {
                    odds(*weight, middle)
                }
            })
            .collect();
        let between_banks = |link: usize| {
            let (debtor, creditor) = self.nodes(link);
            debtor != self.external && creditor != self.external
        };
        let count = |is_counted: &dyn Fn(usize) -> bool| {
            (0..self.weights.len())
                .filter(|link| is_counted(*link) && between_banks(*link))
                .count()
        };
        let at_first = count(&|link| exists[link]);
        let mut missing = target
            .saturating_sub(at_first)
            .min(count(&|link| open[link] > 0.0));
        while let Some(link) = (missing > 0).then(|| pick(&open, rng)).flatten() {
            exists[link] = true;
            open[link] = 0.0;
            missing -= usize::from(between_banks(link));
        }
        at_first
    }
}

/// How likely a link is to be added: half for the middle one, and never more than 1 for the largest.
fn odds(weight: f64, middle: f64) -> f64 {
    weight / (weight + middle)
}

/// A position, with probability proportional to its weight. `None` if every weight is 0.
fn pick(weights: &[f64], rng: &mut ChaCha8Rng) -> Option<usize> {
    let total: f64 = weights.iter().sum();
    if total <= 0.0 {
        return None;
    }
    let point = rng.gen::<f64>() * total;
    let mut reached = 0.0;
    // `reached` ends at `total`, so rounding never leaves the point beyond the last one.
    weights.iter().position(|weight| {
        reached += weight;
        point < reached
    })
}

/// The median of the weights above zero, or 0 if there are none.
fn median(weights: &[f64]) -> f64 {
    let mut sorted: Vec<f64> = weights.iter().copied().filter(|w| *w > 0.0).collect();
    sorted.sort_by(f64::total_cmp);
    let at = |position: usize| sorted.get(position).copied().unwrap_or(0.0);
    (at(sorted.len().saturating_sub(1) / 2) + at(sorted.len() / 2)) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ensemble::replica_rng;
    use crate::reconstruct::Margins;

    fn draw(owed: &[f64], lent: &[f64]) -> Draw {
        let margins = Margins::new(owed.to_vec(), lent.to_vec()).unwrap();
        Draw::new(&Problem::above_the_floor(&margins))
    }

    /// Six banks: 28 owed and 30 lent, so the external node owes 2. Banks 1, 2 and 4 are on both sides.
    fn six_banks() -> Draw {
        draw(
            &[8.0, 5.0, 6.0, 0.0, 9.0, 0.0],
            &[0.0, 7.0, 3.0, 11.0, 4.0, 5.0],
        )
    }

    fn assert_meets(draw: &Draw, amounts: &[f64]) {
        let columns = draw.lent.len();
        for (row, owed) in amounts.chunks_exact(columns).zip(&draw.owed) {
            assert!((row.iter().sum::<f64>() - owed).abs() < 1e-12, "{row:?}");
        }
        for (j, lent) in draw.lent.iter().enumerate() {
            let column: f64 = amounts[j..].iter().step_by(columns).sum();
            assert!((column - lent).abs() < 1e-12, "column {j}");
        }
        for (amount, weight) in amounts.iter().zip(&draw.weights) {
            assert!(*amount == 0.0 || *weight > 0.0, "a bank owes itself");
        }
    }

    fn links_between_banks(draw: &Draw, exists: &[bool]) -> usize {
        (0..exists.len())
            .filter(|link| exists[*link])
            .map(|link| draw.nodes(link))
            .filter(|(debtor, creditor)| *debtor != draw.external && *creditor != draw.external)
            .count()
    }

    #[test]
    fn ec_002_a_total_at_the_floor_stays_and_below_it_goes() {
        // The total is 10^12, so the floor is exactly 1.
        let at = draw(&[1.0, 1e12 - 1.0, 0.0], &[0.0, 0.0, 1e12]);
        assert_eq!((at.debtors, at.creditors), (vec![0, 1], vec![2]));
        let below = draw(&[0.5, 1e12, 0.0], &[0.0, 0.0, 1e12 + 0.5]);
        assert_eq!((below.debtors, below.creditors), (vec![1], vec![2]));
    }

    #[test]
    fn ec_003_a_gap_made_of_rounding_has_no_external_node() {
        assert_ne!(0.1 + 0.2, 0.3);
        let rounding = draw(&[0.1, 0.2, 0.0], &[0.0, 0.0, 0.3]);
        assert_eq!(
            (rounding.debtors, rounding.creditors),
            (vec![0, 1], vec![2])
        );
        let gap = draw(&[0.1, 0.2, 0.0], &[0.0, 0.0, 0.2]);
        assert_eq!(gap.creditors, [2, 3], "the external node is owed the rest");
        let gap = draw(&[0.1, 0.0, 0.0], &[0.0, 0.0, 0.2]);
        assert_eq!(gap.debtors, [0, 3], "the external node owes the rest");
    }

    #[test]
    fn no_weight_joins_a_bank_with_itself() {
        let draw = six_banks();
        for (link, weight) in draw.weights.iter().enumerate() {
            let (debtor, creditor) = draw.nodes(link);
            assert_eq!(*weight == 0.0, debtor == creditor, "{debtor} {creditor}");
        }
        assert_eq!(draw.on_both_sides, [(1, 0), (2, 1), (3, 3)]);
    }

    #[test]
    fn the_allocation_meets_the_totals() {
        let draw = six_banks();
        for replica in 0..500 {
            assert_meets(&draw, &draw.allocate(&mut replica_rng(1, replica)));
        }
    }

    #[test]
    fn ac_012_a_bank_just_below_the_limit_never_blocks_the_draw() {
        // Bank 0 owes 40 and is owed almost 60 of a total of 100, and leaves 1e-4 for the other three.
        let short = 1e-4;
        let draw = draw(
            &[40.0, 30.0, 20.0, 10.0],
            &[60.0 - short, 15.0, 15.0, 10.0 + short],
        );
        for replica in 0..1_000 {
            assert_meets(&draw, &draw.allocate(&mut replica_rng(1, replica)));
        }
    }

    #[test]
    fn at_the_limit_there_is_one_allocation() {
        let draw = draw(&[1.0, 6.0, 3.0], &[2.0, 4.0, 4.0]);
        for replica in 0..50 {
            let amounts = draw.allocate(&mut replica_rng(1, replica));
            let expected = [0.0, 0.1, 0.0, 0.2, 0.0, 0.4, 0.0, 0.3, 0.0];
            for (amount, expected) in amounts.iter().zip(expected) {
                assert!((amount - expected).abs() < 1e-15, "{amounts:?}");
            }
        }
    }

    #[test]
    fn the_allocation_uses_at_most_debtors_plus_creditors_links() {
        let near_the_limit = draw(&[40.0, 30.0, 20.0, 10.0], &[55.0, 15.0, 15.0, 15.0]);
        for draw in [six_banks(), near_the_limit] {
            let most = draw.debtors.len() + draw.creditors.len();
            for replica in 0..500 {
                let amounts = draw.allocate(&mut replica_rng(1, replica));
                let links = amounts.iter().filter(|amount| **amount > 0.0).count();
                assert!(links <= most, "{links} of {most}");
            }
        }
    }

    #[test]
    fn ac_009_the_number_of_links_is_exact() {
        let draw = six_banks();
        for target in [12, 13, 14] {
            for replica in 0..100 {
                let links = draw.links(target, &mut replica_rng(1, replica));
                assert_eq!(links_between_banks(&draw, &links.exists), target);
                assert!(!links.at_minimum_density);
            }
        }
    }

    #[test]
    fn ac_009_a_target_equal_to_the_allocation_is_not_the_minimum() {
        let draw = six_banks();
        let allocated = draw.allocate(&mut replica_rng(1, 0));
        let exists: Vec<bool> = allocated.iter().map(|amount| *amount > 0.0).collect();
        let fewest = links_between_banks(&draw, &exists);
        for (target, is_minimum) in [(fewest - 1, true), (fewest, false), (fewest + 1, false)] {
            let links = draw.links(target, &mut replica_rng(1, 0));
            assert_eq!(links.at_minimum_density, is_minimum, "{target}");
            let count = links_between_banks(&draw, &links.exists);
            assert_eq!(count, target.max(fewest));
        }
    }

    #[test]
    fn ac_010_a_density_of_zero_is_the_minimum() {
        let draw = six_banks();
        let links = draw.links(0, &mut replica_rng(1, 0));
        assert!(links.at_minimum_density);
        let allocated = draw.allocate(&mut replica_rng(1, 0));
        let expected: Vec<bool> = allocated.iter().map(|amount| *amount > 0.0).collect();
        assert_eq!(links.exists, expected);
    }

    #[test]
    fn ec_005_every_pair_is_used_and_no_more() {
        // 4 debtors by 5 creditors, less the 3 that are the same bank. The external node has 5 more, and never counts.
        let draw = six_banks();
        let mut links_with_external = Vec::new();
        for replica in 0..50 {
            let links = draw.links(30, &mut replica_rng(1, replica));
            assert_eq!(links_between_banks(&draw, &links.exists), 17);
            assert!(!links.at_minimum_density);
            links_with_external.push(links.exists.iter().filter(|exists| **exists).count() - 17);
        }
        // The draw ends with the last pair of banks, even if the external node could still get more.
        assert!(links_with_external.iter().any(|links| *links < 5));
    }

    #[test]
    fn ec_005_no_pair_of_banks_ends_the_draw() {
        // Everybody borrows and nobody lends: every debt is with the external node.
        let draw = draw(&[3.0, 2.0, 1.0], &[0.0; 3]);
        let links = draw.links(6, &mut replica_rng(1, 0));
        assert_eq!(links.exists, [true; 3]);
        assert_eq!(links_between_banks(&draw, &links.exists), 0);
    }

    #[test]
    fn the_extra_links_with_the_external_node_do_not_count() {
        // Bank by bank there is room for 17 links. Some networks reach 12 with more links with the external node than others.
        let draw = six_banks();
        let external = |replica: usize| {
            let links = draw.links(12, &mut replica_rng(1, replica)).exists;
            links.iter().filter(|exists| **exists).count() - 12
        };
        let counts: Vec<usize> = (0..100).map(external).collect();
        assert!(counts.iter().min() < counts.iter().max(), "{counts:?}");
    }

    #[test]
    fn a_link_three_times_the_middle_one_is_not_three_times_as_likely() {
        assert_eq!(odds(2.0, 2.0), 0.5);
        assert_eq!(odds(6.0, 2.0), 0.75);
        assert_eq!(odds(1.0, 3.0), 0.25);
    }

    #[test]
    fn the_median_ignores_the_zeros() {
        assert_eq!(median(&[0.0, 3.0, 1.0, 0.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 0.0, 3.0, 1.0, 2.0]), 2.5);
        assert_eq!(median(&[0.0]), 0.0);
    }

    #[test]
    fn a_pair_is_drawn_in_proportion_to_its_weight() {
        let mut rng = replica_rng(1, 0);
        let mut times = [0; 4];
        for _ in 0..10_000 {
            times[pick(&[0.0, 1.0, 0.0, 3.0], &mut rng).unwrap()] += 1;
        }
        assert_eq!((times[0], times[2]), (0, 0));
        assert!((2_300..2_700).contains(&times[1]), "{times:?}");
        assert_eq!(pick(&[0.0, 0.0], &mut rng), None);
    }
}
