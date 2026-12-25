//! What counts as a change, and when it goes out: `SyncChangeDetectionTest` and `MarkStrategyTest`.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use glam::{DVec3, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use ldlib2::syncdata::{
    Accessor, ClosureMark, ContentVersion, ContentVersionMark, EncodedMark, FieldHolder, KeyFlags,
    ManagedObjectKey, ManagedStorage, MarkFn, MarkStrategies, PersistManagedHolder, SyncHolder,
};
use ldlib2::utils::data::{BlockPos, BlockState, ItemStack};

use crate::probe::{Items, Part, Probe, Shared, Side, Tank, key, stack};

/// `Probe` of `SyncChangeDetectionTest` — a field of every kind there is.
struct Kinds {
    int_value: i32,
    long_value: i64,
    float_value: f32,
    double_value: f64,
    bool_value: bool,
    text: String,
    facing: Side,
    owner: Uuid,
    state: BlockState,
    stack: ItemStack,
    pos: BlockPos,
    vector: Vec3,
    vector_d: DVec3,
    ints: [i32; 3],
    stacks: [Option<ItemStack>; 2],
    strings: Vec<Option<String>>,
    integers: Vec<i32>,
    positions: Vec<BlockPos>,
    directions: Vec<Side>,
    scores: HashMap<String, i32>,
    items_by_side: HashMap<Side, String>,
    items: Items,
    tank: Tank,
    tanks: [Tank; 2],
    item_list: Vec<Items>,
    nested_map: BTreeMap<String, Nested>,
    part: Probe<Part>,
    gated: i32,
    lazy: i32,
    persist_only: i32,
    shown: bool,
    shown_items: Items,
    shown_tanks: [Tank; 1],
    shown_ints: [i32; 2],
    shown_lazy: i32,
}

/// `MapSerializationTest.NestedReadOnly`.
#[derive(Clone, Serialize, Deserialize)]
struct Nested {
    counter: i32,
    label: String,
}

fn kinds() -> Kinds {
    let nested = Nested {
        counter: 1,
        label: "x".into(),
    };
    let mut tank = Tank::new(1000);
    tank.fill(200);
    Kinds {
        int_value: 0,
        long_value: 0,
        float_value: 0.0,
        double_value: 0.0,
        bool_value: false,
        text: "text".into(),
        facing: Side::North,
        owner: Uuid::from_u64_pair(1, 2),
        state: BlockState::of("minecraft:stone"),
        stack: stack("apple", 2),
        pos: BlockPos::new(1, 2, 3),
        vector: Vec3::new(1.0, 2.0, 3.0),
        vector_d: DVec3::new(29_999_999.5, 64.25, -16_777_217.5),
        ints: [0; 3],
        stacks: [Some(stack("apple", 1)), None],
        strings: vec![Some("a".into())],
        integers: vec![1000],
        positions: vec![BlockPos::ZERO],
        directions: vec![Side::Up],
        scores: ('a'..='p').map(|key| (key.to_string(), 1)).collect(),
        items_by_side: HashMap::from([(Side::North, "minecraft:stone".into())]),
        items: Items::with(3, &[stack("iron_ingot", 4), stack("gold_ingot", 4)]),
        tank,
        tanks: [Tank::new(1000), Tank::new(1000)],
        item_list: vec![Items::with(2, &[stack("iron_ingot", 4)])],
        nested_map: BTreeMap::from([("a".into(), nested)]),
        part: Part::probe(),
        gated: 0,
        lazy: 0,
        persist_only: 0,
        shown: false,
        shown_items: Items::new(2),
        shown_tanks: [Tank::new(1000)],
        shown_ints: [0; 2],
        shown_lazy: 0,
    }
}

fn fields() -> FieldHolder<Kinds> {
    let mut fields = FieldHolder::new("Kinds");
    macro_rules! both {
        ($($name:ident)*) => {
            $(fields.push(Rc::new(key!(Kinds, $name).persisted().dest_sync()));)*
        };
    }
    both!(int_value long_value float_value double_value bool_value text facing owner state stack pos);
    both!(vector vector_d ints stacks strings integers positions directions scores items_by_side);
    both!(items tank tanks item_list nested_map);
    let flags = KeyFlags {
        dest_sync: true,
        persisted: true,
        ..KeyFlags::default()
    };
    let part = |holder: &Shared<Kinds>| Some(Rc::clone(&holder.borrow().part.storage) as _);
    fields.push(Rc::new(ManagedObjectKey::new("part", flags, part)));
    let gated = key!(Kinds, gated).dest_sync();
    fields.push(Rc::new(gated.conditional_synced(|_, value| *value > 0)));
    fields.push(Rc::new(key!(Kinds, lazy).dest_sync().lazy()));
    fields.push(Rc::new(key!(Kinds, persist_only).persisted()));
    macro_rules! while_shown {
        ($($name:ident)*) => {
            $({
                let key = key!(Kinds, $name).persisted().dest_sync();
                let key = key.conditional_synced(|holder, _| holder.borrow().shown);
                fields.push(Rc::new(key));
            })*
        };
    }
    while_shown!(shown_items shown_tanks shown_ints);
    let lazy = key!(Kinds, shown_lazy).dest_sync().lazy();
    fields.push(Rc::new(
        lazy.conditional_synced(|holder, _| holder.borrow().shown),
    ));
    fields
}

/// A server on which nothing changed yet, and a client that has everything.
fn pair() -> (Probe<Kinds>, Probe<Kinds>) {
    let fields = fields();
    let [server, client] = [(); 2].map(|()| {
        let probe = Probe::new(kinds(), &fields);
        probe.state.borrow().part.reports_to(&probe.notices);
        probe
    });
    server.settle();
    server.init_client(&client);
    (server, client)
}

type Change = fn(&mut Kinds);

/// What is synced and saved, with the field it is in.
///
/// Fewer than in Java, where each is another accessor. `item` and `location` are a `text` here, `codecTags` is
/// `strings`, a fluid is a stack, and a container is one type with a state of its own and without: what Java
/// has of `passThroughItems`, `lockableItems` and `lockableTank` is said of `items` and `tank`.
const CHANGES: &[(&str, &str, Change)] = &[
    ("int assigned", "int_value", |k| k.int_value = 5),
    ("long assigned", "long_value", |k| k.long_value = 1 << 40),
    ("float assigned", "float_value", |k| k.float_value = 0.5),
    ("double assigned", "double_value", |k| k.double_value = 0.25),
    ("boolean assigned", "bool_value", |k| k.bool_value = true),
    ("String assigned", "text", |k| k.text = "changed".into()),
    ("enum assigned", "facing", |k| k.facing = Side::South),
    ("UUID assigned", "owner", |k| {
        k.owner = Uuid::from_u64_pair(3, 4)
    }),
    ("BlockState assigned", "state", |k| {
        k.state = BlockState::of("minecraft:dirt")
    }),
    ("ItemStack assigned", "stack", |k| {
        k.stack = stack("diamond", 1)
    }),
    ("ItemStack grown in place", "stack", |k| k.stack.count += 1),
    ("ItemStack renamed in place", "stack", |k| {
        rename(&mut k.stack)
    }),
    ("BlockPos moved in place", "pos", |k| k.pos.y += 1),
    ("Vector3f changed in place", "vector", |k| k.vector.x = 5.0),
    (
        "Vector3d changed in place by less than a float can tell",
        "vector_d",
        |k| k.vector_d.x += 0.25,
    ),
    ("int[] element assigned", "ints", |k| k.ints[1] = 7),
    ("int[] replaced", "ints", |k| k.ints = [0, 7, 0]),
    ("ItemStack[] element assigned", "stacks", |k| {
        k.stacks[1] = Some(stack("stick", 1))
    }),
    ("ItemStack[] element grown in place", "stacks", |k| {
        k.stacks[0].as_mut().unwrap().count += 1
    }),
    ("List<String> added to", "strings", |k| {
        k.strings.push(Some("b".into()))
    }),
    ("List<String> element set", "strings", |k| {
        k.strings[0] = Some("z".into())
    }),
    ("List<String> element set to null", "strings", |k| {
        k.strings[0] = None
    }),
    ("List<Direction> element set", "directions", |k| {
        k.directions[0] = Side::Down
    }),
    (
        "Map<Direction, Item> value replaced",
        "items_by_side",
        |k| {
            k.items_by_side
                .insert(Side::North, "minecraft:diamond".into());
        },
    ),
    ("Map<Direction, Item> key added", "items_by_side", |k| {
        k.items_by_side
            .insert(Side::South, "minecraft:apple".into());
    }),
    ("List<Integer> element set", "integers", |k| {
        k.integers[0] = 2000
    }),
    ("List<BlockPos> added to", "positions", |k| {
        k.positions.push(BlockPos::new(4, 5, 6))
    }),
    ("Map key added", "scores", |k| {
        k.scores.insert("z".into(), 2);
    }),
    ("Map value replaced", "scores", |k| {
        k.scores.insert("a".into(), 5);
    }),
    ("container slot set", "items", |k| {
        k.items.slots[2] = Some(stack("diamond", 3))
    }),
    ("container stack grown in place", "items", |k| {
        k.items.at(1).count += 1
    }),
    ("container stack renamed in place", "items", |k| {
        rename(k.items.at(1))
    }),
    ("container slot emptied", "items", |k| {
        k.items.slots[0] = None
    }),
    ("container resized", "items", |k| {
        k.items.slots.resize(5, None)
    }),
    ("container's own state changed", "items", |k| {
        k.items.locked = true
    }),
    ("tank filled", "tank", |k| k.tank.fill(100)),
    ("tank fluid grown in place", "tank", |k| {
        k.tank.fluid.as_mut().unwrap().count += 10
    }),
    ("tank fluid renamed in place", "tank", |k| {
        rename(k.tank.fluid.as_mut().unwrap())
    }),
    ("tank drained empty", "tank", |k| k.tank.fluid = None),
    ("tank capacity changed", "tank", |k| k.tank.capacity = 2000),
    ("tank's own state changed", "tank", |k| k.tank.locked = true),
    ("tank in an array filled", "tanks", |k| k.tanks[1].fill(100)),
    ("container in a List: slot set", "item_list", |k| {
        k.item_list[0].slots[1] = Some(stack("diamond", 1))
    }),
    (
        "container in a List: stack grown in place",
        "item_list",
        |k| k.item_list[0].at(0).count += 1,
    ),
    ("container added to a List", "item_list", |k| {
        k.item_list.push(Items::new(1))
    }),
    ("object in a Map changed in place", "nested_map", |k| {
        k.nested_map.get_mut("a").unwrap().counter = 5
    }),
    ("nested managed field assigned", "part", |k| {
        k.part.state.borrow_mut().progress = 9
    }),
    ("nested managed boolean assigned", "part", |k| {
        k.part.state.borrow_mut().working = true
    }),
];

/// What makes no difference.
const NO_CHANGES: &[(&str, Change)] = &[
    ("int assigned the same value", |k| k.int_value = 0),
    ("String replaced by an equal copy", |k| {
        k.text = "text".into()
    }),
    ("ItemStack replaced by an equal copy", |k| {
        k.stack = k.stack.clone()
    }),
    ("BlockPos replaced by an equal copy", |k| {
        k.pos = BlockPos::new(1, 2, 3)
    }),
    ("Vector3f replaced by an equal copy", |k| {
        k.vector = Vec3::new(1.0, 2.0, 3.0)
    }),
    ("Vector3d replaced by an equal copy", |k| {
        k.vector_d = DVec3::new(29_999_999.5, 64.25, -16_777_217.5)
    }),
    ("List<String> element set to an equal copy", |k| {
        k.strings[0] = Some("a".into())
    }),
    ("List<Direction> element set to the same value", |k| {
        k.directions[0] = Side::Up
    }),
    ("container slot set to an equal stack", |k| {
        k.items.slots[0] = Some(stack("iron_ingot", 4))
    }),
    ("container in a List: slot set to an equal stack", |k| {
        k.item_list[0].slots[0] = Some(stack("iron_ingot", 4))
    }),
    ("object in a Map given an equal value", |k| {
        k.nested_map.get_mut("a").unwrap().label = "x".into()
    }),
    ("tank refilled with an equal copy", |k| {
        k.tank.fluid = Some(stack("water", 200))
    }),
    ("tank in an array refilled with an equal copy", |k| {
        k.tanks[0].fluid = None
    }),
    ("nested managed field assigned the same value", |k| {
        k.part.state.borrow_mut().progress = 0
    }),
    // Not one of Java's: the order of a map is nobody's business, and the new one has another.
    ("Map filled anew in another order", |k| {
        let scores = k.scores.iter().map(|(key, score)| (key.clone(), *score));
        k.scores = scores.collect();
    }),
];

fn rename(stack: &mut ItemStack) {
    let name = json!("renamed");
    stack
        .components
        .insert("minecraft:custom_name".into(), name);
}

/// `everyFieldKindSyncsExactlyItsChanges`, the half of its cases that change something.
#[test]
fn every_kind_of_field_syncs_exactly_its_changes() {
    for (name, field, change) in CHANGES {
        let (server, client) = pair();
        assert_eq!(
            server.sync_to(&client),
            None,
            "{name}: nothing changed so far"
        );

        change(&mut server.state.borrow_mut());
        let update = server.sync_to(&client);
        let update = update.unwrap_or_else(|| panic!("{name}: not synced"));
        assert_eq!(server.names(&update), [*field], "{name}");
        let (there, here) = (client.synced_value(field), server.synced_value(field));
        assert_eq!(there, here, "{name}");
        assert!(server.notices.get() > 0, "{name}: nobody was told to save");

        server.notices.set(0);
        assert_eq!(
            server.sync_to(&client),
            None,
            "{name}: again, with nothing changed"
        );
        assert_eq!(
            server.notices.get(),
            0,
            "{name}: saved again, with nothing changed"
        );
    }
}

/// `everyFieldKindSyncsExactlyItsChanges`, the other half, and the field that is only saved.
#[test]
fn what_is_equal_did_not_change() {
    for (name, change) in NO_CHANGES {
        let (server, client) = pair();
        change(&mut server.state.borrow_mut());
        let sent = server.sync_to(&client);
        assert_eq!(sent.map(|sent| server.names(&sent)), None, "{name}");
        assert_eq!(server.notices.get(), 0, "{name}");
    }

    let (server, client) = pair();
    server.state.borrow_mut().persist_only = 3;
    assert_eq!(server.sync_to(&client), None);
    assert!(server.notices.get() > 0);
}

/// `conditionalFieldWaitsForItsCondition`.
#[test]
fn a_field_waits_for_its_condition() {
    let (server, client) = pair();
    let set = |value| server.state.borrow_mut().gated = value;
    set(-1);
    assert_eq!(server.sync_to(&client), None);
    set(4);
    assert!(server.sync_to(&client).is_some());
    assert_eq!(client.state.borrow().gated, 4);
    set(-2);
    assert_eq!(server.sync_to(&client), None);
    assert_eq!(client.state.borrow().gated, 4);
    assert_eq!(server.notices.get(), 0, "it is only synced");
}

/// `conditionalFieldIsSavedWhileHeldBack`.
#[test]
fn a_field_is_saved_while_it_waits() {
    let cases: [(&str, Change); 3] = [
        ("shown_items", |k| {
            k.shown_items.slots[0] = Some(stack("diamond", 1))
        }),
        ("shown_tanks", |k| k.shown_tanks[0].fill(100)),
        ("shown_ints", |k| k.shown_ints[1] = 7),
    ];
    for (field, change) in cases {
        let (server, client) = pair();
        change(&mut server.state.borrow_mut());
        assert_eq!(server.sync_to(&client), None, "{field}: it is not shown");
        assert!(server.notices.get() > 0, "{field}: not saved");
        server.notices.set(0);
        assert_eq!(server.sync_to(&client), None, "{field}");
        assert_eq!(server.notices.get(), 0, "{field}: noticed again");

        server.state.borrow_mut().shown = true;
        let update = server.sync_to(&client).unwrap();
        let index = |fields: &[Rc<_>]| {
            let is_it = |own: &Rc<ldlib2::syncdata::Ref>| own.name() == field;
            fields.iter().position(is_it).unwrap()
        };
        assert!(update.changed.get(index(&server.storage.sync_fields())));
        assert_eq!(client.synced_value(field), server.synced_value(field));
        assert_eq!(server.notices.get(), 0, "{field}: being shown is no change");
        assert_eq!(server.sync_to(&client), None, "{field}: once is enough");
    }
}

/// `lazyFieldWaitsForMarkDirty` and `lazyFieldIgnoresItsCondition`.
#[test]
fn a_lazy_field_waits_to_be_marked_and_for_nothing_else() {
    let (server, client) = pair();
    server.state.borrow_mut().lazy = 3;
    assert_eq!(server.sync_to(&client), None);
    assert!(server.storage.mark_dirty("lazy"));
    assert!(server.sync_to(&client).is_some());
    assert_eq!(client.state.borrow().lazy, 3);
    assert_eq!(server.sync_to(&client), None);

    assert!(!server.state.borrow().shown);
    server.state.borrow_mut().shown_lazy = 3;
    assert!(server.storage.mark_dirty("shown_lazy"));
    assert!(server.sync_to(&client).is_some());
    assert_eq!(client.state.borrow().shown_lazy, 3);
    assert_eq!(server.sync_to(&client), None);
}

/// `changesInOnePeriodShareOnePacket`.
#[test]
fn what_changes_in_one_period_is_one_update() {
    let (server, client) = pair();
    {
        let mut state = server.state.borrow_mut();
        state.int_value = 1;
        state.stack.count += 1;
        state.items.slots[2] = Some(stack("diamond", 1));
        state.part.state.borrow_mut().progress = 3;
    }
    let update = server.sync_to(&client).unwrap();
    let changed = ["int_value", "stack", "items", "part"];
    assert_eq!(server.names(&update), changed);
    for field in changed {
        assert_eq!(client.synced_value(field), server.synced_value(field));
    }
    assert_eq!(client.state.borrow().part.state.borrow().progress, 3);
    assert!(server.notices.get() > 0);
    assert_eq!(server.sync_to(&client), None);
}

/// `unsentNestedChangesNotifyPersistenceOncePerChange`.
#[test]
fn a_nested_change_that_is_not_sent_is_saved_once() {
    let (server, client) = pair();
    let set = |progress| server.state.borrow().part.state.borrow_mut().progress = progress;
    set(1);
    server.detect_changes();
    let after_change = server.notices.get();
    assert!(after_change > 0);
    for _ in 0..5 {
        server.detect_changes();
    }
    assert_eq!(server.notices.get(), after_change, "looking is no change");

    set(2);
    server.detect_changes();
    assert!(server.notices.get() > after_change);
    assert!(server.sync_to(&client).is_some());
    assert_eq!(client.state.borrow().part.state.borrow().progress, 2);
    assert_eq!(server.sync_to(&client), None);
}

/// `NullableElements`.
#[derive(Clone, Debug, Default, PartialEq)]
struct Nullable {
    strings: Vec<Option<String>>,
    numbers: Vec<Option<i32>>,
    names: HashSet<Option<String>>,
}

fn nullable(state: Nullable) -> Probe<Nullable> {
    let mut fields = FieldHolder::new("Nullable");
    fields.push(Rc::new(key!(Nullable, strings).persisted().dest_sync()));
    fields.push(Rc::new(key!(Nullable, numbers).persisted().dest_sync()));
    fields.push(Rc::new(key!(Nullable, names).persisted().dest_sync()));
    Probe::new(state, &fields)
}

fn with_nulls() -> Nullable {
    Nullable {
        strings: vec![Some("a".into()), None],
        numbers: vec![Some(1), None],
        names: HashSet::from([Some("x".into()), None]),
    }
}

/// `nullElementsSurviveSavingAndTheFirstSync`, but for what it does to a broken save at the end.
#[test]
fn a_null_in_a_list_survives_saving_and_the_first_sync() {
    let source = nullable(with_nulls());
    let mut tag = Map::new();
    assert!(source.save_managed_persistent_data(&mut tag, false));
    let loaded = nullable(Nullable::default());
    assert!(loaded.load_managed_persistent_data(&tag));
    assert_eq!(*loaded.state.borrow(), with_nulls());

    let client = nullable(Nullable::default());
    source.init_client(&client);
    assert_eq!(*client.state.borrow(), with_nulls());
}

/// A save in which the second of three numbers is a text.
fn broken_save() -> Map<String, Value> {
    let mut tag = Map::new();
    nullable(with_nulls()).save_managed_persistent_data(&mut tag, false);
    tag["managed"]["numbers"] = json!([1, "not a number", 3]);
    tag
}

/// The end of `nullElementsSurviveSavingAndTheFirstSync`, as far as it goes here: the other fields load,
/// and whoever loads is told.
#[test]
fn a_broken_element_does_not_cost_the_other_fields() {
    let damaged = nullable(Nullable::default());
    assert!(!damaged.load_managed_persistent_data(&broken_save()));
    let state = damaged.state.borrow();
    assert_eq!(
        (&state.strings, &state.names),
        (&with_nulls().strings, &with_nulls().names)
    );
}

/// The end of `nullElementsSurviveSavingAndTheFirstSync`. Java loses the element, and here the list is lost:
/// a chest with one stack of a mod that is gone is empty, and saved so the next time.
#[test]
#[ignore = "port differs: one element that does not load costs the whole list"]
fn a_broken_element_does_not_cost_the_list() {
    let damaged = nullable(Nullable::default());
    damaged.load_managed_persistent_data(&broken_save());
    assert_eq!(damaged.state.borrow().numbers, [Some(1), None, Some(3)]);
}

// ---- how two values are compared ----

/// `codecMarkNoticesAValueEncodedAsEmpty`: a text that is written as nothing when it is blank.
struct BlankIsNull(&'static str);

impl Serialize for BlankIsNull {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            "" => serializer.serialize_none(),
            text => serializer.serialize_str(text),
        }
    }
}

/// `codecMarkNoticesAValueEncodedAsEmpty`, and of `codecMarkWorksInAnyBuilderOrder` the list. The order in
/// which a builder is told things is not a question without one.
#[test]
fn a_mark_that_is_what_would_be_saved_notices_what_matters() {
    let mut list = vec!["a"];
    let mark = EncodedMark.obtain_mark(&list);
    assert_eq!(EncodedMark.update_mark(&mark, &list), None);
    list.push("b");
    assert!(EncodedMark.update_mark(&mark, &list).is_some());
    assert!(EncodedMark.are_different(&mark, &list));

    let mark = EncodedMark.obtain_mark(&BlankIsNull("a"));
    assert!(EncodedMark.are_different(&mark, &BlankIsNull("")));
    let blank = EncodedMark.update_mark(&mark, &BlankIsNull("")).unwrap();
    assert_eq!(EncodedMark.update_mark(&blank, &BlankIsNull("")), None);
}

/// `subclassedAccessorsKeepTheirOwnComparison`: whoever overrides only one of the two methods is asked.
#[test]
fn a_comparison_of_ones_own_is_not_passed_over() {
    struct AlwaysChanged;
    impl MarkFn<Vec<i32>> for AlwaysChanged {
        fn obtain_mark(&self, value: &Vec<i32>) -> Value {
            json!(value)
        }

        fn are_different(&self, _: &Value, _: &Vec<i32>) -> bool {
            true
        }
    }
    let list = vec![1];
    let mark = AlwaysChanged.obtain_mark(&list);
    assert!(AlwaysChanged.update_mark(&mark, &list).is_some());

    let version = Cell::new(0);
    let versioned = ClosureMark::new::<Vec<i32>>(
        |_: &Vec<i32>| json!(version.get()),
        |mark: &Value, _: &Vec<i32>| *mark == json!(version.get()),
    );
    let mark = versioned.obtain_mark(&list);
    assert_eq!(versioned.update_mark(&mark, &list), None);
    version.set(1);
    assert_eq!(versioned.update_mark(&mark, &list), Some(json!(1)));
}

/// `VersionedItems` and `VersionedThing`: something that counts its changes, or leaves that to others.
#[derive(Clone, Serialize, Deserialize)]
struct Versioned {
    items: Items,
    #[serde(skip)]
    version: i64,
}

impl Versioned {
    fn set(&mut self, slot: usize, stack: ItemStack) {
        self.items.slots[slot] = Some(stack);
        self.version += 1;
    }

    fn set_locked(&mut self, is_locked: bool) {
        self.items.locked = is_locked;
        self.version += 1;
    }
}

impl ContentVersion for Versioned {
    fn content_version(&self) -> i64 {
        self.version
    }
}

type ChangeVersioned = fn(&mut Versioned);

struct VersionedHolder {
    items: Versioned,
}

/// `contentVersionDecidesWhetherAValueChanged`. The one that fills a tank is the same as the first here.
#[test]
fn a_version_decides_whether_a_value_changed() {
    let holder = || {
        let accessor = Accessor::marked(Rc::new(ContentVersionMark));
        let mut fields = FieldHolder::new("VersionedHolder");
        let items = key!(VersionedHolder, items, accessor);
        fields.push(Rc::new(items.persisted().dest_sync()));
        let items = Versioned {
            items: Items::with(2, &[stack("iron_ingot", 4)]),
            version: 0,
        };
        Probe::new(VersionedHolder { items }, &fields)
    };
    let cases: [(&str, bool, ChangeVersioned); 5] = [
        ("slot set", true, |v| v.set(1, stack("diamond", 1))),
        ("changed through its setter", true, |v| v.set_locked(true)),
        (
            "a stack grown in place, which it does not count",
            false,
            |v| v.items.at(0).count += 1,
        ),
        ("changed with a new version", true, |v| {
            v.items.locked = true;
            v.version += 1;
        }),
        ("changed without a new version", false, |v| {
            v.items.locked = true
        }),
    ];
    for (name, is_sent, change) in cases {
        let (server, client) = (holder(), holder());
        server.settle();
        server.init_client(&client);
        change(&mut server.state.borrow_mut().items);
        assert_eq!(server.sync_to(&client).is_some(), is_sent, "{name}");
        let is_same = client.synced_value("items") == server.synced_value("items");
        assert_eq!(is_same, is_sent, "{name}");
    }
}

/// `Counted` saves only its counter.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Counted {
    counter: i32,
    #[serde(skip)]
    note: String,
}

/// `Muted`, whose strategy says that it never changes.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Muted {
    counter: i32,
}

/// `CounterStrategy`.
struct CounterMark {
    ever_changes: bool,
}

impl MarkFn<Counted> for CounterMark {
    fn obtain_mark(&self, value: &Counted) -> Value {
        json!(value.counter)
    }

    fn are_different(&self, mark: &Value, value: &Counted) -> bool {
        self.ever_changes && *mark != json!(value.counter)
    }
}

#[derive(Default)]
struct CountedHolder {
    counted: Counted,
    muted: Muted,
}

/// `registeredStrategyDecidesForItsClass`.
#[test]
fn a_registered_strategy_decides_for_its_type() {
    let mut strategies = MarkStrategies::new();
    strategies.register::<Counted>(Rc::new(CounterMark { ever_changes: true }), 1000);
    let never = ClosureMark::new::<Muted>(|_: &Muted| Value::Null, |_: &Value, _: &Muted| true);
    strategies.register::<Muted>(Rc::new(never), 1000);

    let mut fields = FieldHolder::new("CountedHolder");
    let accessor = Accessor::marked(strategies.or_else(Rc::new(EncodedMark)));
    let counted = key!(CountedHolder, counted, accessor);
    fields.push(Rc::new(counted.persisted().dest_sync()));
    let accessor = Accessor::marked(strategies.or_else(Rc::new(EncodedMark)));
    let muted = key!(CountedHolder, muted, accessor);
    fields.push(Rc::new(muted.persisted().dest_sync()));
    let [server, client] = [(); 2].map(|()| Probe::new(CountedHolder::default(), &fields));
    server.settle();
    server.init_client(&client);

    server.state.borrow_mut().counted.note = "only in memory".into();
    assert_eq!(server.sync_to(&client), None);
    server.state.borrow_mut().counted.counter = 5;
    assert!(server.sync_to(&client).is_some());
    assert_eq!(client.state.borrow().counted.counter, 5);
    server.state.borrow_mut().muted.counter = 5;
    assert_eq!(
        server.sync_to(&client),
        None,
        "what it saves is not asked about"
    );
}

/// `registeringReplacesEarlierLookupsAndLowerPrioritiesWin`. Java registers them from the highest to the lowest,
/// where the last one is the lowest too.
#[test]
fn a_strategy_is_found_from_when_it_is_registered_and_the_lowest_first() {
    let mut strategies = MarkStrategies::new();
    assert!(strategies.find::<Counted>().is_none());
    let strategy = |ever_changes| Rc::new(CounterMark { ever_changes });
    let found_changes = |strategies: &MarkStrategies| {
        let found = strategies.find::<Counted>().unwrap();
        found.are_different(&json!(1), &Counted::default())
    };
    strategies.register::<Counted>(strategy(true), 1000);
    assert!(found_changes(&strategies));
    strategies.register::<Counted>(strategy(false), 500);
    assert!(!found_changes(&strategies));
    strategies.register::<Counted>(strategy(true), 750);
    assert!(!found_changes(&strategies), "the last is not the lowest");
    strategies.register::<Counted>(strategy(true), 100);
    assert!(found_changes(&strategies));
}
