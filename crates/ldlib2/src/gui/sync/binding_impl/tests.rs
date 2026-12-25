use std::rc::Rc;

use super::super::UISyncManager;
use super::*;
use crate::networking::UiPacket;

type Log = Rc<RefCell<Vec<String>>>;

/// Every hook of `TestSyncHooks.Tally`.
fn with_hooks(builder: DataBindingBuilder<i32>, log: &Log) -> DataBindingBuilder<i32> {
    let note = |what: &'static str| {
        let log = Rc::clone(log);
        move |value: &i32| log.borrow_mut().push(format!("{what} {value}"))
    };
    builder
        .on_sync_received(note("received"))
        .on_sync_received(note("received again"))
        .on_remote_sync_received(note("on the client"))
        .on_server_sync_received(note("on the server"))
        .on_after_sync(note("after"))
        .on_before_sync(note("before"))
}

/// The packet that `from` sends for its value, if there is one, to a manager with that of `to`.
fn send(from: &SimpleBinding<i32>, to: &SimpleBinding<i32>) -> bool {
    let (sender, receiver) = (UISyncManager::new(), UISyncManager::new());
    sender.register_sync_value(from.sync_value());
    receiver.register_sync_value(to.sync_value());
    sender.connect(move |packet| {
        assert_eq!(receiver.handle_sync_packet(packet.bytes()), []);
        assert_eq!(packet.id(), UiPacket::SYNC);
    });
    sender.tick()
}

#[test]
fn each_hook_runs_on_its_side() {
    let here = Rc::new(Cell::new(1));
    let (get, set) = (Rc::clone(&here), Rc::clone(&here));
    let (server_log, client_log) = (Log::default(), Log::default());
    let builder = move || {
        let (get, set) = (Rc::clone(&get), Rc::clone(&set));
        DataBindingBuilder::new(move || get.get(), move |n| set.set(n)).name("n")
    };
    let server = with_hooks(builder(), &server_log).build(false);
    let shown = Rc::new(Cell::new(0));
    let (read, write) = (Rc::clone(&shown), Rc::clone(&shown));
    let client = with_hooks(builder(), &client_log)
        .remote_getter(move || read.get())
        .remote_setter(move |n| write.set(n))
        .build(true);

    here.set(5);
    assert!(send(&server, &client));
    assert_eq!(shown.get(), 5);
    assert_eq!(server_log.take(), ["before 5", "after 5"]);
    let received = ["on the client 5", "received 5", "received again 5"];
    assert_eq!(client_log.take(), received);

    shown.set(8);
    assert!(send(&client, &server));
    assert_eq!(here.get(), 8);
    assert_eq!(client_log.take(), ["before 8", "after 8"]);
    let received = ["on the server 8", "received 8", "received again 8"];
    assert_eq!(server_log.take(), received);
}

#[test]
fn the_first_value_is_news_unless_both_sides_know_it() {
    let make = || DataBindingBuilder::s2c(|| 3);
    let client = make().build(true);
    assert!(send(&make().build(false), &client));
    assert_eq!(client.sync_value().get(), 3);
    assert!(!send(&make().initial_value(3).build(false), &client));
    assert!(send(&make().initial_value(4).build(false), &client));
    assert!(
        !send(&client, &make().build(false)),
        "it is for the server to send"
    );
}

#[test]
fn one_way_has_no_getter_on_the_other() {
    let here = Rc::new(Cell::new(0));
    let set = Rc::clone(&here);
    let make = move || {
        let set = Rc::clone(&set);
        DataBindingBuilder::c2s(1, move |n| set.set(n))
    };
    let (client, server) = (make().remote_getter(|| 6).build(true), make().build(false));
    assert_eq!(server.sync_value().get(), 1);
    assert!(!server.sync_value().is_to_sync() && server.sync_value().accepts_sync());
    assert!(server.source().get().is_none() && !server.source().is_empty());
    assert!(send(&client, &server));
    assert_eq!(here.get(), 6);
    let strategies = (server.c2s_strategy(), server.s2c_strategy());
    let changed = SyncStrategy::ChangedPeriodic;
    assert_eq!(strategies, (changed, SyncStrategy::None));

    // A client without a widget has nothing to say, and leaves what it was told.
    let client = DataBindingBuilder::new(|| 1, |_| {}).build(true);
    assert!(client.source().is_empty() && client.is_remote());
    client.set_source(DataSource::new(|| 9, |_| {}));
    client.set_source(DataSource::default());
    client.sync_value().set(2);
    let server = DataBindingBuilder::new(|| 1, |_| {}).build(false);
    assert!(send(&client, &server));
    assert_eq!(server.sync_value().get(), 2);
}

/// What `provider` tells within so many ticks.
fn told<T: Clone + 'static>(provider: &dyn DataProvider<T>, ticks: u32) -> Vec<(u32, T)> {
    let now = Rc::new(Cell::new(0));
    let heard = Rc::new(RefCell::new(Vec::new()));
    let (at, log) = (Rc::clone(&now), Rc::clone(&heard));
    let mut subscription = provider.on_change(Rc::new(move |value: &T| {
        log.borrow_mut().push((at.get(), value.clone()));
    }));
    for tick in 1..=ticks {
        now.set(tick);
        provider.tick();
    }
    subscription.unsubscribe();
    heard.take()
}

#[test]
fn a_supplier_tells_of_what_is_new_when_it_looks() {
    let value = Rc::new(Cell::new(1));
    let supply = |frequency| {
        let value = Rc::clone(&value);
        SupplierDataSource::new(move || value.replace(value.get() + 1) / 4)
            .with_frequency(frequency)
    };
    // It was asked once before the first tick, and then 2, 3, 4 and so on.
    assert_eq!(told(&supply(1), 8), [(3, 1), (7, 2)]);
    value.set(1);
    assert_eq!(told(&supply(3), 13), [(9, 1)]);
    value.set(1);
    assert_eq!(
        told(&supply(0), 4),
        [(3, 1)],
        "every tick is as often as it gets"
    );
    value.set(12);
    assert_eq!(supply(1).value(), Some(3));
}

#[test]
fn a_scroll_shows_one_after_the_other() {
    let scroll = ScrollDataSource::new(vec!['a', 'b', 'c']);
    assert_eq!((scroll.value(), scroll.data().len()), (Some('a'), 3));
    assert_eq!(told(&scroll, 65), [(20, 'b'), (40, 'c'), (60, 'a')]);
    scroll.set_paused(true);
    assert!(scroll.is_paused());
    assert_eq!(told(&scroll, 100), []);
    scroll.set_paused(false);
    assert_eq!(told(&scroll, 15), [(15, 'b')], "from where it was");

    let quick = ScrollDataSource::new(vec![1, 1, 2]).with_frequency(1);
    assert_eq!(told(&quick, 4), [(1, 1), (2, 2), (3, 1)]);
    let empty = ScrollDataSource::<i32>::new(Vec::new()).with_frequency(0);
    assert_eq!((told(&empty, 5), empty.value()), (vec![], None));
}

#[test]
fn a_tracked_value_tells_when_it_is_told_to() {
    let track = Bound::new(1);
    let heard = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&heard);
    let listener = Rc::new(move |value: &i32| log.borrow_mut().push(*value));
    let mut subscription = DataProvider::on_change(&track, listener);
    track.replace(2);
    assert_eq!((track.value(), heard.borrow().len()), (Some(2), 0));
    track.notify();
    subscription.unsubscribe();
    track.notify();
    assert_eq!(*heard.borrow(), [2]);
}
