//! `RegistrySearchComponent`, `TagKeySearchComponent`, `ToggleSelectorConfigurator`, and
//! `SelectorConfigurator` with a mapping — one thing out of several.
//!
//! # What a registry search searches
//!
//! What the game says there is: [`Game::registry`](crate::gui::ui::elements::Game::registry), a list of
//! ids with a name and a picture. That is all the two Java classes ask of a `Registry`, in eight nested
//! subclasses that each fetch the three from somewhere else, and which kind it is a
//! [`Registry`] says already. A tag has no name but its id, and is otherwise the same.
//!
//! The searching is a [`Selector`] over a [`ConfigSearch`], on a thread, like every other. The list is
//! behind an `Arc` and goes there as it is.
//!
//! What is picked is an id and not the thing it stands for. So one that is in no registry, because the
//! mod is not there today, is still shown and still kept.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;
use taffy::{FlexDirection, FlexWrap};

use super::super::core::{ConfigSearch, Registry, ValueConfigurator};
use super::{CustomEditor, Edit};
use crate::gui::ui::elements::controls::{Toggle, ToggleGroup};
use crate::gui::ui::elements::inspector::bound;
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::skin::{self, texture};
use crate::gui::ui::elements::stacks::ItemSlot;
use crate::gui::ui::elements::text::Text;
use crate::gui::ui::elements::{Bindable, RegistryEntry, Toolkit};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::widget::{Plain, UIElement};
use crate::utils::data::ItemStack;
use crate::utils::search::ResultSink;

const FULL: Length = Length::Percent(100.0);

/// `RegistrySearchComponent.search` — what has `word` in its id or in its name, in the order it is in.
pub fn search_entries(entries: &[RegistryEntry], word: &str, results: &ResultSink<'_, Value>) {
    let word = word.to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&word);
    for entry in entries {
        let is_found = has(&entry.id) || has(&entry.name);
        if results.is_cancelled() || is_found && !results.accept(entry.id.as_str().into()) {
            return;
        }
    }
}

/// `RegistrySearchComponent` and `TagKeySearchComponent`, with `now` picked. `None` when the game has
/// nothing in that registry, and nothing could be.
pub fn registry_search(
    kit: &Toolkit,
    registry: Registry,
    now: &Value,
    edit: Edit,
) -> Option<UIElement> {
    let entries = kit.game.registry(registry);
    if entries.is_empty() {
        return None;
    }
    let searched = Arc::clone(&entries);
    let config = ConfigSearch {
        search: Arc::new(move |word: &str, results: &ResultSink<'_, Value>| {
            search_entries(&searched, word, results);
        }),
        default: Value::Null,
        result_text: Rc::new(|id| id.as_str().unwrap_or("unknown").to_owned()),
    };
    let tools = kit.clone();
    let row = move |id: &Value| {
        let id = id.as_str().unwrap_or("---");
        let entry = entries.iter().find(|entry| entry.id == id);
        let name = entry.map_or("", |entry| entry.name.as_str());
        let text = if name.is_empty() { id } else { name };
        let line = tools.icon_row(None, Text::literal(text));
        if let Some(item) = entry.and_then(|entry| entry.item.as_ref()) {
            let slot = tools.element(ItemSlot::new(&tools));
            slot.layout().width(10.0).height(10.0).padding_all(0.0);
            slot.style().set_background(Texture::default());
            if let Some(slot) = slot.widget::<ItemSlot>() {
                slot.set_value(Some(ItemStack::of(item.as_str(), 1)), false);
            }
            line.add_child_at(&slot, 0);
        }
        line
    };
    let selector = bound(
        kit,
        Selector::search(kit),
        |selector| {
            selector.set_row(row);
            selector.set_search(config);
            selector.set_value(now.clone(), false);
        },
        move |id| {
            edit(id.clone());
        },
    );
    Some(selector)
}

/// `Function<T, String>` and `Function<T, IGuiTexture>`.
type Of<T> = Rc<dyn Fn(&Value) -> T>;

/// Values that do not say what they are called: `SelectorConfigurator` with its `mapping`, or
/// `ToggleSelectorConfigurator`, when they have pictures.
#[derive(Clone)]
pub struct Choices {
    /// `candidates`.
    pub candidates: Vec<Value>,
    /// `mapping` and `nameMapping`, to a translation key.
    pub name: Of<String>,
    /// `iconProvider`. With one, they are side by side as pictures, and not in a list.
    pub icon: Option<Of<Texture>>,
}

impl Choices {
    /// `new SelectorConfigurator(…, candidates, mapping)`.
    pub fn new(
        candidates: impl IntoIterator<Item = Value>,
        name: impl Fn(&Value) -> String + 'static,
    ) -> Self {
        Self {
            candidates: candidates.into_iter().collect(),
            name: Rc::new(name),
            icon: None,
        }
    }

    /// `new ToggleSelectorConfigurator(…, iconProvider)`.
    pub fn with_icons(self, icon: impl Fn(&Value) -> Texture + 'static) -> Self {
        Self {
            icon: Some(Rc::new(icon)),
            ..self
        }
    }

    fn selector(&self, kit: &Toolkit, now: &Value, edit: Edit) -> UIElement {
        let (tools, name) = (kit.clone(), Rc::clone(&self.name));
        bound(
            kit,
            Selector::new(kit),
            |selector| {
                selector.set_candidates(self.candidates.iter().cloned());
                selector.set_row(move |value| match value {
                    Value::Null => tools.text_row("---"),
                    value => tools.text_row(name(value).as_str()),
                });
                selector.set_value(now.clone(), false);
            },
            move |picked| {
                edit(picked.clone());
            },
        )
    }

    /// `initToggles`.
    fn toggle(
        &self,
        kit: &Toolkit,
        candidate: &Value,
        look: Texture,
        group: &ToggleGroup,
        is_on: bool,
        edit: Edit,
    ) -> UIElement {
        let picked = candidate.clone();
        let toggle = bound(
            kit,
            Toggle::new(kit),
            |toggle| {
                toggle.show_text(false).set_group(Some(group));
                toggle.set_value(is_on, false);
                let picture = kit.part("__icon__");
                picture.layout().width(FULL).height(FULL);
                picture.style().set_background(look);
                toggle.mark.layout().padding_all(1.0);
                toggle.mark.add_child(&picture);
            },
            move |is_on| {
                if *is_on {
                    edit(picked.clone());
                }
            },
        );
        toggle.layout().padding_all(0.0);
        let mark = texture(skin::RECT_DARK);
        toggle.style().set(P::MARK_BACKGROUND, mark);
        let name = (self.name)(candidate);
        toggle.style().set_tooltips(vec![name]);
        toggle
    }
}

impl CustomEditor for Choices {
    fn accept(&self, value: &Value) -> Option<Value> {
        self.candidates.contains(value).then(|| value.clone())
    }

    fn create(&self, kit: &Toolkit, value: &ValueConfigurator, edit: Edit) -> UIElement {
        let now = value.value();
        let Some(icon) = &self.icon else {
            return self.selector(kit, &now, edit);
        };
        let row = kit.element(Plain);
        row.layout().flex_direction(FlexDirection::Row);
        row.layout().flex_wrap(FlexWrap::Wrap);
        let group = ToggleGroup::default();
        for candidate in &self.candidates {
            let (is_on, edit) = (*candidate == now, Rc::clone(&edit));
            let look = icon(candidate);
            row.add_child(&self.toggle(kit, candidate, look, &group, is_on, edit));
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, Instant};

    use serde_json::json;

    use super::super::super::core::Editor;
    use super::super::fixture::{Field, click_on, parts, type_into};
    use super::*;
    use crate::gui::ui::elements::Game;
    use crate::gui::ui::elements::fixture::{Bench, of};
    use crate::gui::ui::elements::text::TextElement;
    use crate::gui::ui::elements::text_field::TextField;
    use crate::gui::ui::widget::ModularUI;

    /// A game with three items, and a tag.
    struct Items;

    impl Game for Items {
        fn registry(&self, registry: Registry) -> Arc<[RegistryEntry]> {
            let entry = |id: &str, name: &str| RegistryEntry {
                id: format!("minecraft:{id}"),
                name: name.to_owned(),
                item: (!name.is_empty()).then(|| format!("minecraft:{id}")),
            };
            match registry {
                Registry::Item => Arc::new([
                    entry("stone", "Stone"),
                    entry("oak_log", "Oak Log"),
                    entry("cobblestone", "Kopfsteinpflaster"),
                ]),
                Registry::ItemTag => Arc::new([entry("logs", "")]),
                _ => Arc::default(),
            }
        }
    }

    fn bench() -> Bench {
        let mut bench = Bench::new();
        bench.tools = Toolkit::new(bench.kit.elements.properties(), Items);
        bench
    }

    /// Types into the search, and waits for it to find so much.
    fn search(ui: &ModularUI, row: &UIElement, word: &str, count: usize) -> Vec<String> {
        let selector = parts::<Selector>(row).remove(0);
        let own = of::<Selector>(&selector);
        let field = &own.search.as_ref().unwrap().field;
        if word.is_empty() {
            field.focus();
        } else {
            type_into(field, word);
        }
        // It is on a thread, which on a busy machine may take its time. What it should not find has a
        // moment to turn up.
        let deadline = Instant::now() + Duration::from_secs(20);
        while own.candidates().len() < count && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
            ui.tick();
        }
        thread::sleep(Duration::from_millis(20));
        ui.tick();
        let found = own.candidates();
        found
            .iter()
            .map(|id| id.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn a_registry_is_searched_by_id_and_by_name() {
        let bench = bench();
        let field = Field::new(json!("minecraft:stone"));
        let (row, ui) = field.show(&bench, field.describe(Editor::Id(Some(Registry::Item))));
        let all = [
            "minecraft:stone",
            "minecraft:oak_log",
            "minecraft:cobblestone",
        ];
        assert_eq!(search(&ui, &row, "", 3), all);
        assert_eq!(search(&ui, &row, "STONE", 2), [all[0], all[2]]);
        assert_eq!(search(&ui, &row, "kopfstein", 1), [all[2]]);

        let selector = parts::<Selector>(&row).remove(0);
        let own = of::<Selector>(&selector);
        ui.settle();
        click_on(&ui, &own.list.children()[0]);
        assert_eq!(field.get(), json!(all[2]));
        assert_eq!(field.heard(), 1);
        assert!(!own.is_open());
        // What is picked goes by its name, with its picture.
        let label = &parts::<TextElement>(&own.preview)[0];
        let text = of::<TextElement>(label).value();
        assert_eq!(text.0[0].content, "Kopfsteinpflaster");
        assert_eq!(parts::<ItemSlot>(&own.preview).len(), 1);
    }

    #[test]
    fn a_search_that_finds_nothing_changes_nothing() {
        let bench = bench();
        let field = Field::new(json!("gone:thing"));
        let (row, ui) = field.show(&bench, field.describe(Editor::Id(Some(Registry::Item))));
        assert!(search(&ui, &row, "diamond", 0).is_empty());
        let selector = parts::<Selector>(&row).remove(0);
        assert!(of::<Selector>(&selector).list.children().is_empty());
        ui.request_focus(None);
        ui.tick();
        assert_eq!(field.get(), json!("gone:thing"), "which no mod has today");
        assert_eq!(field.heard(), 0);
    }

    #[test]
    fn a_tag_goes_by_its_id() {
        let bench = bench();
        let field = Field::new(Value::Null);
        let (row, ui) = field.show(&bench, field.describe(Editor::Id(Some(Registry::ItemTag))));
        assert_eq!(search(&ui, &row, "log", 1), ["minecraft:logs"]);
        let selector = parts::<Selector>(&row).remove(0);
        of::<Selector>(&selector).set_value(json!("minecraft:logs"), true);
        assert_eq!(field.get(), json!("minecraft:logs"));
        let label = &parts::<TextElement>(&of::<Selector>(&selector).preview)[0];
        let text = of::<TextElement>(label).value();
        assert_eq!(text.0[0].content, "minecraft:logs");
    }

    #[test]
    fn a_registry_the_game_does_not_have_leaves_the_id_to_be_typed() {
        let bench = bench();
        let field = Field::new(json!("minecraft:pig"));
        let (row, _ui) = field.show(
            &bench,
            field.describe(Editor::Id(Some(Registry::EntityType))),
        );
        assert!(parts::<Selector>(&row).is_empty());
        type_into(&parts::<TextField>(&row)[0], "cow");
        assert_eq!(field.get(), json!("minecraft:cow"));
    }

    fn sides() -> Choices {
        let name = |side: &Value| format!("side.{side}");
        Choices::new([0, 1, 2].map(Value::from), name)
    }

    #[test]
    fn a_choice_is_shown_by_its_name() {
        let bench = Bench::new();
        let field = Field::new(json!(1));
        let described = field.describe(Editor::Custom(Rc::new(sides())));
        let (row, _ui) = field.show(&bench, described);
        let selector = parts::<Selector>(&row).remove(0);
        let own = of::<Selector>(&selector);
        let text = of::<TextElement>(&own.preview.children()[0]).value();
        assert_eq!(text.0[0].content, "side.1");
        own.set_value(json!(2), true);
        assert_eq!(field.get(), json!(2));
        assert_eq!(sides().accept(&json!(3)), None);
    }

    #[test]
    fn one_picture_of_several_is_on() {
        let bench = Bench::new();
        let field = Field::new(json!(1));
        let choices = sides().with_icons(|side| Texture::fill(side.as_i64().unwrap() as i32));
        let described = field.describe(Editor::Custom(Rc::new(choices)));
        let (row, ui) = field.show(&bench, described);
        let toggles = parts::<Toggle>(&row);
        let on = |toggles: &[UIElement]| {
            let is_on = |toggle: &UIElement| of::<Toggle>(toggle).value();
            toggles.iter().map(is_on).collect::<Vec<_>>()
        };
        assert_eq!(on(&toggles), [false, true, false]);
        assert_eq!(toggles[2].style().tooltips(), ["side.2"]);
        click_on(&ui, &of::<Toggle>(&toggles[2]).button);
        assert_eq!((field.get(), field.heard()), (json!(2), 1));
        assert_eq!(on(&toggles), [false, false, true]);
        // One is always on.
        click_on(&ui, &of::<Toggle>(&toggles[2]).button);
        assert_eq!(field.heard(), 1);
        field.undo();
        ui.tick();
        assert_eq!(on(&parts::<Toggle>(&row)), [false, true, false]);
    }
}
