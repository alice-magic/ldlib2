//! What the canvas asks of `gui.ui.elements.GraphView` — which part of it is on screen, how large, and how
//! much of it is worth drawing.
//!
//! In Java the canvas has that element inside, with everything on it as elements in there. It is
//! [`graph_view`](crate::gui::ui::elements::graph_view) here, and what it works out from numbers alone is
//! used: which lines a grid has at a zoom, and [`GraphViewLod::at`]. The element itself is of no use to a
//! canvas that has no elements to put into it, and draws and hits things by where they are in the graph.
//! It needs the pan and the zoom as numbers, to lead from one space into the other, and that is
//! [`Viewport`].
//!
//! There are two spaces. *Screen* is the UI's, in which the pointer moves. *Canvas* is the graph's, in
//! which nodes have their positions.
//!
//! # Level of detail
//!
//! It goes by how many pixels of the monitor a unit of the canvas takes, and not by the zoom: at a GUI
//! scale of 4 a node zoomed to 0.3 is twice as large as at 2, and still legible. From there on the rule is
//! what [`draw`](super::draw) leaves out:
//!
//! | | Wires | Reroute points | Nodes |
//! |---|---|---|---|
//! | [`Full`](GraphViewLod::Full) | round corners, a glow | with their dots | all of them |
//! | [`Simplified`](GraphViewLod::Simplified) | plain lines | without | an outline |
//! | [`Block`](GraphViewLod::Block) | none | none | a box in their colour |
//!
//! What is not drawn is not hit, either. The wire on the pointer is always drawn in full.
//!
//! **Deviations.** A zoom limit that is not positive, or a lower one above the upper, does not break the
//! view: the upper one wins.

use glam::Vec2;

use super::area::Area;
use crate::gui::ui::elements::ReadStyle;
use crate::gui::ui::elements::graph_view::{GraphViewLod, GridLevel, finest_level, grid_levels};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::widget::UIElement;
use crate::utils::ColorUtils;

/// The least that anything is zoomed to, whatever the style says.
const LEAST_SCALE: f32 = 1e-3;
/// How much one step of the wheel zooms.
const ZOOM_STEP: f32 = 0.1;
/// `MAX_GRID_LINES_PER_LEVEL` — a stylesheet may ask for a line at every pixel.
const MAX_GRID_LINES: f32 = 512.0;

/// `GraphViewStyle` — its thirteen properties, by the names a stylesheet has for them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportStyle {
    /// `allow-zoom`.
    pub allow_zoom: bool,
    /// `allow-pan`.
    pub allow_pan: bool,
    /// `min-scale`.
    pub min_scale: f32,
    /// `max-scale`.
    pub max_scale: f32,
    /// `grid-size` — how far apart the lines are at a zoom of one, or some power of
    /// [`grid_subdivisions`](Self::grid_subdivisions) times that.
    pub grid_size: f32,
    /// `grid-min-pixels` — how near to each other they may get on screen.
    pub grid_min_pixels: f32,
    /// `grid-subdivisions` — how many cells of one level a cell of the next has on each side.
    pub grid_subdivisions: i32,
    /// `grid-line-width`.
    pub grid_line_width: f32,
    /// `grid-line-color` — of the lines that come and go with the zoom.
    pub grid_line_color: i32,
    /// `grid-accent-color` — of those that stay.
    pub grid_accent_color: i32,
    /// `lod-enabled`.
    pub lod_enabled: bool,
    /// `lod-simplified-pixel-scale` — below that many pixels per unit it is
    /// [`GraphViewLod::Simplified`].
    pub lod_simplified: f32,
    /// `lod-block-pixel-scale` — and below that many [`GraphViewLod::Block`].
    pub lod_block: f32,
}

/// What the properties are without a stylesheet, but for `max-scale`, which a node graph sets to 2.
impl Default for ViewportStyle {
    fn default() -> Self {
        Self {
            allow_zoom: true,
            allow_pan: true,
            min_scale: 0.1,
            max_scale: 2.0,
            grid_size: 64.0,
            grid_min_pixels: 14.0,
            grid_subdivisions: 4,
            grid_line_width: 1.0,
            grid_line_color: 0x1AFF_FFFF,
            grid_accent_color: 0x40FF_FFFF,
            lod_enabled: true,
            lod_simplified: 0.65,
            lod_block: 0.25,
        }
    }
}

impl ViewportStyle {
    /// What the styles of `element` say.
    pub fn of(element: &UIElement) -> Self {
        Self {
            allow_zoom: element.flag(P::ALLOW_ZOOM),
            allow_pan: element.flag(P::ALLOW_PAN),
            min_scale: element.float(P::MIN_SCALE),
            max_scale: element.float(P::MAX_SCALE),
            grid_size: element.float(P::GRID_SIZE),
            grid_min_pixels: element.float(P::GRID_MIN_PIXELS),
            grid_subdivisions: element.int(P::GRID_SUBDIVISIONS),
            grid_line_width: element.float(P::GRID_LINE_WIDTH),
            grid_line_color: element.int(P::GRID_LINE_COLOR),
            grid_accent_color: element.int(P::GRID_ACCENT_COLOR),
            lod_enabled: element.flag(P::LOD_ENABLED),
            lod_simplified: element.float(P::LOD_SIMPLIFIED_PIXEL_SCALE),
            lod_block: element.float(P::LOD_BLOCK_PIXEL_SCALE),
        }
    }

    fn within_limits(&self, scale: f32, least: f32) -> f32 {
        // Not `clamp`, which panics when a stylesheet has the limits the wrong way round.
        let limited = scale.max(self.min_scale).max(least).min(self.max_scale);
        limited.max(LEAST_SCALE)
    }
}

/// `GraphView` of `gui.ui.elements` — a window onto the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct Viewport {
    /// Where it is on screen, its content box.
    pub area: Area,
    /// `getGraphViewStyle`.
    pub style: ViewportStyle,
    /// `guiScale` — how many pixels a unit of the screen is.
    pub gui_scale: f32,
    offset: Vec2,
    scale: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            area: Area::default(),
            style: ViewportStyle::default(),
            gui_scale: 1.0,
            offset: Vec2::ZERO,
            scale: 1.0,
        }
    }
}

impl Viewport {
    /// A window there, at the origin of the canvas and a zoom of one.
    pub fn new(area: Area) -> Self {
        Self {
            area,
            ..Self::default()
        }
    }

    /// `getOffsetX` and `getOffsetY` — what of the canvas is in the corner up left.
    pub fn offset(&self) -> Vec2 {
        self.offset
    }

    /// `setOffsetX` and `setOffsetY`.
    pub fn set_offset(&mut self, offset: Vec2) {
        if offset.is_finite() {
            self.offset = offset;
        }
    }

    /// `getScale` — how large a unit of the canvas is on screen.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// `setScale`, within what the style allows.
    pub fn set_scale(&mut self, scale: f32) {
        if scale.is_finite() {
            self.scale = self.style.within_limits(scale, LEAST_SCALE);
        }
    }

    /// `worldToLocalLayoutOffset` — the place on the canvas that is there on screen.
    pub fn to_canvas(&self, screen: Vec2) -> Vec2 {
        self.offset + self.to_canvas_distance(screen - self.area.min)
    }

    /// `getLocalMouseNormal` — a distance on screen, as one on the canvas.
    pub fn to_canvas_distance(&self, distance: Vec2) -> Vec2 {
        distance / self.scale
    }

    /// `localToWorld`.
    pub fn to_screen(&self, canvas: Vec2) -> Vec2 {
        self.area.min + (canvas - self.offset) * self.scale
    }

    /// The part of the canvas that is on screen.
    pub fn visible(&self) -> Area {
        Area::new(self.offset, self.to_canvas_distance(self.area.size()))
    }

    /// `onMouseWheel` — zooms by that many steps, in for a positive number. What is `at` that place on
    /// screen stays there. False when it is as near or as far as it gets, or may not be zoomed.
    pub fn zoom(&mut self, at: Vec2, steps: f32) -> bool {
        if !self.style.allow_zoom {
            return false;
        }
        let (scale, fixed) = (self.scale, self.to_canvas(at));
        self.set_scale(scale + steps * ZOOM_STEP);
        self.set_offset(fixed - self.to_canvas_distance(at - self.area.min));
        self.scale != scale
    }

    /// `fit` — shows all of `area` and its middle in the middle, as large as it goes but no smaller than
    /// `least`.
    pub fn fit(&mut self, area: Area, least: f32) {
        let size = area.size().max(Vec2::ONE);
        if !(area.min.is_finite() && size.is_finite()) {
            return;
        }
        let scale = (self.area.size() / size).min_element();
        self.scale = self.style.within_limits(scale, least);
        self.center_on(area.min + size / 2.0);
    }

    /// Shows this place in the middle.
    pub fn center_on(&mut self, canvas: Vec2) {
        self.set_offset(canvas - self.to_canvas_distance(self.area.size()) / 2.0);
    }

    /// `getLod`, by `getPixelScale`.
    pub fn lod(&self) -> GraphViewLod {
        if !self.style.lod_enabled {
            return GraphViewLod::Full;
        }
        let pixels = self.scale * self.gui_scale;
        GraphViewLod::at(pixels, self.style.lod_simplified, self.style.lod_block)
    }

    /// `drawBackgroundAdditional` — the lines of the grid, as boxes on screen and their colours.
    pub fn grid(&self) -> Vec<(Area, i32)> {
        let mut lines = Vec::new();
        if self.area.size().cmpgt(Vec2::ZERO).all() {
            let style = &self.style;
            let ratio = style.grid_subdivisions.max(2);
            let (base, least) = (
                style.grid_size.max(LEAST_SCALE),
                style.grid_min_pixels.max(1.0),
            );
            let (cell, fade) = finest_level(self.scale, base, least, ratio);
            let colors = (style.grid_line_color, style.grid_accent_color);
            for level in grid_levels(cell, fade, ratio, colors) {
                self.add_grid_lines(level, &mut lines);
            }
        }
        lines
    }

    /// `drawGridLines`.
    fn add_grid_lines(&self, level: GridLevel, lines: &mut Vec<(Area, i32)>) {
        let visible = self.visible();
        let first = (visible.min / level.cell).floor();
        let last = (visible.max / level.cell).ceil();
        let is_few = (last - first).cmple(Vec2::splat(MAX_GRID_LINES)).all();
        if !is_few || level.cell * self.scale < 1.0 || ColorUtils::alpha_i(level.color) == 0 {
            return;
        }
        let width = self.style.grid_line_width.max(0.5);
        for axis in [0, 1] {
            let own = first[axis] as i64..=last[axis] as i64;
            // Those of the next level are drawn by that.
            for line in own.filter(|line| level.skips == 0 || line % level.skips != 0) {
                let at = (line as f32 * level.cell - self.offset[axis]) * self.scale;
                let mut bar = self.area;
                bar.min[axis] += at;
                bar.max[axis] = bar.min[axis] + width;
                lines.push((bar, level.color));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport() -> Viewport {
        Viewport::new(Area::new(Vec2::new(10.0, 20.0), Vec2::new(400.0, 200.0)))
    }

    #[test]
    fn the_two_spaces_lead_into_each_other() {
        let mut view = viewport();
        view.set_scale(0.5);
        view.set_offset(Vec2::new(-30.0, 40.0));
        assert_eq!(view.to_canvas(view.area.min), view.offset());
        assert_eq!(view.to_screen(Vec2::new(-30.0, 40.0)), view.area.min);
        let at = Vec2::new(123.0, 77.0);
        assert_eq!(view.to_screen(view.to_canvas(at)), at);
        assert_eq!(
            view.visible(),
            Area::new(view.offset(), Vec2::new(800.0, 400.0))
        );
    }

    #[test]
    fn zooming_keeps_what_is_under_the_pointer() {
        let mut view = viewport();
        let pointer = Vec2::new(300.0, 90.0);
        let under = view.to_canvas(pointer);
        assert!(view.zoom(pointer, 3.0));
        assert!((view.scale() - 1.3).abs() < 1e-6);
        assert!(view.to_canvas(pointer).distance(under) < 1e-3);
    }

    #[test]
    fn zooming_stops_at_both_ends_and_does_not_drift() {
        let mut view = viewport();
        let pointer = Vec2::new(300.0, 90.0);
        let under = view.to_canvas(pointer);
        for (steps, end) in [(1.0, 2.0), (-1.0, 0.1)] {
            while view.zoom(pointer, steps) {}
            assert_eq!(view.scale(), end);
            let offset = view.offset();
            assert!(!view.zoom(pointer, steps * 50.0));
            assert_eq!((view.scale(), view.offset()), (end, offset));
            assert!(view.to_canvas(pointer).distance(under) < 0.01);
        }
        view.style.allow_zoom = false;
        assert!(!view.zoom(pointer, 1.0));
    }

    #[test]
    fn limits_that_make_no_sense_do_no_harm() {
        let mut view = viewport();
        view.style.min_scale = 5.0;
        view.set_scale(1.0);
        assert_eq!(view.scale(), 2.0, "the upper one wins");
        view.style.max_scale = 0.0;
        view.set_scale(1.0);
        assert!(view.scale() > 0.0 && view.to_canvas(Vec2::ONE).is_finite());
        view.set_scale(f32::NAN);
        view.set_offset(Vec2::NAN);
        assert!(view.scale().is_finite() && view.offset().is_finite());
    }

    #[test]
    fn fitting_shows_all_of_it_in_the_middle() {
        let mut view = viewport();
        let area = Area::new(Vec2::new(1000.0, 1000.0), Vec2::new(800.0, 100.0));
        view.fit(area, 0.1);
        assert_eq!(view.scale(), 0.5);
        assert!(view.visible().covers(area));
        assert_eq!(view.visible().center(), area.center());

        // No larger than the style has it, and no smaller than that or what was asked for.
        view.fit(Area::new(Vec2::ZERO, Vec2::splat(1.0)), 0.1);
        assert_eq!(view.scale(), 2.0);
        view.fit(Area::new(Vec2::ZERO, Vec2::splat(1e6)), 0.3);
        assert_eq!(view.scale(), 0.3);
        // Nothing to see, or nothing to see it in.
        view.fit(Area::default(), 0.1);
        assert!(view.offset().is_finite());
        view.area = Area::default();
        view.fit(area, 0.1);
        assert_eq!(view.scale(), 0.1);
    }

    #[test]
    fn detail_goes_by_pixels_and_not_by_zoom() {
        let mut view = viewport();
        let mut lod = |scale: f32, gui_scale: f32| {
            view.scale = scale;
            view.gui_scale = gui_scale;
            view.lod()
        };
        assert_eq!(lod(1.0, 1.0), GraphViewLod::Full);
        assert_eq!(lod(0.65, 1.0), GraphViewLod::Full, "at the threshold");
        assert_eq!(lod(0.3, 1.0), GraphViewLod::Simplified);
        assert_eq!(lod(0.3, 4.0), GraphViewLod::Full, "as large as at 1.2");
        assert_eq!(lod(0.25, 1.0), GraphViewLod::Simplified);
        assert_eq!(lod(0.1, 1.0), GraphViewLod::Block);
        view.style.lod_enabled = false;
        assert_eq!(view.lod(), GraphViewLod::Full);
    }

    #[test]
    fn no_line_of_the_grid_is_drawn_twice() {
        let mut view = viewport();
        view.set_offset(Vec2::new(-100.0, -100.0));
        let lines = view.grid();
        assert!(!lines.is_empty());
        for (at, (line, _)) in lines.iter().enumerate() {
            let twice = lines[at + 1..].iter().any(|(other, _)| other == line);
            assert!(!twice, "{line:?}");
        }
        // One of them goes through the origin of the canvas.
        let origin = view.to_screen(Vec2::ZERO);
        assert!(lines.iter().any(|(line, _)| line.min.x == origin.x));
    }

    #[test]
    fn a_grid_nobody_could_see_is_not_drawn() {
        let mut view = viewport();
        view.style.grid_min_pixels = 1.0;
        view.style.grid_size = 1.0;
        view.area = Area::new(Vec2::ZERO, Vec2::new(4000.0, 3000.0));
        assert!(view.grid().len() < 6 * 513);
        view.offset = Vec2::splat(f32::MAX);
        assert!(view.grid().len() < 6 * 513);
        view.area = Area::default();
        assert!(view.grid().is_empty());
    }
}
