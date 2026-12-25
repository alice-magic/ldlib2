//! `ParallelTestOrchestratorTest` — what a shard is told of the run it is part of.
//!
//! In spite of its name nothing in it runs in parallel. It is about a list of `-P…` for a Gradle build, which
//! "inherits none of the parent's project properties", and in which two were once missing: every shard ran
//! everything, at half the size.
//!
//! The orchestrator is not ported, and the header of `uitest::shard` says why: `cargo test` has threads already, and
//! what it cannot do is run on several machines. So the list is what somebody writes into the environment of each,
//! and [`RunConfig::parse`] reads it. What is asked here is what Java's test asks, at that end. That the shards then
//! run everything once between them is `uitest::tests::selecting`.
//!
//! Dropped are `inputMode` and `watchdogSec`, which are about a real mouse and a game that hangs, and
//! `headlessIsOptional`: there is nothing but headless. The last would catch a run that opens a window on a machine
//! without a screen.

use ldlib2::math::Size;
use ldlib2::uitest::{RunConfig, Shard};

fn told(variables: &[(&str, &str)]) -> RunConfig {
    let parsed = RunConfig::parse(|name| {
        let name = name.strip_prefix("LDLIB2_UITEST_")?;
        let found = variables.iter().find(|(own, _)| *own == name)?;
        Some(found.1.to_owned())
    });
    parsed.unwrap().unwrap()
}

/// `theSelectionIsForwarded` and `theEnvironmentIsForwarded`: all shards are told the same but for which they are.
#[test]
fn a_shard_differs_from_the_whole_run_in_nothing_else() {
    let all = [
        ("RUN", "group:mine"),
        ("EXCLUDE", "slow_one"),
        ("WINDOW", "3840x2160"),
        ("GUI_SCALE", "2"),
    ];
    let whole = told(&all);
    assert!(whole.matches("any", "mine", &[]) && !whole.matches("slow_one", "mine", &[]));
    assert!(!whole.matches("any", "yours", &[]));
    assert_eq!(whole.window, Size::of(3840, 2160));
    for index in 0..4 {
        let shard = format!("{index}/4");
        let own = [&all[..], &[("SHARD", &*shard)]].concat();
        let expected = RunConfig {
            shard: Some(Shard { index, count: 4 }),
            ..whole.clone()
        };
        assert_eq!(told(&own), expected);
    }
}

/// `blankOptionsAreOmitted`: to exclude nothing is not to exclude what has no name.
#[test]
fn what_is_blank_was_not_said() {
    let blank = [
        ("RUN", "all"),
        ("EXCLUDE", "  "),
        ("WINDOW", ""),
        ("GUI_SCALE", " "),
        ("SHARD", ""),
    ];
    assert_eq!(told(&blank), RunConfig::default());
}

/// `aSelectionIsOneArgument`, with everything in it.
#[test]
fn a_selection_is_read_whole() {
    let selection = told(&[("RUN", "a,b,group:c")]).selection;
    assert_eq!(selection.text(), "a,b,group:c");
    let is_in = |name, group| selection.matches(name, group, &[]);
    assert!(is_in("a", "") && is_in("b", "") && is_in("x", "c") && !is_in("c", ""));
}
