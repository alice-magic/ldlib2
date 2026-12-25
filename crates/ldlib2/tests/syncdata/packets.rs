//! `SyncPacketBatchTest` and `RPCManagedHolderTest` — the updates of several blocks at once, and calls.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Map, Value, json};

use ldlib2::syncdata::{
    BitSet, FieldHolder, FieldManagedStorage, ManagedHolder, ManagedStorage, MultiManagedStorage,
    Reader, RpcArgMeta, RpcManagedHolder, RpcMethod, RpcMethodMeta, RpcSender, SyncHolder,
    SyncPacketBatch, SyncUpdate, TypeDesc, Writer,
};
use ldlib2::utils::Rng;
use ldlib2::utils::data::BlockPos;

use crate::machine::{Block, State, machine};
use crate::probe::{Shared, through_bytes};

type Batch = SyncPacketBatch<BlockPos>;

fn bits(indices: &[usize]) -> BitSet {
    let mut bits = BitSet::new();
    indices.iter().for_each(|i| bits.set(*i));
    bits
}

fn update(changed: &[usize], data: Vec<u8>, extra: Value) -> SyncUpdate {
    let Value::Object(extra) = extra else {
        panic!("{extra} is not a map");
    };
    SyncUpdate {
        changed: bits(changed),
        data,
        extra,
    }
}

/// `batchedPacketRoundTrips`. The position and the type of the block are written by whoever sends.
#[test]
fn several_updates_in_one_packet_are_read_one_after_another() {
    let mut rng = Rng::from_seed(42);
    let big: Vec<u8> = (0..10_000).map(|_| rng.next_u64() as u8).collect();
    let name = "\u{5b57}".repeat(4000);
    let updates = [
        update(&[0, 3], vec![1, 2, 3], json!({})),
        update(&[], vec![], json!({"a": 1, "b": "text", "c": {"d": 2.5}})),
        update(&[70], big, json!({})),
        update(&[1], vec![4], json!({"\u{540d}\u{5b57}": name})),
    ];
    let mut writer = Writer::new();
    let mut end = 0;
    for update in &updates {
        update.write(&mut writer);
        let written = writer.as_bytes().len() - end;
        assert!(written <= update.size_bound(), "{written} bytes");
        end += written;
    }
    let mut reader = Reader::new(writer.as_bytes());
    for update in updates {
        assert_eq!(SyncUpdate::read(&mut reader), Some(update));
    }
    assert_eq!(reader.remaining(), 0);
}

/// `packingKeepsOrderAndSize`.
#[test]
fn packing_keeps_order_and_size() {
    const MAX_BYTES: usize = 400;
    let sizes = [100, 100, 300, 50, 1000, 10, 0, 0];
    let entries: Vec<_> = sizes
        .iter()
        .enumerate()
        .map(|(i, size)| {
            let pos = BlockPos::new(i as i32, 0, 0);
            (pos, update(&[1], vec![0; *size], json!({})))
        })
        .collect();
    let packets = Batch::pack(entries.clone(), MAX_BYTES);
    assert_eq!(packets.concat(), entries, "in order, and all of them");
    for packet in &packets {
        let bound: usize = packet.iter().map(|(_, update)| update.size_bound()).sum();
        assert!(bound <= MAX_BYTES || packet.len() == 1, "{bound} bytes");
        let mut writer = Writer::new();
        packet
            .iter()
            .for_each(|(_, update)| update.write(&mut writer));
        assert!(writer.as_bytes().len() <= bound);
    }
    assert!(
        packets.contains(&vec![entries[4].clone()]),
        "it is too large"
    );
    assert!(packets.len() < entries.len(), "some are together");
    assert!(Batch::pack(vec![], MAX_BYTES).is_empty());
}

fn sync_index(name: &str) -> usize {
    let fields = machine(BlockPos::ZERO).0.storage().sync_fields();
    fields.iter().position(|own| own.name() == name).unwrap()
}

/// `counterUpdate`.
fn counter_update(counter: i32) -> SyncUpdate {
    let (source, _) = machine(BlockPos::ZERO);
    source.state().borrow_mut().counter = counter;
    let mut writer = Writer::new();
    let field = source.storage().find("counter").unwrap();
    field.read_sync_to_stream(&mut writer);
    update(&[sync_index("counter")], writer.into_bytes(), json!({}))
}

/// `clientAppliesEachEntryToItsBlockEntity`. Which block is at a position, and whether it is of the type that
/// was sent, is known to whoever has the level.
#[test]
fn an_update_that_cannot_be_read_does_not_stop_the_ones_after_it() {
    let positions = [1, 3, 5].map(|x| BlockPos::new(x, 2, 1));
    let blocks: HashMap<BlockPos, Block> = positions.map(|pos| (pos, machine(pos).0)).into();
    let [first, second, broken] = positions;
    let corrupt = update(&[sync_index("label")], vec![0xff], json!({}));
    let packet = [
        (first, counter_update(5)),
        (BlockPos::new(7, 2, 1), counter_update(11)),
        (broken, corrupt),
        (second, counter_update(7)),
    ];
    let applied: Vec<_> = packet
        .iter()
        .map(|(pos, update)| Some(blocks.get(pos)?.handle_sync_packet(&through_bytes(update))))
        .collect();
    assert_eq!(applied, [Some(true), None, Some(false), Some(true)]);
    let counter = |pos| blocks[&pos].state().borrow().counter;
    assert_eq!((counter(first), counter(second)), (5, 7));
    assert_eq!(*blocks[&broken].state().borrow(), State::default());
}

/// A block that sends a note with its fields.
struct WithNote(Block);

impl ManagedHolder for WithNote {
    fn root_storage(&self) -> Rc<dyn ManagedStorage> {
        self.0.root_storage()
    }
}

impl SyncHolder for WithNote {
    fn write_custom_sync_data(&self, out: &mut Map<String, Value>) {
        out.insert("note".into(), "first".into());
    }
}

/// `serverBatchesDefaultPacketsAndSkipsBrokenUpdates`, but for a block that was removed, a holder that
/// throws and one with a packet of its own. The first is not in the list of whoever goes through it, the
/// second does not exist, and packets are not made here at all.
#[test]
fn what_a_block_adds_goes_with_its_fields_and_no_other() {
    let (first, second) = (BlockPos::new(1, 2, 3), BlockPos::new(7, 8, 9));
    let mut batch = Batch::new();
    let noted = WithNote(machine(first).0);
    noted.0.state().borrow_mut().counter = 1;
    assert!(batch.sync(&noted, first, noted.0.tracking_pos(), false));
    let (plain, _) = machine(second);
    plain.state().borrow_mut().counter = 1;
    assert!(batch.sync(&plain, second, plain.tracking_pos(), false));
    let mut sent = vec![];
    batch.send(|_| true, |chunk, packets| sent.push((chunk, packets)));
    let [(chunk, packets)] = &sent[..] else {
        panic!("{} chunks", sent.len());
    };
    assert_eq!((*chunk, packets.len()), ((0, 0), 1));
    let positions: Vec<_> = packets[0].iter().map(|(pos, _)| *pos).collect();
    assert_eq!(positions, [first, second]);
    assert_eq!(json!(packets[0][0].1.extra), json!({"note": "first"}));
    assert!(packets[0][1].1.extra.is_empty());
}

/// `TestRPCManagedHolder`.
#[derive(Default)]
struct Several(Rc<MultiManagedStorage>);

impl ManagedHolder for Several {
    fn root_storage(&self) -> Rc<dyn ManagedStorage> {
        Rc::clone(&self.0) as _
    }
}

impl RpcManagedHolder for Several {}

/// `handleRPCPacketInvokesManagedInstanceSelectedByPacketIndex`.
#[test]
fn a_call_is_made_on_the_object_it_names() {
    let mut fields = FieldHolder::<Option<String>>::new("TestManaged");
    let value = RpcArgMeta {
        name: "value".into(),
        ty: TypeDesc::Named("String"),
    };
    let record = RpcMethodMeta::new("record_rpc", vec![value]);
    let invoke = |holder: &Shared<Option<String>>, _: &RpcSender, args: &[Value]| {
        *holder.borrow_mut() = args[0].as_str().map(str::to_owned);
    };
    fields.push_rpc(RpcMethod::new(record, invoke));
    let holder = Several::default();
    let [first, second] = [(); 2].map(|()| {
        let object = Rc::new(RefCell::new(None));
        let storage = FieldManagedStorage::new(fields.create_refs(&object));
        holder.0.attach(Rc::new(storage));
        object
    });

    let data = holder.encode_rpc(1, "record_rpc", &[json!("payload")]);
    let handled = holder.handle_rpc_packet(&RpcSender::Server, &data.unwrap());
    assert_eq!(handled, Ok(()));
    assert_eq!(*first.borrow(), None);
    assert_eq!(second.borrow().as_deref(), Some("payload"));
}
