//! `GraphSerializationTest`, as far as it is about nodes, wires and ports, and all of
//! `GraphHierarchySerializationTest`.
//!
//! **What reads differently.** Java finds the port of a wire by a uid that has the port's type hashed
//! into it, and tests what happens when that uid is not found. A wire is saved by node and name here, and
//! the type is written next to them, so that is what the tests get wrong on purpose.
//!
//! `addMissingPort` is not something a caller can do. A port goes missing the way it does for a user: the
//! file has a wire to one the node does not have.

use glam::Vec2;
use ldlib2::nodegraph::*;
use ldlib2::syncdata::PersistedSerializable;
use serde_json::json;
use uuid::Uuid;

use super::nodes::*;

const FLOAT: TypeHandle = TypeHandle::FLOAT;

fn variable(graph: &mut GraphModel, name: &str, value: f32, kind: VariableKind) -> Uuid {
    let types = graph.graph().types();
    let value = Constant::new(FLOAT, types).with_default(json!(value));
    let infos = VariableCreationInfos {
        initialization: Some(value),
        ..VariableCreationInfos::new(name, FLOAT, kind)
    };
    graph.create_variable(infos).unwrap()
}

/// A graph whose only wire goes from `out` of the first node to `ghost`, which the second does not have.
fn with_ghost() -> (GraphModel, Uuid, Uuid, PortKey) {
    let mut built = graph();
    let (_, b, wire) = pair(&mut built);
    let mut saved = built.to_value();
    saved["wires"][0]["toPortId"] = json!("ghost");
    (load(&saved), b, wire, PortKey::input(b, "ghost"))
}

mod elements {
    use super::*;

    /// `graphSerializationRoundTrip`. Java only warns when the second save is not the first.
    #[test]
    fn nodes_wires_variables_and_constants_come_back() {
        let mut graph = graph();
        let at = |x, y| Vec2::new(x, y);
        let add_1 = graph.create_node("TestAddNode", at(100.0, 100.0)).unwrap();
        let add_2 = graph.create_node("TestAddNode", at(300.0, 100.0)).unwrap();
        let constant = graph.create_constant_node(FLOAT, json!(42.0), at(0.0, 0.0));
        let constant = constant.unwrap();
        let concat = graph.create_node("TestStringConcatNode", at(200.0, 300.0));
        let test_var = variable(&mut graph, "testVar", 7.5, VariableKind::Local);
        let shown = graph
            .create_variable_node(test_var, at(50.0, 200.0))
            .unwrap();
        let ends = [
            (
                PortKey::output(constant, "Output_0"),
                PortKey::input(add_1, "in1"),
            ),
            (PortKey::output(add_1, "out"), PortKey::input(add_2, "in1")),
        ];
        for (from, to) in &ends {
            graph.create_wire(to, from).unwrap();
        }

        let loaded = reload(&graph);
        assert_eq!(loaded.nodes().count(), 5);
        assert_eq!(loaded.wires().count(), 2);
        assert_eq!(loaded.variables().count(), 1);
        for (uid, x, y) in [
            (add_1, 100.0, 100.0),
            (add_2, 300.0, 100.0),
            (constant, 0.0, 0.0),
            (concat.unwrap(), 200.0, 300.0),
            (shown, 50.0, 200.0),
        ] {
            assert_eq!(loaded.position(uid), Some(at(x, y)));
        }
        for (wire, (from, to)) in loaded.wires().zip(&ends) {
            assert_eq!((&wire.from, &wire.to), (from, to));
            assert!(loaded.port(from).is_some_and(|port| !port.is_missing()));
            assert!(loaded.port(to).is_some_and(|port| !port.is_missing()));
        }
        assert_eq!(loaded.variable(test_var).unwrap().name, "testVar");
        let declaration = loaded.node(shown).unwrap().kind.declaration();
        assert_eq!(declaration, Some(test_var));
        let NodeKind::Constant(held) = &loaded.node(constant).unwrap().kind else {
            panic!("another node");
        };
        assert_eq!(held.value, json!(42.0));
        assert!(loaded.diagnostics().is_empty());
    }

    /// `emptyGraphSerialization`.
    #[test]
    fn an_empty_graph_comes_back_empty() {
        let loaded = reload(&graph());
        assert_eq!((loaded.nodes().count(), loaded.wires().count()), (0, 0));
        assert_eq!(loaded.sections().count(), 1);
    }
}

mod ports_of_wires {
    use super::*;

    /// `wireRecoveryByPortId`.
    #[test]
    fn a_wire_finds_its_port_by_name_when_its_type_is_not_what_was_saved() {
        let mut built = graph();
        let (a, _, wire) = pair(&mut built);
        let mut saved = built.to_value();
        assert_eq!(saved["wires"][0]["fromType"], json!("Float"));
        saved["wires"][0]["fromType"] = json!("SomethingElse");

        let loaded = load(&saved);
        assert_eq!(loaded.wires().count(), 1);
        let from = &loaded.wire(wire).unwrap().from;
        assert_eq!(*from, PortKey::output(a, "out"));
        assert_eq!(loaded.port(from).unwrap().port_type, PortType::Default);
        assert_eq!(missing_ports(&loaded, a), 0, "no stray placeholder");
    }

    /// `orphanMissingPortRemovedOnLoad`. Java loses the wire. Here it waits for its node, and is
    /// written back with the rest.
    #[test]
    fn a_wire_with_an_end_at_no_node_leaves_no_missing_port_at_the_other() {
        let mut built = graph();
        let (a, _, _) = pair(&mut built);
        let mut saved = built.to_value();
        let wire = &mut saved["wires"][0];
        wire["fromPortId"] = json!("ghostOut");
        wire["toPortId"] = json!("ghostIn");
        wire["toNodeUid"] = json!(Uuid::new_v4());

        let loaded = load(&saved);
        assert_eq!(loaded.wires().count(), 0);
        assert_eq!(missing_ports(&loaded, a), 0);
        assert!(loaded.port(&PortKey::output(a, "out")).is_some());
        assert_eq!(loaded.placeholders().count(), 1);
        assert_eq!(loaded.to_value()["wires"], saved["wires"]);
    }

    /// `deletingWireRemovesMissingPort`.
    #[test]
    fn a_missing_port_goes_with_its_last_wire_and_says_so() {
        let (mut graph, b, wire, ghost) = with_ghost();
        assert_eq!(missing_ports(&graph, b), 1);
        assert!(graph.changes().is_empty());
        graph.delete_elements(&[wire]);
        assert_eq!(missing_ports(&graph, b), 0);
        let deleted = &graph.changes().deleted_models;
        assert!(deleted.contains(&ElementId::Port(ghost)));
    }

    /// `removingMissingPortInvalidatesVisibleCache`. There is no cache to be stale, and this is what
    /// it was for.
    #[test]
    fn a_missing_port_is_visible_for_as_long_as_it_is_there() {
        let (mut graph, b, wire, ghost) = with_ghost();
        let is_shown = |graph: &GraphModel| {
            let ports = graph.visible_ports(b, PortDirection::Input);
            ports.iter().any(|port| port.key == ghost)
        };
        assert!(is_shown(&graph));
        graph.delete_wires(&[wire]);
        assert!(!is_shown(&graph));
        assert_eq!(graph.visible_ports(b, PortDirection::Input).len(), 2);
    }

    /// `missingPortReportedToGraphLogger`. Java's passes whatever the graph does: its `TestGraph` logs an
    /// error of its own each time it is asked. So this asks which port the error is about.
    #[test]
    fn a_missing_port_is_an_error_of_the_graph() {
        let (graph, _, _, ghost) = with_ghost();
        let log = graph.diagnostics();
        let about_it = |entry: &&LogEntry| entry.element == Some(ElementId::Port(ghost.clone()));
        let entry = log.entries().iter().find(about_it).unwrap();
        assert_eq!(entry.level, LogLevel::Error);
        assert_eq!(entry.message, "Missing port ghost on node Add");
    }

    /// `variableIoReversalDropsWire`.
    #[test]
    fn a_variable_that_turns_round_drops_its_wire() {
        let mut graph = graph();
        let written = variable(&mut graph, "v", 0.0, VariableKind::Output);
        let shown = graph.create_variable_node(written, Vec2::ZERO).unwrap();
        let producer = add(&mut graph, "TestAddNode");
        let main = PortKey::input(shown, "main");
        let wire = graph.create_wire(&main, &PortKey::output(producer, "out"));
        assert!(wire.is_some());
        assert_eq!(graph.wires().count(), 1);

        graph.edit_variable(written, |v| v.modifiers = ModifierFlags::Read);
        assert!(graph.port(&PortKey::output(shown, "main")).is_some());
        assert!(graph.port(&main).is_none());
        assert_eq!(graph.wires().count(), 0);
        assert_eq!(missing_ports(&graph, shown), 0);
    }

    /// `incompatibleRetypeParksWireOnMissingPort`.
    #[test]
    fn a_wire_that_no_longer_fits_is_parked_and_not_dropped() {
        let mut graph = graph();
        let read = variable(&mut graph, "v", 0.0, VariableKind::Input);
        let shown = graph.create_variable_node(read, Vec2::ZERO).unwrap();
        let consumer = add(&mut graph, "TestAddNode");
        let main = PortKey::output(shown, "main");
        let wire = graph.create_wire(&PortKey::input(consumer, "in1"), &main);
        assert_eq!(graph.wires().count(), 1);

        graph.edit_variable(read, |v| v.data_type = TypeHandle::STRING);
        assert_eq!(graph.wires().count(), 1);
        assert_eq!(missing_ports(&graph, shown), 1);
        assert_eq!(missing_ports(&graph, consumer), 0);
        let from = &graph.wire(wire.unwrap()).unwrap().from;
        assert!(*from != main && graph.port(from).unwrap().is_missing());
        assert_eq!(graph.port(&main).unwrap().data_type, TypeHandle::STRING);
    }
}

/// `GraphHierarchySerializationTest`.
mod hierarchy {
    use super::*;

    /// The section every graph has, which is called nothing.
    fn section(graph: &GraphModel) -> &GroupModel {
        graph
            .sections()
            .find(|section| section.name.is_empty())
            .unwrap()
    }

    fn names<'a>(graph: &'a GraphModel, group: &GroupModel) -> Vec<&'a str> {
        let name = |uid: &Uuid| match graph.element(*uid) {
            Some(ElementRef::Variable(variable)) => variable.name.as_str(),
            Some(ElementRef::Group(group)) => group.name.as_str(),
            other => panic!("{other:?} is in a group"),
        };
        group.items.iter().map(name).collect()
    }

    fn variables<const N: usize>(graph: &mut GraphModel, names: [&str; N]) -> [Uuid; N] {
        names.map(|name| variable(graph, name, 1.0, VariableKind::Local))
    }

    /// `variableSectionHierarchy`.
    #[test]
    fn variables_stay_in_their_section_in_order() {
        let mut graph = graph();
        variables(&mut graph, ["alpha", "beta", "gamma"]);
        assert_eq!(section(&graph).items.len(), 3);

        let loaded = reload(&graph);
        assert_eq!(loaded.variables().count(), 3);
        let section = section(&loaded);
        assert_eq!(names(&loaded, section), ["alpha", "beta", "gamma"]);
        for item in &section.items {
            assert_eq!(loaded.parent_group(*item), Some(section.uid));
        }
    }

    /// `nestedGroupHierarchy`.
    #[test]
    fn a_group_stays_in_its_section_with_what_is_in_it() {
        let mut graph = graph();
        let [x, y, z] = variables(&mut graph, ["x", "y", "z"]);
        let group = graph.create_group("MyGroup", &[x, y]);
        assert_eq!(section(&graph).items, [z, group]);
        assert_eq!(graph.group(group).unwrap().items, [x, y]);

        let loaded = reload(&graph);
        let section = section(&loaded);
        assert_eq!(names(&loaded, section), ["z", "MyGroup"]);
        assert_eq!(section.items, [z, group]);
        assert_eq!(names(&loaded, loaded.group(group).unwrap()), ["x", "y"]);
    }

    /// `doubleRoundTripHierarchy`. Java only warns when the two saves differ.
    #[test]
    fn saving_twice_moves_nothing() {
        let mut graph = graph();
        let [a, b] = variables(&mut graph, ["a", "b"]);
        let group = graph.create_group("G1", &[a]);

        let loaded = reload(&reload(&graph));
        assert_eq!(section(&loaded).items, [b, group]);
        let group = loaded.group(group).unwrap();
        assert_eq!(
            (group.name.as_str(), names(&loaded, group)),
            ("G1", vec!["a"])
        );
        assert_eq!(loaded.to_value(), graph.to_value());
    }
}
