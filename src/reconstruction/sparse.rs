//! Which bank owes which: a random set of links on which the totals can be met.
//!
//! First an allocation that already meets them, with as few links as it gets, and then more links up to the target. Nothing
//! here creates a generator: it is always handed one.

use rand::Rng;
use rand_chacha::ChaCha8Rng;

use super::ras::{Problem, CRUMB};

/// How much is tried, at most, to reach the exact number of links: each draw counts as one, and so does each pair that it
/// tries to add. A few banks get thousands of draws, and many banks a few long ones.
const MOST_TRIES: usize = 5_000;

/// The nodes that have something to place, and how much, as a share of the total. A link is a position in a matrix of
/// debtors by creditors.
#[derive(Debug)]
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
    /// Whether each node is an active bank. The external node is not one, nor a bank below the floor.
    is_bank: Vec<bool>,
}

/// The links of one network.
pub(crate) struct Links {
    pub(crate) exists: Vec<bool>,
    between_banks: usize,
    /// One for the draw, and one for each pair that it tried to add.
    tries: usize,
    /// The allocation alone already had more links between banks than the target.
    pub(crate) at_minimum_density: bool,
}

impl Draw {
    /// A gap below the floor has no external node to take it. Each side takes half, in proportion to every total: left to
    /// the last bank of the draw, it could be more than what that bank is allowed to miss.
    pub(crate) fn new(problem: &Problem) -> Self {
        let (owes, is_owed) = problem.placed_sums();
        let middle = 0.5 * (owes / problem.total + is_owed / problem.total);
        let side = |totals: &[f64], sum: f64| -> (Vec<usize>, Vec<f64>) {
            let scale = middle / sum;
            totals
                .iter()
                .enumerate()
                .filter(|(_, amount)| problem.placed(**amount) > 0.0)
                .map(|(node, amount)| (node, amount * scale))
                .unzip()
        };
        let (debtors, owed) = side(&problem.owed, owes);
        let (creditors, lent) = side(&problem.lent, is_owed);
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
        let mut is_bank = vec![false; problem.owed.len()];
        for bank in problem.active_banks() {
            is_bank[bank] = true;
        }
        Self {
            debtors,
            creditors,
            owed,
            lent,
            weights,
            on_both_sides,
            is_bank,
        }
    }

    /// The debtor and the creditor of a link.
    pub(crate) fn nodes(&self, link: usize) -> (usize, usize) {
        let columns = self.creditors.len();
        (self.debtors[link / columns], self.creditors[link % columns])
    }

    /// Draws a network with `target` links between banks, or with those of the allocation if they are more.
    ///
    /// When some banks close among themselves, a draw can end short of the target although another one would reach it. It then
    /// starts again, up to [`MOST_TRIES`]. If none gets there, it is the one that came closest: the totals of three
    /// equal banks allow 3 links or 6, and never 4.
    pub(crate) fn links(&self, target: usize, rng: &mut ChaCha8Rng) -> Links {
        let mut best = self.draw_once(target, rng);
        let reachable = target.min(self.count(|link| self.weights[link] > 0.0));
        let mut tries = best.tries;
        while best.between_banks < reachable && tries < MOST_TRIES {
            let other = self.draw_once(target, rng);
            tries += other.tries;
            if (best.between_banks..=target).contains(&other.between_banks) {
                best = other;
            }
        }
        best
    }

    fn draw_once(&self, target: usize, rng: &mut ChaCha8Rng) -> Links {
        let exists: Vec<bool> = self
            .allocate(rng)
            .iter()
            .map(|amount| *amount > 0.0)
            .collect();
        let mut links = Links {
            between_banks: self.count(|link| exists[link]),
            exists,
            at_minimum_density: false,
            tries: 1,
        };
        links.at_minimum_density = links.between_banks > target;
        self.add_links(&mut links, target, rng);
        links
    }

    fn is_between_banks(&self, link: usize) -> bool {
        let (debtor, creditor) = self.nodes(link);
        self.is_bank[debtor] && self.is_bank[creditor]
    }

    /// How many links between banks are counted.
    fn count(&self, is_counted: impl Fn(usize) -> bool) -> usize {
        (0..self.weights.len())
            .filter(|link| is_counted(*link) && self.is_between_banks(*link))
            .count()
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

    /// Adds links until there are `target` between banks, or no other can be added.
    ///
    /// A large bank is more likely to get one, and less than in proportion to its size.
    ///
    /// The allocation may leave groups of banks that close among themselves. What a group owes is then what it is owed, so
    /// one link from it to another group can only carry 0. It waits, without counting, until others close a cycle with it.
    fn add_links(&self, links: &mut Links, target: usize, rng: &mut ChaCha8Rng) {
        let middle = median(&self.weights);
        let mut open: Vec<f64> = self
            .weights
            .iter()
            .zip(&links.exists)
            .map(|(weight, exists)| {
                if *exists || *weight == 0.0 {
                    0.0
                } else {
                    odds(*weight, middle)
                }
            })
            .collect();
        let mut groups = Groups::new(&links.exists, self.owed.len(), self.lent.len());
        let mut waiting: Vec<usize> = Vec::new();
        let is_bank = |link: &usize| self.is_between_banks(*link);
        let mut open_between_banks = self.count(|link| open[link] > 0.0);
        while links.between_banks < target
            && (open_between_banks > 0 || waiting.iter().any(is_bank))
        {
            let Some(link) = pick(&open, rng) else { break };
            links.tries += 1;
            open[link] = 0.0;
            open_between_banks -= usize::from(is_bank(&link));
            let (from, to) = groups.ends(link);
            if from == to {
                links.exists[link] = true;
                links.between_banks += usize::from(is_bank(&link));
                continue;
            }
            waiting.push(link);
            let cycle = groups.cycle(&waiting, from, to);
            if !cycle[from] {
                continue;
            }
            let (joined, rest): (Vec<usize>, Vec<usize>) = waiting.iter().partition(|link| {
                let (from, to) = groups.ends(**link);
                cycle[from] && cycle[to]
            });
            let reached = links.between_banks + joined.iter().filter(|link| is_bank(link)).count();
            if reached > target {
                // The whole cycle does not fit, and a part of it would carry nothing.
                waiting.pop();
                continue;
            }
            for link in joined {
                links.exists[link] = true;
            }
            links.between_banks = reached;
            waiting = rest;
            groups.join(from, |group| cycle[group]);
        }
    }
}

/// How likely a link is to be added: half for the middle one, and never more than 1 for the largest.
fn odds(weight: f64, middle: f64) -> f64 {
    weight / (weight + middle)
}

/// Which rows and columns are joined by links that carry something, whatever the others carry.
struct Groups {
    /// The group of each row and then of each column.
    of: Vec<usize>,
    rows: usize,
}

impl Groups {
    fn new(exists: &[bool], rows: usize, columns: usize) -> Self {
        let mut groups = Self {
            of: (0..rows + columns).collect(),
            rows,
        };
        for link in (0..exists.len()).filter(|link| exists[*link]) {
            let (from, to) = groups.ends(link);
            groups.join(from, |group| group == to);
        }
        groups
    }

    /// The group that owes and the group that is owed.
    fn ends(&self, link: usize) -> (usize, usize) {
        let columns = self.of.len() - self.rows;
        (self.of[link / columns], self.of[self.rows + link % columns])
    }

    /// Which groups are on some way from `to` back to `from` through `links`. None if there is no way.
    fn cycle(&self, links: &[usize], from: usize, to: usize) -> Vec<bool> {
        let ways: Vec<(usize, usize)> = links.iter().map(|link| self.ends(*link)).collect();
        let after = reached(to, self.of.len(), || ways.iter().copied());
        let before = reached(from, self.of.len(), || ways.iter().map(|(a, b)| (*b, *a)));
        after.iter().zip(before).map(|(a, b)| *a && b).collect()
    }

    /// Turns the groups of `is_joined` into `first`.
    fn join(&mut self, first: usize, is_joined: impl Fn(usize) -> bool) {
        for group in self.of.iter_mut().filter(|group| is_joined(**group)) {
            *group = first;
        }
    }
}

/// Which of the `groups` one gets to from `start`, itself included. It goes over the ways until none leads to a new one.
fn reached<I: Iterator<Item = (usize, usize)>>(
    start: usize,
    groups: usize,
    ways: impl Fn() -> I,
) -> Vec<bool> {
    let mut is_reached = vec![false; groups];
    is_reached[start] = true;
    let mut is_done = false;
    while !is_done {
        is_done = true;
        for (from, to) in ways() {
            if is_reached[from] && !is_reached[to] {
                is_reached[to] = true;
                is_done = false;
            }
        }
    }
    is_reached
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
    use crate::reconstruction::ensemble::replica_rng;
    use crate::reconstruction::ras::Margins;

    fn draw(owed: &[f64], lent: &[f64]) -> Draw {
        let margins = Margins::new(owed.to_vec(), lent.to_vec()).unwrap();
        Draw::new(&Problem::for_a_sparse_network(&margins))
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
            .filter(|(debtor, creditor)| draw.is_bank[*debtor] && draw.is_bank[*creditor])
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
    fn an_impossible_number_of_links_does_not_try_every_pair_a_hundred_times() {
        // 40 equal banks can have 40 links or 42, and not 41. Each draw tries the 1,520 pairs left.
        let equal = draw(&[5.0; 40], &[5.0; 40]);
        let one = equal.draw_once(41, &mut replica_rng(1, 0));
        assert_eq!((one.between_banks, one.tries), (40, 1_521));
        let links = equal.links(41, &mut replica_rng(1, 0));
        assert_eq!(links.between_banks, 40);
        // The generator tells how many draws there were: the next number is the one after the fourth.
        let (mut used, mut four) = (replica_rng(1, 0), replica_rng(1, 0));
        equal.links(41, &mut used);
        (0..4).for_each(|_| drop(equal.draw_once(41, &mut four)));
        assert_eq!(used.get_word_pos(), four.get_word_pos());
    }

    #[test]
    fn groups_that_closed_a_cycle_are_one() {
        // Four equal banks: every pair ends up in, in one draw. If the groups did not join, some would wait forever.
        let equal = draw(&[5.0; 4], &[5.0; 4]);
        for replica in 0..100 {
            let links = equal.draw_once(12, &mut replica_rng(1, replica));
            assert_eq!(links.between_banks, 12);
        }
    }

    #[test]
    fn a_bank_below_the_floor_is_not_a_bank_of_the_target() {
        // Bank 1 is at the limit, so the ones below the floor take part. Between the two others there are 2 pairs.
        let draw = draw(
            &[0.0, 8.0, 97.9999999690745, 1.034897243932048e-10, 0.0],
            &[
                0.0,
                98.0,
                7.999999999983245,
                8.002119420097679e-11,
                7.738080605083686e-11,
            ],
        );
        assert_eq!(draw.is_bank, [false, true, true, false, false, false]);
        assert!(draw.creditors.len() > 2);
        for replica in 0..100 {
            let links = draw.links(2, &mut replica_rng(1, replica));
            assert_eq!(links.between_banks, 2);
            assert!(!links.at_minimum_density);
        }
    }

    #[test]
    fn a_link_between_groups_waits_for_a_cycle() {
        // Three groups: 0 has row 0 and column 0, and so on. A link is row * 3 + column.
        let exists = [true, false, false, false, true, false, false, false, true];
        let mut groups = Groups::new(&exists, 3, 3);
        let of = |link: usize, groups: &Groups| groups.ends(link);
        let (zero, one, two) = (of(0, &groups).0, of(4, &groups).0, of(8, &groups).0);
        let cycle = |links: &[usize]| {
            let (from, to) = groups.ends(links[links.len() - 1]);
            let cycle = groups.cycle(links, from, to);
            [zero, one, two].map(|group| cycle[group])
        };
        assert_eq!(cycle(&[1]), [false; 3]);
        assert_eq!(cycle(&[1, 5]), [false; 3]);
        assert_eq!(cycle(&[1, 5, 6]), [true; 3], "0 to 1, 1 to 2 and 2 to 0");
        assert_eq!(
            cycle(&[1, 5, 3]),
            [true, true, false],
            "2 owes nothing back"
        );
        groups.join(zero, |group| group == one);
        assert_eq!(groups.ends(1), (zero, zero));
        assert_eq!(groups.ends(5), (zero, two));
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

    /// How many times in 10,000 draws something happened, as a share.
    fn how_often(happened: impl Fn(&mut ChaCha8Rng) -> bool) -> f64 {
        let times = (0..10_000).filter(|replica| happened(&mut replica_rng(1, *replica)));
        times.count() as f64 / 10_000.0
    }

    #[test]
    fn the_allocation_starts_with_large_banks_more_often() {
        // The pairs weigh 0.72, 0.18, 0.08 and 0.02. The first network comes out if the first pair is the first or the last.
        let draw = draw(&[9.0, 1.0, 0.0, 0.0], &[0.0, 0.0, 8.0, 2.0]);
        let share = how_often(|rng| draw.allocate(rng)[2] == 0.0);
        assert!(
            (share - 0.74).abs() < 0.015,
            "{share}: 0.5 if every pair weighed the same"
        );
    }

    #[test]
    fn the_extra_link_follows_the_odds() {
        // Bank 0 owes everybody else, and banks 0 and 1 owe the last one: a single group, with two pairs left.
        let draw = draw(&[90.0, 10.0, 0.0, 0.0, 0.0], &[0.0, 0.0, 70.0, 5.0, 25.0]);
        let exists = [true, true, true, false, false, true];
        let share = how_often(|rng| {
            let mut links = Links {
                between_banks: 4,
                exists: exists.to_vec(),
                at_minimum_density: false,
                tries: 0,
            };
            draw.add_links(&mut links, 5, rng);
            links.exists[3]
        });
        // In thousandths, the pairs weigh 630, 45, 225, 70, 5 and 25, so the middle is 57.5.
        let (large, small) = (70.0 / 127.5, 5.0 / 62.5);
        let expected = large / (large + small);
        assert!((share - expected).abs() < 0.015, "{share}, not {expected}");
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
