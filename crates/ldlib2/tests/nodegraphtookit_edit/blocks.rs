//! `ContextBlockTest` — a context, and the blocks in it.
//!
//! What Java asks twice, whether a block knows its context and whether the graph knows the block, are both
//! asked of the graph here: a block says which context it is in by uid.

use glam::Vec2;
use ldlib2::nodegraph::*;
use serde_json::json;
use uuid::Uuid;

use crate::nodes::*;

/// `createContext`, with these blocks in it.
#[track_caller]
fn context<const N: usize>(graph: &mut GraphModel, blocks: [&str; N]) -> (Uuid, [Uuid; N]) {
    let context = node(graph, "test_context", 0.0, 0.0);
    let blocks = blocks.map(|class| graph.insert_block(context, class, None).unwrap());
    (context, blocks)
}

#[track_caller]
fn blocks_of(graph: &GraphModel, context: Uuid) -> &[Uuid] {
    graph.node(context).unwrap().kind.blocks()
}

fn context_of(graph: &GraphModel, block: Uuid) -> Option<Uuid> {
    graph.node(block)?.kind.context()
}

/// `contextBlockBasicOperations`.
#[test]
fn blocks_are_inserted_moved_and_removed() {
    let mut graph = graph();
    let (context, [a, b]) = context(&mut graph, ["test_block_a", "test_block_b"]);
    assert_eq!(blocks_of(&graph, context), [a, b]);
    assert_eq!(context_of(&graph, a), Some(context));
    assert_eq!(context_of(&graph, b), Some(context));

    assert!(graph.move_block(b, 0));
    assert_eq!(blocks_of(&graph, context), [b, a]);

    graph.delete_elements(&[a]);
    assert_eq!(blocks_of(&graph, context), [b]);
    assert!(graph.element(a).is_none());
}

/// `incompatibleBlockRejected`. Java throws.
#[test]
fn a_block_that_is_for_no_context_is_refused() {
    let mut graph = graph();
    let (context, []) = context(&mut graph, []);
    let refused = graph.insert_block(context, "test_unrelated_block", None);
    assert_eq!(refused, Err(GraphError::BlockNotAccepted));
    assert!(blocks_of(&graph, context).is_empty());
}

/// `contextBlockSerializationRoundTrip`.
#[test]
fn a_context_is_loaded_with_its_blocks_and_their_values() {
    let mut graph = graph();
    let (context, [a, b]) = context(&mut graph, ["test_block_a", "test_block_b"]);
    set_input(&mut graph, b, "inA", 123.5);

    let loaded = reload(&graph);
    assert_eq!(blocks_of(&loaded, context), [a, b]);
    assert_eq!(context_of(&loaded, a), Some(context));
    assert_eq!(constant(&loaded, b, "inA").value, json!(123.5));
}

/// `contextDeletionCascadesBlocks`.
#[test]
fn deleting_a_context_deletes_its_blocks() {
    let mut graph = graph();
    let (context, [a]) = context(&mut graph, ["test_block_a"]);
    graph.delete_nodes(&[context]);
    assert!(graph.element(context).is_none() && graph.element(a).is_none());
}

/// `contextWithBlocksCopyPaste` — a copy is a context of its own, with blocks of its own, and the wire
/// between those. Nothing of the original is touched.
#[test]
fn a_context_is_pasted_with_its_blocks_and_the_wire_between_them() {
    let mut graph = graph();
    let (context, [a, b]) = context(&mut graph, ["test_block_a", "test_block_b"]);
    let original = wire(&mut graph, a, b, "inA");
    let copied = graph.copy_elements(&[context]);
    let pasted = graph.paste_elements(&copied, Vec2::new(200.0, 0.0), &|_| true);

    let [new] = pasted.elements[..] else {
        panic!("{pasted:?}");
    };
    assert_ne!(new, context);
    let [new_a, new_b] = blocks_of(&graph, new)[..] else {
        panic!("{:?}", graph.node(new));
    };
    assert!(![a, b].contains(&new_a) && ![a, b].contains(&new_b));
    // The originals are still what their uids lead to.
    assert_eq!(blocks_of(&graph, context), [a, b]);
    assert_eq!(context_of(&graph, a), Some(context));
    assert_eq!(context_of(&graph, new_a), Some(new));
    assert_eq!(graph.nodes().count(), 2, "blocks are not counted");
    assert_eq!(graph.wires().count(), 2);
    let ends = |a, b| (PortKey::output(a, "out"), PortKey::input(b, "inA"));
    let (from, to) = ends(new_a, new_b);
    assert!(graph.wire_between(&from, &to).is_some());
    let wire = graph.wire(original).unwrap();
    assert_eq!((wire.from.clone(), wire.to.clone()), ends(a, b));
}
