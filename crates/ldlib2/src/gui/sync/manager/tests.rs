use std::cell::RefCell;

use serde_json::json;

use super::super::{DataBindingBuilder, SyncStrategy};
use super::*;

type Wire = Rc<RefCell<Vec<UiPacket>>>;
type Log = Rc<RefCell<Vec<String>>>;

/// A manager, and what it sent.
fn connected() -> (UISyncManager, Wire) {
    let (manager, wire) = (UISyncManager::new(), Wire::default());
    let sent = Rc::clone(&wire);
    manager.connect(move |packet| sent.borrow_mut().push(packet));
    (manager, wire)
}

/// The bytes of the one packet that was sent since this was last asked.
#[track_caller]
fn only(wire: &Wire) -> Vec<u8> {
    let sent = wire.take();
    assert_eq!(sent.len(), 1, "{sent:?}");
    sent[0].bytes().to_vec()
}

fn noting<T: fmt::Debug>(log: &Log, what: &'static str) -> impl Fn(&T) + 'static {
    let log = Rc::clone(log);
    move |value| log.borrow_mut().push(format!("{what} {value:?}"))
}

/// Numbers called `a`, `b`, and so on, that are zero.
fn numbers<const N: usize>(manager: &UISyncManager) -> [SyncValue<i32>; N] {
    std::array::from_fn(|i| {
        let value = SyncValue::new(((b'a' + i as u8) as char).to_string(), 0);
        manager.register_sync_value(&value);
        value
    })
}

/// An entry with some value for it, whether it is one the receiver wants or not.
fn entry(id: u64, name: &str, value: &Value) -> Entry {
    let mut writer = Writer::new();
    writer.write_value(value);
    let (name, payload) = (name.to_owned(), writer.into_bytes());
    Entry { id, name, payload }
}

fn pack(entries: &[Entry]) -> Vec<u8> {
    let mut writer = Writer::new();
    writer.write_var_int(entries.len() as u64);
    for entry in entries {
        writer.write_var_int(entry.id);
        writer.write_str(&entry.name);
        write_blocks(&mut writer, &entry.payload);
    }
    writer.into_bytes()
}

/// The numbers of the values in a pack.
fn ids(bytes: &[u8]) -> Vec<u64> {
    let (entries, is_whole) = read_pack(&mut Reader::new(bytes));
    assert!(is_whole);
    entries.iter().map(|entry| entry.id).collect()
}

// ---- values ----

#[test]
fn a_tick_sends_what_changed_and_nothing_else() {
    let (manager, wire) = connected();
    let count = SyncValue::new("count", 1);
    let text = SyncValue::new("text", "no".to_owned());
    manager
        .register_sync_value(&count)
        .register_sync_value(&text);
    assert!(!manager.tick() && wire.borrow().is_empty());

    text.set("hi".to_owned());
    assert!(manager.tick());
    #[rustfmt::skip]
    let expected = vec![
        1, // of them
        1, 4, b't', b'e', b'x', b't', // is the second
        4, 6, 2, b'h', b'i', // four bytes, which are a string of two
    ];
    assert_eq!(wire.take(), [UiPacket::Sync(expected)]);
    assert!(!manager.tick() && wire.borrow().is_empty(), "it was sent");

    count.set(2);
    text.set("ho".to_owned());
    assert!(manager.tick());
    assert_eq!(ids(&only(&wire)), [0, 1], "one packet for all");
}

#[test]
fn a_value_arrives_and_everyone_hears_of_it_in_order() {
    let (sender, wire) = connected();
    let (receiver, _) = connected();
    let log = Log::default();
    let ([here], [there]) = (numbers(&sender), numbers(&receiver));
    here.on_receive(noting(&log, "wrong side"));
    here.after_send(noting(&log, "after"));
    here.before_send(noting(&log, "before, first"));
    here.before_send(noting(&log, "before, second"));
    there.before_send(noting(&log, "wrong side"));
    let same = there.clone();
    there.on_receive(move |value| assert_eq!(same.get(), *value, "it is there by then"));
    there.on_receive(noting(&log, "received, first"));
    there.on_receive(noting(&log, "received, second"));

    here.set(7);
    sender.tick();
    assert_eq!(receiver.handle_sync_packet(&only(&wire)), []);
    assert_eq!(
        *log.borrow(),
        [
            "before, first 7",
            "before, second 7",
            "after 7",
            "received, first 7",
            "received, second 7",
        ]
    );
}

#[test]
fn a_value_that_goes_both_ways_comes_back_once_and_then_rests() {
    let ((client, up), (server, down)) = (connected(), connected());
    let ([here], [there]) = (numbers(&client), numbers(&server));
    // The server has the last word.
    let same = there.clone();
    there.on_receive(move |value| same.set((*value).min(10)));
    here.set(50);
    client.tick();
    assert_eq!(server.handle_sync_packet(&only(&up)), []);
    server.tick();
    assert_eq!(client.handle_sync_packet(&only(&down)), []);
    assert_eq!((here.get(), there.get()), (10, 10));

    client.tick();
    assert_eq!(server.handle_sync_packet(&only(&up)), []);
    assert!(!server.tick() && !client.tick());
}

#[test]
fn an_entry_that_cannot_be_used_costs_only_itself() {
    let (manager, _) = connected();
    let values: [_; 8] = numbers(&manager);
    let [_, _, refuses, _, panics, gone, _, last] = &values;
    refuses.set_strategies(true, SyncStrategy::Always, SyncStrategy::None);
    panics.on_receive(|_| panic!("a listener of a mod"));
    manager.unregister_sync_value(gone);
    let deep = (0..400).fold(json!(1), |inner, _| json!([inner]));
    let one = json!(1);
    let bytes = pack(&[
        entry(0, "a", &one),
        entry(99, "a", &one),
        entry(1, "c", &one),
        entry(2, "c", &one),
        entry(3, "d", &json!({"not": ["a", "number"]})),
        entry(4, "e", &one),
        entry(5, "f", &one),
        entry(6, "g", &deep),
        entry(u64::MAX, "h", &one),
        entry(7, "h", &one),
    ]);
    let name = |name: &str| name.to_owned();
    assert_eq!(
        manager.handle_sync_packet(&bytes),
        [
            SyncError::UnknownValue(99),
            SyncError::Misnamed {
                expected: name("b"),
                found: name("c"),
            },
            SyncError::Refused(name("c")),
            SyncError::Unreadable(name("d")),
            SyncError::Panicked(name("e")),
            SyncError::UnknownValue(5),
            SyncError::Unreadable(name("g")),
            SyncError::UnknownValue(u64::MAX),
        ]
    );
    let now = values.each_ref().map(SyncValue::get);
    // The one that panics did so after it was set.
    assert_eq!(now, [1, 0, 0, 0, 1, 0, 0, 1]);
    assert_eq!(last.get(), 1, "however much before it went wrong");
}

#[test]
fn a_pack_that_ends_early_is_applied_as_far_as_it_goes() {
    let bytes = pack(&[
        entry(0, "a", &json!(1)),
        entry(1, "b", &json!(1)),
        entry(2, "c", &json!(1)),
    ]);
    let each = (bytes.len() - 1) / 3;
    for length in 0..bytes.len() {
        let (manager, _) = connected();
        let values: [_; 3] = numbers(&manager);
        let errors = manager.handle_sync_packet(&bytes[..length]);
        assert_eq!(errors, [SyncError::Malformed], "{length} bytes of it");
        let is_there: i32 = values.iter().map(SyncValue::get).sum();
        assert_eq!(is_there as usize, length.saturating_sub(1) / each);
    }
    let (manager, _) = connected();
    let [_, _, c] = numbers(&manager);
    let long = [bytes, vec![0]].concat();
    assert_eq!(manager.handle_sync_packet(&long), [SyncError::Malformed]);
    assert_eq!(c.get(), 1);

    // However many it says there are, this is over when the bytes are.
    let mut writer = Writer::new();
    writer.write_var_int(u64::MAX);
    let endless = writer.into_bytes();
    assert_eq!(manager.handle_sync_packet(&endless), [SyncError::Malformed]);
}

#[test]
fn a_large_value_costs_none_of_the_others() {
    let (server, client) = (UISyncManager::new(), UISyncManager::new());
    let texts = |manager: &UISyncManager| {
        ["a", "b", "c"].map(|name| {
            let value = SyncValue::new(name, Vec::<String>::new());
            manager.register_sync_value(&value);
            value
        })
    };
    let ([large, too_large, last], received) = (texts(&server), texts(&client));
    // More than a reader takes at once, first in all and then in one piece.
    large.set(vec!["x".repeat(1000); 3000]);
    too_large.set(vec!["x".repeat(3_000_000)]);
    last.set(vec!["last".to_owned()]);
    let mut writer = Writer::new();
    server.write_initial_data(&mut writer);
    writer.write_str("next");
    let mut reader = Reader::new(writer.as_bytes());
    let unreadable = SyncError::Unreadable("b".to_owned());
    assert_eq!(client.read_initial_data(&mut reader), [unreadable]);
    assert_eq!(
        (reader.read_str().as_str(), reader.has_failed()),
        ("next", false)
    );
    assert!(received[0].get() == large.get() && received[1].get().is_empty());
    assert_eq!(received[2].get(), ["last"]);

    for length in [0, 1, BLOCK - 1, BLOCK, BLOCK + 1, 3 * BLOCK] {
        let payload = vec![7; length];
        let mut writer = Writer::new();
        write_blocks(&mut writer, &payload);
        let mut reader = Reader::new(writer.as_bytes());
        assert!(read_blocks(&mut reader) == payload, "{length}");
        assert!(!reader.has_failed() && reader.remaining() == 0);
    }
}

/// Every pair of strategies, each with a value that tells whether what comes after it is still read.
#[test]
fn what_one_side_sends_is_what_the_other_accepts() {
    const ALL: [SyncStrategy; 3] = [
        SyncStrategy::None,
        SyncStrategy::ChangedPeriodic,
        SyncStrategy::Always,
    ];
    let pairs = || ALL.into_iter().flat_map(|c2s| ALL.map(|s2c| (c2s, s2c)));
    for is_client_sending in [true, false] {
        let side = |is_remote: bool| {
            let (manager, wire) = connected();
            let values: Vec<_> = pairs()
                .enumerate()
                .map(|(i, (c2s, s2c))| {
                    let value = SyncValue::new(format!("{i}"), 0);
                    value.set_strategies(is_remote, c2s, s2c);
                    manager.register_sync_value(&value);
                    value
                })
                .collect();
            (manager, wire, values)
        };
        let (sender, wire, sent) = side(is_client_sending);
        let (receiver, _, received) = side(!is_client_sending);
        let mut expected = Vec::new();
        for (i, (here, there)) in sent.iter().zip(&received).enumerate() {
            assert_eq!(here.is_to_sync(), there.accepts_sync());
            assert_eq!(there.is_to_sync(), here.accepts_sync());
            if here.is_to_sync() {
                expected.push(i as u64);
            }
        }
        assert_eq!(expected.len(), 6);

        // Nothing has changed, and all of it is in the snapshot.
        let mut writer = Writer::new();
        sender.write_initial_data(&mut writer);
        assert_eq!(ids(writer.as_bytes()), expected);
        let mut reader = Reader::new(writer.as_bytes());
        assert_eq!(receiver.read_initial_data(&mut reader), []);

        // After that a tick has only those that always go.
        let always = |id: &u64| sent[*id as usize].strategy() == SyncStrategy::Always;
        let mut rest = expected.clone();
        rest.retain(always);
        assert!(sender.tick());
        assert_eq!(ids(&only(&wire)), rest);

        // And when everything changed it has what the snapshot had, which is accepted again.
        for value in &sent {
            value.set(1);
        }
        assert!(sender.tick());
        let bytes = only(&wire);
        assert_eq!(ids(&bytes), expected);
        assert_eq!(receiver.handle_sync_packet(&bytes), []);
        for (i, value) in received.iter().enumerate() {
            assert_eq!(value.get() == 1, expected.contains(&(i as u64)));
        }
    }
}

#[test]
fn a_snapshot_is_not_sent_back() {
    let (server, client) = (UISyncManager::new(), connected());
    let ([sent, _], [received, own]) = (numbers(&server), numbers(&client.0));
    sent.set(5);
    own.set(9);
    let mut writer = Writer::new();
    server.write_initial_data(&mut writer);
    let mut reader = Reader::new(writer.as_bytes());
    assert_eq!(client.0.read_initial_data(&mut reader), []);
    assert_eq!((received.get(), own.get()), (5, 0), "the server's word");
    assert!(!client.0.tick());
    received.set(6);
    assert!(client.0.tick());
}

#[test]
fn a_listener_may_change_what_there_is_while_it_is_sent() {
    let (manager, wire) = connected();
    let [a, b, c, d] = numbers(&manager);
    let added = SyncValue::new("added", 1);
    let all = [&a, &b, &c, &d].map(SyncValue::clone);
    let (inside, new) = (manager.clone(), added.clone());
    let is_done = Cell::new(false);
    b.before_send(move |_| {
        if !is_done.replace(true) {
            // What was written, what is being written, and what is still to come.
            for value in &all[..3] {
                inside.unregister_sync_value(value);
            }
            inside.register_sync_value(&new);
            new.set(2);
        }
    });
    for value in [&a, &b, &c, &d] {
        value.set(1);
    }
    assert!(manager.tick());
    assert_eq!(ids(&only(&wire)), [0, 1, 3], "the third was gone by then");
    assert!(manager.tick());
    assert_eq!(ids(&only(&wire)), [4], "a number of its own");

    // It may even end all of this.
    let inside = manager.clone();
    added.before_send(move |_| inside.disconnect());
    added.set(3);
    assert!(!manager.tick() && wire.borrow().is_empty());
}

#[test]
fn a_provider_may_change_what_there_is_while_it_is_asked() {
    let (manager, wire) = connected();
    let [a, b] = numbers(&manager);
    let (inside, other) = (manager.clone(), b.clone());
    a.set_provider(move || {
        inside.unregister_sync_value(&other);
        Some(1)
    });
    b.set(1);
    assert!(manager.tick());
    assert_eq!(ids(&only(&wire)), [0]);
}

#[test]
fn a_value_has_the_number_it_was_registered_as() {
    let (manager, wire) = connected();
    // By what it is, and not by its name or by what it is equal to.
    let twins = [SyncValue::new("n", 0), SyncValue::new("n", 0)];
    let [first, second] = &twins;
    for value in [first, second, first] {
        manager.register_sync_value(value);
    }
    second.set(1);
    manager.tick();
    assert_eq!(ids(&only(&wire)), [1]);
    manager
        .unregister_sync_value(first)
        .register_sync_value(first);
    first.set(1);
    second.set(2);
    manager.tick();
    assert_eq!(ids(&only(&wire)), [1, 2], "a number is used once");
}

#[test]
fn a_manager_without_a_player_sends_nothing_and_keeps_it() {
    let manager = UISyncManager::new();
    let [n] = numbers(&manager);
    let log = Log::default();
    n.before_send(noting(&log, "sent"));
    let event = RpcEvent::new(|()| -> i32 { panic!("nobody is there to call it") });
    manager.register_rpc_event(&event);
    n.set(1);
    assert!(!manager.tick() && log.borrow().is_empty());
    assert!(!manager.send_event(&event, ()));
    assert_eq!(manager.handle_event(&[]), Err(SyncError::NotConnected));

    let wire = Wire::default();
    let sent = Rc::clone(&wire);
    manager.connect(move |packet| sent.borrow_mut().push(packet));
    assert!(manager.tick(), "it is still news");
    assert_eq!(ids(&only(&wire)), [0]);
}

/// `TestSyncHooks` and what `SyncHookScenario` says about the first packet: a value for the server alone, before
/// three that are for the client.
#[test]
fn a_value_for_the_server_alone_is_not_in_the_first_packet() {
    let side = |is_remote: bool| {
        let manager = UISyncManager::new();
        let poison = DataBindingBuilder::new(|| "poison".to_owned(), |_| {})
            .name("poison")
            .s2c_strategy(SyncStrategy::None);
        manager.register_sync_value(poison.build(is_remote).sync_value());
        let (a, b, c) = if is_remote {
            (0, "", 0)
        } else {
            (7, "hello", 4242)
        };
        let seen = Log::default();
        let a = DataBindingBuilder::s2c(move || a).on_remote_sync_received(noting(&seen, "a"));
        let b = DataBindingBuilder::s2c(move || b.to_owned())
            .on_remote_sync_received(noting(&seen, "b"));
        let c = DataBindingBuilder::s2c(move || c).on_remote_sync_received(noting(&seen, "c"));
        manager
            .register_sync_value(a.build(is_remote).sync_value())
            .register_sync_value(b.build(is_remote).sync_value())
            .register_sync_value(c.build(is_remote).sync_value());
        (manager, seen)
    };
    let ((server, _), (client, seen)) = (side(false), side(true));
    let mut writer = Writer::new();
    server.write_initial_data(&mut writer);
    assert_eq!(ids(writer.as_bytes()), [1, 2, 3]);
    let mut reader = Reader::new(writer.as_bytes());
    assert_eq!(client.read_initial_data(&mut reader), []);
    assert_eq!(*seen.borrow(), ["a 7", "b \"hello\"", "c 4242"]);
}

// ---- events ----

/// Two managers that deliver to each other on the spot.
fn talking() -> [UISyncManager; 2] {
    let pair = [UISyncManager::new(), UISyncManager::new()];
    for (from, to) in [(0, 1), (1, 0)] {
        let to = Rc::downgrade(&pair[to].0);
        pair[from].connect(move |packet| {
            let to = UISyncManager(to.upgrade().expect("the other side"));
            let result = match packet {
                UiPacket::Sync(bytes) => {
                    assert_eq!(to.handle_sync_packet(&bytes), []);
                    Ok(())
                }
                UiPacket::RpcEvent(bytes) => to.handle_event(&bytes),
                UiPacket::RpcReturn(bytes) => to.handle_return(&bytes),
            };
            assert_eq!(result, Ok(()));
        });
    }
    pair
}

#[test]
fn an_event_runs_on_the_other_side_and_answers_whoever_asked() {
    let [client, server] = talking();
    let log = Log::default();
    let side = |name: &'static str, manager: &UISyncManager| {
        let heard = Rc::clone(&log);
        let add = RpcEvent::new(move |(a, b): (i32, i32)| {
            heard.borrow_mut().push(format!("{name}: {a} + {b}"));
            a + b
        });
        let heard = Rc::clone(&log);
        let say = RpcEvent::new(move |text: String| {
            heard.borrow_mut().push(format!("{name}: {text}"));
        });
        manager.register_rpc_event(&add).register_rpc_event(&say);
        (add, say)
    };
    let (add, say) = side("client", &client);
    let (add_there, _) = side("server", &server);
    let answer = Rc::new(Cell::new(0));
    let given = Rc::clone(&answer);
    assert!(client.request(&add, (1, 2), move |sum| given.set(sum)));
    assert_eq!(answer.get(), 3);
    assert!(client.send_event(&say, "hello".to_owned()));
    assert!(client.request(&say, "bye".to_owned(), |()| panic!("it returns nothing")));
    assert!(
        client.send_event(&add, (3, 4)),
        "nobody has to want the answer"
    );
    assert!(server.send_event(&add_there, (5, 6)));
    assert_eq!(
        *log.borrow(),
        [
            "server: 1 + 2",
            "server: hello",
            "server: bye",
            "server: 3 + 4",
            "client: 5 + 6",
        ]
    );
    assert_eq!((client.pending_returns(), server.pending_returns()), (0, 0));
    assert!(
        !client.send_event(&add_there, (1, 1)),
        "it is not one of its own"
    );
}

#[test]
fn an_executor_may_send_its_own_event() {
    let [client, server] = talking();
    // Java's holders would have the arguments of the inner call after it.
    let seen = Rc::new(RefCell::new(Vec::new()));
    let side = |manager: &UISyncManager| {
        let own = Rc::new(RefCell::new(None::<RpcEvent<i32>>));
        let (inside, again, log) = (manager.clone(), Rc::clone(&own), Rc::clone(&seen));
        let event = RpcEvent::new(move |n: i32| {
            if let (true, Some(event)) = (n > 0, &*again.borrow()) {
                assert!(inside.send_event(event, n - 1));
            }
            log.borrow_mut().push(n);
        });
        own.replace(Some(event.clone()));
        manager.register_rpc_event(&event);
        event
    };
    let (event, _there) = (side(&client), side(&server));
    assert!(client.send_event(&event, 3));
    assert_eq!(*seen.borrow(), [0, 1, 2, 3]);
}

#[test]
fn a_call_that_is_not_one_runs_nothing() {
    let (sender, wire) = connected();
    let (receiver, answers) = connected();
    let add = RpcEvent::new(|(a, b): (i32, i32)| a + b);
    sender.register_rpc_event(&add);
    sender.request(&add, (1, 2), |_| {});
    let good = only(&wire);
    assert_eq!(
        receiver.handle_event(&good),
        Err(SyncError::UnknownEvent(0))
    );
    let never = RpcEvent::new(|_: (i32, i32, i32)| -> i32 { panic!("these are two") });
    receiver.register_rpc_event(&never);
    let wrong = Err(SyncError::UnreadableArguments(0));
    assert_eq!(receiver.handle_event(&good), wrong);
    for length in 0..good.len() {
        let result = receiver.handle_event(&good[..length]);
        assert_eq!(result, Err(SyncError::Malformed), "{length}");
    }
    let long = [good, vec![0]].concat();
    assert_eq!(receiver.handle_event(&long), Err(SyncError::Malformed));
    assert!(answers.borrow().is_empty());
}

/// Something for a callback to hold, and whether it still does.
fn token() -> (Rc<()>, impl Fn(i32) + 'static, impl Fn() -> bool) {
    let token = Rc::new(());
    let (held, watched) = (Rc::clone(&token), Rc::downgrade(&token));
    let callback = move |_| panic!("called, with {held:?}");
    (token, callback, move || watched.strong_count() > 1)
}

#[test]
fn a_callback_that_is_never_answered_does_not_stay() {
    let (manager, wire) = connected();
    let event = RpcEvent::new(|()| 1);
    let ask = || {
        manager.register_rpc_event(&event);
        let (token, callback, is_held) = token();
        assert!(manager.request(&event, (), callback));
        assert!(is_held() && manager.pending_returns() == 1);
        (token, is_held)
    };

    // It takes too long.
    let (_a, is_held) = ask();
    for _ in 0..RETURN_TICKS {
        manager.tick();
    }
    assert!(is_held(), "it may just be on time");
    manager.tick();
    assert!(!is_held() && manager.pending_returns() == 0);
    let mut late = Writer::new();
    late.write_var_int(0);
    late.write_value(&json!(1));
    let late = manager.handle_return(late.as_bytes());
    assert_eq!(late, Err(SyncError::UnknownRequest(0)));

    // Its event is gone, but not that of another.
    let other = RpcEvent::new(|()| 2);
    manager.register_rpc_event(&other);
    let (_b, is_held) = ask();
    manager.unregister_rpc_event(&other);
    assert!(is_held());
    manager.unregister_rpc_event(&event);
    assert!(!is_held());

    // Nobody is there any more, or somebody else.
    let (_c, is_held) = ask();
    manager.disconnect();
    assert!(!is_held() && !manager.is_connected());
    manager.connect(|_| {});
    let (_d, is_held) = ask();
    manager.connect(|_| {});
    assert!(!is_held());
    assert_eq!(wire.borrow().len(), 3, "those of the first connection");

    let (_e, is_held) = ask();
    drop(manager);
    assert!(!is_held());
}

#[test]
fn an_answer_is_for_one_request_and_only_once() {
    let (manager, wire) = connected();
    let event = RpcEvent::new(|n: i32| n);
    manager.register_rpc_event(&event);
    let log = Log::default();
    for n in 0..3 {
        let heard = Rc::clone(&log);
        manager.request(&event, n, move |answer| {
            heard.borrow_mut().push(format!("{n}: {answer}"));
        });
    }
    assert_eq!(wire.borrow().len(), 3);
    let answer = |request: u64, value: Value| {
        let mut writer = Writer::new();
        writer.write_var_int(request);
        writer.write_value(&value);
        manager.handle_return(writer.as_bytes())
    };
    assert_eq!(answer(2, json!(20)), Ok(()));
    assert_eq!(answer(2, json!(21)), Err(SyncError::UnknownRequest(2)));
    let unreadable = Err(SyncError::UnreadableReturn(0));
    assert_eq!(answer(0, json!("zero")), unreadable);
    assert_eq!(answer(0, json!(0)), Err(SyncError::UnknownRequest(0)));
    assert_eq!(manager.handle_return(&[1]), Err(SyncError::Malformed));
    assert_eq!(answer(1, json!(10)), Ok(()));
    assert_eq!(*log.borrow(), ["2: 20", "1: 10"]);
}
