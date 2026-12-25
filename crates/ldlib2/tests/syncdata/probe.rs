//! `SyncProbeHolder` — a holder that counts how often it was to be saved, and can be told to send what
//! changed to another.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use ldlib2::syncdata::{
    Accessor, FieldHolder, FieldManagedStorage, ManagedHolder, ManagedKey, ManagedStorage,
    PersistManagedHolder, Reader, SyncHolder, SyncUpdate, Writer,
};
use ldlib2::utils::data::{BlockPos, ItemStack};

pub type Shared<S> = Rc<RefCell<S>>;

/// Declares a field by its name. What the annotations would say is added to it.
macro_rules! key {
    ($type:ty, $name:ident) => {
        key!($type, $name, ldlib2::syncdata::Accessor::unique())
    };
    ($type:ty, $name:ident, $accessor:expr) => {
        ldlib2::syncdata::ManagedKey::new(
            stringify!($name),
            |holder: &$crate::probe::Shared<$type>| holder.borrow().$name.clone(),
            Some(|holder: &$crate::probe::Shared<$type>, value| {
                holder.borrow_mut().$name = value;
            }),
            $accessor,
        )
    };
}
pub(crate) use key;

pub struct Probe<S> {
    pub state: Shared<S>,
    pub storage: Rc<FieldManagedStorage>,
    /// `persistenceNotices`.
    pub notices: Rc<Cell<u32>>,
}

impl<S: 'static> Probe<S> {
    pub fn new(state: S, fields: &FieldHolder<S>) -> Self {
        let state = Rc::new(RefCell::new(state));
        let storage = FieldManagedStorage::new(fields.create_refs(&state));
        let probe = Self {
            state,
            storage: Rc::new(storage),
            notices: Rc::default(),
        };
        probe.reports_to(&probe.notices);
        probe
    }

    /// Whom `notifyPersistence` tells.
    pub fn reports_to(&self, notices: &Rc<Cell<u32>>) {
        let notices = Rc::clone(notices);
        self.storage
            .notify_persistence(move || notices.set(notices.get() + 1));
    }

    /// `settle` — takes away the marks that every new field has.
    pub fn settle(&self) {
        for field in self.storage.sync_fields() {
            field.clear_sync_dirty();
        }
        for field in self.storage.persisted_fields() {
            field.clear_persisted_dirty();
        }
    }

    /// `syncTo` — one period. What was sent, which `client` has then received.
    pub fn sync_to(&self, client: &Self) -> Option<SyncUpdate> {
        let update = self.passively_sync()?;
        assert!(client.handle_sync_packet(&through_bytes(&update)));
        Some(update)
    }

    /// `initClient`.
    pub fn init_client(&self, client: &Self) {
        assert!(client.deserialize_initial_data(&self.serialize_initial_data()));
    }

    /// `syncFieldNames`.
    pub fn names(&self, update: &SyncUpdate) -> Vec<String> {
        let fields = self.storage.sync_fields();
        let names = update.changed.iter_ones().map(|i| fields[i].name());
        names.map(str::to_owned).collect()
    }

    /// `syncedValue`.
    pub fn synced_value(&self, name: &str) -> Value {
        self.storage.find(name).unwrap().read_initial_sync()
    }
}

impl<S> ManagedHolder for Probe<S> {
    fn root_storage(&self) -> Rc<dyn ManagedStorage> {
        Rc::clone(&self.storage) as _
    }
}

impl<S> SyncHolder for Probe<S> {}

impl<S> PersistManagedHolder for Probe<S> {}

/// The update as the other side gets it.
pub fn through_bytes(update: &SyncUpdate) -> SyncUpdate {
    let mut writer = Writer::new();
    update.write(&mut writer);
    let mut reader = Reader::new(writer.as_bytes());
    let read = SyncUpdate::read(&mut reader).unwrap();
    assert_eq!(reader.remaining(), 0);
    read
}

/// `BlockPos.asLong`: 26 bits of x, 26 of z and 12 of y.
pub fn as_long(pos: BlockPos) -> i64 {
    let bits = |value: i32, count: u32| i64::from(value) & ((1 << count) - 1);
    bits(pos.x, 26) << 38 | bits(pos.z, 26) << 12 | bits(pos.y, 12)
}

/// `BlockPos.of`.
pub fn of_long(packed: i64) -> BlockPos {
    let part = |shift: u32, count: u32| (packed << shift >> (64 - count)) as i32;
    BlockPos::new(part(0, 26), part(52, 12), part(26, 26))
}

/// A `@ManagedCodec` that saves the position in `field` as a number.
pub fn packed_pos<S: 'static>(
    name: &str,
    field: fn(&mut S) -> &mut BlockPos,
) -> ManagedKey<i64, S> {
    ManagedKey::new(
        name,
        move |holder: &Shared<S>| as_long(*field(&mut holder.borrow_mut())),
        Some(move |holder: &Shared<S>, packed| {
            *field(&mut holder.borrow_mut()) = of_long(packed);
        }),
        Accessor::unique(),
    )
}

/// [`packed_pos`], for a field that can be null.
pub fn maybe_packed_pos<S: 'static>(
    name: &str,
    field: fn(&mut S) -> &mut Option<BlockPos>,
) -> ManagedKey<Option<i64>, S> {
    ManagedKey::new(
        name,
        move |holder: &Shared<S>| field(&mut holder.borrow_mut()).map(as_long),
        Some(move |holder: &Shared<S>, packed: Option<i64>| {
            *field(&mut holder.borrow_mut()) = packed.map(of_long);
        }),
        Accessor::unique(),
    )
}

/// `Direction`, of which the one in `utils::data` can be neither saved nor sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

pub fn stack(id: &str, count: i32) -> ItemStack {
    ItemStack::of(format!("minecraft:{id}"), count)
}

/// `ItemStackTransfer`, and `LockableItems` with it, which saves something next to its slots.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Items {
    pub slots: Vec<Option<ItemStack>>,
    pub locked: bool,
}

impl Items {
    pub fn new(size: usize) -> Self {
        Self {
            slots: vec![None; size],
            locked: false,
        }
    }

    pub fn with(size: usize, first: &[ItemStack]) -> Self {
        let mut items = Self::new(size);
        for (slot, stack) in items.slots.iter_mut().zip(first) {
            *slot = Some(stack.clone());
        }
        items
    }

    /// The stack in a slot that has one.
    pub fn at(&mut self, slot: usize) -> &mut ItemStack {
        self.slots[slot].as_mut().unwrap()
    }
}

/// `FluidStorage`, and `LockableTank`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tank {
    pub capacity: i32,
    pub fluid: Option<ItemStack>,
    pub locked: bool,
}

impl Tank {
    pub fn new(capacity: i32) -> Self {
        Self {
            capacity,
            fluid: None,
            locked: false,
        }
    }

    /// `fill`, with water.
    pub fn fill(&mut self, amount: i32) {
        let fluid = self.fluid.get_or_insert_with(|| stack("water", 0));
        fluid.count = (fluid.count + amount).min(self.capacity);
    }
}

/// `Part` — an object with managed fields of its own, the way a machine owns its recipe logic.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub progress: i32,
    pub duration: i32,
    pub working: bool,
    pub consumed: i64,
    pub speed: f32,
}

impl Part {
    /// Whoever owns it has it [report](Probe::reports_to) there.
    pub fn probe() -> Probe<Self> {
        let mut fields = FieldHolder::new("Part");
        fields.push(Rc::new(key!(Self, progress).persisted().dest_sync()));
        fields.push(Rc::new(key!(Self, duration).persisted().dest_sync()));
        fields.push(Rc::new(key!(Self, working).persisted().dest_sync()));
        fields.push(Rc::new(key!(Self, consumed).persisted().dest_sync()));
        fields.push(Rc::new(key!(Self, speed).persisted().dest_sync()));
        let part = Self {
            progress: 0,
            duration: 200,
            working: false,
            consumed: 0,
            speed: 1.0,
        };
        Probe::new(part, &fields)
    }
}

#[test]
fn a_position_is_packed_as_minecraft_does() {
    let pos = BlockPos::new(1, -2, 3);
    assert_eq!(as_long(pos), 274_877_923_326);
    assert_eq!(as_long(BlockPos::new(-1, -1, -1)), -1);
    for pos in [pos, BlockPos::new(-30_000_000, 319, 29_999_999)] {
        assert_eq!(of_long(as_long(pos)), pos);
    }
}
