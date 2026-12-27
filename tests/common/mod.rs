//! Random markets for the property tests.

use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;

/// Whole amounts, up to 10^12: their sums are exact, so the test can decide without rounding.
pub type Totals = (Vec<u64>, Vec<u64>);

fn amount() -> impl Strategy<Value = u64> {
    prop_oneof![1 => Just(0), 2 => 0..=1_000_000_000_000_u64]
}

fn side(banks: std::ops::RangeInclusive<usize>) -> impl Strategy<Value = Totals> {
    banks.prop_flat_map(|n| {
        (
            prop::collection::vec(amount(), n),
            prop::collection::vec(amount(), n),
        )
    })
}

/// Any market of 2 to `most_banks` banks, with or without a gap between both sides.
fn any_totals(most_banks: usize) -> impl Strategy<Value = Totals> {
    (side(2..=most_banks), any::<bool>()).prop_map(|((mut owed, mut lent), balanced)| {
        if balanced {
            let (borrowed, given) = (owed.iter().sum::<u64>(), lent.iter().sum::<u64>());
            owed[0] += given.saturating_sub(borrowed);
            lent[1] += borrowed.saturating_sub(given);
        }
        (owed, lent)
    })
}

/// A bank that owes and is owed almost the whole total: at the limit, a hair away or some way below it.
fn totals_near_the_limit() -> impl Strategy<Value = Totals> {
    let step = prop_oneof![
        3 => Just(0_i64),
        2 => -3..=3_i64,
        2 => -1_000_000..=1_000_000_i64,
        2 => -100_000_000_000..=0_i64,
    ];
    (side(1..=6), step.clone(), step).prop_map(|((mut owed, mut lent), to_owed, to_lent)| {
        let hub_owed = lent.iter().sum::<u64>().saturating_add_signed(to_owed);
        let hub_lent = owed.iter().sum::<u64>().saturating_add_signed(to_lent);
        owed.push(hub_owed);
        lent.push(hub_lent);
        (owed, lent)
    })
}

/// Three quarters of any market, and a quarter near the limit.
pub fn totals(most_banks: usize) -> impl Strategy<Value = Totals> {
    prop_oneof![3 => any_totals(most_banks), 1 => totals_near_the_limit()]
}

pub fn as_f64(side: &[u64], scale: f64) -> Vec<f64> {
    side.iter().map(|amount| *amount as f64 * scale).collect()
}

/// 10,000 cases. One that fails is written to `regressions`, which stays in git.
pub fn config(regressions: &'static str) -> ProptestConfig {
    ProptestConfig {
        cases: 10_000,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(regressions))),
        ..ProptestConfig::default()
    }
}
