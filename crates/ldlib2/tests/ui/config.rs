//! `test/ui/TestConfigurators`, `TestSerialization`, `DoubleVectorConfiguratorScenario` and the inspector of
//! `WikiComponentSpecialScenario` — an object, the rows that edit it, and what it is saved as.
//!
//! The objects are maps from the names of their fields to values, so that a field is a line in a table. To
//! the parsers that is a type like any other: all they see of one is its [`ManagedKey`]s.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use ldlib2::configurator::core::{
    ColorMode, ConfigHeader, ConfigList, ConfigNumber, ConfigSearch, ConfigSelector, Configurable,
    Configurator, ConfiguratorGroup, ConfiguratorKind, Editor, IConfigurable, NumberType, Registry,
};
use ldlib2::configurator::parser::{ConfiguratorAccessors, ConfiguratorParser};
use ldlib2::configurator::ui;
use ldlib2::gui::ui::elements::controls::Toggle;
use ldlib2::gui::ui::elements::inspector::Inspector;
use ldlib2::gui::ui::elements::scroll::ScrollerView;
use ldlib2::gui::ui::elements::selector::Selector;
use ldlib2::gui::ui::elements::text_field::{FieldMode, TextField};
use ldlib2::gui::ui::widget::{Modifiers, UIElement, Widget};
use ldlib2::syncdata::{
    Accessor, FieldHolder, ManagedKey, PersistedSerializable, Reader, TypeDesc, Writer,
};
use ldlib2::uitest::{Failure, TestContext};
use ldlib2::utils::persisted_parser::{PersistedParser, SubField};
use ldlib2::utils::search::ResultSink;
use serde_json::{Map, Value, json};

use crate::{of, pass, ui_of};

type Fields = Map<String, Value>;
type Shared = Rc<RefCell<Fields>>;

/// An object with these fields, and how to get at them.
fn object(fields: &Value) -> (Shared, FieldHolder<Fields>) {
    let fields = fields.as_object().unwrap();
    let mut holder = FieldHolder::new("Fields");
    for name in fields.keys() {
        let (read, write) = (name.clone(), name.clone());
        let key = ManagedKey::new(
            name.as_str(),
            move |own: &Shared| own.borrow()[&read].clone(),
            Some(move |own: &Shared, value: Value| {
                own.borrow_mut().insert(write.clone(), value);
            }),
            Accessor::unique(),
        );
        holder.push(Rc::new(key.persisted()));
    }
    (Rc::new(RefCell::new(fields.clone())), holder)
}

fn accessors() -> Rc<ConfiguratorAccessors> {
    Rc::new(ConfiguratorAccessors::with_builtins())
}

fn list_of(name: &'static str) -> TypeDesc {
    TypeDesc::List(Box::new(TypeDesc::Named(name)))
}

fn selector(candidates: &[&str]) -> ConfigSelector {
    ConfigSelector {
        candidates: candidates.iter().map(|name| json!(name)).collect(),
        ..ConfigSelector::default()
    }
}

/// An inspector over `object`, with a widget for every type there is.
fn inspector(t: &TestContext, object: Rc<dyn IConfigurable>) -> UIElement {
    let element = t.stage.tools.element(Inspector::new(&t.stage.tools));
    element.set_id("inspector");
    element.layout().width(360.0).height(400.0);
    of::<Inspector>(&element)
        .set_editor(ui::maker())
        .inspect(object);
    element
}

/// The label of the row called `name`, wherever in the inspector that is. All of its rows are parts of it.
fn label(t: &TestContext, name: &str) -> Result<UIElement, Failure> {
    let labels = t.query("#inspector label")?.list();
    let found = labels.into_iter().find(|label| t.stage.text(label) == name);
    found.ok_or_else(|| Failure::new(format!("No row is called {name}")))
}

/// The widgets of one kind in the row called `name`.
fn editors<W: Widget>(t: &TestContext, name: &str) -> Result<Vec<UIElement>, Failure> {
    let label = label(t, name)?;
    let row = label
        .parent()
        .ok_or_else(|| Failure::new("A label by itself"))?;
    let parts = row.flatten().into_iter();
    Ok(parts.filter(|part| part.widget::<W>().is_some()).collect())
}

fn number(text: &UIElement) -> f64 {
    of::<TextField>(text).raw_text().parse().unwrap()
}

/// `DoubleVectorConfiguratorScenario` — an inspector shows and takes what a `f32` cannot hold.
#[test]
fn double_vectors_are_edited_exactly() {
    pass("double_vector_configurator", |t| {
        let expected = json!({
            "flat": [-29_999_999.5, 0.125],
            "position": [29_999_999.5, 64.25, -16_777_217.5],
            "plane": [1.0, 2.0, 16_777_217.5, -0.5],
        });
        let (own, holder) = object(&expected);
        let mut parser = ConfiguratorParser::new(Rc::new(holder), accessors());
        for (name, kind) in [("flat", "DVec2"), ("position", "DVec3"), ("plane", "DVec4")] {
            parser = parser
                .field(name, TypeDesc::Named(kind), Configurable::default())
                .unwrap();
        }
        let element = inspector(t, Rc::new(Rc::new(parser).bind(&own)));
        t.open("double vectors", ui_of(&element))?;
        let mut fields = t.query("#inspector *")?.of::<TextField>().list();
        // The rows of the whole vectors have a field too, for the list of all of it.
        fields.retain(|field| matches!(of::<TextField>(field).mode(), FieldMode::Number(_)));
        t.require("2 + 3 + 4 number fields", fields.len() == 9)?;
        let mut shown: Vec<_> = fields.iter().map(number).collect();
        let mut there: Vec<f64> = expected
            .as_object()
            .unwrap()
            .values()
            .flat_map(|list| list.as_array().unwrap())
            .map(|part| part.as_f64().unwrap())
            .collect();
        shown.sort_by(f64::total_cmp);
        there.sort_by(f64::total_cmp);
        t.check_equals("each shows its component exactly", there, shown);

        let x = fields
            .iter()
            .find(|field| number(field) == 29_999_999.5)
            .unwrap();
        t.click(x)?;
        t.key(
            65,
            Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
        )?;
        t.type_text("12345678.25")?;
        t.blur()?;
        t.check_equals(
            "x holds it, and the others are as they were",
            json!([12_345_678.25, 64.25, -16_777_217.5]),
            own.borrow()["position"].clone(),
        );
        Ok(())
    });
}

/// The fields of `TestConfigurators`: what each is called, its type and its value.
fn configurators() -> Vec<(&'static str, TypeDesc, Value)> {
    let named = TypeDesc::Named;
    vec![
        ("numberFloat", named("Float"), json!(0.0)),
        ("numberColor", named("Int"), json!(-1)),
        ("booleanValue", named("Bool"), json!(false)),
        ("stringValue", named("String"), json!("default")),
        (
            "resourceLocation",
            named("ResourceLocation"),
            json!("ldlib2:test"),
        ),
        ("enumValue", named("Direction"), json!("north")),
        ("vector3fValue", named("Vec3"), json!([0.0, 0.0, 0.0])),
        (
            "vector3dValue",
            named("DVec3"),
            json!([29_999_999.5, 64.0, -16_777_217.5]),
        ),
        ("vector3iValue", named("IVec3"), json!([0, 0, 0])),
        (
            "quaternionfValue",
            named("Quat"),
            json!([0.0, 0.0, 0.0, 1.0]),
        ),
        ("blockPosValue", named("BlockPos"), json!([0, 0, 0])),
        (
            "aabbValue",
            named("Aabb"),
            json!({"min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0]}),
        ),
        ("rangeValue", named("Range"), json!({"a": 0.0, "b": 1.0})),
        ("transformRef", named("TransformRef"), Value::Null),
        (
            "intArray",
            TypeDesc::Array(Box::new(named("Int"))),
            json!([1, 2, 3]),
        ),
        ("booleanList", list_of("Bool"), json!([true, false, true])),
        ("componentValue", named("Component"), json!("ldlib.author")),
        ("stringSelector", named("String"), json!("A")),
        (
            "subConfiguratorSelector",
            named("Direction"),
            json!("north"),
        ),
        ("blockSearch", named("Block"), json!("minecraft:stone")),
        (
            "blockState",
            named("BlockState"),
            json!({"Name": "minecraft:oak_log", "Properties": {"axis": "x"}}),
        ),
        (
            "item",
            named("ItemStack"),
            json!({"id": "minecraft:stone", "count": 1}),
        ),
        (
            "fluid",
            named("FluidStack"),
            json!({"id": "minecraft:water", "amount": 1000}),
        ),
        (
            "itemTagKey",
            named("ResourceLocation"),
            json!("minecraft:axes"),
        ),
        ("entityType", named("EntityType"), json!("minecraft:pig")),
    ]
}

/// `subConfiguratorBuilder`.
fn below_a_direction(direction: &Value, group: &mut ConfiguratorGroup) {
    let mut add = |name: &str| group.add(Configurator::new(name, ConfiguratorKind::Blank));
    match direction.as_str() {
        Some("north") => add("NORTH"),
        Some("west") => {}
        Some("east") => add("EAST"),
        _ => add("DEFAULT"),
    }
}

/// What the annotations of `TestConfigurators` say, for the fields that have any.
fn annotations(name: &str) -> Configurable {
    let plain = Configurable::default();
    match name {
        "numberFloat" => Configurable {
            number: Some(ConfigNumber::range(-5.0, 5.0)),
            ..plain
        },
        "numberColor" => Configurable {
            color: Some(ColorMode::Color),
            ..plain
        },
        "stringValue" => Configurable {
            header: Some(ConfigHeader::new("Header")),
            tips: vec!["Test tip 0".to_owned()],
            ..plain
        },
        "rangeValue" => Configurable {
            number: Some(ConfigNumber {
                kind: NumberType::Float,
                ..ConfigNumber::range(0.0, 1.0)
            }),
            ..plain
        },
        "intArray" => Configurable {
            header: Some(ConfigHeader::new("Array Like")),
            ..plain
        },
        "stringSelector" => Configurable {
            selector: Some(selector(&["A", "B", "C"])),
            ..plain
        },
        "subConfiguratorSelector" => Configurable {
            selector: Some(ConfigSelector {
                sub_configurator: Some(Rc::new(below_a_direction)),
                ..selector(&["north", "west", "east"])
            }),
            ..plain
        },
        "blockSearch" => Configurable {
            search: Some(ConfigSearch {
                search: Arc::new(|_: &str, _: &ResultSink<'_, Value>| {}),
                default: json!("minecraft:stone"),
                result_text: Rc::new(ToString::to_string),
            }),
            ..plain
        },
        "itemTagKey" => Configurable {
            registry: Some(Registry::ItemTag),
            ..plain
        },
        _ => plain,
    }
}

fn configured() -> (Shared, Rc<dyn IConfigurable>) {
    let values: Fields = configurators()
        .into_iter()
        .map(|(name, _, value)| (name.to_owned(), value))
        .collect();
    let own: Shared = Rc::new(RefCell::new(values));
    let mut holder = FieldHolder::new("TestConfigurators");
    let mut parser_fields = Vec::new();
    for (name, desc, _) in configurators() {
        let key = ManagedKey::new(
            name,
            move |own: &Shared| own.borrow()[name].clone(),
            Some(move |own: &Shared, value: Value| {
                own.borrow_mut().insert(name.to_owned(), value);
            }),
            Accessor::unique(),
        );
        holder.push(Rc::new(key.persisted()));
        parser_fields.push((name, desc));
    }
    let parser = ConfiguratorParser::new(Rc::new(holder), accessors());
    let parser = parser_fields
        .into_iter()
        .fold(parser, |parser, (name, desc)| {
            parser.field(name, desc, annotations(name)).unwrap()
        });
    let bound = Rc::new(parser).bind(&own);
    (own, Rc::new(bound))
}

/// `TestConfigurators` — every type the demo has gets an editor of its own, in the order of the fields.
#[test]
fn every_type_has_its_editor() {
    let (_, bound) = configured();
    let mut group = ConfiguratorGroup::default();
    bound.build_configurator(&mut group);
    let names: Vec<_> = group
        .configurators
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    let mut expected: Vec<_> = configurators().iter().map(|(name, ..)| *name).collect();
    expected.insert(14, "Array Like");
    expected.insert(3, "Header");
    assert_eq!(names, expected);
    assert_eq!(group.find("stringValue").unwrap().tips, ["Test tip 0"]);
    for (name, _, value) in configurators() {
        let row = group.find(name).unwrap().as_value();
        let row = row.unwrap_or_else(|| panic!("{name} has no editor"));
        assert_eq!(row.value(), value, "{name}");
        let is_right = match name {
            "booleanValue" => matches!(row.editor, Editor::Toggle),
            "numberFloat" => matches!(row.editor, Editor::Number(_)),
            "numberColor" => matches!(row.editor, Editor::Color),
            "stringValue" | "componentValue" => matches!(row.editor, Editor::Text),
            "enumValue" | "stringSelector" | "subConfiguratorSelector" => {
                matches!(row.editor, Editor::Selector { .. })
            }
            "resourceLocation" => matches!(row.editor, Editor::Id(None)),
            "itemTagKey" => matches!(row.editor, Editor::Id(Some(Registry::ItemTag))),
            "blockSearch" => matches!(row.editor, Editor::Search(_)),
            "entityType" => matches!(row.editor, Editor::Id(Some(Registry::EntityType))),
            "blockState" | "item" | "fluid" => matches!(row.editor, Editor::Slot(_)),
            "transformRef" => matches!(row.editor, Editor::TransformRef),
            "intArray" | "booleanList" => matches!(row.editor, Editor::List(_)),
            _ => matches!(row.editor, Editor::Row),
        };
        assert!(is_right, "{name}");
    }
    let parts = |name: &str| {
        group
            .find(name)
            .unwrap()
            .as_value()
            .unwrap()
            .children()
            .len()
    };
    assert_eq!(
        [parts("intArray"), parts("booleanList"), parts("aabbValue")],
        [3, 3, 6]
    );
}

/// `TestConfigurators`, at work.
#[test]
fn an_object_is_edited_in_an_inspector() {
    pass("configurators", |t| {
        let (own, bound) = configured();
        let element = inspector(t, bound);
        t.open("configurators", ui_of(&element))?;
        let now = |name: &str| own.borrow()[name].clone();

        let field = editors::<TextField>(t, "numberFloat")?.remove(0);
        field.set_id("number");
        t.type_into("#number", "3.5")?;
        t.check_equals("a number", json!(3.5), now("numberFloat"));
        t.type_into("#number", "7")?;
        let kept = now("numberFloat").as_f64().unwrap();
        t.check("never leaves its range", (-5.0..=5.0).contains(&kept));
        t.blur()?;

        let toggle = editors::<Toggle>(t, "booleanValue")?.remove(0);
        let button = of::<Toggle>(&toggle).button.clone();
        t.click(&button)?;
        t.check_equals("a switch", json!(true), now("booleanValue"));

        let row = label(t, "subConfiguratorSelector")?;
        let scroller = of::<Inspector>(&element).scroller.clone();
        of::<ScrollerView>(&scroller).scroll_to(&row);
        t.frames(3)?;
        t.check("north has a row under it", label(t, "NORTH").is_ok());
        for (picked, under) in [("east", Some("EAST")), ("west", None)] {
            let row = editors::<Selector>(t, "subConfiguratorSelector")?.remove(0);
            t.click(&row)?;
            let list = of::<Selector>(&row).dialog.clone();
            let entry = list
                .flatten()
                .into_iter()
                .find(|part| t.stage.text(part) == picked);
            t.click(&entry.ok_or_else(|| Failure::new(format!("No {picked}")))?)?;
            t.check_equals(
                "what was picked",
                json!(picked),
                now("subConfiguratorSelector"),
            );
            t.wait_ticks(3)?;
            let shown = ["NORTH", "EAST", "DEFAULT"]
                .into_iter()
                .find(|name| label(t, name).is_ok());
            t.check_equals("and the rows it brings", under, shown);
        }
        Ok(())
    });
}

/// The inspector of `WikiComponentSpecialScenario` — rows without an object behind them.
#[test]
fn an_inspector_takes_rows_that_code_makes() {
    pass("wiki_component_special: inspector", |t| {
        let values =
            json!({"Name": "Example Node", "Visible": true, "Opacity": 0.85, "Color": -11_557_904});
        let (own, holder) = object(&values);
        let mut parser = ConfiguratorParser::new(Rc::new(holder), accessors());
        for (name, kind) in [
            ("Name", "String"),
            ("Visible", "Bool"),
            ("Opacity", "Float"),
            ("Color", "Int"),
        ] {
            let annotations = Configurable {
                number: (name == "Opacity").then(|| ConfigNumber::range(0.0, 1.0)),
                color: (name == "Color").then_some(ColorMode::Color),
                ..Configurable::default()
            };
            parser = parser
                .field(name, TypeDesc::Named(kind), annotations)
                .unwrap();
        }
        let bound = Rc::new(parser).bind(&own);
        let rows = move |father: &mut ConfiguratorGroup| bound.build_configurator(father);
        let element = inspector(t, Rc::new(rows));
        t.open("inspector", ui_of(&element))?;
        for name in ["Name", "Visible", "Opacity", "Color"] {
            t.check(name, label(t, name)?.size().min_element() > 0.0);
        }
        let field = editors::<TextField>(t, "Name")?.remove(0);
        field.set_id("name");
        t.type_into("#name", "Another")?;
        t.check_equals("the name", json!("Another"), own.borrow()["Name"].clone());
        Ok(())
    });
}

/// The object of `TestSerialization`, and how it is saved: `groupList` as the number of its elements,
/// `vector3fValue` not at all while it is zero, `testContainer` from the inside, and `flattenGroup` in among
/// the others.
struct TestData {
    own: Shared,
    container: Shared,
    flat: Shared,
    parser: Rc<PersistedParser<Fields>>,
}

impl TestData {
    fn new() -> Self {
        let (own, holder) = object(&json!({
            "numberFloat": 0.0, "booleanValue": false, "stringValue": "default",
            "resourceLocation": "ldlib2:test", "enumValue": "north",
            "itemStack": {"id": "minecraft:diamond_pickaxe", "count": 1, "components": {"minecraft:enchantments": {"minecraft:power": 1}}},
            "vector3fValue": [0.0, 0.0, 0.0], "intArray": [1, 2, 3], "booleanList": [true, false, true],
            "blockstates": [], "componentValue": "ldlib.author", "toggleGroup": {"enumValue": "north"},
        }));
        let (container, inner) =
            object(&json!({"vector3fValue": [0.0, 0.0, 0.0], "intArray": [1, 2, 3]}));
        let (flat, flat_fields) =
            object(&json!({"flattenEnum": "north", "flattenRange": {"a": 0, "b": 1}}));
        own.borrow_mut().insert("groupList".to_owned(), json!([]));
        let group = json!({"rangeValue": {"a": 0.0, "b": 1.0}, "enumValue": "north", "vector3iValue": [0, 0, 0]});
        let groups = ManagedKey::new(
            "groupList",
            |own: &Shared| json!(own.borrow()["groupList"].as_array().unwrap().len()),
            Some(move |own: &Shared, count: Value| {
                let groups = vec![group.clone(); count.as_u64().unwrap_or(0) as usize];
                own.borrow_mut()
                    .insert("groupList".to_owned(), Value::Array(groups));
            }),
            Accessor::unique(),
        );
        let mut holder = holder;
        holder.push(Rc::new(groups.persisted()));
        let sub = |object: &Shared, fields: &FieldHolder<Fields>| {
            let parser = Rc::new(PersistedParser::new().fields(fields));
            let object = Rc::clone(object);
            move |_: &Shared| Some(parser.bind(&object))
        };
        let parser = PersistedParser::new()
            .fields(&holder)
            .sub_field(SubField::new("flattenGroup", sub(&flat, &flat_fields)).flat())
            .sub_field(SubField::new("testContainer", sub(&container, &inner)))
            .skip("vector3fValue", |own| {
                own.borrow()["vector3fValue"] == json!([0.0, 0.0, 0.0])
            });
        Self {
            own,
            container,
            flat,
            parser: Rc::new(parser),
        }
    }

    fn save(&self) -> Value {
        self.parser.bind(&self.own).to_value()
    }

    fn load(&self, saved: &Value) {
        self.parser.bind(&self.own).load_value(saved);
    }

    fn all(&self) -> [Fields; 3] {
        [&self.own, &self.container, &self.flat].map(|own| own.borrow().clone())
    }

    fn edit(&self) {
        let set = |own: &Shared, name: &str, value| own.borrow_mut().insert(name.to_owned(), value);
        set(&self.own, "numberFloat", json!(2.5));
        set(&self.own, "stringValue", json!("caf\u{e9} \u{2603}"));
        set(&self.own, "enumValue", json!("up"));
        set(&self.own, "vector3fValue", json!([1.0, 0.0, 0.0]));
        set(&self.own, "booleanList", json!([]));
        set(
            &self.own,
            "blockstates",
            json!([{"Name": "minecraft:stone"}]),
        );
        let group = json!({"rangeValue": {"a": 0.0, "b": 1.0}, "enumValue": "north", "vector3iValue": [0, 0, 0]});
        set(&self.own, "groupList", json!([group, group, group]));
        set(&self.container, "intArray", json!([9]));
        set(&self.flat, "flattenRange", json!({"a": 20, "b": 70}));
    }
}

/// `TestSerialization` — "S nbt", some edits, "D nbt", and the same with bytes. Java shows it to be compared
/// by eye.
#[test]
fn an_object_is_the_same_after_it_was_saved() {
    let data = TestData::new();
    let untouched = data.save();
    assert!(
        untouched.get("vector3fValue").is_none(),
        "skipped while it is zero"
    );
    assert_eq!(
        untouched["groupList"],
        json!(0),
        "saved as how many there are"
    );
    assert_eq!(untouched["testContainer"]["intArray"], json!([1, 2, 3]));
    assert_eq!(
        untouched["testContainer"]["vector3fValue"],
        json!([0.0, 0.0, 0.0]),
        "the skip is the outer object's"
    );
    assert!(untouched.get("flattenGroup").is_none());
    assert_eq!(
        untouched["flattenEnum"],
        json!("north"),
        "in among the others"
    );
    assert_eq!(
        untouched["itemStack"]["components"]["minecraft:enchantments"]["minecraft:power"],
        json!(1)
    );

    data.edit();
    let (edited, saved) = (data.all(), data.save());
    assert_eq!(saved["groupList"], json!(3));
    assert_eq!(saved["flattenRange"], json!({"a": 20, "b": 70}));
    assert_eq!(saved["vector3fValue"], json!([1.0, 0.0, 0.0]));

    let other = TestData::new();
    other.load(&saved);
    assert_eq!(other.all(), edited, "through a save");
    assert_eq!(other.save(), saved);

    let mut writer = Writer::new();
    writer.write_value(&saved);
    let mut reader = Reader::new(writer.as_bytes());
    let received = reader.read_value();
    assert!(!reader.has_failed() && reader.remaining() == 0);
    let other = TestData::new();
    other.load(&received);
    assert_eq!(other.all(), edited, "through a stream");
}

/// `TestSerialization`, its list of groups: `addDefaultMethod` makes what is added, `configuratorMethod` the
/// rows of it.
#[test]
fn a_list_has_its_own_rows_and_elements() {
    let (own, holder) = object(&json!({"groupList": []}));
    let group = json!({"enumValue": "north"});
    let added = group.clone();
    let list = ConfigList {
        configurator: Some(Rc::new(|binding| {
            let rows = move |father: &mut ConfiguratorGroup| {
                father.add(Configurator::new(
                    binding.get()["enumValue"].as_str().unwrap(),
                    ConfiguratorKind::Blank,
                ));
            };
            rows.create_direct_configurator()
        })),
        add_default: Some(Rc::new(move || added.clone())),
        ..ConfigList::default()
    };
    let annotations = Configurable {
        list: Some(list),
        ..Configurable::default()
    };
    let parser = ConfiguratorParser::new(Rc::new(holder), accessors());
    let parser = parser
        .field("groupList", list_of("TestGroup"), annotations)
        .unwrap();
    let bound = Rc::new(parser).bind(&own);
    let mut rows = ConfiguratorGroup::default();
    bound.build_configurator(&mut rows);
    let row = rows.find("groupList").unwrap().as_value().unwrap();
    let Editor::List(editor) = &row.editor else {
        panic!("a list has another editor");
    };
    for _ in 0..2 {
        let mut more = row.value();
        more.as_array_mut().unwrap().push((editor.add_default)());
        assert!(row.edit(more).is_some());
    }
    assert_eq!(own.borrow()["groupList"], json!([group, group]));
    let children = row.children();
    assert_eq!(children.len(), 2);
    let inside = children[0].as_group().unwrap();
    assert_eq!(inside.configurators[0].name, "north");
}
