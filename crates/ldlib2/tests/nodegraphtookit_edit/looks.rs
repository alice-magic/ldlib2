//! `GraphNodePreviewTest` and `GraphRenameColorTest` — what a node keeps of how it is shown: whether its
//! preview is open, its name and its colour.
//!
//! A preview is no element in here with a state that mirrors the node's. It is there when the node's class has
//! one, and open when [`NodeSettings::preview_expanded`] says so. That leaves out whether an orphan has the
//! element (`orphanSpawnSkipsPreview`), and the half of the others that compares the two.

use glam::Vec2;
use ldlib2::nodegraph::*;
use uuid::Uuid;

use crate::nodes::*;

#[track_caller]
fn is_open(graph: &GraphModel, node: Uuid) -> bool {
    let node = graph.node(node).unwrap();
    assert!(node.kind.has_preview());
    node.settings.preview_expanded
}

#[track_caller]
fn open(graph: &mut GraphModel, node: Uuid, is_open: bool) {
    assert!(graph.edit_node(node, |node| node.preview_expanded = is_open));
}

/// `previewAutoCreatedAndDependent` and `previewDefaultExpandedApi`.
#[test]
fn a_preview_comes_with_the_node_and_as_open_as_its_class_says() {
    let mut graph = graph();
    let preview = node(&mut graph, "test_preview", 0.0, 0.0);
    assert!(is_open(&graph, preview));
    let new = &graph.changes().new_models;
    assert!(new.contains(&ElementId::Preview(preview)));

    let plain = node(&mut graph, "test_add", 50.0, 0.0);
    assert!(!graph.node(plain).unwrap().kind.has_preview());
    let new = &graph.changes().new_models;
    assert!(!new.contains(&ElementId::Preview(plain)));

    let collapsed = node(&mut graph, "test_collapsed_preview", 50.0, 0.0);
    assert!(!is_open(&graph, collapsed));
}

/// `orphanSpawnSkipsPreview`: a node that is in no graph announces no preview to one.
#[test]
fn an_orphan_announces_no_preview() {
    let mut graph = graph();
    let class = TestGraph::new().nodes;
    let class = class.into_iter().find(|class| class.name == "test_preview");
    let before = graph.take_changes();
    assert!(before.is_empty());
    let orphan = graph.instantiate(NodeModel::new(NodeKind::of(class.unwrap())));
    assert!(orphan.port(PortDirection::Input, "in").is_some());
    assert!(graph.changes().is_empty() && graph.element(orphan.uid).is_none());
}

/// `duplicateCopiesExpandedState` and `duplicatePreviewStateOverridesDefault` — whatever its class says, a
/// copy is as open as the original.
#[test]
fn a_copy_is_as_open_as_the_original() {
    for (class, expected) in [("test_preview", false), ("test_collapsed_preview", true)] {
        let mut graph = graph();
        let original = node(&mut graph, class, 0.0, 0.0);
        open(&mut graph, original, expected);
        let copied = graph.copy_elements(&[original]);
        let pasted = graph.paste_elements(&copied, Vec2::new(50.0, 0.0), &|_| true);
        assert_eq!(is_open(&graph, pasted.elements[0]), expected, "{class}");
    }
}

/// `expandedStatePersistsRoundTrip` and `previewExpandedStateOverridesDefaultOnLoad`.
#[test]
fn a_preview_is_loaded_as_open_as_it_was() {
    for (class, expected) in [("test_preview", false), ("test_collapsed_preview", true)] {
        let mut graph = graph();
        let node = node(&mut graph, class, 0.0, 0.0);
        open(&mut graph, node, expected);
        assert_eq!(is_open(&reload(&graph), node), expected, "{class}");
    }
}

#[track_caller]
fn color_of(graph: &GraphModel, node: Uuid) -> Option<i32> {
    graph.node(node).unwrap().settings.color
}

const BLUE: i32 = 0xFF11_2233_u32 as i32;
const ORANGE: i32 = 0xFFAA_5500_u32 as i32;

/// `abstractNodeModelColorStoragePersisted`.
#[test]
fn a_node_keeps_its_color() {
    let mut graph = graph();
    let add = node(&mut graph, "test_add", 0.0, 0.0);
    assert_eq!(color_of(&graph, add), None);
    assert!(graph.set_color(add, Some(BLUE)));
    assert_eq!(color_of(&graph, add), Some(BLUE));
    assert_eq!(color_of(&reload(&graph), add), Some(BLUE));
}

/// `renamableJudgmentRespectsCapabilityAndInterface` and `wireIsNeitherRenamableNorColorable`. That something
/// has a name at all is what `IHasName` says in Java, and here whether [`GraphModel::rename`] does anything.
#[test]
fn what_can_be_renamed_is_what_has_a_name() {
    let mut graph = graph();
    let placemat = graph.create_placemat("p", Vec2::ZERO, Vec2::splat(100.0));
    let note = graph.create_sticky_note(Vec2::ZERO);
    let add = node(&mut graph, "test_add", 50.0, 0.0);
    let inner = graph.create_local_subgraph(None).unwrap();
    let target = SubgraphTarget::Local(graph.add_local_subgraph(inner));
    let subgraph = graph.create_subgraph_node(target, "s", Vec2::ZERO).unwrap();
    let infos = VariableCreationInfos::new("v", TypeHandle::INT, VariableKind::Local);
    let variable = graph.create_variable(infos).unwrap();
    let constant = graph.create_constant_node(TypeHandle::FLOAT, 1.0.into(), Vec2::ZERO);
    let constant = constant.unwrap();
    let from = graph.node(constant).unwrap().ports(PortDirection::Output);
    let from = from.iter().next().unwrap().key.clone();
    let wire = graph
        .create_wire(&PortKey::input(add, "in1"), &from)
        .unwrap();

    let can = |uid, capability| graph.capabilities(uid).has(capability);
    for uid in [placemat, subgraph, variable] {
        assert!(
            can(uid, Capabilities::RENAMABLE),
            "{:?}",
            graph.element(uid)
        );
    }
    for uid in [add, note, wire] {
        assert!(
            !can(uid, Capabilities::RENAMABLE),
            "{:?}",
            graph.element(uid)
        );
    }
    assert!(!can(wire, Capabilities::COLORABLE));
    for uid in [placemat, subgraph, variable] {
        assert!(graph.rename(uid, "new name"));
    }
    for uid in [note, wire] {
        assert!(!graph.rename(uid, "new name"));
    }
}

/// `subgraphNodeTitleFollowsName`.
#[test]
fn the_title_of_a_subgraph_is_its_name() {
    let mut graph = graph();
    let inner = graph.create_local_subgraph(None).unwrap();
    let target = SubgraphTarget::Local(graph.add_local_subgraph(inner));
    let node = graph.create_subgraph_node(target, "Subgraph", Vec2::ZERO);
    let node = node.unwrap();
    assert_eq!(graph.title(node).as_deref(), Some("Subgraph"));
    assert!(graph.rename(node, "Foo"));
    assert_eq!(graph.title(node).as_deref(), Some("Foo"));
}

/// `colorableSettersRoundTrip`.
#[test]
fn a_placemat_keeps_its_color() {
    let mut graph = graph();
    let uid = graph.create_placemat("p", Vec2::ZERO, Vec2::splat(100.0));
    assert!(graph.set_color(uid, Some(ORANGE)));
    for graph in [reload(&graph), graph] {
        let placemat = graph.placemats().next().unwrap();
        assert_eq!((placemat.color, placemat.color()), (Some(ORANGE), ORANGE));
    }
}

/// `resetColorRestoresDefault`.
#[test]
fn a_color_that_is_reset_is_the_default() {
    let mut graph = graph();
    let add = node(&mut graph, "test_add", 0.0, 0.0);
    assert!(graph.set_color(add, Some(BLUE)));
    assert!(graph.set_color(add, None));
    assert_eq!(color_of(&graph, add), None);

    let mat = graph.create_placemat("p", Vec2::ZERO, Vec2::splat(100.0));
    let color = |graph: &GraphModel| graph.placemats().next().unwrap().color();
    let default = color(&graph);
    assert!(graph.set_color(mat, Some(BLUE)));
    assert_eq!(color(&graph), BLUE);
    assert!(graph.set_color(mat, None));
    assert_eq!(color(&graph), default);
    // Once more does nothing, and says so.
    graph.take_changes();
    assert!(!graph.set_color(mat, None));
    assert!(graph.changes().is_empty());
    assert_eq!(color_of(&reload(&graph), add), None);
}
