//! `NodePreviewElement` and `NodePreviewContext` — what a node shows of its value, under itself.
//!
//! # What a preview is without a device
//!
//! In Java it is a container the node may put widgets into, and most put one that runs a shader. Here
//! it is what everything else on the canvas is: a list of [`DrawItem`]s, in a box that is as wide as
//! the node and as high as the preview says. A swatch, a curve or a line of text is that and nothing
//! more. One that does take a device puts a [`DrawItem::Element`] with the uid of its node there, and
//! is handed that back by [`paint`](super::draw::paint), where the renderer is.
//!
//! # Where it comes from
//!
//! From [`GraphView::previews`](super::canvas::GraphView::previews), a function the host sets, and not
//! from a method of [`Node`](crate::nodegraph::Node) as in Java: the model does not know that anybody
//! draws. A node only says [that it has one](crate::nodegraph::Node::has_preview).
//!
//! It is asked whenever the nodes are laid out, for its height is a part of that, so `rebuild` and
//! `onUpdateNodePreview` are gone, and with them the hints that say when to call which.
//!
//! **Deviation.** A preview may fail. Its panel then says why, and the node is as good as any other. In
//! Java an exception in one takes the canvas along.

use std::rc::Rc;

use serde_json::Value;
use uuid::Uuid;

use super::draw::DrawItem;
use crate::gui::ui::elements::Toolkit;
use crate::nodegraph::graph::GraphModel;
use crate::nodegraph::port::PortKey;

/// `NodePreviewContext` — what a node knows when it draws its preview.
///
/// `container` and `element` are what is returned, `previewModel` is the node's
/// [`preview_expanded`](crate::nodegraph::NodeSettings::preview_expanded), and nobody is asked while it
/// is not, and a `graphView` would be borrowed.
#[derive(Clone, Copy)]
pub struct NodePreviewContext<'a> {
    /// The graph the node is in.
    pub graph: &'a GraphModel,
    /// `nodeModel`.
    pub node: Uuid,
    /// How much room there is from left to right.
    pub width: f32,
    /// To measure text with.
    pub kit: &'a Toolkit,
}

impl NodePreviewContext<'_> {
    /// The value written into an input. `None` when it has none, or a wire brings another.
    pub fn value(&self, input: &str) -> Option<Value> {
        let key = PortKey::input(self.node, input);
        let is_free = !self.graph.is_connected(&key);
        is_free.then(|| self.graph.port_value(&key)).flatten()
    }

    /// The value of one of the node's options.
    pub fn option(&self, id: &str) -> Option<Value> {
        let key = self.graph.node(self.node)?.option_key(id);
        self.graph.port_value(&key)
    }
}

/// What `onBuildNodePreview` puts into its container.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodePreview {
    /// How high it is.
    pub height: f32,
    /// What is in it, from its corner up left, at a zoom of one.
    pub items: Vec<DrawItem>,
}

/// `Node.onBuildNodePreview`, for every node there is. An error is shown in place of the preview.
pub type PreviewMaker = Rc<dyn Fn(&NodePreviewContext<'_>) -> Result<NodePreview, String>>;

/// Asks for a preview, and does not take one that could not be laid out. Without a `maker` it is empty.
pub(super) fn make(
    maker: Option<&PreviewMaker>,
    context: &NodePreviewContext<'_>,
) -> Result<NodePreview, String> {
    let preview = maker.map_or_else(|| Ok(NodePreview::default()), |maker| maker(context))?;
    if preview.height.is_finite() && preview.height >= 0.0 {
        Ok(preview)
    } else {
        Err(format!("a preview cannot be {} high", preview.height))
    }
}
