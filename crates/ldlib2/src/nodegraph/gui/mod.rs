//! `com.lowdragmc.lowdraglib2.nodegraphtookit.gui` — the canvas a graph is drawn and edited on.
//!
//! The [model](crate::nodegraph) is data, and does not know that anybody looks. This is who looks: where
//! everything is, what the pointer is on, what is done to the graph and how that is taken back, and a
//! list of what to draw. There is no device in it and no window.
//!
//! ```text
//! let mut view = GraphView::new(&graph, preferences);
//! view.measures.set_node(node, …);              // whoever lays the nodes out
//! view.set_area(&graph, area);
//! view.pointer_down(&graph, at, 0, modifiers);  // … and move, and up: the graph changes
//! view.undo(&mut graph);
//! let items = view.draw(&graph);
//! ```
//!
//! # How it is split
//!
//! Not by Java's classes, for the largest of them is most of the package. A file here is something that
//! can be got wrong by itself, and tested without the others. Those above the line are arithmetic and know
//! no graph. Below it, each needs the ones before.
//!
//! | File | Java | What it answers |
//! |---|---|---|
//! | [`area`] | `Vector4f` | |
//! | [`snap`] | `gui/snap`, `SnapGuideElement` | where does something dragged land |
//! | [`wire`] | `gui/wire`, half of `WireElement` | which way does a wire go, and is it hit |
//! | [`layout`] | `gui/layout` | where should these boxes be |
//! | [`viewport`] | what `GraphView` has of `gui.ui.elements.GraphView` | what is seen, how large, in what detail |
//! | [`panels`] | `DockManager`, `DockSlot`, `GraphPanel`, `IGraphTool` | where are the panels |
//! | [`preferences`] | `GraphViewPreferences` | how was it set up last |
//! | — | | |
//! | [`scene`] | `ModelElement`, `GraphElement`, the maps in `GraphView` | where is everything in this graph |
//! | [`command`], `arrange` | `gui/command` | what can be done to it |
//! | [`history`] | `UndoableGraphCommand` | and undone |
//! | [`canvas`] | `GraphView`, `GraphChangeset`, `WireDragHelper`, half of `WireReroutePointElement` | what is the user doing |
//! | [`menu`] | `GraphView.createMenu` | what could they do |
//! | [`draw`], [`preview`] | the other halves, and `GraphPreview` | what does it look like |
//! | [`element`] | the constructor of `GraphView`, `GraphBreadcrumb` | how is it part of a UI |
//!
//! [`canvas`] has the reasoning about `GraphView`, which is what decided all this.
//!
//! # What is not here
//!
//! - The widgets on the canvas, of `gui/node`, `gui/wiget`, `gui/blackboard` and `gui/itemlibrary`. What
//!   the canvas needs of them goes in as [`Measures`], and what it needs them to do comes
//!   out as a [`Request`].
//! - `gui/dependency`, which has every widget told when one it depends on changes. Only nodes are widgets
//!   now, and [`take_refresh`](canvas::GraphView::take_refresh) says which of them did.
//! - `FieldValueInspector` and `GraphInspector`, see [`element`].

pub mod area;
mod arrange;
pub mod canvas;
pub mod command;
pub mod draw;
pub mod element;
#[cfg(test)]
mod fixture;
pub mod history;
pub mod layout;
pub mod menu;
pub mod panels;
pub mod preferences;
pub mod preview;
pub mod scene;
pub mod snap;
#[cfg(test)]
mod tests;
pub mod viewport;
pub mod wire;

pub use area::Area;
pub use canvas::{CopiedElements, GraphView, Hit, Refresh, Request, WireDrag, WireTarget};
pub use command::{
    Command, CommandError, Connection, LooseEnd, NewNode, NodeSource, Outcome, PortalCut,
};
pub use draw::{DrawItem, paint};
pub use element::{GraphCanvas, breadcrumb};
pub use history::{History, MAX_HISTORY};
pub use layout::{GraphLayoutAlgorithm, LayoutBox, LayoutDirection, LayoutEdge, LayoutOptions};
pub use menu::MenuChoice;
pub use panels::{DockManager, DockSlot, GraphPanel};
pub use preferences::{PreferenceStore, Preferences};
pub use scene::{Measures, NodeBox, Scene};
pub use snap::{Reach, SnapAnchor, SnapGuide, SnapResult, SnapSettings};
pub use viewport::{Viewport, ViewportStyle};
pub use wire::{WireEnd, WirePath, WireRouteStyle};
