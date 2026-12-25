//! `DataComponentConfigurator` and `TypedDataComponentConfigurator` — what a stack has that others of
//! its item do not.
//!
//! An item has components, its prototype, and a stack of it a patch: those it has set to something else,
//! and those it has taken away. A patch is saved as an object, `{"minecraft:damage": 3,
//! "!minecraft:food": {}}`, and [`ItemStack::components`](crate::utils::data::ItemStack::components) is
//! one. So that is what is edited here, and a `DataComponentPatch.Builder` is an insert and a remove.
//!
//! Java looks up which types there are, and what each can hold, in a registry of codecs. Here whoever
//! has the registry gives the [`ComponentType`]s. A transient one, which is never saved, is not among
//! them. `setPrototype` is making the rows anew.
//!
//! **Deviation.** Java keeps the additional components in a list of its own beside the patch, which is
//! not looked at again when the patch changes. Here the list is read off the patch every time. So it
//! follows an undo, is in the order of the ids, and has each type once: picking one that is there
//! already, or that the item has itself, is refused. In Java the one that comes last wins.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};
use taffy::FlexDirection;

use super::super::core::{
    Binding, ConfigSearch, Configurator, ConfiguratorGroup, ConfiguratorKind, Editor, ListEditor,
    ValueConfigurator,
};
use super::{CustomEditor, Edit};
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::inspector::bound;
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::text_field::TagField;
use crate::gui::ui::elements::{Bindable, Toolkit};
use crate::gui::ui::style::values::Length;
use crate::gui::ui::widget::{Plain, UIElement};
use crate::utils::data::CompoundTag;
use crate::utils::search::ResultSink;

const HALF: Length = Length::Percent(50.0);

/// `DataComponentType`, as far as editing one goes.
#[derive(Clone)]
pub struct ComponentType {
    /// Its key in the registry.
    pub id: String,
    /// `codec().parse(…).isSuccess()` — whether it can hold a value.
    pub is_right: Rc<dyn Fn(&Value) -> bool>,
}

/// The types there are.
pub type ComponentTypes = Rc<[ComponentType]>;

fn is_right(types: &[ComponentType], id: &str, value: &Value) -> bool {
    let is_it = |known: &&ComponentType| known.id == id;
    types
        .iter()
        .find(is_it)
        .is_some_and(|known| (known.is_right)(value))
}

/// The key of a component that was taken away.
fn removed(id: &str) -> String {
    format!("!{id}")
}

/// `DataComponentPatch.Builder.set`, or with null `remove`.
fn patched(mut patch: CompoundTag, id: &str, value: &Value) -> CompoundTag {
    patch.remove(id);
    patch.remove(&removed(id));
    if value.is_null() {
        patch.insert(removed(id), json!({}));
    } else {
        patch.insert(id.to_owned(), value.clone());
    }
    patch
}

/// The id in a key of a patch, and what it has there: null for one that was taken away.
fn entry_of<'a>(key: &'a str, value: &Value) -> (&'a str, Value) {
    match key.strip_prefix('!') {
        Some(id) => (id, Value::Null),
        None => (key, value.clone()),
    }
}

/// `DataComponentConfigurator` — a group with a row for every component of the prototype, a button to go
/// back to that, and a list of those a stack has on top.
///
/// `patch` is the object described above.
pub fn data_components(
    prototype: &CompoundTag,
    types: &ComponentTypes,
    patch: &Binding,
) -> Configurator {
    let reset = Reset(prototype.clone());
    let mut group = ConfiguratorGroup::default();
    group.add(value_row("", Editor::Custom(Rc::new(reset)), patch.clone()));
    for (id, value) in prototype {
        if !types.iter().any(|known| known.id == *id) {
            continue;
        }
        let editor = Component {
            id: id.clone(),
            types: Rc::clone(types),
        };
        let name = id.rsplit(':').next().unwrap_or(id);
        let (read, write, initial) = (id.clone(), id.clone(), value.clone());
        let binding = patch.focus(
            CompoundTag::new(),
            move |patch: &CompoundTag| {
                if patch.contains_key(&removed(&read)) {
                    return Value::Null;
                }
                patch.get(&read).unwrap_or(&initial).clone()
            },
            move |patch, value| Some(patched(patch, &write, value)),
        );
        group.add(value_row(name, Editor::Custom(Rc::new(editor)), binding));
    }
    group.add(additional(prototype, types, patch));
    Configurator::new(
        "configurator.data_component",
        ConfiguratorKind::Group(group),
    )
}

fn value_row(name: &str, editor: Editor, binding: Binding) -> Configurator {
    let value = ValueConfigurator {
        editor,
        binding,
        default: Value::Null,
        force_update: true,
        children: None,
    };
    Configurator::new(name, ConfiguratorKind::Value(value))
}

/// The list of those that are not in the prototype, each `{"type": …, "value": …}`.
fn additional(prototype: &CompoundTag, types: &ComponentTypes, patch: &Binding) -> Configurator {
    let (own, rest) = (prototype.clone(), prototype.clone());
    let list = patch.focus(
        CompoundTag::new(),
        move |patch: &CompoundTag| {
            let entries = patch.iter().map(|(key, value)| entry_of(key, value));
            // By id, whether it has a value or not, so that giving it one does not move it.
            let entries: BTreeMap<_, _> =
                entries.filter(|(id, _)| !own.contains_key(*id)).collect();
            entries
                .into_iter()
                .map(|(id, value)| json!({ "type": id, "value": value }))
                .collect()
        },
        move |mut patch, list| {
            patch.retain(|key, value| rest.contains_key(entry_of(key, value).0));
            let mut seen = BTreeSet::new();
            for item in list.as_array()? {
                // One without a type is not anything yet.
                let Some(id) = item.get("type").and_then(Value::as_str) else {
                    continue;
                };
                // Of two with one type, or one that has a row above, one would lose what it has.
                if rest.contains_key(id) || !seen.insert(id) {
                    return None;
                }
                patch = patched(patch, id, item.get("value").unwrap_or(&Value::Null));
            }
            Some(patch)
        },
    );

    let (known, taken) = (Rc::clone(types), list.clone());
    let base = prototype.clone();
    let add_default = move || {
        let taken = taken.get();
        let is_taken = |id: &str| {
            let has = |item: &Value| item.get("type").and_then(Value::as_str) == Some(id);
            base.contains_key(id) || taken.as_array().is_some_and(|items| items.iter().any(has))
        };
        let free = known.iter().find(|known| !is_taken(&known.id));
        json!({ "type": free.map(|free| free.id.as_str()), "value": null })
    };
    let (source, types) = (list.clone(), Rc::clone(types));
    let children = move || {
        let items = source.get().as_array().cloned().unwrap_or_default();
        // Not by its place, which is another once it has another type.
        let row = |item| {
            let editor = TypedComponent(Rc::clone(&types));
            value_row("", Editor::Custom(Rc::new(editor)), source.element(item))
        };
        items.into_iter().map(row).collect()
    };
    let value = ValueConfigurator {
        editor: Editor::List(ListEditor {
            collapse: true,
            can_collapse: true,
            can_add: true,
            can_remove: true,
            can_reorder: false,
            add_default: Rc::new(add_default),
        }),
        binding: list,
        default: json!([]),
        force_update: true,
        children: Some(Rc::new(children)),
    };
    Configurator {
        tips: vec!["configurator.additional.tips".to_owned()],
        ..Configurator::new("configurator.additional", ConfiguratorKind::Value(value))
    }
}

/// `resetButton`. The value is the patch, and what it sets that to is all of the prototype.
struct Reset(CompoundTag);

impl CustomEditor for Reset {
    fn accept(&self, value: &Value) -> Option<Value> {
        value.is_object().then(|| value.clone())
    }

    fn create(&self, kit: &Toolkit, _: &ValueConfigurator, edit: Edit) -> UIElement {
        let element = kit.element(Button::new(kit));
        let prototype = Value::Object(self.0.clone());
        if let Some(button) = element.widget::<Button>() {
            button.set_text("configurator.reset_prototype");
            button.on_click(move |_| {
                edit(prototype.clone());
            });
        }
        element
    }
}

/// A `TagConfigurator` whose `setTagValidator` is the type's codec. Null is no component.
struct Component {
    id: String,
    types: ComponentTypes,
}

impl CustomEditor for Component {
    fn accept(&self, value: &Value) -> Option<Value> {
        let fits = value.is_null() || is_right(&self.types, &self.id, value);
        fits.then(|| value.clone())
    }

    fn create(&self, kit: &Toolkit, value: &ValueConfigurator, edit: Edit) -> UIElement {
        let editor = value.editor.clone();
        bound(
            kit,
            TagField::new(kit),
            |field| {
                field.set_validator(move |tag| editor.accept(tag).is_some());
                field.set_value(value.value(), false);
            },
            move |tag| {
                edit(tag.clone());
            },
        )
    }
}

/// `TypedDataComponentConfigurator` — which component it is, and what it has: `{"type": …, "value": …}`.
pub struct TypedComponent(pub ComponentTypes);

impl CustomEditor for TypedComponent {
    fn accept(&self, value: &Value) -> Option<Value> {
        let held = value.get("value")?;
        let fits = match value.get("type")? {
            Value::Null => held.is_null(),
            Value::String(id) => held.is_null() || is_right(&self.0, id, held),
            _ => false,
        };
        fits.then(|| value.clone())
    }

    fn create(&self, kit: &Toolkit, value: &ValueConfigurator, edit: Edit) -> UIElement {
        let now = value.value();
        let part = |name: &str| now.get(name).cloned().unwrap_or_default();
        let picked = Rc::new(std::cell::RefCell::new(part("type")));

        let (types, id, write) = (Rc::clone(&self.0), Rc::clone(&picked), Rc::clone(&edit));
        let typed = Rc::clone(&picked);
        let tag = bound(
            kit,
            TagField::new(kit),
            |field| {
                field.set_validator(move |tag| {
                    let id = id.borrow();
                    let id = id.as_str();
                    id.is_some_and(|id| tag.is_null() || is_right(&types, id, tag))
                });
                field.set_value(part("value"), false);
            },
            move |tag| {
                write(json!({ "type": *typed.borrow(), "value": tag }));
            },
        );

        let ids: Arc<[String]> = self.0.iter().map(|known| known.id.clone()).collect();
        let search = ConfigSearch {
            search: Arc::new(move |word: &str, results: &ResultSink<'_, Value>| {
                let word = word.to_lowercase();
                let found = ids.iter().filter(|id| id.contains(&word));
                for id in found {
                    if !results.accept(id.as_str().into()) {
                        return;
                    }
                }
            }),
            default: Value::Null,
            result_text: Rc::new(|id| id.as_str().unwrap_or("unknown").to_owned()),
        };
        let field = tag.downgrade();
        let selector = bound(
            kit,
            Selector::search(kit),
            |selector| {
                selector.set_search(search);
                selector.set_value(part("type"), false);
            },
            // `onResultSelected`: another type, with nothing in it.
            move |id| {
                picked.replace(id.clone());
                let field = field.upgrade();
                if let Some(field) = field.as_ref().and_then(UIElement::widget::<TagField>) {
                    field.set_value(Value::Null, false);
                }
                edit(json!({ "type": id, "value": null }));
            },
        );

        let both = kit.element(Plain);
        both.layout().flex_direction(FlexDirection::Row);
        for half in [&selector, &tag] {
            half.layout().width(HALF);
            both.add_child(half);
        }
        both
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Field, click_on, parts, type_into};
    use super::super::row::ConfiguratorRow;
    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, of};
    use crate::gui::ui::elements::text_field::TextField;

    /// `damage` and `max_stack_size` are numbers, `custom_name` a text.
    fn types() -> ComponentTypes {
        type Check = fn(&Value) -> bool;
        let types: [(&str, Check); 4] = [
            ("minecraft:custom_name", Value::is_string),
            ("minecraft:damage", Value::is_i64),
            ("minecraft:lore", Value::is_array),
            ("minecraft:max_stack_size", Value::is_i64),
        ];
        types
            .into_iter()
            .map(|(id, check)| ComponentType {
                id: id.to_owned(),
                is_right: Rc::new(check),
            })
            .collect()
    }

    fn prototype() -> CompoundTag {
        let saved = json!({
            "minecraft:damage": 0,
            "minecraft:max_stack_size": 64,
            "minecraft:transient": 1,
        });
        saved.as_object().unwrap().clone()
    }

    #[test]
    fn a_patch_has_what_differs_from_the_prototype() {
        let bench = Bench::new();
        let field = Field::new(json!({}));
        let described = data_components(&prototype(), &types(), &field.binding());
        let (row, ui) = field.show(&bench, described);
        of::<ConfiguratorRow>(&row).set_folded(false);
        ui.settle();
        let rows = parts::<ConfiguratorRow>(&row);
        let names: Vec<_> = rows
            .iter()
            .map(|row| of::<ConfiguratorRow>(row).description().name.clone())
            .collect();
        let expected = [
            "configurator.data_component",
            "",
            "damage",
            "max_stack_size",
            "configurator.additional",
        ];
        assert_eq!(names, expected, "and none for a type that is not saved");

        let damage = parts::<TextField>(&rows[2]).remove(0);
        assert_eq!(of::<TextField>(&damage).raw_text(), "0");
        type_into(&damage, "5");
        assert_eq!(field.get(), json!({ "minecraft:damage": 5 }));
        type_into(&damage, "\"five\"");
        assert!(of::<TextField>(&damage).is_error());
        // Nothing at all is taking it away.
        type_into(&parts::<TextField>(&rows[3])[0], "");
        let patch = json!({ "minecraft:damage": 5, "!minecraft:max_stack_size": {} });
        assert_eq!(field.get(), patch);
        type_into(&parts::<TextField>(&rows[3])[0], "16");
        let patch = json!({ "minecraft:damage": 5, "minecraft:max_stack_size": 16 });
        assert_eq!(field.get(), patch);

        assert_eq!(field.heard(), 3);
        click_on(&ui, &parts::<Button>(&rows[1])[0]);
        assert_eq!(field.get(), Value::Object(prototype()));
        field.undo();
        assert_eq!(field.get(), patch);
    }

    #[test]
    fn components_the_item_does_not_have_are_in_a_list() {
        let bench = Bench::new();
        let field = Field::new(json!({ "minecraft:damage": 1 }));
        let list = additional(&prototype(), &types(), &field.binding());
        let (row, ui) = field.show(&bench, list);
        let own = of::<ConfiguratorRow>(&row);
        own.set_folded(false);
        assert!(own.body.children().is_empty());
        // The first type that is free, without a value.
        assert!(own.add_item());
        let patch = json!({ "minecraft:damage": 1, "!minecraft:custom_name": {} });
        assert_eq!(field.get(), patch);
        let tag = parts::<TagField>(&row).remove(0);
        let text = parts::<TextField>(&tag).remove(0);
        type_into(&text, "1");
        assert!(of::<TextField>(&text).is_error(), "a name is a text");
        of::<TagField>(&tag).set_value(json!("Excalibur"), true);
        let named = json!({ "minecraft:damage": 1, "minecraft:custom_name": "Excalibur" });
        assert_eq!(field.get(), named);

        // Another type forgets it.
        let selector = parts::<Selector>(&row).remove(0);
        of::<Selector>(&selector).set_value(json!("minecraft:lore"), true);
        assert_eq!(of::<TagField>(&tag).value(), Value::Null);
        let patch = json!({ "minecraft:damage": 1, "!minecraft:lore": {} });
        assert_eq!(field.get(), patch);

        assert!(own.add_item());
        assert_eq!(own.body.children().len(), 2);
        assert!(!own.add_item(), "there are no more");
        own.select(Some(0));
        assert!(own.remove_selected());
        assert_eq!(field.get(), patch);
        for _ in 0..2 {
            field.undo();
        }
        field.undo();
        assert_eq!(field.get(), named);
        ui.tick();
        let shown = parts::<TagField>(&row).remove(0);
        assert_eq!(of::<TagField>(&shown).value(), json!("Excalibur"));
    }

    /// Three types that can hold anything.
    fn letters() -> ComponentTypes {
        let any = |id: &str| ComponentType {
            id: id.to_owned(),
            is_right: Rc::new(|_| true),
        };
        ["t:a", "t:b", "t:c"].map(any).into()
    }

    #[test]
    fn typing_in_one_component_leaves_the_others_alone() {
        let bench = Bench::new();
        // One that has a value now comes before others in a patch, or after them.
        let field = Field::new(json!({ "t:a": "kept", "!t:b": {} }));
        let list = additional(&CompoundTag::new(), &letters(), &field.binding());
        let (row, ui) = field.show(&bench, list);
        of::<ConfiguratorRow>(&row).set_folded(false);
        ui.settle();
        let tags = parts::<TagField>(&row);
        assert_eq!(of::<TagField>(&tags[0]).value(), json!("kept"));
        let text = parts::<TextField>(&tags[1]).remove(0);
        for typed in ["[1]", "[1,2]", "", "[3]"] {
            type_into(&text, typed);
            ui.tick();
        }
        assert_eq!(field.get(), json!({ "t:a": "kept", "t:b": [3] }));
    }

    #[test]
    fn a_component_is_the_one_that_was_picked_wherever_it_goes() {
        let bench = Bench::new();
        let field = Field::new(json!({ "t:a": 1, "t:b": 2 }));
        let list = additional(&CompoundTag::new(), &letters(), &field.binding());
        let (row, ui) = field.show(&bench, list);
        let own = of::<ConfiguratorRow>(&row);
        own.set_folded(false);
        ui.settle();
        let pick = |index: usize, id: &str| {
            let selector = parts::<Selector>(&row).remove(index);
            of::<Selector>(&selector).set_value(json!(id), true);
        };
        // The first is the last now, and its row is where it was until the next tick.
        pick(0, "t:c");
        let text = parts::<TextField>(&parts::<TagField>(&row)[0]).remove(0);
        type_into(&text, "9");
        assert_eq!(field.get(), json!({ "t:b": 2, "t:c": 9 }));
        own.select(Some(0));
        assert!(own.remove_selected());
        assert_eq!(field.get(), json!({ "t:b": 2 }));
        field.undo();
        ui.request_focus(None);
        ui.tick();

        // One that is there already would take its place, and what it has.
        pick(1, "t:b");
        assert_eq!(field.get(), json!({ "t:b": 2, "t:c": 9 }));
        ui.tick();
        let selector = parts::<Selector>(&row).remove(1);
        assert_eq!(of::<Selector>(&selector).value(), json!("t:c"));
        // Nor one that has a row above, for the item has it.
        let base = json!({ "t:a": 0 }).as_object().unwrap().clone();
        let list = additional(&base, &letters(), &field.binding());
        let value = list.as_value().unwrap();
        assert!(
            value
                .edit(json!([{ "type": "t:a", "value": null }]))
                .is_none()
        );
    }

    #[test]
    fn what_no_type_allows_is_refused() {
        let editor = TypedComponent(types());
        let of = |id: Value, value: Value| json!({ "type": id, "value": value });
        for right in [
            of(Value::Null, Value::Null),
            of(json!("minecraft:damage"), json!(3)),
            of(json!("minecraft:damage"), Value::Null),
        ] {
            assert_eq!(editor.accept(&right), Some(right.clone()));
        }
        for wrong in [
            of(json!("minecraft:damage"), json!("3")),
            of(json!("minecraft:unknown"), json!(3)),
            of(Value::Null, json!(3)),
            json!(3),
        ] {
            assert_eq!(editor.accept(&wrong), None, "{wrong}");
        }
    }
}
