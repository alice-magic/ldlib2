//! What a field looks like on the way, and what comes back: `ManagedCodecTest` and `MapSerializationTest`.
//!
//! Java has each test of a map twice, for NBT and for a buffer, since each accessor is written twice. Here a
//! buffer holds what is saved, so [`round_trip`] goes both ways and one test is enough.
//!
//! What it tests under `autoFabricate` is that a list or a map can have entries put into it whose type is
//! read-only, by finding a constructor without arguments. serde makes them of the data. The test that there
//! has to be such a constructor is the opposite here, and so is what it asserts.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use glam::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use ldlib2::syncdata::{
    Accessor, DynManagedKey, FieldHolder, ManagedKey, PersistManagedHolder, PersistedSerializable,
    ReadOnlyManaged, Reader, Writer,
};
use ldlib2::utils::data::{BlockPos, Direction, ItemStack};
use ldlib2::utils::persisted_parser::PersistedParser;

use crate::probe::{Probe, Shared, key, maybe_packed_pos, packed_pos, stack};

// ---- a codec of one's own ----

/// `CodecHolder`.
#[derive(Clone, Debug, Default, PartialEq)]
struct Coded {
    pos: BlockPos,
    plain_pos: BlockPos,
    name: String,
    tags: Vec<String>,
    count: i32,
    configured: BlockPos,
}

/// `filled`.
fn coded() -> Coded {
    Coded {
        pos: BlockPos::new(1, -2, 3),
        plain_pos: BlockPos::new(1, -2, 3),
        name: "steve".into(),
        tags: vec!["a".into(), "b".into()],
        count: 42,
        configured: BlockPos::new(4, 5, 6),
    }
}

fn coded_parser(pos: impl DynManagedKey<Coded> + 'static) -> Rc<PersistedParser<Coded>> {
    let mut fields = FieldHolder::new("Coded");
    fields.push(Rc::new(pos));
    fields.push(Rc::new(key!(Coded, plain_pos).persisted()));
    fields.push(Rc::new(key!(Coded, name).persisted()));
    fields.push(Rc::new(key!(Coded, tags).persisted()));
    let count = ManagedKey::new(
        "count",
        |holder: &Shared<Coded>| holder.borrow().count.to_string(),
        Some(|holder: &Shared<Coded>, text: String| {
            if let Ok(count) = text.parse() {
                holder.borrow_mut().count = count;
            }
        }),
        Accessor::unique(),
    );
    fields.push(Rc::new(count.persisted()));
    let configured = packed_pos("configured", |c: &mut Coded| &mut c.configured);
    fields.push(Rc::new(configured.persisted()));
    Rc::new(PersistedParser::new().fields(&fields))
}

/// `posCodec` as `CodecHolder` has it.
fn as_number() -> ManagedKey<i64, Coded> {
    packed_pos("pos", |c: &mut Coded| &mut c.pos).persisted()
}

fn saved<H: 'static>(parser: &Rc<PersistedParser<H>>, state: H) -> Value {
    parser.bind(&Rc::new(RefCell::new(state))).to_value()
}

/// `codecShapesSavedValue`.
#[test]
fn a_codec_decides_what_is_saved() {
    let parser = coded_parser(as_number());
    let saved = saved(&parser, coded());
    assert_eq!(saved["pos"], json!(274_877_923_326_i64));
    assert_eq!(saved["plain_pos"], json!([1, -2, 3]));
    assert_eq!(saved["count"], json!("42"));
    assert!(saved["configured"].is_i64());
    let read = parser.decode(Coded::default, &saved).unwrap();
    assert_eq!(*read.borrow(), coded());
}

/// `streamCodecSyncsValue`. The name there has a stream codec that shouts, so that Java can tell which of
/// the two codecs a value went through. There is one here, and it does not.
#[test]
fn a_stream_has_in_it_what_is_saved() {
    let parser = coded_parser(as_number());
    let received = through_buffer(&saved(&parser, coded()));
    let read = parser.decode(Coded::default, &received).unwrap();
    assert_eq!(*read.borrow(), coded());
}

/// `subclassOverridesCodec`.
#[test]
fn a_type_with_another_codec_leaves_the_first_alone() {
    let base = coded_parser(as_number());
    let sub = coded_parser(key!(Coded, pos).persisted());
    assert!(saved(&base, coded())["pos"].is_i64());
    let saved_by_sub = saved(&sub, coded());
    assert_eq!(saved_by_sub["pos"], json!([1, -2, 3]));
    assert!(saved(&base, coded())["pos"].is_i64());
    let read = sub.decode(Coded::default, &saved_by_sub).unwrap();
    assert_eq!(read.borrow().pos, coded().pos);
}

/// `codecFieldNoticesInPlaceChange`.
#[test]
fn a_field_with_a_codec_notices_a_change_in_place() {
    let holder = Rc::new(RefCell::new(Coded::default()));
    let field = key!(Coded, tags).persisted().create_ref(&holder);
    field.update();
    assert!(!field.is_persisted_dirty());
    holder.borrow_mut().tags.push("c".into());
    field.update();
    assert!(field.is_persisted_dirty());
}

/// `SyncedHolder`.
#[derive(Default)]
struct Synced {
    pos: BlockPos,
    tags: Vec<String>,
    maybe_pos: Option<BlockPos>,
}

fn synced(pos: ManagedKey<impl Codec, Synced>) -> Probe<Synced> {
    let mut fields = FieldHolder::new("Synced");
    fields.push(Rc::new(pos.persisted().dest_sync()));
    fields.push(Rc::new(key!(Synced, tags).dest_sync()));
    let maybe_pos = maybe_packed_pos("maybe_pos", |s: &mut Synced| &mut s.maybe_pos);
    fields.push(Rc::new(maybe_pos.persisted().dest_sync()));
    Probe::new(Synced::default(), &fields)
}

/// What a key can be of.
trait Codec: Clone + Serialize + for<'de> Deserialize<'de> + 'static {}
impl<T: Clone + Serialize + for<'de> Deserialize<'de> + 'static> Codec for T {}

fn synced_as_number() -> Probe<Synced> {
    synced(packed_pos("pos", |s: &mut Synced| &mut s.pos))
}

fn tags(probe: &Probe<Synced>) -> Vec<String> {
    probe.state.borrow().tags.clone()
}

/// `storageSyncsThroughCodecs`.
#[test]
fn what_has_a_codec_is_synced() {
    let (server, client) = (synced_as_number(), synced_as_number());
    let change = |change: fn(&mut Synced)| change(&mut server.state.borrow_mut());
    change(|s| s.pos = BlockPos::new(5, 6, 7));
    change(|s| s.tags.push("a".into()));
    server.init_client(&client);
    assert_eq!(client.state.borrow().pos, BlockPos::new(5, 6, 7));
    assert_eq!(tags(&client), ["a"]);
    assert_eq!(client.state.borrow().maybe_pos, None);

    change(|s| s.pos = BlockPos::new(-1, 2, -3));
    change(|s| s.tags.push("b".into()));
    change(|s| s.maybe_pos = Some(BlockPos::splat(9)));
    let update = server.sync_to(&client).unwrap();
    assert_eq!(update.changed.count(), 3);
    assert_eq!(client.state.borrow().pos, BlockPos::new(-1, 2, -3));
    assert_eq!(tags(&client), ["a", "b"]);
    assert_eq!(client.state.borrow().maybe_pos, Some(BlockPos::splat(9)));

    change(|s| s.tags.push("c".into()));
    let update = server.sync_to(&client).unwrap();
    assert_eq!(update.changed.count(), 1, "only the tags");
    assert_eq!(tags(&client), ["a", "b", "c"]);

    change(|s| s.maybe_pos = None);
    assert!(server.sync_to(&client).is_some());
    assert_eq!(client.state.borrow().maybe_pos, None);
    assert_eq!(server.sync_to(&client), None);
}

/// `storagePersistsThroughCodec`.
#[test]
fn what_has_a_codec_is_saved() {
    let source = synced_as_number();
    *source.state.borrow_mut() = Synced {
        pos: BlockPos::new(5, 6, 7),
        tags: vec!["a".into()],
        maybe_pos: Some(BlockPos::ONE),
    };
    let mut tag = Map::new();
    assert!(source.save_managed_persistent_data(&mut tag, false));
    assert!(tag["managed"]["pos"].is_i64());
    assert_eq!(tag["managed"].get("tags"), None, "it is only synced");

    let loaded = synced_as_number();
    assert!(loaded.load_managed_persistent_data(&tag));
    assert_eq!(loaded.state.borrow().pos, BlockPos::new(5, 6, 7));
    assert_eq!(loaded.state.borrow().maybe_pos, Some(BlockPos::ONE));
    assert_eq!(tags(&loaded), [""; 0]);

    source.state.borrow_mut().maybe_pos = None;
    let mut tag = Map::new();
    source.save_managed_persistent_data(&mut tag, false);
    assert!(loaded.load_managed_persistent_data(&tag));
    assert_eq!(loaded.state.borrow().maybe_pos, None);
}

/// `subclassOverridesStreamCodec`, as far as there is one: each of two types that sync the same field in
/// another way uses its own. That Java's first sync goes through the codec and later ones through the stream
/// codec is a difference that cannot be here.
#[test]
fn two_types_that_sync_one_field_in_two_ways() {
    let moved = BlockPos::new(6, 6, 7);
    let shifted = || {
        let pos = ManagedKey::new(
            "pos",
            |holder: &Shared<Synced>| holder.borrow().pos,
            Some(|holder: &Shared<Synced>, pos: BlockPos| {
                holder.borrow_mut().pos = pos + BlockPos::Y
            }),
            Accessor::unique(),
        );
        synced(pos)
    };
    let kinds: [(&dyn Fn() -> Probe<Synced>, _); 2] =
        [(&shifted, moved + BlockPos::Y), (&synced_as_number, moved)];
    for (holder, expected) in kinds {
        let (server, client) = (holder(), holder());
        server.init_client(&client);
        server.state.borrow_mut().pos = moved;
        assert!(server.sync_to(&client).is_some());
        assert_eq!(client.state.borrow().pos, expected);
    }
}

// ---- maps ----

/// `NestedReadOnly`: an object that is loaded into, and not replaced.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
struct Nested {
    counter: i32,
    label: String,
}

fn nested(counter: i32, label: &str) -> Nested {
    Nested {
        counter,
        label: label.into(),
    }
}

/// `writeCustomData` and `readCustomData`.
fn through_buffer(saved: &Value) -> Value {
    let mut writer = Writer::new();
    writer.write_value(saved);
    Reader::new(writer.as_bytes()).read_value()
}

/// Saves `from` and loads that into `into`. Then again, through a buffer.
fn round_trip<H: Clone + 'static>(parser: &Rc<PersistedParser<H>>, from: &H, into: H) -> [H; 2] {
    let direct = saved(parser, from.clone());
    let received = through_buffer(&direct);
    [direct, received].map(|saved| {
        let read = parser.decode(|| into.clone(), &saved).unwrap();
        let read = read.borrow();
        read.clone()
    })
}

/// `MapHolder` and `AutoFabHolder`, their maps of values.
#[derive(Clone, Debug, Default, PartialEq)]
struct Maps {
    string_int: HashMap<String, i32>,
    string_stack: HashMap<String, ItemStack>,
    dir_vec: HashMap<Direction, Vec3>,
    string_nested: HashMap<String, Nested>,
    string_list: HashMap<String, Vec<BlockPos>>,
    list: Vec<Nested>,
}

fn maps_parser() -> Rc<PersistedParser<Maps>> {
    let mut fields = FieldHolder::new("Maps");
    fields.push(Rc::new(key!(Maps, string_int).persisted()));
    fields.push(Rc::new(key!(Maps, string_stack).persisted()));
    fields.push(Rc::new(key!(Maps, dir_vec).persisted()));
    fields.push(Rc::new(key!(Maps, string_nested).persisted()));
    fields.push(Rc::new(key!(Maps, string_list).persisted()));
    fields.push(Rc::new(key!(Maps, list).persisted()));
    Rc::new(PersistedParser::new().fields(&fields))
}

fn map<V, const N: usize>(entries: [(&str, V); N]) -> HashMap<String, V> {
    entries.into_iter().map(|(k, v)| (k.into(), v)).collect()
}

/// `normal()` of `Direction`.
fn sides() -> HashMap<Direction, Vec3> {
    HashMap::from([
        (Direction::Down, Vec3::NEG_Y),
        (Direction::Up, Vec3::Y),
        (Direction::North, Vec3::NEG_Z),
        (Direction::South, Vec3::Z),
        (Direction::West, Vec3::NEG_X),
        (Direction::East, Vec3::X),
    ])
}

/// What a `Maps` has in it that is loaded into another one with something else in it.
fn stale() -> Maps {
    Maps {
        string_int: map([("garbage", 999)]),
        string_stack: map([("garbage", stack("dirt", 1))]),
        dir_vec: HashMap::from([(Direction::Up, Vec3::ZERO)]),
        string_nested: map([("old", nested(99, "X"))]),
        string_list: map([("old", vec![BlockPos::splat(99)])]),
        list: vec![nested(99, "stale")],
    }
}

/// `directKDirectV_nbtRoundTrip`, `directKCustomV_nbtRoundTrip`, `enumKVectorV_nbtRoundTrip`,
/// `bufferRoundTrip` and the six of `autoFabricate_…RoundTrip`. What was there before is gone.
#[test]
fn a_map_of_values_comes_back_as_it_was() {
    let from = Maps {
        string_int: map([("a", 1), ("b", 2), ("c", -42)]),
        string_stack: map([
            ("diamond", stack("diamond", 7)),
            ("apple", stack("apple", 64)),
        ]),
        dir_vec: sides(),
        string_nested: map([
            ("alpha", nested(1, "A")),
            ("beta", nested(2, "B")),
            ("gamma", nested(3, "G")),
        ]),
        string_list: map([
            ("a", vec![BlockPos::new(1, 2, 3), BlockPos::new(4, 5, 6)]),
            ("b", vec![BlockPos::new(-1, 0, 1)]),
            ("c", vec![]),
        ]),
        list: vec![nested(1, "one"), nested(2, "two"), nested(3, "three")],
    };
    for read in round_trip(&maps_parser(), &from, stale()) {
        assert_eq!(read, from);
    }
}

/// `emptyMap_nbtRoundTrip`.
#[test]
fn an_empty_map_empties_the_one_it_is_loaded_into() {
    for read in round_trip(&maps_parser(), &Maps::default(), stale()) {
        assert_eq!(read, Maps::default());
    }
}

/// `wireFormatShape_nbt`. Java writes a map as a flat list, key, value, key, value, for in NBT only text can
/// be a key: four entries for these two. JSON has the same rule, and here a map with such keys is written as
/// one. One with others has to be a list of pairs, which [`field`](ldlib2::syncdata::field) says.
#[test]
fn a_map_is_saved_as_one() {
    let from = Maps {
        string_int: map([("a", 1), ("b", 2)]),
        ..Maps::default()
    };
    let saved = saved(&maps_parser(), from);
    assert_eq!(saved["string_int"], json!({"a": 1, "b": 2}));
}

/// `NoCtorNested`, which has nothing to make an empty one with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct NoDefault {
    x: i32,
}

#[derive(Clone)]
struct NoDefaults {
    entries: HashMap<String, NoDefault>,
}

/// `autoFabricate_fallsBackToError_whenNoCtor`, which is an error in Java and works here.
#[test]
fn a_type_without_a_default_is_loaded_too() {
    let holder = |key, x| NoDefaults {
        entries: map([(key, NoDefault { x })]),
    };
    let mut fields = FieldHolder::new("NoDefaults");
    fields.push(Rc::new(key!(NoDefaults, entries).persisted()));
    let parser = Rc::new(PersistedParser::new().fields(&fields));
    for read in round_trip(&parser, &holder("k1", 7), holder("other", 99)) {
        assert_eq!(read.entries, holder("k1", 7).entries);
    }
}

/// The entries of `readOnlyValues`, which others may have hold of.
type Kept = BTreeMap<String, Rc<RefCell<Nested>>>;

fn kept<const N: usize>(entries: [(&str, Nested); N]) -> Kept {
    let entries = entries.into_iter();
    let entries = entries.map(|(key, value)| (key.to_owned(), Rc::new(RefCell::new(value))));
    entries.collect()
}

/// A field that loads into the objects that are there, and makes none.
fn kept_key<S: 'static>(
    name: &str,
    field: fn(&S) -> &Kept,
) -> ManagedKey<BTreeMap<String, Nested>, S> {
    ManagedKey::new(
        name,
        move |holder: &Shared<S>| {
            let holder = holder.borrow();
            let entries = field(&holder).iter();
            let entries = entries.map(|(key, own)| (key.clone(), own.borrow().clone()));
            entries.collect()
        },
        Some(move |holder: &Shared<S>, read: BTreeMap<String, Nested>| {
            for (key, value) in read {
                if let Some(own) = field(&holder.borrow()).get(&key) {
                    own.replace(value);
                }
            }
        }),
        Accessor::unique(),
    )
}

/// `directKReadOnlyV_nbtRoundTrip` and `directKReadOnlyV_bufRoundTrip`: whoever has hold of what is in the map
/// sees what was loaded. That the objects stay is up to the key, and so not asserted.
#[test]
fn what_is_loaded_goes_into_the_objects_there_are() {
    let mut fields = FieldHolder::<Kept>::new("Kept");
    fields.push(Rc::new(kept_key("values", |kept: &Kept| kept).persisted()));
    let parser = Rc::new(PersistedParser::new().fields(&fields));
    let from = kept([("k1", nested(11, "one")), ("k2", nested(22, "two"))]);
    let direct = saved(&parser, from.clone());
    for saved in [through_buffer(&direct), direct] {
        let into = kept([("k1", Nested::default()), ("k2", Nested::default())]);
        parser.decode(|| into.clone(), &saved).unwrap();
        assert_eq!(into, from);
    }
}

/// The fields of `MapHolder` that are `@ReadOnlyManaged`: each entry is there first, made of a list of the
/// keys, and is then loaded into. The objects of the first are only ever loaded into, so without the keys
/// nothing would come of it. A map with keys that are no text is a list of pairs.
#[derive(Clone, Debug, Default, PartialEq)]
struct Managed {
    ro_managed: Kept,
    ro_list: BTreeMap<String, Vec<BlockPos>>,
    ro_key: Vec<(Nested, i32)>,
    ro_both: Vec<(Nested, Nested)>,
}

/// A field that says which keys it has, and makes an entry of each.
fn managed<T: Codec + Default>(
    key: ManagedKey<T, Managed>,
    keys: fn(&Managed) -> Value,
    make: fn(&mut Managed, &Value),
) -> Rc<dyn DynManagedKey<Managed>> {
    let of = ReadOnlyManaged::new(
        move |holder: &Shared<Managed>| json!({"keys": keys(&holder.borrow())}),
        move |holder: &Shared<Managed>, uid: &Value| make(&mut holder.borrow_mut(), &uid["keys"]),
    );
    Rc::new(key.persisted().dest_sync().read_only_managed(of))
}

/// The entries of a map or a list, each as `value` makes it.
fn made<K: for<'a> Deserialize<'a>, V, C: FromIterator<(K, V)>>(
    keys: &Value,
    value: fn() -> V,
) -> C {
    let keys: Vec<K> = serde_json::from_value(keys.clone()).unwrap();
    keys.into_iter().map(|key| (key, value())).collect()
}

fn managed_fields() -> FieldHolder<Managed> {
    let mut fields = FieldHolder::new("Managed");
    fields.push(managed(
        kept_key("ro_managed", |m: &Managed| &m.ro_managed),
        |m| m.ro_managed.keys().cloned().collect(),
        |m, keys| m.ro_managed = made(keys, Rc::default),
    ));
    fields.push(managed(
        key!(Managed, ro_list),
        |m| m.ro_list.keys().cloned().collect(),
        |m, keys| m.ro_list = made(keys, Vec::new),
    ));
    fields.push(managed(
        key!(Managed, ro_key),
        |m| m.ro_key.iter().map(|(key, _)| json!(key)).collect(),
        |m, keys| m.ro_key = made(keys, || 0),
    ));
    fields.push(managed(
        key!(Managed, ro_both),
        |m| m.ro_both.iter().map(|(key, _)| json!(key)).collect(),
        |m, keys| m.ro_both = made(keys, Nested::default),
    ));
    fields
}

fn managed_state() -> Managed {
    let positions = vec![BlockPos::new(1, 2, 3), BlockPos::new(4, 5, 6)];
    Managed {
        ro_managed: kept([
            ("alpha", nested(1, "A")),
            ("beta", nested(2, "B")),
            ("gamma", nested(3, "G")),
        ]),
        ro_list: BTreeMap::from([
            ("alpha".into(), positions),
            ("beta".into(), vec![BlockPos::new(-7, 8, -9)]),
            ("gamma".into(), vec![]),
        ]),
        ro_key: vec![
            (nested(1, "alpha"), 100),
            (nested(2, "beta"), 200),
            (nested(3, "gamma"), -7),
        ],
        ro_both: vec![
            (nested(1, "alpha"), nested(11, "vA")),
            (nested(2, "beta"), nested(22, "vB")),
        ],
    }
}

/// Another one, with keys that are not in [`managed_state`].
fn other_keys() -> Managed {
    Managed {
        ro_managed: kept([("old1", nested(99, "X")), ("old2", nested(100, "Y"))]),
        ro_list: BTreeMap::from([("old".into(), vec![BlockPos::splat(99)])]),
        ro_key: vec![(nested(99, "old"), 0)],
        ro_both: vec![],
    }
}

/// `readOnlyManagedMap_nbtRoundTrip`, and `…RoundTrip` of `readOnlyManagedListMap`, `readOnlyKDirectV` and
/// `readOnlyKReadOnlyV`, each with NBT and a buffer.
#[test]
fn a_map_that_is_made_first_has_the_keys_it_was_saved_with() {
    let parser = Rc::new(PersistedParser::new().fields(&managed_fields()));
    for read in round_trip(&parser, &managed_state(), other_keys()) {
        assert_eq!(read, managed_state());
    }
    let saved = saved(&parser, managed_state());
    let keys = json!({"keys": ["alpha", "beta", "gamma"]});
    assert_eq!(saved["ro_managed"]["uid"], keys);
}

/// The same four fields, synced. Java has only the two ways above.
#[test]
fn a_map_that_is_made_first_is_synced_with_its_keys() {
    let fields = managed_fields();
    let (server, client) = (
        Probe::new(managed_state(), &fields),
        Probe::new(other_keys(), &fields),
    );
    server.init_client(&client);
    assert_eq!(*client.state.borrow(), managed_state());
    server.settle();
    let mut state = server.state.borrow_mut();
    state.ro_managed.remove("beta");
    state.ro_key[0].1 = 5;
    drop(state);
    let update = server.sync_to(&client).unwrap();
    assert_eq!(server.names(&update), ["ro_managed", "ro_key"]);
    assert_eq!(*client.state.borrow(), *server.state.borrow());
}
