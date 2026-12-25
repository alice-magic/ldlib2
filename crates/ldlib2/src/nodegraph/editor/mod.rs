//! `com.lowdragmc.lowdraglib2.nodegraphtookit.editor` — graphs in files: which there are, opening one, going from
//! it into those it shows, and saving each to where it is from.
//!
//! [`gui`](super::gui) is a canvas for a graph that somebody lends it. This is who has the graph.
//!
//! # What was here before
//!
//! | Java | Here |
//! |---|---|
//! | `GraphEditorView` | [`view`] |
//! | `GraphResource`, `GraphResourceProviderContainer` | [`resource`] |
//! | `SubgraphRegistry` | [`registry`] |
//! | `IGraphReferenceResolver` | [`GraphResolver`](super::graph::GraphResolver), and [`GraphOrigin`] |
//! | `gui/GraphBreadcrumb` | [`breadcrumb`](super::gui::breadcrumb), which [`view`] puts to use |
//!
//! The last two were there, and stay where they are. `IGraphReferenceResolver` has three methods, and a graph
//! only ever calls the first. That is a function from a path to a graph, and the type for it is in the model. The
//! others are the editor's:
//!
//! - `save` writes a graph back to the file it is from. In Java the view asks the resolver of the *root* graph to
//!   save one it went into, and for those that are elsewhere there is a second way around it, the `saveHandler`.
//!   Here a graph that is opened to be edited comes with where it is from, a [`GraphOrigin`], and is saved there.
//! - `getSourceResource` is asked by the canvas whether a graph that is dropped is of a kind the host takes.
//!   [`drop_graph`](super::gui::GraphView::drop_graph) looks at the graph itself.
//!
//! # How it is split
//!
//! By what one can do without. [`view`] needs an origin and no resources, so a mod whose graphs are in its project
//! has the whole editor for them. [`resource`] is for graphs that are resources, and has what makes them so: the
//! [`ResourceKind`](crate::editor::resource::ResourceKind), the lookup, and the view for
//! [`EditorResources`](crate::editor::ui::resource_host::EditorResources). [`registry`] is known to both.
//!
//! # What is the host's
//!
//! Drawing, and nothing else. The [`GraphCanvas`](super::gui::GraphCanvas) draws itself in whatever UI it is in,
//! and what it [asks](super::gui::Request) of whoever is around it, [`view`] answers: names and values that are
//! typed, the library, the menu, a colour, and the graph behind a node.
//!
//! What is around the canvas besides the header is up to a [`GraphResource::frame`]. In Java the canvas brings its
//! blackboard and its inspector along. Both are made for a canvas here, [`Blackboard`](super::gui::Blackboard) and
//! [`InspectorLink`](super::gui::InspectorLink), and where they go is for whoever has room for them to say.

pub mod registry;
pub mod resource;
#[cfg(test)]
mod tests;
pub mod view;

pub use registry::SubgraphRegistry;
pub use resource::{DraggingGraph, GraphLibrary, GraphResource, resource_kind};
pub use view::{FrameMaker, GraphEditorView, GraphOrigin, GraphTools};
