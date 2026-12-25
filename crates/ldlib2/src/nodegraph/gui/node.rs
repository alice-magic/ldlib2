//! `gui/node/` — how a node is laid out, and what it looks like.
//!
//! # A node is a draw list, and no widget
//!
//! Java has 27 classes here, for a node is a tree of up to sixty elements: a title in a title bar, a
//! container for ports with a container for each side with an element for each port with a connector in
//! it. All a tree like that decides is how large the node is and where its parts are, and that is
//! arithmetic. So a node is one function: `Content` is what there is to show, taken from the graph, and
//! `Content::place` puts it into rows. Out of that comes a [`NodeLayout`], and it is the only place
//! where any of it is worked out:
//!
//! - its **sizes** go into [`Measures`](super::scene::Measures), which is where
//!   [`Scene`](super::scene::Scene) has the ends of the wires from;
//! - its **items** are what is drawn, see [`node_draw`](super::node_draw);
//! - its **parts** are what can be pressed, see [`press`](super::press).
//!
//! The three cannot disagree, since nobody works them out twice. A
//! [`Widget`](crate::gui::ui::widget::Widget) for each node would have been a second copy of the graph
//! to keep up to date, which is what [`canvas`](super::canvas) got rid of. What does take a widget,
//! typing, gets one for as long as it takes: see [`inline`](super::inline).
//!
//! # Where the classes went
//!
//! | Java | Here |
//! |---|---|
//! | `NodeElement`, `CollapsibleInOutNodeElement`, `SubgraphNodeElement` | `Content::place` |
//! | `NodeTitleElement`, `CollapsibleNodeTitleElement` | `add_title` |
//! | `CapsuleNodeElement`, `ConstantNodeElement`, `ConstantNodeEditorElement`, `VariableNodeElement` | `place_capsule`: a row with whatever the kind of node has in it |
//! | `ContextNodeElement`, `BlockListContainerElement` | `add_blocks` |
//! | `BlockNodeElement` | the same as any node, inside of another. Dragging one is in [`press`](super::press) |
//! | `PortContainer`, and five classes that have one in them | `add_ports` for the sides, `add_strip` for above and below |
//! | `PortElement`, `VerticalPortElement`, the four connectors | [`PortSpot`], and a `PortRow` while it is laid out |
//! | `PortConstantEditorElement`, the rows of `NodeOptionsInspector` | `ValueLook` |
//!
//! `BlockNodeElement` needs no block of the game's, and so neither
//! [`Game`](crate::gui::ui::elements::Game) nor a closure: a block here is a node that lives in
//! another.
//!
//! # What was dropped
//!
//! - The icons of nodes and of types, which the model left out.
//! - Reusing the elements of ports and blocks when their order changes. There are none.
//! - `updateUIFromModel` and `hasModelDependenciesChanged` in every class: a node is laid out from what
//!   the graph is now.
//!
//! # Deviations
//!
//! - A context shows its vertical ports. Java leaves them out, and their wires end in the corner of the
//!   window.
//! - [`hide_connected_ports_editor`](crate::nodegraph::Graph::hide_connected_ports_editor) is heeded.
//!   In Java the editor of a port with a wire is removed before anybody asks.
//! - A text that is too long for its field is cut. The field does not grow.

use std::collections::HashMap;

use glam::Vec2;
use serde_json::Value;
use uuid::Uuid;

use super::area::Area;
use super::canvas::GraphView;
use super::draw::{DrawItem, WHITE};
use super::node_preview::{self, NodePreview, NodePreviewContext};
use super::scene::NodeBox;
use crate::configurator::core::{ColorMode, Configurable};
use crate::gui::texture::Icons;
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::style::values::Texture;
use crate::nodegraph::element::Capabilities;
use crate::nodegraph::graph::GraphModel;
use crate::nodegraph::node::{NodeKind, NodeModel};
use crate::nodegraph::port::{
    PortConnectorUi, PortDirection, PortKey, PortModel, PortModelOptions, PortOrientation,
};
use crate::nodegraph::variable::ModifierFlags;
use crate::utils::ColorUtils;

/// How high a line of text is, and its colour.
pub(super) const FONT_SIZE: f32 = 9.0;
/// A connector, and an arrow that folds something.
const DOT: f32 = 9.0;
const ARROW: f32 = 8.0;
/// Between two things in a row, and two rows of ports.
const GAP: f32 = 2.0;
/// `minHeight(14)` of a port, and so of everything that has an editor in it.
const ROW: f32 = 14.0;
/// `FieldValueInspector`'s `minWidth(55)`, and what a box to tick takes of it.
const VALUE_WIDTH: f32 = 55.0;
const FLAG_WIDTH: f32 = 10.0;
/// Around the text in a field.
const VALUE_INSET: f32 = 2.0;
/// Around the title, and the line in the colour of the node above it.
const TITLE_PADDING: Vec2 = Vec2::new(4.0, 3.0);
const COLOR_LINE: f32 = 2.0;
/// The title of a context.
const CONTEXT_TITLE: f32 = 25.0;
const CONTEXT_FONT_SIZE: f32 = 12.0;
const OPTION_PADDING: f32 = 3.0;
const PORT_PADDING: f32 = 4.0;
/// Between a connector above or below a node and what it is called.
const STRIP_GAP: f32 = 1.0;
/// Of a preview, and the bar with its arrow.
const PREVIEW_PADDING: f32 = 2.0;
const PREVIEW_HEADER: f32 = 8.0;
/// Around the blocks of a context, and then in there. The button below them has more.
const BLOCKS_MARGIN: f32 = 4.0;
const BLOCKS_PADDING: f32 = 2.0;
const BLOCK_GAP: f32 = 1.0;
const BUTTON_MARGIN: f32 = 5.0;
/// Of a capsule, and the stripe of a variable that is an input or an output.
const CAPSULE_PADDING: f32 = 2.0;
const SCOPE_SIZE: Vec2 = Vec2::new(2.0, 12.0);
/// What went wrong with a preview is written in this. `ColorPattern.RED`.
const ERROR_COLOR: i32 = 0xFFFF_5555_u32 as i32;

/// Where a value of the graph is that can be edited where it is shown.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ValuePlace {
    /// `PortModel` — what is written into an input, or into an option.
    Port(PortKey),
    /// `ConstantNodeModel`.
    Constant(Uuid),
    /// `VariableDeclarationModel` — what a variable starts with.
    Variable(Uuid),
    /// `StickyNoteModel.content`.
    Note(Uuid),
}

/// Something on a node, a placemat or a note that a click means something to.
#[derive(Clone, Debug, PartialEq)]
pub enum NodePart {
    /// `nodeTittle` — what it is called.
    Title,
    /// `collapseToggle`, and `folderIcon` of a note.
    Fold,
    /// The `collapseToggle` of a preview.
    FoldPreview,
    /// `addBlockButton`.
    AddBlock,
    /// The editor of a value.
    Value(ValuePlace),
}

/// The textures nodes are drawn with. In Java these are the defaults that stylesheets go over, and here
/// a theme sets them.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeLook {
    /// Behind a node, its outputs and its preview: `RECT_SOLID`.
    pub body: Texture,
    /// Behind a title: `BORDER_DARK`.
    pub title: Texture,
    /// The same of a context: `BORDER1_THICK_RT1`.
    pub context_title: Texture,
    /// Of a block: `RECT_RD_T`.
    pub block_title: Texture,
    /// And of a node that shows a graph: `TAB_WHITE`.
    pub subgraph_title: Texture,
    /// Behind the inputs: `RECT_LIGHT`.
    pub inputs: Texture,
    /// Behind the blocks of a context: `RECT_DARK`.
    pub blocks: Texture,
    /// Behind a value: `RECT_RD_SOLID`.
    pub field: Texture,
    /// Behind the button that adds a block: `BORDER1_RT1`.
    pub button: Texture,
}

impl Default for NodeLook {
    fn default() -> Self {
        let sprite = |region: &str| {
            let sprite = format!("sprite(ldlib2:textures/gui/gdp_styles.png, {region})");
            Texture::parse(&sprite).unwrap_or_default()
        };
        Self {
            body: sprite("29, 1, 13, 13, 1, 1, 1, 1"),
            title: sprite("86, 148, 16, 16, 5, 5, 5, 5"),
            context_title: sprite("205, 205, 16, 16, 6, 6, 6, 6"),
            block_title: sprite("15, 29, 13, 13, 4, 4, 4, 4"),
            subgraph_title: sprite("242, 113, 13, 13, 3, 3, 3, 3"),
            inputs: sprite("29, 15, 13, 13, 4, 4, 4, 4"),
            blocks: sprite("29, 43, 13, 13, 4, 4, 4, 4"),
            field: sprite("1, 1, 13, 13, 2, 2, 2, 2"),
            button: sprite("120, 205, 16, 16, 6, 6, 6, 6"),
        }
    }
}

/// `PortConnectorElement` — a connector, for whoever draws it. Whether it is about to be connected is
/// known only then.
#[derive(Clone, Debug, PartialEq)]
pub struct PortSpot {
    /// Which port.
    pub port: PortKey,
    /// Its middle, from the corner of the node or block.
    pub center: Vec2,
    /// `getTypeColor`.
    pub color: i32,
    /// `connectorUI`.
    pub connector: PortConnectorUi,
    /// `isConnected`.
    pub is_connected: bool,
}

/// Where everything on a node is, from its corner, at a zoom of one. See [the module](self).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeLayout {
    /// How far a block is from the corner of its context. Zero for a node.
    pub offset: Vec2,
    /// `getSizeWidth` and `getSizeHeight`.
    pub size: Vec2,
    /// `NodeTitleElement` — the bar.
    pub title: Area,
    /// `blockListContainer`. Empty where there is none.
    pub blocks: Area,
    /// What to draw, the backmost first, without connectors and blocks.
    pub items: Vec<DrawItem>,
    /// The connectors.
    pub ports: Vec<PortSpot>,
    /// What can be pressed.
    pub parts: Vec<(NodePart, Area)>,
}

impl NodeLayout {
    /// What a [`Scene`](super::scene::Scene) has to know of it.
    pub fn measured(&self) -> NodeBox {
        NodeBox {
            offset: self.offset,
            size: self.size,
            // The wires of a collapsed node are at half of this.
            title_height: self.title.max.y,
        }
    }

    fn picture(&mut self, area: Area, texture: &Texture) {
        self.items.push(picture(area, texture.clone()));
    }

    fn icon(&mut self, area: Area, name: &str) {
        self.picture(area, &Icons::get(name).unwrap_or_default());
    }

    /// An arrow that folds something.
    fn arrow(&mut self, area: Area, is_folded: bool, names: [&str; 2], part: NodePart) {
        self.icon(area, names[usize::from(is_folded)]);
        self.parts.push((part, area));
    }
}

/// A texture that is zoomed as a whole, in the units of a layout.
pub(super) fn picture(area: Area, texture: Texture) -> DrawItem {
    DrawItem::Picture {
        area,
        scale: 1.0,
        texture,
    }
}

/// A line of text in the units of a layout, in white.
pub(super) fn line(text: impl Into<String>, position: Vec2, size: f32) -> DrawItem {
    DrawItem::Text {
        text: text.into(),
        position,
        size,
        color: WHITE,
        has_shadow: true,
    }
}

/// A translation key as it is read. What has none is its own, percent signs and all.
pub(super) fn read(kit: &Toolkit, key: &str) -> String {
    let lang = kit.game.localization();
    lang.get(key).unwrap_or(key).to_owned()
}

/// How wide a line of that height is.
pub(super) fn text_width(kit: &Toolkit, text: &str, size: f32) -> f32 {
    kit.game.text_width(text, &Default::default()) * size / kit.game.line_height()
}

/// As much of the start of a text as there is room for.
pub(super) fn cut(kit: &Toolkit, text: &str, size: f32, width: f32) -> String {
    if text_width(kit, text, size) <= width {
        return text.to_owned();
    }
    let mut left = width;
    let fits = |c: &char| {
        left -= text_width(kit, c.encode_utf8(&mut [0; 4]), size);
        left >= 0.0
    };
    text.chars().take_while(fits).collect()
}

/// How a value is shown. The editor for it is made when it is pressed.
#[derive(Clone, Debug, PartialEq)]
enum ValueLook {
    /// A box to tick.
    Flag(bool),
    /// A swatch.
    Color(i32),
    /// Whatever else it is, in words.
    Text(String),
}

impl ValueLook {
    fn of(value: &Value, configurable: &Configurable) -> Self {
        let color = value
            .as_i64()
            .filter(|_| configurable.color == Some(ColorMode::Color));
        match (value, color) {
            (_, Some(color)) => Self::Color(color as i32),
            (Value::Bool(is_on), _) => Self::Flag(*is_on),
            (Value::String(text), _) => Self::Text(text.lines().next().unwrap_or_default().into()),
            (Value::Null, _) => Self::Text(String::new()),
            (other, _) => Self::Text(other.to_string()),
        }
    }

    fn least_width(&self) -> f32 {
        match self {
            Self::Flag(_) => FLAG_WIDTH,
            _ => VALUE_WIDTH,
        }
    }
}

/// `PortConstantEditorElement`, `ConstantNodeEditorElement` and a row of `NodeOptionsInspector`.
#[derive(Clone, Debug)]
struct Field {
    place: ValuePlace,
    look: ValueLook,
    /// `isActive` — false while something else brings the value.
    is_active: bool,
}

/// `PortElement` — a port, before it is somewhere.
#[derive(Clone, Debug)]
struct PortRow {
    key: PortKey,
    label: String,
    label_width: f32,
    color: i32,
    connector: PortConnectorUi,
    is_connected: bool,
    field: Option<Field>,
}

impl PortRow {
    /// Side by side.
    fn least_width(&self) -> f32 {
        let label = gapped(self.label_width);
        let field = self.field.as_ref();
        DOT + label + field.map_or(0.0, |field| GAP + field.look.least_width())
    }

    /// One above the other.
    fn least_strip_width(&self) -> f32 {
        let field = self.field.as_ref();
        let field = field.map_or(0.0, |field| field.look.least_width());
        self.label_width.max(DOT).max(field)
    }

    fn spot(&self, center: Vec2) -> PortSpot {
        PortSpot {
            port: self.key.clone(),
            center,
            color: self.color,
            connector: self.connector,
            is_connected: self.is_connected,
        }
    }
}

/// A width and the gap before it, or nothing for nothing.
fn gapped(width: f32) -> f32 {
    if width > 0.0 { width + GAP } else { 0.0 }
}

/// What nodes are made from.
pub(super) struct Source<'a> {
    pub view: &'a GraphView,
    pub graph: &'a GraphModel,
    pub kit: &'a Toolkit,
}

impl Source<'_> {
    /// `isPortRequireEditor`, and whether that is shown and can be used now.
    fn field(&self, node: &NodeModel, port: &PortModel) -> Option<Field> {
        let host = self.graph.graph();
        let is_vertical = port.orientation == PortOrientation::Vertical;
        let is_connected = self.graph.is_connected(&port.key);
        let is_hidden = port.key.direction == PortDirection::Output
            || node.kind.portal().is_some()
            || is_vertical && !host.show_vertical_port_configurator()
            || is_connected && host.hide_connected_ports_editor();
        let configurable = port.configurable.as_ref().filter(|_| !is_hidden)?;
        let value = self.graph.port_value(&port.key)?;
        let parent = |name: &&str| {
            let port = node.port(port.key.direction, name)?;
            port.parent.as_deref()
        };
        let mut above = std::iter::successors(port.parent.as_deref(), parent);
        let is_given = above.any(|name| {
            let key = PortKey::new(port.key.node, port.key.direction, name);
            self.graph.is_connected(&key)
        });
        Some(Field {
            place: ValuePlace::Port(port.key.clone()),
            look: ValueLook::of(&value, configurable),
            is_active: !is_given && !is_connected && !self.view.read_only,
        })
    }

    fn row(&self, node: &NodeModel, port: &PortModel) -> PortRow {
        let label = read(self.kit, port.title());
        PortRow {
            key: port.key.clone(),
            label_width: text_width(self.kit, &label, FONT_SIZE),
            label,
            color: self.view.type_color(&port.data_type),
            connector: port.connector,
            is_connected: self.graph.is_connected(&port.key),
            field: self.field(node, port),
        }
    }

    /// `updatePorts` — the ports there are to see at one side.
    fn rows(
        &self,
        node: &NodeModel,
        side: PortDirection,
        orientation: PortOrientation,
    ) -> Vec<PortRow> {
        let ports = self.graph.visible_ports(node.uid, side).into_iter();
        let ports = ports.filter(|port| {
            port.orientation == orientation && port.options != PortModelOptions::Hidden
        });
        ports.map(|port| self.row(node, port)).collect()
    }
}

/// What there is to show of a node.
pub(super) struct Content<'a> {
    source: &'a Source<'a>,
    node: &'a NodeModel,
    title: String,
    /// `colorLine`.
    color: Option<i32>,
    options: Vec<(String, Field)>,
    /// At the sides, inputs and outputs.
    sides: [Vec<PortRow>; 2],
    /// Above and below.
    strips: [Vec<PortRow>; 2],
    blocks: Vec<Content<'a>>,
}

impl<'a> Content<'a> {
    /// `buildPartList`.
    pub fn new(source: &'a Source<'a>, node: &'a NodeModel) -> Self {
        use PortDirection::{Input, Output};
        use PortOrientation::{Horizontal, Vertical};
        let graph = source.graph;
        let title = graph.title(node.uid).unwrap_or_default();
        let options = node.options().iter().filter_map(|option| {
            let configurable = option.port.configurable.as_ref();
            let configurable = configurable.filter(|_| option.visibility.show_in_node())?;
            let value = graph.port_value(&option.port.key)?;
            let field = Field {
                place: ValuePlace::Port(option.port.key.clone()),
                look: ValueLook::of(&value, configurable),
                is_active: !source.view.read_only,
            };
            Some((read(source.kit, option.port.title()), field))
        });
        let blocks = blocks_of(graph, node);
        Self {
            source,
            node,
            title: read(source.kit, &title),
            color: node
                .settings
                .color
                .filter(|color| ColorUtils::alpha_i(*color) > 2),
            options: options.collect(),
            sides: [Input, Output].map(|side| source.rows(node, side, Horizontal)),
            strips: [Input, Output].map(|side| source.rows(node, side, Vertical)),
            blocks: blocks.map(|block| Self::new(source, block)).collect(),
        }
    }

    fn is_context(&self) -> bool {
        matches!(self.node.kind, NodeKind::Context { .. })
    }

    /// Whether it is a row with everything in it, and not a box with a title.
    fn is_capsule(&self) -> bool {
        matches!(
            self.node.kind,
            NodeKind::Constant(_)
                | NodeKind::Variable { .. }
                | NodeKind::PortalEntry(_)
                | NodeKind::PortalExit(_)
        )
    }

    fn can_fold(&self) -> bool {
        let capabilities = self.source.graph.capabilities(self.node.uid);
        capabilities.has(Capabilities::COLLAPSIBLE)
    }

    fn title_size(&self) -> f32 {
        if self.is_context() {
            CONTEXT_FONT_SIZE
        } else {
            FONT_SIZE
        }
    }

    fn title_width(&self) -> f32 {
        text_width(self.source.kit, &self.title, self.title_size())
    }

    /// `isAddButtonVisible` — a graph that is only shown would refuse whatever was picked.
    fn takes_blocks(&self) -> bool {
        let supported = self.source.graph.support_blocks(self.node.uid);
        !self.source.view.read_only && !supported.is_empty()
    }

    /// How wide it is by itself.
    pub fn least_width(&self) -> f32 {
        let capabilities = self.source.graph.capabilities(self.node.uid);
        let wanted = if capabilities.has(Capabilities::RESIZABLE) {
            self.node.min_width()
        } else {
            self.node.node_width()
        };
        let own = if self.is_capsule() {
            self.capsule_width()
        } else {
            self.box_width()
        };
        // A file can have any number there.
        own.max(if wanted.is_finite() { wanted } else { 0.0 })
    }

    fn box_width(&self) -> f32 {
        let arrow = if self.can_fold() {
            GAP * 2.0 + ARROW
        } else {
            0.0
        };
        let title = self.title_width() + arrow + TITLE_PADDING.x * 2.0;
        if self.node.settings.collapsed {
            return title;
        }
        let kit = self.source.kit;
        let options = self.options.iter().map(|(name, field)| {
            let name = gapped(text_width(kit, name, FONT_SIZE));
            name + field.look.least_width() + OPTION_PADDING * 2.0
        });
        let strips = self.strips.iter().map(|ports| strip_width(ports));
        let blocks = self.blocks.iter().map(|block| {
            let around = BLOCKS_MARGIN + BLOCKS_PADDING;
            block.least_width() + around * 2.0
        });
        let sides = self.sides.iter().map(|ports| side_width(ports)).sum();
        let button = if self.takes_blocks() {
            let around = BLOCKS_MARGIN + BLOCKS_PADDING + BUTTON_MARGIN + GAP;
            text_width(kit, &read(kit, ADD_BLOCK), FONT_SIZE) + around * 2.0
        } else {
            0.0
        };
        let parts = options.chain(strips).chain(blocks);
        parts.chain([title, sides, button]).fold(0.0, f32::max)
    }

    /// `buildUI` — puts it into a box of that width, and what is in it into `all`.
    pub fn place(&self, width: f32, offset: Vec2, all: &mut HashMap<Uuid, NodeLayout>) {
        let mut layout = NodeLayout {
            offset,
            size: Vec2::new(width, 0.0),
            ..NodeLayout::default()
        };
        // For the box around it all, whose height comes out last.
        layout.picture(Area::default(), &self.source.view.node_look.body);
        if self.is_capsule() {
            self.place_capsule(&mut layout);
        } else if self.node.settings.collapsed {
            self.add_title(&mut layout);
        } else {
            self.add_strip(&mut layout, 0);
            self.add_title(&mut layout);
            self.add_options(&mut layout);
            self.add_ports(&mut layout);
            self.add_preview(&mut layout);
            if self.is_context() {
                self.add_blocks(&mut layout, all);
            }
            self.add_strip(&mut layout, 1);
        }
        let around = Area::new(Vec2::ZERO, layout.size);
        if let Some(DrawItem::Picture { area, .. }) = layout.items.first_mut() {
            *area = around;
        }
        all.insert(self.node.uid, layout);
    }

    /// `NodeTitleElement` and `CollapsibleNodeTitleElement`.
    fn add_title(&self, layout: &mut NodeLayout) {
        let (top, width) = (layout.size.y, layout.size.x);
        let look = &self.source.view.node_look;
        let size = self.title_size();
        let line_height = if self.color.is_some() {
            COLOR_LINE + GAP
        } else {
            0.0
        };
        let (texture, height) = match &self.node.kind {
            NodeKind::Context { .. } => (&look.context_title, CONTEXT_TITLE),
            kind => {
                let texture = match kind {
                    NodeKind::Block { .. } => &look.block_title,
                    NodeKind::Subgraph { .. } => &look.subgraph_title,
                    _ => &look.title,
                };
                let height = line_height + size.max(ARROW) + TITLE_PADDING.y * 2.0;
                (texture, height)
            }
        };
        let bar = Area::new(Vec2::new(0.0, top), Vec2::new(width, height));
        layout.picture(bar, texture);
        layout.title = bar;
        let content = line_height + size;
        let mut y = top + (height - content) / 2.0;
        let inner = width - TITLE_PADDING.x * 2.0;
        if let Some(color) = self.color {
            let at = Vec2::new(TITLE_PADDING.x, y);
            let area = Area::new(at, Vec2::new(inner, COLOR_LINE));
            layout.items.push(DrawItem::Fill { area, color });
            y += line_height;
        }
        let x = if self.is_context() {
            (width - self.title_width()) / 2.0
        } else {
            TITLE_PADDING.x
        };
        let at = Vec2::new(x, y);
        layout.items.push(line(self.title.as_str(), at, size));
        let label = Area::new(at, Vec2::new(self.title_width(), size));
        layout.parts.push((NodePart::Title, label));
        if self.can_fold() {
            let at = Vec2::new(width - TITLE_PADDING.x - ARROW, y + (size - ARROW) / 2.0);
            layout.arrow(
                Area::new(at, Vec2::splat(ARROW)),
                self.node.settings.collapsed,
                ["down_arrow_no_bar_s_light", "right_arrow_no_bar_s_light"],
                NodePart::Fold,
            );
        }
        layout.size.y += height;
    }

    /// The rows of `NodeOptionsInspector`. Without any there is no panel.
    fn add_options(&self, layout: &mut NodeLayout) {
        if self.options.is_empty() {
            return;
        }
        let kit = self.source.kit;
        let mut y = layout.size.y + OPTION_PADDING;
        for (name, field) in &self.options {
            let at = Vec2::new(OPTION_PADDING, y + (ROW - FONT_SIZE) / 2.0);
            layout.items.push(line(name.as_str(), at, FONT_SIZE));
            let start = OPTION_PADDING + gapped(text_width(kit, name, FONT_SIZE));
            let end = layout.size.x - OPTION_PADDING;
            self.add_field(layout, field, start, end, y);
            y += ROW + GAP;
        }
        layout.size.y = y - GAP + OPTION_PADDING;
    }

    /// `InOutPortContainerElement` — a box for the inputs and one for the outputs, as far as there are
    /// any. What is left over, both have half of.
    fn add_ports(&self, layout: &mut NodeLayout) {
        let sides = &self.sides;
        let widths = [0, 1].map(|side| side_width(&sides[side]));
        let boxes = sides.iter().filter(|ports| !ports.is_empty()).count();
        let spare = (layout.size.x - widths[0] - widths[1]).max(0.0) / boxes.max(1) as f32;
        let rows = sides[0].len().max(sides[1].len()) as f32;
        if boxes == 0 {
            return;
        }
        let height = PORT_PADDING * 2.0 + rows * (ROW + GAP) - GAP;
        let (top, mut left) = (layout.size.y, 0.0);
        let look = &self.source.view.node_look;
        for (side, texture) in [(0, &look.inputs), (1, &look.body)] {
            if sides[side].is_empty() {
                continue;
            }
            let width = widths[side] + spare;
            let area = Area::new(Vec2::new(left, top), Vec2::new(width, height));
            layout.picture(area, texture);
            for (row, port) in sides[side].iter().enumerate() {
                let y = top + PORT_PADDING + row as f32 * (ROW + GAP);
                let ends = (area.min.x + PORT_PADDING, area.max.x - PORT_PADDING);
                self.add_port(layout, port, ends, y);
            }
            left += width;
        }
        layout.size.y += height;
    }

    /// `PortElement` — its connector at the edge, what it is called, and what is written into it.
    fn add_port(&self, layout: &mut NodeLayout, port: &PortRow, ends: (f32, f32), y: f32) {
        let middle = y + ROW / 2.0;
        let is_input = port.key.direction == PortDirection::Input;
        let (dot, label) = if is_input {
            (ends.0 + DOT / 2.0, ends.0 + DOT + GAP)
        } else {
            let dot = ends.1 - DOT / 2.0;
            (dot, ends.1 - DOT - GAP - port.label_width)
        };
        layout.ports.push(port.spot(Vec2::new(dot, middle)));
        if port.label_width > 0.0 {
            let at = Vec2::new(label, middle - FONT_SIZE / 2.0);
            layout.items.push(line(port.label.as_str(), at, FONT_SIZE));
        }
        if let Some(field) = &port.field {
            let start = ends.0 + DOT + gapped(port.label_width) + GAP;
            self.add_field(layout, field, start, ends.1, y);
        }
    }

    /// `VerticalPortContainerElement` — the ports above a node, or below it, in columns of one width,
    /// with the connectors at the outer edge.
    fn add_strip(&self, layout: &mut NodeLayout, side: usize) {
        let ports = &self.strips[side];
        if ports.is_empty() {
            return;
        }
        let has = |is_there: fn(&PortRow) -> bool| ports.iter().any(is_there);
        let label = if has(|port| port.label_width > 0.0) {
            STRIP_GAP + FONT_SIZE
        } else {
            0.0
        };
        let field = if has(|port| port.field.is_some()) {
            GAP + ROW
        } else {
            0.0
        };
        let content = (DOT + label + field).max(ROW);
        let (top, height) = (layout.size.y, content + PORT_PADDING * 2.0);
        let count = ports.len() as f32;
        let column = (layout.size.x - PORT_PADDING * 2.0 - GAP * (count - 1.0)).max(0.0) / count;
        let start = top + PORT_PADDING;
        for (index, port) in ports.iter().enumerate() {
            let left = PORT_PADDING + index as f32 * (column + GAP);
            let middle = left + column / 2.0;
            let (dot, text) = if side == 0 {
                (start + DOT / 2.0, start + DOT + STRIP_GAP)
            } else {
                let end = start + content;
                (end - DOT / 2.0, end - DOT - STRIP_GAP - FONT_SIZE)
            };
            layout.ports.push(port.spot(Vec2::new(middle, dot)));
            if port.label_width > 0.0 {
                let at = Vec2::new(middle - port.label_width / 2.0, text);
                layout.items.push(line(port.label.as_str(), at, FONT_SIZE));
            }
            if let Some(field) = &port.field {
                let y = start + DOT + label + GAP;
                self.add_field(layout, field, left, left + column, y);
            }
        }
        layout.size.y += height;
    }

    /// The editor of a value, from `start` to `end`.
    fn add_field(&self, layout: &mut NodeLayout, field: &Field, start: f32, end: f32, y: f32) {
        let end = match field.look {
            ValueLook::Flag(_) => start + FLAG_WIDTH,
            _ => end.max(start),
        };
        let inset = match field.look {
            ValueLook::Flag(_) => (ROW - FLAG_WIDTH) / 2.0,
            _ => 1.0,
        };
        let area = Area {
            min: Vec2::new(start, y + inset),
            max: Vec2::new(end, y + ROW - inset),
        };
        layout.picture(area, &self.source.view.node_look.field);
        let inner = area.grown(-VALUE_INSET);
        match &field.look {
            ValueLook::Flag(true) => layout.icon(area.grown(-1.0), "check"),
            ValueLook::Flag(false) => {}
            ValueLook::Color(color) => layout.items.push(DrawItem::Fill {
                area: inner,
                color: *color,
            }),
            ValueLook::Text(text) => {
                let text = cut(self.source.kit, text, FONT_SIZE, inner.size().x);
                let at = Vec2::new(inner.min.x, area.center().y - FONT_SIZE / 2.0);
                layout.items.push(line(text, at, FONT_SIZE));
            }
        }
        if field.is_active {
            let part = NodePart::Value(field.place.clone());
            layout.parts.push((part, area));
        } else {
            // Over it, for what cannot be used is darker.
            let color = 0x6000_0000;
            layout.items.push(DrawItem::Fill { area, color });
        }
    }

    /// `NodePreviewElement` — the preview, and a bar below it that folds it away.
    fn add_preview(&self, layout: &mut NodeLayout) {
        if !self.node.kind.has_preview() {
            return;
        }
        let (top, width) = (layout.size.y, layout.size.x);
        let look = &self.source.view.node_look;
        let mut y = top + PREVIEW_PADDING;
        let mut content = Vec::new();
        if self.node.settings.preview_expanded {
            let corner = Vec2::new(PREVIEW_PADDING, y);
            let preview = self.preview(width - PREVIEW_PADDING * 2.0);
            let items = preview.items.into_iter();
            content.extend(items.map(|item| item.placed(corner, 1.0)));
            y += preview.height + GAP;
        }
        let height = y + PREVIEW_HEADER + PREVIEW_PADDING - top;
        let area = Area::new(Vec2::new(0.0, top), Vec2::new(width, height));
        layout.picture(area, &look.body);
        layout.items.append(&mut content);
        layout.arrow(
            Area::new(
                Vec2::new((width - ARROW) / 2.0, y),
                Vec2::new(ARROW, PREVIEW_HEADER),
            ),
            !self.node.settings.preview_expanded,
            ["up_arrow_no_bar_s_light", "down_arrow_no_bar_s_light"],
            NodePart::FoldPreview,
        );
        layout.size.y += height;
    }

    /// What the preview is, or what is wrong with it.
    fn preview(&self, width: f32) -> NodePreview {
        let context = NodePreviewContext {
            graph: self.source.graph,
            node: self.node.uid,
            width,
            kit: self.source.kit,
        };
        let maker = self.source.view.previews.as_ref();
        node_preview::make(maker, &context).unwrap_or_else(|problem| {
            let text = cut(self.source.kit, &problem, FONT_SIZE, width);
            NodePreview {
                height: ROW,
                items: vec![DrawItem::Text {
                    text,
                    position: Vec2::new(0.0, (ROW - FONT_SIZE) / 2.0),
                    size: FONT_SIZE,
                    color: ERROR_COLOR,
                    has_shadow: true,
                }],
            }
        })
    }

    /// `BlockListContainerElement` — the blocks one below the other, and the button for another.
    fn add_blocks(&self, layout: &mut NodeLayout, all: &mut HashMap<Uuid, NodeLayout>) {
        let kit = self.source.kit;
        let look = &self.source.view.node_look;
        let corner = Vec2::new(BLOCKS_MARGIN, layout.size.y + BLOCKS_MARGIN);
        let width = layout.size.x - BLOCKS_MARGIN * 2.0;
        let inner = width - BLOCKS_PADDING * 2.0;
        let left = corner.x + BLOCKS_PADDING;
        let mut y = corner.y + BLOCKS_PADDING;
        for (index, block) in self.blocks.iter().enumerate() {
            y += if index > 0 { BLOCK_GAP } else { 0.0 };
            block.place(inner, Vec2::new(left, y), all);
            y += all.get(&block.node.uid).map_or(0.0, |block| block.size.y);
        }
        let button = self.takes_blocks().then(|| {
            y += BLOCK_GAP + BUTTON_MARGIN;
            let at = Vec2::new(left + BUTTON_MARGIN, y);
            y += ROW + BUTTON_MARGIN;
            Area::new(at, Vec2::new(inner - BUTTON_MARGIN * 2.0, ROW))
        });
        layout.blocks = Area {
            min: corner,
            max: Vec2::new(corner.x + width, y + BLOCKS_PADDING),
        };
        layout.picture(layout.blocks, &look.blocks);
        if let Some(area) = button {
            layout.picture(area, &look.button);
            let text = read(kit, ADD_BLOCK);
            let free = area.size() - Vec2::new(text_width(kit, &text, FONT_SIZE), FONT_SIZE);
            layout
                .items
                .push(line(text, area.min + free / 2.0, FONT_SIZE));
            layout.parts.push((NodePart::AddBlock, area));
        }
        layout.size.y = layout.blocks.max.y + BLOCKS_MARGIN;
    }

    // ---- capsules ----

    /// `ConstantNodeEditorElement` — the value of a constant, in place of a title.
    fn constant(&self) -> Option<Field> {
        let NodeKind::Constant(constant) = &self.node.kind else {
            return None;
        };
        let types = self.source.graph.graph().types();
        let configurable = types.get(&constant.type_handle);
        let configurable = configurable.map(|info| info.configurable.clone());
        Some(Field {
            place: ValuePlace::Constant(self.node.uid),
            look: ValueLook::of(&constant.value, &configurable.unwrap_or_default()),
            is_active: !self.source.view.read_only,
        })
    }

    /// `scopeImage` — a stripe at a variable that is an input or an output of its graph.
    fn has_scope(&self) -> bool {
        let variable = self.node.kind.declaration();
        let variable = variable.and_then(|uid| self.source.graph.variable(uid));
        variable.is_some_and(|variable| variable.modifiers != ModifierFlags::None)
    }

    /// Its only port, if it has one: without its declaration it has none.
    fn capsule_port(&self) -> Option<&PortRow> {
        self.sides.iter().flatten().next()
    }

    fn capsule_width(&self) -> f32 {
        let scope = if self.has_scope() {
            SCOPE_SIZE.x + GAP
        } else {
            0.0
        };
        let middle = match self.constant() {
            Some(field) => field.look.least_width(),
            None => self.title_width() + GAP * 2.0,
        };
        let port = self.capsule_port();
        let port = port.map_or(0.0, |port| GAP + DOT + gapped(port.label_width));
        scope + middle + port + CAPSULE_PADDING * 2.0
    }

    /// `CapsuleNodeElement` — the stripe, the title or the value, and the port. The port is at the side
    /// it is for, and the stripe at the other.
    fn place_capsule(&self, layout: &mut NodeLayout) {
        let (width, height) = (layout.size.x, ROW + CAPSULE_PADDING * 2.0);
        layout.size.y = height;
        layout.title = Area::new(Vec2::ZERO, layout.size);
        let port = self.capsule_port();
        let is_output = port.is_none_or(|port| port.key.direction == PortDirection::Output);
        let mut ends = (CAPSULE_PADDING, width - CAPSULE_PADDING);
        // From the end the port is not at.
        let mut take = |from_start: bool, size: f32| {
            if from_start {
                ends.0 += size + GAP;
                ends.0 - size - GAP
            } else {
                ends.1 -= size + GAP;
                ends.1 + GAP
            }
        };
        if self.has_scope() {
            let left = take(is_output, SCOPE_SIZE.x);
            let at = Vec2::new(left, (height - SCOPE_SIZE.y) / 2.0);
            let color = port.map_or(WHITE, |port| port.color);
            let area = Area::new(at, SCOPE_SIZE);
            layout.items.push(DrawItem::Fill { area, color });
        }
        if let Some(port) = port {
            let size = DOT + gapped(port.label_width);
            let left = take(!is_output, size);
            let y = (height - ROW) / 2.0;
            let bare = PortRow {
                field: None,
                ..port.clone()
            };
            self.add_port(layout, &bare, (left, left + size), y);
        }
        match self.constant() {
            Some(field) => self.add_field(layout, &field, ends.0, ends.1, CAPSULE_PADDING),
            None => {
                let at = Vec2::new(ends.0 + GAP, (height - FONT_SIZE) / 2.0);
                layout.items.push(line(self.title.as_str(), at, FONT_SIZE));
                let size = Vec2::new(self.title_width(), FONT_SIZE);
                let label = Area::new(at, size);
                layout.parts.push((NodePart::Title, label));
            }
        }
    }
}

/// `getBlocks` — those of a context that are in it. A file may say that it is one of its own.
pub(super) fn blocks_of<'a>(
    graph: &'a GraphModel,
    node: &'a NodeModel,
) -> impl Iterator<Item = &'a NodeModel> {
    let blocks = node.kind.blocks().iter();
    let blocks = blocks.filter_map(|block| graph.node(*block));
    blocks.filter(|block| block.kind.context() == Some(node.uid))
}

/// What the button for another block says.
const ADD_BLOCK: &str = "graph.add_block";

/// How wide a box with these ports is. Nothing for none.
fn side_width(ports: &[PortRow]) -> f32 {
    let widest = ports.iter().map(PortRow::least_width).reduce(f32::max);
    widest.map_or(0.0, |widest| widest + PORT_PADDING * 2.0)
}

/// The same for ports above or below a node. Every column is as wide as the widest.
fn strip_width(ports: &[PortRow]) -> f32 {
    let widest = ports.iter().map(PortRow::least_strip_width);
    let widest = widest.reduce(f32::max);
    widest.map_or(0.0, |widest| {
        ports.len() as f32 * (widest + GAP) - GAP + PORT_PADDING * 2.0
    })
}

impl GraphView {
    /// `doCompleteUpdate`, for every node there is — lays them out as they are now, and says so in
    /// [`measures`](Self::measures). Before this, or without it, the canvas only knows of the nodes
    /// what somebody else wrote there.
    // shortcut: all nodes anew every time. If a graph with thousands of them is slow, go by
    // `take_refresh`.
    pub fn lay_out(&mut self, graph: &GraphModel, kit: &Toolkit) {
        let mut layouts = HashMap::new();
        let source = Source {
            view: self,
            graph,
            kit,
        };
        for node in graph.nodes() {
            let content = Content::new(&source, node);
            content.place(content.least_width(), Vec2::ZERO, &mut layouts);
        }
        for (uid, layout) in &layouts {
            self.measures.set_node(*uid, layout.measured());
            for spot in &layout.ports {
                self.measures.set_port(spot.port.clone(), spot.center);
            }
        }
        self.layouts = layouts;
    }

    /// Where the parts of a node are. `None` before [`lay_out`](Self::lay_out).
    pub fn layout(&self, node: Uuid) -> Option<&NodeLayout> {
        self.layouts.get(&node)
    }
}
