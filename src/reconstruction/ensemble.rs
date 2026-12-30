//! Many networks that are all possible with the same totals, each one drawn from its own random stream.
//!
//! It is the only file that creates a random generator and the only one that works in parallel. The same binary on the same
//! machine gives the same bits with any number of threads.

use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::newton::{Amounts, Totals};
use super::ras::{
    check_settings, pairs, reconstruct_dense, Margins, NetworkShape, Problem, ReconstructedNetwork,
    ReconstructionError, ReconstructionReport,
};
use super::sparse::{Draw, Links};
use crate::contract::{Band, ConvergenceSummary, NetworkMethod, NetworkSummary, ReplicaCounts};

/// The most networks that a set can have. What is kept of each one takes about 100 MB, without what a run of the stress test
/// adds, and running out of memory would end the process without an error.
pub const MAX_ENSEMBLE_SIZE: usize = 1_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct NetworkSettings {
    pub seed: u64,
    /// How many networks, from 1 to [`MAX_ENSEMBLE_SIZE`].
    pub ensemble_size: usize,
    pub method: NetworkMethod,
    /// The error accepted in each node, as a share of its own total. Up to [`MAX_TOLERANCE`].
    ///
    /// [`MAX_TOLERANCE`]: crate::contract::MAX_TOLERANCE
    pub tolerance: f64,
    /// Rounds of RAS in the dense network, steps of Newton in a sparse one.
    pub max_iterations: usize,
}

impl NetworkSettings {
    fn check(&self) -> Result<(), ReconstructionError> {
        check_settings(self.tolerance, self.max_iterations)?;
        let setting = match self.method {
            _ if !(1..=MAX_ENSEMBLE_SIZE).contains(&self.ensemble_size) => "ensemble_size",
            NetworkMethod::Dense if self.ensemble_size != 1 => "ensemble_size",
            NetworkMethod::Sparse { target_density } if !(0.0..=1.0).contains(&target_density) => {
                "target_density"
            }
            _ => return Ok(()),
        };
        Err(ReconstructionError::InvalidSettings { setting })
    }
}

/// Why one network of the set did not come out. The others are not affected, and nobody draws a replacement.
#[derive(Debug, Clone, PartialEq, Error)]
#[error("network {replica}: {source}")]
pub struct ReplicaError {
    pub replica: usize,
    pub source: ReconstructionError,
}

/// Draws the networks of some totals. Each one is a function of the totals, the settings and its number.
#[derive(Debug)]
pub struct NetworkSampler {
    settings: NetworkSettings,
    source: Source,
}

#[derive(Debug)]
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
                let problem = Problem::for_a_sparse_network(margins);
                let possible = pairs(problem.active_institutions());
                let target = (target_density * possible as f64).round() as usize;
                // Whether there is a network is decided as in the dense one, with every amount in.
                let whole =
                    Problem::with_external_node(margins).at_the_limit(settings.tolerance)?;
                match problem.at_the_limit(settings.tolerance).unwrap_or(whole) {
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
            ..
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

    /// Draws the whole set in parallel and gives each network to `visit`, which returns what is worth keeping: the networks
    /// themselves are not kept. The results come in the order of the replicas, each with its value or its error.
    ///
    /// Whoever adds up the results has to do it in that order and outside the parallel part, or the last digits will depend
    /// on the threads.
    pub fn run<T: Send>(
        &self,
        visit: impl Fn(usize, &ReconstructedNetwork) -> T + Sync,
    ) -> Vec<Result<T, ReplicaError>> {
        (0..self.settings.ensemble_size)
            .into_par_iter()
            .map(|replica| match self.network(replica) {
                Ok(network) => Ok(visit(replica, &network)),
                Err(source) => Err(ReplicaError { replica, source }),
            })
            .collect()
    }
}

/// What the summary needs of each network. [`NetworkFigures::of`] is what to keep in [`NetworkSampler::run`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct NetworkFigures {
    pub shape: NetworkShape,
    pub report: ReconstructionReport,
}

impl NetworkFigures {
    pub fn of(network: &ReconstructedNetwork) -> Self {
        Self {
            shape: network.shape.clone(),
            report: network.report.clone(),
        }
    }
}

/// What the networks of a set look like: the blocks of the `EnsembleContagionSummary` 1.1 that do not depend on a shock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EnsembleNetworkSummary {
    pub replicas: ReplicaCounts,
    pub network: NetworkSummary,
    pub convergence: ConvergenceSummary,
}

/// Why there is nothing to summarize.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum SummaryError {
    #[error("no network came out. The first error was in {first}")]
    NoNetwork { first: ReplicaError },
    #[error("there are no networks to summarize")]
    Empty,
}

impl EnsembleNetworkSummary {
    /// Summarizes the results of [`NetworkSampler::run`], in their order.
    pub fn of(results: &[Result<NetworkFigures, ReplicaError>]) -> Result<Self, SummaryError> {
        let networks: Vec<&NetworkFigures> = results.iter().flatten().collect();
        let failures = || results.iter().filter_map(|result| result.as_ref().err());
        let no_network = || match failures().next() {
            Some(first) => SummaryError::NoNetwork {
                first: first.clone(),
            },
            None => SummaryError::Empty,
        };
        let band = |value: fn(&NetworkFigures) -> f64| {
            let values: Vec<f64> = networks.iter().map(|network| value(network)).collect();
            Band::of(&values)
        };
        let largest = |error: fn(&ReconstructionReport) -> f64| {
            networks
                .iter()
                .map(|network| error(&network.report))
                .fold(0.0, f64::max)
        };
        // What does not depend on the draw is the same in every network.
        let any = *networks.first().ok_or_else(no_network)?;
        Ok(Self {
            replicas: ReplicaCounts {
                requested: results.len(),
                completed: networks.len(),
                failed: results.len() - networks.len(),
            },
            network: NetworkSummary {
                active_institutions: any.shape.active_institutions,
                density: band(|network| network.shape.density).ok_or_else(no_network)?,
                reciprocity: band(|network| network.shape.reciprocity).ok_or_else(no_network)?,
                replicas_at_minimum_density: networks
                    .iter()
                    .filter(|network| network.shape.at_minimum_density)
                    .count(),
                interbank_gap_ratio: any.report.interbank_gap_ratio,
            },
            convergence: ConvergenceSummary {
                unconverged_replicas: failures()
                    .filter(|error| {
                        matches!(error.source, ReconstructionError::NotConverged { .. })
                    })
                    .count(),
                max_error_vs_total: largest(|report| {
                    report.max_row_error.max(report.max_column_error)
                }),
                max_error_vs_own_margin: largest(|report| report.max_error_vs_own_margin),
                institutions_below_floor: any.report.institutions_below_floor,
            },
        })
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
        // Frozen ChaCha8 per-replica stream values verified during design evaluation.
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
