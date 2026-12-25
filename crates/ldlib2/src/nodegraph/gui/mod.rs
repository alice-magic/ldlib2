//! `com.lowdragmc.lowdraglib2.nodegraphtookit.gui` — the canvas a graph is drawn and edited on.
//!
//! The [model](crate::nodegraph) is data, and does not know that anybody looks. This is who looks: where
//! everything is, what the pointer is on, what is done to the graph and how that is taken back, and a
//! list of what to draw. There is no device in it and no window.
//!
//! ```text
//! let mut view = GraphView::new(&graph, preferences);
//! view.lay_out(&graph, &kit);                   // how large the nodes are, and what is on them
//! view.set_area(&graph, area);
//! view.pointer_down(&graph, at, 0, modifiers);  // … and move, and up: the graph changes
//! view.undo(&mut graph);
//! let items = view.draw_all(&graph, &kit);
//! ```
//!
//! In a UI that is [`GraphCanvas::with_nodes`], and what the canvas cannot do by itself it asks for:
//!
//! ```text
//! canvas.on_request(move |request| match request {
//!     Request::Rename(uid) => inline::rename(&kit, &element, *uid),
//!     Request::EditValue(place) => inline::edit_value(&kit, &element, place),
//!     Request::Library { .. } | Request::BlockLibrary(_) => library::open(&kit, &element, request, None),
//!     …
//! });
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
//! | [`node`], [`node_preview`] | `gui/node` | where is what on a node |
//! | [`paper`] | `gui/wiget` | the same of a placemat and a note |
//! | [`node_draw`] | the halves of both that draw | what does it look like from near |
//! | [`press`] | the halves that listen | what does a click there do |
//! | [`element`], [`link`] | the constructor of `GraphView`, `GraphBreadcrumb`, `ModelElement` | how is it part of a UI |
//! | — | | |
//! | [`inline`] | `startInlineRename`, three times | what does the user type |
//! | [`inspect`] | `gui/util`, `GraphInspector`, every `onSelectionInspect` | what can be set |
//! | [`library`] | `gui/itemlibrary` | what node do they want |
//! | [`blackboard`] | `gui/blackboard` | which variables are there |
//! | [`debugger`] | `gui/ui/debugger` | what is in this UI |
//!
//! Those below the second line are panels and fields, made of the elements every other UI is made of. Above it
//! nothing is an element but the canvas. That line is where Java's 27 classes for a node went: see [`node`].
//!
//! [`canvas`] has the reasoning about `GraphView`, which is what decided all this.
//!
//! # What is not here
//!
//! - `gui/dependency`: `UIDependencies`, `DependencyTypes` and the two visitors. They tell every widget when one
//!   it depends on changes, a node when an option does, a port when its wire goes. Nothing here keeps a copy of
//!   what it shows, so there is nobody to tell. For whoever does,
//!   [`take_refresh`](canvas::GraphView::take_refresh) says what changed.
//! - The colour popup and the menu for [`Request::PickColor`] and [`Request::Menu`], which are a
//!   [`ColorSelector`](crate::gui::ui::elements::color::ColorSelector) and a
//!   [`Menu`](crate::gui::ui::elements::menu::Menu) and a line of code for a host.

pub mod area;
mod arrange;
pub mod blackboard;
pub mod canvas;
pub mod command;
pub mod debugger;
pub mod draw;
pub mod element;
#[cfg(test)]
pub(super) mod fixture;
pub mod history;
pub mod inline;
pub mod inspect;
pub mod layout;
pub mod library;
pub mod link;
pub mod menu;
pub mod node;
pub mod node_draw;
pub mod node_preview;
#[cfg(test)]
mod node_tests;
pub mod panels;
pub mod paper;
pub mod preferences;
pub mod press;
pub mod preview;
pub mod scene;
pub mod snap;
#[cfg(test)]
mod tests;
pub mod viewport;
pub mod wire;

pub use area::Area;
pub use blackboard::Blackboard;
pub use canvas::{CopiedElements, GraphView, Hit, Refresh, Request, WireDrag, WireTarget};
pub use command::{
    Command, CommandError, Connection, LooseEnd, NewNode, NodeSource, Outcome, PortalCut,
};
pub use debugger::UiDebugger;
pub use draw::{DrawItem, paint};
pub use element::{GraphCanvas, breadcrumb};
pub use history::{History, MAX_HISTORY};
pub use inspect::{ElementInspector, InspectorLink};
pub use layout::{GraphLayoutAlgorithm, LayoutBox, LayoutDirection, LayoutEdge, LayoutOptions};
pub use library::LibraryItem;
pub use link::CanvasLink;
pub use menu::MenuChoice;
pub use node::{NodeLayout, NodeLook, NodePart, PortSpot, ValuePlace};
pub use node_preview::{NodePreview, NodePreviewContext, PreviewMaker};
pub use panels::{DockManager, DockSlot, GraphPanel};
pub use preferences::{PreferenceStore, Preferences};
pub use scene::{Measures, NodeBox, Scene};
pub use snap::{Reach, SnapAnchor, SnapGuide, SnapResult, SnapSettings};
pub use viewport::{Viewport, ViewportStyle};
pub use wire::{WireEnd, WirePath, WireRouteStyle};
