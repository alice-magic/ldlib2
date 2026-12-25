//! `test/noddegraphtoolkit/` (the spelling is Java's), the half that is about what survives: a graph
//! that is saved and loaded, by the same code or by code that has moved on since, and graphs in graphs.
//!
//! | File | Java | Tests |
//! |---|---|---|
//! | [`graphs`] | `GraphSerializationTest`, its nodes, wires and ports, and `GraphHierarchySerializationTest` | 9 of 30, 3 |
//! | [`values`] | `GraphSerializationTest`, its constants, and `TypeCodecTest` | 21 of 30, 5 |
//! | [`subgraphs`] | `GraphSubgraphTest`, `GraphCrossTypeSubgraphTest` | 18, 3 |
//! | [`nodes`] | `TestGraph`, `AdaptingTestGraph`, `AnnotatedOtherGraph` and the nodes with ports to save | |
//!
//! It is a binary of its own because the other half of that package edits graphs and draws them, and
//! needs neither these nodes nor to be built again when they change. Nothing here needs the harness:
//! no test of these five suites has a screen.
//!
//! Every test names the Java test it comes from. The numbers are Java's.
//!
//! # What reads differently
//!
//! - Java looks for each element by uid and compares a few of its fields, and when the second save is not
//!   the first it writes a warning. Here the two saves have to be equal.
//! - A constant's owner is not a field but where the constant is, and a subgraph does not know the graph
//!   it is in. What Java asserts about `getOwner` and `getParentGraph` cannot be wrong here.
//! - A `defineNode()` between an edit and an assertion is gone where the graph does it by itself.
//! - A value is JSON, so one of a type nobody registered can be saved. Java drops it, and three tests are
//!   about it doing so quietly. [`values`] says for each what is asserted instead.
//!
//! # What was dropped
//!
//! - `subgraphRegistryListenerReceivesBroadcast` — that whoever registers with `SubgraphRegistry` is told
//!   when a graph is saved, and is not told any more once it unregistered. There is no such registry here.
//!   It would catch an editor that keeps showing the old ports of a graph another one saved, and one that
//!   was closed and still listens.
//! - `resolverSaveDefaultIsNoOp` — that `IGraphReferenceResolver.save` does nothing unless it is
//!   overridden. The resolver is a function that loads, and has no other half. It would catch a read-only
//!   editor that throws when it should not save.
//! - `portMissingAccessorWarnsOnce`, and the half of `typeHandleResolveFallsBackToClassForName` that is
//!   about `Class.forName`. There is no accessor to miss and no class to look up. The first would catch a
//!   save that logs a line for each node, the second a mod that is loaded in another order and loses its
//!   types.

mod graphs;
mod nodes;
mod subgraphs;
mod values;
