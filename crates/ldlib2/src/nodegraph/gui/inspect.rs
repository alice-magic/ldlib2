//! `gui/util/`, `NodeOptionsInspector` and every `onSelectionInspect` — what can be set about an
//! element, as rows.
//!
//! In Java each element puts its own together: `RenameColorConfigurableHelper` for all, the options for
//! a node, `VariableDeclarationConfigurableHelper` for a variable and for a node that stands for one.
//! Here it is one [`ElementInspector`], and [what may be done](Capabilities) to an element decides what
//! it has. It is an [`IConfigurable`], so any [`Inspector`] shows it, and each value in it is a
//! [`Binding`] and is edited by the accessor for its type, as in the rest of the crate.
//!
//! `NodeColors`, the third class of the package, is `node_color` in [`draw`](super::draw).
//!
//! # An edit is a command
//!
//! In Java a name and a colour go through the commands, and everything else is written into the node,
//! with `setActive(false)` to keep it from a graph that is read only, and a history of its own that is
//! commented out. Here every row goes through the [view](super::canvas::GraphView::edit). It is undone
//! like anything else, and refused where nothing may be changed. What is typed counts once it is left,
//! or a word would be as many steps as it has letters.
//!
//! # `NodeOptionsInspector`
//!
//! The rows on the node itself are in [`node`](super::node), and [`InspectorLink`] is what is left of
//! `OptionFieldInfo`: the inspector looks whether the rows are still those it shows, for an option may
//! bring others.
//!
//! # Deviations
//!
//! - Resetting a colour is a switch below it, and only there when there is something to reset. A row
//!   that is a button is not among the [`Editor`]s.
//! - An option the node has no accessor for is left out, and not an empty row.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};
use uuid::Uuid;

use super::canvas::GraphView;
use super::command::{Command, CommandError};
use super::link::CanvasLink;
use super::node::ValuePlace;
use crate::configurator::accessors::{IConfiguratorAccessor, ValueAccessor};
use crate::configurator::core::{
    Binding, ConfigNumber, ConfigSearch, Configurable, Configurator, ConfiguratorGroup,
    ConfiguratorKind, Editor, IConfigurable, NumberEditor, NumberType, ValueConfigurator,
};
use crate::gui::ui::elements::edit::keys;
use crate::gui::ui::elements::inspector::{Inspector, default_editor};
use crate::gui::ui::elements::{Bindable, Toolkit};
use crate::gui::ui::widget::{EventKind, UIElement, WeakUIElement};
use crate::nodegraph::element::Capabilities;
use crate::nodegraph::graph::{ElementRef, GraphModel, value_row};
use crate::nodegraph::node::NodeKind;
use crate::nodegraph::types::TypeHandle;
use crate::nodegraph::variable::{ModifierFlags, VariableKind};
use crate::syncdata::Subscription;
use crate::utils::search::ResultSink;

/// `setRange(0, 2000)` of the least width of a node.
const MOST_WIDTH: f64 = 2000.0;

impl ValuePlace {
    /// `getValue`. `None` when there is no such place, or it holds nothing.
    pub fn read(&self, graph: &GraphModel) -> Option<Value> {
        match self {
            Self::Port(port) => graph.port_value(port),
            Self::Constant(node) => match &graph.node(*node)?.kind {
                NodeKind::Constant(constant) => Some(constant.value.clone()),
                _ => None,
            },
            Self::Variable(uid) => {
                let initial = graph.variable(*uid)?.initialization.as_ref()?;
                Some(initial.value.clone())
            }
            Self::Note(uid) => match graph.element(*uid)? {
                ElementRef::StickyNote(note) => Some(lines_of(&note.content)),
                _ => None,
            },
        }
    }

    /// `trySetValue`. False when it cannot hold that.
    fn write(&self, graph: &mut GraphModel, value: &Value) -> bool {
        match self {
            Self::Port(port) => graph.set_port_value(port, value),
            Self::Constant(node) => graph.set_constant_value(*node, value),
            Self::Variable(uid) => graph.set_variable_value(*uid, value),
            Self::Note(uid) => {
                let is_there = matches!(graph.element(*uid), Some(ElementRef::StickyNote(_)));
                let content = text_of(value).filter(|_| is_there);
                let is_text = content.is_some();
                if let Some(content) = content {
                    graph.edit_sticky_note(*uid, |note| note.content = content);
                }
                is_text
            }
        }
    }

    /// The element the value belongs to.
    pub fn element(&self) -> Uuid {
        match self {
            Self::Port(port) => port.node,
            Self::Constant(uid) | Self::Variable(uid) | Self::Note(uid) => *uid,
        }
    }

    /// What the value is called, its type, and what is special about editing it. `None` for one that
    /// has no editor, and for a note, which is no value of the graph's.
    fn describe(&self, graph: &GraphModel) -> Option<(String, TypeHandle, Configurable)> {
        let of_type = |handle: &TypeHandle| {
            let info = graph.graph().types().get(handle);
            info.map(|info| info.configurable.clone())
                .unwrap_or_default()
        };
        let constant = |name: &str, handle: &TypeHandle| {
            let configurable = of_type(handle);
            (name.to_owned(), handle.clone(), configurable)
        };
        match self {
            Self::Port(port) => {
                let port = graph.port(port)?;
                let title = port.title().to_owned();
                Some((title, port.data_type.clone(), port.configurable.clone()?))
            }
            Self::Constant(node) => match &graph.node(*node)?.kind {
                NodeKind::Constant(held) => Some(constant("graph.constant", &held.type_handle)),
                _ => None,
            },
            Self::Variable(uid) => {
                let initial = graph.variable(*uid)?.initialization.as_ref()?;
                Some(constant("graph.default_value", &initial.type_handle))
            }
            Self::Note(_) => None,
        }
    }
}

/// Text as an area for lines has it, and back.
fn lines_of(text: &str) -> Value {
    text.split('\n').collect()
}

fn text_of(value: &Value) -> Option<String> {
    if let Value::Array(lines) = value {
        let lines: Option<Vec<_>> = lines.iter().map(Value::as_str).collect();
        return Some(lines?.join("\n"));
    }
    value.as_str().map(str::to_owned)
}

impl GraphView {
    /// Writes a value into the graph, as one step of undo with the name the value has.
    pub fn write_value(
        &mut self,
        graph: &mut GraphModel,
        place: &ValuePlace,
        value: &Value,
    ) -> Result<(), CommandError> {
        if place.read(graph).as_ref() == Some(value) {
            return Ok(());
        }
        let name = place.describe(graph).map(|(name, ..)| name);
        let name = name.unwrap_or_else(|| "graph.sticky_note".to_owned());
        self.edit(graph, &name, |graph| {
            let is_held = place.write(graph, value);
            is_held.then_some(()).ok_or(CommandError::Refused)
        })
    }
}

/// `IHasName.getName` — what [`GraphModel::rename`] would change. `None` for what has no name.
pub(super) fn name_of(graph: &GraphModel, uid: Uuid) -> Option<String> {
    let name = match graph.element(uid)? {
        ElementRef::Node(node) if node.kind.portal().is_some() => return graph.title(uid),
        ElementRef::Node(node) => &node.settings.name,
        ElementRef::Variable(variable) => &variable.name,
        ElementRef::Portal(portal) => &portal.name,
        ElementRef::Group(group) => &group.name,
        ElementRef::Placemat(mat) => &mat.name,
        _ => return None,
    };
    Some(name.clone())
}

/// `getElementColor`, and whether the user chose it.
pub(in crate::nodegraph) fn color_of(graph: &GraphModel, uid: Uuid) -> Option<(i32, bool)> {
    match graph.element(uid)? {
        ElementRef::Node(node) => {
            let color = node.settings.color;
            Some((color.unwrap_or(0), color.is_some()))
        }
        ElementRef::Placemat(mat) => Some((mat.color(), mat.color.is_some())),
        ElementRef::StickyNote(note) => Some((note.color(), note.color.is_some())),
        _ => None,
    }
}

/// `getSupportedSubgraphVariableKinds`, as modifiers, by what they are called.
fn directions(graph: &GraphModel) -> Vec<(&'static str, ModifierFlags)> {
    let kinds = graph.graph().subgraph_variable_kinds();
    let all = [
        (VariableKind::Input, "input", ModifierFlags::Read),
        (VariableKind::Output, "output", ModifierFlags::Write),
    ];
    let known = all.into_iter().filter(|(kind, ..)| kinds.contains(kind));
    known
        .map(|(_, name, modifiers)| (name, modifiers))
        .collect()
}

const INTERNAL: &str = "graph.variable_type.internal";
const EXTERNAL: &str = "graph.variable_type.external";

/// What can be set about one element. See [the module](self).
#[derive(Clone)]
pub struct ElementInspector {
    /// The canvas the element is on.
    pub link: CanvasLink,
    /// `getModel`.
    pub element: Uuid,
}

/// What an element has rows for, taken from the graph so that that is free again while they are made.
struct Outline {
    can_rename: bool,
    /// The colour can be reset.
    has_own_color: Option<bool>,
    can_resize: bool,
    options: Vec<ValuePlace>,
    variable: Option<Uuid>,
}

impl ElementInspector {
    fn outline(&self) -> Option<Outline> {
        let uid = self.element;
        self.link.with(|_, graph| {
            let capabilities = graph.capabilities(uid);
            let node = graph.node(uid);
            let options = node.into_iter().flat_map(|node| node.options());
            let options = options.filter(|option| option.visibility.show_in_inspector());
            let own = node.map_or(Some(uid), |node| node.kind.declaration());
            Outline {
                can_rename: capabilities.has(Capabilities::RENAMABLE)
                    && name_of(graph, uid).is_some(),
                has_own_color: color_of(graph, uid)
                    .filter(|_| capabilities.has(Capabilities::COLORABLE))
                    .map(|(_, is_own)| is_own),
                can_resize: node.is_some() && capabilities.has(Capabilities::RESIZABLE),
                options: options
                    .map(|option| ValuePlace::Port(option.port.key.clone()))
                    .collect(),
                variable: own.filter(|uid| graph.variable(*uid).is_some()),
            }
        })
    }

    /// A row over something about the graph.
    fn row(
        &self,
        name: &str,
        (editor, default): (Editor, Value),
        get: impl Fn(&GraphModel) -> Option<Value> + 'static,
        set: impl Fn(&GraphModel, Value) -> Option<Command> + 'static,
    ) -> Configurator {
        self.row_over(name, (editor, default), get, move |view, graph, value| {
            let command = set(graph, value).ok_or(CommandError::Refused)?;
            view.dispatch(graph, command).map(drop)
        })
    }

    /// The same, for what is no command.
    fn row_over(
        &self,
        name: &str,
        (editor, default): (Editor, Value),
        get: impl Fn(&GraphModel) -> Option<Value> + 'static,
        set: impl Fn(&mut GraphView, &mut GraphModel, Value) -> Result<(), CommandError> + 'static,
    ) -> Configurator {
        let (source, target) = (self.link.clone(), self.link.clone());
        let binding = Binding::new(
            move || {
                let value = source.with(|_, graph| get(graph)).flatten();
                value.unwrap_or(Value::Null)
            },
            move |value| {
                target.attempt(|view, graph| set(view, graph, value));
            },
        );
        let row = ValueAccessor::widget(default, editor);
        row.create(name, binding, &Configurable::default())
    }

    /// `new StringConfigurator("graph.name", …)`.
    fn name_row(&self, name: &str, uid: Uuid) -> Configurator {
        self.row(
            name,
            (Editor::Text, json!("")),
            move |graph| name_of(graph, uid).map(Value::from),
            move |_, name| {
                let name = name.as_str().filter(|name| !name.trim().is_empty())?;
                let name = name.to_owned();
                Some(Command::Rename { element: uid, name })
            },
        )
    }

    /// `new ColorConfigurator("graph.color", …)`.
    fn color_row(&self) -> Configurator {
        let uid = self.element;
        self.row(
            "graph.color",
            (Editor::Color, json!(-1)),
            move |graph| color_of(graph, uid).map(|(color, _)| json!(color)),
            move |_, color| {
                let color = i32::try_from(color.as_i64()?).ok();
                color.map(|_| Command::SetColor {
                    element: uid,
                    color,
                })
            },
        )
    }

    /// `resetBtn`.
    fn reset_row(&self) -> Configurator {
        let uid = self.element;
        self.row(
            "graph.color.reset",
            (Editor::Toggle, json!(false)),
            move |graph| color_of(graph, uid).map(|(_, is_own)| json!(!is_own)),
            move |_, resets| {
                resets.as_bool().filter(|resets| *resets)?;
                Some(Command::SetColor {
                    element: uid,
                    color: None,
                })
            },
        )
    }

    /// `new NumberConfigurator("graph.min_width", …)`.
    fn width_row(&self) -> Configurator {
        const NAME: &str = "graph.min_width";
        let uid = self.element;
        let limits = ConfigNumber {
            wheel: 1.0,
            ..ConfigNumber::range(0.0, MOST_WIDTH)
        };
        let number = NumberEditor::new(NumberType::Float, Some(&limits));
        self.row_over(
            NAME,
            (Editor::Number(number), json!(0.0)),
            move |graph| graph.node(uid).map(|node| json!(node.min_width())),
            move |view, graph, width| {
                let width = width.as_f64().ok_or(CommandError::Refused)? as f32;
                view.edit(graph, NAME, |graph| {
                    graph.edit_node(uid, |node| node.min_width = width);
                    Ok(())
                })
            },
        )
    }

    /// `portModel.buildConfigurator` and its likes — the row for a value of the graph. `None` without
    /// an accessor for its type.
    pub(super) fn value_row(link: &CanvasLink, place: &ValuePlace) -> Option<Configurator> {
        let (host, described) = link.with(|_, graph| {
            let host = Rc::clone(graph.graph());
            (host, place.describe(graph))
        })?;
        let (name, data_type, configurable) = described?;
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
        let name = configurable.label(&name);
        let row = value_row(host.types(), &data_type, &name, binding, &configurable);
        let is_blank = matches!(row.kind, ConfiguratorKind::Blank);
        (!is_blank).then_some(row)
    }

    /// `typeSearchComponent` of the blackboard — which type a variable is of.
    pub fn type_row(&self) -> Configurator {
        let uid = self.element;
        let types = self.link.with(|_, graph| {
            let named = graph.variable_support_types().into_iter();
            let host = graph.graph().types();
            let named = named.map(|handle| {
                let friendly = host.friendly_name(&handle).to_owned();
                (handle.identification().to_owned(), friendly)
            });
            named.collect::<Vec<_>>()
        });
        let types = Arc::new(types.unwrap_or_default());
        let known = Arc::clone(&types);
        let search = move |word: &str, results: &ResultSink<'_, Value>| {
            let word = word.to_lowercase();
            let has_word = |text: &str| text.to_lowercase().contains(&word);
            let found = known
                .iter()
                .filter(|(id, friendly)| has_word(id) || has_word(friendly));
            for (id, _) in found {
                if !results.accept(json!(id)) {
                    return;
                }
            }
        };
        let config = ConfigSearch {
            search: Arc::new(search),
            default: Value::Null,
            result_text: Rc::new(move |id| {
                let id = id.as_str().unwrap_or_default();
                let known = types.iter().find(|(other, _)| other == id);
                known.map_or(id, |(_, friendly)| friendly).to_owned()
            }),
        };
        const NAME: &str = "graph.type";
        self.row_over(
            NAME,
            (Editor::Search(config), Value::Null),
            move |graph| Some(json!(graph.variable(uid)?.data_type.identification())),
            move |view, graph, id| {
                let types = graph.variable_support_types().into_iter();
                let mut types = types.filter(|handle| Some(handle.identification()) == id.as_str());
                let handle = types.next().ok_or(CommandError::Refused)?;
                view.edit(graph, NAME, |graph| {
                    graph.edit_variable(uid, |variable| variable.data_type = handle);
                    Ok(())
                })
            },
        )
    }

    /// `ConfiguratorSelectorConfigurator("graph.variable_type", …)` — whether the variable is for the
    /// graph itself or for one that has it as a subgraph, and then which way it goes.
    fn use_row(&self, uid: Uuid) -> Configurator {
        let directions_now = self.link.with(|_, graph| directions(graph));
        let is_inner = directions_now.is_none_or(|known| known.is_empty());
        let mut candidates = vec![json!(INTERNAL)];
        candidates.extend((!is_inner).then(|| json!(EXTERNAL)));
        let editor = Editor::Selector {
            max_items: candidates.len(),
            candidates,
        };
        let set_to = move |modifiers| {
            Some(Command::SetVariableModifiers {
                variables: vec![uid],
                modifiers,
            })
        };
        let is_external = move |graph: &GraphModel| {
            let variable = graph.variable(uid)?;
            Some(variable.modifiers != ModifierFlags::None)
        };
        let mut row = self.row(
            "graph.variable_type",
            (editor, json!(INTERNAL)),
            move |graph| {
                let name = if is_external(graph)? {
                    EXTERNAL
                } else {
                    INTERNAL
                };
                Some(json!(name))
            },
            move |graph, name| match name.as_str()? {
                // One that is external stays which it is.
                EXTERNAL if is_external(graph)? => None,
                EXTERNAL => set_to(directions(graph).first()?.1),
                _ => set_to(ModifierFlags::None),
            },
        );
        let own = self.clone();
        if let ConfiguratorKind::Value(value) = &mut row.kind {
            value.children = Some(Rc::new(move || {
                let known = own.link.with(|_, graph| {
                    let is_external = is_external(graph) == Some(true);
                    is_external.then(|| directions(graph))
                });
                let known = known.flatten().unwrap_or_default();
                if known.is_empty() {
                    return Vec::new();
                }
                vec![own.direction_row(uid, &known)]
            }));
        }
        row
    }

    /// `EnumAccessor.create("graph.flow_direction", …)`.
    fn direction_row(&self, uid: Uuid, known: &[(&'static str, ModifierFlags)]) -> Configurator {
        let candidates: Vec<_> = known.iter().map(|(name, _)| json!(name)).collect();
        let default = candidates.first().cloned().unwrap_or_default();
        let editor = Editor::Selector {
            max_items: candidates.len(),
            candidates,
        };
        self.row(
            "graph.flow_direction",
            (editor, default),
            move |graph| {
                let modifiers = graph.variable(uid)?.modifiers;
                let is_output = modifiers.writes() && !modifiers.reads();
                Some(json!(if is_output { "output" } else { "input" }))
            },
            move |graph, name| {
                let mut known = directions(graph).into_iter();
                let (_, modifiers) = known.find(|(own, _)| Some(*own) == name.as_str())?;
                Some(Command::SetVariableModifiers {
                    variables: vec![uid],
                    modifiers,
                })
            },
        )
    }

    /// `VariableDeclarationConfigurableHelper.build`.
    fn add_variable(&self, uid: Uuid, father: &mut ConfiguratorGroup) {
        father.add(self.name_row("graph.variable_name", uid));
        father
            .configurators
            .extend(Self::value_row(&self.link, &ValuePlace::Variable(uid)));
        father.add(self.use_row(uid));
        const DESCRIPTION: &str = "graph.variable_description";
        let description = self.row_over(
            "",
            (Editor::TextArea, json!([""])),
            move |graph| Some(lines_of(&graph.variable(uid)?.description)),
            move |view, graph, lines| {
                let text = text_of(&lines).ok_or(CommandError::Refused)?;
                view.edit(graph, DESCRIPTION, |graph| {
                    graph.edit_variable(uid, |variable| variable.description = text);
                    Ok(())
                })
            },
        );
        let group = ConfiguratorGroup {
            configurators: vec![description],
            ..ConfiguratorGroup::default()
        };
        father.add(Configurator::new(
            DESCRIPTION,
            ConfiguratorKind::Group(group),
        ));
    }
}

impl IConfigurable for ElementInspector {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        let Some(outline) = self.outline() else {
            return;
        };
        // The variable itself says what it is called with the rest of what there is to it.
        if outline.can_rename && outline.variable != Some(self.element) {
            father.add(self.name_row("graph.name", self.element));
        }
        if let Some(is_own) = outline.has_own_color {
            father.add(self.color_row());
            father
                .configurators
                .extend(is_own.then(|| self.reset_row()));
        }
        if outline.can_resize {
            father.add(self.width_row());
        }
        let options = outline.options.iter();
        let options: Vec<_> = options
            .filter_map(|place| Self::value_row(&self.link, place))
            .collect();
        if !options.is_empty() {
            let header = ConfiguratorKind::Header { top_margin: 5 };
            father.add(Configurator::new("graph.options", header));
            father.configurators.extend(options);
        }
        if let Some(variable) = outline.variable {
            self.add_variable(variable, father);
        }
    }

    fn configurable_name(&self) -> String {
        let name = self
            .link
            .with(|_, graph| graph.title(self.element).or(name_of(graph, self.element)));
        name.flatten().unwrap_or_default()
    }
}

/// [`default_editor`], that says what was typed when the user is done with it, and what was dragged
/// when it is let go. Each time it says something is a step to undo, and in Java every letter is one.
pub(super) fn patient_editor(
    kit: &Toolkit,
    value: &ValueConfigurator,
    edit: Rc<dyn Fn(Value) -> bool>,
) -> UIElement {
    let is_picked = matches!(value.editor, Editor::Selector { .. } | Editor::Search(_));
    if is_picked {
        return default_editor(kit, value, edit);
    }
    let pending: Rc<RefCell<Option<Value>>> = Rc::default();
    let own: Rc<RefCell<WeakUIElement>> = Rc::default();
    let (slot, holder) = (Rc::clone(&pending), Rc::clone(&own));
    let (accepts, tell) = (value.editor.clone(), Rc::clone(&edit));
    let element = default_editor(
        kit,
        value,
        Rc::new(move |value| {
            let Some(value) = accepts.accept(&value) else {
                return false;
            };
            let own = holder.borrow().upgrade();
            if own.is_some_and(|own| is_in_use(&own)) {
                slot.replace(Some(value));
                return true;
            }
            slot.take();
            tell(value)
        }),
    );
    own.replace(element.downgrade());
    let done = Rc::new(move || {
        let value = pending.take();
        if let Some(value) = value {
            edit(value);
        }
    });
    for kind in [EventKind::Blur, EventKind::DragEnd] {
        let done = Rc::clone(&done);
        element.on_capture(kind, move |_| done());
    }
    if !matches!(value.editor, Editor::TextArea) {
        element.on_capture(EventKind::KeyDown, move |event| {
            if matches!(event.key_code, keys::ENTER | keys::KEYPAD_ENTER) {
                done();
            }
        });
    }
    element
}

/// Whether the user is typing into something in there, or dragging it.
fn is_in_use(element: &UIElement) -> bool {
    let is_in = |other: &UIElement| element.is_ancestor_of(other);
    element.ui().is_some_and(|ui| {
        let focused = ui.focused().filter(is_in);
        let dragged = ui.drag().and_then(|drag| drag.source);
        dragged.as_ref().is_some_and(is_in)
            || focused.is_some_and(|focused| focused.as_widget().is_text_input())
    })
}

/// What the rows say now, for whoever has shown them to see whether that is still so.
fn state_of(rows: &[Configurator]) -> Value {
    let state = |row: &Configurator| match &row.kind {
        ConfiguratorKind::Value(value) => {
            json!([row.name, value.value(), state_of(&value.children())])
        }
        ConfiguratorKind::Group(group) => json!([row.name, state_of(&group.configurators)]),
        _ => json!([row.name]),
    };
    rows.iter().map(state).collect()
}

/// `GraphInspector`, connected: an [`Inspector`] shows whatever is selected, as long as it is one
/// element.
///
/// It is unsubscribed by [`Self::close`], and lets go of a canvas or an inspector that is gone by
/// itself.
pub struct InspectorLink {
    selecting: Subscription,
    ticking: Subscription,
}

impl InspectorLink {
    /// `None` when `canvas` is no canvas, or `inspector` no [`Inspector`].
    pub fn new(canvas: &UIElement, inspector: &UIElement) -> Option<Self> {
        let link = CanvasLink::new(canvas)?;
        let widget = inspector.widget::<Inspector>()?;
        widget.set_editor(Rc::new(patient_editor));
        let shown: Rc<RefCell<Option<(ElementInspector, Value)>>> = Rc::default();
        let show = {
            let (shown, inspector) = (Rc::clone(&shown), inspector.downgrade());
            move |selection: &[Uuid]| {
                let inspector = inspector.upgrade();
                let widget = inspector.as_ref().and_then(UIElement::widget::<Inspector>);
                let Some(widget) = widget else {
                    return;
                };
                let object = match selection {
                    [element] => ElementInspector {
                        link: link.clone(),
                        element: *element,
                    },
                    _ => {
                        shown.take();
                        return widget.clear();
                    }
                };
                let state = state_of(&rows_of(&object));
                shown.replace(Some((object.clone(), state)));
                widget.inspect(Rc::new(object));
            }
        };
        let own = canvas.widget::<super::element::GraphCanvas>()?;
        show(&own.value());
        let selecting = own.on_change(move |selection| show(selection));
        // `updateUIFromModel` — somebody else changed what is shown.
        let ticking = inspector.on(EventKind::Tick, move |event| {
            let busy = event.current.is_self_or_child_focused();
            let mut shown = shown.borrow_mut();
            let Some((object, state)) = shown.as_mut().filter(|_| !busy) else {
                return;
            };
            let now = state_of(&rows_of(object));
            if now != *state {
                *state = now;
                if let Some(widget) = event.current.widget::<Inspector>() {
                    widget.refresh();
                }
            }
        });
        Some(Self { selecting, ticking })
    }

    /// Leaves the inspector as it is.
    pub fn close(mut self) {
        self.selecting.unsubscribe();
        self.ticking.unsubscribe();
    }
}

fn rows_of(object: &ElementInspector) -> Vec<Configurator> {
    let mut group = ConfiguratorGroup::default();
    object.build_configurator(&mut group);
    group.configurators
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::super::fixture::{Desk, middle, node, rich_graph};
    use super::*;
    use crate::gui::ui::elements::text_field::TextField;
    use crate::nodegraph::{NodeOption, VariableCreationInfos};

    fn inspect(desk: &Desk, element: Uuid) -> ConfiguratorGroup {
        let object = ElementInspector {
            link: CanvasLink::new(&desk.canvas).unwrap(),
            element,
        };
        let mut group = ConfiguratorGroup::default();
        object.build_configurator(&mut group);
        group
    }

    fn names(group: &ConfiguratorGroup) -> Vec<&str> {
        group
            .configurators
            .iter()
            .map(|row| row.name.as_str())
            .collect()
    }

    #[track_caller]
    fn row<'a>(
        group: &'a ConfiguratorGroup,
        name: &str,
    ) -> &'a crate::configurator::core::ValueConfigurator {
        let row = group.configurators.iter().find(|row| row.name == name);
        row.and_then(Configurator::as_value)
            .unwrap_or_else(|| panic!("no {name} in {:?}", names(group)))
    }

    #[test]
    fn a_node_has_its_colour_its_width_and_its_options() {
        let mut graph = rich_graph();
        let rich = node(&mut graph, "Rich", 0.0, 0.0);
        let desk = Desk::new(graph);
        let group = inspect(&desk, rich);
        assert_eq!(
            names(&group),
            [
                "graph.color",
                "graph.min_width",
                "graph.options",
                "flag",
                "speed"
            ],
            "a note that is for the node alone is not here"
        );
        let speed = row(&group, "speed");
        assert!(speed.edit(json!(2.5)).is_some());
        assert_eq!(speed.value(), json!(2.5));
        assert!(speed.edit(json!("fast")).is_none(), "that is no number");
        let key = desk.with(|_, graph| graph.node(rich).unwrap().option_key("speed"));
        let value = || desk.with(|_, graph| graph.port_value(&key));
        assert_eq!(value(), Some(json!(2.5)));
        assert!(desk.ui.dispatch_command("undo"));
        assert_eq!(value(), Some(json!(0.0)));

        assert!(row(&group, "graph.min_width").edit(json!(300.0)).is_some());
        assert!(row(&group, "graph.min_width").edit(json!(5000.0)).is_none());
        desk.tick();
        let width = desk.with(|view, _| view.layout(rich).unwrap().size.x);
        assert_eq!(width, 300.0);

        desk.with(|view, _| view.read_only = true);
        assert!(speed.edit(json!(9.0)).is_none());
        assert_eq!(value(), Some(json!(0.0)));
    }

    #[test]
    fn a_colour_can_be_reset_while_there_is_one() {
        let mut graph = rich_graph();
        let rich = node(&mut graph, "Rich", 0.0, 0.0);
        let mat = graph.create_placemat("Mat", Vec2::ZERO, Vec2::ONE);
        let desk = Desk::new(graph);
        for element in [rich, mat] {
            let color = || desk.with(|_, graph| color_of(graph, element).unwrap());
            let before = color();
            let group = inspect(&desk, element);
            assert!(!names(&group).contains(&"graph.color.reset"));
            assert!(row(&group, "graph.color").edit(json!(-7)).is_some());
            assert_eq!(color(), (-7, true));
            let group = inspect(&desk, element);
            let reset = row(&group, "graph.color.reset");
            assert_eq!(reset.value(), json!(false));
            assert!(reset.edit(json!(true)).is_some());
            assert_eq!(color(), before);
        }
        let group = inspect(&desk, mat);
        assert!(row(&group, "graph.name").edit(json!("Floor")).is_some());
        assert_eq!(desk.with(|_, graph| name_of(graph, mat)).unwrap(), "Floor");
        assert!(inspect(&desk, Uuid::new_v4()).configurators.is_empty());
    }

    #[test]
    fn a_variable_is_the_same_by_itself_and_through_its_node() {
        let mut graph = rich_graph();
        let variable = graph
            .create_variable(VariableCreationInfos {
                name: "speed".into(),
                ..VariableCreationInfos::default()
            })
            .unwrap();
        let reads = graph.create_variable_node(variable, Vec2::ZERO).unwrap();
        let desk = Desk::new(graph);
        let own = [
            "graph.variable_name",
            "graph.default_value",
            "graph.variable_type",
            "graph.variable_description",
        ];
        assert_eq!(names(&inspect(&desk, variable)), own);
        let group = inspect(&desk, reads);
        assert_eq!(names(&group)[1..], own, "after how wide it is");

        assert!(row(&group, own[0]).edit(json!("pace")).is_some());
        assert!(row(&group, own[1]).edit(json!(4.0)).is_some());
        let kind = row(&group, own[2]);
        assert_eq!((kind.value(), kind.children().len()), (json!(INTERNAL), 0));
        assert!(kind.edit(json!(EXTERNAL)).is_some());
        let children = kind.children();
        let way = children[0].as_value().unwrap();
        assert_eq!(way.value(), json!("input"));
        assert!(way.edit(json!("output")).is_some());
        assert!(kind.edit(json!(EXTERNAL)).is_none(), "it stays an output");
        let text = group.configurators.last().unwrap().as_group().unwrap();
        let text = text.configurators[0].as_value().unwrap();
        assert!(text.edit(json!(["how", "fast"])).is_some());
        desk.with(|_, graph| {
            let variable = graph.variable(variable).unwrap();
            assert_eq!(variable.name, "pace");
            assert_eq!(variable.initialization.as_ref().unwrap().value, json!(4.0));
            assert_eq!(variable.modifiers, ModifierFlags::Write);
            assert_eq!(variable.description, "how\nfast");
        });
    }

    #[test]
    fn a_variable_can_be_of_another_type() {
        let mut graph = rich_graph();
        let variable = graph
            .create_variable(VariableCreationInfos::default())
            .unwrap();
        let desk = Desk::new(graph);
        let object = ElementInspector {
            link: CanvasLink::new(&desk.canvas).unwrap(),
            element: variable,
        };
        let row = object.type_row();
        let row = row.as_value().unwrap();
        assert_eq!(row.value(), json!("Float"));
        assert!(row.edit(json!("String")).is_some());
        assert!(
            row.edit(json!("Lamp")).is_none(),
            "the graph has no such type"
        );
        let value = desk.with(|_, graph| ValuePlace::Variable(variable).read(graph));
        assert_eq!(value, Some(json!("")));
        let Editor::Search(config) = &row.editor else {
            panic!("another editor");
        };
        assert_eq!((config.result_text)(&json!("Float")), "float");
    }

    #[test]
    fn the_inspector_shows_the_one_that_is_selected_and_keeps_up_with_it() {
        let mut graph = rich_graph();
        let rich = node(&mut graph, "Rich", 0.0, 0.0);
        let add = node(&mut graph, "Add", 300.0, 0.0);
        let desk = Desk::new(graph);
        let inspector = desk.kit.element(Inspector::new(&desk.kit));
        inspector.layout().width(300.0).height(400.0);
        desk.root.add_child(&inspector);
        assert!(InspectorLink::new(&inspector, &inspector).is_none());
        let link = InspectorLink::new(&desk.canvas, &inspector).unwrap();
        let widget = inspector.widget::<Inspector>().unwrap();
        assert!(widget.inspected().is_none());
        let rows = || inspector.select(".__configurator__").len();
        desk.click(Vec2::new(20.0, 5.0));
        assert_eq!(rows(), 4);
        // An option that is not on brings a row only on the node, and here one that is set from
        // elsewhere shows.
        let reads = |desk: &Desk| {
            let key = desk.with(|_, graph| {
                let option: &NodeOption = graph.node(rich).unwrap().option("speed").unwrap();
                option.port.key.clone()
            });
            desk.with(|view, graph| view.write_value(graph, &ValuePlace::Port(key), &json!(8.5)))
        };
        reads(&desk).unwrap();
        desk.tick();
        let fields = inspector.flatten().into_iter();
        let fields = fields.filter_map(|element| {
            let field = element.widget::<TextField>()?;
            Some(field.raw_text())
        });
        assert!(fields.collect::<Vec<_>>().contains(&"8.5".to_owned()));

        // A number that is typed is one step, once it is left.
        let speed = inspector.flatten().into_iter().find(|element| {
            let field = element.widget::<TextField>();
            field.is_some_and(|field| field.raw_text() == "8.5")
        });
        desk.click(middle(&speed.unwrap()));
        for key in [keys::END, keys::BACKSPACE] {
            desk.key(key);
        }
        desk.write("25");
        let key = desk.with(|_, graph| graph.node(rich).unwrap().option_key("speed"));
        let value = || desk.with(|_, graph| graph.port_value(&key));
        assert_eq!(value(), Some(json!(8.5)));
        desk.click(Vec2::new(20.0, 5.0));
        assert_eq!(value(), Some(json!(8.25)));
        assert!(desk.ui.dispatch_command("undo"));
        assert_eq!(value(), Some(json!(8.5)), "at once");

        desk.with(|view, graph| view.select(graph, [rich, add]));
        desk.tick();
        assert!(
            widget.inspected().is_none() && rows() == 0,
            "two are too many"
        );
        link.close();
        desk.with(|view, graph| view.select(graph, [rich]));
        assert!(widget.inspected().is_none());
    }
}
