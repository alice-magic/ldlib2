//! What is in a save, and who is told that there is something for it: `PersistedCustomDataTest`,
//! `SyncTestBlockEntityTest` and `AsyncPersistenceTest`.

use std::cell::Cell;
use std::rc::Rc;

use serde_json::{Map, Value, json};

use ldlib2::syncdata::{
    FieldHolder, ManagedHolder, ManagedStorage, PersistManagedHolder, SyncHolder, SyncPacketBatch,
};
use ldlib2::utils::data::BlockPos;

use crate::machine::{Bench, State, bench, machine, seeded};
use crate::probe::{Probe, key};

/// `CustomOnly` and `WithFields`: a holder that saves a note by hand, and maybe a field.
#[derive(Default)]
struct Noted {
    value: i32,
    note: String,
}

struct NotedHolder(Probe<Noted>);

impl NotedHolder {
    fn new(has_fields: bool) -> Self {
        let mut fields = FieldHolder::new("Noted");
        if has_fields {
            fields.push(Rc::new(key!(Noted, value).persisted()));
        }
        Self(Probe::new(Noted::default(), &fields))
    }

    fn state(&self) -> (i32, String) {
        let state = self.0.state.borrow();
        (state.value, state.note.clone())
    }
}

impl ManagedHolder for NotedHolder {
    fn root_storage(&self) -> Rc<dyn ManagedStorage> {
        self.0.root_storage()
    }
}

impl PersistManagedHolder for NotedHolder {
    fn save_custom_persisted_data(&self, out: &mut Map<String, Value>, _: bool) {
        let note = self.0.state.borrow().note.clone();
        if !note.is_empty() {
            out.insert("note".into(), note.into());
        }
    }

    fn load_custom_persisted_data(&self, data: &Map<String, Value>) {
        let note = data.get("note").and_then(Value::as_str);
        self.0.state.borrow_mut().note = note.unwrap_or_default().to_owned();
    }
}

/// `customDataSurvivesSaveAndLoad` and `customDataSurvivesWithoutManagedFields`.
#[test]
fn what_is_saved_by_hand_comes_back_with_fields_and_without() {
    for has_fields in [true, false] {
        let holder = NotedHolder::new(has_fields);
        *holder.0.state.borrow_mut() = Noted {
            value: 3,
            note: "hello".into(),
        };
        let mut tag = Map::new();
        assert!(holder.save_managed_persistent_data(&mut tag, false));
        assert!(!tag.is_empty());
        let loaded = NotedHolder::new(has_fields);
        assert!(loaded.load_managed_persistent_data(&tag));
        let value = if has_fields { 3 } else { 0 };
        assert_eq!(loaded.state(), (value, "hello".into()));
    }
}

/// `customDataFromEarlierSavesLoads`: the names in the file, which must not change.
#[test]
fn what_an_earlier_version_saved_loads() {
    let tag = json!({"managed": {"value": 3, "custom": {"note": "hello"}}});
    let loaded = NotedHolder::new(true);
    assert!(loaded.load_managed_persistent_data(tag.as_object().unwrap()));
    assert_eq!(loaded.state(), (3, "hello".into()));
}

const POS: BlockPos = BlockPos::ONE;

/// `survivesChunkSave`.
#[test]
fn a_block_survives_a_chunk_being_saved() {
    let (block, _) = machine(POS);
    *block.state().borrow_mut() = seeded();
    let mut tag = Map::new();
    assert!(block.save_managed_persistent_data(&mut tag, false));
    let managed = &tag["managed"];
    assert!(managed["anchor"].is_i64());
    assert_eq!(managed["label"], "Steve");
    assert_eq!(
        (managed.get("gated"), managed.get("lazy_value")),
        (None, None)
    );

    let (loaded, _) = machine(POS);
    assert!(loaded.load_managed_persistent_data(&tag));
    let expected = State {
        gated: 0,
        lazy_value: 0,
        ..seeded()
    };
    assert_eq!(*loaded.state().borrow(), expected);

    block.state().borrow_mut().maybe_anchor = None;
    let mut tag = Map::new();
    block.save_managed_persistent_data(&mut tag, false);
    assert!(loaded.load_managed_persistent_data(&tag));
    assert_eq!(loaded.state().borrow().maybe_anchor, None);
}

/// `updateTagCarriesEverySyncedField`.
#[test]
fn a_new_client_is_sent_every_synced_field() {
    let ((server, _), (client, _)) = (machine(POS), machine(POS));
    *server.state().borrow_mut() = seeded();
    assert!(client.deserialize_initial_data(&server.serialize_initial_data()));
    let state = client.state().borrow();
    let expected = State {
        server_only: 0,
        // Nobody listens to the first sync, in Java too.
        counter_changes: vec![],
        ..seeded()
    };
    assert_eq!(*state, expected);
    assert_eq!((state.gated, state.lazy_value), (5, 7), "held back or not");
}

/// A machine nobody has changes of, and how often it was to be saved.
fn settled_bench() -> (Bench, Rc<Cell<u32>>) {
    let (bench, set_changed) = bench(POS);
    for field in bench.storage().sync_fields() {
        field.clear_sync_dirty();
    }
    set_changed.set(0);
    (bench, set_changed)
}

/// `changesFoundInOnePeriodMarkTheBlockEntityChangedOnce`, as far as it is about this package. A holder tells of
/// each change, in Java too. That four of them are one or two calls of `setChanged` is up to
/// [`Period::defer_set_changed`](ldlib2::r#async::Period::defer_set_changed), which is tested there.
#[test]
fn whoever_saves_is_told_of_what_a_period_finds() {
    let (bench, set_changed) = settled_bench();
    let mut batch = SyncPacketBatch::new();
    let mut period = || batch.sync(&bench, POS, bench.tracking_pos(), false);
    assert!(!period());
    assert_eq!(set_changed.get(), 0);
    {
        let mut state = bench.state().borrow_mut();
        state.tier += 1;
        state.energy -= 1;
        let mut logic = state.logic.state.borrow_mut();
        logic.progress += 1;
        logic.working = !logic.working;
    }
    assert!(period());
    assert!(set_changed.get() >= 1);
    set_changed.set(0);
    assert!(!period());
    assert_eq!(set_changed.get(), 0, "it was told already");

    assert!(bench.storage().mark_dirty("tier"));
    assert_eq!(set_changed.get(), 1, "right away, and once");
}

/// `unwatchedChangesWaitUnsentButArePersisted`.
#[test]
fn what_nobody_watches_waits_and_is_saved() {
    let (bench, set_changed) = settled_bench();
    let mut batch = SyncPacketBatch::new();
    let mut period = || {
        batch.sync(&bench, POS, bench.tracking_pos(), false);
        batch.send(|_| false, |_, _| panic!("there is nobody"));
    };
    // A first change gets the chunk looked at, and found unwatched.
    bench.state().borrow_mut().energy -= 1;
    period();
    set_changed.set(0);

    bench.state().borrow_mut().tier += 1;
    bench.state().borrow().logic.state.borrow_mut().progress += 1;
    period();
    let after_change = set_changed.get();
    assert!(after_change >= 1);
    for _ in 0..10 {
        period();
    }
    assert_eq!(set_changed.get(), after_change, "waiting is no change");
    for name in ["tier", "logic"] {
        assert!(
            bench.storage().find(name).unwrap().is_sync_dirty(),
            "{name}"
        );
    }
}
