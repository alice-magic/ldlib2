//! `SyncTestBlockEntity` and `SyncBenchBlockEntity` — a block with a field of each kind, and one that is like
//! a machine of a mod.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use ldlib2::syncdata::{
    BlockEntityHolder, FieldHolder, KeyFlags, ManagedObjectKey, RpcArgMeta, RpcMethod,
    RpcMethodMeta, TypeDesc,
};
use ldlib2::utils::data::{BlockPos, ItemStack};

use crate::probe::{Items, Part, Probe, Shared, Tank, key, maybe_packed_pos, packed_pos, stack};

/// `SyncTestBlockEntity`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub anchor: BlockPos,
    pub label: String,
    pub codec_tags: Vec<String>,
    pub maybe_anchor: Option<BlockPos>,
    pub counter: i32,
    pub stack: Option<ItemStack>,
    pub positions: Vec<BlockPos>,
    pub scores: BTreeMap<String, i32>,
    pub gated: i32,
    pub lazy_value: i32,
    pub server_only: i32,
    pub counter_changes: Vec<(i32, i32)>,
    pub last_rpc: String,
}

impl State {
    /// `describeSynced`: what the two sides have to agree on.
    pub fn synced(&self) -> Self {
        Self {
            gated: 0,
            lazy_value: 0,
            server_only: 0,
            counter_changes: vec![],
            last_rpc: String::new(),
            ..self.clone()
        }
    }
}

pub type Block = BlockEntityHolder<State>;

pub fn fields() -> FieldHolder<State> {
    let mut fields = FieldHolder::new("SyncTestBlockEntity");
    let anchor = packed_pos("anchor", |s: &mut State| &mut s.anchor);
    fields.push(Rc::new(anchor.persisted().dest_sync()));
    fields.push(Rc::new(key!(State, label).persisted().dest_sync()));
    fields.push(Rc::new(key!(State, codec_tags).persisted().dest_sync()));
    let maybe_anchor = maybe_packed_pos("maybe_anchor", |s: &mut State| &mut s.maybe_anchor);
    fields.push(Rc::new(maybe_anchor.persisted().dest_sync()));
    let counter = key!(State, counter).persisted().dest_sync();
    fields.push(Rc::new(counter.on_update(|state, old, new| {
        state.borrow_mut().counter_changes.push((old, new));
    })));
    fields.push(Rc::new(key!(State, stack).persisted().dest_sync()));
    fields.push(Rc::new(key!(State, positions).persisted().dest_sync()));
    fields.push(Rc::new(key!(State, scores).persisted().dest_sync()));
    let gated = key!(State, gated).dest_sync();
    fields.push(Rc::new(gated.conditional_synced(|_, value| *value > 0)));
    fields.push(Rc::new(key!(State, lazy_value).dest_sync().lazy()));
    fields.push(Rc::new(key!(State, server_only).persisted()));

    let message = RpcArgMeta {
        name: "message".into(),
        ty: TypeDesc::Named("String"),
    };
    let ping = RpcMethodMeta::new("rpc_ping", vec![message]);
    fields.push_rpc(RpcMethod::new(
        ping,
        |state: &Shared<State>, sender, args| {
            let from = sender.player().map(|player| player.to_string());
            let (from, message) = (from.unwrap_or("server".into()), args[0].as_str().unwrap());
            state.borrow_mut().last_rpc = format!("{from}:{message}");
        },
    ));
    fields
}

/// A block, and how often it was to be saved.
pub type Placed<S> = (BlockEntityHolder<S>, Rc<Cell<u32>>);

/// An empty one.
pub fn machine(pos: BlockPos) -> Placed<State> {
    counting(State::default(), &fields(), pos)
}

fn counting<S: 'static>(state: S, fields: &FieldHolder<S>, pos: BlockPos) -> Placed<S> {
    let set_changed = Rc::new(Cell::new(0));
    let calls = Rc::clone(&set_changed);
    let count = move || calls.set(calls.get() + 1);
    let state = Rc::new(RefCell::new(state));
    let block = BlockEntityHolder::new(state, fields, pos, count, || ());
    (block, set_changed)
}

/// `placeSeeded`.
pub fn seeded() -> State {
    State {
        anchor: BlockPos::new(1, -2, 3),
        label: "Steve".into(),
        codec_tags: vec!["a".into()],
        maybe_anchor: Some(BlockPos::new(4, 5, 6)),
        counter: 1,
        stack: Some(stack("diamond", 3)),
        positions: vec![BlockPos::new(7, 8, 9)],
        scores: BTreeMap::from([("a".into(), 1)]),
        gated: 5,
        lazy_value: 7,
        server_only: 99,
        ..State::default()
    }
}

/// `SyncBenchBlockEntity`.
pub struct BenchState {
    pub tier: i32,
    pub energy: i64,
    pub import_items: Items,
    pub export_items: Items,
    pub tank: Tank,
    pub logic: Probe<Part>,
}

pub type Bench = BlockEntityHolder<BenchState>;

pub fn bench(pos: BlockPos) -> Placed<BenchState> {
    let mut fields = FieldHolder::new("SyncBenchBlockEntity");
    fields.push(Rc::new(key!(BenchState, tier).persisted().dest_sync()));
    fields.push(Rc::new(key!(BenchState, energy).persisted().dest_sync()));
    let import_items = key!(BenchState, import_items).persisted().dest_sync();
    fields.push(Rc::new(import_items));
    let export_items = key!(BenchState, export_items).persisted().dest_sync();
    fields.push(Rc::new(export_items));
    fields.push(Rc::new(key!(BenchState, tank).persisted().dest_sync()));
    let flags = KeyFlags {
        dest_sync: true,
        persisted: true,
        ..KeyFlags::default()
    };
    let logic = |state: &Shared<BenchState>| Some(Rc::clone(&state.borrow().logic.storage) as _);
    fields.push(Rc::new(ManagedObjectKey::new("logic", flags, logic)));

    let ingots: Vec<_> = (16..25).map(|count| stack("iron_ingot", count)).collect();
    let mut tank = Tank::new(16_000);
    tank.fill(8_000);
    let state = BenchState {
        tier: 1,
        energy: 100_000,
        import_items: Items::with(9, &ingots),
        export_items: Items::new(9),
        tank,
        logic: Part::probe(),
    };
    let (block, set_changed) = counting(state, &fields, pos);
    block.state().borrow().logic.reports_to(&set_changed);
    (block, set_changed)
}
