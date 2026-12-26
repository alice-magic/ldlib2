//! `gui::sync` — a tick of the values that a UI has on two sides.
//!
//! What a [`SyncStrategy`] decides is a comparison of two bytes, and measures as nothing. What it costs is what
//! the manager does because of it, so each strategy is timed through [`UISyncManager::tick`].

mod harness;

use std::cell::{Cell, RefCell};
use std::hint::black_box;
use std::rc::Rc;

use ldlib2::gui::sync::{SyncStrategy, SyncValue, UISyncManager};
use ldlib2::networking::UiPacket;

const VALUES: usize = 100;

/// A side with [`VALUES`] numbers. `s2c` is what the server sends.
fn side(is_remote: bool, s2c: SyncStrategy) -> (UISyncManager, Vec<SyncValue<i32>>) {
    let manager = UISyncManager::new();
    let values: Vec<_> = (0..VALUES).map(|index| SyncValue::new(format!("value{index}"), 0)).collect();
    for value in &values {
        value.set_strategies(is_remote, SyncStrategy::None, s2c);
        manager.register_sync_value(value);
    }
    (manager, values)
}

fn main() {
    harness::header(&format!("gui::sync, per tick of {VALUES} numbers"));
    let packet = Rc::new(RefCell::new(Vec::new()));
    let cases = [
        ("The strategy is None, and nothing is looked at", SyncStrategy::None, false),
        ("The strategy is ChangedPeriodic, and nothing changed", SyncStrategy::ChangedPeriodic, false),
        ("The strategy is ChangedPeriodic, and all changed and are sent", SyncStrategy::ChangedPeriodic, true),
        ("The strategy is Always, and all are sent unchanged", SyncStrategy::Always, false),
    ];
    for (name, strategy, changes) in cases {
        let (server, values) = side(false, strategy);
        let sent = Rc::clone(&packet);
        server.connect(move |packet| {
            if let UiPacket::Sync(bytes) = packet {
                sent.replace(bytes);
            }
        });
        // The first tick has something to say whatever the strategy, for a new value is a change.
        server.tick();
        let number = Cell::new(0);
        let tick = || {
            if changes {
                number.set(number.get() + 1);
                values.iter().for_each(|value| value.set(number.get()));
            }
            server.tick()
        };
        assert_eq!(tick(), changes || strategy == SyncStrategy::Always, "{name}");
        harness::case(name, 1, tick);
    }

    let bytes = packet.take();
    let (client, values) = side(true, SyncStrategy::ChangedPeriodic);
    values.iter().for_each(|value| value.set(-1));
    assert!(client.handle_sync_packet(&bytes).is_empty());
    assert!(values.iter().all(|value| value.get() != -1), "all of them arrived");
    harness::case("The other side accepts the packet", 1, || client.handle_sync_packet(black_box(&bytes)));
    let (closed, _values) = side(true, SyncStrategy::None);
    assert_eq!(closed.handle_sync_packet(&bytes).len(), VALUES);
    harness::case("The other side refuses the packet", 1, || closed.handle_sync_packet(black_box(&bytes)));
    println!("\nThe packet has {} bytes.", bytes.len());
}
