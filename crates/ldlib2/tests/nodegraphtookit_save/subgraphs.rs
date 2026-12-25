//! `GraphSubgraphTest` and `GraphCrossTypeSubgraphTest` — graphs in graphs.
//!
//! **What reads differently.** In Java a variable of a subgraph that changes reaches up and has the node
//! outside follow. A subgraph is changed through [`GraphModel::edit_local_subgraph`] here, and that is what
//! these tests are really about: every one that edits an inner graph looks at the outer node right after,
//! and none defines it by hand.
//!
//! `SubgraphRegistry` is a value, so each test has one and nothing is left in it for the next.

use std::cell::RefCell;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::nodegraph::editor::SubgraphRegistry;
use ldlib2::nodegraph::*;
use ldlib2::syncdata::PersistedSerializable;
use serde_json::{Value, json};
use uuid::Uuid;

use super::nodes::*;

const INT: TypeHandle = TypeHandle::INT;
const STRING: TypeHandle = TypeHandle::STRING;
const INPUT: PortDirection = PortDirection::Input;
const OUTPUT: PortDirection = PortDirection::Output;

fn variable(graph: &mut GraphModel, name: &str, of: TypeHandle, kind: VariableKind) -> Uuid {
    let infos = VariableCreationInfos::new(name, of, kind);
    graph.create_variable(infos).unwrap()
}

/// An empty subgraph of this class, and a node that shows it.
fn inline(graph: &mut GraphModel, class: Option<&str>) -> (Uuid, Uuid) {
    let sub = graph.create_local_subgraph(class).unwrap();
    let sub = graph.add_local_subgraph(sub);
    let target = SubgraphTarget::Local(sub);
    let node = graph.create_subgraph_node(target, "sub", Vec2::ZERO);
    (sub, node.unwrap())
}

/// Adds a variable to a subgraph.
fn expose(
    graph: &mut GraphModel,
    sub: Uuid,
    name: &str,
    of: TypeHandle,
    kind: VariableKind,
) -> Uuid {
    let made = graph.edit_local_subgraph(sub, |sub| variable(sub, name, of, kind));
    made.unwrap()
}

/// How many inputs and outputs a node has.
fn sides(graph: &GraphModel, node: Uuid) -> (usize, usize) {
    (count(graph, node, INPUT), count(graph, node, OUTPUT))
}

fn target(graph: &GraphModel, node: Uuid) -> &SubgraphTarget {
    match &graph.node(node).unwrap().kind {
        NodeKind::Subgraph { target, .. } => target,
        other => panic!("{other:?} shows no graph"),
    }
}

/// `getLocalGraphId`.
fn shown(graph: &GraphModel, node: Uuid) -> Uuid {
    match target(graph, node) {
        SubgraphTarget::Local(uid) => *uid,
        SubgraphTarget::External(path) => panic!("it is at {path}"),
    }
}

mod saving {
    use super::*;

    /// `localSubgraphSerializationRoundTrip`.
    #[test]
    fn a_subgraph_is_saved_in_the_graph_around_it() {
        let mut graph = graph();
        let (sub, node) = inline(&mut graph, None);
        expose(&mut graph, sub, "vIn", INT, VariableKind::Input);
        expose(&mut graph, sub, "vOut", STRING, VariableKind::Output);
        assert_eq!(sides(&graph, node), (1, 1));

        let loaded = reload(&graph);
        let [restored] = loaded.local_subgraphs() else {
            panic!("there is one");
        };
        assert_eq!(restored.uid(), sub);
        assert_eq!(restored.variables().count(), 2);
        assert_eq!(shown(&loaded, node), sub);
        assert_eq!(sides(&loaded, node), (1, 1));
    }

    /// `nestedLocalSubgraphSerialization`.
    #[test]
    fn so_is_a_subgraph_of_a_subgraph() {
        let mut graph = graph();
        let (a, node_a) = inline(&mut graph, None);
        let (b, node_b) = graph.edit_local_subgraph(a, |a| inline(a, None)).unwrap();
        graph.edit_local_subgraph(a, |a| expose(a, b, "deep", INT, VariableKind::Input));

        let loaded = reload(&graph);
        assert_eq!(loaded.local_subgraphs().len(), 1);
        let a = loaded.local_subgraph(a).unwrap();
        assert_eq!(a.local_subgraphs().len(), 1);
        assert_eq!(a.local_subgraph(b).unwrap().variables().count(), 1);
        assert_eq!(sides(a, node_b), (1, 0));
        assert_eq!(sides(&loaded, node_a), (0, 0), "it is exposed one level up");
    }

    /// `externalSubgraphPortCacheSurvives`.
    #[test]
    fn a_node_remembers_the_ports_of_a_graph_that_is_not_found() {
        const PATH: &str = "test/sub_external.tag";
        let mut external = graph();
        let read = variable(&mut external, "ein", INT, VariableKind::Input);
        let written = variable(&mut external, "eout", STRING, VariableKind::Output);
        let external = Rc::new(external);
        let mut graph = graph();
        graph.set_resolver(Some(Rc::new(move |path| {
            (path == PATH).then(|| Rc::clone(&external))
        })));
        let at_path = SubgraphTarget::External(PATH.into());
        let node = graph.create_subgraph_node(at_path.clone(), "ext", Vec2::ZERO);
        let node = node.unwrap();
        assert_eq!(sides(&graph, node), (1, 1));

        // This one has no resolver.
        let loaded = reload(&graph);
        assert_eq!(*target(&loaded, node), at_path);
        assert!(loaded.with_subgraph(&at_path, |_| ()).is_none());
        assert_eq!(sides(&loaded, node), (1, 1));
        let type_of = |key| &loaded.port(&key).unwrap().data_type;
        assert_eq!(*type_of(PortKey::input(node, read.to_string())), INT);
        assert_eq!(*type_of(PortKey::output(node, written.to_string())), STRING);
    }

    /// `preSubgraphNbtIsForwardCompatible`. Java looks for `localSubGraphs` at the root, where it never
    /// is, so its test takes nothing out. A graph without subgraphs has no such key here.
    #[test]
    fn a_save_from_before_there_were_subgraphs_is_a_graph_without() {
        let mut graph = graph();
        pair(&mut graph);
        assert!(graph.to_value().get("localSubGraphs").is_none());
        let loaded = reload(&graph);
        assert!(loaded.local_subgraphs().is_empty());
        assert_eq!((loaded.nodes().count(), loaded.wires().count()), (2, 1));
    }
}

mod ports {
    use super::*;

    /// `portsFollowVariableModifiers`.
    #[test]
    fn a_variable_is_a_port_on_the_side_its_modifiers_say() {
        let mut graph = graph();
        let (sub, node) = inline(&mut graph, None);
        let v = expose(&mut graph, sub, "v1", INT, VariableKind::Input);
        assert_eq!(sides(&graph, node), (1, 0));
        for (modifiers, expected) in [
            (ModifierFlags::Write, (0, 1)),
            (ModifierFlags::ReadWrite, (1, 1)),
            (ModifierFlags::None, (0, 0)),
        ] {
            graph.edit_local_subgraph(sub, |sub| sub.edit_variable(v, |v| v.modifiers = modifiers));
            assert_eq!(sides(&graph, node), expected, "{modifiers:?}");
            let ports = graph.node(node).unwrap().all_ports();
            let suffixes = ports.map(|port| port.id.replace(&v.to_string(), ""));
            let suffixes: Vec<_> = suffixes.collect();
            match modifiers {
                ModifierFlags::ReadWrite => assert_eq!(suffixes, ["-in", "-out"]),
                _ => assert!(suffixes.iter().all(String::is_empty)),
            }
        }
    }

    /// `portsTrackVariableTypeChanges`.
    #[test]
    fn it_is_the_same_port_when_the_variable_is_called_or_typed_otherwise() {
        let mut graph = graph();
        let (sub, node) = inline(&mut graph, None);
        let v = expose(&mut graph, sub, "v", INT, VariableKind::Input);
        let key = PortKey::input(node, v.to_string());
        assert_eq!(graph.port(&key).unwrap().data_type, INT);

        graph.edit_local_subgraph(sub, |sub| sub.edit_variable(v, |v| v.data_type = STRING));
        assert_eq!(sides(&graph, node), (1, 0));
        assert_eq!(graph.port(&key).unwrap().data_type, STRING);
        graph.edit_local_subgraph(sub, |sub| sub.rename(v, "renamed"));
        assert_eq!(sides(&graph, node), (1, 0));
        assert_eq!(graph.port(&key).unwrap().title(), "renamed");
    }

    /// `deletingExposedVariableRemovesOuterPort`.
    #[test]
    fn it_goes_with_the_variable() {
        let mut graph = graph();
        let (sub, node) = inline(&mut graph, None);
        let v = expose(&mut graph, sub, "v", INT, VariableKind::Input);
        assert_eq!(sides(&graph, node), (1, 0));
        graph.edit_local_subgraph(sub, |sub| sub.delete_variables(&[v]));
        assert_eq!(sides(&graph, node), (0, 0));
    }

    /// `externalSaveBroadcastReDefinesPorts`.
    #[test]
    fn they_follow_a_graph_that_was_saved_somewhere_else() {
        const PATH: &str = "test/sub_broadcast.tag";
        let mut before = graph();
        variable(&mut before, "ein", INT, VariableKind::Input);
        let mut after = graph();
        variable(&mut after, "eout", STRING, VariableKind::Output);
        let file = Rc::new(RefCell::new(Rc::new(before)));

        let mut graph = graph();
        let read = Rc::clone(&file);
        graph.set_resolver(Some(Rc::new(move |path| {
            (path == PATH).then(|| Rc::clone(&read.borrow()))
        })));
        let at_path = SubgraphTarget::External(PATH.into());
        let node = graph.create_subgraph_node(at_path, "ext", Vec2::ZERO);
        let node = node.unwrap();
        assert_eq!(sides(&graph, node), (1, 0));

        let graph = Rc::new(RefCell::new(graph));
        let registry = SubgraphRegistry::default();
        let _open = registry.register(&graph);
        file.replace(Rc::new(after));
        assert_eq!(sides(&graph.borrow(), node), (1, 0), "nobody said so yet");
        registry.notify_saved(PATH);
        assert_eq!(sides(&graph.borrow(), node), (0, 1));
    }

    /// `subgraphRegistryListenerReceivesBroadcast`.
    #[test]
    fn whoever_listens_is_told_which_graph_was_saved_until_they_do_not() {
        const PATH: &str = "test/registry_listener.tag";
        let registry = SubgraphRegistry::default();
        let received: Rc<RefCell<Vec<String>>> = Rc::default();
        let told = Rc::clone(&received);
        let mut listening = registry.on_saved(move |path| told.borrow_mut().push(path.to_owned()));
        registry.notify_saved(PATH);
        assert_eq!(received.take(), [PATH]);
        listening.unsubscribe();
        registry.notify_saved(PATH);
        assert!(received.take().is_empty());
    }

    fn with_kinds(kinds: &[VariableKind]) -> GraphModel {
        let mut kind = TestGraph::new("TestGraph");
        kind.kinds = kinds.to_vec();
        // A subgraph of the same kind has the same rules, as in Java.
        kind.model()
    }

    /// `graphCanDisableSubgraphVariablePorts`.
    #[test]
    fn a_graph_can_have_none() {
        let mut graph = with_kinds(&[]);
        let (sub, node) = inline(&mut graph, None);
        let read = expose(&mut graph, sub, "in", INT, VariableKind::Input);
        let written = expose(&mut graph, sub, "out", INT, VariableKind::Output);
        let sub = graph.local_subgraph(sub).unwrap();
        for uid in [read, written] {
            let modifiers = sub.variable(uid).unwrap().modifiers;
            assert_eq!(modifiers, ModifierFlags::None);
        }
        assert_eq!(sides(&graph, node), (0, 0));
    }

    /// `graphCanRestrictSubgraphVariablePortDirection`.
    #[test]
    fn a_graph_can_have_them_on_one_side() {
        let mut graph = with_kinds(&[VariableKind::Input]);
        let (sub, node) = inline(&mut graph, None);
        let read = expose(&mut graph, sub, "in", INT, VariableKind::Input);
        let written = expose(&mut graph, sub, "out", INT, VariableKind::Output);
        let modifiers = |graph: &GraphModel, uid| {
            let sub = graph.local_subgraph(sub).unwrap();
            sub.variable(uid).unwrap().modifiers
        };
        assert_eq!(modifiers(&graph, read), ModifierFlags::Read);
        assert_eq!(modifiers(&graph, written), ModifierFlags::None);
        assert_eq!(sides(&graph, node), (1, 0));

        let write = |v: &mut VariableDeclarationModel| v.modifiers = ModifierFlags::Write;
        graph.edit_local_subgraph(sub, |sub| sub.edit_variable(written, write));
        assert_eq!(modifiers(&graph, written), ModifierFlags::None);
        assert_eq!(sides(&graph, node), (1, 0));
    }
}

mod extracting {
    use super::*;

    fn constant(graph: &mut GraphModel, value: f32, position: Vec2) -> PortKey {
        let node = graph.create_constant_node(TypeHandle::FLOAT, json!(value), position);
        PortKey::output(node.unwrap(), "Output_0")
    }

    fn add_at(graph: &mut GraphModel, x: f32, y: f32) -> Uuid {
        graph.create_node("TestAddNode", Vec2::new(x, y)).unwrap()
    }

    /// `extractSelectionToLocalSubgraph`.
    #[test]
    fn a_wire_that_is_cut_goes_through_a_variable() {
        let mut graph = graph();
        let c1 = constant(&mut graph, 1.0, Vec2::ZERO);
        let c2 = constant(&mut graph, 2.0, Vec2::new(0.0, 50.0));
        let [a, b, c] = [200.0, 400.0, 600.0].map(|x| add_at(&mut graph, x, 0.0));
        let out = |node| PortKey::output(node, "out");
        for (to, from) in [
            (PortKey::input(a, "in1"), c1.clone()),
            (PortKey::input(a, "in2"), c2.clone()),
            (PortKey::input(b, "in1"), out(a)),
            (PortKey::input(c, "in1"), out(b)),
        ] {
            graph.create_wire(&to, &from).unwrap();
        }

        let made = graph.extract_to_local_subgraph(&[a, b]).unwrap();
        assert_eq!(graph.nodes().count(), 4);
        assert!(graph.node(a).is_none() && graph.node(b).is_none());
        assert_eq!(sides(&graph, made), (2, 1));
        let [sub] = graph.local_subgraphs() else {
            panic!("there is one");
        };
        assert_eq!(sub.variables().count(), 3);
        let with = |modifiers| sub.variables().filter(|v| v.modifiers == modifiers).count();
        assert_eq!(
            (with(ModifierFlags::Read), with(ModifierFlags::Write)),
            (2, 1)
        );
        let is_custom = |node: &&NodeModel| matches!(node.kind, NodeKind::Custom(_));
        assert_eq!(sub.nodes().filter(is_custom).count(), 2);

        assert_eq!(graph.wires().count(), 3);
        for wire in graph.wires() {
            assert!(wire.from.node == made || wire.to.node == made, "{wire:?}");
        }
        for key in [c1, c2, PortKey::input(c, "in1")] {
            assert_eq!(graph.connected_ports(&key).len(), 1);
        }
        assert_eq!(reload(&graph).local_subgraphs().len(), 1);
    }

    /// `extractAcceptsPlacematAndStickyNote`. The wire in the selection is passed over.
    #[test]
    fn a_placemat_and_a_note_go_along() {
        let mut graph = graph();
        let (a, b) = (
            add_at(&mut graph, 10.0, 10.0),
            add_at(&mut graph, 80.0, 10.0),
        );
        let mat = graph.create_placemat("pm", Vec2::ZERO, Vec2::new(200.0, 150.0));
        let note = graph.create_sticky_note(Vec2::new(20.0, 60.0));
        let c1 = constant(&mut graph, 1.0, Vec2::new(-100.0, 10.0));
        let crossing = graph.create_wire(&PortKey::input(a, "in1"), &c1).unwrap();

        let made = graph.extract_to_local_subgraph(&[a, b, mat, note, crossing]);
        let made = made.unwrap();
        assert_eq!(graph.nodes().count(), 2);
        assert_eq!(
            (graph.placemats().count(), graph.sticky_notes().count()),
            (0, 0)
        );
        let sub = &graph.local_subgraphs()[0];
        assert_eq!(
            (sub.placemats().count(), sub.sticky_notes().count()),
            (1, 1)
        );
        assert_eq!(sides(&graph, made), (1, 0));
    }

    /// `extractRejectsPlacematWithExternalNode`.
    #[test]
    fn a_placemat_does_not_go_without_what_is_on_it() {
        let mut graph = graph();
        let a = add_at(&mut graph, 10.0, 10.0);
        add_at(&mut graph, 80.0, 10.0);
        let mat = graph.create_placemat("pm", Vec2::ZERO, Vec2::new(200.0, 150.0));
        let before = graph.to_value();
        assert_eq!(graph.extract_to_local_subgraph(&[a, mat]), None);
        assert_eq!(graph.to_value(), before);
        assert_eq!((graph.nodes().count(), graph.placemats().count()), (2, 1));
    }

    /// `extractTransplantsLocalSubgraphReference`. Java moves the subgraph, and this copies it: it has
    /// another uid afterwards, and is still only there once.
    #[test]
    fn a_subgraph_goes_along_with_the_node_that_shows_it() {
        let mut graph = graph();
        let (old, node) = inline(&mut graph, None);
        expose(&mut graph, old, "v", INT, VariableKind::Input);
        assert_eq!(graph.local_subgraphs().len(), 1);

        graph.extract_to_local_subgraph(&[node]).unwrap();
        let [outer] = graph.local_subgraphs() else {
            panic!("the old one is gone from here");
        };
        let [moved] = outer.local_subgraphs() else {
            panic!("and is in there");
        };
        assert_ne!(moved.uid(), old);
        assert_eq!(moved.variables().next().unwrap().name, "v");
        let is_subgraph = |node: &&NodeModel| matches!(node.kind, NodeKind::Subgraph { .. });
        let pasted = outer.nodes().find(is_subgraph).unwrap().uid;
        assert_eq!(shown(outer, pasted), moved.uid());
        assert_eq!(sides(outer, pasted), (1, 0));
    }
}

mod pasting {
    use super::*;

    /// `copyPasteLocalSubgraphInSameGraph`.
    #[test]
    fn a_node_and_its_copy_do_not_share_a_graph() {
        let mut graph = graph();
        let (sub, node) = inline(&mut graph, None);
        expose(&mut graph, sub, "v", INT, VariableKind::Input);
        assert_eq!(graph.local_subgraphs().len(), 1);

        let copied = graph.copy_elements(&[node]);
        let pasted = graph.paste_elements(&copied, Vec2::splat(50.0), &|_| true);
        let twin = pasted.nodes[&node];
        assert_ne!(twin, node);
        assert_eq!(graph.position(twin), Some(Vec2::splat(50.0)));
        assert_eq!(graph.local_subgraphs().len(), 2);
        let copy = shown(&graph, twin);
        assert_ne!(copy, sub);

        expose(&mut graph, copy, "v2", INT, VariableKind::Local);
        let variables = |uid| graph.local_subgraph(uid).unwrap().variables().count();
        assert_eq!((variables(sub), variables(copy)), (1, 2));
    }

    /// `copyPasteLocalSubgraphCrossGraph`.
    #[test]
    fn a_graph_goes_with_its_node_into_another() {
        let mut source = graph();
        let (sub, node) = inline(&mut source, None);
        expose(&mut source, sub, "v", INT, VariableKind::Input);
        let before = source.to_value();
        let mut into = graph();
        assert!(into.local_subgraphs().is_empty());

        let copied = source.copy_elements(&[node]);
        let pasted = into.paste_elements(&copied, Vec2::ZERO, &|_| true);
        let [copy] = into.local_subgraphs() else {
            panic!("there is one");
        };
        assert_eq!(copy.variables().count(), 1);
        assert_eq!(shown(&into, pasted.nodes[&node]), copy.uid());
        assert_eq!(sides(&into, pasted.nodes[&node]), (1, 0));
        assert_eq!(source.to_value(), before);
        assert_eq!(source.local_subgraphs()[0].uid(), sub);
    }
}

/// `GraphCrossTypeSubgraphTest`.
mod kinds {
    use super::*;

    const OTHER: &str = "AnnotatedOtherGraph";

    /// `foreignLocalSubgraphRoundTrip`.
    #[test]
    fn a_subgraph_of_another_kind_is_still_of_that_kind() {
        let mut graph = graph();
        let (sub, node) = inline(&mut graph, Some(OTHER));
        expose(&mut graph, sub, "vIn", INT, VariableKind::Input);
        assert_eq!(sides(&graph, node), (1, 0));

        let loaded = reload(&graph);
        let [restored] = loaded.local_subgraphs() else {
            panic!("there is one");
        };
        assert_eq!((restored.graph().name(), restored.uid()), (OTHER, sub));
        assert_eq!(shown(&loaded, node), sub);
        assert_eq!(sides(&loaded, node), (1, 0));
    }

    /// `compatibilityGating`.
    #[test]
    fn a_graph_says_which_kinds_it_takes_and_always_takes_its_own() {
        let graph = graph();
        let kind = |class| {
            let made = graph.create_local_subgraph(class);
            made.map(|sub| sub.graph().name().to_string())
        };
        assert_eq!(kind(Some(OTHER)).as_deref(), Some(OTHER));
        assert_eq!(kind(Some("ModFilteredTestGraph")), None);
        assert_eq!(kind(Some("TestGraph")).as_deref(), Some("TestGraph"));
        assert_eq!(kind(None).as_deref(), Some("TestGraph"));
    }

    /// `legacyLocalSubgraphWithoutGraphClass`.
    #[test]
    fn a_save_that_does_not_say_the_kind_means_its_own() {
        let mut graph = graph();
        let (sub, _) = inline(&mut graph, None);
        expose(&mut graph, sub, "v", INT, VariableKind::Input);
        let mut saved = graph.to_value();
        let inner = saved["localSubGraphs"][0].as_object_mut().unwrap();
        assert_eq!(inner.remove("graphClass"), Some(Value::from("TestGraph")));

        let loaded = load(&saved);
        let [restored] = loaded.local_subgraphs() else {
            panic!("there is one");
        };
        assert_eq!(restored.graph().name(), "TestGraph");
        assert_eq!(restored.variables().count(), 1);
    }
}
