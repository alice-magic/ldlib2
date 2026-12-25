//! `ShardPlanTest` — which run takes which scenarios. Every run works it out by itself and nobody compares the
//! answers, so each name has to be with one of them, and all of them have to agree.
//!
//! `shardOf` is gone, for [`assign`] gives the shard of each. `Map.of()` and null are both no weights, and a map that
//! goes through its entries in another order is not to be had: [`Weights`] is sorted.
//!
//! Not repeated from `uitest::shard`: that one which is new is placed, that ties are broken by name, that a call is
//! like the last, that nothing gives nothing, and that one shard has it all.

use ldlib2::uitest::shard::{Weights, assign};

/// "The real durations from a 20-scenario run, which is what the balancing was tuned against."
const REAL: [(&str, u64); 20] = [
    ("ngt_wire_reroute", 9646),
    ("wiki_component_gallery", 9497),
    ("floating_view", 6523),
    ("ui_debugger", 6430),
    ("graph_lod", 6086),
    ("ui_debugger_window", 5940),
    ("editor_save_notification", 5662),
    ("ui_debugger_multi_window", 5222),
    ("wiki_captures", 5135),
    ("editor_pane_maximize", 3888),
    ("floating_scene", 3750),
    ("wiki_component_special", 3023),
    ("gizmo_rotate", 2991),
    ("resource_view_pinned_tab", 2874),
    ("sync_hooks", 2674),
    ("snake_hud", 2604),
    ("scroller_shift_axis", 2496),
    ("ngt_node_description", 1567),
    ("asset_browser_literal_names", 1490),
    ("window_tooltip_bounds", 1440),
];

fn weights() -> Weights {
    REAL.map(|(name, ms)| (name.to_owned(), ms)).into()
}

fn names() -> Vec<&'static str> {
    let mut names = REAL.map(|(name, _)| name).to_vec();
    names.sort_unstable();
    names
}

/// How long the slowest shard takes, which is how long everybody waits.
fn slowest(shards: &[usize], count: usize) -> u64 {
    let weights = weights();
    let mut loads = vec![0; count];
    for (name, shard) in names().into_iter().zip(shards) {
        loads[*shard] += weights[name];
    }
    loads.into_iter().max().unwrap()
}

/// `everyScenarioIsAssignedExactlyOnce` and `shardIndicesAreInRange`. That it is once is the type's; that nobody is
/// told a shard there is not, and that none is idle while there is work, is not.
#[test]
fn every_scenario_has_a_shard_and_every_shard_a_scenario() {
    for count in [1, 2, 3, 4, 5, 6, 8, 20, 32] {
        for weights in [Weights::new(), weights()] {
            let mut shards = assign(&names(), &weights, count);
            assert_eq!(shards.len(), REAL.len());
            shards.sort_unstable();
            shards.dedup();
            let used: Vec<_> = (0..count.min(REAL.len())).collect();
            assert_eq!(shards, used, "of {count}");
        }
    }
}

/// `moreShardsThanScenarios`, when nothing is known of any of them.
#[test]
fn a_shard_may_have_nothing_to_do() {
    let new = ["scenario_00", "scenario_01", "scenario_02"];
    let mut shards = assign(&new, &weights(), 8);
    shards.sort_unstable();
    assert_eq!(shards, [0, 1, 2]);
}

/// `weightedIsBetterBalancedThanRoundRobin`.
#[test]
fn weights_make_everybody_wait_less() {
    let total: u64 = REAL.iter().map(|(_, ms)| ms).sum();
    for count in [2, 3, 4, 6] {
        let weighted = slowest(&assign(&names(), &weights(), count), count);
        let in_turns = slowest(&assign(&names(), &Weights::new(), count), count);
        assert!(weighted <= in_turns, "{count}: {weighted} and {in_turns}");
        // The heaviest first is not the best there is, and within a quarter of it.
        let ideal = total / count as u64;
        assert!(weighted <= ideal * 5 / 4, "{count}: {weighted} of {ideal}");
    }
}
