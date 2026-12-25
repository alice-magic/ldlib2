//! The graph as a whole. What one file does by itself is tested in that file.

use std::cell::RefCell;
use std::collections::HashSet;

use glam::Vec2;
use serde::Deserialize;
use serde_json::json;

use super::*;
use crate::configurator::core::{ConfiguratorGroup, IConfigurable};
use crate::nodegraph::*;
use crate::syncdata::{PersistedSerializable, TypeDesc};
use crate::utils::history::HistoryStack;
use crate::utils::rng::Rng;

type Define = fn(&mut PortDefinitionContext<'_>);

/// A node that is nothing but its ports.
struct Ports(Define);

impl Node for Ports {
    fn display_name(&self) -> String {
        "Ports".into()
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        (self.0)(context);
    }
}

/// `in0`, `in1`, … as many as its option says, of the type its other option says.
struct Counted;

impl Node for Counted {
    fn display_name(&self) -> String {
        "Counted".into()
    }

    fn define_options(&self, context: &mut OptionDefinitionContext) {
        context
            .add_option("count", TypeHandle::INT)
            .with_default_value(2);
        context
            .add_option("text", TypeHandle::BOOL)
            .show_in_node_only();
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        let count = context.option("count").and_then(Value::as_i64);
        let is_text = context.option("text") == Some(&json!(true));
        let data_type = if is_text {
            TypeHandle::STRING
        } else {
            TypeHandle::FLOAT
        };
        for i in 0..count.unwrap_or_default() {
            context.add_input_port(&format!("in{i}"), data_type.clone());
        }
        context.add_output_port("out", TypeHandle::FLOAT);
    }
}

struct Previewed;

impl Node for Previewed {
    fn display_name(&self) -> String {
        "Previewed".into()
    }

    fn node_width(&self) -> f32 {
        40.0
    }

    fn has_preview(&self) -> bool {
        true
    }

    fn is_preview_expanded_by_default(&self) -> bool {
        false
    }
}

const VEC3: TypeHandle = TypeHandle::of("Vec3");

struct TestGraph {
    name: &'static str,
    types: TypeHandles,
    nodes: Vec<NodeType>,
    accepts: Vec<Rc<dyn Graph>>,
    kinds: Vec<VariableKind>,
    portals: bool,
    subgraphs: bool,
    container: bool,
}

fn add(context: &mut PortDefinitionContext<'_>) {
    context
        .add_input_port("a", TypeHandle::FLOAT)
        .with_default_value(1.0);
    context.add_input_port("b", TypeHandle::FLOAT);
    context.add_output_port("out", TypeHandle::FLOAT);
}

fn step(context: &mut PortDefinitionContext<'_>) {
    context.add_input_port("in", TypeHandle::EXECUTION_FLOW);
    context.add_output_port("then", TypeHandle::EXECUTION_FLOW);
}

fn text(context: &mut PortDefinitionContext<'_>) {
    context.add_input_port("in", TypeHandle::STRING);
    context.add_output_port("out", TypeHandle::STRING);
}

fn place(context: &mut PortDefinitionContext<'_>) {
    context.add_input_port("pos", VEC3);
    context.add_output_port("pos", VEC3);
}

fn broken(context: &mut PortDefinitionContext<'_>) {
    context.add_input_port("a.b", TypeHandle::FLOAT);
    context.add_input_port("option_x", TypeHandle::FLOAT);
    context.add_input_port("fine", TypeHandle::FLOAT);
    context.add_input_port("fine", TypeHandle::INT);
}

impl TestGraph {
    fn new(name: &'static str) -> Self {
        let mut types = TypeHandles::with_builtins();
        let zero = json!([0.0, 0.0, 0.0]);
        types.register(VEC3, TypeInfo::new(TypeDesc::Named("Vec3"), "Vec3", zero));
        Self {
            name,
            types,
            nodes: vec![
                NodeType::new("Add", Ports(add)),
                NodeType::new("Step", Ports(step)),
                NodeType::new("Text", Ports(text)),
                NodeType::new("Place", Ports(place)),
                NodeType::new("Nothing", Ports(|_| {})),
                NodeType::new("Counted", Counted),
                NodeType::new("Previewed", Previewed),
                NodeType::context("Pass", Ports(step)),
                NodeType::block("Blend", Ports(add), &["Pass"]),
                NodeType::block("Stray", Ports(add), &["Elsewhere"]),
            ],
            accepts: Vec::new(),
            kinds: vec![VariableKind::Input, VariableKind::Output],
            portals: true,
            subgraphs: true,
            container: false,
        }
    }

    fn without(mut self, class: &str) -> Self {
        self.nodes.retain(|node| node.name != class);
        self
    }

    fn model(self) -> GraphModel {
        GraphModel::new(Rc::new(self))
    }
}

impl Graph for TestGraph {
    fn name(&self) -> &str {
        self.name
    }

    fn support_nodes(&self) -> &[NodeType] {
        &self.nodes
    }

    fn types(&self) -> &TypeHandles {
        &self.types
    }

    fn subgraph_variable_kinds(&self) -> &[VariableKind] {
        &self.kinds
    }

    fn subgraph_types(&self) -> Vec<Rc<dyn Graph>> {
        self.accepts.clone()
    }

    fn is_container_graph(&self) -> bool {
        self.container
    }

    fn allow_portal_creation(&self) -> bool {
        self.portals
    }

    fn allow_subgraph_creation(&self) -> bool {
        self.subgraphs
    }

    fn can_expand_port(&self, port: &PortModel) -> bool {
        port.data_type == VEC3
    }

    /// Lazily, so that a wire to a part has to ask for it.
    fn define_sub_ports(&self, _port: &PortModel, required: bool) -> Vec<SubPort> {
        let part = |(i, id): (usize, &str)| SubPort {
            id: id.into(),
            data_type: TypeHandle::FLOAT,
            lens: Some(SubPortLens::new(
                move |whole| whole[i].clone(),
                move |whole, part| {
                    let mut whole = whole.clone();
                    whole[i] = part.clone();
                    whole
                },
            )),
        };
        let parts = ["x", "y", "z"].into_iter().enumerate();
        parts.map(part).filter(|_| required).collect()
    }
}

fn graph() -> GraphModel {
    TestGraph::new("Test").model()
}

fn node(graph: &mut GraphModel, class: &str) -> Uuid {
    graph.create_node(class, Vec2::ZERO).unwrap()
}

fn output(node: Uuid, name: &str) -> PortKey {
    PortKey::output(node, name)
}

fn input(node: Uuid, name: &str) -> PortKey {
    PortKey::input(node, name)
}

/// Two `Add`s, and a wire from the first to the second's `a`.
fn pair(graph: &mut GraphModel) -> (Uuid, Uuid, Uuid) {
    let (first, second) = (node(graph, "Add"), node(graph, "Add"));
    let wire = graph.create_wire(&output(first, "out"), &input(second, "a"));
    (first, second, wire.unwrap())
}

fn reload(graph: &GraphModel, kind: TestGraph) -> GraphModel {
    let mut loaded = kind.model();
    loaded.load_value(&graph.to_value());
    check(&loaded);
    loaded
}

fn hints(graph: &GraphModel, port: &PortKey) -> ChangeHints {
    let id = ElementId::Port(port.clone());
    let hints = graph.changes().changed_models.get(&id);
    hints.copied().unwrap_or_default()
}

fn log_of(graph: &GraphModel) -> String {
    let log = graph.diagnostics();
    let messages = log.entries().iter().map(|entry| entry.message.clone());
    messages.collect::<Vec<_>>().join("\n")
}

/// Everything in the graph refers to something in the graph, and the index says what the wires do.
#[track_caller]
fn check(graph: &GraphModel) {
    for wire in graph.wires() {
        for port in [&wire.from, &wire.to] {
            assert!(graph.port(port).is_some(), "{wire:?} ends nowhere");
            assert!(graph.wires_for_port(port).contains(&wire.uid));
        }
        assert!(
            wire.route_via
                .is_none_or(|p| graph.reroute_point(p).is_some())
        );
    }
    let mut indexed = 0;
    for node in graph.nodes.iter() {
        for port in node.all_ports() {
            let wires = graph.wires_for_port(&port.key);
            indexed += wires.len();
            let at_port = |wire: &&WireModel| wire.from == port.key || wire.to == port.key;
            let scanned: HashSet<_> = graph.wires().filter(at_port).map(|w| w.uid).collect();
            assert_eq!(wires.iter().copied().collect::<HashSet<_>>(), scanned);
            assert!(!port.is_missing() || !wires.is_empty(), "{port:?} unused");
            assert_eq!(port.key.node, node.uid);
        }
        for block in node.kind.blocks() {
            let context = graph.node(*block).and_then(|block| block.kind.context());
            assert_eq!(context, Some(node.uid));
        }
        if let Some(declaration) = node.kind.declaration() {
            assert!(graph.element(declaration).is_some());
        }
    }
    assert_eq!(indexed, graph.wires().count() * 2);
    let mut seen = HashSet::new();
    for group in graph.groups.iter() {
        for item in &group.items {
            assert!(graph.element(*item).is_some() && seen.insert(*item));
        }
    }
}

mod elements {
    use super::*;

    #[test]
    fn an_empty_graph_answers_everything_with_nothing() {
        let mut graph = graph();
        let nobody = Uuid::new_v4();
        assert_eq!(graph.nodes().count(), 0);
        assert_eq!(graph.sections().count(), 1, "variables need a place to go");
        assert!(graph.element(nobody).is_none() && graph.title(nobody).is_none());
        assert_eq!(graph.capabilities(nobody), Capabilities::NONE);
        assert!(graph.contextual_menu_items(nobody).is_empty());
        assert!(graph.wires_for_port(&output(nobody, "out")).is_empty());
        assert!(graph.visible_ports(nobody, PortDirection::Input).is_empty());

        graph.delete_elements(&[nobody]);
        assert!(!graph.define_node(nobody));
        assert!(!graph.set_position(nobody, Vec2::ONE) && !graph.rename(nobody, "x"));
        assert!(!graph.set_wire_port(nobody, WireSide::To, &input(nobody, "a")));
        assert!(graph.changes().is_empty() && !graph.is_dirty());
        assert!(graph.diagnostics().is_empty());

        let copied = graph.copy_elements(&[nobody]);
        assert!(!graph.can_paste(&copied));
        assert_eq!(
            graph.paste_elements(&copied, Vec2::ZERO, &|_| true),
            PasteResult::default()
        );
        assert!(graph.extract_to_local_subgraph(&[]).is_none());
        assert_eq!(
            reload(&graph, TestGraph::new("Test")).to_value(),
            graph.to_value()
        );
    }

    #[test]
    fn a_node_is_defined_when_it_is_added() {
        let mut graph = graph();
        let node = node(&mut graph, "Add");
        let model = graph.node(node).unwrap();
        let names: Vec<_> = model.all_ports().map(|port| port.id.as_str()).collect();
        assert_eq!(names, ["a", "b", "out"]);
        assert_eq!(graph.port_value(&input(node, "a")), Some(json!(1.0)));
        assert_eq!(graph.port_value(&output(node, "out")), None);

        let changes = graph.take_changes();
        assert!(changes.new_models.contains(&ElementId::Model(node)));
        assert!(
            changes
                .new_models
                .contains(&ElementId::Port(input(node, "a")))
        );
        assert!(graph.changes().is_empty());
        assert!(graph.create_node("Unheard of", Vec2::ZERO).is_none());
    }

    #[test]
    fn moving_a_node_is_a_change_of_layout() {
        let mut graph = graph();
        let node = node(&mut graph, "Add");
        graph.take_changes();
        graph.mark_saved();

        assert!(graph.set_position(node, Vec2::new(3.0, 4.0)));
        assert!(graph.move_by(node, Vec2::ONE));
        assert_eq!(graph.position(node), Some(Vec2::new(4.0, 5.0)));
        assert_eq!(graph.changes().hints(node), ChangeHints::LAYOUT);
        assert!(graph.is_dirty());

        graph.take_changes();
        assert!(
            !graph.set_position(node, Vec2::new(4.0, 5.0)),
            "it is there"
        );
        assert!(graph.changes().is_empty());

        let fixed = graph.capabilities(node).without(Capabilities::MOVABLE);
        assert!(graph.set_capabilities(node, fixed));
        assert!(!graph.move_by(node, Vec2::ONE));
        assert_eq!(graph.position(node), Some(Vec2::new(4.0, 5.0)));
    }

    #[test]
    fn whatever_is_somewhere_can_be_moved() {
        let mut graph = graph();
        let mat = graph.create_placemat("Mat", Vec2::ZERO, Vec2::splat(50.0));
        let note = graph.create_sticky_note(Vec2::ZERO);
        let point = graph.create_reroute_point(Vec2::ZERO, None);
        for uid in [mat, note, point] {
            graph.take_changes();
            assert!(graph.move_by(uid, Vec2::X));
            assert_eq!(graph.position(uid), Some(Vec2::X));
            assert_eq!(graph.changes().hints(uid), ChangeHints::LAYOUT);
        }
        let group = graph.create_group("Group", &[]);
        assert!(graph.position(group).is_none() && !graph.move_by(group, Vec2::X));
    }

    #[test]
    fn editing_a_node_says_what_changed() {
        let mut graph = graph();
        let node = node(&mut graph, "Previewed");
        assert!(!graph.node(node).unwrap().settings.preview_expanded);
        assert!(
            graph
                .changes()
                .new_models
                .contains(&ElementId::Preview(node))
        );
        graph.take_changes();

        assert!(graph.set_color(node, Some(7)));
        assert_eq!(graph.changes().hints(node), ChangeHints::STYLE);
        assert!(graph.edit_node(node, |node| node.preview_expanded = true));
        let preview = &graph.changes().changed_models[&ElementId::Preview(node)];
        assert_eq!(*preview, ChangeHints::DATA);

        assert!(graph.edit_node(node, |node| node.min_width = 10.0));
        assert_eq!(graph.node(node).unwrap().settings.min_width, 40.0);
        assert!(!graph.edit_node(node, |_| {}));
        assert_eq!(graph.title(node).as_deref(), Some("Previewed"));
        graph.edit_node(node, |node| node.title = Some("Mine".into()));
        assert_eq!(graph.title(node).as_deref(), Some("Mine"));
        assert_eq!(graph.title_tooltips(node), ["Mine"]);
    }

    #[test]
    fn a_node_without_ports_is_a_node() {
        let mut graph = graph();
        let empty = node(&mut graph, "Nothing");
        let add = node(&mut graph, "Add");
        assert_eq!(graph.node(empty).unwrap().all_ports().count(), 0);
        assert!(graph.connected_wires(empty).is_empty());
        assert!(
            graph
                .compatible_ports(empty, &output(add, "out"))
                .is_empty()
        );
        assert!(
            graph
                .create_wire(&output(add, "out"), &input(empty, "a"))
                .is_none()
        );
        let loaded = reload(&graph, TestGraph::new("Test"));
        assert!(loaded.node(empty).is_some());
        graph.delete_nodes(&[empty]);
        assert!(graph.node(empty).is_none() && graph.node(add).is_some());
    }

    #[test]
    fn a_definition_that_makes_no_sense_is_reported() {
        let mut kind = TestGraph::new("Test");
        kind.nodes.push(NodeType::new("Broken", Ports(broken)));
        let mut graph = kind.model();
        let node = node(&mut graph, "Broken");
        let ports: Vec<_> = graph.node(node).unwrap().all_ports().collect();
        assert_eq!(ports.len(), 1);
        assert_eq!(ports[0].data_type, TypeHandle::FLOAT, "the first one");
        assert_eq!(graph.diagnostics().entries().len(), 3);
        graph.define_node(node);
        assert_eq!(graph.diagnostics().entries().len(), 3, "each once");
    }

    #[test]
    fn what_a_graph_does_not_allow_is_refused() {
        let mut kind = TestGraph::new("Strict");
        (kind.portals, kind.subgraphs, kind.container) = (false, false, true);
        let mut graph = kind.model();
        assert!(graph.create_portal_declaration("p").is_none());
        let target = SubgraphTarget::External("x".into());
        assert!(graph.create_subgraph_node(target, "", Vec2::ZERO).is_none());
        let infos = |kind| VariableCreationInfos::new("v", TypeHandle::INT, kind);
        assert!(graph.create_variable(infos(VariableKind::Input)).is_none());
        assert!(graph.create_variable(infos(VariableKind::Local)).is_some());

        let add = node(&mut graph, "Add");
        assert!(graph.extract_to_local_subgraph(&[add]).is_none());
        assert!(graph.create_node("Blend", Vec2::ZERO).is_none(), "a block");
        let again = NodeModel::new(graph.node(add).unwrap().kind.clone()).with_uid(add);
        assert_eq!(graph.add_node(again), Err(GraphError::DuplicateUid));
        let kind = NodeKind::Variable {
            declaration: Uuid::new_v4(),
        };
        let lost = graph.add_node(NodeModel::new(kind));
        assert_eq!(lost, Err(GraphError::UnknownDeclaration));
        check(&graph);
    }

    #[test]
    fn the_types_in_use_are_those_of_the_ports() {
        let graph = graph();
        let types = graph.support_types();
        assert!(types.contains(&TypeHandle::EXECUTION_FLOW) && types.contains(&VEC3));
        assert!(!types.contains(&TypeHandle::INT), "only an option has it");
        let library = graph.library_support_types();
        assert!(!library.contains(&TypeHandle::EXECUTION_FLOW) && library.contains(&VEC3));
        assert!(graph.changes().is_empty(), "asking changes nothing");
    }

    #[test]
    fn menus_and_tooltips() {
        let mut graph = graph();
        let node = node(&mut graph, "Add");
        let point = graph.create_reroute_point(Vec2::ZERO, None);
        assert_eq!(graph.contextual_menu_items(node).len(), 18);
        assert_eq!(graph.contextual_menu_items(point).len(), 2);
        let port = graph.port(&input(node, "a")).unwrap();
        assert_eq!(graph.port_tooltips(port), ["a (float)"]);
    }
}

mod wires {
    use super::*;

    #[test]
    fn connecting_and_disconnecting() {
        let mut graph = graph();
        let (first, second, wire) = pair(&mut graph);
        let (from, to) = (output(first, "out"), input(second, "a"));
        assert!(graph.is_connected(&from) && graph.is_connected(&to));
        assert_eq!(graph.connected_ports(&to), [&from]);
        assert_eq!(graph.wire_between(&to, &from), Some(wire));
        assert_eq!(graph.connected_wires(second), [wire]);
        assert_eq!(hints(&graph, &to), ChangeHints::GRAPH_TOPOLOGY);
        check(&graph);

        graph.take_changes();
        graph.delete_wires(&[wire]);
        assert!(!graph.is_connected(&from) && !graph.is_connected(&to));
        assert!(graph.wire(wire).is_none() && graph.wire_between(&from, &to).is_none());
        let deleted = &graph.changes().deleted_models;
        assert!(deleted.contains(&ElementId::Model(wire)));
        assert_eq!(hints(&graph, &from), ChangeHints::GRAPH_TOPOLOGY);
        assert_eq!(graph.port_value(&to), Some(json!(1.0)), "its own again");
        check(&graph);
    }

    #[test]
    fn a_wire_runs_from_output_to_input_however_it_is_drawn() {
        let mut graph = graph();
        let (a, b) = (node(&mut graph, "Add"), node(&mut graph, "Add"));
        let wire = graph
            .create_wire(&input(a, "a"), &output(b, "out"))
            .unwrap();
        let wire = graph.wire(wire).unwrap();
        assert_eq!((&wire.from, &wire.to), (&output(b, "out"), &input(a, "a")));
    }

    #[test]
    fn a_wire_to_a_port_that_does_not_exist_is_not_made() {
        let mut graph = graph();
        let (add, counted) = (node(&mut graph, "Add"), node(&mut graph, "Counted"));
        graph.take_changes();
        let from = output(add, "out");
        let option = graph.node(counted).unwrap().option_key("count");
        assert!(graph.port(&option).is_some());
        for to in [
            input(add, "nowhere"),
            input(Uuid::new_v4(), "a"),
            output(counted, "out"),
            option,
        ] {
            assert!(graph.create_wire(&from, &to).is_none(), "{to:?}");
        }
        assert!(graph.changes().is_empty());
        check(&graph);
    }

    #[test]
    fn moving_an_end() {
        let mut graph = graph();
        let (first, second, wire) = pair(&mut graph);
        let b = input(second, "b");
        assert!(graph.set_wire_port(wire, WireSide::To, &b));
        assert_eq!(graph.connected_ports(&output(first, "out")), [&b]);
        assert!(!graph.is_connected(&input(second, "a")));
        assert!(!graph.set_wire_port(wire, WireSide::To, &b), "it is there");
        assert!(!graph.set_wire_port(wire, WireSide::From, &b), "wrong side");
        assert!(!graph.set_wire_port(wire, WireSide::To, &input(second, "c")));
        check(&graph);
    }

    #[test]
    fn which_ports_go_together() {
        let mut graph = graph();
        let (add, other) = (node(&mut graph, "Add"), node(&mut graph, "Add"));
        let (text, step) = (node(&mut graph, "Text"), node(&mut graph, "Step"));
        let out = output(add, "out");
        assert!(graph.is_compatible_port(&out, &input(other, "a")));
        assert!(graph.is_compatible_port(&input(other, "a"), &out));
        assert!(!graph.is_compatible_port(&out, &input(add, "a")), "itself");
        assert!(!graph.is_compatible_port(&out, &output(other, "out")));
        assert!(!graph.is_compatible_port(&out, &input(text, "in")));
        assert!(!graph.is_compatible_port(&out, &input(step, "in")));
        let fits = graph.compatible_ports(other, &out);
        let fits: Vec<_> = fits.iter().map(|port| port.id.as_str()).collect();
        assert_eq!(fits, ["a", "b"]);
    }

    #[test]
    fn a_cycle_is_a_graph_like_any_other() {
        let mut graph = graph();
        let (first, second, there) = pair(&mut graph);
        let back = graph.create_wire(&output(second, "out"), &input(first, "a"));
        let itself = graph.create_wire(&output(first, "out"), &input(first, "b"));
        let (back, itself) = (back.unwrap(), itself.unwrap());
        assert_eq!(graph.connected_wires(first).len(), 3, "each once");
        check(&graph);

        let mut loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(loaded.wires().count(), 3);
        graph.define_node(first);
        assert_eq!(graph.wires().count(), 3);

        for graph in [&mut graph, &mut loaded] {
            graph.delete_nodes(&[first]);
            assert!(
                [there, back, itself]
                    .iter()
                    .all(|w| graph.wire(*w).is_none())
            );
            assert!(!graph.is_connected(&output(second, "out")));
            check(graph);
        }
    }

    #[test]
    fn the_flow_leaves_in_the_order_it_is_saved_in() {
        let mut graph = graph();
        let start = node(&mut graph, "Step");
        let mut steps = Vec::new();
        for _ in 0..3 {
            // A wire in between that the order is not about.
            pair(&mut graph);
            let next = node(&mut graph, "Step");
            let wire = graph.create_wire(&output(start, "then"), &input(next, "in"));
            steps.push(wire.unwrap());
        }
        let then = output(start, "then");
        assert!(graph.reorder_wire(steps[2], ReorderType::First));
        let ordered = [steps[2], steps[0], steps[1]];
        assert_eq!(graph.wires_for_port(&then), ordered);
        assert!(
            graph
                .changes()
                .hints(steps[0])
                .has_any(ChangeHints::GRAPH_TOPOLOGY)
        );
        let loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(loaded.wires_for_port(&then), ordered);

        let (_, _, value) = pair(&mut graph);
        assert!(!graph.reorder_wire(value, ReorderType::First));
        assert!(!graph.reorder_wire(start, ReorderType::First), "no wire");
        check(&graph);
    }

    /// Three wires from one output, all through one point, the last two through another after it.
    fn fan(graph: &mut GraphModel) -> (Uuid, [Uuid; 3], Uuid, Uuid) {
        let from = node(graph, "Add");
        let wires = [(); 3].map(|()| {
            let to = node(graph, "Add");
            let wire = graph.create_wire(&output(from, "out"), &input(to, "a"));
            wire.unwrap()
        });
        let trunk = graph.create_reroute_point(Vec2::X, None);
        let branch = graph.create_reroute_point(Vec2::Y, Some(trunk));
        assert!(graph.set_route(wires[0], Some(trunk)));
        assert!(graph.set_route(wires[1], Some(branch)));
        assert!(graph.set_route(wires[2], Some(branch)));
        (from, wires, trunk, branch)
    }

    #[test]
    fn reroute_points_are_shared_and_change_nothing_else() {
        let mut graph = graph();
        let (from, wires, trunk, branch) = fan(&mut graph);
        assert_eq!(graph.wire_reroute_points(wires[1]), [trunk, branch]);
        assert_eq!(graph.wires_through(trunk), wires);
        assert_eq!(graph.wires_through(branch), wires[1..]);
        assert_eq!(graph.reroute_source(branch), Some(&output(from, "out")));
        assert_eq!(graph.connected_ports(&output(from, "out")).len(), 3);

        // Before the branch it bends both, after it only the one.
        let bend = graph.insert_reroute_point(wires[1], 1, Vec2::ONE).unwrap();
        assert_eq!(graph.wire_reroute_points(wires[2]), [trunk, bend, branch]);
        let end = graph.insert_reroute_point(wires[1], 9, Vec2::ONE).unwrap();
        assert_eq!(graph.wires_through(end), [wires[1]]);

        let loaded = reload(&graph, TestGraph::new("Test"));
        for wire in wires {
            let points = graph.wire_reroute_points(wire);
            assert_eq!(loaded.wire_reroute_points(wire), points);
        }
        assert_eq!(loaded.position(trunk), Some(Vec2::X));
    }

    #[test]
    fn reroute_points_cannot_go_round() {
        let mut graph = graph();
        let (_, wires, trunk, branch) = fan(&mut graph);
        assert!(!graph.set_upstream(trunk, Some(branch)));
        assert!(!graph.set_upstream(trunk, Some(trunk)));
        assert!(!graph.set_upstream(trunk, Some(Uuid::new_v4())));
        assert!(!graph.set_route(wires[0], Some(wires[1])), "no point");
        assert_eq!(graph.reroute_chain(Some(branch)), [trunk, branch]);

        // Nor when a save says they do.
        let mut saved = graph.to_value();
        saved["reroutePoints"][0]["upstream"] = json!(branch);
        graph.load_value(&saved);
        assert_eq!(graph.reroute_points().count(), 2);
        assert_eq!(graph.reroute_chain(Some(trunk)).len(), 2);
        check(&graph);
    }

    #[test]
    fn a_reroute_point_goes_with_its_last_wire() {
        let mut graph = graph();
        let (_, wires, trunk, branch) = fan(&mut graph);
        graph.delete_wires(&wires[1..2]);
        assert!(graph.reroute_point(branch).is_some());
        graph.delete_wires(&wires[2..]);
        assert!(graph.reroute_point(branch).is_none());
        assert!(graph.reroute_point(trunk).is_some());
        assert!(
            graph
                .changes()
                .deleted_models
                .contains(&ElementId::Model(branch))
        );
    }

    #[test]
    fn deleting_a_reroute_point_closes_the_gap() {
        let mut graph = graph();
        let (_, wires, trunk, branch) = fan(&mut graph);
        graph.delete_elements(&[trunk]);
        assert_eq!(graph.wires().count(), 3);
        assert!(graph.wire_reroute_points(wires[0]).is_empty());
        assert_eq!(graph.wire_reroute_points(wires[1]), [branch]);
        graph.delete_elements(&[branch]);
        assert!(graph.wire(wires[1]).unwrap().route_via.is_none());
        check(&graph);
    }

    #[test]
    fn a_branch_can_be_taken_to_another_source() {
        let mut graph = graph();
        let (from, wires, trunk, branch) = fan(&mut graph);
        let other = node(&mut graph, "Add");
        assert!(!graph.set_reroute_source(branch, &input(other, "a")));
        assert!(graph.set_reroute_source(branch, &output(other, "out")));
        assert_eq!(graph.wires_for_port(&output(from, "out")), &wires[..1]);
        assert_eq!(graph.wires_for_port(&output(other, "out")), &wires[1..]);
        assert_eq!(graph.wire_reroute_points(wires[1]), [branch]);
        assert_eq!(graph.wires_through(trunk), wires[..1]);
        check(&graph);
    }
}

mod definition {
    use super::*;

    /// A `Counted` whose `in0` and `in1` an `Add` is connected to.
    fn counted(graph: &mut GraphModel) -> (Uuid, Uuid, [Uuid; 2]) {
        let (from, to) = (node(graph, "Add"), node(graph, "Counted"));
        let mut wire = |name| {
            let wire = graph.create_wire(&output(from, "out"), &input(to, name));
            wire.unwrap()
        };
        let wires = [wire("in0"), wire("in1")];
        (from, to, wires)
    }

    fn set_option(graph: &mut GraphModel, node: Uuid, name: &str, value: Value) {
        let key = graph.node(node).unwrap().option_key(name);
        assert!(graph.set_port_value(&key, &value));
        check(graph);
    }

    #[test]
    fn an_option_decides_the_ports() {
        let mut graph = graph();
        let node = node(&mut graph, "Counted");
        assert_eq!(
            graph.node(node).unwrap().ports(PortDirection::Input).len(),
            2
        );
        graph.take_changes();
        set_option(&mut graph, node, "count", json!(4));
        assert_eq!(
            graph.node(node).unwrap().ports(PortDirection::Input).len(),
            4
        );
        let changes = graph.take_changes();
        assert!(
            changes
                .new_models
                .contains(&ElementId::Port(input(node, "in3")))
        );
        assert!(changes.hints(node).has_any(ChangeHints::GRAPH_TOPOLOGY));

        set_option(&mut graph, node, "count", json!(0));
        assert!(
            graph
                .node(node)
                .unwrap()
                .ports(PortDirection::Input)
                .is_empty()
        );
        let deleted = &graph.changes().deleted_models;
        assert!(deleted.contains(&ElementId::Port(input(node, "in0"))));

        let key = graph.node(node).unwrap().option_key("count");
        assert!(!graph.set_port_value(&key, &json!("many")));
        assert_eq!(graph.port_value(&key), Some(json!(0)));
        let loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(loaded.port_value(&key), Some(json!(0)));
    }

    #[test]
    fn a_port_that_goes_away_leaves_its_wire_and_value_waiting() {
        let mut graph = graph();
        let (_, node, wires) = counted(&mut graph);
        let port = input(node, "in1");
        assert!(graph.set_port_value(&port, &json!(9.0)));

        set_option(&mut graph, node, "count", json!(1));
        assert!(graph.port(&port).unwrap().is_missing());
        assert_eq!(graph.wires_for_port(&port), [wires[1]]);
        assert!(log_of(&graph).contains("Missing port in1 on node Counted"));

        set_option(&mut graph, node, "count", json!(2));
        assert!(!graph.port(&port).unwrap().is_missing());
        assert_eq!(graph.wires_for_port(&port), [wires[1]]);
        assert_eq!(graph.port_value(&port), Some(json!(9.0)));
        assert!(graph.diagnostics().is_empty());

        // Without the wire there is nothing to wait for.
        set_option(&mut graph, node, "count", json!(1));
        graph.take_changes();
        graph.delete_wires(&[wires[1]]);
        assert!(graph.port(&port).is_none());
        assert!(
            graph
                .changes()
                .deleted_models
                .contains(&ElementId::Port(port))
        );
        check(&graph);
    }

    #[test]
    fn a_missing_port_survives_a_save() {
        let mut graph = graph();
        let (_, node, wires) = counted(&mut graph);
        set_option(&mut graph, node, "count", json!(1));
        let mut loaded = reload(&graph, TestGraph::new("Test"));
        let port = input(node, "in1");
        assert!(loaded.port(&port).unwrap().is_missing());
        assert_eq!(loaded.wires_for_port(&port), [wires[1]]);
        set_option(&mut loaded, node, "count", json!(2));
        assert!(!loaded.port(&port).unwrap().is_missing());
        assert_eq!(loaded.wires_for_port(&port), [wires[1]]);
    }

    #[test]
    fn a_port_that_changes_type_parks_the_wires_it_cannot_take() {
        let mut graph = graph();
        let (_, node, wires) = counted(&mut graph);
        set_option(&mut graph, node, "text", json!(true));
        assert!(!graph.is_connected(&input(node, "in0")));
        assert_eq!(
            graph.wires_for_port(&input(node, "in0!missing")),
            [wires[0]]
        );
        assert_eq!(graph.wires().count(), 2);

        // And after a save too.
        let mut loaded = reload(&graph, TestGraph::new("Test"));
        for graph in [&mut graph, &mut loaded] {
            assert_eq!(
                graph.wires_for_port(&input(node, "in1!missing")),
                [wires[1]]
            );
            set_option(graph, node, "text", json!(false));
            assert_eq!(graph.wires_for_port(&input(node, "in0")), [wires[0]]);
            assert!(graph.port(&input(node, "in0!missing")).is_none());
        }
    }

    #[test]
    fn a_port_that_changed_type_in_the_file_does_as_well() {
        let mut graph = graph();
        let (from, node, wires) = counted(&mut graph);
        let mut saved = graph.to_value();
        let option = &mut saved["nodes"][1]["inputConstants"]["option_text"];
        assert_eq!(option["value"], json!(false));
        option["value"] = json!(true);
        graph.load_value(&saved);
        check(&graph);
        assert_eq!(
            graph.wires_for_port(&input(node, "in0!missing")),
            [wires[0]]
        );
        // The other end is what it was, and stays.
        assert_eq!(graph.wires_for_port(&output(from, "out")).len(), 2);

        // A wire that never fitted was somebody's decision.
        let text = super::node(&mut graph, "Text");
        let odd = graph.create_wire(&output(from, "out"), &input(text, "in"));
        let loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(loaded.wires_for_port(&input(text, "in")), [odd.unwrap()]);
    }

    #[test]
    fn a_value_that_cannot_be_read_costs_the_port_its_wires() {
        let mut graph = graph();
        let (first, second, wire) = pair(&mut graph);
        let mut saved = graph.to_value();
        saved["nodes"][1]["inputConstants"]["a"]["value"] = json!({"what": "?"});
        graph.load_value(&saved);
        assert!(graph.wire(wire).is_none());
        assert_eq!(graph.port_value(&input(second, "a")), Some(json!(1.0)));
        assert!(log_of(&graph).contains("could not be read, and its wires were dropped"));
        assert!(graph.node(first).is_some());
        check(&graph);
    }

    #[test]
    fn parts_of_a_port_are_ports_while_they_are_needed() {
        let mut graph = graph();
        let (add, place) = (node(&mut graph, "Add"), node(&mut graph, "Place"));
        let (pos, x) = (input(place, "pos"), input(place, "x.pos"));
        assert!(graph.port(&pos).unwrap().expandable && graph.port(&x).is_none());
        assert!(!graph.set_port_expanded(&input(add, "a"), true));

        assert!(graph.set_port_expanded(&pos, true));
        let shown = graph.visible_ports(place, PortDirection::Input);
        let shown: Vec<_> = shown.iter().map(|port| port.key.name.as_str()).collect();
        assert_eq!(shown, ["pos", "x.pos", "y.pos", "z.pos"]);

        assert!(graph.set_port_value(&x, &json!(2.0)));
        assert_eq!(graph.port_value(&pos), Some(json!([2.0, 0.0, 0.0])));
        assert!(!graph.set_port_value(&x, &json!("far")));
        assert!(graph.set_port_value(&pos, &json!([5.0, 6.0, 7.0])));
        assert_eq!(graph.port_value(&x), Some(json!(5.0)));

        let wire = graph.create_wire(&output(add, "out"), &x).unwrap();
        assert!(graph.set_port_expanded(&pos, false));
        let shown = graph.visible_ports(place, PortDirection::Input);
        assert_eq!(shown.len(), 2, "a wire keeps its part in sight");
        check(&graph);

        let loaded = reload(&graph, TestGraph::new("Test"));
        assert!(!loaded.port(&x).unwrap().is_missing());
        assert_eq!(loaded.wires_for_port(&x), [wire]);
        assert!(loaded.port(&output(place, "x.pos")).is_none());

        graph.take_changes();
        graph.delete_wires(&[wire]);
        assert_eq!(
            graph.changes().hints(place),
            ChangeHints::DATA,
            "draw it anew"
        );
        assert_eq!(graph.visible_ports(place, PortDirection::Input).len(), 1);
    }

    #[test]
    fn a_variable_that_turns_round_loses_its_wires() {
        let mut graph = graph();
        let add = node(&mut graph, "Add");
        let infos = VariableCreationInfos::new("v", TypeHandle::FLOAT, VariableKind::Input);
        let variable = graph.create_variable(infos).unwrap();
        let node = graph.create_variable_node(variable, Vec2::ZERO).unwrap();
        let wire = graph.create_wire(&output(node, "main"), &input(add, "a"));
        assert!(wire.is_some());
        graph.edit_variable(variable, |v| v.modifiers = ModifierFlags::Write);
        assert_eq!(graph.wires().count(), 0);
        assert!(graph.port(&output(node, "main")).is_none());
        assert!(graph.port(&input(node, "main")).is_some());
        check(&graph);
    }
}

mod declarations {
    use super::*;

    fn variable(graph: &mut GraphModel, name: &str, kind: VariableKind) -> Uuid {
        let infos = VariableCreationInfos::new(name, TypeHandle::FLOAT, kind);
        graph.create_variable(infos).unwrap()
    }

    #[test]
    fn a_variable_brings_its_nodes_along() {
        let mut graph = graph();
        let speed = variable(&mut graph, "speed", VariableKind::Local);
        let node = graph.create_variable_node(speed, Vec2::ZERO).unwrap();
        assert_eq!(graph.title(node).as_deref(), Some("speed"));
        assert!(!graph.is_variable_used(speed));
        let add = super::node(&mut graph, "Add");
        let wire = graph.create_wire(&output(node, "main"), &input(add, "a"));
        assert!(graph.is_variable_used(speed));
        graph.take_changes();

        assert!(graph.rename(speed, "pace"));
        assert_eq!(graph.title(node).as_deref(), Some("pace"));
        assert_eq!(graph.changes().hints(node), ChangeHints::STYLE);
        assert!(graph.set_variable_value(speed, &json!(3.5)));
        assert!(!graph.set_variable_value(speed, &json!("fast")));

        graph.edit_variable(speed, |v| v.data_type = TypeHandle::STRING);
        let initial = graph.variable(speed).unwrap().initialization.clone();
        assert_eq!(initial.unwrap().value, json!(""));
        let port = graph.port(&output(node, "main")).unwrap();
        assert_eq!(port.data_type, TypeHandle::STRING);
        let parked = graph.wires_for_port(&output(node, "main!missing"));
        assert_eq!(parked, [wire.unwrap()]);
        check(&graph);

        graph.delete_elements(&[speed]);
        assert!(graph.variable(speed).is_none() && graph.node(node).is_none());
        assert!(graph.node(add).is_some() && graph.wires().count() == 0);
        assert!(graph.sections().next().unwrap().items.is_empty());
        check(&graph);
    }

    #[test]
    fn what_cannot_be_deleted_keeps_what_it_needs() {
        let mut graph = graph();
        let kept = variable(&mut graph, "kept", VariableKind::Local);
        let node = graph.create_variable_node(kept, Vec2::ZERO).unwrap();
        let (first, _, wire) = pair(&mut graph);
        graph.set_capabilities(kept, Capabilities::NONE);
        graph.set_capabilities(first, Capabilities::NONE);
        graph.delete_elements(&[kept, first]);
        assert!(graph.variable(kept).is_some() && graph.node(node).is_some());
        assert!(graph.node(first).is_some() && graph.wire(wire).is_some());
        check(&graph);
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let mut graph = graph();
        let kind = VariableKind::Local;
        let uids = [(); 3].map(|()| variable(&mut graph, "v", kind));
        let names = uids.map(|uid| graph.variable(uid).unwrap().name.clone());
        assert_eq!(names, ["v", "v.0", "v.1"]);
        let again = VariableCreationInfos {
            uid: Some(uids[0]),
            ..Default::default()
        };
        assert!(graph.create_variable(again).is_none());
    }

    #[test]
    fn groups_hold_variables_and_each_other() {
        let mut graph = graph();
        let [a, b] = ["a", "b"].map(|n| variable(&mut graph, n, VariableKind::Local));
        let section = graph.sections().next().unwrap().uid;
        let outer = graph.create_group("outer", &[a]);
        let inner = graph.create_group("inner", &[]);
        assert!(graph.insert_item(outer, inner, Some(0)));
        assert!(graph.insert_item(inner, b, None));
        assert_eq!(graph.group(outer).unwrap().items, [inner, a]);
        assert!(graph.is_in_group(b, outer) && !graph.is_in_group(a, inner));
        assert_eq!(graph.section(b), Some(section));
        assert_eq!(graph.parent_group(outer), Some(section));

        assert!(!graph.insert_item(inner, outer, None), "into itself");
        assert!(!graph.insert_item(outer, outer, None));
        assert!(!graph.insert_item(outer, section, None));
        assert!(!graph.insert_item(outer, Uuid::new_v4(), None));
        check(&graph);

        let mut loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(loaded.group(outer), graph.group(outer));
        assert_eq!(loaded.group(inner), graph.group(inner));

        loaded.delete_elements(&[outer]);
        assert!(loaded.group(outer).is_none() && loaded.group(inner).is_none());
        assert_eq!(loaded.variables().count(), 0, "with what was in it");
        loaded.delete_elements(&[section]);
        assert_eq!(loaded.sections().count(), 1, "that one stays");
        check(&loaded);
    }

    #[test]
    fn what_cannot_be_deleted_outlives_its_group() {
        let mut graph = graph();
        let kept = variable(&mut graph, "kept", VariableKind::Local);
        let group = graph.create_group("group", &[kept]);
        graph.set_capabilities(kept, Capabilities::NONE);
        graph.delete_elements(&[group]);
        assert!(graph.group(group).is_none() && graph.variable(kept).is_some());
        assert!(graph.section(kept).is_some());
        check(&graph);
    }

    #[test]
    fn a_wire_cut_in_two_is_still_one_connection() {
        let mut graph = graph();
        let from = node(&mut graph, "Add");
        let mut cut = |to: &str, entries: &mut _| {
            let to = input(node(&mut graph, "Add"), to);
            let wire = graph.create_wire(&output(from, "out"), &to).unwrap();
            let (left, right) = (Vec2::X, Vec2::Y);
            let ends = graph.create_portals_from_wire(wire, left, right, 10.0, entries);
            (to, ends.unwrap())
        };
        let mut entries = Default::default();
        let (first, (entry, exit)) = cut("b", &mut entries);
        let (second, (same_entry, _)) = cut("a", &mut entries);
        assert_eq!(entry, same_entry, "one entry for the output");
        assert_eq!(graph.position(exit), Some(Vec2::new(0.0, 11.0)));
        assert_eq!(graph.title(exit).as_deref(), Some("Ports - out"));
        let out = output(from, "out");
        assert_eq!(graph.connected_ports(&out), [&input(entry, "")]);
        let far = graph.connected_ports_through_portals(&out);
        assert_eq!(far, [first.clone(), second]);
        assert_eq!(graph.connected_ports_through_portals(&first), [out]);
        assert!(graph.can_revert_to_wire(entry) && graph.can_revert_to_wire(exit));
        assert!(!graph.can_create_opposite_portal(exit));
        assert!(graph.can_have_another_portal(exit) && !graph.can_have_another_portal(entry));
        assert!(!graph.is_compatible_port(&output(exit, ""), &input(entry, "")));

        assert!(graph.rename(exit, "tunnel"));
        assert_eq!(graph.title(entry).as_deref(), Some("tunnel"));
        let loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(loaded.to_value(), graph.to_value());

        graph.delete_elements(&[entry]);
        assert_eq!(graph.portals().count(), 1, "the exits still have it");
        assert!(!graph.can_revert_to_wire(exit));
        let exits = graph.exit_portals(graph.portals().next().unwrap().uid);
        graph.delete_elements(&exits);
        assert_eq!(graph.portals().count(), 0);
        check(&graph);
    }

    #[test]
    fn a_portal_that_leads_into_itself_leads_nowhere() {
        let mut graph = graph();
        let portal = graph.create_portal_declaration("loop").unwrap();
        let mut end = |side| {
            let data_type = TypeHandle::FLOAT;
            graph.create_portal_node(side, portal, data_type, Vec2::ZERO)
        };
        let entry = end(PortDirection::Input).unwrap();
        let exit = end(PortDirection::Output).unwrap();
        graph
            .create_wire(&output(exit, ""), &input(entry, ""))
            .unwrap();
        let add = node(&mut graph, "Add");
        graph
            .create_wire(&output(add, "out"), &input(entry, ""))
            .unwrap();
        let far = graph.connected_ports_through_portals(&output(add, "out"));
        assert!(far.is_empty());
    }

    #[test]
    fn blocks_live_in_their_context() {
        let mut graph = graph();
        let pass = node(&mut graph, "Pass");
        let add = node(&mut graph, "Add");
        assert_eq!(graph.support_blocks(pass), ["Blend"]);
        let refused = Err(GraphError::BlockNotAccepted);
        assert_eq!(graph.insert_block(pass, "Stray", None), refused);
        assert_eq!(graph.insert_block(add, "Blend", None), refused);
        graph.take_changes();
        let last = graph.insert_block(pass, "Blend", None).unwrap();
        let first = graph.insert_block(pass, "Blend", Some(0)).unwrap();
        assert_eq!(graph.node(pass).unwrap().kind.blocks(), [first, last]);
        assert_eq!(graph.nodes().count(), 2, "not on the canvas");
        assert!(!graph.changes().new_models.contains(&ElementId::Model(last)));
        assert_eq!(graph.changes().hints(pass), ChangeHints::GRAPH_TOPOLOGY);

        let between = graph.create_wire(&output(first, "out"), &input(last, "a"));
        let into = graph.create_wire(&output(add, "out"), &input(first, "a"));
        assert!(between.is_some() && into.is_some());
        assert!(graph.move_block(first, 1) && !graph.move_block(first, 2));
        assert_eq!(graph.node(pass).unwrap().kind.blocks(), [last, first]);
        assert!(!graph.move_by(first, Vec2::X));

        let loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(loaded.to_value(), graph.to_value());

        let copied = graph.copy_elements(&[pass, first]);
        let pasted = graph.paste_elements(&copied, Vec2::X, &|_| true);
        assert_eq!(pasted.elements.len(), 1);
        let copy = graph.node(pasted.elements[0]).unwrap();
        assert_eq!(
            copy.kind.blocks(),
            [pasted.nodes[&last], pasted.nodes[&first]]
        );
        let copy = input(pasted.nodes[&last], "a");
        assert_eq!(
            graph.connected_ports(&copy),
            [&output(pasted.nodes[&first], "out")]
        );
        check(&graph);

        graph.delete_elements(&[last]);
        assert_eq!(graph.node(pass).unwrap().kind.blocks(), [first]);
        graph.delete_elements(&[pass]);
        assert!(graph.node(first).is_none());
        check(&graph);
    }
}

mod saving {
    use super::*;

    /// One of everything.
    fn full(graph: &mut GraphModel) {
        let (first, _, wire) = pair(graph);
        graph.insert_reroute_point(wire, 0, Vec2::ONE);
        graph.set_port_value(&input(first, "b"), &json!(0.1));
        graph.rename(first, "named");
        graph.set_color(first, Some(-3));
        let infos = VariableCreationInfos::new("v", TypeHandle::INT, VariableKind::Output);
        let variable = graph.create_variable(infos).unwrap();
        graph.set_variable_value(variable, &json!(12));
        graph.edit_variable(variable, |v| v.description = "what for".into());
        graph.create_variable_node(variable, Vec2::X);
        graph.create_constant_node(TypeHandle::STRING, json!("text"), Vec2::Y);
        graph.create_group("group", &[variable]);
        let pass = node(graph, "Pass");
        graph.insert_block(pass, "Blend", None).unwrap();
        let mat = graph.create_placemat("mat", Vec2::X, Vec2::ONE);
        graph.edit_placemat(mat, |mat| mat.z_order = 2);
        let note = graph.create_sticky_note(Vec2::ONE);
        graph.edit_sticky_note(note, |note| note.content = "hi".into());
        let inner = graph.create_local_subgraph(None).unwrap();
        let inner = graph.add_local_subgraph(inner);
        graph.create_subgraph_node(SubgraphTarget::Local(inner), "sub", Vec2::ZERO);
    }

    #[test]
    fn everything_comes_back() {
        let mut graph = graph();
        full(&mut graph);
        check(&graph);
        let loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(loaded.to_value(), graph.to_value());
        assert_eq!(loaded.uid(), graph.uid());
        assert!(loaded.changes().is_empty() && !loaded.is_dirty());
        assert!(loaded.diagnostics().is_empty(), "{}", log_of(&loaded));
        let constant = loaded.nodes().find_map(|node| match &node.kind {
            NodeKind::Constant(constant) => Some(constant.value.clone()),
            _ => None,
        });
        assert_eq!(constant, Some(json!("text")));
    }

    #[test]
    fn what_is_too_far_away_for_a_number_is_not_lost() {
        let mut graph = graph();
        full(&mut graph);
        let count = |graph: &GraphModel| {
            let elements = graph.nodes().count() + graph.reroute_points().count();
            elements + graph.placemats().count() + graph.sticky_notes().count()
        };
        // As somebody would write it into the file.
        let mut saved = graph.to_value();
        let mut moved = 0;
        for list in ["nodes", "placemats", "stickyNotes", "reroutePoints"] {
            for element in saved[list].as_array_mut().unwrap() {
                match element.get_mut("position") {
                    Some(position) => position[0] = json!(1e39),
                    None => element["x"] = json!(-1e39),
                }
                moved += 1;
            }
        }
        assert!(moved > 4 && count(&graph) >= moved);

        let mut loaded = TestGraph::new("Test").model();
        for _ in 0..3 {
            loaded.load_value(&saved);
            assert!(loaded.diagnostics().is_empty(), "{}", log_of(&loaded));
            assert_eq!(count(&loaded), count(&graph));
            let note = loaded.sticky_notes().next().unwrap();
            assert_eq!(note.position.x, f32::INFINITY);
            // Into a file and out of it again.
            saved = serde_json::from_str(&loaded.to_value().to_string()).unwrap();
        }
        assert_eq!(saved, loaded.to_value());
    }

    #[test]
    fn loading_replaces_what_was_there() {
        let mut graph = graph();
        let saved = graph.to_value();
        full(&mut graph);
        graph.load_value(&saved);
        assert_eq!(graph.to_value(), saved);
        check(&graph);
    }

    #[test]
    fn undo_is_a_history_of_saves() {
        let mut graph = graph();
        let mut history = HistoryStack::new(10).unwrap();
        history.record(graph.to_value());
        let (first, second, wire) = pair(&mut graph);
        history.record(graph.to_value());
        graph.delete_elements(&[first]);
        history.record(graph.to_value());

        assert!(history.undo());
        graph.load_value(history.current().unwrap());
        assert_eq!(graph.wires_for_port(&input(second, "a")), [wire]);
        assert!(history.undo());
        graph.load_value(history.current().unwrap());
        assert_eq!(graph.nodes().count(), 0);
        assert!(history.redo() && history.redo());
        graph.load_value(history.current().unwrap());
        assert!(graph.node(first).is_none() && graph.node(second).is_some());
        check(&graph);
    }

    #[test]
    fn a_node_of_an_unknown_class_waits_for_it() {
        let mut graph = graph();
        let (first, second, wire) = pair(&mut graph);
        let empty = node(&mut graph, "Nothing");
        graph.set_position(second, Vec2::ONE);
        graph.set_port_value(&input(second, "b"), &json!(6.0));

        // Nobody here knows an `Add`, and nobody ever does.
        let lost = reload(&graph, TestGraph::new("Test").without("Add"));
        let lost = reload(&lost, TestGraph::new("Test").without("Add"));
        let node = lost.node(second).unwrap();
        assert!(matches!(node.kind, NodeKind::Placeholder { .. }));
        assert_eq!(lost.position(second), Some(Vec2::ONE));
        assert_eq!(lost.capabilities(second), Capabilities::PLACEHOLDER);
        assert_eq!(lost.wires_for_port(&input(second, "a")), [wire]);
        assert!(lost.port(&output(first, "out")).unwrap().is_missing());
        assert!(lost.port(&input(second, "b")).is_none(), "nothing shows it");
        assert!(lost.node(empty).is_some());
        assert!(log_of(&lost).contains("class Add could not be loaded"));

        // Somebody does again.
        let found = reload(&lost, TestGraph::new("Test"));
        assert_eq!(found.port_value(&input(second, "b")), Some(json!(6.0)));
        assert_eq!(found.wires_for_port(&input(second, "a")), [wire]);
        assert!(!found.port(&input(second, "a")).unwrap().is_missing());
        assert!(found.diagnostics().is_empty(), "{}", log_of(&found));
    }

    #[test]
    fn a_placeholder_can_be_thrown_away() {
        let mut graph = graph();
        let (first, second, _) = pair(&mut graph);
        let mut lost = reload(&graph, TestGraph::new("Test").without("Add"));
        assert!(!lost.move_by(first, Vec2::ONE));
        lost.define_node(first);
        assert_eq!(lost.wires().count(), 1);
        lost.delete_elements(&[first]);
        assert!(lost.node(first).is_none() && lost.wires().count() == 0);
        assert_eq!(lost.node(second).unwrap().all_ports().count(), 0);
        check(&lost);
    }

    /// A variable with a node that feeds an `Add`, saved without the variable.
    fn without_its_variable(graph: &mut GraphModel) -> (Uuid, Uuid, Uuid, Value) {
        let infos = VariableCreationInfos::new("v", TypeHandle::FLOAT, VariableKind::Local);
        let variable = graph.create_variable(infos).unwrap();
        graph.create_group("folder", &[variable]);
        let node = graph.create_variable_node(variable, Vec2::ONE).unwrap();
        let add = super::node(graph, "Add");
        let wire = graph.create_wire(&output(node, "main"), &input(add, "a"));
        let mut saved = graph.to_value();
        saved["variables"] = json!([]);
        (variable, node, wire.unwrap(), saved)
    }

    #[test]
    fn a_variable_that_is_missing_is_a_placeholder() {
        let mut graph = graph();
        let (variable, node, wire, saved) = without_its_variable(&mut graph);
        graph.load_value(&saved);
        check(&graph);
        let graph = reload(&graph, TestGraph::new("Test"));
        let placeholder = graph.placeholders().next().unwrap();
        assert_eq!(placeholder.uid, variable);
        assert_eq!(placeholder.kind, PlaceholderKind::Variable);
        assert_eq!(placeholder.data.group_name.as_deref(), Some("folder"));
        assert_eq!(placeholder.data.position, Vec2::ONE);
        assert_eq!(graph.capabilities(node), Capabilities::PLACEHOLDER);
        assert_eq!(graph.title(node).as_deref(), Some(""));
        assert_eq!(graph.wires_for_port(&output(node, "main")), [wire]);
        assert_eq!(
            graph.to_value()["variables"],
            json!([]),
            "it does not exist"
        );
        assert!(log_of(&graph).contains("A variable is missing"));
    }

    #[test]
    fn a_variable_that_turns_up_takes_its_place() {
        let mut graph = graph();
        let (variable, node, wire, saved) = without_its_variable(&mut graph);
        graph.load_value(&saved);
        let made = graph.create_variable(VariableCreationInfos {
            name: "v".into(),
            uid: Some(variable),
            ..Default::default()
        });
        assert_eq!(made, Some(variable));
        assert_eq!(graph.placeholders().count(), 0);
        assert!(!graph.port(&output(node, "main")).unwrap().is_missing());
        assert_eq!(graph.wires_for_port(&output(node, "main")), [wire]);
        let folder = graph.parent_group(variable).unwrap();
        assert_eq!(graph.group(folder).unwrap().name, "folder");
        assert!(graph.capabilities(node).has(Capabilities::MOVABLE));
        check(&graph);
    }

    #[test]
    fn a_variable_nobody_waits_for_any_more_is_gone() {
        let mut graph = graph();
        let (variable, node, _, saved) = without_its_variable(&mut graph);
        graph.load_value(&saved);
        graph.delete_elements(&[variable]);
        assert_eq!(graph.placeholders().count(), 0);
        assert!(graph.node(node).is_none() && graph.wires().count() == 0);
        check(&graph);
    }

    #[test]
    fn a_portal_that_is_missing_is_a_placeholder() {
        let mut graph = graph();
        let (first, second, wire) = pair(&mut graph);
        let ends = graph.create_portals_from_wire(
            wire,
            Vec2::ZERO,
            Vec2::ZERO,
            0.0,
            &mut Default::default(),
        );
        let (entry, exit) = ends.unwrap();
        let declaration = graph.portals().next().unwrap().uid;
        let mut saved = graph.to_value();
        let portals = saved["portals"].take();
        saved["portals"] = json!([]);
        graph.load_value(&saved);
        check(&graph);
        let placeholder = graph.placeholders().next().unwrap();
        assert_eq!(placeholder.kind, PlaceholderKind::Portal);
        assert!(graph.port(&input(entry, "")).unwrap().is_missing());
        assert_eq!(graph.wires().count(), 2);

        let mut found = graph.to_value();
        found["portals"] = portals;
        let mut loaded = TestGraph::new("Test").model();
        loaded.load_value(&found);
        let far = loaded.connected_ports_through_portals(&output(first, "out"));
        assert_eq!(far, [input(second, "a")]);

        graph.delete_elements(&[entry, exit]);
        assert!(
            graph.element(declaration).is_none(),
            "with the last of them"
        );
        check(&graph);
    }

    #[test]
    fn a_wire_whose_node_is_missing_is_kept() {
        let mut graph = graph();
        let (first, second, wire) = pair(&mut graph);
        let saved = graph.to_value();
        let mut partial = saved.clone();
        let node = partial["nodes"].as_array_mut().unwrap().remove(1);
        graph.load_value(&partial);
        let mut graph = reload(&graph, TestGraph::new("Test"));
        assert_eq!(graph.wires().count(), 0);
        assert!(graph.node(second).is_none());
        let placeholder = graph.element(wire);
        assert!(matches!(placeholder, Some(ElementRef::Placeholder(_))));
        assert!(!graph.is_connected(&output(first, "out")));

        let mut whole = graph.to_value();
        whole["nodes"].as_array_mut().unwrap().push(node);
        let mut loaded = TestGraph::new("Test").model();
        loaded.load_value(&whole);
        assert_eq!(loaded.wires_for_port(&input(second, "a")), [wire]);

        graph.delete_elements(&[wire]);
        assert_eq!(graph.to_value()["wires"], json!([]));
    }

    #[test]
    fn a_wire_to_a_port_that_is_not_there_makes_one() {
        let mut graph = graph();
        let (first, second, wire) = pair(&mut graph);
        let mut saved = graph.to_value();
        saved["wires"][0]["toPortId"] = json!("c");
        graph.load_value(&saved);
        check(&graph);
        let port = input(second, "c");
        assert!(graph.port(&port).unwrap().is_missing());
        assert_eq!(graph.connected_ports(&port), [&output(first, "out")]);
        assert!(!graph.is_compatible_port(&output(first, "out"), &port));
        graph.delete_wires(&[wire]);
        assert!(
            graph.port(&port).is_none(),
            "it was only there for the wire"
        );
    }

    #[test]
    fn two_elements_with_one_uid_are_told_apart() {
        let mut graph = graph();
        let node = node(&mut graph, "Add");
        let mut saved = graph.to_value();
        let twin = saved["nodes"][0].clone();
        saved["nodes"].as_array_mut().unwrap().push(twin);
        graph.load_value(&saved);
        assert_eq!(graph.nodes().count(), 2);
        assert!(graph.node(node).is_some());
        assert!(log_of(&graph).contains("same uid"));
        check(&graph);
    }

    #[test]
    fn nonsense_does_not_load_and_does_no_harm() {
        let mut graph = graph();
        full(&mut graph);
        let saved = graph.to_value();
        // Every value in the save in turn, replaced by something it is not.
        let mut paths = Vec::new();
        collect(&saved, &mut String::new(), &mut paths);
        assert!(paths.len() > 100);
        let mut load_with = |path: &str, value: Value| {
            let mut saved = saved.clone();
            *saved.pointer_mut(path).unwrap() = value;
            graph.load_value(&saved);
            check(&graph);
            // What came of it is a graph like any other, and what was kept is still kept.
            let once = graph.to_value();
            graph.load_value(&once);
            assert_eq!(graph.to_value(), once, "{path}");
        };
        for path in &paths {
            for nonsense in [Value::Null, json!(-1), json!("?"), json!([[]]), json!({})] {
                load_with(path, nonsense);
            }
        }
        // And every uid in turn, replaced by each of the others.
        let uid_at = |path: &String| {
            let value = saved.pointer(path).filter(|value| value.is_string());
            value.filter(|value| Uuid::deserialize(*value).is_ok())
        };
        let uids: Vec<_> = paths.iter().filter_map(uid_at).collect();
        assert!(uids.len() > 20);
        for path in paths.iter().filter(|path| uid_at(path).is_some()) {
            for uid in &uids {
                load_with(path, (*uid).clone());
            }
        }
        graph.load_value(&json!([]));
    }

    fn collect(value: &Value, path: &mut String, paths: &mut Vec<String>) {
        let children: Vec<(String, &Value)> = match value {
            Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), v)).collect(),
            Value::Array(list) => list
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => Vec::new(),
        };
        for (key, child) in children {
            let length = path.len();
            path.push('/');
            path.push_str(&key);
            paths.push(path.clone());
            collect(child, path, paths);
            path.truncate(length);
        }
    }
}

mod copying {
    use super::*;

    #[test]
    fn a_copy_is_connected_as_the_original_was() {
        let mut graph = graph();
        let (first, second, wire) = pair(&mut graph);
        let outside = node(&mut graph, "Add");
        graph.create_wire(&output(second, "out"), &input(outside, "a"));
        let point = graph.insert_reroute_point(wire, 0, Vec2::ONE).unwrap();
        graph.set_port_value(&input(second, "b"), &json!(4.0));
        let note = graph.create_sticky_note(Vec2::ZERO);

        let copied = graph.copy_elements(&[first, second, note]);
        assert!(graph.can_paste(&copied));
        graph.take_changes();
        let pasted = graph.paste_elements(&copied, Vec2::X, &|_| true);
        assert_eq!((pasted.elements.len(), pasted.skipped.len()), (3, 0));
        let (one, two) = (pasted.nodes[&first], pasted.nodes[&second]);
        assert_eq!(graph.position(one), Some(Vec2::X));
        assert_eq!(graph.port_value(&input(two, "b")), Some(json!(4.0)));
        assert_eq!(
            graph.connected_ports(&input(two, "a")),
            [&output(one, "out")]
        );
        assert!(
            !graph.is_connected(&output(two, "out")),
            "that one led outside"
        );
        assert!(graph.changes().new_models.contains(&ElementId::Model(one)));

        let wire = graph.wires_for_port(&input(two, "a"))[0];
        let points = graph.wire_reroute_points(wire);
        assert_ne!(points, [point]);
        assert_eq!(graph.position(points[0]), Some(Vec2::new(2.0, 1.0)));
        assert_eq!(graph.reroute_points().count(), 2);
        check(&graph);
    }

    #[test]
    fn a_variable_is_the_same_or_one_like_it_or_new() {
        let mut graph = graph();
        let infos = || VariableCreationInfos::new("v", TypeHandle::FLOAT, VariableKind::Local);
        let variable = graph.create_variable(infos()).unwrap();
        let node = graph.create_variable_node(variable, Vec2::ZERO).unwrap();
        let copied = graph.copy_elements(&[node]);
        graph.paste_elements(&copied, Vec2::ZERO, &|_| true);
        assert_eq!(graph.variables().count(), 1);
        assert_eq!(graph.references(variable).len(), 2);

        let mut alike = TestGraph::new("Test").model();
        let theirs = alike.create_variable(infos()).unwrap();
        alike.paste_elements(&copied, Vec2::ZERO, &|_| true);
        assert_eq!(alike.references(theirs).len(), 1);

        let mut other = TestGraph::new("Test").model();
        let text = VariableCreationInfos::new("v", TypeHandle::STRING, VariableKind::Local);
        other.create_variable(text).unwrap();
        other.paste_elements(&copied, Vec2::ZERO, &|_| true);
        assert_eq!(other.variable(variable).unwrap().name, "v.0");
        assert!(other.section(variable).is_some());
        check(&other);
    }

    #[test]
    fn what_the_other_graph_does_not_take_is_skipped() {
        let mut graph = graph();
        let (first, second, _) = pair(&mut graph);
        let text = node(&mut graph, "Text");
        let infos = VariableCreationInfos::new("n", TypeHandle::INT, VariableKind::Local);
        let variable = graph.create_variable(infos).unwrap();
        let number = graph.create_variable_node(variable, Vec2::ZERO).unwrap();
        let portal = graph.create_portal_declaration("p").unwrap();
        let side = PortDirection::Input;
        let portal = graph.create_portal_node(side, portal, TypeHandle::FLOAT, Vec2::ZERO);
        let copied = graph.copy_elements(&[first, second, text, number, portal.unwrap()]);

        let mut kind = TestGraph::new("Narrow").without("Add");
        kind.portals = false;
        let mut narrow = kind.model();
        let pasted = narrow.paste_elements(&copied, Vec2::ZERO, &|_| true);
        assert_eq!(pasted.elements, [pasted.nodes[&text]]);
        assert_eq!(pasted.skipped.len(), 4);
        assert_eq!(pasted.skipped[..2], ["Add", "Add"]);
        assert_eq!(pasted.skipped[2], "n", "no port here has its type");
        assert_eq!((narrow.wires().count(), narrow.variables().count()), (0, 0));
        assert!(!narrow.can_paste(&graph.copy_elements(&[first])));
        check(&narrow);
    }
}

mod subgraphs {
    use super::*;

    /// A graph with an input and an output, and its uid and theirs.
    fn inner(graph: &mut GraphModel) -> (Uuid, Uuid, Uuid) {
        let mut inner = graph.create_local_subgraph(None).unwrap();
        let mut variable = |name, kind| {
            let infos = VariableCreationInfos::new(name, TypeHandle::FLOAT, kind);
            inner.create_variable(infos).unwrap()
        };
        let read = variable("read", VariableKind::Input);
        let write = variable("write", VariableKind::Output);
        variable("own", VariableKind::Local);
        (graph.add_local_subgraph(inner), read, write)
    }

    fn port(node: Uuid, direction: PortDirection, variable: Uuid) -> PortKey {
        PortKey::new(node, direction, variable.to_string())
    }

    #[test]
    fn its_variables_are_the_nodes_ports() {
        let mut graph = graph();
        let (sub, read, write) = inner(&mut graph);
        let target = SubgraphTarget::Local(sub);
        let node = graph.create_subgraph_node(target, "", Vec2::ZERO).unwrap();
        let (into, out) = (
            port(node, PortDirection::Input, read),
            port(node, PortDirection::Output, write),
        );
        assert_eq!(graph.node(node).unwrap().all_ports().count(), 2);
        assert_eq!(graph.port(&into).unwrap().title(), "read");
        assert_eq!(graph.port(&out).unwrap().title(), "write");
        graph.take_changes();

        graph.edit_local_subgraph(sub, |sub| sub.rename(read, "given"));
        assert_eq!(graph.port(&into).unwrap().title(), "given");
        assert!(
            graph
                .changes()
                .hints(node)
                .has_any(ChangeHints::GRAPH_TOPOLOGY)
        );
        graph.edit_local_subgraph(sub, |sub| {
            sub.edit_variable(read, |v| v.data_type = TypeHandle::STRING);
            sub.edit_variable(write, |v| v.modifiers = ModifierFlags::ReadWrite);
        });
        assert_eq!(graph.port(&into).unwrap().data_type, TypeHandle::STRING);
        let both = |suffix, side| PortKey::new(node, side, format!("{write}{suffix}"));
        assert!(graph.port(&both("-in", PortDirection::Input)).is_some());
        assert!(graph.port(&both("-out", PortDirection::Output)).is_some());
        assert!(graph.port(&out).is_none());

        graph.take_changes();
        graph.edit_local_subgraph(sub, |sub| super::node(sub, "Add"));
        assert!(graph.changes().is_empty(), "nothing out here shows that");
        assert!(graph.edit_local_subgraph(node, |_| ()).is_none());

        graph.edit_local_subgraph(sub, |sub| sub.delete_variables(&[read]));
        assert!(graph.port(&into).is_none());
        check(&graph);
        let loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(loaded.to_value(), graph.to_value());
    }

    #[test]
    fn a_subgraph_goes_with_the_last_node_that_shows_it() {
        let mut graph = graph();
        let (sub, ..) = inner(&mut graph);
        let mut show = || {
            let target = SubgraphTarget::Local(sub);
            graph.create_subgraph_node(target, "", Vec2::ZERO).unwrap()
        };
        let (one, two) = (show(), show());
        graph.delete_nodes(&[one]);
        assert!(graph.local_subgraph(sub).is_some());
        graph.delete_nodes(&[two]);
        assert!(graph.local_subgraph(sub).is_none());
    }

    #[test]
    fn an_external_graph_is_asked_for_by_its_path() {
        let mut graph = graph();
        let (read, write, saved) = {
            let mut owner = super::graph();
            let (sub, read, write) = inner(&mut owner);
            let saved = owner.local_subgraph(sub).unwrap().to_value();
            (read, write, saved)
        };
        let file = Rc::new(RefCell::new(Some(saved)));
        let target = SubgraphTarget::External("graphs/a".into());
        let node = graph.create_subgraph_node(target.clone(), "", Vec2::ZERO);
        let node = node.unwrap();
        assert_eq!(graph.node(node).unwrap().all_ports().count(), 0);

        let source = Rc::clone(&file);
        graph.set_resolver(Some(Rc::new(move |path| {
            let saved = source.borrow().clone().filter(|_| path == "graphs/a")?;
            let mut graph = super::graph();
            graph.load_value(&saved);
            Some(Rc::new(graph))
        })));
        graph.update_subgraphs();
        let into = port(node, PortDirection::Input, read);
        assert!(graph.port(&into).is_some());
        assert_eq!(
            graph.with_subgraph(&target, |g| g.variables().count()),
            Some(3)
        );
        let add = super::node(&mut graph, "Add");
        let wire = graph.create_wire(&output(add, "out"), &into).unwrap();

        // The file is saved with another type.
        file.borrow_mut().as_mut().unwrap()["variables"][1]["dataTypeId"] = json!("String");
        graph.redefine_subgraph_nodes_at("graphs/other");
        let out = port(node, PortDirection::Output, write);
        assert_eq!(graph.port(&out).unwrap().data_type, TypeHandle::FLOAT);
        graph.redefine_subgraph_nodes_at("graphs/a");
        assert_eq!(graph.port(&out).unwrap().data_type, TypeHandle::STRING);

        // The file is gone. The node remembers.
        file.replace(None);
        let loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(loaded.wires_for_port(&into), [wire]);
        assert_eq!(loaded.port(&out).unwrap().data_type, TypeHandle::STRING);
        assert_eq!(loaded.to_value(), graph.to_value());
    }

    #[test]
    fn extracting_a_selection_puts_a_node_in_its_place() {
        let mut graph = graph();
        let nodes = [(); 4].map(|()| node(&mut graph, "Add"));
        for (i, uid) in nodes.iter().enumerate() {
            graph.set_position(*uid, Vec2::new(i as f32 * 100.0, 0.0));
        }
        for pair in nodes.windows(2) {
            graph.create_wire(&output(pair[0], "out"), &input(pair[1], "a"));
        }
        let made = graph.extract_to_local_subgraph(&nodes[1..3]).unwrap();
        check(&graph);
        assert_eq!(graph.nodes().count(), 3);
        assert_eq!(graph.position(made), Some(Vec2::new(150.0, 0.0)));
        let [into] = graph.connected_ports(&output(nodes[0], "out"))[..] else {
            panic!("one wire in");
        };
        assert_eq!((into.node, into.direction), (made, PortDirection::Input));
        let [out] = graph.connected_ports(&input(nodes[3], "a"))[..] else {
            panic!("one wire out");
        };
        assert_eq!((out.node, out.direction), (made, PortDirection::Output));

        let inner = &graph.local_subgraphs()[0];
        check(inner);
        assert_eq!((inner.nodes().count(), inner.wires().count()), (4, 3));
        let names: Vec<_> = inner.variables().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["in1", "out1"]);
        let is_add = |node: &&NodeModel| matches!(node.kind, NodeKind::Custom(_));
        let first = inner.nodes().find(is_add).unwrap();
        assert_eq!(first.settings.position, Vec2::new(-50.0, 0.0));
    }

    #[test]
    fn extracting_takes_mats_notes_and_subgraphs_along() {
        let mut graph = graph();
        let (sub, ..) = inner(&mut graph);
        let target = SubgraphTarget::Local(sub);
        let shown = graph.create_subgraph_node(target, "", Vec2::ONE).unwrap();
        let mat = graph.create_placemat("mat", Vec2::ZERO, Vec2::splat(10.0));
        let note = graph.create_sticky_note(Vec2::ZERO);
        assert!(
            graph.extract_to_local_subgraph(&[mat]).is_none(),
            "a node is on it"
        );
        assert_eq!(graph.local_subgraphs().len(), 1, "nothing happened");

        assert!(
            graph
                .extract_to_local_subgraph(&[shown, mat, note])
                .is_some()
        );
        assert_eq!(graph.placemats().count() + graph.sticky_notes().count(), 0);
        let [outer] = graph.local_subgraphs() else {
            panic!("it moved inside");
        };
        assert_eq!(outer.local_subgraphs().len(), 1);
        assert!(graph.local_subgraph(sub).is_none());
        let node = outer.nodes().next().unwrap();
        assert_eq!(node.all_ports().count(), 2, "and is found there");
        assert_eq!(outer.placemats().count() + outer.sticky_notes().count(), 2);
        check(outer);
        let loaded = reload(&graph, TestGraph::new("Test"));
        assert_eq!(
            loaded.to_value(),
            graph.to_value(),
            "a graph in a graph in a graph"
        );
    }

    #[test]
    fn a_context_is_extracted_with_the_wires_of_its_blocks() {
        let mut graph = graph();
        let pass = node(&mut graph, "Pass");
        let mut block = || graph.insert_block(pass, "Blend", None).unwrap();
        let (one, two) = (block(), block());
        let (chosen, outside) = (node(&mut graph, "Add"), node(&mut graph, "Add"));
        for to in [input(two, "a"), input(chosen, "a"), input(outside, "a")] {
            graph.create_wire(&output(one, "out"), &to).unwrap();
        }
        let made = graph.extract_to_local_subgraph(&[pass, chosen]).unwrap();
        let from = graph.connected_ports(&input(outside, "a"));
        assert_eq!(from[0].node, made, "the way out is kept");
        let inner = &graph.local_subgraphs()[0];
        assert_eq!(inner.variables().count(), 1, "and only that has a variable");
        assert_eq!(inner.wires().count(), 3);
        check(inner);
        check(&graph);
    }

    #[test]
    fn a_pasted_subgraph_is_a_graph_of_its_own() {
        let mut graph = graph();
        let (sub, read, _) = inner(&mut graph);
        let target = SubgraphTarget::Local(sub);
        let node = graph.create_subgraph_node(target, "", Vec2::ZERO).unwrap();
        let copied = graph.copy_elements(&[node]);
        let pasted = graph.paste_elements(&copied, Vec2::ZERO, &|_| true);
        let twin = graph.node(pasted.elements[0]).unwrap();
        let NodeKind::Subgraph { target, .. } = &twin.kind else {
            panic!("another kind");
        };
        let SubgraphTarget::Local(copy) = *target else {
            panic!("another place");
        };
        assert_ne!(copy, sub);
        graph.edit_local_subgraph(copy, |sub| sub.delete_variables(&[read]));
        assert_eq!(
            graph.node(pasted.elements[0]).unwrap().all_ports().count(),
            1
        );
        assert_eq!(graph.node(node).unwrap().all_ports().count(), 2);

        // A path is not copied, but it can be refused.
        let target = SubgraphTarget::External("self".into());
        let node = graph
            .create_subgraph_node(target, "round", Vec2::ZERO)
            .unwrap();
        let copied = graph.copy_elements(&[node]);
        let pasted = graph.paste_elements(&copied, Vec2::ZERO, &|path| path != "self");
        assert_eq!(pasted.skipped, ["round"]);
        check(&graph);
    }

    #[test]
    fn a_subgraph_of_another_kind_has_to_be_accepted() {
        let mut open = TestGraph::new("Open");
        open.accepts.push(Rc::new(TestGraph::new("Other")));
        let mut graph = open.model();
        assert!(graph.create_local_subgraph(Some("Unknown")).is_none());
        let sub = graph.create_local_subgraph(Some("Other")).unwrap();
        assert_eq!(sub.graph().name(), "Other");
        let sub = graph.add_local_subgraph(sub);
        let target = SubgraphTarget::Local(sub);
        graph.create_subgraph_node(target, "", Vec2::ZERO).unwrap();

        // One that does not know the kind keeps it for one that does.
        let closed = reload(&graph, TestGraph::new("Open"));
        assert!(closed.local_subgraphs().is_empty());
        assert!(log_of(&closed).contains("unknown kind Other"));
        assert_eq!(closed.to_value(), graph.to_value());
        let mut closed = closed;
        let node = closed.nodes().next().unwrap().uid;
        closed.delete_nodes(&[node]);
        assert!(closed.to_value().get("localSubGraphs").is_none());
    }

    #[test]
    fn a_graph_can_keep_its_variables_to_itself() {
        let mut kind = TestGraph::new("Test");
        kind.kinds = vec![VariableKind::Input];
        let mut graph = kind.model();
        let (sub, read, write) = inner(&mut graph);
        let sub = graph.local_subgraph(sub).unwrap();
        let modifiers = |uid| sub.variable(uid).unwrap().modifiers;
        assert_eq!(modifiers(read), ModifierFlags::Read);
        assert_eq!(modifiers(write), ModifierFlags::None);
    }
}

mod configuring {
    use super::*;

    fn rows(node: &ElementConfigurator) -> ConfiguratorGroup {
        let mut group = ConfiguratorGroup::default();
        node.build_configurator(&mut group);
        group
    }

    #[test]
    fn a_node_is_edited_through_the_configurator() {
        let graph = Rc::new(RefCell::new(graph()));
        let (add, counted) = {
            let mut graph = graph.borrow_mut();
            (node(&mut graph, "Add"), node(&mut graph, "Counted"))
        };
        let node = |element| ElementConfigurator {
            graph: Rc::clone(&graph),
            element,
        };
        assert_eq!(node(counted).configurable_name(), "Counted");
        let group = rows(&node(counted));
        assert!(
            group.find("option_text").is_none(),
            "shown in the node only"
        );
        assert!(group.find("in1").is_some() && group.find("in2").is_none());
        let count = group.find("option_count").unwrap().as_value().unwrap();
        assert_eq!(count.value(), json!(2));

        let undo = count.edit(json!(3)).unwrap();
        assert!(rows(&node(counted)).find("in2").is_some());
        assert!(count.edit(json!("many")).is_none());
        undo.undo();
        assert_eq!(count.value(), json!(2));
        assert!(rows(&node(counted)).find("in2").is_none());

        let (from, to) = (output(add, "out"), input(counted, "in0"));
        graph.borrow_mut().create_wire(&from, &to).unwrap();
        assert!(
            rows(&node(counted)).find("in0").is_none(),
            "a wire brings it"
        );
        assert!(rows(&node(Uuid::new_v4())).find("a").is_none());
    }

    #[test]
    fn so_are_constants_and_variables() {
        let graph = Rc::new(RefCell::new(graph()));
        let (constant, variable) = {
            let mut graph = graph.borrow_mut();
            let infos = VariableCreationInfos::new("v", TypeHandle::INT, VariableKind::Local);
            (
                graph.create_constant_node(TypeHandle::INT, json!(4), Vec2::ZERO),
                graph.create_variable(infos),
            )
        };
        for (element, before) in [(constant, json!(4)), (variable, json!(0))] {
            let element = ElementConfigurator {
                graph: Rc::clone(&graph),
                element: element.unwrap(),
            };
            let group = rows(&element);
            let value = group.find("value").unwrap().as_value().unwrap();
            assert_eq!(value.value(), before);
            graph.borrow_mut().take_changes();
            let undo = value.edit(json!(9)).unwrap();
            assert_eq!(value.value(), json!(9));
            let hints = graph.borrow().changes().hints(element.element);
            assert_eq!(hints, ChangeHints::DATA);
            undo.undo();
            assert_eq!(value.value(), before);
            assert!(value.edit(json!("nine")).is_none());
        }
    }
}

/// Sequences that once lost something or left the graph in pieces.
mod regressions {
    use super::*;
    use crate::configurator::accessors::IConfiguratorAccessor;
    use crate::configurator::core::{Binding, Configurable, Configurator, ConfiguratorKind};
    use crate::configurator::parser::ConfiguratorAccessors;

    fn variable(graph: &mut GraphModel, data_type: TypeHandle, kind: VariableKind) -> Uuid {
        let infos = VariableCreationInfos::new("v", data_type, kind);
        graph.create_variable(infos).unwrap()
    }

    fn set_option(graph: &mut GraphModel, node: Uuid, name: &str, value: Value) {
        let key = graph.node(node).unwrap().option_key(name);
        assert!(graph.set_port_value(&key, &value));
    }

    #[test]
    fn a_block_with_the_uid_of_its_context_or_of_another_block() {
        let mut graph = graph();
        let pass = node(&mut graph, "Pass");
        for _ in 0..2 {
            graph.insert_block(pass, "Blend", None).unwrap();
        }
        let saved = graph.to_value();
        let first = saved["nodes"][0]["blocks"][0]["uid"].clone();
        for uid in [json!(pass), first] {
            let mut saved = saved.clone();
            saved["nodes"][0]["blocks"][1]["uid"] = uid;
            graph.load_value(&saved);
            check(&graph);
            let context = graph.nodes().next().unwrap();
            let blocks: HashSet<_> = context.kind.blocks().iter().collect();
            assert_eq!(blocks.len(), 2);
        }
    }

    /// Extracting does not go through, and leaves the graph as it was.
    #[track_caller]
    fn refuses(graph: &mut GraphModel, selection: &[Uuid]) {
        let before = graph.to_value();
        assert_eq!(graph.extract_to_local_subgraph(selection), None);
        assert_eq!(graph.to_value(), before);
        check(graph);
    }

    #[test]
    fn extracting_what_cannot_be_pasted_changes_nothing() {
        // A subgraph of a kind that is not known here, next to one that is.
        let mut open = TestGraph::new("Open");
        open.accepts.push(Rc::new(TestGraph::new("Other")));
        let mut graph = open.model();
        let nodes = ["Other", "Open"].map(|kind| {
            let sub = graph.create_local_subgraph(Some(kind)).unwrap();
            let target = SubgraphTarget::Local(graph.add_local_subgraph(sub));
            graph.create_subgraph_node(target, "", Vec2::ZERO).unwrap()
        });
        let mut closed = reload(&graph, TestGraph::new("Open"));
        refuses(&mut closed, &nodes);

        // A block of an unknown class.
        let mut graph = super::graph();
        let pass = node(&mut graph, "Pass");
        graph.insert_block(pass, "Blend", None).unwrap();
        let mut lost = reload(&graph, TestGraph::new("Test").without("Blend"));
        refuses(&mut lost, &[pass]);

        // A variable of a type that no port has.
        let number = variable(&mut graph, TypeHandle::INT, VariableKind::Local);
        let number = graph.create_variable_node(number, Vec2::ZERO).unwrap();
        refuses(&mut graph, &[number]);

        // A wire that leads out, where nothing may.
        let mut kind = TestGraph::new("Test");
        kind.kinds = vec![VariableKind::Input];
        let mut inward = kind.model();
        let mut kind = TestGraph::new("Test");
        kind.container = true;
        let mut container = kind.model();
        for graph in [&mut inward, &mut container] {
            let (first, second, _) = pair(graph);
            refuses(graph, &[first]);
            assert!(graph.extract_to_local_subgraph(&[first, second]).is_some());
        }
    }

    #[test]
    fn a_value_waits_for_its_port_in_the_file_too() {
        // For a variable that is not there.
        let mut graph = graph();
        let target = variable(&mut graph, TypeHandle::FLOAT, VariableKind::Output);
        let writer = graph.create_variable_node(target, Vec2::ZERO).unwrap();
        let main = input(writer, "main");
        assert!(graph.set_port_value(&main, &json!(5.0)));
        let mut saved = graph.to_value();
        let variables = saved["variables"].take();
        saved["variables"] = json!([]);
        graph.load_value(&saved);
        let mut again = reload(&graph, TestGraph::new("Test")).to_value();
        again["variables"] = variables;
        graph.load_value(&again);
        assert_eq!(graph.port_value(&main), Some(json!(5.0)));

        // For a port that is not there.
        let (add, counted) = (node(&mut graph, "Add"), node(&mut graph, "Counted"));
        let port = input(counted, "in1");
        let wire = graph.create_wire(&output(add, "out"), &port).unwrap();
        assert!(graph.set_port_value(&port, &json!(9.0)));
        set_option(&mut graph, counted, "count", json!(1));
        let graph = reload(&graph, TestGraph::new("Test"));
        let mut graph = reload(&graph, TestGraph::new("Test"));
        set_option(&mut graph, counted, "count", json!(2));
        assert_eq!(graph.port_value(&port), Some(json!(9.0)));

        // But not once nothing holds its place.
        set_option(&mut graph, counted, "count", json!(1));
        let mut graph = reload(&graph, TestGraph::new("Test"));
        graph.delete_wires(&[wire]);
        set_option(&mut graph, counted, "count", json!(2));
        assert_eq!(graph.port_value(&port), Some(json!(0.0)));
    }

    #[test]
    fn loading_over_a_subgraph_is_an_edit_like_any_other() {
        let mut graph = graph();
        let mut inner = graph.create_local_subgraph(None).unwrap();
        let older = inner.to_value();
        variable(&mut inner, TypeHandle::FLOAT, VariableKind::Input);
        let sub = graph.add_local_subgraph(inner);
        let target = SubgraphTarget::Local(sub);
        let node = graph.create_subgraph_node(target, "", Vec2::ZERO).unwrap();
        assert_eq!(graph.node(node).unwrap().all_ports().count(), 1);
        graph.mark_saved();

        graph.edit_local_subgraph(sub, |sub| sub.load_value(&older));
        assert_eq!(graph.node(node).unwrap().all_ports().count(), 0);
        assert!(graph.is_dirty());

        // Even when nothing out here shows it.
        graph.mark_saved();
        graph.edit_local_subgraph(sub, |sub| sub.load_value(&older));
        assert!(graph.is_dirty());
    }

    #[test]
    fn marking_a_graph_saved_marks_the_graphs_in_it() {
        let mut graph = graph();
        let inner = graph.create_local_subgraph(None).unwrap();
        let sub = graph.add_local_subgraph(inner);
        graph.edit_local_subgraph(sub, |sub| node(sub, "Add"));
        assert!(graph.is_dirty());
        graph.mark_saved();
        graph.edit_local_subgraph(sub, |sub| sub.nodes().count());
        assert!(!graph.is_dirty(), "that was only looking");
    }

    #[test]
    fn a_wire_that_waits_for_its_node_keeps_its_route() {
        let mut graph = graph();
        let (_, second, wire) = pair(&mut graph);
        let point = graph.insert_reroute_point(wire, 0, Vec2::ONE).unwrap();
        let mut partial = graph.to_value();
        let node = partial["nodes"].as_array_mut().unwrap().remove(1);
        graph.load_value(&partial);
        let (_, _, other) = pair(&mut graph);
        graph.delete_wires(&[other]);
        let mut whole = graph.to_value();
        whole["nodes"].as_array_mut().unwrap().push(node);
        graph.load_value(&whole);
        assert_eq!(graph.wires_for_port(&input(second, "a")), [wire]);
        assert_eq!(graph.wire_reroute_points(wire), [point]);

        // And gives it up when it is given up.
        graph.load_value(&partial);
        graph.delete_elements(&[wire]);
        assert_eq!(graph.reroute_points().count(), 0);
    }

    #[test]
    fn a_node_that_cannot_be_read_is_written_back_word_for_word() {
        let mut graph = graph();
        let node = node(&mut graph, "Add");
        graph.set_position(node, Vec2::new(3.0, 4.0));
        graph.rename(node, "mine");
        let mut saved = graph.to_value();
        saved["nodes"][0]["state"] = json!("SUSPENDED");
        graph.load_value(&saved);
        assert!(!graph.rename(node, "yours"), "it is not to be edited");
        assert_eq!(graph.position(node), Some(Vec2::new(3.0, 4.0)));
        assert_eq!(graph.to_value()["nodes"], saved["nodes"]);
    }

    #[test]
    fn a_wire_to_a_part_or_a_missing_port_is_copied_too() {
        let mut graph = graph();
        let (add, place) = (node(&mut graph, "Add"), node(&mut graph, "Place"));
        graph.set_port_expanded(&input(place, "pos"), true);
        let part = input(place, "x.pos");
        graph.create_wire(&output(add, "out"), &part).unwrap();
        let counted = node(&mut graph, "Counted");
        let gone = input(counted, "in1");
        graph.create_wire(&output(add, "out"), &gone).unwrap();
        set_option(&mut graph, counted, "count", json!(1));

        let copied = graph.copy_elements(&[add, place, counted]);
        let pasted = graph.paste_elements(&copied, Vec2::X, &|_| true);
        check(&graph);
        let part = input(pasted.nodes[&place], "x.pos");
        assert!(graph.is_connected(&part));
        assert!(!graph.port(&part).unwrap().is_missing());
        assert!(graph.is_connected(&input(pasted.nodes[&counted], "in1")));

        // Out of a selection as well.
        graph.extract_to_local_subgraph(&[place, counted]).unwrap();
        check(&graph);
        let inner = &graph.local_subgraphs()[0];
        check(inner);
        assert_eq!((inner.wires().count(), inner.variables().count()), (2, 2));
        let mut types = inner.variables().map(|v| v.data_type.clone());
        assert!(types.all(|data_type| data_type == TypeHandle::FLOAT));
        assert_eq!(graph.connected_ports(&output(add, "out")).len(), 2);
    }

    #[test]
    fn a_parked_wire_comes_back_whichever_end_was_the_reason() {
        let mut graph = graph();
        let source = variable(&mut graph, TypeHandle::FLOAT, VariableKind::Local);
        let from = graph.create_variable_node(source, Vec2::ZERO).unwrap();
        let to = node(&mut graph, "Counted");
        let (main, in0) = (output(from, "main"), input(to, "in0"));
        let wire = graph.create_wire(&main, &in0).unwrap();
        let whole = graph.to_value();

        // The file is parked, and then right again.
        set_option(&mut graph, to, "text", json!(true));
        let mut saved = graph.to_value();
        saved["nodes"][1]["inputConstants"] = whole["nodes"][1]["inputConstants"].clone();
        graph.load_value(&saved);
        assert_eq!(graph.wires_for_port(&in0), [wire]);

        // Parked because of one end, and right because of the other.
        set_option(&mut graph, to, "text", json!(true));
        assert!(!graph.is_connected(&in0));
        graph.edit_variable(source, |v| v.data_type = TypeHandle::STRING);
        assert_eq!(graph.wires_for_port(&in0), [wire]);
        check(&graph);

        // Both ends are other types in the file.
        let mut saved = whole.clone();
        saved["variables"][0]["dataTypeId"] = json!("Int");
        saved["nodes"][1]["inputConstants"]["option_text"]["value"] = json!(true);
        graph.load_value(&saved);
        check(&graph);
        assert!(!graph.is_connected(&main) && !graph.is_connected(&in0));
        graph.edit_variable(source, |v| v.data_type = TypeHandle::FLOAT);
        assert!(!graph.is_connected(&in0));
        set_option(&mut graph, to, "text", json!(false));
        assert_eq!(graph.connected_ports(&in0), [&main]);
        check(&graph);
    }

    #[test]
    fn a_wire_that_cannot_be_deleted_does_not_outlive_its_port() {
        let mut graph = graph();
        let source = variable(&mut graph, TypeHandle::FLOAT, VariableKind::Input);
        let from = graph.create_variable_node(source, Vec2::ZERO).unwrap();
        let to = node(&mut graph, "Add");
        let wire = graph.create_wire(&output(from, "main"), &input(to, "a"));
        let wire = wire.unwrap();
        graph.set_capabilities(wire, Capabilities::NONE);
        graph.delete_wires(&[wire]);
        assert!(graph.wire(wire).is_some(), "as long as it has both ends");
        graph.edit_variable(source, |v| v.modifiers = ModifierFlags::Write);
        assert!(graph.wire(wire).is_none());
        check(&graph);
    }

    #[test]
    fn cutting_a_wire_never_costs_the_connection() {
        let mut graph = graph();
        let (first, second, wire) = pair(&mut graph);
        let mut entries = Default::default();
        let mut cut = |graph: &mut GraphModel, wire| {
            let at = Vec2::ZERO;
            graph.create_portals_from_wire(wire, at, at, 0.0, &mut entries)
        };
        let (entry, exit) = cut(&mut graph, wire).unwrap();
        graph.delete_elements(&[entry, exit]);
        // The entry it remembers is gone.
        let (from, to) = (output(first, "out"), input(second, "a"));
        let wire = graph.create_wire(&from, &to).unwrap();
        assert!(cut(&mut graph, wire).is_some());
        assert_eq!(graph.connected_ports_through_portals(&from), [to]);
        check(&graph);

        // There is nothing to say what passes through to a missing port.
        let counted = node(&mut graph, "Counted");
        let gone = input(counted, "in1");
        let wire = graph.create_wire(&from, &gone).unwrap();
        set_option(&mut graph, counted, "count", json!(1));
        let before = graph.to_value();
        assert!(cut(&mut graph, wire).is_none());
        assert_eq!(graph.to_value(), before);
    }

    /// Writes to the field while its row is still being made.
    struct Eager;

    impl IConfiguratorAccessor for Eager {
        fn default_value(&self, _config: &Configurable) -> Value {
            Value::Null
        }

        fn create(&self, name: &str, binding: Binding, _config: &Configurable) -> Configurator {
            binding.edit(json!(8.0));
            Configurator::new(name, ConfiguratorKind::Blank)
        }
    }

    #[test]
    fn an_accessor_may_write_while_it_makes_a_row() {
        let mut kind = TestGraph::new("Test");
        let mut editors = ConfiguratorAccessors::new();
        editors.register(TypeDesc::Named("Float"), Rc::new(Eager));
        let mut graph = kind_with(&mut kind, editors);
        let element = node(&mut graph, "Text");
        let add = node(&mut graph, "Add");
        let graph = Rc::new(RefCell::new(graph));
        for element in [element, add] {
            let graph = Rc::clone(&graph);
            let mut group = ConfiguratorGroup::default();
            ElementConfigurator { graph, element }.build_configurator(&mut group);
        }
        assert!(graph.borrow().port_value(&input(add, "a")).is_some());
    }

    fn kind_with(kind: &mut TestGraph, editors: ConfiguratorAccessors) -> GraphModel {
        kind.types.set_editors(editors);
        std::mem::replace(kind, TestGraph::new("Test")).model()
    }
}

mod at_size {
    use super::*;

    /// A thousand rows of five, each node wired to two of the row before.
    fn large() -> (GraphModel, Vec<Uuid>) {
        let mut graph = graph();
        let mut nodes = Vec::new();
        for i in 0..5000 {
            nodes.push(node(&mut graph, "Add"));
            if i >= 5 {
                let row = i / 5 * 5 - 5;
                for (name, from) in [("a", row + i % 5), ("b", row + (i + 1) % 5)] {
                    let (from, to) = (output(nodes[from], "out"), input(nodes[i], name));
                    graph.create_wire(&from, &to).unwrap();
                }
            }
        }
        (graph, nodes)
    }

    #[test]
    fn the_index_stands_in_for_a_search() {
        let (mut graph, nodes) = large();
        assert_eq!(graph.wires().count(), 9990);
        assert_eq!(graph.index, PortWireIndex::of(graph.wires()));

        // From the top to the bottom, over the ports alone.
        let mut reached = HashSet::from([nodes[0]]);
        let mut stack = vec![nodes[0]];
        while let Some(node) = stack.pop() {
            for port in graph.connected_ports(&output(node, "out")) {
                if reached.insert(port.node) {
                    stack.push(port.node);
                }
            }
        }
        assert_eq!(
            reached.len(),
            5000 - 4 - 3 - 2 - 1,
            "it widens by one a row"
        );

        let row = &nodes[2500..2505];
        graph.delete_elements(row);
        assert_eq!(graph.wires().count(), 9990 - 20);
        assert_eq!(graph.index, PortWireIndex::of(graph.wires()));
        assert!(graph.wires_for_port(&output(nodes[2495], "out")).is_empty());
        assert_eq!(graph.connected_wires(nodes[2494]).len(), 4, "a row away");

        let saved = graph.to_value();
        let mut loaded = super::graph();
        loaded.load_value(&saved);
        assert_eq!(loaded.index, graph.index);
    }

    /// `GraphFuzzTest` — anything, in any order, and the graph is still one.
    #[test]
    fn no_sequence_of_edits_breaks_the_graph() {
        for seed in 0..12 {
            let mut rng = Rng::from_seed(seed);
            let mut graph = graph();
            let mut saves = vec![graph.to_value()];
            for _ in 0..120 {
                edit(&mut graph, &mut rng, &mut saves);
                check(&graph);
            }
            let saved = graph.to_value();
            graph.load_value(&saved);
            check(&graph);
            assert_eq!(graph.to_value(), saved, "seed {seed}");
        }
    }

    fn pick<T: Clone>(rng: &mut Rng, from: impl IntoIterator<Item = T>) -> Option<T> {
        let from: Vec<T> = from.into_iter().collect();
        (!from.is_empty()).then(|| from[rng.next_usize_below(from.len())].clone())
    }

    fn edit(graph: &mut GraphModel, rng: &mut Rng, saves: &mut Vec<Value>) {
        let nodes: Vec<_> = graph.nodes.uids().to_vec();
        let wires: Vec<_> = graph.wires.uids().to_vec();
        let variables: Vec<_> = graph.variables.uids().to_vec();
        let points: Vec<_> = graph.reroute_points.uids().to_vec();
        let ports: Vec<_> = graph
            .nodes
            .iter()
            .flat_map(|node| node.all_ports().map(|port| port.key.clone()))
            .collect();
        let position = Vec2::new(rng.next_f32(), rng.next_f32()) * 100.0;
        match rng.next_i32_below(20) {
            0..=2 => {
                let classes = ["Add", "Step", "Text", "Place", "Counted", "Pass"];
                let class = pick(rng, classes).unwrap();
                graph.create_node(class, position);
            }
            3..=6 => {
                if let (Some(a), Some(b)) = (pick(rng, ports.clone()), pick(rng, ports)) {
                    graph.create_wire(&a, &b);
                }
            }
            7 => {
                let kinds = [
                    VariableKind::Local,
                    VariableKind::Input,
                    VariableKind::Output,
                ];
                let kind = pick(rng, kinds).unwrap();
                graph.create_variable(VariableCreationInfos::new("v", TypeHandle::FLOAT, kind));
            }
            8 => {
                if let Some(variable) = pick(rng, variables) {
                    graph.create_variable_node(variable, position);
                }
            }
            9 => {
                let types = [TypeHandle::FLOAT, TypeHandle::STRING, VEC3];
                let data_type = pick(rng, types).unwrap();
                let flags = [ModifierFlags::Read, ModifierFlags::Write];
                let modifiers = pick(rng, flags).unwrap();
                if let Some(variable) = pick(rng, variables) {
                    graph.edit_variable(variable, |v| {
                        v.data_type = data_type;
                        v.modifiers = modifiers;
                    });
                }
            }
            10 | 11 => {
                if let Some(node) = pick(rng, nodes) {
                    let options = [("count", json!(rng.next_i32_below(4)))];
                    let more = [("text", json!(rng.next_i32_below(2) == 1))];
                    let (name, value) = pick(rng, options.into_iter().chain(more)).unwrap();
                    let key = graph.node(node).unwrap().option_key(name);
                    graph.set_port_value(&key, &value);
                }
            }
            12 => {
                if let Some(port) = pick(rng, ports) {
                    let expand = rng.next_i32_below(2) == 1;
                    graph.set_port_expanded(&port, expand);
                }
            }
            13 => {
                if let Some(wire) = pick(rng, wires) {
                    graph.insert_reroute_point(wire, rng.next_usize_below(3), position);
                }
            }
            14 => {
                if let (Some(point), Some(port)) = (pick(rng, points), pick(rng, ports)) {
                    graph.set_reroute_source(point, &port);
                }
            }
            15 => {
                if let Some(context) = pick(rng, nodes) {
                    graph.insert_block(context, "Blend", Some(0)).ok();
                }
            }
            16 => {
                let any = nodes
                    .into_iter()
                    .chain(wires)
                    .chain(variables)
                    .chain(points);
                let some = [pick(rng, any.clone()), pick(rng, any)];
                graph.delete_elements(&some.into_iter().flatten().collect::<Vec<_>>());
            }
            17 => {
                let some = [pick(rng, nodes.clone()), pick(rng, nodes)];
                let some: Vec<_> = some.into_iter().flatten().collect();
                if rng.next_i32_below(3) == 0 {
                    graph.extract_to_local_subgraph(&some);
                } else {
                    let copied = graph.copy_elements(&some);
                    graph.paste_elements(&copied, position, &|_| true);
                }
            }
            18 => {
                if let Some(wire) = pick(rng, wires) {
                    let mut entries = Default::default();
                    let ends = (position, position);
                    graph.create_portals_from_wire(wire, ends.0, ends.1, 1.0, &mut entries);
                }
            }
            _ => {
                if rng.next_i32_below(2) == 0 {
                    saves.push(graph.to_value());
                } else if let Some(saved) = pick(rng, saves.iter()) {
                    let saved = saved.clone();
                    graph.load_value(&saved);
                }
            }
        }
    }
}
