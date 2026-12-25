//! `GraphView` and `GraphViewLod` — a canvas without edges, to move around and to zoom into.
//!
//! This is the element, and not the one of the node graph toolkit that is built on it. It knows nothing of
//! a [`GraphModel`](crate::nodegraph::graph::GraphModel): what is in it are elements, and what it does to
//! them is one transform on the element they are all in, [`GraphView::content`].
//!
//! What is drawn behind them is a grid, that is as dense at every zoom. Java's `resolveGridLevels` and
//! `resolveGridFineLevel` work out which lines those are, and `drawGridLines` where. All three are here,
//! and [`GraphView::grid`] has the boxes to fill.
//!
//! # What was dropped
//!
//! - The memo of [`GraphView::lod`]. It is two comparisons and three properties, which in Java are looked
//!   up in maps.
//!
//! # Deviations
//!
//! - [`GraphView::fit`] without a size leaves the view as it is. Java divides by it.
//! - A smallest zoom above the largest is the largest.
//! - Zooming leaves what is under the pointer there in a view with a padding, too.

use std::cell::Cell;

use glam::Vec2;
use taffy::{Point, Position};

use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Texture, Transform2D};
use super::super::widget::{Drag, EventKind, StyleGroup, UIElement, UIEvent, Widget};
use super::text_field::Area;
use super::{Own, ReadStyle, Toolkit, method};
use crate::utils::color::ColorUtils;

/// How much a notch of the wheel zooms.
const ZOOM_STEP: f32 = 0.1;
/// `MAX_GRID_LINES_PER_LEVEL` — a stylesheet may ask for a line at every pixel, and gets none.
const MAX_GRID_LINES: i64 = 512;
/// A level fainter than this is not drawn.
const MIN_FADE: f32 = 0.004;

/// `GraphViewLod` — how much of itself something in a [`GraphView`] should draw. A concern of drawing
/// alone: what is displayed stays so, for changing that costs more than it saves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphViewLod {
    /// `FULL` — everything.
    Full,
    /// `SIMPLIFIED` — an outline: a few boxes, straight lines, no text.
    Simplified,
    /// `BLOCK` — one box, and nothing that is not one.
    Block,
}

impl GraphViewLod {
    /// `resolveLod` — for something that is drawn at so many pixels to the unit. Exactly at a threshold it
    /// is the finer one.
    pub fn at(pixel_scale: f32, simplified: f32, block: f32) -> Self {
        if pixel_scale < block {
            Self::Block
        } else if pixel_scale < simplified {
            Self::Simplified
        } else {
            Self::Full
        }
    }
}

/// `GridLevel` — lines that are as far apart, and drawn alike.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLevel {
    /// `cellSize` — how far apart, in units of what is in the view.
    pub cell: f32,
    /// `color`, as ARGB.
    pub color: i32,
    /// `skipEvery` — every how many-th line is left out, for it is one of a coarser level. 0 for none.
    pub skips: i64,
}

/// `DragOffset` — where the view was when it was grabbed.
struct DragOffset(Vec2);

/// `GraphView`.
pub struct GraphView {
    kit: Toolkit,
    own: Own,
    /// `contentRoot`. What goes into the view goes in here.
    pub content: UIElement,
    /// `offsetX` and `offsetY` — what is at the corner of the view.
    offset: Cell<Vec2>,
    scale: Cell<f32>,
}

impl GraphView {
    /// `new GraphView()`.
    pub fn new(kit: &Toolkit) -> Self {
        let content = kit.part("__graph-view_content-root__");
        content.layout().position_type(Position::Absolute);
        Self {
            kit: kit.clone(),
            own: Own::default(),
            content,
            offset: Cell::new(Vec2::ZERO),
            scale: Cell::new(1.0),
        }
    }

    // ---- where it looks ----

    /// `getOffsetX` and `getOffsetY` — the point of the content at the corner of the view.
    pub fn offset(&self) -> Vec2 {
        self.offset.get()
    }

    /// `setOffsetX` and `setOffsetY`.
    pub fn set_offset(&self, offset: Vec2) -> &Self {
        self.offset.set(offset);
        self.refresh();
        self
    }

    /// `getScale`.
    pub fn scale(&self) -> f32 {
        self.scale.get()
    }

    /// `setScale` — as near as the style lets it.
    pub fn set_scale(&self, scale: f32) -> &Self {
        self.scale.set(self.clamp(scale, 0.0));
        self.refresh();
        self
    }

    /// `scale` between `min-scale`, or `least` if that is more, and `max-scale`.
    fn clamp(&self, scale: f32, least: f32) -> f32 {
        let Some(own) = self.own.get() else {
            return scale;
        };
        let least = least.max(own.float(P::MIN_SCALE));
        scale.max(least).min(own.float(P::MAX_SCALE))
    }

    /// `refreshContentTransform`.
    fn refresh(&self) {
        let moved = -self.offset.get() * self.scale.get();
        self.content.style().set_transform(Transform2D {
            translate: Point {
                x: moved.x.into(),
                y: moved.y.into(),
            },
            scale: Vec2::splat(self.scale.get()),
            pivot: Vec2::ZERO,
            ..Transform2D::IDENTITY
        });
    }

    /// `fitToChildren` — shows everything that is in it, with `padding` around, and no smaller than
    /// `least`. With nothing in it, the view goes back to where it started.
    pub fn fit_children(&self, padding: f32, least: f32) {
        let children = self.content.children().into_iter();
        let shown = children.filter(|child| child.is_displayed() && child.is_visible());
        let boxes = shown.map(|child| (child.location(), child.location() + child.size()));
        let whole = boxes.reduce(|(min, max), (from, to)| (min.min(from), max.max(to)));
        match whole {
            Some((min, max)) => self.fit(min - padding, max + padding, least),
            None => {
                self.offset.set(Vec2::ZERO);
                self.scale.set(least.max(1.0));
                self.refresh();
            }
        }
    }

    /// `fit` — shows the box between two corners, in the middle and as large as there is room for.
    pub fn fit(&self, min: Vec2, max: Vec2, least: f32) {
        let room = self.own.get().map(|own| own.content_size());
        let Some(room) = room.filter(|room| room.cmpgt(Vec2::ZERO).all()) else {
            return;
        };
        let size = (max - min).max(Vec2::ONE);
        let scale = self.clamp((room / size).min_element(), least);
        self.scale.set(scale);
        self.offset.set(min - (room / scale - size) / 2.0);
        self.refresh();
    }

    /// `getPixelScale` — how many pixels of the screen a unit of the content is. Not the zoom alone, which
    /// does not say whether something can be read. What the view is in is taken not to be scaled.
    pub fn pixel_scale(&self) -> f32 {
        self.scale.get() * self.kit.game.gui_scale()
    }

    /// `getLod`.
    pub fn lod(&self) -> GraphViewLod {
        let own = self.own.get().filter(|own| own.flag(P::LOD_ENABLED));
        own.map_or(GraphViewLod::Full, |own| {
            let simplified = own.float(P::LOD_SIMPLIFIED_PIXEL_SCALE);
            GraphViewLod::at(
                self.pixel_scale(),
                simplified,
                own.float(P::LOD_BLOCK_PIXEL_SCALE),
            )
        })
    }

    // ---- the grid ----

    /// `drawBackgroundAdditional` — the lines of the grid, as boxes and their colours.
    pub fn grid(&self) -> Vec<(Area, i32)> {
        let Some(own) = self.own.get() else {
            return Vec::new();
        };
        let (at, room) = (own.content_position(), own.content_size());
        let (offset, scale) = (self.offset.get(), self.scale.get());
        if !room.cmpgt(Vec2::ZERO).all() || scale <= 0.0 {
            return Vec::new();
        }
        let ratio = own.int(P::GRID_SUBDIVISIONS).max(2);
        let width = own.float(P::GRID_LINE_WIDTH).max(0.5);
        let (cell, fade) = finest_level(
            scale,
            own.float(P::GRID_SIZE).max(0.001),
            own.float(P::GRID_MIN_PIXELS).max(1.0),
            ratio,
        );
        let colors = (own.int(P::GRID_LINE_COLOR), own.int(P::GRID_ACCENT_COLOR));
        let mut lines = Vec::new();
        for level in grid_levels(cell, fade, ratio, colors) {
            if ColorUtils::alpha_i(level.color) == 0 || level.cell * scale < 1.0 {
                continue;
            }
            let first = (offset / level.cell).floor();
            let last = ((offset + room / scale) / level.cell).ceil();
            if (last - first).max_element() > MAX_GRID_LINES as f32 {
                continue;
            }
            let places = |axis: usize| {
                let range = first[axis] as i64..=last[axis] as i64;
                let own = range.filter(move |line| level.skips == 0 || line % level.skips != 0);
                own.map(move |line| (line as f32 * level.cell - offset[axis]) * scale)
            };
            let down = places(0).map(|x| (at + Vec2::X * x, Vec2::new(width, room.y)));
            let across = places(1).map(|y| (at + Vec2::Y * y, Vec2::new(room.x, width)));
            lines.extend(down.chain(across).map(|area| (area, level.color)));
        }
        lines
    }

    // ---- events ----

    /// Whether the pointer is where the content is seen.
    fn is_over(&self, own: &UIElement, event: &UIEvent) -> bool {
        let at = own.to_local(event.position) - own.content_position();
        at.cmpge(Vec2::ZERO).all() && at.cmplt(own.content_size()).all()
    }

    /// `onMouseDown`. The left button moves the view where nothing is, and the middle one everywhere.
    fn on_mouse_down(&self, event: &mut UIEvent) {
        let own = event.current.clone();
        let grabs = event.target == own && event.button == 0 || event.button == 2;
        if grabs && own.flag(P::ALLOW_PAN) && self.is_over(&own, event) {
            let from = DragOffset(self.offset.get());
            own.start_drag(Drag::new(from, Texture::default()));
        }
    }

    fn on_drag(&self, event: &mut UIEvent) {
        let from = event.drag.as_ref().and_then(Drag::object::<DragOffset>);
        if let Some(DragOffset(from)) = from {
            let moved = event.position - event.drag_start;
            let moved = event.current.to_local_distance(moved);
            self.set_offset(*from - moved / self.scale.get());
        }
    }

    /// `onMouseWheel` — zooms, and leaves what is under the pointer there.
    fn on_wheel(&self, event: &mut UIEvent) {
        let own = event.current.clone();
        let is_here = event.target == own && self.is_over(&own, event);
        if !is_here || !own.flag(P::ALLOW_ZOOM) {
            return;
        }
        let before = self.scale.get();
        let after = self.clamp(before + event.delta.y * ZOOM_STEP, 0.0);
        let at = own.to_local(event.position) - own.content_position();
        self.scale.set(after);
        self.set_offset(self.offset.get() + at / before - at / after);
    }
}

/// `resolveGridFineLevel` — how far apart the lines of the densest level are at a zoom, and how far they
/// have faded in. That is the size `base`, times or divided by `ratio` so often that they are at least
/// `min_pixels` apart, and not so often that they could be denser. At 0 they just are, and at 1 they are
/// about to be the next level.
pub fn finest_level(scale: f32, base: f32, min_pixels: f32, ratio: i32) -> (f32, f32) {
    let ratio = f64::from(ratio);
    let level = (f64::from(min_pixels / (base * scale)).ln() / ratio.ln()).ceil();
    let cell = base * ratio.powf(level) as f32;
    let fade = (cell * scale - min_pixels) / (min_pixels * (ratio as f32 - 1.0));
    (cell, fade.clamp(0.0, 1.0))
}

/// `resolveGridLevels` — what is drawn, in `colors`: that of a line and that of one that stands out.
///
/// There are three levels, for with two something would jump while zooming. When a level becomes the next
/// one its lines stay where they are, and all that can change is how they are drawn. So the one in the
/// middle goes from one colour to the other, and has the next one's when it becomes that.
///
/// Every level leaves out the lines of the next, so that none is drawn twice, and brighter for it.
pub fn grid_levels(cell: f32, fade: f32, ratio: i32, colors: (i32, i32)) -> Vec<GridLevel> {
    let (line, accent) = colors;
    let coarse = cell * ratio as f32;
    let level = |cell, color, skips| GridLevel { cell, color, skips };
    let skips = i64::from(ratio);
    let faded = {
        let alpha = (ColorUtils::alpha_i(line) as f32 * fade).round() as i32;
        alpha << 24 | line & 0x00ff_ffff
    };
    let blended = ColorUtils::blend_rgb_color(line, accent, fade);
    let finest = (fade > MIN_FADE).then(|| level(cell, faded, skips));
    let others = [
        level(coarse, blended, skips),
        level(coarse * ratio as f32, accent, 0),
    ];
    finest.into_iter().chain(others).collect()
}

impl Widget for GraphView {
    fn element_name(&self) -> &str {
        "graph-view"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.style().set_overflow_visible(false);
        element.add_child(&self.content);
        element.on(EventKind::MouseDown, method(element, Self::on_mouse_down));
        element.on(EventKind::DragSourceUpdate, method(element, Self::on_drag));
        element.on(EventKind::MouseWheel, method(element, Self::on_wheel));
        self.refresh();
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        const STYLE: &[StyleGroup] = &[(
            "GraphViewStyle",
            &[
                P::ALLOW_ZOOM,
                P::ALLOW_PAN,
                P::MIN_SCALE,
                P::MAX_SCALE,
                P::GRID_SIZE,
                P::GRID_MIN_PIXELS,
                P::GRID_SUBDIVISIONS,
                P::GRID_LINE_WIDTH,
                P::GRID_LINE_COLOR,
                P::GRID_ACCENT_COLOR,
                P::LOD_ENABLED,
                P::LOD_SIMPLIFIED_PIXEL_SCALE,
                P::LOD_BLOCK_PIXEL_SCALE,
            ],
        )];
        STYLE
    }

    fn content_host(&self, _: &UIElement) -> UIElement {
        self.content.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::fixture::{Bench, drag, of, wheel};
    use super::*;
    use crate::gui::ui::widget::ModularUI;
    use crate::gui::ui::widget::fixture::restyle;

    /// A view of 100 by 100 at 10, 0 with a node of 20 by 10 at 30, 40 in it.
    fn view(bench: &Bench) -> (UIElement, UIElement, ModularUI) {
        let element = bench.load(
            r#"<graph-view style="width: 100; height: 100; margin-left: 10">
                <element id="node" style="position: absolute; left: 30; top: 40; width: 20; height: 10"/>
            </graph-view>"#,
        );
        let ui = bench.show(&element);
        let node = element.find("node").unwrap();
        (element, node, ui)
    }

    /// Where an element is seen, whatever is done to what it is in.
    fn seen(element: &UIElement) -> Vec2 {
        let at = element.position().extend(0.0);
        let at = element.local_to_world().transform_point3(at).truncate();
        (at * 100.0).round() / 100.0
    }

    #[test]
    fn the_view_is_moved_by_its_background_or_the_middle_button() {
        let bench = Bench::new();
        let (element, node, ui) = view(&bench);
        let own = of::<GraphView>(&element);
        assert_eq!(node.parent(), Some(own.content.clone()));
        assert_eq!(seen(&node), Vec2::new(40.0, 40.0));
        drag(&ui, (20.0, 10.0), (25.0, 30.0));
        assert_eq!(own.offset(), Vec2::new(-5.0, -20.0));
        assert_eq!(seen(&node), Vec2::new(45.0, 60.0));
        drag(&ui, (50.0, 65.0), (60.0, 65.0));
        assert_eq!(own.offset().x, -5.0, "the node is in the way");
        ui.mouse_moved(Vec2::new(50.0, 65.0));
        ui.mouse_pressed(Vec2::new(50.0, 65.0), 2);
        ui.mouse_moved(Vec2::new(60.0, 65.0));
        ui.mouse_released(Vec2::new(60.0, 65.0), 2, Instant::now());
        assert_eq!(own.offset().x, -15.0);

        // Twice as large, the pointer goes half as far.
        own.set_scale(2.0).set_offset(Vec2::ZERO);
        drag(&ui, (12.0, 90.0), (22.0, 90.0));
        assert_eq!(own.offset().x, -5.0);
        restyle(&element, "allow-pan: false");
        ui.settle();
        drag(&ui, (12.0, 90.0), (22.0, 90.0));
        assert_eq!(own.offset().x, -5.0);
    }

    #[test]
    fn the_wheel_zooms_around_the_pointer() {
        let bench = Bench::new();
        let (element, node, ui) = view(&bench);
        let own = of::<GraphView>(&element);
        // Just beside the node, which stays there.
        wheel(&ui, 39.0, 40.0, (0.0, 5.0));
        assert_eq!(own.scale(), 1.5);
        let at = seen(&node);
        assert!((at - Vec2::new(40.5, 40.0)).length() < 0.02, "{at}");
        wheel(&ui, 39.0, 39.0, (0.0, 999.0));
        assert_eq!(own.scale(), 10.0, "the most there is");
        wheel(&ui, 20.0, 20.0, (0.0, -999.0));
        assert_eq!(own.scale(), 0.1);
        own.set_scale(1.0).set_offset(Vec2::ZERO);
        restyle(&element, "allow-zoom: false");
        ui.settle();
        wheel(&ui, 20.0, 20.0, (0.0, 1.0));
        assert_eq!(own.scale(), 1.0);
        restyle(&element, "min-scale: 5; max-scale: 2");
        ui.settle();
        assert_eq!(own.set_scale(3.0).scale(), 2.0);
    }

    #[test]
    fn everything_is_shown_at_once() {
        let bench = Bench::new();
        let (element, node, ui) = view(&bench);
        let own = of::<GraphView>(&element);
        own.fit_children(5.0, 0.0);
        ui.settle();
        // 30 by 20 with the padding, into 100 by 100.
        assert!((own.scale() - 100.0 / 30.0).abs() < 1e-4);
        assert!((seen(&node).x - (10.0 + 5.0 * own.scale())).abs() < 0.02);
        let middle = seen(&node).y + 5.0 * own.scale();
        assert!((middle - 50.0).abs() < 0.02);

        own.fit(Vec2::ZERO, Vec2::splat(1e6), 0.5);
        assert_eq!(own.scale(), 0.5, "no smaller");
        node.set_visible(false);
        own.fit_children(5.0, 0.0);
        assert_eq!((own.offset(), own.scale()), (Vec2::ZERO, 1.0));
        restyle(&element, "width: 0");
        ui.settle();
        own.set_offset(Vec2::ONE).fit(Vec2::ZERO, Vec2::ONE, 0.0);
        assert_eq!(own.offset(), Vec2::ONE);
        assert_eq!(own.grid(), []);
    }

    #[test]
    fn detail_goes_by_the_pixels_there_are() {
        let bench = Bench::new();
        let (element, _, ui) = view(&bench);
        let own = of::<GraphView>(&element);
        let at = |scale| own.set_scale(scale).lod();
        assert_eq!(at(0.65), GraphViewLod::Full, "exactly there");
        assert_eq!(at(0.64), GraphViewLod::Simplified);
        assert_eq!(at(0.25), GraphViewLod::Simplified);
        assert_eq!(at(0.2), GraphViewLod::Block);
        restyle(&element, "lod-enabled: false");
        ui.settle();
        assert_eq!(at(0.2), GraphViewLod::Full);
    }

    #[test]
    fn the_grid_is_as_dense_at_every_zoom_and_never_jumps() {
        let mut scale = 0.01;
        while scale < 20.0 {
            let (cell, fade) = finest_level(scale, 64.0, 14.0, 4);
            let pixels = cell * scale;
            assert!((13.99..56.01).contains(&pixels), "{scale}: {pixels}");
            assert!((0.0..=1.0).contains(&fade));
            scale *= 1.07;
        }
        // Just before and just after a level becomes the next, the same lines are drawn alike.
        let colors = (0x1aff_ffff, 0x40ff_ffff);
        let (before, after) = (
            grid_levels(16.0, 1.0, 4, colors),
            grid_levels(4.0, 0.0, 4, colors),
        );
        let drawn = |levels: &[GridLevel], cell: f32| {
            let level = levels.iter().find(|level| level.cell == cell);
            level.map(|level| level.color)
        };
        assert_eq!(drawn(&before, 16.0), Some(colors.0));
        assert_eq!(drawn(&after, 16.0), Some(colors.0));
        assert_eq!(drawn(&before, 64.0), Some(colors.1));
        assert_eq!(drawn(&after, 64.0), Some(colors.1));
        assert_eq!(drawn(&after, 4.0), None, "it would not be seen");
    }

    #[test]
    fn grid_lines_are_where_they_belong_and_drawn_once() {
        let bench = Bench::new();
        let (element, _, ui) = view(&bench);
        let own = of::<GraphView>(&element);
        restyle(
            &element,
            "grid-size: 20; grid-min-pixels: 20; grid-subdivisions: 2",
        );
        ui.settle();
        own.set_offset(Vec2::new(5.0, 0.0));
        let mut down: Vec<_> = own
            .grid()
            .into_iter()
            .filter(|((_, size), _)| size.y == 100.0)
            .map(|((at, _), color)| (at.x, color))
            .collect();
        down.sort_by(|a, b| a.0.total_cmp(&b.0));
        // The densest, 20 apart, is not there yet. Of the next every other line stands out.
        let (line, accent) = (0x1aff_ffff, 0x40ff_ffff);
        let places = [5.0, 45.0, 85.0, 125.0, 165.0];
        let colors = [accent, line, accent, line, accent];
        let expected: Vec<_> = places.into_iter().zip(colors).collect();
        assert_eq!(down, expected);
        restyle(
            &element,
            "grid-line-color: #00ffffff; grid-accent-color: #00ffffff",
        );
        ui.settle();
        assert_eq!(own.grid(), []);
    }
}
