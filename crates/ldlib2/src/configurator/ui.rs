//! `configurator.ui` — the widgets that edit what the rest of the configurator describes.
//!
//! # One widget, and a description of what it edits
//!
//! Twenty-four of Java's twenty-seven classes are "edit one type", and the choice was between a trait
//! with an implementation for each and one widget that is told what to edit. It is the second, because
//! the telling is already there: an accessor does not make a widget here but an [`Editor`], which says
//! which one it takes, what that lets through ([`Editor::accept`]), and where the value is
//! ([`Binding`](super::core::Binding)). A trait per type would say all of it again.
//!
//! What is left of the twenty-four without that is small. Each has a constructor that makes one control
//! and connects it, an `onValueUpdatePassively` that writes a value into the control again, and copying,
//! pasting and dropping. The last four are the same in all of them, and are [`ConfiguratorRow`]'s: it
//! asks the binding, and makes the control anew when the value is another. So a type is an arm of
//! [`editor`], and most arms are one line.
//!
//! A closed list would not do, though: in Java anyone extends `ValueConfigurator`, and five of the
//! classes here are for values no accessor makes a row of. Those, and what other packages bring, are a
//! [`CustomEditor`], which an [`Editor::Custom`] holds.
//!
//! # Where each class went
//!
//! | Java | Here |
//! |---|---|
//! | `Configurator` `HeaderConfigurator` `ValueConfigurator` `ConfiguratorGroup` `ArrayConfiguratorGroup` | [`ConfiguratorRow`], which is told apart by its [`ConfiguratorKind`](super::core::ConfiguratorKind) |
//! | `BooleanConfigurator` | [`editor`], a [`Toggle`] |
//! | `NumberConfigurator` `StringConfigurator` `TextAreaConfigurator` `TagConfigurator` `SelectorConfigurator` `SearchComponentConfigurator` | [`editor`], by way of the inspector's [`default_editor`], which had them |
//! | `ConfiguratorSelectorConfigurator` | the same, and the rows are [`ValueConfigurator::children`] |
//! | `TransformRefConfigurator` | [`editor`], a field that only takes what is dropped or pasted |
//! | `ColorConfigurator` `HDRColorConfigurator` `IGuiTextureConfigurator` `IRendererConfigurator` | [`pictures`] |
//! | `RegistrySearchComponent` `TagKeySearchComponent` | [`pick::registry_search`] |
//! | `SelectorConfigurator` with a mapping, `ToggleSelectorConfigurator` | [`pick::Choices`] |
//! | `LengthPercentConfigurator` `LPAConfigurator` `DimensionConfigurator` `FloatOptionalConfigurator` | [`amount::Amount`] |
//! | `DataComponentConfigurator` `TypedDataComponentConfigurator` | [`components`] |
//!
//! The files are split by what the widgets have in common, as `gui.ui.elements` is: an amount with a
//! unit, a thing out of many, a picture. The row is by itself, for it is what they all go in.
//!
//! # The inspector
//!
//! [`editor`] is an [`EditorMaker`], so [`Inspector::set_editor`] takes it as it is. The inspector has
//! rows of its own, from before these: they fold, but do not add to lists, copy or paste.
//!
//! # What was dropped
//!
//! - `setWriteExecutor` and `writesElsewhere`. What is edited on another thread is behind a
//!   [`Binding`](super::core::Binding) whose setter hands the value over. A row has nothing to add.
//! - `ClipboardManager`, which held an object and its class. A value is copied as text, and what may be
//!   pasted is what [`Editor::accept`] lets through.
//! - The JEI, REI and EMI ghost ingredients, half of `RegistrySearchComponent`. Whoever has such a mod
//!   drops a [`Value`] on the row, or calls [`ConfiguratorRow::set_value`].
//! - `setFilter` of the texture, the renderer and the searches. The binding refuses what it cannot use,
//!   and [`Game::registry`](crate::gui::ui::elements::Game::registry) lists what there is.
//!
//! [`Inspector::set_editor`]: crate::gui::ui::elements::inspector::Inspector::set_editor

pub mod amount;
pub mod components;
pub mod pick;
pub mod pictures;
pub mod row;

use std::mem::discriminant;
use std::rc::Rc;

use serde::de::IgnoredAny;
use serde_json::Value;

pub use row::{ConfiguratorRow, RowHooks, rows};

use super::core::{Editor, ValueConfigurator};
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::controls::Toggle;
use crate::gui::ui::elements::inspector::{bound, default_editor};
use crate::gui::ui::elements::text_field::TextField;
use crate::gui::ui::elements::{Bindable, inspector::EditorMaker};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::widget::UIElement;

/// What a widget calls with a new value: true when that was let through and is something new.
pub type Edit = Rc<dyn Fn(Value) -> bool>;

/// `ValueConfigurator<T>`, for whoever extends it: an [`Editor`] of a kind that enum does not have.
pub trait CustomEditor {
    /// `canPaste`, `canDropPredicate` and the validators: see [`Editor::accept`].
    fn accept(&self, value: &Value) -> Option<Value>;

    /// The constructor — an element that shows `value` as it is now and calls `edit` with another. It
    /// has to show what it was given to `edit` by itself. A change from elsewhere gets a new element.
    fn create(&self, kit: &Toolkit, value: &ValueConfigurator, edit: Edit) -> UIElement;
}

/// The element for a value, by what its [`Editor`] asks for. An
/// [`EditorMaker`], like the [`default_editor`] it goes on with.
///
/// A row and a list are written as what they are here. It is the [`ConfiguratorRow`] that has them as
/// more rows, for they need more than an element.
pub fn editor(kit: &Toolkit, value: &ValueConfigurator, edit: Edit) -> UIElement {
    let now = value.value();
    match &value.editor {
        Editor::Toggle => bound(
            kit,
            Toggle::new(kit),
            |toggle| {
                toggle.show_text(false);
                toggle.set_value(now == Value::Bool(true), false);
            },
            move |is_on| {
                edit(Value::Bool(*is_on));
            },
        ),
        Editor::Id(Some(registry)) => pick::registry_search(kit, *registry, &now, Rc::clone(&edit))
            // A game that says nothing about its registries leaves the id to be typed.
            .unwrap_or_else(|| default_editor(kit, value, edit)),
        Editor::Selector { max_items, .. } => {
            let selector = default_editor(kit, value, edit);
            let most = i32::try_from(*max_items).unwrap_or(i32::MAX);
            selector.style().set(P::MAX_ITEM, most);
            selector
        }
        Editor::Color => pictures::color(kit, &now, edit),
        Editor::HdrColor { alpha } => pictures::hdr_color(kit, &now, *alpha, edit),
        Editor::Texture => pictures::texture(kit, now, edit),
        Editor::Renderer => pictures::renderer(kit, now, edit),
        Editor::Slot(registry) => pictures::slot(kit, *registry, &now),
        Editor::LengthPercent => amount::Amount::length_percent().create(kit, value, edit),
        Editor::TransformRef => {
            let shown = now.as_str().unwrap_or("null").to_owned();
            let set_up = |field: &TextField| field.set_value(shown, false);
            let field = bound(kit, TextField::new(kit), set_up, |_| {});
            field.set_focusable(false);
            field
        }
        Editor::Custom(custom) => custom.create(kit, value, edit),
        _ => default_editor(kit, value, edit),
    }
}

/// [`editor`], as [`Inspector::set_editor`](crate::gui::ui::elements::inspector::Inspector::set_editor)
/// takes it.
pub fn maker() -> EditorMaker {
    Rc::new(editor)
}

/// `canDropObject` and `onDropObject` — what dropping `next` puts in a field, or `None` when it cannot go
/// there. A colour dropped on a texture is a texture of that colour.
fn accept_drop(field: &ValueConfigurator, next: &Value) -> Option<Value> {
    let color = next.as_i64().and_then(|argb| i32::try_from(argb).ok());
    match (&field.editor, color) {
        (Editor::Texture, Some(argb)) => Some(Texture::fill(argb).to_string().into()),
        // These take anything, and leave it to the binding. Something of the same kind, at least.
        (Editor::Row | Editor::Slot(_), _) => {
            let is_alike = discriminant(next) == discriminant(&field.value());
            is_alike.then(|| next.clone())
        }
        (editor, _) => editor.accept(next),
    }
}

/// Whether what is copied from this, and pasted into it, is text whatever it says.
fn is_text(editor: &Editor) -> bool {
    matches!(editor, Editor::Text | Editor::Id(_) | Editor::TransformRef)
}

/// A value on the clipboard: text as it is, and all else as JSON. So is a text that would be read as
/// something else, as `"123"` would.
fn to_clipboard(editor: &Editor, value: &Value) -> String {
    let is_plain =
        |text: &&str| is_text(editor) || serde_json::from_str::<IgnoredAny>(text).is_err();
    let text = value.as_str().filter(is_plain);
    text.map_or_else(|| value.to_string(), str::to_owned)
}

/// What the clipboard has for a field, if anything.
fn from_clipboard(field: &ValueConfigurator, text: &str) -> Option<Value> {
    if text.is_empty() {
        return None;
    }
    let json = serde_json::from_str(text).ok();
    let json = json.filter(|_| !is_text(&field.editor));
    // A selector may have a text that is a number.
    json.and_then(|json: Value| accept_drop(field, &json))
        .or_else(|| accept_drop(field, &text.into()))
}

#[cfg(test)]
pub(crate) mod fixture {
    use std::cell::RefCell;

    use glam::Vec2;

    use super::super::core::{Binding, Configurator, ConfiguratorKind, EditAction};
    use super::*;
    use crate::gui::ui::elements::fixture::Bench;
    use crate::gui::ui::widget::{ModularUI, Widget};

    /// A field of an object, and what was heard of it.
    #[derive(Clone)]
    pub struct Field {
        pub held: Rc<RefCell<Value>>,
        pub log: Rc<RefCell<Vec<(String, EditAction)>>>,
    }

    impl Field {
        pub fn new(value: Value) -> Self {
            Self {
                held: Rc::new(RefCell::new(value)),
                log: Rc::default(),
            }
        }

        pub fn binding(&self) -> Binding {
            let (read, write) = (Rc::clone(&self.held), Rc::clone(&self.held));
            Binding::new(
                move || read.borrow().clone(),
                move |value| {
                    write.replace(value);
                },
            )
        }

        pub fn describe(&self, editor: Editor) -> Configurator {
            let value = ValueConfigurator {
                editor,
                binding: self.binding(),
                default: Value::Null,
                force_update: true,
                children: None,
            };
            Configurator::new("field", ConfiguratorKind::Value(value))
        }

        pub fn get(&self) -> Value {
            self.held.borrow().clone()
        }

        /// How many changes there were.
        pub fn heard(&self) -> usize {
            self.log.borrow().len()
        }

        /// Takes the last change back.
        pub fn undo(&self) {
            let (_, action) = self.log.borrow_mut().pop().expect("a change");
            assert!(action.undo());
        }

        pub fn hooks(&self) -> RowHooks {
            let log = Rc::clone(&self.log);
            RowHooks {
                on_change: Some(Rc::new(move |row, action| {
                    log.borrow_mut().push((row.name.clone(), action));
                })),
                ..RowHooks::default()
            }
        }

        /// The row of it, on a screen of 200 by 400.
        pub fn show(&self, bench: &Bench, row: Configurator) -> (UIElement, ModularUI) {
            let row = ConfiguratorRow::new(&bench.tools, row, self.hooks());
            let row = bench.tools.element(row);
            let root = bench.kit.element("root", "width: 100%; height: 100%");
            assert!(root.add_child(&row));
            (row, bench.kit.run(&root, 200, 400, ""))
        }
    }

    /// The parts of `element` that are a `W`.
    pub fn parts<W: Widget>(element: &UIElement) -> Vec<UIElement> {
        let mut parts = element.flatten();
        parts.retain(|part| part.widget::<W>().is_some());
        parts
    }

    /// Clicks in the middle of an element.
    pub fn click_on(ui: &ModularUI, element: &UIElement) {
        let at: Vec2 = element.position() + element.size() / 2.0;
        crate::gui::ui::elements::fixture::click(ui, at.x, at.y);
    }

    /// Types a text into a field, in place of what is there.
    pub fn type_into(field: &UIElement, text: &str) {
        field.focus();
        let field = field.widget::<TextField>().expect("a field");
        field.select(0, usize::MAX).insert(text);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use glam::{Vec3, Vec4};
    use serde_json::json;
    use uuid::Uuid;

    use super::super::core::{
        ConfigNumber, ConfigSelector, Configurable, ConfiguratorGroup, ConfiguratorKind,
        IConfigurable, NumberEditor, NumberType, TagShape,
    };
    use super::super::parser::{ConfiguratorAccessors, ConfiguratorParser};
    use super::fixture::{Field, click_on, parts, type_into};
    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, of};
    use crate::gui::ui::elements::selector::Selector;
    use crate::gui::ui::elements::text_area::TextArea;
    use crate::gui::ui::elements::text_field::TagField;
    use crate::math::HDRColor;
    use crate::syncdata::{Accessor, FieldHolder, ManagedKey, TypeDesc};

    /// One field for every kind of value that is edited in a control of its own.
    #[derive(Clone, Debug, PartialEq)]
    struct Everything {
        on: bool,
        count: i32,
        name: String,
        lines: Vec<String>,
        mode: String,
        offset: Vec3,
        tint: Vec4,
        glow: HDRColor,
        tag: Value,
        block: String,
        list: Vec<i32>,
        owner: Option<Uuid>,
    }

    type Holder = Rc<RefCell<Everything>>;

    fn everything() -> Holder {
        Rc::new(RefCell::new(Everything {
            on: false,
            count: 3,
            name: "press".into(),
            lines: vec!["a".into()],
            mode: "slow".into(),
            offset: Vec3::new(1.0, 2.0, 3.0),
            tint: Vec4::ONE,
            glow: HDRColor::white(),
            tag: json!({}),
            block: "minecraft:stone".into(),
            list: vec![4, 5],
            owner: None,
        }))
    }

    fn parser() -> Rc<ConfiguratorParser<Everything>> {
        let mut fields = FieldHolder::<Everything>::new("Everything");
        macro_rules! field {
            ($($name:ident)*) => {$(
                fields.push(Rc::new(ManagedKey::new(
                    stringify!($name),
                    |own: &Holder| own.borrow().$name.clone(),
                    Some(|own: &Holder, value| own.borrow_mut().$name = value),
                    Accessor::unique(),
                ).persisted()));
            )*};
        }
        field![on count name lines mode offset tint glow tag block list owner];

        let named = TypeDesc::Named;
        let list = |of| TypeDesc::List(Box::new(TypeDesc::Named(of)));
        let plain = Configurable::default;
        let accessors = Rc::new(ConfiguratorAccessors::with_builtins());
        let ranged = Configurable {
            number: Some(ConfigNumber::range(-10.0, 10.0)),
            ..plain()
        };
        let selected = Configurable {
            selector: Some(ConfigSelector {
                candidates: vec![json!("slow"), json!("fast")],
                ..ConfigSelector::default()
            }),
            ..plain()
        };
        let strings = TypeDesc::Array(Box::new(TypeDesc::Named("String")));
        let declared = ConfiguratorParser::new(Rc::new(fields), accessors)
            .field("on", named("Bool"), plain())
            .and_then(|own| own.field("count", named("Int"), ranged))
            .and_then(|own| own.field("name", named("String"), plain()))
            .and_then(|own| own.field("lines", strings, plain()))
            .and_then(|own| own.field("mode", named("String"), selected))
            .and_then(|own| own.field("offset", named("Vec3"), plain()))
            .and_then(|own| own.field("glow", named("HDRColor"), plain()))
            .and_then(|own| own.field("tag", named("CompoundTag"), plain()))
            .and_then(|own| own.field("block", named("Block"), plain()))
            .and_then(|own| own.field("list", list("Int"), plain()))
            // Nothing edits a uuid.
            .and_then(|own| own.field("owner", named("Uuid"), plain()));
        Rc::new(declared.expect("the fields are there"))
    }

    #[test]
    fn a_configuration_is_edited_in_its_rows_and_every_edit_is_recorded() {
        let bench = Bench::new();
        let object = everything();
        let untouched = object.borrow().clone();
        let configured = parser().bind(&object);
        let recorder = configured.create_history_recorder().expect("it is saved");
        let mut group = ConfiguratorGroup::default();
        configured.build_configurator(&mut group);

        // The history an editor keeps: a state for every change, and the one before all of them.
        let history = Rc::new(RefCell::new(vec![recorder()]));
        let changed: Rc<RefCell<Vec<String>>> = Rc::default();
        let (states, names) = (Rc::clone(&history), Rc::clone(&changed));
        let hooks = RowHooks {
            on_change: Some(Rc::new(move |row, _| {
                names.borrow_mut().push(row.name.clone());
                states.borrow_mut().push(recorder());
            })),
            ..RowHooks::default()
        };
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        let made = rows(&bench.tools, &group.configurators, &hooks);
        assert_eq!(made.len(), 11);
        for row in &made {
            assert!(root.add_child(row));
        }
        let ui = bench.kit.run(&root, 300, 600, "");
        let row = |name: &str| {
            let is_it = |row: &&UIElement| of::<ConfiguratorRow>(row).description().name == name;
            made.iter().find(is_it).expect("a row").clone()
        };

        click_on(&ui, &of::<Toggle>(&parts::<Toggle>(&row("on"))[0]).button);
        type_into(&parts::<TextField>(&row("count"))[0], "-7");
        type_into(&parts::<TextField>(&row("name"))[0], "mill");
        let area = parts::<TextArea>(&row("lines")).remove(0);
        of::<TextArea>(&area).set_value(vec!["b".into(), "c".into()], true);
        let selector = parts::<Selector>(&row("mode")).remove(0);
        of::<Selector>(&selector).set_value(json!("fast"), true);
        type_into(&parts::<TextField>(&row("offset"))[1], "9.5");
        assert!(
            of::<ConfiguratorRow>(&row("glow"))
                .set_value(json!(HDRColor::new(1.0, 0.0, 0.0, 1.0, 4.0)))
        );
        let tag = parts::<TagField>(&row("tag")).remove(0);
        of::<TagField>(&tag).set_value(json!({ "a": 1 }), true);
        type_into(&parts::<TextField>(&row("block"))[0], "minecraft:dirt");
        type_into(&parts::<TextField>(&row("list"))[0], "40");

        let edited = Everything {
            on: true,
            count: -7,
            name: "mill".into(),
            lines: vec!["b".into(), "c".into()],
            mode: "fast".into(),
            offset: Vec3::new(1.0, 9.5, 3.0),
            glow: HDRColor::new(1.0, 0.0, 0.0, 1.0, 4.0),
            tag: json!({ "a": 1 }),
            block: "minecraft:dirt".into(),
            list: vec![40, 5],
            ..untouched.clone()
        };
        assert_eq!(*object.borrow(), edited);
        // A part of a vector is a row of its own, and an element of a list is the list.
        let names = [
            "on", "count", "name", "lines", "mode", "y", "glow", "tag", "block", "list",
        ];
        assert_eq!(*changed.borrow(), names);
        assert_eq!(history.borrow().len(), names.len() + 1);
        assert!(history.borrow()[0].execute());
        assert_eq!(*object.borrow(), untouched);
        assert!(history.borrow()[names.len()].execute());
        assert_eq!(*object.borrow(), edited);

        // One without an editor is there to be seen, and does nothing.
        let owner = row("owner");
        assert!(matches!(
            of::<ConfiguratorRow>(&owner).description().kind,
            ConfiguratorKind::Blank
        ));
        assert!(of::<ConfiguratorRow>(&owner).inline.children().is_empty());
        assert!(!of::<ConfiguratorRow>(&owner).set_value(json!("x")));

        // What went back shows it, once nobody types.
        history.borrow()[0].execute();
        ui.request_focus(None);
        ui.tick();
        let count = parts::<TextField>(&row("count")).remove(0);
        assert_eq!(of::<TextField>(&count).raw_text(), "3");
        let on = parts::<Toggle>(&row("on")).remove(0);
        assert!(!of::<Toggle>(&on).value());
    }

    #[test]
    fn a_number_goes_to_both_ends_of_its_type_and_no_further() {
        let bench = Bench::new();
        for (kind, least, most, beyond) in [
            (NumberType::Byte, "-128", "127", "128"),
            (NumberType::Short, "-32768", "32767", "32768"),
            (
                NumberType::Integer,
                "-2147483648",
                "2147483647",
                "2147483648",
            ),
            (
                NumberType::Long,
                "-9223372036854775808",
                "9223372036854775807",
                "9223372036854775808",
            ),
        ] {
            let field = Field::new(json!(0));
            let number = Editor::Number(NumberEditor::new(kind, None));
            let (row, _ui) = field.show(&bench, field.describe(number));
            let text = parts::<TextField>(&row).remove(0);
            for end in [least, most] {
                type_into(&text, end);
                assert_eq!(field.get().to_string(), end, "{kind:?}");
            }
            type_into(&text, beyond);
            assert_eq!(field.get().to_string(), most, "{kind:?}");
            assert!(of::<TextField>(&text).is_error());
            assert_eq!(field.heard(), 2);
        }

        let field = Field::new(json!(0.0));
        let range = ConfigNumber::range(0.0, f64::from(f32::MAX));
        let number = Editor::Number(NumberEditor::new(NumberType::Float, Some(&range)));
        let (row, _ui) = field.show(&bench, field.describe(number));
        let text = parts::<TextField>(&row).remove(0);
        // Exactly, for what is written short is a little more than there is.
        type_into(&text, &format!("{:.0}", f64::from(f32::MAX)));
        assert_eq!(field.get(), json!(f32::MAX));
        type_into(&text, "-0.5");
        assert_eq!(field.get(), json!(f32::MAX));
        type_into(&text, "0");
        assert_eq!(field.get(), json!(0.0_f32));
    }

    #[test]
    fn a_transform_is_not_typed_but_dropped() {
        let bench = Bench::new();
        let field = Field::new(Value::Null);
        let (row, _ui) = field.show(&bench, field.describe(Editor::TransformRef));
        let text = parts::<TextField>(&row).remove(0);
        assert_eq!(of::<TextField>(&text).raw_text(), "null");
        assert!(!text.is_focusable());
        let id = Uuid::from_u128(7);
        assert!(!of::<ConfiguratorRow>(&row).set_value(json!("no id")));
        assert!(of::<ConfiguratorRow>(&row).set_value(json!(id)));
        assert_eq!(field.get(), json!(id));
        let text = parts::<TextField>(&row).remove(0);
        assert_eq!(of::<TextField>(&text).raw_text(), id.to_string());
    }

    #[test]
    fn the_clipboard_is_read_for_what_the_editor_takes() {
        let read = |held: Value, editor: Editor, text: &str| {
            let row = Field::new(held).describe(editor);
            from_clipboard(row.as_value().expect("a value"), text)
        };
        let number = || Editor::Number(NumberEditor::new(NumberType::Integer, None));
        assert_eq!(read(json!(1), number(), "12"), Some(json!(12)));
        assert_eq!(read(json!(1), number(), "twelve"), None);
        assert_eq!(read(json!(1), number(), ""), None);
        // A text that looks like a number is a text.
        assert_eq!(read(json!(""), Editor::Text, "12"), Some(json!("12")));
        assert_eq!(read(json!(""), Editor::Text, "\"a\""), Some(json!("\"a\"")));
        let any = Editor::Tag(TagShape::Any);
        for value in [
            json!([1, 2]),
            json!({ "a": null }),
            json!(true),
            json!("x"),
            json!("123"),
            json!("true"),
        ] {
            let text = to_clipboard(&any, &value);
            assert_eq!(read(Value::Null, any.clone(), &text), Some(value));
        }
        // As a person would want it.
        assert_eq!(to_clipboard(&any, &json!("x y")), "x y");
        assert_eq!(to_clipboard(&Editor::Text, &json!("123")), "123");
        let digits = Editor::Selector {
            candidates: vec![json!("1"), json!("2")],
            max_items: 5,
        };
        let copied = to_clipboard(&digits, &json!("1"));
        for text in [&copied, "1"] {
            assert_eq!(read(json!("2"), digits.clone(), text), Some(json!("1")));
        }
        assert_eq!(read(json!([1]), Editor::Row, "[2]"), Some(json!([2])));
        assert_eq!(read(json!([1]), Editor::Row, "some words"), None);
        // A colour is a texture.
        let filled = Some(json!(Texture::fill(-1).to_string()));
        assert_eq!(read(Value::Null, Editor::Texture, "-1"), filled);
    }

    #[test]
    fn an_inspector_takes_these_for_its_own() {
        use crate::gui::ui::elements::inspector::Inspector;
        let bench = Bench::new();
        let element = bench.load(r#"<inspector style="width: 200; height: 200"/>"#);
        let object = everything();
        let own = of::<Inspector>(&element);
        own.set_editor(maker());
        own.inspect(Rc::new(parser().bind(&object)));
        let ui = bench.show(&element);
        ui.settle();
        let toggle = parts::<Toggle>(&element).remove(0);
        of::<Toggle>(&toggle).set_value(true, true);
        assert!(object.borrow().on);
    }
}
