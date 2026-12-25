//! `Inspector` — shows what an [`IConfigurable`] has to configure, and edits it.
//!
//! In Java an object adds widgets to a `ConfiguratorGroup`, which is one itself, and this puts that into a
//! scroller. The [`Configurator`]s of this crate are a description, so what is here on top is a row for
//! each. The widgets of `configurator.ui` are another package's. Until they are there, what this makes a
//! row of are the elements there are: see [`default_editor`]. Whoever has others gives them to
//! [`Inspector::set_editor`].
//!
//! # The history
//!
//! `IHistoryStack` is the editor's. What goes onto it is told to [`Inspector::on_record`]: the state the
//! object was in when it was opened, and after every edit. Each is a [`RecordAction`], and has a name.
//!
//! # Deviations
//!
//! - What is unfolded is found again by the labels it is under, as in Java, and stays for as long as the
//!   inspector is there. Java forgets it when nothing is shown in between.
//! - The rows are made again after an edit, for one can bring others. Java's look at the object in every
//!   tick. What the user is typing into stays.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::Value;
use taffy::{AlignItems, FlexDirection};

use super::super::style::values::{Length, Texture};
use super::super::widget::{EventKind, UIElement, WeakUIElement, Widget};
use super::color::ColorSelector;
use super::controls::Switch;
use super::scroll::ScrollerView;
use super::selector::Selector;
use super::skin::{self, texture};
use super::text_area::TextArea;
use super::text_field::{FieldMode, TagField, TextField};
use super::{Bindable, Own, Plain, Toolkit, method};
use crate::configurator::core::{
    ConfigurableHistory, Configurator, ConfiguratorGroup, ConfiguratorKind, Editor, IConfigurable,
    RecordAction, ValueConfigurator,
};

const FULL: Length = Length::Percent(100.0);
/// How much further in what is under something is.
const INDENT: f32 = 6.0;

/// Makes the widget for a value. What it is given last takes a new one: true when that was let through.
pub type EditorMaker =
    Rc<dyn Fn(&Toolkit, &ValueConfigurator, Rc<dyn Fn(Value) -> bool>) -> UIElement>;
/// `Consumer<Configurator>` — hears of the row whose value was edited.
type EditListener = Rc<dyn Fn(&Configurator)>;
type RecordListener = Rc<dyn Fn(&str, RecordAction)>;

/// What is being inspected.
#[derive(Clone)]
struct Inspected {
    object: Rc<dyn IConfigurable>,
    recorder: Option<ConfigurableHistory>,
    on_close: Option<Rc<dyn Fn()>>,
}

/// `Inspector`.
pub struct Inspector {
    kit: Toolkit,
    own: Own,
    /// `scrollerView`, a [`ScrollerView`].
    pub scroller: UIElement,
    inspected: RefCell<Option<Inspected>>,
    /// Which groups are folded, by the labels they are under.
    folded: RefCell<BTreeMap<Vec<String>, bool>>,
    make_editor: RefCell<EditorMaker>,
    on_edit: RefCell<Option<EditListener>>,
    on_record: RefCell<Option<RecordListener>>,
    /// Rows have to be made again, once what is typed into is left.
    is_stale: Cell<bool>,
}

impl Inspector {
    /// `new Inspector()`.
    pub fn new(kit: &Toolkit) -> Self {
        let scroller = kit.element(ScrollerView::new(kit));
        scroller.set_id("_inspector_scroller-view_");
        scroller.layout().width(FULL).flex(Some(1.0));
        if let Some(view) = scroller.widget::<ScrollerView>() {
            view.port.layout().padding_all(1.0);
            view.port.style().set_background(Texture::default());
            view.container.layout().gap_all(1.0);
        }
        Self {
            kit: kit.clone(),
            own: Own::default(),
            scroller,
            inspected: RefCell::default(),
            folded: RefCell::default(),
            make_editor: RefCell::new(Rc::new(default_editor)),
            on_edit: RefCell::default(),
            on_record: RefCell::default(),
            is_stale: Cell::new(false),
        }
    }

    /// Which widget each value gets.
    pub fn set_editor(&self, make: EditorMaker) -> &Self {
        self.make_editor.replace(make);
        self.refresh();
        self
    }

    /// The `listener` of `inspect` — called after every edit, with its row.
    pub fn on_edit(&self, listener: impl Fn(&Configurator) + 'static) -> &Self {
        self.on_edit.replace(Some(Rc::new(listener)));
        self
    }

    /// `setHistoryStack` — hears of every state there is to go back to, and what to call it. For an object
    /// that has a [recorder](IConfigurable::create_history_recorder).
    pub fn on_record(&self, listener: impl Fn(&str, RecordAction) + 'static) -> &Self {
        self.on_record.replace(Some(Rc::new(listener)));
        self
    }

    /// Tells the history of the state the object is in. Going back there runs `execute` or `undo`.
    fn record(
        &self,
        name: &str,
        execute: impl Fn(&Self) + 'static,
        undo: impl Fn(&Self) + 'static,
    ) {
        let inspected = self.inspected.borrow().clone();
        let listener = self.on_record.borrow().clone();
        let recorder = inspected.and_then(|inspected| inspected.recorder);
        let own = self.own.get().map(|own| own.downgrade());
        let (Some(recorder), Some(listener), Some(own)) = (recorder, listener, own) else {
            return;
        };
        let with = move |own: &WeakUIElement, run: &dyn Fn(&Self)| {
            let own = own.upgrade();
            if let Some(inspector) = own.as_ref().and_then(UIElement::widget::<Self>) {
                run(inspector);
            }
        };
        let weak = own.clone();
        let action = recorder()
            .on_execute(move || with(&weak, &execute))
            .on_undo(move || with(&own, &undo));
        listener(name, action);
    }

    /// `getInspectedConfigurable`.
    pub fn inspected(&self) -> Option<Rc<dyn IConfigurable>> {
        let inspected = self.inspected.borrow();
        inspected
            .as_ref()
            .map(|inspected| Rc::clone(&inspected.object))
    }

    /// `inspect` — shows an object in place of the one before.
    pub fn inspect(&self, object: Rc<dyn IConfigurable>) -> &Self {
        self.open(object, None)
    }

    /// `inspect(configurable, listener, onClose)` — the same, and `on_close` is called when another object
    /// is shown, or none.
    pub fn inspect_until(
        &self,
        object: Rc<dyn IConfigurable>,
        on_close: impl Fn() + 'static,
    ) -> &Self {
        self.open(object, Some(Rc::new(on_close)))
    }

    fn open(&self, object: Rc<dyn IConfigurable>, on_close: Option<Rc<dyn Fn()>>) -> &Self {
        let name = object.configurable_name();
        let recorder = object.create_history_recorder();
        let inspected = Inspected {
            object,
            recorder,
            on_close,
        };
        self.reopen(&inspected);
        let lang = self.kit.game.localization();
        let name = lang.format("editor.inspector.history", &[&name]);
        // To before it was opened there was nothing, and from there it is opened again.
        self.record(&name, move |own| own.reopen(&inspected), Self::clear);
        self
    }

    fn reopen(&self, inspected: &Inspected) {
        self.clear();
        self.inspected.replace(Some(inspected.clone()));
        self.refresh();
    }

    /// `clear` — shows nothing.
    pub fn clear(&self) {
        let inspected = self.inspected.take();
        if let Some(on_close) = inspected.and_then(|inspected| inspected.on_close) {
            on_close();
        }
        self.refresh();
    }

    // ---- rows ----

    fn container(&self) -> Option<&UIElement> {
        let view = self.scroller.widget::<ScrollerView>()?;
        Some(&view.container)
    }

    /// `inspectInternal` — makes the rows of the object as it is now.
    pub fn refresh(&self) {
        self.is_stale.set(false);
        let Some(container) = self.container() else {
            return;
        };
        container.clear_children();
        let Some(object) = self.inspected() else {
            return;
        };
        let mut group = ConfiguratorGroup::default();
        object.build_configurator(&mut group);
        self.add_rows(container, &group.configurators, &mut Vec::new());
        for row in container.children() {
            row.mark_as_internal();
        }
    }

    fn add_rows(&self, holder: &UIElement, rows: &[Configurator], path: &mut Vec<String>) {
        for row in rows {
            path.push(row.name.clone());
            self.add_row(holder, row, path);
            path.pop();
        }
    }

    /// A line with a label.
    fn line(&self, row: &Configurator, class: &str) -> UIElement {
        let line = self.kit.part(class);
        let layout = line.layout();
        layout.width(FULL).min_height(14.0).gap_all(2.0);
        layout.flex_direction(FlexDirection::Row);
        layout.align_items(Some(AlignItems::Center));
        line.style().set_tooltips(row.tips.clone());
        line
    }

    fn label(&self, row: &Configurator) -> UIElement {
        let label = self.kit.text_row(row.name.as_str());
        label.layout().flex(Some(1.0));
        label
    }

    /// Something for what is under a row to go into.
    fn inner(&self, holder: &UIElement) -> UIElement {
        let inner = self.kit.element(Plain);
        inner.layout().margin_left(INDENT).gap_all(1.0);
        holder.add_child(&inner);
        inner
    }

    fn add_row(&self, holder: &UIElement, row: &Configurator, path: &mut Vec<String>) {
        match &row.kind {
            ConfiguratorKind::Blank => {
                let line = self.line(row, "__configurator__");
                line.add_child(&self.label(row));
                holder.add_child(&line);
            }
            ConfiguratorKind::Header { top_margin } => {
                let line = self.line(row, "__configurator_header__");
                line.layout().margin_top(*top_margin as f32);
                line.add_child(&self.label(row));
                holder.add_child(&line);
            }
            ConfiguratorKind::Group(group) => self.add_group(holder, row, group, path),
            ConfiguratorKind::Value(value) => {
                let line = self.line(row, "__configurator__");
                if !row.name.is_empty() {
                    line.add_child(&self.label(row));
                }
                let own = self.own.get().map(|own| own.downgrade());
                let (edited, target) = (row.clone(), value.clone());
                let edit = Rc::new(move |next: Value| {
                    let is_edited = target.edit(next).is_some();
                    let own = own.as_ref().and_then(|own| own.upgrade());
                    let inspector = own.as_ref().and_then(UIElement::widget::<Self>);
                    if let Some(inspector) = inspector.filter(|_| is_edited) {
                        inspector.after_edit(&edited);
                    }
                    is_edited
                });
                let make = Rc::clone(&self.make_editor.borrow());
                let editor = make(&self.kit, value, edit);
                editor.layout().flex(Some(2.0));
                line.add_child(&editor);
                holder.add_child(&line);
                let children = value.children();
                if !children.is_empty() {
                    self.add_rows(&self.inner(holder), &children, path);
                }
            }
        }
    }

    fn add_group(
        &self,
        holder: &UIElement,
        row: &Configurator,
        group: &ConfiguratorGroup,
        path: &mut Vec<String>,
    ) {
        let is_folded = group.can_collapse && {
            let folded = self.folded.borrow();
            folded.get(path).copied().unwrap_or(group.collapse)
        };
        let line = self.line(row, "__configurator_group__");
        let arrow = self.kit.element(Plain);
        arrow.layout().width(7.0).height(7.0);
        if group.can_collapse {
            let look = if is_folded {
                skin::RIGHT_S_WHITE
            } else {
                skin::DOWN_S_WHITE
            };
            arrow.style().set_background(texture(look));
        }
        line.add_child(&arrow);
        line.add_child(&self.label(row));
        for toggle in &group.toggles {
            let switch = self.kit.element(Switch::new(&self.kit));
            if let (Some(widget), Some(own)) = (switch.widget::<Switch>(), self.own.get()) {
                widget.set_value(toggle.get() == Value::Bool(true), false);
                let (own, toggle, row) = (own.downgrade(), toggle.clone(), row.clone());
                widget.on_change(move |is_on| {
                    let own = own.upgrade();
                    let inspector = own.as_ref().and_then(UIElement::widget::<Self>);
                    if toggle.edit(Value::Bool(*is_on)).is_some()
                        && let Some(inspector) = inspector
                    {
                        inspector.after_edit(&row);
                    }
                });
            }
            // The switch is for itself, and does not fold.
            switch.on(EventKind::MouseDown, |event| event.stop_propagation());
            line.add_child(&switch);
        }
        if let Some(own) = self.own.get().filter(|_| group.can_collapse) {
            let path = path.clone();
            line.on(
                EventKind::MouseDown,
                method(&own, move |own: &Self, event| {
                    if event.button == 0 {
                        own.folded.borrow_mut().insert(path.clone(), !is_folded);
                        own.refresh();
                    }
                }),
            );
        }
        holder.add_child(&line);
        if !is_folded {
            self.add_rows(&self.inner(holder), &group.configurators, path);
        }
    }

    fn after_edit(&self, row: &Configurator) {
        let listener = self.on_edit.borrow().clone();
        if let Some(listener) = listener {
            listener(row);
        }
        let name = if row.name.is_empty() {
            let inspected = self.inspected();
            inspected.map_or_else(String::new, |object| object.configurable_name())
        } else {
            row.name.clone()
        };
        self.record(&name, Self::refresh, Self::refresh);
        // Not from under what is being typed or dragged in: the next tick looks again.
        self.is_stale.set(true);
    }

    /// Whether the user is in the middle of something in here.
    fn is_busy(&self) -> bool {
        let ui = self.own.get().and_then(|own| own.ui());
        let is_mine = |element: &UIElement| self.scroller.is_ancestor_of(element);
        ui.is_some_and(|ui| {
            let drag = ui.drag().and_then(|drag| drag.source);
            drag.as_ref().is_some_and(is_mine)
                || ui
                    .focused()
                    .is_some_and(|focused| is_mine(&focused) && focused.as_widget().is_text_input())
        })
    }
}

impl Widget for Inspector {
    fn element_name(&self) -> &str {
        "inspector"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_child(&self.scroller);
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| {
                if own.is_stale.get() && !own.is_busy() {
                    own.refresh();
                }
            }),
        );
    }
}

/// An element for a `W` that shows a value and hands on what the user makes of it.
fn bound<W: Bindable>(
    kit: &Toolkit,
    widget: W,
    set_up: impl FnOnce(&W),
    edit: impl Fn(&W::Value) + 'static,
) -> UIElement {
    let element = kit.element(widget);
    if let Some(widget) = element.widget::<W>() {
        set_up(widget);
        widget.on_change(edit);
    }
    element
}

/// The element for a value, by what its [`Editor`] asks for.
///
/// A switch, a field for text, numbers and ids, an area for lines, a [`ColorSelector`], and a [`Selector`]
/// for what is picked or searched for. Everything else — a texture, a list, an item, a vector whose parts
/// have rows of their own — is written as what it is, in a [`TagField`].
pub fn default_editor(
    kit: &Toolkit,
    value: &ValueConfigurator,
    edit: Rc<dyn Fn(Value) -> bool>,
) -> UIElement {
    let now = value.value();
    let text = |now: &Value| match now {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    match &value.editor {
        Editor::Toggle => bound(
            kit,
            Switch::new(kit),
            |switch| switch.set_value(now == Value::Bool(true), false),
            move |is_on| {
                edit(Value::Bool(*is_on));
            },
        ),
        Editor::Number(number) => bound(
            kit,
            TextField::new(kit),
            |field| {
                field.set_mode(FieldMode::Number(*number));
                field.set_value(text(&now), false);
            },
            move |text| {
                let whole = text.parse::<i64>().map(Value::from);
                if let Ok(number) = whole.or_else(|_| text.parse::<f64>().map(Value::from)) {
                    edit(number);
                }
            },
        ),
        Editor::Text | Editor::Id(_) => bound(
            kit,
            TextField::new(kit),
            |field| {
                if matches!(value.editor, Editor::Id(_)) {
                    field.set_mode(FieldMode::Id);
                }
                field.set_value(text(&now), false);
            },
            move |text| {
                edit(Value::from(text.as_str()));
            },
        ),
        Editor::TextArea => {
            let lines = now.as_array().into_iter().flatten().map(text).collect();
            let element = bound(
                kit,
                TextArea::new(kit),
                |area| area.set_value(lines, false),
                move |lines| {
                    edit(Value::from(lines.clone()));
                },
            );
            element.layout().height(50.0);
            element
        }
        Editor::Color => bound(
            kit,
            ColorSelector::new(kit),
            |selector| selector.set_value(now.as_i64().unwrap_or(-1) as i32, false),
            move |color| {
                edit(Value::from(*color));
            },
        ),
        Editor::Selector { candidates, .. } => bound(
            kit,
            Selector::new(kit),
            |selector| {
                selector.set_candidates(candidates.iter().cloned());
                selector.set_value(now, false);
            },
            move |picked| {
                edit(picked.clone());
            },
        ),
        Editor::Search(search) => bound(
            kit,
            Selector::search(kit),
            |selector| {
                selector.set_search(search.clone());
                selector.set_value(now, false);
            },
            move |picked| {
                edit(picked.clone());
            },
        ),
        _ => {
            let editor = value.editor.clone();
            bound(
                kit,
                TagField::new(kit),
                |field| {
                    field.set_validator(move |tag| editor.accept(tag).is_some());
                    field.set_value(now, false);
                },
                move |tag| {
                    edit(tag.clone());
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::fixture::{Bench, click, of};
    use super::super::text::TextElement;
    use super::*;
    use crate::configurator::core::{Binding, NumberEditor, NumberType};
    use crate::gui::ui::widget::ModularUI;

    /// Something with a name, a number that brings another row when it is large, and a group.
    #[derive(Clone)]
    struct Lamp(Rc<RefCell<Value>>);

    impl Lamp {
        fn new() -> Self {
            let state = json!({ "name": "lamp", "level": 1, "on": false, "deep": { "x": [1] } });
            Self(Rc::new(RefCell::new(state)))
        }

        fn row(&self, name: &str, pointer: &'static str, editor: Editor) -> Configurator {
            let (read, write) = (Rc::clone(&self.0), Rc::clone(&self.0));
            let binding = Binding::new(
                move || read.borrow().pointer(pointer).cloned().unwrap_or_default(),
                move |value| *write.borrow_mut().pointer_mut(pointer).unwrap() = value,
            );
            let value = ValueConfigurator {
                editor,
                binding,
                default: Value::Null,
                force_update: true,
                children: None,
            };
            Configurator::new(name, ConfiguratorKind::Value(value))
        }

        fn at(&self, pointer: &str) -> Value {
            self.0.borrow().pointer(pointer).unwrap().clone()
        }
    }

    impl IConfigurable for Lamp {
        fn build_configurator(&self, father: &mut ConfiguratorGroup) {
            let number = NumberEditor::new(NumberType::Integer, None);
            father.add(self.row("name", "/name", Editor::Text));
            father.add(self.row("level", "/level", Editor::Number(number)));
            if self.at("/level").as_i64() > Some(10) {
                father.add(Configurator::new("bright", ConfiguratorKind::Blank));
            }
            let mut deep = ConfiguratorGroup::default();
            deep.add(self.row("on", "/on", Editor::Toggle));
            deep.add(self.row("x", "/deep/x", Editor::Row));
            father.add(Configurator::new("deep", ConfiguratorKind::Group(deep)));
        }

        fn create_history_recorder(&self) -> Option<ConfigurableHistory> {
            let state = Rc::clone(&self.0);
            Some(Rc::new(move || RecordAction::of(&state)))
        }

        fn configurable_name(&self) -> String {
            "Lamp".to_owned()
        }
    }

    fn inspector(bench: &Bench) -> (UIElement, ModularUI) {
        let element = bench.load(r#"<inspector style="width: 200; height: 200"/>"#);
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        root.add_child(&element);
        (element.clone(), bench.kit.run(&root, 200, 200, ""))
    }

    /// The labels of the rows.
    fn labels(element: &UIElement) -> Vec<String> {
        let mut rows = element.flatten();
        rows.retain(|row| {
            let classes = ["__configurator__", "__configurator_group__"];
            classes.iter().any(|class| row.has_class(class))
        });
        let label = |row: &UIElement| {
            let label = row.children().into_iter().find_map(|part| {
                let text = part.widget::<TextElement>()?.value();
                Some(text.0[0].content.clone())
            });
            label.unwrap_or_default()
        };
        rows.iter().map(label).collect()
    }

    fn part<W: Widget>(element: &UIElement, index: usize) -> UIElement {
        let parts = element.flatten().into_iter();
        let mut parts = parts.filter(|part| part.widget::<W>().is_some());
        parts.nth(index).unwrap()
    }

    fn unfold(element: &UIElement, ui: &ModularUI) {
        let group = element.select(".__configurator_group__").remove(0);
        let at = group.position() + group.size() / 2.0;
        click(ui, at.x, at.y);
    }

    #[test]
    fn an_object_is_edited_in_its_rows() {
        let bench = Bench::new();
        let (element, ui) = inspector(&bench);
        let (own, lamp) = (of::<Inspector>(&element), Lamp::new());
        let edited: Rc<RefCell<Vec<String>>> = Rc::default();
        let log = Rc::clone(&edited);
        own.on_edit(move |row| log.borrow_mut().push(row.name.clone()));
        own.inspect(Rc::new(lamp.clone()));
        ui.settle();
        assert_eq!(labels(&element), ["name", "level", "deep"]);
        unfold(&element, &ui);
        assert_eq!(labels(&element), ["name", "level", "deep", "on", "x"]);

        let set = |index, text: &str| {
            let field = part::<TextField>(&element, index);
            field.focus();
            of::<TextField>(&field).select(0, 99).insert(text);
            field
        };
        set(0, "lantern");
        assert_eq!(lamp.at("/name"), "lantern");
        let field = set(1, "12");
        ui.tick();
        assert_eq!(
            part::<TextField>(&element, 1),
            field,
            "it is still typed into"
        );
        ui.request_focus(None);
        ui.tick();
        let rows = ["name", "level", "bright", "deep", "on", "x"];
        assert_eq!(labels(&element), rows, "and what was unfolded stays so");
        assert_eq!(lamp.at("/level"), 12);
        set(1, "nothing");
        assert_eq!(lamp.at("/level"), 12);

        ui.settle();
        let switch = part::<Switch>(&element, 0);
        let at = switch.position() + switch.size() / 2.0;
        click(&ui, at.x, at.y);
        assert_eq!(lamp.at("/on"), true);
        let tag = part::<TagField>(&element, 0);
        of::<TagField>(&tag).set_value(json!([1, 2]), true);
        assert_eq!(lamp.at("/deep/x"), json!([1, 2]));
        assert_eq!(edited.take(), ["name", "level", "on", "x"]);
    }

    #[test]
    fn every_state_is_told_to_the_history() {
        let bench = Bench::new();
        let (element, ui) = inspector(&bench);
        let (own, lamp) = (of::<Inspector>(&element), Lamp::new());
        let states: Rc<RefCell<Vec<(String, RecordAction)>>> = Rc::default();
        let log = Rc::clone(&states);
        own.on_record(move |name, action| log.borrow_mut().push((name.to_owned(), action)));
        own.inspect(Rc::new(lamp.clone()));
        ui.settle();
        let field = part::<TextField>(&element, 1);
        field.focus();
        of::<TextField>(&field).select(0, 9).insert("50");
        let names: Vec<_> = states
            .borrow()
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        assert_eq!(names, ["editor.inspector.history", "level"]);
        assert_eq!(lamp.at("/level"), 50);
        // Back to how it was opened, which the rows show at once.
        let first = states.borrow()[0].1.clone();
        assert!(first.execute());
        assert_eq!(lamp.at("/level"), 1);
        let field = part::<TextField>(&element, 1);
        assert_eq!(of::<TextField>(&field).raw_text(), "1");
        assert_eq!(states.borrow().len(), 2, "that is no edit");

        // To before that, and forth again, whatever was shown since.
        own.inspect(Rc::new(bench.load("<text-field/>")));
        assert!(first.undo());
        assert!(own.inspected().is_none() && labels(&element).is_empty());
        assert!(first.execute());
        assert_eq!(labels(&element), ["name", "level", "deep"]);
    }

    #[test]
    fn whoever_was_shown_hears_when_that_is_over() {
        let bench = Bench::new();
        let (element, ui) = inspector(&bench);
        let own = of::<Inspector>(&element);
        let closed = Rc::new(Cell::new(0));
        let count = Rc::clone(&closed);
        own.inspect_until(Rc::new(Lamp::new()), move || count.set(count.get() + 1));
        assert!(own.inspected().is_some());
        ui.settle();
        unfold(&element, &ui);
        own.inspect(Rc::new(Lamp::new()));
        assert_eq!(
            (closed.get(), labels(&element).len()),
            (1, 5),
            "it stays unfolded"
        );
        own.clear();
        own.clear();
        ui.settle();
        assert_eq!((closed.get(), labels(&element).len()), (1, 0));
        assert!(own.inspected().is_none());

        // An element is something to inspect, too, with every kind of row there is.
        own.inspect(Rc::new(bench.load("<text-field/>")));
        ui.settle();
        ui.tick();
        assert!(labels(&element).len() > 5);
    }

    #[test]
    fn another_package_can_bring_its_own_widgets() {
        let bench = Bench::new();
        let (element, _ui) = inspector(&bench);
        let own = of::<Inspector>(&element);
        own.inspect(Rc::new(Lamp::new()));
        own.set_editor(Rc::new(|kit, value, edit| match &value.editor {
            Editor::Text => {
                let own = kit.element(Plain);
                own.add_class("mine");
                edit(json!("changed"));
                own
            }
            _ => default_editor(kit, value, edit),
        }));
        assert_eq!(element.select(".mine").len(), 1);
        assert!(own.is_stale.get());
    }
}
