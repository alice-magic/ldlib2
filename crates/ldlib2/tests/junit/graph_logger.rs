//! `GraphLoggerTest` — what is wrong with a graph, the worst first.
//!
//! `info`, `warning` and `error` are one method with a level. The context, any object in Java, is the element the
//! message is about. There is no `clear`: a graph that is checked again gets a new logger.

use ldlib2::nodegraph::ElementId;
use ldlib2::nodegraph::graph::{GraphLogger, LogEntry, LogLevel};
use uuid::Uuid;

/// `sortsEntriesByLevelAndKeepsInsertionOrderWithinSameLevel`.
#[test]
fn the_worst_comes_first_and_the_rest_as_it_came() {
    use LogLevel::{Error, Info, Warning};
    let mut log = GraphLogger::default();
    for (level, message) in [
        (Info, "info 1"),
        (Warning, "warning 1"),
        (Error, "error 1"),
        (Warning, "warning 2"),
        (Info, "info 2"),
    ] {
        log.log(level, message, None);
    }
    let sorted = log.sorted_entries().into_iter();
    let sorted: Vec<_> = sorted.map(|own| (own.level, &*own.message)).collect();
    let expected = [
        (Error, "error 1"),
        (Warning, "warning 1"),
        (Warning, "warning 2"),
        (Info, "info 1"),
        (Info, "info 2"),
    ];
    assert_eq!(sorted, expected);
}

/// `storesOptionalContextOnEntries`: the same words about two elements are two messages.
#[test]
fn a_message_says_what_it_is_about() {
    let mut log = GraphLogger::default();
    assert!(log.is_empty());
    let about = [1, 2].map(|id| Some(ElementId::Model(Uuid::from_u128(id))));
    for element in about.clone() {
        log.log(LogLevel::Error, "error", element);
    }
    let elements = log.entries().iter().map(|LogEntry { element, .. }| element);
    assert_eq!(elements.cloned().collect::<Vec<_>>(), about);
}
