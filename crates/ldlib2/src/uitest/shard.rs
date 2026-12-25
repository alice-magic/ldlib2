//! `ShardPlan` and `ShardWeights` — splitting a list of scenarios between several runs.
//!
//! # Why there are no threads
//!
//! `par` and `proc` start one Gradle build for each shard, wait for them and kill what is left. A shard is a
//! game there, with half a minute of loading and a world of its own, so four at once save minutes. Here a
//! scenario takes milliseconds and `cargo test` runs the tests around it in parallel already. A pool of
//! threads in here would compete with that one for the same processors, and none of `ParallelTestOrchestrator`
//! and `ChildBuilds` is ported.
//!
//! What `cargo test` does not do is split a suite between *machines*. So the plan is kept: each machine is
//! told its [`Shard`], works out the same split on its own, and
//! [`RunReport::merge`](super::RunReport::merge) proves that they agreed.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::str::FromStr;

use super::report::Failure;

/// `ldlib2.uitest.shard` — which slice of the selection a run takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shard {
    /// Counted from zero.
    pub index: usize,
    /// How many there are.
    pub count: usize,
}

impl FromStr for Shard {
    type Err = Failure;

    /// Reads `<index>/<count>`. An index past the end is refused: a run that took everything instead would
    /// have each scenario counted several times over.
    fn from_str(text: &str) -> Result<Self, Failure> {
        let shard = text.split_once('/').and_then(|(index, count)| {
            Some(Self {
                index: index.trim().parse().ok()?,
                count: count.trim().parse().ok()?,
            })
        });
        shard
            .filter(|shard| shard.index < shard.count)
            .ok_or_else(|| Failure::new(format!("'{text}' is no shard; one is <index>/<count>")))
    }
}

/// `ShardWeights` — how long each scenario took before, in milliseconds. It has
/// [`RunReport::durations`](super::RunReport::durations) in it, and to know of several runs is to `extend` it
/// with those of each.
pub type Weights = BTreeMap<String, u64>;

/// What a scenario is taken to cost when nothing is known of any.
const UNKNOWN_WEIGHT: u64 = 3_000;

/// `ShardPlan.assign` — the shard of each name, in their order.
///
/// The heaviest first, each to whichever shard has the least so far, which is within a few percent of the
/// best there is. Without weights they take turns. The answer depends on nothing but the arguments, so runs
/// that are given the same names in the same order agree without speaking to each other. One that is not in
/// `weights` counts as the median of those that are: it has to go somewhere.
pub fn assign(names: &[&str], weights: &Weights, count: usize) -> Vec<usize> {
    // Any more have nothing to do.
    let count = count.min(names.len());
    if count < 2 {
        return vec![0; names.len()];
    }
    if weights.is_empty() {
        return (0..names.len()).map(|at| at % count).collect();
    }
    let mut known: Vec<u64> = weights.values().copied().filter(|ms| *ms > 0).collect();
    known.sort_unstable();
    let median = known.get(known.len() / 2).copied();
    let weigh = |name: &str| match weights.get(name) {
        Some(ms) if *ms > 0 => *ms,
        _ => median.unwrap_or(UNKNOWN_WEIGHT),
    };

    let mut order: Vec<usize> = (0..names.len()).collect();
    // By name where two weigh the same, or two runs could disagree.
    order.sort_by_key(|at| (Reverse(weigh(names[*at])), names[*at]));
    let mut loads = vec![0_u64; count];
    let mut shards = vec![0; names.len()];
    for at in order {
        let lightest = (0..count).min_by_key(|shard| loads[*shard]).unwrap_or(0);
        loads[lightest] = loads[lightest].saturating_add(weigh(names[at]));
        shards[at] = lightest;
    }
    shards
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weights(of: &[(&str, u64)]) -> Weights {
        of.iter().map(|(name, ms)| ((*name).into(), *ms)).collect()
    }

    #[test]
    fn one_shard_has_it_all() {
        let names = ["a", "b", "c"];
        for count in [0, 1] {
            assert_eq!(assign(&names, &Weights::new(), count), [0, 0, 0]);
            assert_eq!(assign(&names, &weights(&[("a", 9)]), count), [0, 0, 0]);
        }
        assert!(assign(&[], &Weights::new(), 3).is_empty());
        assert_eq!("0/1".parse(), Ok(Shard { index: 0, count: 1 }));
    }

    #[test]
    fn without_weights_they_take_turns() {
        let names = ["a", "b", "c", "d", "e"];
        assert_eq!(assign(&names, &Weights::new(), 2), [0, 1, 0, 1, 0]);
        // More shards than names leaves some with nothing.
        assert_eq!(assign(&names[..2], &Weights::new(), 4), [0, 1]);
        assert_eq!(
            assign(&names[..2], &weights(&[("a", 1)]), usize::MAX).len(),
            2
        );
    }

    #[test]
    fn the_slowest_do_not_end_up_together() {
        let names = ["a", "b", "c", "d"];
        let known = weights(&[("a", 100), ("b", 10), ("c", 90), ("d", 20)]);
        // 100 and 10 against 90 and 20. Taking turns would be 190 against 30.
        assert_eq!(assign(&names, &known, 2), [0, 0, 1, 1]);
    }

    #[test]
    fn one_that_is_new_is_placed_like_any_other() {
        let known = weights(&[("a", 10), ("b", 0), ("c", 30), ("d", 20)]);
        // The median of 10, 20 and 30, for `b` was never timed and `new` is not known at all.
        let shards = assign(&["a", "b", "c", "d", "new"], &known, 5);
        let mut sorted = shards.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, [0, 1, 2, 3, 4], "{shards:?}");
        assert_eq!(assign(&["x", "y"], &weights(&[("z", 0)]), 2), [0, 1]);
    }

    #[test]
    fn the_same_names_are_split_the_same_way() {
        let names = ["b", "a", "d", "c"];
        let even = weights(&[("a", 5), ("b", 5), ("c", 5), ("d", 5)]);
        let shards = assign(&names, &even, 2);
        assert_eq!(shards, [1, 0, 1, 0], "by name, whatever order they are in");
        assert_eq!(shards, assign(&names, &even, 2));
    }
}
