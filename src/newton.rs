//! The amounts of a network whose links are already known: the ones that meet the totals and are closest to a weight.
//!
//! Every amount is `weight * exp(x + y)`, with one unknown per debtor and one per creditor, found with Newton's method.
//! Nothing here knows what a bank is.

use crate::reconstruct::MARGIN_FLOOR;

/// Rounds of RAS before the first step.
const FIRST_ROUNDS: usize = 5;
/// How much of the fall that the slope promises has to happen for a step to be accepted.
const ACCEPTED_FALL: f64 = 1e-4;
/// Of the longest step that is tried.
const SHORTEST_STEP: f64 = 1e-10;
/// The most that the first try changes an exponent. A larger one overflows, or halves dozens of times for nothing.
const LARGEST_CHANGE: f64 = 20.0;

/// What every node lets through to the ground, as a share of the total. Two groups of nodes may be joined by a link of that
/// size: what one has left over from rounding goes to the ground, and not through the link at any price.
const GROUND: f64 = 1e-15;

/// The totals of rows and columns as a share of the network's, and the weight of each link, by rows: 0 where there is none.
pub(crate) struct Totals<'a> {
    pub(crate) rows: &'a [f64],
    pub(crate) columns: &'a [f64],
    pub(crate) weights: &'a [f64],
}

/// The amounts reached and the steps that they took. Whoever asked has to measure them: they may not meet the totals.
pub(crate) struct Amounts {
    pub(crate) amounts: Vec<f64>,
    pub(crate) steps: usize,
}

impl Totals<'_> {
    /// Stops when every row and column misses by at most half of what `tolerance` allows, so that writing the amounts in
    /// another unit does not undo it.
    pub(crate) fn solve(&self, tolerance: f64, max_steps: usize) -> Amounts {
        let rows = self.rows.len();
        let mut unknowns = self.first_unknowns();
        let mut amounts = self.amounts(&unknowns);
        let mut steps = 0;
        loop {
            let gaps = self.gaps(&amounts);
            let is_met = gaps
                .iter()
                .zip(self.rows.iter().chain(self.columns))
                .all(|(gap, total)| gap.abs() <= 0.5 * (tolerance * total + MARGIN_FLOOR));
            if is_met || steps == max_steps {
                return Amounts { amounts, steps };
            }
            steps += 1;

            // With the sign of the columns changed, the system is that of an electrical network whose conductances are the
            // amounts.
            let currents = with_sign(&gaps, |node| node < rows);
            let potentials = potentials(self.conductances(&amounts), currents);
            let step = with_sign(&potentials, |node| node >= rows);
            let Some(length) = self.step_length(&amounts, &gaps, &step) else {
                return Amounts { amounts, steps };
            };
            for (unknown, step) in unknowns.iter_mut().zip(&step) {
                *unknown += length * step;
            }
            amounts = self.amounts(&unknowns);
        }
    }

    /// Some rounds of RAS, which are cheap and get close.
    fn first_unknowns(&self) -> Vec<f64> {
        let columns = self.columns.len();
        let mut row_factors = vec![1.0; self.rows.len()];
        let mut column_factors = vec![1.0; columns];
        for _ in 0..FIRST_ROUNDS {
            for (i, weights) in self.weights.chunks_exact(columns).enumerate() {
                let sum: f64 = weights
                    .iter()
                    .zip(&column_factors)
                    .map(|(w, f)| w * f)
                    .sum();
                row_factors[i] = self.rows[i] / sum;
            }
            for (j, factor) in column_factors.iter_mut().enumerate() {
                let weights = self.weights[j..].iter().step_by(columns);
                let sum: f64 = weights.zip(&row_factors).map(|(w, f)| w * f).sum();
                *factor = self.columns[j] / sum;
            }
        }
        let factors = row_factors.iter().chain(&column_factors);
        factors.map(|factor| factor.ln()).collect()
    }

    /// The sum of what a list has for the row and for the column of a link.
    fn at(&self, list: &[f64], link: usize) -> f64 {
        let columns = self.columns.len();
        list[link / columns] + list[self.rows.len() + link % columns]
    }

    fn amounts(&self, unknowns: &[f64]) -> Vec<f64> {
        let amount = |(link, weight): (usize, &f64)| {
            if *weight > 0.0 {
                weight * self.at(unknowns, link).exp()
            } else {
                0.0
            }
        };
        self.weights.iter().enumerate().map(amount).collect()
    }

    /// What each row and then each column has above its total.
    fn gaps(&self, amounts: &[f64]) -> Vec<f64> {
        let columns = self.columns.len();
        let mut gaps = vec![0.0; self.rows.len() + columns];
        for (link, amount) in amounts.iter().enumerate() {
            gaps[link / columns] += amount;
            gaps[self.rows.len() + link % columns] += amount;
        }
        for (gap, total) in gaps.iter_mut().zip(self.rows.iter().chain(self.columns)) {
            *gap -= total;
        }
        gaps
    }

    /// A symmetric matrix with every row and every column as a node, joined by the amounts.
    fn conductances(&self, amounts: &[f64]) -> Vec<f64> {
        let (rows, columns) = (self.rows.len(), self.columns.len());
        let nodes = rows + columns;
        let mut conductances = vec![0.0; nodes * nodes];
        for (link, amount) in amounts.iter().enumerate() {
            let (i, j) = (link / columns, rows + link % columns);
            conductances[i * nodes + j] = *amount;
            conductances[j * nodes + i] = *amount;
        }
        conductances
    }

    /// Halves the step until the function that is minimized falls enough. It computes the change of the function: two values
    /// that differ in the 16th digit cannot be subtracted. `None` if no step makes it fall.
    fn step_length(&self, amounts: &[f64], gaps: &[f64], step: &[f64]) -> Option<f64> {
        let slope: f64 = gaps.iter().zip(step).map(|(gap, step)| gap * step).sum();
        let changes = (0..amounts.len()).filter(|link| amounts[*link] > 0.0);
        let largest = changes
            .map(|link| self.at(step, link).abs())
            .fold(0.0, f64::max);
        let longest = if largest > LARGEST_CHANGE {
            LARGEST_CHANGE / largest
        } else {
            1.0
        };
        let mut length = longest;
        // With an infinite change the length is 0, and there is no step.
        while length > longest * SHORTEST_STEP {
            let bend: f64 = amounts
                .iter()
                .enumerate()
                .filter(|(_, amount)| **amount > 0.0)
                .map(|(link, amount)| amount * above_the_tangent(length * self.at(step, link)))
                .sum();
            if bend <= -(1.0 - ACCEPTED_FALL) * length * slope {
                return Some(length);
            }
            length /= 2.0;
        }
        None
    }
}

/// `exp(z) - 1 - z`, without losing the digits of a small `z`.
fn above_the_tangent(z: f64) -> f64 {
    if z.abs() < 1e-5 {
        z * z / 2.0
    } else {
        z.exp_m1() - z
    }
}

fn with_sign(list: &[f64], is_changed: impl Fn(usize) -> bool) -> Vec<f64> {
    let signed = |(node, value): (usize, &f64)| if is_changed(node) { -value } else { *value };
    list.iter().enumerate().map(signed).collect()
}

/// The potential of each node of an electrical network, given the current that enters each one.
///
/// It takes out one node at a time and joins its neighbours, and the ground, with what the node carried between them.
/// Conductances are only added, never subtracted, so no digits are lost.
fn potentials(mut conductances: Vec<f64>, mut currents: Vec<f64>) -> Vec<f64> {
    let nodes = currents.len();
    let mut to_ground = vec![GROUND; nodes];
    let mut leaving = vec![0.0; nodes];
    for k in 0..nodes {
        let neighbours = conductances[k * nodes..(k + 1) * nodes].to_vec();
        leaving[k] = to_ground[k] + neighbours[k + 1..].iter().sum::<f64>();
        for i in (k + 1..nodes).filter(|i| neighbours[*i] > 0.0) {
            let share = neighbours[i] / leaving[k];
            currents[i] += share * currents[k];
            to_ground[i] += share * to_ground[k];
            for j in (k + 1..nodes).filter(|j| *j != i) {
                conductances[i * nodes + j] += share * neighbours[j];
            }
        }
    }
    let mut potentials = currents;
    for k in (0..nodes).rev() {
        let later = k + 1..nodes;
        let from_others: f64 = later
            .map(|j| conductances[k * nodes + j] * potentials[j])
            .sum();
        potentials[k] = (potentials[k] + from_others) / leaving[k];
    }
    potentials
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f64 = 1e-9;

    /// Solves with every total as a share of the first list's, and gives the amounts back in the unit of the totals.
    fn solve(rows: &[f64], columns: &[f64], links: &[u8], max_steps: usize) -> (Vec<f64>, usize) {
        let total: f64 = rows.iter().sum();
        let share = |side: &[f64]| -> Vec<f64> { side.iter().map(|x| x / total).collect() };
        let (rows, columns) = (share(rows), share(columns));
        let weights: Vec<f64> = (0..links.len())
            .map(|k| f64::from(links[k]) * rows[k / columns.len()] * columns[k % columns.len()])
            .collect();
        let totals = Totals {
            rows: &rows,
            columns: &columns,
            weights: &weights,
        };
        let Amounts { amounts, steps } = totals.solve(TOLERANCE, max_steps);
        (amounts.iter().map(|x| x * total).collect(), steps)
    }

    fn assert_close(amounts: &[f64], expected: &[f64]) {
        assert_eq!(amounts.len(), expected.len());
        for (amount, expected) in amounts.iter().zip(expected) {
            assert!((amount - expected).abs() <= 1e-7, "{amounts:?}");
        }
    }

    #[test]
    fn two_by_two_is_the_product_of_the_totals() {
        let (amounts, steps) = solve(&[6.0, 4.0], &[5.0, 5.0], &[1; 4], 30);
        assert_close(&amounts, &[3.0, 3.0, 2.0, 2.0]);
        assert_eq!(steps, 0, "the first rounds are enough");
    }

    /// Each row and each column has two links, so the first amount, `t`, decides the other five.
    const CYCLE: [u8; 9] = [1, 1, 0, 1, 0, 1, 0, 1, 1];

    #[test]
    fn a_cycle_solved_by_hand() {
        let (amounts, steps) = solve(&[30.0, 20.0, 10.0], &[25.0, 15.0, 20.0], &CYCLE, 30);
        // Around the cycle, the product of one amount and every second one is that of the others:
        // t (t - 5) (t - 15) = (30 - t) (25 - t)^2, which is t^3 - 50 t^2 + 1100 t - 9375 = 0.
        let t = 17.789_825_702_712_18;
        #[rustfmt::skip]
        let expected = [
            t,        30.0 - t, 0.0,
            25.0 - t, 0.0,      t - 5.0,
            0.0,      t - 15.0, 25.0 - t,
        ];
        assert_close(&amounts, &expected);
        assert!((1..=30).contains(&steps), "{steps}");
    }

    #[test]
    fn a_link_that_only_goes_one_way_between_two_groups_ends_at_zero() {
        // Column 0 needs everything from row 0, so nothing is left for the link from row 0 to column 1.
        let (amounts, steps) = solve(&[10.0, 5.0], &[10.0, 5.0], &[1, 1, 0, 1], 30);
        assert_close(&amounts, &[10.0, 0.0, 0.0, 5.0]);
        assert!(steps <= 30, "{steps}");
    }

    #[test]
    fn two_groups_that_do_not_touch_are_solved_at_once() {
        let links = [1, 1, 0, 0, 1, 1, 0, 0, 0, 0, 1, 1, 0, 0, 1, 1];
        let (amounts, _) = solve(&[6.0, 4.0, 3.0, 7.0], &[5.0, 5.0, 2.0, 8.0], &links, 30);
        #[rustfmt::skip]
        let expected = [
            3.0, 3.0, 0.0, 0.0,
            2.0, 2.0, 0.0, 0.0,
            0.0, 0.0, 0.6, 2.4,
            0.0, 0.0, 1.4, 5.6,
        ];
        assert_close(&amounts, &expected);
    }

    #[test]
    fn too_few_steps_do_not_converge() {
        let (rows, columns) = ([30.0, 20.0, 10.0], [25.0, 15.0, 20.0]);
        let (_, needed) = solve(&rows, &columns, &CYCLE, 30);
        let (amounts, steps) = solve(&rows, &columns, &CYCLE, needed - 1);
        assert_eq!(steps, needed - 1);
        let gap = |sum: f64, total: f64| (sum - total).abs() / total;
        let row = |i: usize| gap(amounts[3 * i..3 * i + 3].iter().sum(), rows[i]);
        let column = |j: usize| gap(amounts[j..].iter().step_by(3).sum(), columns[j]);
        let worst = (0..3).map(|k| row(k).max(column(k))).fold(0.0, f64::max);
        assert!(worst > 0.5 * TOLERANCE, "{worst}");
    }

    #[test]
    fn half_of_what_the_tolerance_allows_is_the_limit() {
        // How much the last step but one misses decides the tolerance: one that only half would reject, and one that not even.
        let (rows, columns) = ([0.5, 0.3, 0.2], [0.4, 0.25, 0.35]);
        let weight = |k: usize| f64::from(CYCLE[k]) * rows[k / 3] * columns[k % 3];
        let weights: [f64; 9] = std::array::from_fn(weight);
        let totals = Totals {
            rows: &rows,
            columns: &columns,
            weights: &weights,
        };
        let first = totals.solve(1e-6, 0).amounts;
        let sides = totals
            .gaps(&first)
            .into_iter()
            .zip(rows.iter().chain(&columns));
        let missed = sides
            .map(|(gap, total)| gap.abs() / total)
            .fold(0.0, f64::max);
        assert!(missed > 1e-6, "{missed}");
        assert_eq!(totals.solve(1.9 * missed, 1).steps, 1);
        assert_eq!(totals.solve(2.1 * missed, 1).steps, 0);
    }

    #[test]
    fn totals_that_the_links_cannot_meet_end_without_a_panic() {
        // Column 1 has no link: its factor is infinite, and no step gets closer. It does not go on until the last one.
        let (amounts, steps) = solve(&[10.0, 5.0], &[10.0, 5.0], &[1, 0, 1, 0], 30);
        assert_eq!(steps, 1);
        let second: f64 = amounts[1] + amounts[3];
        assert!((second - 5.0).abs() > 1.0);
    }

    #[test]
    fn the_potentials_of_a_chain_are_those_of_ohms_law() {
        // Three nodes in a row with conductances 2 and 4, and a current of 8 from the first to the last.
        let conductances = vec![0.0, 2.0, 0.0, 2.0, 0.0, 4.0, 0.0, 4.0, 0.0];
        let potentials = potentials(conductances, vec![8.0, 0.0, -8.0]);
        assert!((potentials[0] - potentials[1] - 4.0).abs() < 1e-12);
        assert!((potentials[1] - potentials[2] - 2.0).abs() < 1e-12);
    }

    #[test]
    fn a_small_step_keeps_its_digits() {
        // exp(z) - 1 - z = z^2 / 2 + z^3 / 6 + ... Subtracting, a z of 1e-15 has no digits left.
        for z in [1e-15, -1e-14, 1e-9, 1e-6, 2e-5, -2e-5, 1e-3] {
            let series = z * z / 2.0 * (1.0 + z / 3.0 + z * z / 12.0);
            let ratio = above_the_tangent(z) / series;
            assert!((ratio - 1.0).abs() < 1e-5, "{z}: {ratio}");
        }
    }

    #[test]
    fn a_step_of_any_length_ends_in_one_that_can_be_measured() {
        // Two totals that differ by a hair ask for a step of 10^14 times the amount.
        let totals = Totals {
            rows: &[1.0],
            columns: &[1.0],
            weights: &[1.0],
        };
        let length = totals
            .step_length(&[1.0], &[-2.0, 0.0], &[1e14, 0.0])
            .unwrap();
        assert!((1.0..=20.0).contains(&(length * 1e14)), "{length}");
        let infinite = totals.step_length(&[1.0], &[-2.0, 0.0], &[f64::INFINITY, 0.0]);
        assert_eq!(infinite, None);
    }

    #[test]
    fn a_long_step_is_halved() {
        // An amount of 1 whose total is 3, and a step that would multiply it by exp(20).
        let totals = Totals {
            rows: &[1.0],
            columns: &[1.0],
            weights: &[1.0],
        };
        let step = totals.step_length(&[1.0], &[-2.0, 0.0], &[20.0, 0.0]);
        let length = step.unwrap();
        let falls = |length: f64| (20.0 * length).exp() - 1.0 - 20.0 * length <= 40.0 * length;
        assert!(falls(length) && !falls(2.0 * length), "{length}");
    }
}
