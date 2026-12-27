//! Many networks that are all possible with the same totals, each one drawn from its own random stream.
//!
//! It is the only file that creates a random generator and the only one that works in parallel. The same binary on the same
//! machine gives the same bits with any number of threads.

use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;

use crate::newton::{Amounts, Totals};
use crate::reconstruct::{
    check_settings, pairs, reconstruct_dense, Margins, Problem, ReconstructedNetwork,
    ReconstructionError,
};
use crate::sparse::{Draw, Links};

/// How the links of a network are chosen.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum NetworkMethod {
    /// Few links: the fewest that meet the totals, and then more until `target_density`, a share from 0 to 1 of the pairs
    /// of active banks. The links with the external node do not count.
    Sparse { target_density: f64 },
    /// Every debtor owes every creditor. There is only one, so the set has to be of 1.
    Dense,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NetworkSettings {
    pub seed: u64,
    /// How many networks, 1 or more.
    pub ensemble_size: usize,
    pub method: NetworkMethod,
    /// The error accepted in each node, as a share of its own total. Up to [`MAX_TOLERANCE`].
    ///
    /// [`MAX_TOLERANCE`]: crate::reconstruct::MAX_TOLERANCE
    pub tolerance: f64,
    /// Rounds of RAS in the dense network, steps of Newton in a sparse one.
    pub max_iterations: usize,
}

impl NetworkSettings {
    fn check(&self) -> Result<(), ReconstructionError> {
        check_settings(self.tolerance, self.max_iterations)?;
        let setting = match self.method {
            _ if self.ensemble_size == 0 => "ensemble_size",
            NetworkMethod::Dense if self.ensemble_size != 1 => "ensemble_size",
            NetworkMethod::Sparse { target_density } if !(0.0..=1.0).contains(&target_density) => {
                "target_density"
            }
            _ => return Ok(()),
        };
        Err(ReconstructionError::InvalidSettings { setting })
    }
}

/// Draws the networks of some totals. Each one is a function of the totals, the settings and its number.
pub struct NetworkSampler {
    settings: NetworkSettings,
    source: Source,
}

enum Source {
    Dense(Margins),
    /// A bank is at the limit, so every network is this one.
    OnlyOne(ReconstructedNetwork),
    Random {
        problem: Problem,
        draw: Draw,
        /// The links between banks that the density asks for.
        target: usize,
    },
}

impl NetworkSampler {
    /// Checks the settings and whether the totals have a solution.
    ///
    /// # Errors
    ///
    /// [`ReconstructionError::InvalidSettings`] with the name of the setting, and [`ReconstructionError::Infeasible`] if a
    /// bank would have to lend to itself.
    pub fn new(margins: &Margins, settings: NetworkSettings) -> Result<Self, ReconstructionError> {
        settings.check()?;
        let source = match settings.method {
            NetworkMethod::Dense => {
                Problem::with_external_node(margins).at_the_limit(settings.tolerance)?;
                Source::Dense(margins.clone())
            }
            NetworkMethod::Sparse { target_density } => {
                let problem = Problem::above_the_floor(margins);
                let possible = pairs(problem.active_institutions());
                let target = (target_density * possible as f64).round() as usize;
                match problem.at_the_limit(settings.tolerance)? {
                    Some(mut network) => {
                        network.shape.at_minimum_density = network.shape.links > target;
                        Source::OnlyOne(network)
                    }
                    None => Source::Random {
                        draw: Draw::new(&problem),
                        problem,
                        target,
                    },
                }
            }
        };
        Ok(Self { settings, source })
    }

    /// Network number `replica` of the set, from 0. It does not depend on the others, nor on how many there are.
    ///
    /// # Errors
    ///
    /// [`ReconstructionError::NotConverged`] if `max_iterations` were not enough, and
    /// [`ReconstructionError::InvalidSettings`] if the set has no such number.
    pub fn network(&self, replica: usize) -> Result<ReconstructedNetwork, ReconstructionError> {
        let NetworkSettings {
            seed,
            ensemble_size,
            tolerance,
            max_iterations,
            ..
        } = self.settings;
        if replica >= ensemble_size {
            return Err(ReconstructionError::InvalidSettings { setting: "replica" });
        }
        let (problem, draw, target) = match &self.source {
            Source::Dense(margins) => return reconstruct_dense(margins, tolerance, max_iterations),
            Source::OnlyOne(network) => return Ok(network.clone()),
            Source::Random {
                problem,
                draw,
                target,
            } => (problem, draw, *target),
        };
        let Links {
            exists,
            at_minimum_density,
        } = draw.links(target, &mut replica_rng(seed, replica));
        let weight = |(exists, weight): (&bool, &f64)| if *exists { *weight } else { 0.0 };
        let weights: Vec<f64> = exists.iter().zip(&draw.weights).map(weight).collect();
        let totals = Totals {
            rows: &draw.owed,
            columns: &draw.lent,
            weights: &weights,
        };
        let Amounts { amounts, steps } = totals.solve(tolerance, max_iterations);

        let size = problem.owed.len();
        let mut liabilities = vec![0.0; size * size];
        for (link, amount) in amounts.iter().enumerate() {
            let (debtor, creditor) = draw.nodes(link);
            liabilities[debtor * size + creditor] = amount * problem.total;
        }
        let mut network = problem.prove(liabilities, steps, tolerance)?;
        network.shape.at_minimum_density = at_minimum_density;
        Ok(network)
    }
}

/// The only place where a generator is born: one per network, never shared and never used again.
pub(crate) fn replica_rng(seed: u64, replica: usize) -> ChaCha8Rng {
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    rng.set_stream(replica as u64);
    rng
}

#[cfg(test)]
mod tests {
    use rand::RngCore;

    use super::*;

    #[test]
    fn ac_016_the_generator_gives_the_recorded_values() {
        // Evidence E5 of the logbook, phase 0.
        for (seed, replica, expected) in [
            (
                42,
                0,
                [0xae90bfb5395d5ba1, 0xf3453fc625799188, 0x6d71b708c5b6538c],
            ),
            (
                42,
                1,
                [0xb77fa8618dc9e890, 0x2abaa2d2a560359d, 0x7b7f8b60120ab297],
            ),
            (
                42,
                999,
                [0x29764d4f9e47e59d, 0xe180a1c5d58b5c36, 0x83896ae62c190655],
            ),
            (
                43,
                0,
                [
                    0x1472566859d4bff5,
                    0xa5c38c885b3bec33,
                    0xc1756d3cceba3c5b_u64,
                ],
            ),
        ] {
            let mut rng = replica_rng(seed, replica);
            let values: [u64; 3] = std::array::from_fn(|_| rng.next_u64());
            assert_eq!(values, expected, "seed {seed}, replica {replica}");
        }
    }
}
