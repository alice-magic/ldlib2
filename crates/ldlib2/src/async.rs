//! `com.lowdragmc.lowdraglib2.async` — work done next to the server, a period at a time.
//!
//! An [`AsyncLogic`] is called again and again on a thread that is not the server's, and what it finds out
//! gets to the server's own once the period ends, as a [`PeriodTask`]. Each level has an
//! [`AsyncThreadData`], which [`Server::level`] gives.
//!
//! # The thread local is an argument
//!
//! `AsyncThreadData.PERIOD_TASKS` is a `ThreadLocal`, so that whatever a logic calls, however deep, can add to
//! the period it is in, and can ask whether it is in one: `isThreadService`. Whoever is not gets a null, and
//! has to do it another way. Here a logic is given its [`Period`] and hands it on. Who has one is in a
//! period, and nobody can ask outside of one.
//!
//! # A period begins with a tick
//!
//! In Java a clock starts one every 50 ms, which is a tick. That it goes on when the server does not is why it
//! has to ask whether the server is about to stop, or saving, and may still be wrong a moment later.
//! [`Server::tick`] starts them here, and there is no tick at such a time. So `isServerNotSafe`, `serverSafe`
//! and `RejectedExecutionException` are gone.
//!
//! What a period has for the server is done with the next tick after it ended. What a server does not get to, it
//! does not do later: a period that takes longer than a tick has one waiting behind it and not more, where Java's
//! clock makes up for all of them.
//!
//! # What cannot go here
//!
//! What syncs itself, which is what Java has this for. A managed object is an `Rc`, and its fields are read by
//! closures that [belong to one thread](crate::syncdata). Whoever has the objects calls
//! [`SyncPacketBatch::sync`](crate::syncdata::SyncPacketBatch::sync) for each in every tick, and
//! [`send`](crate::syncdata::SyncPacketBatch::send) at the end of it. The compiler sees to it: a logic is
//! `Send` and `Sync`.
//!
//! # Deviations
//!
//! - The thread is not interrupted when it is no longer needed. It ends after the period it is in, and what
//!   comes of that one is done with a later tick. Only when the level is gone by then does it go nowhere.
//! - Logics run in the order in which they were added.
//! - Periods are counted from zero, and not from the lowest `long`.
//! - It is no `SavedData`. Java saves nothing in it either: that is how it is found again.

use std::any::Any;
use std::collections::BTreeSet;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::Builder;

use crate::core::Server;
use crate::utils::data::BlockPos;

/// `IAsyncLogic` — something to do in every period. Any matching closure is one.
pub trait AsyncLogic: Send + Sync {
    /// `asyncTick`.
    fn async_tick(&self, period: &mut Period);
}

impl<F: Fn(&mut Period) + Send + Sync> AsyncLogic for F {
    fn async_tick(&self, period: &mut Period) {
        self(period);
    }
}

/// `AsyncThreadData.PeriodTask` — what a period gathers for the server's thread.
pub trait PeriodTask: Any + Send {
    /// `run`, after the period, on the server's thread. `level` is the one the period was for.
    fn run(self: Box<Self>, server: &mut Server, level: &str);
}

type Logics = Vec<Arc<dyn AsyncLogic>>;
type Tasks = Vec<Box<dyn PeriodTask>>;

/// `PERIOD_TASKS` and `periodID` — the period a logic is called in.
#[derive(Default)]
pub struct Period {
    id: u64,
    tasks: Tasks,
}

impl Period {
    /// `periodID`. One more in every period.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// `periodTask` — the period's task of this type, made when it is first asked for. They run in the order
    /// they were made. In Java a task has a key besides, for which the library always takes its class.
    pub fn task<T: PeriodTask + Default>(&mut self) -> &mut T {
        let mut tasks = self.tasks.iter();
        let index = tasks.position(|task| (&**task as &dyn Any).is::<T>());
        let index = index.unwrap_or_else(|| {
            self.tasks.push(Box::new(T::default()));
            self.tasks.len() - 1
        });
        let task: &mut dyn Any = &mut *self.tasks[index];
        task.downcast_mut().expect("it was found by its type")
    }

    /// `deferSetChanged` — tells the game that the block there changed, once, however many ask for it.
    pub fn defer_set_changed(&mut self, pos: BlockPos) {
        self.task::<ChangedBlockEntities>().0.insert(pos.into());
    }

    /// `searchingTask` — every logic once.
    fn run(id: u64, logics: &Logics) -> Self {
        let mut period = Self {
            id,
            ..Self::default()
        };
        for logic in logics {
            contained(|| logic.async_tick(&mut period));
        }
        period
    }
}

/// `ChangedBlockEntities`.
#[derive(Default)]
struct ChangedBlockEntities(BTreeSet<[i32; 3]>);

impl PeriodTask for ChangedBlockEntities {
    fn run(self: Box<Self>, server: &mut Server, level: &str) {
        for pos in self.0 {
            server.host().set_changed(level, pos.into());
        }
    }
}

/// `catch (Throwable)` — one that panics does not take the others with it. The panic hook has printed it by
/// then, so nothing is said here.
pub(crate) fn contained(body: impl FnOnce()) {
    let _ = catch_unwind(AssertUnwindSafe(body));
}

/// What begins a period, which is its number. The thread ends when this is dropped.
type Begin = SyncSender<u64>;

/// `createExecutorService` — a thread that runs `logics` whenever a period begins.
fn start(level: &str, logics: &Arc<Mutex<Logics>>, finish: &Sender<Tasks>) -> io::Result<Begin> {
    let (begin, periods) = sync_channel(1);
    let (logics, finish) = (Arc::clone(logics), finish.clone());
    let thread = Builder::new().name(format!("ldlib2-async {level}"));
    thread.spawn(move || {
        for id in periods {
            // Not locked while they run, for that may take long.
            let logics = locked(&logics).clone();
            let period = Period::run(id, &logics);
            if finish.send(period.tasks).is_err() {
                return;
            }
        }
    })?;
    Ok(begin)
}

/// A list of logics is whole at any time, so it does not matter who panicked with it.
fn locked(logics: &Mutex<Logics>) -> MutexGuard<'_, Logics> {
    logics.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `AsyncThreadData` — the logics of a level, and a thread for them while there are any.
pub struct AsyncThreadData {
    level: String,
    logics: Arc<Mutex<Logics>>,
    begin: Option<Begin>,
    /// What came of the periods, whichever thread they were on.
    finish: Sender<Tasks>,
    finished: Receiver<Tasks>,
    next_period: u64,
}

impl AsyncThreadData {
    /// Without a logic, and so without a thread.
    pub fn new(level: impl Into<String>) -> Self {
        let (finish, finished) = channel();
        Self {
            level: level.into(),
            logics: Arc::default(),
            begin: None,
            finish,
            finished,
            next_period: 0,
        }
    }

    /// `addAsyncLogic`. One that was added twice runs twice in a period, until it was removed as often.
    ///
    /// # Errors
    ///
    /// When it is the first, and the system cannot start a thread for it. It is not added then.
    pub fn add(&mut self, logic: Arc<dyn AsyncLogic>) -> io::Result<()> {
        if self.begin.is_none() {
            self.begin = Some(start(&self.level, &self.logics, &self.finish)?);
        }
        locked(&self.logics).push(logic);
        Ok(())
    }

    /// `removeAsyncLogic`. A period that has begun may still run it. False when it is not there.
    pub fn remove(&mut self, logic: &Arc<dyn AsyncLogic>) -> bool {
        let is_it = |other: &Arc<_>| ptr::addr_eq(Arc::as_ptr(other), Arc::as_ptr(logic));
        let mut logics = locked(&self.logics);
        let index = logics.iter().position(is_it);
        if let Some(index) = index {
            logics.remove(index);
        }
        if logics.is_empty() {
            self.begin = None;
        }
        index.is_some()
    }

    /// `getPeriodID` — of the period that begins next.
    pub fn next_period(&self) -> u64 {
        self.next_period
    }

    /// `executorService != null`.
    pub fn is_running(&self) -> bool {
        self.begin.is_some()
    }

    /// What the periods that ended since the last time have for the server.
    pub(crate) fn take_ended(&mut self) -> Tasks {
        self.finished.try_iter().flatten().collect()
    }

    /// Begins a period, if there is a thread for it and not one waiting already.
    pub(crate) fn begin(&mut self) {
        let begin = self.begin.as_ref();
        if begin.is_some_and(|begin| begin.try_send(self.next_period).is_ok()) {
            self.next_period += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::core::fixture::TestServerHost;

    /// Long enough for any machine, and only waited for when a test fails.
    const PATIENCE: Duration = Duration::from_secs(20);

    /// A logic that says in which period it was called, and the other end.
    fn told() -> (Arc<dyn AsyncLogic>, Receiver<u64>) {
        let (say, heard) = channel();
        let say = Mutex::new(say);
        let logic = move |period: &mut Period| {
            // Nobody may be listening any more.
            let _ = say.lock().unwrap().send(period.id());
        };
        (Arc::new(logic), heard)
    }

    /// Ticks, and waits for that period to end.
    fn whole_tick(data: &mut AsyncThreadData) -> Tasks {
        data.begin();
        data.finished.recv_timeout(PATIENCE).unwrap()
    }

    #[test]
    fn a_logic_runs_once_per_add_until_it_is_removed_as_often() {
        let mut data = AsyncThreadData::new("test");
        let (logic, heard) = told();
        let runs = |data: &mut AsyncThreadData| {
            whole_tick(data);
            heard.try_iter().collect::<Vec<_>>()
        };
        for _ in 0..2 {
            data.add(Arc::clone(&logic)).unwrap();
        }
        assert_eq!(runs(&mut data), [0, 0]);
        assert_eq!(runs(&mut data), [1, 1]);
        assert!(data.remove(&logic) && data.is_running());
        assert_eq!(runs(&mut data), [2]);
        assert!(data.remove(&logic) && !data.is_running());
        assert!(!data.remove(&logic));
        data.begin();
        assert_eq!(data.next_period(), 3);
        // The count goes on with the next thread.
        data.add(logic).unwrap();
        whole_tick(&mut data);
        assert_eq!(heard.try_iter().collect::<Vec<_>>(), [3]);
    }

    #[test]
    fn a_logic_that_is_removed_before_a_tick_never_runs() {
        let mut server = Server::new(TestServerHost::default());
        let (logic, heard) = told();
        server.level("overworld").add(Arc::clone(&logic)).unwrap();
        assert!(server.level("overworld").remove(&logic));
        for _ in 0..3 {
            server.tick();
        }
        drop((logic, server));
        // With the logic gone, there is nobody left who could still say something.
        let gone = RecvTimeoutError::Disconnected;
        assert_eq!(heard.recv_timeout(PATIENCE), Err(gone));
    }

    #[test]
    fn a_slow_period_has_one_behind_it_and_not_more() {
        let mut data = AsyncThreadData::new("test");
        let (entered, is_in) = channel();
        let (open, gate) = channel::<()>();
        let ends = Mutex::new((entered, gate));
        let logic = move |period: &mut Period| {
            let (entered, gate) = &*ends.lock().unwrap();
            entered.send(period.id()).unwrap();
            // An error is the end of the test, and lets it through.
            let _ = gate.recv();
        };
        data.add(Arc::new(logic)).unwrap();
        data.begin();
        assert_eq!(is_in.recv_timeout(PATIENCE), Ok(0));
        for _ in 0..5 {
            data.begin();
        }
        assert_eq!(data.next_period(), 2);
        drop(open);
        assert_eq!(is_in.recv_timeout(PATIENCE), Ok(1));
    }

    #[test]
    fn a_logic_that_is_removed_does_not_run_in_the_period_that_waits() {
        let mut data = AsyncThreadData::new("test");
        let (entered, is_in) = channel();
        let (open, gate) = channel::<()>();
        let ends = Mutex::new((entered, gate));
        let slow = move |period: &mut Period| {
            let (entered, gate) = &*ends.lock().unwrap();
            entered.send(period.id()).unwrap();
            let _ = gate.recv();
        };
        let (logic, heard) = told();
        data.add(Arc::new(slow)).unwrap();
        data.add(Arc::clone(&logic)).unwrap();
        data.begin();
        is_in.recv_timeout(PATIENCE).unwrap();
        data.begin();
        assert!(data.remove(&logic));
        drop(open);
        for _ in 0..2 {
            data.finished.recv_timeout(PATIENCE).unwrap();
        }
        assert_eq!(data.next_period(), 2);
        assert_eq!(heard.try_iter().collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn what_a_period_gathered_is_done_though_its_logic_is_gone() {
        let host = TestServerHost::default();
        let mut server = Server::new(host.clone());
        let (say, heard) = channel();
        let say = Mutex::new(say);
        let logic: Arc<dyn AsyncLogic> = Arc::new(move |period: &mut Period| {
            period.defer_set_changed(BlockPos::ZERO);
            let _ = say.lock().unwrap().send(());
        });
        let one_period = |server: &mut Server| {
            server.level("nether").add(Arc::clone(&logic)).unwrap();
            server.level("nether").begin();
            heard.recv_timeout(PATIENCE).unwrap();
            assert!(server.level("nether").remove(&logic));
        };
        one_period(&mut server);
        // It ended, or is about to.
        let end = Instant::now() + PATIENCE;
        while host.changed.borrow().is_empty() && Instant::now() < end {
            server.tick();
            std::thread::yield_now();
        }
        assert_eq!(host.changed.borrow().len(), 1);

        // And when the level goes, if the period has ended.
        one_period(&mut server);
        let data = server.level("nether");
        let tasks = data.finished.recv_timeout(PATIENCE).unwrap();
        data.finish.send(tasks).unwrap();
        assert!(server.unload_level("nether"));
        assert_eq!(host.changed.borrow().len(), 2);
    }

    /// Counts how often it was asked for.
    #[derive(Default)]
    struct Counted(usize);

    static COUNTED: AtomicUsize = AtomicUsize::new(0);

    impl PeriodTask for Counted {
        fn run(self: Box<Self>, _: &mut Server, _: &str) {
            COUNTED.fetch_add(self.0, Ordering::Relaxed);
        }
    }

    #[derive(Default)]
    struct Failing;

    impl PeriodTask for Failing {
        fn run(self: Box<Self>, _: &mut Server, _: &str) {
            panic!("expected by the test");
        }
    }

    #[test]
    fn a_task_is_one_per_period_and_a_failing_one_leaves_the_others() {
        let logics: Logics = vec![
            Arc::new(|period: &mut Period| {
                period.task::<Failing>();
                period.task::<Counted>().0 += 1;
            }),
            Arc::new(|_: &mut Period| panic!("expected by the test")),
            Arc::new(|period: &mut Period| period.task::<Counted>().0 += 1),
        ];
        let period = Period::run(7, &logics);
        assert_eq!((period.id(), period.tasks.len()), (7, 2));
        let mut server = Server::new(TestServerHost::default());
        server.run_tasks("overworld", period.tasks);
        assert_eq!(COUNTED.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_block_is_marked_changed_once_and_on_the_thread_of_the_server() {
        let host = TestServerHost::default();
        let mut server = Server::new(host.clone());
        let logic = |period: &mut Period| {
            for x in [4, 2, 4] {
                period.defer_set_changed(BlockPos::new(x, 0, 0));
            }
        };
        server.level("nether").add(Arc::new(logic)).unwrap();
        let tasks = whole_tick(server.level("nether"));
        assert!(host.changed.borrow().is_empty(), "the period only gathers");
        server.run_tasks("nether", tasks);
        let nether = |x| ("nether".to_owned(), BlockPos::new(x, 0, 0));
        assert_eq!(*host.changed.borrow(), [nether(2), nether(4)]);
    }
}
