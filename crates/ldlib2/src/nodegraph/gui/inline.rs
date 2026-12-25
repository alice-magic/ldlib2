//! `startInlineRename` and the editors on the nodes — widgets that are on the canvas for as long as
//! somebody types.
//!
//! `NodeTitleElement`, `PlacematElement` and `BlackboardElement` each have the same sixty lines for a
//! name: hide the label, put a field there, commit when it loses the focus or on enter, give up on
//! escape, and a boolean in an array so that only one of those happens. The values on a node have an
//! editor each, all the time. Here it is one thing, an *editor over something*, that is made when it is
//! asked for: [`rename`] and [`edit_value`] answer [`Request::Rename`](super::canvas::Request::Rename)
//! and [`Request::EditValue`](super::canvas::Request::EditValue).
//!
//! It is a child of the canvas, and follows what it is over when that moves or is zoomed. It writes
//! once, when it closes, so typing a name is one step to undo.
//!
//! **Deviations.** A name of nothing but blanks is not taken from any of them. Java only refuses that
//! in the blackboard.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use serde_json::Value;
use taffy::Position;
use uuid::Uuid;

use super::area::Area;
use super::canvas::GraphView;
use super::command::Command;
use super::inspect::{ElementInspector, name_of};
use super::link::CanvasLink;
use super::node::{NodePart, ValuePlace};
use super::paper::note_text;
use crate::configurator::core::{Binding, ConfiguratorKind, Editor, ValueConfigurator};
use crate::gui::ui::elements::dialog::Dialog;
use crate::gui::ui::elements::edit::keys;
use crate::gui::ui::elements::inspector::default_editor;
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::text_field::{TagField, TextField};
use crate::gui::ui::elements::{Bindable, Toolkit};
use crate::gui::ui::style::engine::StyleOrigin;
use crate::gui::ui::widget::{EventKind, Plain, UIElement};
use crate::nodegraph::element::Capabilities;
use crate::nodegraph::graph::GraphModel;

/// `minWidth(40)` of the field for a name, and how high any editor is at least.
const LEAST_SIZE: Vec2 = Vec2::new(40.0, 14.0);

/// Where on the canvas something is.
type Place = Rc<dyn Fn(&GraphView, &GraphModel) -> Option<Area>>;

/// Ends an editor once, whichever of the ways to end it comes first: `true` to keep what was typed.
struct Ending {
    is_done: Cell<bool>,
    finish: Box<dyn Fn(bool)>,
}

impl Ending {
    fn run(&self, keeps: bool) {
        if !self.is_done.replace(true) {
            (self.finish)(keeps);
        }
    }
}

/// Makes `editor` end when it loses the focus, on enter, unless that is for `has_lines`, and on escape.
/// Nothing that is done in it is told to what it is in.
fn ends(editor: &UIElement, has_lines: bool, finish: impl Fn(bool) + 'static) {
    let ending = Rc::new(Ending {
        is_done: Cell::new(false),
        finish: Box::new(finish),
    });
    editor.stop_interaction_events();
    // Neither is a command for the canvas that is typed in here: what it would duplicate is behind
    // this.
    editor.on(EventKind::ExecuteCommand, |event| event.stop_propagation());
    let (on_key, on_tick) = (Rc::clone(&ending), Rc::clone(&ending));
    // Before the field has it, which takes enter for itself.
    editor.on_capture(EventKind::KeyDown, move |event| {
        match event.key_code {
            keys::ENTER | keys::KEYPAD_ENTER if !has_lines => on_key.run(true),
            keys::ESCAPE => on_key.run(false),
            _ => return,
        }
        event.stop_propagation();
    });
    // Delete is for the text, and not for what is selected behind it.
    editor.on(EventKind::KeyDown, |event| event.stop_propagation());
    editor.set_enforce_focus(move |event| {
        let own = event.current.clone();
        // The press that is on its way may be on something that takes no focus.
        let over = || own.ui().and_then(|ui| ui.hovered());
        let to = event.related.clone().or_else(over);
        if !to.is_some_and(|to| is_opened_by(&own, &to)) {
            ending.run(true);
        }
    });
    // A list that closes hands the focus to nobody.
    editor.on(EventKind::Tick, move |event| {
        let own = &event.current;
        let focused = own.ui().and_then(|ui| ui.focused());
        let is_in =
            |element: UIElement| own.is_ancestor_of(&element) || is_opened_by(own, &element);
        let has_list = |part: &UIElement| part.widget::<Selector>().is_some_and(Selector::is_open);
        if !focused.is_some_and(is_in) && !own.flatten().iter().any(has_list) {
            on_tick.run(true);
        }
    });
}

/// Whether an element is in a list or a window that something in `editor` opened. Those are in the root
/// of the UI, and not in it.
fn is_opened_by(editor: &UIElement, element: &UIElement) -> bool {
    let in_window = |field: &UIElement| {
        let mut above = element.ancestors();
        field.widget::<TagField>().is_some()
            && above.any(|above| above.widget::<Dialog>().is_some())
    };
    let parts = editor.flatten();
    parts.iter().any(|part| match part.widget::<Selector>() {
        Some(selector) => selector.dialog.is_ancestor_of(element),
        None => in_window(part),
    })
}

/// A field with a name in it. `commit` is given the new one, if there is one, and `close` is called in
/// any case.
pub(super) fn name_field(
    kit: &Toolkit,
    name: &str,
    commit: impl Fn(String) + 'static,
    close: impl Fn(&UIElement) + 'static,
) -> UIElement {
    let field = kit.element(TextField::new(kit));
    field.add_class("__inline-rename__");
    if let Some(widget) = field.widget::<TextField>() {
        widget.set_value(name.to_owned(), false);
    }
    let (before, own) = (name.to_owned(), field.downgrade());
    ends(&field, false, move |keeps| {
        let Some(field) = own.upgrade() else {
            return;
        };
        let name = field.widget::<TextField>().map(TextField::raw_text);
        close(&field);
        if let Some(name) = name
            && keeps
            && !name.trim().is_empty()
            && name != before
        {
            commit(name);
        }
    });
    field
}

/// Puts an editor over a place on the canvas, and gives it the focus. False when that is nowhere.
fn put(link: &CanvasLink, editor: &UIElement, grows: bool, place: Place) -> bool {
    let follow = move |link: &CanvasLink, editor: &UIElement, place: &Place| {
        let place = Rc::clone(place);
        let Some(area) = link.place(move |view, graph| place(view, graph)) else {
            return false;
        };
        let size = area.size().max(LEAST_SIZE);
        let layout = editor.layout().at(StyleOrigin::Important);
        layout.left(area.min.x).top(area.min.y).width(size.x);
        if grows {
            layout.min_height(size.y);
        } else {
            layout.height(size.y);
        }
        true
    };
    let layout = editor.layout().at(StyleOrigin::Important);
    layout.position_type(Position::Absolute);
    let canvas = link.canvas();
    if !follow(link, editor, &place) || !canvas.is_some_and(|canvas| canvas.add_child(editor)) {
        return false;
    }
    let link = link.clone();
    editor.on(EventKind::Tick, move |event| {
        // What it is about was deleted, or is not in view of anybody any more.
        if !follow(&link, &event.current, &place) {
            event.current.remove_self();
        }
    });
    editor.focus();
    true
}

/// `startInlineRename` — lets the user type another name for an element, where it is written now.
/// `None`, and nothing happens, for one that cannot be renamed, is not on the canvas, or in a graph
/// that is read only.
pub fn rename(kit: &Toolkit, canvas: &UIElement, uid: Uuid) -> Option<UIElement> {
    let link = CanvasLink::new(canvas)?;
    let name = link
        .with(|view, graph| {
            let capabilities = graph.capabilities(uid);
            let can = capabilities.has(Capabilities::RENAMABLE) && !view.read_only;
            can.then(|| name_of(graph, uid)).flatten()
        })
        .flatten()?;
    let target = link.clone();
    let field = name_field(
        kit,
        &name,
        move |name| {
            target.dispatch(Command::Rename { element: uid, name });
        },
        |field| {
            field.remove_self();
        },
    );
    let place: Place = Rc::new(move |view, graph| title_area(view, graph, uid));
    put(&link, &field, false, place).then_some(field)
}

/// Where the name of a node or a placemat is written.
fn title_area(view: &GraphView, graph: &GraphModel, uid: Uuid) -> Option<Area> {
    let scene = view.scene(graph);
    if graph.node(uid).is_none() {
        return scene.placemat_title(uid);
    }
    let corner = scene.area(uid)?.min;
    let bar = view.layout(uid).map(|layout| layout.title.moved(corner));
    bar.or_else(|| scene.area(uid))
}

/// Where a value is shown.
fn value_area(view: &GraphView, graph: &GraphModel, place: &ValuePlace) -> Option<Area> {
    let uid = place.element();
    let area = view.scene(graph).area(uid)?;
    if let ValuePlace::Note(_) = place {
        return Some(note_text(area.size()).moved(area.min));
    }
    let wanted = NodePart::Value(place.clone());
    let mut parts = view.layout(uid)?.parts.iter();
    let (_, part) = parts.find(|(part, _)| *part == wanted)?;
    Some(part.moved(area.min))
}

/// `PortConstantEditorElement.buildConstantEditor` and its likes — lets the user edit a value where it
/// is, with the editor an inspector would have for it. `None` when it is not on the canvas, or cannot
/// be edited.
pub fn edit_value(kit: &Toolkit, canvas: &UIElement, place: &ValuePlace) -> Option<UIElement> {
    let link = CanvasLink::new(canvas).filter(|link| link.can_edit(place.element()))?;
    let row = match place {
        ValuePlace::Note(_) => note_row(&link, place)?,
        _ => match ElementInspector::value_row(&link, place)?.kind {
            ConfiguratorKind::Value(value) => value,
            _ => return None,
        },
    };
    // Around it, for an editor may be of several parts that hand the focus to each other.
    let holder = kit.element(Plain);
    holder.add_class("__inline-value__");
    // Kept until it closes, so that a word is not a step for each of its letters.
    let pending: Rc<RefCell<Option<Value>>> = Rc::default();
    let is_closed = Rc::new(Cell::new(false));
    let (slot, late, target) = (Rc::clone(&pending), Rc::clone(&is_closed), row.clone());
    let editor = default_editor(
        kit,
        &row,
        Rc::new(move |value| {
            // A window it opened may outlive it, and what is confirmed in there counts.
            if late.get() {
                return target.edit(value).is_some();
            }
            let value = target.editor.accept(&value);
            let is_accepted = value.is_some();
            if is_accepted {
                slot.replace(value);
            }
            is_accepted
        }),
    );
    let has_lines = matches!(row.editor, Editor::TextArea);
    editor.layout().flex(Some(1.0));
    holder.add_child(&editor);
    let own = holder.downgrade();
    ends(&holder, has_lines, move |keeps| {
        is_closed.set(true);
        if let Some(holder) = own.upgrade() {
            holder.remove_self();
        }
        if let Some(value) = pending.take().filter(|_| keeps) {
            row.edit(value);
        }
    });
    let over = place.clone();
    let place: Place = Rc::new(move |view, graph| value_area(view, graph, &over));
    if !put(&link, &holder, true, place) {
        return None;
    }
    editor.focus();
    Some(holder)
}

/// `textArea` of a note.
fn note_row(link: &CanvasLink, place: &ValuePlace) -> Option<ValueConfigurator> {
    link.with(|_, graph| place.read(graph)).flatten()?;
    let (source, target) = (link.clone(), link.clone());
    let (from, to) = (place.clone(), place.clone());
    let binding = Binding::new(
        move || {
            let value = source.with(|_, graph| from.read(graph)).flatten();
            value.unwrap_or(Value::Null)
        },
        move |value| {
            target.attempt(|view, graph| view.write_value(graph, &to, &value));
        },
    );
    Some(ValueConfigurator {
        editor: Editor::TextArea,
        binding,
        default: Value::Array(Vec::new()),
        force_update: false,
        children: None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::canvas::Request;
    use super::super::element::GraphCanvas;
    use super::super::fixture::{Desk, TestGraph, input, middle, node, rich_graph};
    use super::*;
    use crate::configurator::core::{ConfigSelector, Configurable};
    use crate::gui::ui::elements::text::TextElement;
    use crate::gui::ui::elements::text_area::TextArea;
    use crate::nodegraph::{Node, NodeType, PortDefinitionContext, TypeHandle};

    /// A desk with a placemat, and a canvas that opens whatever it asks for.
    fn desk() -> (Desk, Uuid, Uuid) {
        let mut graph = rich_graph();
        let add = node(&mut graph, "Add", 0.0, 0.0);
        let mat = graph.create_placemat("Mat", Vec2::new(0.0, 200.0), Vec2::new(200.0, 100.0));
        let desk = Desk::new(graph);
        let (kit, canvas) = (desk.kit.clone(), desk.canvas.downgrade());
        let own = desk.canvas.widget::<GraphCanvas>().unwrap();
        own.on_request(move |request| {
            let canvas = canvas.upgrade().unwrap();
            match request {
                Request::Rename(uid) => drop(rename(&kit, &canvas, *uid)),
                Request::EditValue(place) => drop(edit_value(&kit, &canvas, place)),
                other => panic!("{other:?}"),
            }
        });
        (desk, add, mat)
    }

    fn name(desk: &Desk, uid: Uuid) -> String {
        desk.with(|_, graph| name_of(graph, uid)).unwrap()
    }

    fn open(desk: &Desk) -> Option<UIElement> {
        desk.canvas.children().into_iter().next()
    }

    #[test]
    fn a_name_is_typed_where_it_is() {
        let (desk, _, mat) = desk();
        let title = Vec2::new(100.0, 215.0);
        desk.click(title);
        desk.click(title);
        let field = open(&desk).unwrap();
        assert!(field.is_focused());
        assert_eq!(
            (field.position(), field.size()),
            (Vec2::new(0.0, 200.0), Vec2::new(200.0, 29.0))
        );
        // Delete is about the text, and the placemat is still there.
        desk.key(keys::DELETE);
        desk.write("ter");
        assert_eq!(name(&desk, mat), "Mat", "not before it is done");
        desk.key(keys::ENTER);
        assert_eq!(name(&desk, mat), "Matter");
        assert!(open(&desk).is_none());
        assert!(
            desk.ui.dispatch_command("undo") || {
                desk.canvas.focus();
                desk.ui.dispatch_command("undo")
            }
        );
        assert_eq!(name(&desk, mat), "Mat", "one step for all of it");
    }

    #[test]
    fn escape_gives_up_and_leaving_keeps_it() {
        let (desk, add, mat) = desk();
        let start = || rename(&desk.kit, &desk.canvas, mat).unwrap();
        start();
        desk.write("x");
        desk.key(keys::ESCAPE);
        assert_eq!(
            (name(&desk, mat).as_str(), open(&desk).is_none()),
            ("Mat", true)
        );
        start();
        desk.write("x");
        desk.click(Vec2::new(500.0, 350.0));
        assert_eq!(
            (name(&desk, mat).as_str(), open(&desk).is_none()),
            ("Matx", true)
        );
        // A blank one is none.
        let field = start();
        field
            .widget::<TextField>()
            .unwrap()
            .set_value("  ".into(), false);
        desk.key(keys::ENTER);
        assert_eq!(name(&desk, mat), "Matx");

        assert!(
            rename(&desk.kit, &desk.canvas, add).is_none(),
            "its class names it"
        );
        assert!(
            rename(&desk.kit, &desk.root, mat).is_none(),
            "that is no canvas"
        );
        desk.with(|view, _| view.read_only = true);
        assert!(rename(&desk.kit, &desk.canvas, mat).is_none());
    }

    #[test]
    fn an_editor_follows_what_it_is_over_and_goes_with_it() {
        let (desk, _, mat) = desk();
        let field = rename(&desk.kit, &desk.canvas, mat).unwrap();
        desk.with(|view, _| view.viewport.set_offset(Vec2::new(-50.0, 0.0)));
        desk.tick();
        assert_eq!(field.position(), Vec2::new(50.0, 200.0));
        desk.with(|_, graph| graph.delete_elements(&[mat]));
        desk.tick();
        assert!(open(&desk).is_none());
    }

    #[test]
    fn a_value_is_edited_on_the_node() {
        let (desk, add, _) = desk();
        let port = input(add, "a");
        let value = || desk.with(|_, graph| graph.port_value(&port));
        // The field of the first input, from 23 to 78 in its row.
        desk.click(Vec2::new(50.0, 26.0));
        let holder = open(&desk).unwrap();
        assert_eq!(holder.position().x, 23.0);
        let field = holder.children().remove(0);
        assert!(field.is_focused());
        field
            .widget::<TextField>()
            .unwrap()
            .set_value("12.5".into(), true);
        assert_eq!(value(), Some(json!(0.0)));
        desk.key(keys::ENTER);
        assert_eq!((value(), open(&desk).is_none()), (Some(json!(12.5)), true));
        assert_eq!(
            desk.with(|view, _| view.history().undo_name().map(str::to_owned))
                .as_deref(),
            Some("a")
        );

        desk.click(Vec2::new(50.0, 26.0));
        let field = open(&desk).unwrap().children().remove(0);
        field
            .widget::<TextField>()
            .unwrap()
            .set_value("99".into(), true);
        desk.key(keys::ESCAPE);
        assert_eq!(value(), Some(json!(12.5)));
        let nowhere = ValuePlace::Port(input(add, "none"));
        assert!(edit_value(&desk.kit, &desk.canvas, &nowhere).is_none());
    }

    /// A node whose input is one of three.
    struct Pick;

    impl Node for Pick {
        fn display_name(&self) -> String {
            "Pick".into()
        }

        fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
            let selector = ConfigSelector {
                candidates: ["one", "two", "three"].map(Value::from).to_vec(),
                ..ConfigSelector::default()
            };
            let port = context.add_input_port("mode", TypeHandle::STRING);
            port.with_configurable(Configurable {
                selector: Some(selector),
                ..Configurable::default()
            });
        }
    }

    #[test]
    fn one_of_several_is_picked_from_a_list_that_is_not_in_the_editor() {
        let kind = TestGraph::default().and([NodeType::new("Pick", Pick)]);
        let mut graph = kind.model();
        let pick = node(&mut graph, "Pick", 0.0, 0.0);
        let port = input(pick, "mode");
        let desk = Desk::new(graph);
        let value = || desk.with(|_, graph| graph.port_value(&port));
        let place = ValuePlace::Port(port.clone());
        let start = || {
            let holder = edit_value(&desk.kit, &desk.canvas, &place).unwrap();
            desk.tick();
            let list = holder.children().remove(0);
            desk.click(middle(&list));
            assert!(list.widget::<Selector>().unwrap().is_open());
            assert!(holder.parent().is_some(), "though the focus is in the list");
            list
        };
        let list = start();
        let dialog = list.widget::<Selector>().unwrap().dialog.clone();
        let mut rows = dialog.flatten().into_iter().filter(|element| {
            let text = element.widget::<TextElement>().map(Bindable::value);
            text.is_some_and(|text| text.0[0].content == "two")
        });
        desk.click(middle(&rows.next().unwrap()));
        assert_eq!(value(), Some(json!("two")));
        assert!(open(&desk).is_none() && dialog.parent().is_none());

        // Another click beside it all, and both are gone.
        start();
        desk.click(Vec2::new(500.0, 350.0));
        assert!(open(&desk).is_none());
        assert_eq!(value(), Some(json!("two")));
    }

    #[test]
    fn a_command_is_for_what_is_typed_into_and_not_for_the_canvas() {
        let (desk, add, mat) = desk();
        desk.with(|view, graph| view.select(graph, [add]));
        rename(&desk.kit, &desk.canvas, mat).unwrap();
        for command in ["duplicate", "undo", "cut", "select-all"] {
            desk.ui.dispatch_command(command);
        }
        desk.with(|view, graph| {
            assert_eq!(graph.nodes().count(), 1);
            assert_eq!(view.selection(), [add]);
        });
    }

    #[test]
    fn a_note_is_written_in_lines() {
        let (desk, ..) = desk();
        let note = desk.with(|_, graph| graph.create_sticky_note(Vec2::new(300.0, 100.0)));
        desk.tick();
        desk.click(Vec2::new(350.0, 160.0));
        let holder = open(&desk).unwrap();
        assert_eq!(holder.position(), Vec2::new(300.0, 114.0));
        desk.write("one");
        desk.key(keys::ENTER);
        assert!(open(&desk).is_some(), "enter is another line");
        desk.write("two");
        let area = holder.children().remove(0);
        assert_eq!(
            area.widget::<TextArea>().unwrap().raw_lines(),
            ["one", "two"]
        );
        desk.click(middle(&desk.root) + Vec2::new(100.0, 150.0));
        let content = desk.with(|_, graph| ValuePlace::Note(note).read(graph));
        assert_eq!(content, Some(json!(["one", "two"])));
    }
}
