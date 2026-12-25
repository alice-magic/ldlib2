# Node graph

Java: `com.lowdragmc.lowdraglib2.nodegraphtookit` (the spelling is Java's). Rust:
[`crates/ldlib2/src/nodegraph`](../crates/ldlib2/src/nodegraph/mod.rs).

| Layer | Module | What it is | Java |
|---|---|---|---|
| Model | [`nodegraph`](../crates/ldlib2/src/nodegraph/mod.rs), [`nodegraph::graph`](../crates/ldlib2/src/nodegraph/graph/mod.rs) | The graph as data. No UI | `model/`, `api/` |
| Canvas | [`nodegraph::gui`](../crates/ldlib2/src/nodegraph/gui/mod.rs) | `GraphView`, `GraphCanvas`, panels | `gui/` |
| Files | [`nodegraph::editor`](../crates/ldlib2/src/nodegraph/editor/mod.rs) | Open, save, step into subgraphs | `editor/` |

**The model does not run a graph.** What a graph *means* is yours: walk the wires and evaluate, as in Java.

- [A graph type](#a-graph-type) · [Build and evaluate](#build-and-evaluate) · [Nodes](#nodes) · [Ports](#ports) · [Types](#types)
- [Wires](#wires-reroute-points-portals) · [Contexts and blocks](#contexts-and-blocks) · [Variables](#variables-and-the-blackboard) · [Subgraphs](#subgraphs)
- [Saving](#saving) · [Changes and diagnostics](#changes-and-diagnostics)
- [The canvas](#the-canvas) · [Commands and undo](#commands-and-undo) · [Looks](#looks) · [Graphs in files](#graphs-in-files) · [What is not here](#what-is-not-here)

![A graph on the canvas](docs/images/nodegraph-canvas.png)
<!-- nodegraph-canvas.png: a GraphCanvas with a constant wired into an Add node, a placemat behind them, blackboard top left, inspector top right -->

## A graph type

Implement `Graph` for the kind of graph and `Node` for each kind of node. `Graph` needs three methods.

```rust
use std::rc::Rc;

use glam::Vec2;
use ldlib2::nodegraph::{
    Graph, GraphModel, Node, NodeType, OptionDefinitionContext, PortDefinitionContext, PortKey,
    TypeHandle, TypeHandles,
};
use serde_json::json;

struct Add;

impl Node for Add {
    fn display_name(&self) -> String {
        "Add".into()
    }

    /// The folder in the library.
    fn group(&self) -> &str {
        "math"
    }

    fn define_options(&self, context: &mut OptionDefinitionContext) {
        context.add_option("inputs", TypeHandle::INT).with_default_value(2);
    }

    /// Asked again whenever an option changes.
    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        let count = context.option("inputs").and_then(|value| value.as_i64()).unwrap_or(2);
        for index in 1..=count {
            context.add_input_port(&format!("in{index}"), TypeHandle::FLOAT);
        }
        context.add_output_port("out", TypeHandle::FLOAT);
    }
}

struct MathGraph {
    types: TypeHandles,
    nodes: Vec<NodeType>,
}

impl MathGraph {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            types: TypeHandles::with_builtins(),
            nodes: vec![NodeType::new("Add", Add)],
        })
    }
}

impl Graph for MathGraph {
    fn name(&self) -> &str {
        "Math"
    }

    fn support_nodes(&self) -> &[NodeType] {
        &self.nodes
    }

    fn types(&self) -> &TypeHandles {
        &self.types
    }
}

let mut graph = GraphModel::new(MathGraph::new());
let first = graph.create_node("Add", Vec2::ZERO).unwrap();
let second = graph.create_node("Add", Vec2::new(200.0, 0.0)).unwrap();

let wire = graph.create_wire(&PortKey::output(first, "out"), &PortKey::input(second, "in1"));
assert!(wire.is_some());

// What is typed into a port without a wire.
assert!(graph.set_port_value(&PortKey::input(second, "in2"), &json!(1.5)));

// An option is a port too, by the key the node gives for it. Setting it defines the node again.
let inputs = graph.node(second).unwrap().option_key("inputs");
assert!(graph.set_port_value(&inputs, &json!(3)));
assert!(graph.port(&PortKey::input(second, "in3")).is_some());
```

| Java | Rust |
|---|---|
| `@NodeAttribute`, a node class | `NodeType::new(name, node)`. **The name is what a save has**: do not change it |
| A `Node` object for each node | One `Node` value serves all nodes of its type, so it holds no state of theirs. Read options from the context |
| `getSupportNodes`, `getSupportTypes`, … | `support_nodes`, `support_types`, `library_support_nodes`, `variable_support_types`, `subgraph_types` |
| `allowPortalCreation`, `allowSubgraphCreation`, … | same names in snake case, with a default |
| `onGraphChanged(logger)` | `on_graph_changed(&graph, &mut logger)`, asked by `diagnostics()` |

`create_node` gives `None` for a name that `support_nodes` does not have.

## Build and evaluate

`GraphModel` **owns every element, and elements name each other by uid**. A port is named by its `PortKey`: node, side
and name. Read with a borrow, change with a method that takes the uid. There is no `node.setPosition`.

| To | Call |
|---|---|
| Read | `node(uid)`, `nodes()`, `wires()`, `variables()`, `port(&key)`, `element(uid)` |
| Change a node's settings | `edit_node(uid, \|settings\| settings.title = Some("x".into()))` |
| Move, rename, colour | `set_position`, `move_by`, `rename`, `set_color` |
| Follow wires | `connected_ports(&key)`, or `connected_ports_through_portals(&key)`, which you want for evaluating |
| Delete | `delete_elements(&[uid])`, with what cannot be without them |
| Copy | `copy_elements(&uids)` gives a `Value`, `paste_elements(&copied, offset, &\|path\| true)` |

An evaluator for the graph above:

```rust
use ldlib2::nodegraph::{GraphModel, NodeKind, PortDirection, PortKey};
use uuid::Uuid;

/// What comes out of a node. `depth` ends a loop, which the model allows.
fn output(graph: &GraphModel, node: Uuid, depth: usize) -> Option<f64> {
    let depth = depth.checked_sub(1)?;
    let model = graph.node(node)?;
    if let NodeKind::Constant(constant) = &model.kind {
        return constant.value.as_f64();
    }
    let ports = model.ports(PortDirection::Input).iter();
    ports.map(|port| input(graph, &port.key, depth)).sum()
}

fn input(graph: &GraphModel, port: &PortKey, depth: usize) -> Option<f64> {
    match graph.connected_ports_through_portals(port).first() {
        Some(source) => output(graph, source.node, depth),
        None => graph.port_value(port)?.as_f64(),
    }
}
```

## Nodes

| `NodeKind` | Made with | Java |
|---|---|---|
| `Custom` | `create_node(name, at)` | `CustomNodeModelImpl` |
| `Context`, `Block` | `create_node`, `insert_block` | `CustomContextNodeModelImpl`, `CustomBlockNodeModelImpl` |
| `Constant` | `create_constant_node(type, value, at)` | `ConstantNodeModel` |
| `Variable` | `create_variable_node(variable, at)` | `VariableNodeModel` |
| `Subgraph` | `create_subgraph_node(target, name, at)` | `SubgraphNodeModel` |
| `PortalEntry`, `PortalExit` | `create_portals_from_wire`, `create_portal_node` | `WirePortalModel` |
| `Placeholder` | loading a node whose type is unknown | same, but Java loses it |

Other things on the canvas: `create_placemat`, `create_sticky_note`.

A node may show a preview: `has_preview()` says that it does, and `GraphView::previews`, a function the host sets, says
what is in it. In Java that is a method of the node.

## Ports

| `PortBuilder` | Effect |
|---|---|
| `with_display_name`, `with_tooltips` | What is shown. The id stays what a save has |
| `with_default_value(json)` | Over the type's own default |
| `with_configurable(Configurable)` | How the value is edited: ranges, selectors, … see [configurable.md](configurable.md) |
| `with_orientation(PortOrientation::Vertical)` | At the top and bottom of the node |
| `with_connector_ui(PortConnectorUi::FLOW)` | An arrow and not a dot |
| `with_codec(ValueCodec)` | Another saved form, and a check: a refused value is not taken |
| `without_serialization()`, `without_configurator()` | Not saved; not editable |
| `show_in_inspector_only()`, `show_in_node_only()` | For an option |

When a node is defined again, a port that is gone and has wires stays as a *missing* port, so the wires are not lost. A
port whose type changed keeps the wires that still fit.

A port can be split into its parts (`x`, `y`, `z` of a vector) with `Graph::can_expand_port` and `define_sub_ports`.

## Types

A `TypeHandle` is a name that saves have. `TypeHandles` is the table of one graph type. In Java it is global.

Built in: `OBJECT` `BOOL` `INT` `LONG` `FLOAT` `DOUBLE` `STRING` `COLOR` `HDR_COLOR`, and without values
`EXECUTION_FLOW` `VOID` `SUBGRAPH`.

> **Not built in:** `DIRECTION`, `BLOCK`, `ITEM`, `FLUID`, `ENTITY_TYPE`, `ITEM_STACK`, `FLUID_STACK`, and vectors.
> Register them yourself.
>
> **Numbers do not convert.** An `INT` output does not fit a `FLOAT` input. Only `OBJECT` takes everything. Say what
> else fits with `set_subtypes`, or override `Graph::can_assign_to`.

```rust
use ldlib2::nodegraph::{TypeHandle, TypeHandles, TypeInfo};
use ldlib2::syncdata::TypeDesc;
use serde_json::json;

const VECTOR3: TypeHandle = TypeHandle::of("mymod:vector3");

let mut types = TypeHandles::with_builtins();
// The `TypeDesc` picks the editor: see the accessors in configurable.md.
let info = TypeInfo::new(TypeDesc::Named("Vec3"), "Vector 3", json!([0.0, 0.0, 0.0]));
assert!(types.register(VECTOR3, info));
types.set_subtypes(|target, source| {
    let is_number = |desc: &TypeDesc, name| *desc == TypeDesc::Named(name);
    is_number(target, "Float") && is_number(source, "Int")
});

assert!(types.is_assignable(&TypeHandle::FLOAT, &TypeHandle::INT));
assert!(!types.is_assignable(&TypeHandle::INT, &TypeHandle::FLOAT));
// Null as the default means there is no constant node of it in the library.
assert!(types.can_author_literal(&VECTOR3));
```

`resolve()` to a Java class, icons and `setCustomColor` are gone. A colour for a type is `GraphView::type_colors`;
without one it is worked out from the name.

## Wires, reroute points, portals

| | |
|---|---|
| `create_wire(&a, &b)` | Either way around. `None` when the graph does not allow it |
| `is_compatible_port(&a, &b)`, `compatible_ports(node, &port)` | Ask first |
| `reorder_wire(wire, ReorderType::Up)` | Only where the order means something: a flow output |
| `create_reroute_point`, `set_route`, `wire_reroute_points` | Points a wire is drawn through. They never change what it connects |
| `create_portals_from_wire` | Cuts a wire into an entry and an exit |

## Contexts and blocks

A context holds an ordered list of blocks, which are nodes that are not on the canvas themselves.

```rust
use std::rc::Rc;

use glam::Vec2;
use ldlib2::nodegraph::{Graph, GraphError, GraphModel, Node, NodeType, TypeHandles};

struct Named(&'static str);

impl Node for Named {
    fn display_name(&self) -> String {
        self.0.into()
    }
}

struct Effects(TypeHandles, Vec<NodeType>);

impl Graph for Effects {
    fn name(&self) -> &str {
        "Effects"
    }

    fn support_nodes(&self) -> &[NodeType] {
        &self.1
    }

    fn types(&self) -> &TypeHandles {
        &self.0
    }
}

let nodes = vec![
    NodeType::context("Update", Named("Update")),
    NodeType::context("Output", Named("Output")),
    // The contexts it goes into, by their names.
    NodeType::block("Gravity", Named("Gravity"), &["Update"]),
];
let mut graph = GraphModel::new(Rc::new(Effects(TypeHandles::with_builtins(), nodes)));
let update = graph.create_node("Update", Vec2::ZERO).unwrap();
let output = graph.create_node("Output", Vec2::new(0.0, 200.0)).unwrap();

let block = graph.insert_block(update, "Gravity", None).unwrap();
assert_eq!(graph.node(update).unwrap().kind.blocks(), [block]);
assert_eq!(graph.insert_block(output, "Gravity", None), Err(GraphError::BlockNotAccepted));
```

A context can also say yes itself, with `Node::accepts_block`.

## Variables and the blackboard

```rust
use std::rc::Rc;

use glam::Vec2;
use ldlib2::nodegraph::{
    Graph, GraphModel, NodeType, TypeHandle, TypeHandles, VariableCreationInfos, VariableKind,
};
use serde_json::json;

struct Empty(TypeHandles);

impl Graph for Empty {
    fn name(&self) -> &str {
        "Empty"
    }

    fn support_nodes(&self) -> &[NodeType] {
        &[]
    }

    fn types(&self) -> &TypeHandles {
        &self.0
    }
}

let mut graph = GraphModel::new(Rc::new(Empty(TypeHandles::with_builtins())));
let speed = VariableCreationInfos::new("speed", TypeHandle::FLOAT, VariableKind::Input);
let speed = graph.create_variable(speed).unwrap();
assert!(graph.set_variable_value(speed, &json!(2.0)));
graph.create_variable_node(speed, Vec2::ZERO).unwrap();
assert!(!graph.is_variable_used(speed), "its node is connected to nothing");
```

| `VariableKind` | To a graph that uses this one |
|---|---|
| `Local` | nothing |
| `Input`, `Output` | a port of the subgraph node |

A taken name gets a number. Groups and sections: `create_group`, `insert_item`, `delete_groups`.

The panel is `Blackboard::new(&kit, &canvas)`. A dropped variable never asks whether to *Get* or *Set*:
`createVariableSetterItem` is not here.

## Subgraphs

| `SubgraphTarget` | Where the graph is | How to get in |
|---|---|---|
| `Local(uid)` | In the graph itself | `add_local_subgraph`, `edit_local_subgraph(uid, \|inner\| ..)`, `local_subgraph` |
| `External(path)` | In another file | `set_resolver(Some(Rc::new(\|path\| ..)))`, a function from a path to an `Rc<GraphModel>` |

- Its ports are the `Input` and `Output` variables of the inner graph. Change those **through `edit_local_subgraph`** and
  the nodes follow.
- `extract_to_local_subgraph(&selection)` makes one of a selection. It takes all of it or does nothing.
- `with_subgraph(&target, |inner| ..)` reads either kind.
- After another file was saved, call `redefine_subgraph_nodes_at(path)`. A `SubgraphRegistry` tells whoever has a graph
  open.
- Another kind of graph may be a subgraph if `Graph::subgraph_types` lists it.
- `is_container_graph()` graphs have no inputs or outputs and cannot be a subgraph.

## Saving

`GraphModel` is a `PersistedSerializable`: `to_value()`, `load_value(&saved)`. Load into a model made with the same
`Graph`.

**What cannot be resolved is kept.** An unknown node, a wire to a node that is not there or a missing variable becomes a
placeholder, and is written back as it was. Install the missing mod, load again, and it is whole. Java drops them, and
the next save loses them. Saves Java wrote are binary NBT and are not read.

## Changes and diagnostics

| | |
|---|---|
| `take_changes()` | Which elements were added, deleted or changed since the last call, with `ChangeHints` |
| `is_dirty()`, `mark_saved()` | Whether it differs from its file. Right after an undo, too |
| `diagnostics()` | What is wrong with it now: loading problems, and what `Graph::on_graph_changed` logs |

## The canvas

`GraphView` is what the canvas shows and what the user is doing. It **does not hold the graph**: each method is handed
it. `GraphCanvas` is the widget around it, and is given a function that lends it the graph.

What needs a widget around the canvas, it *asks* for. Answer the requests, or renaming, the library and the menu do
nothing:

```rust
use std::cell::RefCell;
use std::rc::Rc;

use ldlib2::gui::ui::elements::menu::Menu;
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::nodegraph::gui::{
    inline, library, CanvasLink, GraphCanvas, GraphView, Preferences, Request,
};
use ldlib2::nodegraph::GraphModel;

fn graph_canvas(kit: &Toolkit, graph: Rc<RefCell<GraphModel>>) -> UIElement {
    let view = GraphView::new(&graph.borrow(), Preferences::default());
    let canvas = GraphCanvas::new(kit, view, move |run| run(&mut graph.borrow_mut()));
    // Without `with_nodes`, drawing the nodes is up to you.
    let element = kit.element(canvas.with_nodes());

    let (kit, around) = (kit.clone(), element.downgrade());
    if let Some(canvas) = element.widget::<GraphCanvas>() {
        canvas.on_request(move |request| {
            let Some(canvas) = around.upgrade() else { return };
            match request {
                Request::Rename(uid) => drop(inline::rename(&kit, &canvas, *uid)),
                Request::EditValue(place) => drop(inline::edit_value(&kit, &canvas, place)),
                Request::Library { .. } | Request::BlockLibrary(_) => {
                    library::open(&kit, &canvas, request, None);
                }
                Request::Menu(at) => {
                    let (Some(link), Some(ui)) = (CanvasLink::new(&canvas), canvas.ui()) else {
                        return;
                    };
                    let (game, chosen) = (Rc::clone(&kit.game), link.clone());
                    let menu = link.with(|view, graph| {
                        view.menu(graph, *at, &*kit.game, move |choice| {
                            chosen.attempt(|view, graph| view.choose(graph, choice, &*game));
                        })
                    });
                    if let Some(menu) = menu {
                        Menu::open(&kit, &ui, &menu, *at);
                    }
                }
                // `PickColor`, `Enter` (a subgraph), `Skipped` and `Refused` are left.
                _ => {}
            }
        });
    }
    element
}
```

`GraphEditorView` ([below](#graphs-in-files)) answers them, except that it says nothing about `Refused`: the user is not
told why an edit did not happen. Prefer it unless you want a bare canvas.

| Beside the canvas | Rust |
|---|---|
| Blackboard | `Blackboard::new(&kit, &canvas)` |
| Inspector of what is selected | `InspectorLink::new(&canvas, &inspector)`. Keep the link; `close()` ends it |
| The map | `view.preview(&graph, area)`, `view.navigate(..)` |
| The rules of docked panels | `DockManager`: a value, with no elements. **No panels are built for you** |
| Breadcrumb | `breadcrumb(&kit, &path, on_jump)` |

`canvas.with(|view, graph| ..)` gets at both. It is `None` while the canvas itself has them.

| Input | Does |
|---|---|
| `Delete` | Deletes the selection |
| Alt while dragging | No snapping |
| Double click on a wire | A reroute point. On a title: rename. On a subgraph: `Request::Enter` |
| `copy` `cut` `paste` `duplicate` `select-all` `undo` `redo` | UI commands, by Ctrl+C and so on |
| `save` | Not claimed, so it goes to the editor around it |

## Commands and undo

Every edit by the user is a `Command`, an enum. Do your own edits the same way, or they cannot be undone:

```rust
use ldlib2::nodegraph::gui::{Command, CommandError, GraphView};
use ldlib2::nodegraph::GraphModel;
use glam::Vec2;
use uuid::Uuid;

fn tidy(view: &mut GraphView, graph: &mut GraphModel, node: Uuid) -> Result<(), CommandError> {
    let offset = Vec2::new(16.0, 0.0);
    view.dispatch(graph, Command::Move { elements: vec![node], offset })?;
    // Anything else, as one step with a name for the undo menu.
    view.edit(graph, "mymod.command.rename", |graph| {
        graph.rename(node, "tidied");
        Ok(())
    })?;
    view.undo(graph);
    Ok(())
}
```

- The history has 20 saved graphs, the current one included (`MAX_HISTORY`). A command that fails is undone by itself, and one that
  changes nothing is no step.
- `CommandInterceptor` and `CommandListener` are how to refuse and to hear of commands.
- What may be done to an element is its `Capabilities`: `set_capabilities`. They are not saved.
- `view.read_only = true` refuses everything that changes the graph.

Java's 26 command classes, and which entry each became: the header of
[`gui/command.rs`](../crates/ldlib2/src/nodegraph/gui/command.rs).

## Looks

`Preferences`: `snap_to_grid` (true), `grid_snap_size` (16), `snap_to_elements` (true), `wire_style`.
`PreferenceStore::open(path)` keeps them for each kind of graph. The path is yours; Java's is
`config/ldlib2/graph_view.json`.

| `WireRouteStyle` | `Default` · `Curved` · `Octilinear` · `Orthogonal` · `Straight` |
|---|---|
| `GraphLayoutAlgorithm` | `Layered` · `Grid` · `ForceDirected`, by `Command::AutoLayout` |

| Zoomed out to | Wires | Nodes |
|---|---|---|
| `Full` | rounded, with a glow | everything |
| `Simplified` | plain lines | two boxes |
| `Block` | none, and none can be hit | a box in their colour |

The grid, the zoom limits and the level of detail are the style properties of `graph-view`: `min-scale`, `max-scale`,
`grid-size`, `lod-simplified-pixel-scale` and so on.

![Wire styles](docs/images/nodegraph-wire-styles.png)
<!-- nodegraph-wire-styles.png: the same two nodes and wire in each of the five wire styles, side by side -->

> The glow is a shader in Java. Here the default painter draws a plain line in its place.

## Graphs in files

| | |
|---|---|
| `GraphEditorView` | A canvas with a header, the breadcrumb, stepping into subgraphs, saving each graph to its own file |
| `GraphOrigin` | Where a graph is from: `load` and `save`. Implement it for a graph in a project |
| `GraphResource`, `GraphLibrary` | Graphs as a kind of resource, listed and opened by an [editor](editor.md) |

```rust
use std::cell::RefCell;
use std::rc::Rc;

use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::nodegraph::editor::{GraphEditorView, GraphOrigin, GraphTools};
use ldlib2::nodegraph::gui::PreferenceStore;
use ldlib2::nodegraph::{Graph, GraphModel};
use ldlib2::syncdata::PersistedSerializable;
use serde_json::Value;

/// A graph that is a field of a project.
struct InProject {
    kind: Rc<dyn Graph>,
    field: Rc<RefCell<Value>>,
}

impl GraphOrigin for InProject {
    fn load(&self) -> Option<GraphModel> {
        let mut graph = GraphModel::new(Rc::clone(&self.kind));
        graph.load_value(&self.field.borrow());
        Some(graph)
    }

    fn save(&self, graph: &GraphModel) -> bool {
        self.field.replace(graph.to_value());
        true
    }
}

fn graph_view(kit: &Toolkit, kind: Rc<dyn Graph>, field: Rc<RefCell<Value>>) -> UIElement {
    let preferences = PreferenceStore::open("config/ldlib2/graph_view.json");
    let element = kit.element(GraphEditorView::new(&GraphTools::new(kit, preferences)));
    if let Some(view) = element.widget::<GraphEditorView>() {
        view.load(Rc::new(InProject { kind, field }));
    }
    element
}
```

For graphs among the resources: implement `GraphResource` (`name` and `graph`), then `GraphLibrary::new`, `add`, and
`install(&editor_resources)`. A working example is
[`tests/editor/graphs.rs`](../crates/ldlib2/tests/editor/graphs.rs). `GraphTools::frame` puts the blackboard and the
inspector around the canvas; by default there is nothing around it.

## What is not here

| Java | Instead |
|---|---|
| Icons of nodes and types | nothing |
| `NodeElement` and the 27 classes of `gui/node`, `createElementUI`, layers | a node is a draw list, not a widget. You cannot put a widget into one. Previews are `DrawItem`s |
| `UIDependencies`, change visitors | `GraphView::take_refresh` |
| The footer that lists what is wrong | `diagnostics()`, to show yourself |
| `GraphView.logger` to write to | `Graph::on_graph_changed` |
| `Class.forName` for types and nodes | the tables of the `Graph` |
| The type picker for a new variable | the graph's `variable_support_types`, and `ElementInspector::type_row` |

What the tests leave out: [`tests/nodegraphtookit_edit/main.rs`](../crates/ldlib2/tests/nodegraphtookit_edit/main.rs)
and [`tests/nodegraphtookit_save/main.rs`](../crates/ldlib2/tests/nodegraphtookit_save/main.rs). Mainly screenshots, and
nodes that hold items, blocks and directions.
