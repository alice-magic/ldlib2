//! `editor.keymap.ui` — `KeyChordField`, which a shortcut is assigned with, and `KeymapConfigurator`, the
//! page of them all.
//!
//! The page is made of the configurator's rows, so it looks like the rest of the settings. An action is a
//! row whose value is its [`Bindings`], and [`BindingsEditor`] is the widget for one: two fields, and a
//! button to go back to the default. The search is a row like any other, too.
//!
//! What is changed here is changed in the [`KeymapSettings`], and not in the keymap. That has it once the
//! settings are applied.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use taffy::{AlignContent, AlignItems, FlexDirection};

use super::chord::{KeyChord, is_modifier};
use super::{Bindings, EditorAction};
use crate::configurator::core::{
    Binding, Configurator, ConfiguratorGroup, ConfiguratorKind, Editor, ValueConfigurator,
};
use crate::configurator::ui::{ConfiguratorRow, CustomEditor, Edit, RowHooks, rows};
use crate::editor::settings::pages::KeymapSettings;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::edit::keys;
use crate::gui::ui::elements::inspector::bound;
use crate::gui::ui::elements::skin::{self, icon, texture};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::text_field::TextField;
use crate::gui::ui::elements::{Bindable, Bound, Own, Toolkit, method};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::Length;
use crate::gui::ui::util::UISound;
use crate::gui::ui::widget::{EventKind, Modifiers, Plain, UIElement, UIEvent, Widget};

const FULL: Length = Length::Percent(100.0);
/// `LABEL_TO_CHORDS` — how much of a row the chords have, to one part for the name.
const LABEL_TO_CHORDS: f32 = 2.0;
/// `PRIMARY_SHARE` and `SECONDARY_SHARE` — how they have that.
const SHARES: [f32; 2] = [3.0, 2.0];

/// `KeyChordField.FIELD_CLASS`.
pub const FIELD_CLASS: &str = "__keymap_chord__";
/// `CAPTURING_CLASS` — on a field that waits for a chord.
pub const CAPTURING_CLASS: &str = "__capturing__";
/// `CONFLICT_CLASS` — on one whose chord something else has, too.
pub const CONFLICT_CLASS: &str = "__conflict__";

/// `KeyChordField` — shows a chord, and after a press waits for the next one.
///
/// While it waits every key is its own, so that assigning ctrl+S does not save. Escape is a chord like
/// any other: somebody may want it to close the editor. A press elsewhere calls it off, and backspace or
/// delete take the chord away.
pub struct KeyChordField {
    own: Own,
    /// `text`, a [`TextElement`].
    pub text: UIElement,
    chord: Bound<KeyChord>,
    is_capturing: Cell<bool>,
    held: Cell<Modifiers>,
    kit: Toolkit,
}

impl KeyChordField {
    /// `new KeyChordField(chord)`.
    pub fn new(kit: &Toolkit, chord: KeyChord) -> Self {
        let text = kit.text_row("");
        text.add_class("__keymap_chord-text__");
        Self {
            own: Own::default(),
            text,
            chord: Bound::new(chord),
            is_capturing: Cell::new(false),
            held: Cell::default(),
            kit: kit.clone(),
        }
    }

    /// `isCapturing`.
    pub fn is_capturing(&self) -> bool {
        self.is_capturing.get()
    }

    /// `startCapture`.
    pub fn start_capture(&self) {
        if let Some(own) = self.own.get().filter(|_| !self.is_capturing.replace(true)) {
            own.add_class(CAPTURING_CLASS);
            own.focus();
            self.held.take();
            self.refresh();
        }
    }

    /// `cancelCapture`.
    pub fn cancel_capture(&self) {
        if let Some(own) = self.own.get().filter(|_| self.is_capturing.replace(false)) {
            own.remove_class(CAPTURING_CLASS);
            self.refresh();
        }
    }

    /// `currentText`.
    fn refresh(&self) {
        let shown = self.value().shown();
        let held = self.held.get();
        let text: Text = if self.is_capturing() {
            // The modifiers that are held, by way of a chord that has them.
            let held = KeyChord::new(keys::SPACE, held).shown();
            match held.strip_suffix("Space") {
                Some(held) if !held.is_empty() => Text::literal(format!("{held}…")),
                _ => "keymap.ldlib2.press_key".into(),
            }
        } else if shown.is_empty() {
            "keymap.ldlib2.unbound".into()
        } else {
            Text::literal(shown)
        };
        if let Some(label) = self.text.widget::<TextElement>() {
            label.set_text(text);
        }
    }

    fn on_key_down(&self, event: &mut UIEvent) {
        if !self.is_capturing() {
            return;
        }
        event.stop_propagation();
        self.held.set(event.modifiers);
        if is_modifier(event.key_code) {
            self.refresh();
            return;
        }
        let is_clear = matches!(event.key_code, keys::BACKSPACE | keys::DELETE)
            && event.modifiers == Modifiers::default();
        let chord = KeyChord::new(event.key_code, event.modifiers);
        if is_clear {
            self.commit(KeyChord::UNBOUND);
        } else if chord.is_bound() {
            self.commit(chord);
        }
    }

    fn commit(&self, chord: KeyChord) {
        self.cancel_capture();
        self.set_value(chord, true);
    }
}

impl Bindable for KeyChordField {
    type Value = KeyChord;

    fn bound(&self) -> &Bound<KeyChord> {
        &self.chord
    }

    fn set_value(&self, chord: KeyChord, notify: bool) {
        if self.chord.replace(chord) {
            self.refresh();
            if notify {
                self.chord.notify();
            }
        }
    }
}

impl Widget for KeyChordField {
    fn element_name(&self) -> &str {
        "key-chord-field"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.set_focusable(true);
        element.add_class(FIELD_CLASS);
        let layout = element.layout();
        layout.height(12.0).padding_horizontal(1.0);
        layout.justify_content(Some(AlignContent::Center));
        element.style().set_background(texture(skin::RECT_SOLID));
        element.style().set_overflow_visible(false);
        self.text.layout().width(FULL).height(FULL);
        self.text.style().set(P::FONT_SIZE, 7.0);
        element.add_child(&self.text);
        let press = |own: &Self, event: &mut UIEvent| {
            if event.button == 0 {
                own.kit.game.play_sound(UISound::button_click());
                own.start_capture();
            }
        };
        element.on(EventKind::MouseDown, method(element, press));
        element.on(EventKind::KeyDown, method(element, Self::on_key_down));
        let cancel = |own: &Self, _: &mut UIEvent| own.cancel_capture();
        element.on(EventKind::Blur, method(element, cancel));
        self.refresh();
    }

    fn owns_key(&self, _: &UIEvent) -> bool {
        self.is_capturing()
    }
}

/// The two chords of an action, as a value. `createField` and `createResetButton`.
pub struct BindingsEditor {
    settings: KeymapSettings,
    action: Rc<EditorAction>,
}

impl BindingsEditor {
    fn field(&self, kit: &Toolkit, chord: KeyChord, set: impl Fn(KeyChord) + 'static) -> UIElement {
        let field = bound(
            kit,
            KeyChordField::new(kit, chord),
            |_| {},
            move |chord| set(*chord),
        );
        let others = self.settings.conflicts_with(&self.action, chord);
        if others.is_empty() {
            return field;
        }
        // Marked, and not refused: only the user knows whether it is meant.
        field.add_class(CONFLICT_CLASS);
        let lang = kit.game.localization();
        let mut lines = vec![lang.format("keymap.ldlib2.conflict", &[&chord])];
        lines.extend(others.iter().map(|other| {
            let name = lang.format(&other.name, &[]);
            format!("- {name}")
        }));
        field.style().set_tooltips(lines);
        field
    }
}

impl CustomEditor for BindingsEditor {
    fn accept(&self, value: &Value) -> Option<Value> {
        Bindings::read(value).map(|both| json!(both))
    }

    fn create(&self, kit: &Toolkit, value: &ValueConfigurator, edit: Edit) -> UIElement {
        let shown = Bindings::read(&value.value()).unwrap_or_default();
        let shown = Rc::new(Cell::new(shown));
        let line = kit.element(Plain);
        let layout = line.layout();
        layout.flex_direction(FlexDirection::Row).gap_all(2.0);
        layout.align_items(Some(AlignItems::Center));
        for (is_second, share) in [false, true].into_iter().zip(SHARES) {
            let both = shown.get();
            let chord = if is_second {
                both.secondary
            } else {
                both.primary
            };
            let (shown, edit) = (Rc::clone(&shown), Rc::clone(&edit));
            let field = self.field(kit, chord, move |chord| {
                let mut both = shown.get();
                if is_second {
                    both.secondary = chord;
                } else {
                    both.primary = chord;
                }
                shown.set(both);
                edit(json!(both));
            });
            field.layout().flex(Some(share)).min_width(28.0);
            line.add_child(&field);
        }
        let reset = kit.element(Button::new(kit));
        reset
            .add_class("__keymap_reset__")
            .add_class("__white_icon__");
        let layout = reset.layout();
        layout.width(12.0).height(12.0).flex_shrink(Some(0.0));
        let tooltip = "keymap.ldlib2.reset".to_owned();
        reset.style().set_tooltips(vec![tooltip]);
        reset.set_active(self.settings.is_overridden(&self.action.id));
        let defaults = json!(self.action.defaults);
        if let Some(button) = reset.widget::<Button>() {
            button.show_text(false).add_icon(icon("history"), true);
            button.on_click(move |_| {
                edit(defaults.clone());
            });
        }
        line.add_child(&reset);
        line
    }
}

/// `KeymapConfigurator` — every action of the editor by its category, and a search above them.
pub struct KeymapPage {
    kit: Toolkit,
    own: Own,
    settings: KeymapSettings,
    query: Rc<RefCell<Value>>,
    /// The groups.
    pub rows: UIElement,
}

impl KeymapPage {
    /// `new KeymapConfigurator(settings)`.
    pub fn new(kit: &Toolkit, settings: &KeymapSettings) -> Self {
        Self {
            kit: kit.clone(),
            own: Own::default(),
            settings: settings.clone(),
            query: Rc::new(RefCell::new(json!(""))),
            rows: kit.element(Plain),
        }
    }

    /// Has this made anew after every change in a row: one chord may be in conflict with another's.
    fn hooks(&self) -> RowHooks {
        let own = self.own.get().map(|own| own.downgrade());
        RowHooks {
            on_change: Some(Rc::new(move |_, _| {
                let own = own.as_ref().and_then(|own| own.upgrade());
                if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    own.rebuild();
                }
            })),
            ..RowHooks::default()
        }
    }

    /// The row of the search. It is not made anew, for it is typed in.
    fn search_row(&self) -> UIElement {
        let (read, write) = (Rc::clone(&self.query), Rc::clone(&self.query));
        let binding = Binding::new(
            move || read.borrow().clone(),
            move |query| {
                write.replace(query);
            },
        );
        let value = ValueConfigurator {
            editor: Editor::Text,
            binding,
            default: json!(""),
            force_update: false,
            children: None,
        };
        let row = Configurator::new("keymap.ldlib2.search", ConfiguratorKind::Value(value));
        let row = self
            .kit
            .element(ConfiguratorRow::new(&self.kit, row, self.hooks()));
        row.add_class("__keymap_search__");
        for field in row.flatten() {
            if field.widget::<TextField>().is_some() {
                let hint = "keymap.ldlib2.search_hint".to_owned();
                field.style().set(P::PLACEHOLDER, hint);
            }
        }
        row
    }

    /// `matches` — by its name, its category, its id, and what it is bound to.
    fn is_wanted(&self, action: &EditorAction, query: &str) -> bool {
        let lang = self.kit.game.localization();
        let bindings = self.settings.bindings_of(action);
        let texts = [
            lang.format(&action.name, &[]),
            lang.format(&action.category, &[]),
            action.id.clone(),
            bindings.primary.shown(),
            bindings.secondary.shown(),
        ];
        texts.iter().any(|text| text.to_lowercase().contains(query))
    }

    /// `createRow`.
    fn row(&self, action: &Rc<EditorAction>) -> Configurator {
        let editor = BindingsEditor {
            settings: self.settings.clone(),
            action: Rc::clone(action),
        };
        let (read, write) = (self.settings.clone(), self.settings.clone());
        let (of, set) = (Rc::clone(action), Rc::clone(action));
        let binding = Binding::new(
            move || json!(read.bindings_of(&of)),
            move |value| {
                if let Some(bindings) = Bindings::read(&value) {
                    write.set_bindings(&set, bindings);
                }
            },
        );
        let value = ValueConfigurator {
            editor: Editor::Custom(Rc::new(editor)),
            binding,
            default: Value::Null,
            force_update: false,
            children: None,
        };
        Configurator {
            source_field: Some(action.id.clone()),
            ..Configurator::new(action.name.as_str(), ConfiguratorKind::Value(value))
        }
    }

    /// `rebuild`.
    pub fn rebuild(&self) {
        let query = self.query.borrow().as_str().unwrap_or("").to_lowercase();
        let query = query.trim();
        let mut groups: Vec<(String, ConfiguratorGroup)> = Vec::new();
        for action in self.settings.actions() {
            if !self.is_wanted(&action, query) {
                continue;
            }
            let is_it = |(category, _): &&mut (String, _)| *category == action.category;
            if let Some((_, group)) = groups.iter_mut().find(is_it) {
                group.add(self.row(&action));
                continue;
            }
            let mut group = ConfiguratorGroup {
                collapse: false,
                ..ConfiguratorGroup::default()
            };
            group.add(self.row(&action));
            groups.push((action.category.clone(), group));
        }
        let group = |(name, group)| Configurator::new(name, ConfiguratorKind::Group(group));
        let mut described: Vec<_> = groups.into_iter().map(group).collect();
        if described.is_empty() {
            let none = "keymap.ldlib2.no_match";
            described.push(Configurator::new(none, ConfiguratorKind::Blank));
        }
        self.rows.clear_children();
        for row in rows(&self.kit, &described, &self.hooks()) {
            self.rows.add_child(&row);
        }
        for element in self.rows.flatten() {
            let row = element.widget::<ConfiguratorRow>();
            if let Some((row, id)) =
                row.and_then(|row| Some((row, row.description().source_field.clone()?)))
            {
                element.add_class("__keymap_row__");
                row.label.layout().flex(Some(1.0)).min_width(40.0);
                row.inline.layout().flex(Some(LABEL_TO_CHORDS));
                let name = row.description().name.clone();
                row.label.style().set_tooltips(vec![name, id]);
            }
        }
    }
}

impl Widget for KeymapPage {
    fn element_name(&self) -> &str {
        "keymap-page"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_class("__keymap_page__");
        element.layout().width(FULL).gap_all(1.0);
        self.rows.layout().gap_all(1.0);
        element.add_child(&self.search_row());
        element.add_child(&self.rows);
        self.rebuild();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Keymap, actions, categories};
    use super::*;
    use crate::configurator::ui::fixture::{click_on, parts, type_into};
    use crate::gui::ui::elements::fixture::{Bench, CTRL, NONE, SHIFT, of};
    use crate::gui::ui::widget::ModularUI;

    const S: i32 = 83;
    const D: i32 = 68;

    fn keymap() -> Keymap {
        let keymap = Keymap::default();
        let action = |id: &str, category: &str, chord| EditorAction {
            category: category.to_owned(),
            defaults: Bindings::of(chord),
            ..EditorAction::new(id, |_| true)
        };
        keymap.register_all([
            action(actions::SAVE, categories::FILE, KeyChord::ctrl(S)),
            action(actions::COPY, categories::EDIT, KeyChord::ctrl(67)),
            action(actions::DUPLICATE, categories::EDIT, KeyChord::ctrl(D)),
            action(actions::CLOSE_EDITOR, categories::FILE, KeyChord::UNBOUND),
        ]);
        keymap
    }

    fn page(bench: &Bench, settings: &KeymapSettings) -> (UIElement, ModularUI) {
        let page = bench.tools.element(KeymapPage::new(&bench.tools, settings));
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        root.add_child(&page);
        (page, bench.kit.run(&root, 300, 300, ""))
    }

    /// The ids there are rows for.
    fn shown(page: &UIElement) -> Vec<String> {
        let rows = parts::<ConfiguratorRow>(page).into_iter();
        rows.filter_map(|row| {
            of::<ConfiguratorRow>(&row)
                .description()
                .source_field
                .clone()
        })
        .collect()
    }

    /// The fields of an action, and the button.
    fn row(page: &UIElement, id: &str) -> (Vec<UIElement>, UIElement) {
        let mut rows = parts::<ConfiguratorRow>(page).into_iter();
        let is_it = |row: &UIElement| {
            let row = of::<ConfiguratorRow>(row);
            row.description().source_field.as_deref() == Some(id)
        };
        let row = rows.find(is_it).expect("a row");
        (
            parts::<KeyChordField>(&row),
            parts::<Button>(&row).remove(0),
        )
    }

    fn text(field: &UIElement) -> String {
        let text = &of::<KeyChordField>(field).text;
        of::<TextElement>(text).value().0[0].content.clone()
    }

    #[test]
    fn a_chord_is_assigned_by_pressing_it() {
        let bench = Bench::new();
        let field = KeyChordField::new(&bench.tools, KeyChord::ctrl(S));
        let field = bench.tools.element(field);
        let ui = bench.show(&field);
        let own = of::<KeyChordField>(&field);
        assert_eq!(text(&field), "Ctrl+S");
        // Not without having been asked.
        field.focus();
        ui.key_pressed(D, 0, NONE);
        assert_eq!(own.value(), KeyChord::ctrl(S));

        let press = |key, modifiers| {
            click_on(&ui, &field);
            assert!(own.is_capturing() && field.has_class(CAPTURING_CLASS));
            assert_eq!(text(&field), "keymap.ldlib2.press_key");
            ui.key_pressed(key, 0, modifiers);
        };
        press(341, CTRL);
        assert_eq!(text(&field), "Ctrl+…", "waiting for the key");
        ui.key_pressed(D, 0, CTRL);
        assert_eq!(
            (own.value(), own.is_capturing()),
            (KeyChord::ctrl(D), false)
        );
        press(keys::ESCAPE, NONE);
        assert_eq!(own.value(), KeyChord::key(keys::ESCAPE));
        press(keys::DELETE, SHIFT);
        assert_eq!(own.value(), KeyChord::key(keys::DELETE).with_shift());
        press(-1, NONE);
        assert!(own.is_capturing(), "there is no such key");
        ui.request_focus(None);
        assert!(!own.is_capturing());
        assert_eq!(text(&field), "Shift+Delete");
        press(keys::BACKSPACE, NONE);
        assert_eq!(own.value(), KeyChord::UNBOUND);
        assert_eq!(text(&field), "keymap.ldlib2.unbound");
    }

    #[test]
    fn only_bindings_are_pasted_on_bindings() {
        let settings = KeymapSettings::new(&keymap());
        let action = settings.actions().remove(0);
        let editor = BindingsEditor { settings, action };
        for wrong in [json!([]), json!({ "x": 1, "y": 2 }), json!("ctrl+s")] {
            assert_eq!(editor.accept(&wrong), None, "{wrong}");
        }
        for right in [json!({}), json!({ "secondary": "ctrl+s" })] {
            assert_eq!(editor.accept(&right), Some(right));
        }
    }

    #[test]
    fn a_field_that_waits_keeps_every_key_from_the_editor() {
        let bench = Bench::new();
        let (keymap, settings) = (keymap(), KeymapSettings::new(&keymap()));
        let saved = Rc::new(Cell::new(0));
        let count = Rc::clone(&saved);
        let _save = keymap.register(EditorAction {
            defaults: Bindings::of(KeyChord::ctrl(S)),
            ..EditorAction::new(actions::SAVE, move |_| {
                count.set(count.get() + 1);
                true
            })
        });
        let (page, ui) = page(&bench, &settings);
        let _installed = keymap.install(ui.root(), || false);
        let (fields, _) = row(&page, actions::COPY);
        fields[0].focus();
        ui.key_pressed(S, 0, CTRL);
        assert_eq!(saved.get(), 1);
        click_on(&ui, &fields[0]);
        ui.key_pressed(S, 0, CTRL);
        assert_eq!(saved.get(), 1);
        let action = keymap.action(actions::COPY).unwrap();
        assert_eq!(settings.bindings_of(&action).primary, KeyChord::ctrl(S));
    }

    #[test]
    fn a_chord_that_collides_is_marked_on_both_and_can_be_reset() {
        let bench = Bench::new();
        let keymap = keymap();
        let settings = KeymapSettings::new(&keymap);
        let (page, ui) = page(&bench, &settings);
        let marked = |id| {
            let (fields, _) = row(&page, id);
            fields
                .iter()
                .map(|field| field.has_class(CONFLICT_CLASS))
                .collect::<Vec<_>>()
        };
        assert_eq!(marked(actions::SAVE), [false, false]);
        let (fields, reset) = row(&page, actions::DUPLICATE);
        assert!(!reset.is_active());
        // The second chord of one is the first of another.
        click_on(&ui, &fields[1]);
        ui.key_pressed(S, 0, CTRL);
        ui.settle();
        assert_eq!(marked(actions::DUPLICATE), [false, true]);
        assert_eq!(
            marked(actions::SAVE),
            [true, false],
            "which was not touched"
        );
        assert_eq!(marked(actions::COPY), [false, false]);
        let (fields, _) = row(&page, actions::SAVE);
        let tooltips = fields[0].style_bag().get_immediate(P::TOOLTIPS);
        let tooltips = format!("{tooltips:?}");
        assert!(
            tooltips.contains("- keymap.ldlib2.editor.duplicate"),
            "{tooltips}"
        );

        // The keymap does not know of it yet.
        assert_eq!(keymap.conflicts().len(), 0);
        let (_, reset) = row(&page, actions::DUPLICATE);
        assert!(reset.is_active());
        click_on(&ui, &reset);
        assert_eq!(marked(actions::SAVE), [false, false]);
        assert!(!settings.is_overridden(actions::DUPLICATE));
    }

    #[test]
    fn the_page_is_searched_by_name_and_by_chord() {
        let bench = Bench::new();
        let settings = KeymapSettings::new(&keymap());
        let (page, _ui) = page(&bench, &settings);
        // By category, in the order those came.
        let all = [
            actions::SAVE,
            actions::CLOSE_EDITOR,
            actions::COPY,
            actions::DUPLICATE,
        ];
        assert_eq!(shown(&page), all);
        let search = parts::<TextField>(&page).remove(0);
        let find = |text| {
            type_into(&search, text);
            shown(&page)
        };
        assert_eq!(find("CTRL+D"), [actions::DUPLICATE]);
        assert_eq!(find("category.ldlib2.file"), all[..2]);
        assert_eq!(find("close"), [actions::CLOSE_EDITOR]);
        assert!(find("nothing at all").is_empty());
        let rows = parts::<ConfiguratorRow>(&page);
        let last = of::<ConfiguratorRow>(rows.last().unwrap()).description();
        assert_eq!(last.name, "keymap.ldlib2.no_match");
        assert_eq!(find("  "), all);
        assert!(search.ui().is_some(), "it is the same field all along");
    }
}
