# Configurable objects

Java: `com.lowdragmc.lowdraglib2.configurator`. Rust:
[`crates/ldlib2/src/configurator`](../crates/ldlib2/src/configurator/mod.rs).

Rows that edit the fields of an object. Three steps:

1. **Describe.** A `ConfiguratorParser` turns declared fields into `Configurator`s: a label, an `Editor` (which widget)
   and a `Binding` (getter and setter). No widgets yet.
2. **Show.** An `Inspector` makes elements of them.
3. **Take back.** An edit gives an `EditAction`, or a `RecordAction` with the whole state.

![An inspector](docs/images/configurable-inspector.png)
<!-- configurable-inspector.png: the inspector of the Turret example below: number, colour, selector, a list with its + and - buttons -->

- [Declare the fields](#declare-the-fields) · [Annotations](#annotations) · [Types and their editors](#types-and-their-editors)
- [Rows by hand](#rows-by-hand) · [Your own editor](#your-own-editor) · [Inspector](#inspector) · [History](#history) · [What is not here](#what-is-not-here)

## Declare the fields

In Java `@Configurable` on a field is enough. Here it takes two declarations: the `ManagedKey` says how to read and write
the field, and is the same as for [sync and saving](syncdata.md); the parser adds the **type**, which a key does not know,
and the annotations.

```rust
use std::cell::RefCell;
use std::rc::Rc;

use ldlib2::configurator::core::{
    ColorMode, ConfigHeader, ConfigNumber, ConfigSelector, Configurable, IConfigurable,
};
use ldlib2::configurator::parser::{ConfiguratorAccessors, ConfiguratorParser, UnknownField};
use ldlib2::syncdata::{Accessor, FieldHolder, ManagedKey, TypeDesc};
use serde_json::json;

struct Turret {
    range: f32,
    color: i32,
    mode: String,
}

type Shared = Rc<RefCell<Turret>>;

fn fields() -> FieldHolder<Turret> {
    let mut fields = FieldHolder::new("Turret");
    fields.push(Rc::new(ManagedKey::new(
        "range",
        |own: &Shared| own.borrow().range,
        Some(|own: &Shared, range| own.borrow_mut().range = range),
        Accessor::unique(),
    )));
    fields.push(Rc::new(ManagedKey::new(
        "color",
        |own: &Shared| own.borrow().color,
        Some(|own: &Shared, color| own.borrow_mut().color = color),
        Accessor::unique(),
    )));
    fields.push(Rc::new(ManagedKey::new(
        "mode",
        |own: &Shared| own.borrow().mode.clone(),
        Some(|own: &Shared, mode| own.borrow_mut().mode = mode),
        Accessor::unique(),
    )));
    fields
}

fn parser() -> Result<Rc<ConfiguratorParser<Turret>>, UnknownField> {
    let accessors = Rc::new(ConfiguratorAccessors::with_builtins());
    let parser = ConfiguratorParser::new(Rc::new(fields()), accessors)
        .field(
            "range",
            TypeDesc::Named("Float"),
            Configurable {
                name: "turret.range".into(),
                tips: vec!["turret.range.tip".into()],
                header: Some(ConfigHeader::new("turret.combat")),
                number: Some(ConfigNumber::range(1.0, 32.0)),
                default: Some(json!(8.0)),
                ..Configurable::default()
            },
        )?
        .field(
            "color",
            TypeDesc::Named("Int"),
            Configurable { color: Some(ColorMode::Color), ..Configurable::default() },
        )?
        .field(
            "mode",
            TypeDesc::Named("String"),
            Configurable {
                selector: Some(ConfigSelector {
                    candidates: vec![json!("nearest"), json!("strongest")],
                    ..ConfigSelector::default()
                }),
                ..Configurable::default()
            },
        )?;
    Ok(Rc::new(parser))
}

let turret = Rc::new(RefCell::new(Turret { range: 8.0, color: -1, mode: "nearest".into() }));
let object = parser().unwrap().bind(&turret); // an `IConfigurable`

// What a widget would do.
let row = object.create_direct_configurator();
let range = row.as_group().unwrap().find("range").unwrap().as_value().unwrap();
let action = range.edit(json!(16.0)).expect("it is in the range");
assert_eq!(turret.borrow().range, 16.0);
assert!(range.edit(json!(99.0)).is_none(), "and this is not");
action.undo();
assert_eq!(turret.borrow().range, 8.0);
```

- `field` with a name the `FieldHolder` does not have is an `UnknownField` error.
- **The `TypeDesc` is on your word.** Nothing checks it against the type of the key. With the wrong one the row has the
  wrong widget, and a value the field cannot hold is ignored.
- A key that is not given to the parser is not shown.

## Annotations

They are the fields of `Configurable`, a plain struct.

| Java | Rust | Default |
|---|---|---|
| `@Configurable(name, showName, tips)` | `name`, `show_name`, `tips` | the field's name, true, none |
| `collapse`, `canCollapse` | same | true, true |
| `forceUpdate` | `force_update` | true |
| `subConfigurable` | `ConfiguratorParser::nested(name, annotations, \|own\| ..)` | |
| `@Configurable` on the class | `ConfiguratorParser::grouped(annotations)` | |
| `key`, `persisted` | on the `ManagedKey` | |
| `@ConfigNumber(range, wheel, type)` | `number: ConfigNumber { min, max, wheel, kind }` | |
| `@ConfigColor`, `@ConfigHDR` | `color: Some(ColorMode::Color)` or `Hdr` | |
| `@ConfigSelector(candidate, max, subConfiguratorBuilder)` | `selector: ConfigSelector { candidates, max, sub_configurator }` | |
| `@ConfigList(..)` | `list: ConfigList { configurator, add_default, can_add, can_remove, can_reorder }` | |
| `@ConfigSearch(searchConfiguratorMethod)` | `search: ConfigSearch { search, default, result_text }` | |
| `@ConfigHeader("…")` | `header: Some(ConfigHeader::new("…"))` | |
| `@ConfigRL` | `registry: Some(Registry::…)` | |
| `@DefaultValue` | `default: Some(json)` | |
| `@ConfigSetter` | the `set` closure of the key | |

When the options depend on the object, use `field_with(name, desc, |own| Configurable { .. })`. The fields of a superclass
are `extends(parent)`.

## Types and their editors

The table is [`accessors.rs`](../crates/ldlib2/src/configurator/accessors.rs), which names the Java class of each.

| `TypeDesc::Named(..)` | Widget | Value in JSON |
|---|---|---|
| `Byte` `Short` `Int` `Integer` `Long` `Float` `Double` | number, or colour | a number |
| `Bool` | toggle | a boolean |
| `String` | text, or selector | a text |
| `Enum` | selector | the serde name |
| `Vec2` `Vec3` `Vec4` `DVec2`… `IVec2`… `BlockPos` | a row of numbers | a list |
| `Quat` | three angles in degrees | glam's list |
| `Position` `Size` `Range` `Pivot` `Aabb` `Translate2D` | a row | as serde writes them |
| `HDRColor` | HDR colour | `HDRColor` |
| `Component` `Text` | text | a translation key |
| `Block` `Item` `Fluid` `EntityType` `ResourceLocation` `Identifier` | search in a registry, or text | an id |
| `BlockState` `ItemStack` `FluidStack` | a slot | [`utils::data`](../crates/ldlib2/src/utils/data.rs) |
| `Tag` `CompoundTag` `ListTag` | the tag editor | any, an object, a list |
| `TransformRef` | a field to drop on | a uuid or null |
| `IGuiTexture` `IRenderer` | pick a resource | LSS text, or what the renderer saves |

Containers: `TypeDesc::Array`, `List`, `Set`, of anything above. `Map` has no editor, and `Ingredient` has no type.

An enum of your own: `accessors.register(TypeDesc::Named("Mode"), Rc::new(enumeration([Mode::A, Mode::B])))`.

> Registry searches, item pictures and the resource picker ask the [`Game`](ui.md#what-you-need-to-know-first):
> `registry`, `item_tooltips`, `pick_resource`. A game that does not answer gets text fields. A block state cannot list the
> properties a block *could* have, only those it carries.

## Rows by hand

`IConfigurable` has one method to write, and a closure `Fn(&mut ConfiguratorGroup)` is one.

```rust
use std::cell::Cell;
use std::rc::Rc;

use ldlib2::configurator::core::{
    Binding, Configurable, Configurator, ConfiguratorGroup, ConfiguratorKind, IConfigurable,
};
use ldlib2::configurator::parser::ConfiguratorAccessors;
use ldlib2::syncdata::TypeDesc;
use serde_json::json;

let speed = Rc::new(Cell::new(1.0));
let shown = Rc::clone(&speed);
let object = move |father: &mut ConfiguratorGroup| {
    father.add(Configurator::new("machine.motor", ConfiguratorKind::Header { top_margin: 4 }));
    let (get, set) = (Rc::clone(&shown), Rc::clone(&shown));
    let binding = Binding::new(
        move || json!(get.get()),
        move |value| set.set(value.as_f64().unwrap_or_default()),
    );
    let accessors = ConfiguratorAccessors::with_builtins();
    if let Some(double) = accessors.find_by_type(&TypeDesc::Named("Double")) {
        father.add(double.create("machine.speed", binding, &Configurable::default()));
    }
};
let row = object.create_direct_configurator();
let rows = &row.as_group().unwrap().configurators;
assert!(rows[1].as_value().unwrap().edit(json!(2.5)).is_some());
assert_eq!(speed.get(), 2.5);
```

Java's `Configurator` subclasses, which are widgets, are one widget, `ConfiguratorRow` in
[`ui/row.rs`](../crates/ldlib2/src/configurator/ui/row.rs). Where each of the 27 went is in
[`configurator/ui.rs`](../crates/ldlib2/src/configurator/ui.rs).

## Your own editor

Where Java extends `ValueConfigurator`, implement `CustomEditor` and put it in an `Editor::Custom`. An accessor for a type
is then one line.

```rust
use std::rc::Rc;

use ldlib2::configurator::accessors::ValueAccessor;
use ldlib2::configurator::core::{Editor, ValueConfigurator};
use ldlib2::configurator::parser::ConfiguratorAccessors;
use ldlib2::configurator::ui::{CustomEditor, Edit};
use ldlib2::gui::ui::elements::controls::Button;
use ldlib2::gui::ui::elements::text::Text;
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::syncdata::TypeDesc;
use serde_json::{json, Value};

/// A number from 0 to 3 that goes up with each click.
struct Dial;

impl CustomEditor for Dial {
    /// Also what may be pasted and dropped.
    fn accept(&self, value: &Value) -> Option<Value> {
        value.as_i64().filter(|level| (0..4).contains(level)).map(Value::from)
    }

    /// Made anew when the value is another, so it only has to show this one.
    fn create(&self, kit: &Toolkit, value: &ValueConfigurator, edit: Edit) -> UIElement {
        let level = value.value().as_i64().unwrap_or_default();
        let button = Button::new(kit);
        button.set_text(Text::literal(level.to_string()));
        button.on_click(move |_| {
            edit(json!((level + 1) % 4));
        });
        kit.element(button)
    }
}

let mut accessors = ConfiguratorAccessors::with_builtins();
let dial = ValueAccessor::widget(json!(0), Editor::Custom(Rc::new(Dial)));
accessors.register(TypeDesc::Named("Dial"), Rc::new(dial));
assert!(accessors.find_by_type(&TypeDesc::Named("Dial")).is_some());
```

Registering a type again replaces what was there, the built-in ones too. Ready-made editors for this:
`pick::Choices` (a selector whose values have names and icons), `amount::Amount` (a length with its unit) and
`components::data_components` (the data components of a stack).

## Inspector

[`inspector.rs`](../crates/ldlib2/src/gui/ui/elements/inspector.rs).

```rust
use std::rc::Rc;

use ldlib2::configurator::core::IConfigurable;
use ldlib2::configurator::ui;
use ldlib2::gui::ui::elements::inspector::Inspector;
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::widget::UIElement;

fn inspect(kit: &Toolkit, object: Rc<dyn IConfigurable>) -> UIElement {
    let inspector = Inspector::new(kit);
    inspector.set_editor(ui::maker());
    inspector.on_edit(|row| println!("{} was edited", row.name));
    inspector.inspect(object);
    kit.element(inspector)
}
```

| | |
|---|---|
| `set_editor(ui::maker())` | **Do this.** Without it an inspector uses its own smaller set of widgets |
| `inspect(object)`, `inspect_until(object, on_close)`, `clear()` | |
| `on_edit(\|row\| ..)` | After every edit |
| `on_record(\|name, action\| ..)` | For a history: below |

> **The inspector's rows only fold.** Adding, removing and reordering the elements of a list, copy, paste and the context
> menu are `ConfiguratorRow`'s. For those show `ui::rows(&kit, &group.configurators, &RowHooks { on_change, .. })` and not
> an `Inspector`.

`RowHooks` has `on_change` (the row and its `EditAction`), `menu` (adds to a row's context menu) and `is_overridden`
(the blue bar of a value that differs from a template).

## History

Two ways:

| | Holds | Use it when |
|---|---|---|
| `EditAction::of(execute, undo)`, what `edit` returns | two closures | one value changed |
| `RecordAction::of(&shared)` | the whole object through serde | an edit can change more than its field |

A `RecordAction` goes back to **its** state for both `execute` and `undo`, as in Java. A history steps back by executing the
entry before the one it drops.

```rust
use std::cell::RefCell;
use std::rc::Rc;

use ldlib2::configurator::core::RecordAction;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Lamp {
    level: i32,
}

let lamp = Rc::new(RefCell::new(Lamp { level: 1 }));
let before = RecordAction::of(&lamp);
lamp.borrow_mut().level = 9;
assert!(before.execute());
assert_eq!(lamp.borrow().level, 1);
```

`Inspector::on_record` hears of one after each edit, if the object has a recorder:

| Object | Recorded |
|---|---|
| From `ConfiguratorParser::bind` | the fields that are `.persisted()`. **With none, nothing is recorded**, as in the `Turret` above |
| Your own `IConfigurable`, or a closure | nothing, until you implement `create_history_recorder` |

In an [editor](editor.md#inspector-and-history) the inspector is connected to the history already.

## What is not here

| Java | Instead |
|---|---|
| Finding fields and `@ConfigSetter` methods by reflection | the declarations above |
| `setWriteExecutor`, `writesElsewhere` | a `Binding` whose setter hands the value over |
| JEI, REI, EMI ghost ingredients, the inventory picker | `ConfiguratorRow::set_value` |
| `setFilter` of textures, renderers and searches | the setter refuses, or `Game::registry` lists less |
| `ClipboardManager` with objects and classes | text; what may be pasted is `Editor::accept` |
| Default values written as text, `minecraft:oak_log[axis=x]` | `default` is the value itself |
| `content` as a length | `Length` has none |

The tests are [`tests/ui/config.rs`](../crates/ldlib2/tests/ui/config.rs) and
[`tests/editor/inspector.rs`](../crates/ldlib2/tests/editor/inspector.rs).
