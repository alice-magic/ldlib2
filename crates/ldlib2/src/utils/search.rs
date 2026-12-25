//! `utils.search` — running a search off the calling thread, where only the latest one counts.
//!
//! A search box starts a search on every keystroke. [`SearchEngine`] gives each its own thread and
//! drops whatever an overtaken one still has to say.
//!
//! # What replaced what
//!
//! - `Thread.interrupt()` has no Rust counterpart, since a thread cannot be stopped from outside. The
//!   Java searches poll `Thread.currentThread().isInterrupted()` between candidates, and here they
//!   ask the [`ResultSink`] they were given instead. It is a flag, so unlike an interrupt it does not
//!   wake a search that is blocked.
//! - `IResultHandler` is a `Consumer` under another name. The engine takes a closure for it, and
//!   what a search is handed is the [`ResultSink`].
//! - The virtual thread is an ordinary one. That costs more to start, which a keystroke can afford.
//! - A search that throws is logged in Java. A search that panics reaches the panic hook, which
//!   prints it, and takes only its own thread down.
//! - `dispose()` also runs when the engine is dropped.
//!
//! As in Java, results arrive **on the search thread**, and one that was already on its way when its
//! search was overtaken still arrives.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{Builder, JoinHandle};

/// `search.ISearch` — something that can be searched. Any matching closure is one.
pub trait ISearch<T>: Send + Sync {
    /// Finds what matches `word` and hands each result to `results`. Worth returning from early once
    /// [`ResultSink::accept`] or [`ResultSink::is_cancelled`] says nobody is listening.
    fn search(&self, word: &str, results: &ResultSink<'_, T>);
}

impl<T, F> ISearch<T> for F
where
    F: Fn(&str, &ResultSink<'_, T>) + Send + Sync,
{
    fn search(&self, word: &str, results: &ResultSink<'_, T>) {
        self(word, results);
    }
}

/// `search.IResultHandler`, as a running search sees it.
pub struct ResultSink<'a, T> {
    cancelled: &'a AtomicBool,
    result: &'a dyn Fn(T),
}

impl<T> ResultSink<'_, T> {
    /// `acceptResult` — delivers one result. Returns `false`, dropping it, once the search has been
    /// overtaken or disposed of.
    pub fn accept(&self, result: T) -> bool {
        if self.is_cancelled() {
            return false;
        }
        (self.result)(result);
        true
    }

    /// `Thread.currentThread().isInterrupted()` — for a search that goes a long time between results.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// The search running now, or the last one to have finished.
struct Running {
    cancelled: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// `search.SearchEngine`.
pub struct SearchEngine<T> {
    search: Arc<dyn ISearch<T>>,
    result: Arc<dyn Fn(T) + Send + Sync>,
    current: Option<Running>,
}

impl<T: 'static> SearchEngine<T> {
    /// An engine that runs `search` and passes what it finds to `result`, on the search's thread.
    pub fn new(
        search: impl ISearch<T> + 'static,
        result: impl Fn(T) + Send + Sync + 'static,
    ) -> Self {
        Self {
            search: Arc::new(search),
            result: Arc::new(result),
            current: None,
        }
    }

    /// `searchWord` — starts a search, overtaking the one before it.
    ///
    /// # Errors
    ///
    /// When the system cannot start another thread. The earlier search is cancelled regardless.
    pub fn search_word(&mut self, word: impl Into<String>) -> io::Result<()> {
        self.dispose();
        let word = word.into();
        let cancelled = Arc::new(AtomicBool::new(false));
        let thread = Builder::new().name("ldlib2-search".into()).spawn({
            let cancelled = Arc::clone(&cancelled);
            let search = Arc::clone(&self.search);
            let result = Arc::clone(&self.result);
            move || {
                let sink = ResultSink {
                    cancelled: &cancelled,
                    result: &*result,
                };
                search.search(&word, &sink);
            }
        })?;
        self.current = Some(Running { cancelled, thread });
        Ok(())
    }
}

impl<T> SearchEngine<T> {
    /// `isSearching`.
    pub fn is_searching(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|running| !running.thread.is_finished())
    }

    /// `dispose` — cancels the running search, if there is one. The engine can be used again.
    pub fn dispose(&mut self) {
        if let Some(running) = self.current.take() {
            running.cancelled.store(true, Ordering::Release);
        }
    }
}

impl<T> Drop for SearchEngine<T> {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, channel};

    /// A search that reports its word, waits for the gate when the word is `"slow"`, and records
    /// whether its result was wanted.
    struct Gated {
        engine: SearchEngine<String>,
        open_gate: Sender<()>,
        results: Receiver<String>,
        wanted: Receiver<(String, bool)>,
    }

    fn gated() -> Gated {
        let (open_gate, gate) = channel();
        let (send_result, results) = channel();
        let (send_wanted, wanted) = channel();
        let gate = Mutex::new(gate);
        let search = move |word: &str, sink: &ResultSink<'_, String>| {
            if word == "slow" {
                gate.lock().unwrap().recv().unwrap();
            }
            let accepted = sink.accept(word.to_uppercase());
            assert_eq!(sink.is_cancelled(), !accepted);
            send_wanted.send((word.to_owned(), accepted)).unwrap();
        };
        Gated {
            engine: SearchEngine::new(search, move |found| send_result.send(found).unwrap()),
            open_gate,
            results,
            wanted,
        }
    }

    /// Waits for the current search to end without cancelling it.
    fn join<T>(engine: &mut SearchEngine<T>) -> std::thread::Result<()> {
        engine.current.take().unwrap().thread.join()
    }

    #[test]
    fn results_arrive_in_the_order_they_are_found() {
        let (send, results) = channel();
        let words = ["stone", "dirt", "sandstone"];
        let mut engine = SearchEngine::new(
            move |word: &str, sink: &ResultSink<'_, &'static str>| {
                for candidate in words.iter().filter(|candidate| candidate.contains(word)) {
                    sink.accept(candidate);
                }
            },
            move |found| send.send(found).unwrap(),
        );
        engine.search_word("stone").unwrap();
        join(&mut engine).unwrap();
        assert_eq!(
            results.try_iter().collect::<Vec<_>>(),
            ["stone", "sandstone"]
        );
    }

    #[test]
    fn an_overtaken_search_is_told_to_stop_and_its_results_are_dropped() {
        let mut gated = gated();
        gated.engine.search_word("slow").unwrap();
        gated.engine.search_word("fast").unwrap();
        assert_eq!(gated.wanted.recv().unwrap(), ("fast".into(), true));

        gated.open_gate.send(()).unwrap();
        assert_eq!(gated.wanted.recv().unwrap(), ("slow".into(), false));
        assert_eq!(gated.results.try_iter().collect::<Vec<_>>(), ["FAST"]);
    }

    #[test]
    fn searching_lasts_as_long_as_the_search() {
        let mut gated = gated();
        assert!(!gated.engine.is_searching());
        gated.engine.search_word("slow").unwrap();
        assert!(gated.engine.is_searching());

        gated.open_gate.send(()).unwrap();
        while gated.engine.is_searching() {
            std::thread::yield_now();
        }
        assert_eq!(gated.results.recv().unwrap(), "SLOW");
    }

    #[test]
    fn disposing_and_dropping_both_cancel() {
        let mut gated = gated();
        gated.engine.search_word("slow").unwrap();
        gated.engine.dispose();
        assert!(!gated.engine.is_searching());
        gated.open_gate.send(()).unwrap();
        assert_eq!(gated.wanted.recv().unwrap(), ("slow".into(), false));

        gated.engine.search_word("slow").unwrap();
        drop(gated.engine);
        gated.open_gate.send(()).unwrap();
        assert_eq!(gated.wanted.recv().unwrap(), ("slow".into(), false));
        assert!(gated.results.recv().is_err(), "neither search delivered");
    }

    #[test]
    fn a_panicking_search_leaves_the_engine_usable() {
        let (send, results) = channel();
        let mut engine = SearchEngine::new(
            |word: &str, sink: &ResultSink<'_, usize>| {
                assert!(!word.is_empty(), "this panic is part of the test");
                sink.accept(word.len());
            },
            move |found| send.send(found).unwrap(),
        );
        engine.search_word("").unwrap();
        assert!(join(&mut engine).is_err());
        assert!(!engine.is_searching());

        engine.search_word("four").unwrap();
        join(&mut engine).unwrap();
        assert_eq!(results.recv().unwrap(), 4);
    }
}
