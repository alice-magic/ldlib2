//! `DockManager`, `DockSlot` and `GraphPanel` — the panels that lie on the canvas: the blackboard, the
//! inspector and the map.
//!
//! # What is left without a window manager
//!
//! These never were windows. They are boxes on the canvas that stick to its corners, and every rule about
//! that survives: which corner a pointer is at, where a panel is that sticks to one, by which edges it
//! can be made larger there, what size it had when it last was there, that two in one corner become one
//! with tabs, and that a tab pulled out of it is a panel again. It is all numbers and lists, so
//! [`DockManager`] is a value, and whoever draws the panels reads it.
//!
//! Gone is what makes them of elements: the title bar, the arrow, the tab view, and the styles that are
//! pinned and unpinned to have a size remembered. `IGraphTool` was an element with a title, and a tool is
//! the title here, a translation key. That is also how a panel is told from another: by any tool in it,
//! for each is in one.
//!
//! A drag is three calls. [`DockManager::target`] while it goes on, for [`DockManager::highlight`], and
//! at its end [`DockManager::drop_panel`] or [`DockManager::drop_tool`].
//!
//! **Deviations.**
//!
//! - A tool is in one panel. In Java one can be registered twice, and the second takes its element from
//!   the first.
//! - A panel that is collapsed is dragged and dropped with the size it will have again.

use glam::Vec2;

use super::area::Area;
use crate::gui::ui::util::{DragResize, ResizeHandle, WindowDragHelper};

/// `CORNER_HIT_SIZE` — how near a corner the pointer has to be to dock there.
pub const CORNER_HIT_SIZE: f32 = 30.0;
/// `DEFAULT_PANEL_W` and `DEFAULT_PANEL_H`.
const DEFAULT_SIZE: Vec2 = Vec2::splat(150.0);
/// The least a panel is made.
const LEAST_SIZE: f32 = 20.0;
/// Where a tab that was pulled out is under the pointer.
const TAB_GRIP: Vec2 = Vec2::new(30.0, 8.0);

/// `DockSlot`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockSlot {
    /// `TOP_LEFT`.
    TopLeft,
    /// `TOP_RIGHT`.
    TopRight,
    /// `BOTTOM_LEFT`.
    BottomLeft,
    /// `BOTTOM_RIGHT`.
    BottomRight,
    /// `CENTER` — anywhere. There can be any number of panels.
    #[default]
    Center,
}

impl DockSlot {
    /// `isCorner`.
    pub fn is_corner(self) -> bool {
        self != Self::Center
    }

    /// Of the room there is, how much is left of the panel, and how much above it.
    fn share(self) -> Option<Vec2> {
        match self {
            Self::TopLeft => Some(Vec2::ZERO),
            Self::TopRight => Some(Vec2::X),
            Self::BottomLeft => Some(Vec2::Y),
            Self::BottomRight => Some(Vec2::ONE),
            Self::Center => None,
        }
    }

    /// `allowedResizeHandles` — the edges that are not at the edge of the canvas.
    pub fn resize_handles(self) -> &'static [ResizeHandle] {
        use ResizeHandle::{Bottom, BottomLeft, BottomRight, Left, Right, Top, TopLeft, TopRight};
        match self {
            Self::TopLeft => &[Right, Bottom, BottomRight],
            Self::TopRight => &[Left, Bottom, BottomLeft],
            Self::BottomLeft => &[Right, Top, TopRight],
            Self::BottomRight => &[Left, Top, TopLeft],
            Self::Center => &ResizeHandle::ALL,
        }
    }

    /// `anchorPanelRect` — where a panel of this size is that sticks there, on a canvas of that one.
    /// `None` for the center, where it is wherever it is.
    pub fn anchor(self, size: Vec2, canvas: Vec2) -> Option<Vec2> {
        Some((canvas - size) * self.share()?)
    }

    /// `detectSlot` — the corner a point is at, on a canvas of this size.
    pub fn at(point: Vec2, canvas: Vec2) -> Self {
        let end = |axis: usize| {
            let (at, size) = (point[axis], canvas[axis]);
            // The start first, on a canvas so small that a point is at both.
            if (0.0..=CORNER_HIT_SIZE).contains(&at) {
                Some(false)
            } else {
                (size - CORNER_HIT_SIZE..=size)
                    .contains(&at)
                    .then_some(true)
            }
        };
        match (end(0), end(1)) {
            (Some(false), Some(false)) => Self::TopLeft,
            (Some(true), Some(false)) => Self::TopRight,
            (Some(false), Some(true)) => Self::BottomLeft,
            (Some(true), Some(true)) => Self::BottomRight,
            _ => Self::Center,
        }
    }
}

/// `clampPanelRect` — the place nearest to `position` where all of a panel is on the canvas. One that is
/// larger than that starts where the canvas does.
fn clamped(position: Vec2, size: Vec2, canvas: Vec2) -> Vec2 {
    position.min(canvas - size).max(Vec2::ZERO)
}

/// `GraphPanel`. Its place is from the corner of the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphPanel {
    tools: Vec<String>,
    active: usize,
    slot: DockSlot,
    position: Vec2,
    size: Vec2,
    is_collapsed: bool,
    /// `lastSlotSize`.
    sizes: Vec<(DockSlot, Vec2)>,
}

impl GraphPanel {
    /// `new GraphPanel(view, tool)`, with the size it has when it is not collapsed.
    pub fn new(tool: impl Into<String>, size: Vec2) -> Self {
        Self {
            tools: vec![tool.into()],
            active: 0,
            slot: DockSlot::Center,
            position: Vec2::ZERO,
            size: size.max(Vec2::splat(LEAST_SIZE)),
            is_collapsed: false,
            sizes: Vec::new(),
        }
    }

    /// `getTools` — its tabs. With one there is no need to show any.
    pub fn tools(&self) -> &[String] {
        &self.tools
    }

    /// `getSelectedTool`, whose name is the title.
    pub fn selected_tool(&self) -> &str {
        self.tools.get(self.active).map_or("", String::as_str)
    }

    /// `getSlot`.
    pub fn slot(&self) -> DockSlot {
        self.slot
    }

    /// `isCollapsed` — whether only its title is seen, as large as that is.
    pub fn is_collapsed(&self) -> bool {
        self.is_collapsed
    }

    /// Where it is on the canvas when it is not collapsed.
    pub fn area(&self) -> Area {
        Area::new(self.position, self.size)
    }

    /// The edges it can be grabbed by, none when it is collapsed.
    pub fn resize_handles(&self) -> &'static [ResizeHandle] {
        if self.is_collapsed {
            &[]
        } else {
            self.slot.resize_handles()
        }
    }

    /// `setSlot` — it has the size there that it had when it last was there.
    fn set_slot(&mut self, slot: DockSlot, canvas: Vec2) {
        if self.slot != slot {
            self.remember_size();
            self.slot = slot;
            let known = self.sizes.iter().find(|(other, _)| *other == slot);
            self.size = known.map_or(self.size, |(_, size)| *size);
        }
        self.settle(canvas);
    }

    /// `rememberCurrentSize`.
    fn remember_size(&mut self) {
        let slot = self.slot;
        self.sizes.retain(|(other, _)| *other != slot);
        self.sizes.push((slot, self.size));
    }

    /// `applySlotLayout`.
    fn settle(&mut self, canvas: Vec2) {
        let anchor = self.slot.anchor(self.size, canvas);
        self.position = anchor.unwrap_or_else(|| clamped(self.position, self.size, canvas));
    }
}

/// `DockManager`, see [the module](self).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DockManager {
    canvas: Vec2,
    panels: Vec<GraphPanel>,
}

impl DockManager {
    /// `initPanels` — the blackboard up left, the inspector up right and the map down right.
    pub fn with_tools(canvas: Vec2) -> Self {
        let mut manager = Self {
            canvas,
            panels: Vec::new(),
        };
        let wide = Vec2::new(160.0, DEFAULT_SIZE.y);
        for (tool, size, slot) in [
            ("graph.blackboard", wide, DockSlot::TopLeft),
            ("graph.inspector", DEFAULT_SIZE, DockSlot::TopRight),
            ("graph.preview", DEFAULT_SIZE, DockSlot::BottomRight),
        ] {
            manager.register(GraphPanel::new(tool, size), slot);
        }
        manager
    }

    /// The panels, the frontmost last.
    pub fn panels(&self) -> &[GraphPanel] {
        &self.panels
    }

    /// The panel a tool is in.
    pub fn panel(&self, tool: &str) -> Option<&GraphPanel> {
        self.panels.get(self.index_of(tool)?)
    }

    /// `getCornerPanel`. `None` for the center, which is not one panel's.
    pub fn corner_panel(&self, slot: DockSlot) -> Option<&GraphPanel> {
        let mut panels = self.panels.iter().filter(|_| slot.is_corner());
        panels.find(|panel| panel.slot == slot)
    }

    fn index_of(&self, tool: &str) -> Option<usize> {
        let has = |panel: &GraphPanel| panel.tools.iter().any(|other| other == tool);
        self.panels.iter().position(has)
    }

    /// `register` — adds a panel, or its tools to the one that is there already. False when it has a tool
    /// that another one has.
    pub fn register(&mut self, panel: GraphPanel, slot: DockSlot) -> bool {
        if panel.tools.iter().any(|tool| self.index_of(tool).is_some()) {
            return false;
        }
        self.put(panel, slot);
        true
    }

    /// `dock` and `mergeInto`, for a panel that is not among the others.
    fn put(&mut self, mut panel: GraphPanel, slot: DockSlot) {
        let mut others = self.panels.iter_mut().filter(|_| slot.is_corner());
        if let Some(host) = others.find(|other| other.slot == slot) {
            // What was looked at is still looked at.
            host.active = host.tools.len() + panel.active;
            host.tools.append(&mut panel.tools);
            return;
        }
        panel.set_slot(slot, self.canvas);
        self.panels.push(panel);
    }

    /// The canvas has another size, and everything sticks to where it does.
    pub fn set_canvas(&mut self, canvas: Vec2) {
        self.canvas = canvas;
        for panel in &mut self.panels {
            panel.settle(canvas);
        }
    }

    /// `selectTool`. False when there is no such tool.
    pub fn select_tool(&mut self, tool: &str) -> bool {
        let Some(panel) = self.index_of(tool).map(|at| &mut self.panels[at]) else {
            return false;
        };
        let place = panel.tools.iter().position(|other| other == tool);
        panel.active = place.unwrap_or(panel.active);
        true
    }

    /// `setCollapsed`, for the panel this tool is in. False when there is none.
    pub fn set_collapsed(&mut self, tool: &str, is_collapsed: bool) -> bool {
        let panel = self.index_of(tool).map(|at| &mut self.panels[at]);
        panel
            .map(|panel| panel.is_collapsed = is_collapsed)
            .is_some()
    }

    /// `isDropOnSelf` — the slot the pointer has the panel of `tool` over, or `None` when it is there
    /// already.
    pub fn target(&self, tool: &str, at: Vec2) -> Option<DockSlot> {
        let slot = DockSlot::at(at, self.canvas);
        (self.panel(tool)?.slot != slot).then_some(slot)
    }

    /// `showDockHighlight` — the box to light up for a slot: what the panel of `tool` would take up there,
    /// or the panel it would become part of. For the center, what is not near an edge.
    pub fn highlight(&self, tool: &str, slot: DockSlot) -> Option<Area> {
        let panel = self.panel(tool)?;
        let size = self.corner_panel(slot).unwrap_or(panel).size;
        let Some(position) = slot.anchor(size, self.canvas) else {
            let inset = Vec2::splat(CORNER_HIT_SIZE);
            let size = (self.canvas - inset * 2.0).max(Vec2::ZERO);
            return Some(Area::new(inset, size));
        };
        Some(Area::new(position, size))
    }

    /// `onTitleDragUpdate` — the panel is under the pointer while it is dragged, and may stick out.
    pub fn drag_panel(&mut self, tool: &str, position: Vec2) {
        if let Some(at) = self.index_of(tool).filter(|_| position.is_finite()) {
            self.panels[at].position = position;
        }
    }

    /// `onTitleDragEnd` — the panel was let go with the pointer `at` that place. It docks there, or is back
    /// where it stuck, or stays, and all of it on the canvas.
    pub fn drop_panel(&mut self, tool: &str, at: Vec2) {
        let Some(index) = self.index_of(tool) else {
            return;
        };
        match self.target(tool, at) {
            Some(slot) => {
                let panel = self.panels.remove(index);
                self.put(panel, slot);
            }
            None => self.panels[index].settle(self.canvas),
        }
    }

    /// `onTabDragEnd` — a tab was pulled and let go there. It is a panel of its own then. False when it
    /// stays: over its own panel, or as the only one in it.
    pub fn drop_tool(&mut self, tool: &str, at: Vec2) -> bool {
        let (Some(index), Some(slot)) = (self.index_of(tool), self.target(tool, at)) else {
            return false;
        };
        let source = &mut self.panels[index];
        if source.tools.len() < 2 || source.area().contains(at) {
            return false;
        }
        source.tools.retain(|other| other != tool);
        source.active = source.active.min(source.tools.len() - 1);
        let mut panel = GraphPanel::new(tool, DEFAULT_SIZE);
        panel.position = at - TAB_GRIP;
        self.put(panel, slot);
        true
    }

    /// `onResizeDragUpdate` and `onResizeDragEnd` — an edge of the panel was moved by `moved` since it was
    /// grabbed, when it was `start`. False for one it cannot be grabbed by.
    pub fn resize(&mut self, tool: &str, start: Area, handle: ResizeHandle, moved: Vec2) -> bool {
        let panel = self.index_of(tool).map(|at| &mut self.panels[at]);
        let panel = panel.filter(|panel| panel.resize_handles().contains(&handle));
        let Some(panel) = panel.filter(|_| moved.is_finite()) else {
            return false;
        };
        let drag = DragResize {
            start: start.min,
            size: start.size(),
            handle,
        };
        let (least, most) = (Vec2::splat(LEAST_SIZE), Vec2::INFINITY);
        let (position, size) = WindowDragHelper::compute_resize_rect(&drag, moved, least, most);
        (panel.position, panel.size) = (position, size);
        panel.remember_size();
        panel.settle(self.canvas);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: Vec2 = Vec2::new(800.0, 600.0);
    const BOARD: &str = "graph.blackboard";
    const INSPECTOR: &str = "graph.inspector";
    const MAP: &str = "graph.preview";

    fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
        Area::new(Vec2::new(x, y), Vec2::new(width, height))
    }

    #[test]
    fn panels_stick_to_their_corners() {
        let mut docks = DockManager::with_tools(CANVAS);
        let places = |docks: &DockManager| {
            [BOARD, INSPECTOR, MAP].map(|tool| docks.panel(tool).unwrap().area())
        };
        let expected = [
            area(0.0, 0.0, 160.0, 150.0),
            area(650.0, 0.0, 150.0, 150.0),
            area(650.0, 450.0, 150.0, 150.0),
        ];
        assert_eq!(places(&docks), expected);
        docks.set_canvas(Vec2::new(400.0, 300.0));
        assert_eq!(places(&docks)[2], area(250.0, 150.0, 150.0, 150.0));
        assert!(
            !docks.register(GraphPanel::new(MAP, CANVAS), DockSlot::Center),
            "it is there"
        );
    }

    #[test]
    fn a_corner_is_near_the_corner_and_on_the_canvas() {
        let at = |x, y| DockSlot::at(Vec2::new(x, y), CANVAS);
        assert_eq!(at(0.0, 30.0), DockSlot::TopLeft);
        assert_eq!(at(770.0, 0.0), DockSlot::TopRight);
        assert_eq!(at(10.0, 599.0), DockSlot::BottomLeft);
        assert_eq!(at(800.0, 600.0), DockSlot::BottomRight);
        for (x, y) in [(31.0, 0.0), (400.0, 0.0), (-1.0, 0.0), (801.0, 600.0)] {
            assert_eq!(at(x, y), DockSlot::Center, "{x}, {y}");
        }
    }

    #[test]
    fn two_in_one_corner_become_one_and_can_be_pulled_apart() {
        let mut docks = DockManager::with_tools(CANVAS);
        let corner = Vec2::new(795.0, 5.0);
        assert_eq!(docks.target(BOARD, corner), Some(DockSlot::TopRight));
        let lit = docks.highlight(BOARD, DockSlot::TopRight);
        assert_eq!(
            lit,
            Some(area(650.0, 0.0, 150.0, 150.0)),
            "the panel that is there"
        );
        docks.drop_panel(BOARD, corner);
        assert_eq!(docks.panels().len(), 2);
        let host = docks.panel(BOARD).unwrap();
        assert_eq!(
            (host.tools(), host.selected_tool()),
            (&[INSPECTOR, BOARD].map(String::from)[..], BOARD)
        );
        assert!(docks.corner_panel(DockSlot::TopLeft).is_none());

        // Pulled a little it is a click on the tab, and the only tab of a panel is not pulled out.
        assert!(!docks.drop_tool(BOARD, Vec2::new(700.0, 100.0)));
        assert!(!docks.drop_tool(MAP, Vec2::new(100.0, 100.0)));
        assert!(docks.drop_tool(BOARD, Vec2::new(300.0, 200.0)));
        let board = docks.panel(BOARD).unwrap();
        assert_eq!(
            (board.slot(), board.area().min),
            (DockSlot::Center, Vec2::new(270.0, 192.0))
        );
        assert_eq!(docks.panel(INSPECTOR).unwrap().tools(), [INSPECTOR]);
        assert!(docks.select_tool(INSPECTOR) && !docks.select_tool("nothing"));
    }

    #[test]
    fn a_floating_panel_stays_on_the_canvas() {
        let mut docks = DockManager::with_tools(CANVAS);
        docks.drag_panel(BOARD, Vec2::new(700.0, -50.0));
        assert_eq!(
            docks.panel(BOARD).unwrap().area().min.y,
            -50.0,
            "while it is dragged"
        );
        docks.drop_panel(BOARD, Vec2::new(500.0, 300.0));
        assert_eq!(
            docks.panel(BOARD).unwrap().area(),
            area(640.0, 0.0, 160.0, 150.0)
        );
        let lit = docks.highlight(MAP, DockSlot::Center);
        assert_eq!(lit, Some(area(30.0, 30.0, 740.0, 540.0)));

        // One larger than the canvas starts where that does.
        docks.set_canvas(Vec2::splat(100.0));
        assert_eq!(docks.panel(BOARD).unwrap().area().min, Vec2::ZERO);
        // Let go where it was, it is where it stuck.
        docks.set_canvas(CANVAS);
        docks.drag_panel(MAP, Vec2::ZERO);
        docks.drop_panel(MAP, Vec2::new(790.0, 590.0));
        assert_eq!(
            docks.panel(MAP).unwrap().area().min,
            Vec2::new(650.0, 450.0)
        );
    }

    #[test]
    fn a_panel_is_resized_by_its_free_edges_and_knows_its_size_in_each_corner() {
        let mut docks = DockManager::with_tools(CANVAS);
        let start = docks.panel(MAP).unwrap().area();
        let mut pull = |handle, x, y| docks.resize(MAP, start, handle, Vec2::new(x, y));
        assert!(
            !pull(ResizeHandle::Right, 10.0, 0.0),
            "that is the edge of the canvas"
        );
        assert!(pull(ResizeHandle::TopLeft, -50.0, 1000.0));
        let small = area(600.0, 580.0, 200.0, 20.0);
        assert_eq!(
            docks.panel(MAP).unwrap().area(),
            small,
            "no lower than its title"
        );

        docks.drop_panel(MAP, Vec2::new(5.0, 595.0));
        let left = docks.panel(MAP).unwrap().area();
        assert_eq!(left, area(0.0, 580.0, 200.0, 20.0));
        assert!(docks.resize(MAP, left, ResizeHandle::TopRight, Vec2::new(100.0, -80.0)));
        docks.drop_panel(MAP, Vec2::new(795.0, 595.0));
        assert_eq!(docks.panel(MAP).unwrap().area(), small, "as it was here");
        docks.drop_panel(MAP, Vec2::new(5.0, 595.0));
        assert_eq!(
            docks.panel(MAP).unwrap().area().size(),
            Vec2::new(300.0, 100.0)
        );

        assert!(docks.set_collapsed(MAP, true));
        assert!(docks.panel(MAP).unwrap().resize_handles().is_empty());
    }
}
