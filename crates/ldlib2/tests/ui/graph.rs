//! `test/ui/GraphViewGridTest`, `GraphViewLodTest` and the demo `TestGraphView` — a view that zooms.

use std::collections::BTreeMap;

use glam::Vec2;
use ldlib2::gui::ui::elements::graph_view::{GraphView, GraphViewLod, finest_level, grid_levels};
use ldlib2::gui::ui::style::properties::PropertyRegistry as P;
use ldlib2::nodegraph::gui::wire::{
    WireEnd, WirePath, WireRouteStyle, insert_index, round_corners,
};
use ldlib2::uitest::Stage;

use crate::{of, pass};

const BASE: f32 = 64.0;
const MIN_PIXELS: f32 = 14.0;
const SUBDIVISIONS: i32 = 4;
const LINE_COLOR: i32 = 0x1aff_ffff;
const ACCENT_COLOR: i32 = 0x40ff_ffff;

/// What a line of each world spacing is drawn as. The key is the spacing in thousandths of a unit, for a
/// `f32` has no order.
fn rendered_colors_by_spacing(scale: f32) -> BTreeMap<i64, i32> {
    let (cell, fade) = finest_level(scale, BASE, MIN_PIXELS, SUBDIVISIONS);
    let levels = grid_levels(cell, fade, SUBDIVISIONS, (LINE_COLOR, ACCENT_COLOR));
    let entry = |level: &ldlib2::gui::ui::elements::graph_view::GridLevel| {
        ((level.cell * 1000.0).round() as i64, level.color)
    };
    levels.iter().map(entry).collect()
}

fn max_channel_delta(a: i32, b: i32) -> i32 {
    let channel = |color: i32, shift: i32| color >> shift & 0xff;
    let deltas = [24, 16, 8, 0].map(|shift| (channel(a, shift) - channel(b, shift)).abs());
    deltas.into_iter().max().unwrap_or(0)
}

/// `transparent` — a spacing a frame does not have is either not to be seen, or coarser than its last
/// level, which then draws those lines as well.
fn covering(frame: &BTreeMap<i64, i32>, spacing: i64) -> i32 {
    let coarsest = frame.iter().rfind(|(own, _)| spacing % **own == 0);
    coarsest.map_or(LINE_COLOR & 0x00ff_ffff, |(_, color)| *color)
}

/// `everyLatticeChangesColourSmoothlyAcrossLevelBoundaries`. A line that jumps does so in one frame of a
/// whole zoom, which no picture catches.
#[test]
fn every_lattice_changes_colour_smoothly_across_level_boundaries() {
    const STEPS: usize = 400;
    const ALLOWED_DELTA: i32 = 8;
    let (from, to) = (0.12_f32, 2.0_f32);
    let mut previous = rendered_colors_by_spacing(from);
    for step in 1..=STEPS {
        let scale = from + (to - from) * step as f32 / STEPS as f32;
        let current = rendered_colors_by_spacing(scale);
        for spacing in previous.keys().chain(current.keys()) {
            let in_frame = |frame: &BTreeMap<i64, i32>| {
                let own = frame.get(spacing).copied();
                own.unwrap_or_else(|| covering(frame, *spacing))
            };
            let (before, after) = (in_frame(&previous), in_frame(&current));
            let delta = max_channel_delta(before, after);
            assert!(
                delta <= ALLOWED_DELTA,
                "{spacing}/1000 units jumps by {delta} at zoom {scale}: {before:08x} to {after:08x}"
            );
        }
        previous = current;
    }
}

/// `densestLevelStaysWithinTheSpacingBand`.
#[test]
fn the_densest_level_stays_within_the_spacing_band() {
    for step in 0..=200 {
        let scale = 0.1 + (2.0 - 0.1) * step as f32 / 200.0;
        let (cell, fade) = finest_level(scale, BASE, MIN_PIXELS, SUBDIVISIONS);
        let spacing = cell * scale;
        let band = MIN_PIXELS - 1e-3..=MIN_PIXELS * SUBDIVISIONS as f32 + 1e-3;
        assert!(band.contains(&spacing), "at zoom {scale}: {spacing}");
        assert!((0.0..=1.0).contains(&fade), "at zoom {scale}: {fade}");
    }
}

/// `defaultThresholdsSplitThePixelScaleRange`, `guiScaleShiftsTheThresholds` and
/// `customThresholdsShiftTheBands`.
#[test]
fn the_thresholds_split_the_pixel_scale_range() {
    use GraphViewLod::{Block, Full, Simplified};
    let (simplified, block) = (0.65, 0.25);
    for (pixel_scale, expected) in [
        (4.0, Full),
        (1.0, Full),
        (0.65, Full),
        (0.64, Simplified),
        (0.4, Simplified),
        (0.25, Simplified),
        (0.24, Block),
        (0.05, Block),
    ] {
        let lod = GraphViewLod::at(pixel_scale, simplified, block);
        assert_eq!(lod, expected, "at {pixel_scale} pixels to the unit");
    }
    // The same zoom at another GUI scale is another size.
    let zoom = 0.25;
    assert_eq!(GraphViewLod::at(zoom * 2.0, simplified, block), Simplified);
    assert_eq!(GraphViewLod::at(zoom * 4.0, simplified, block), Full);

    assert_eq!(GraphViewLod::at(1.0, 2.0, 1.5), Block);
    assert_eq!(GraphViewLod::at(1.0, 2.0, 0.5), Simplified);
    assert_eq!(GraphViewLod::at(1.0, 0.5, 0.25), Full);
}

/// `pixelScaleFoldsInTheGuiScale`, `disablingLodForcesFullAtAnyScale` and `scaleIsClampedToTheStyleRange`.
/// Java asks the last two of functions beside the view, for its styles are not there without a client.
#[test]
fn a_view_goes_by_its_own_style() {
    // `()` is a game without a window, as a server is.
    let stage = Stage::new(());
    let element = stage.elements.create("graph-view").unwrap();
    let view = of::<GraphView>(&element);
    view.set_scale(0.4);
    assert!((view.pixel_scale() - 0.4).abs() < 1e-5);
    assert_eq!(view.lod(), GraphViewLod::Simplified);

    let style = element.style();
    assert_eq!(view.set_scale(1000.0).scale(), 10.0);
    assert_eq!(view.set_scale(-5.0).scale(), 0.1);
    style.set(P::MAX_SCALE, 3.0_f32);
    style.set(P::MIN_SCALE, 0.5_f32);
    assert_eq!(view.set_scale(1000.0).scale(), 3.0);
    assert_eq!(view.set_scale(-5.0).scale(), 0.5);

    style.set(P::MIN_SCALE, 0.05_f32);
    style.set(P::LOD_ENABLED, false);
    for scale in [0.05, 0.24, 0.3, 2.0] {
        assert_eq!(view.set_scale(scale).lod(), GraphViewLod::Full, "{scale}");
    }
}

/// `wireHitTestsSurviveMissingGeometry`. Java resolves a wire while it is drawn, so one that never was has
/// no points. A [`WirePath`] is made of its two ends and always has some, so what is left to survive is
/// what takes a list of points from elsewhere.
#[test]
fn a_wire_without_geometry_is_hit_nowhere() {
    let at = |x| WireEnd::loose(Vec2::new(x, 0.0));
    for style in [WireRouteStyle::Straight, WireRouteStyle::default()] {
        assert!(WirePath::new(style, at(0.0), at(0.0), &[]).points().len() >= 2);
    }
    assert_eq!(round_corners(&[], 4.0, 4), []);
    assert_eq!(insert_index(Vec2::ZERO, &[]), 0);
}

/// `TestGraphView` — a button in a view fills no more than its place, and is where the view shows it.
#[test]
fn what_is_in_a_view_is_clicked_where_it_is_shown() {
    pass("graph_view", |t| {
        let ui = t.stage.load(
            r#"<ui><root id="root" style="width: 300; height: 300; padding-all: 10">
                <graph-view id="graph" style="width: 100%; height: 100%">
                    <button id="inside" style="width: 40"/>
                </graph-view>
            </root></ui>"#,
        )?;
        t.open("graph_view", ui)?;
        t.check_bounds("#graph", |area| area.size() == Vec2::splat(280.0));
        t.check_bounds("#inside", |area| area.size().x == 40.0);
        let (graph, before) = (t.el("#graph")?, t.el("#inside")?.rect());
        of::<GraphView>(&graph)
            .set_offset(Vec2::new(-50.0, -20.0))
            .set_scale(2.0);
        t.frames(2)?;
        t.check_bounds("#inside", |area| area.size().x == 80.0);
        t.check(
            "its layout did not change",
            t.el("#inside")?.rect() == before,
        );
        t.hover("#inside")?;
        t.check_hovered("#inside");
        Ok(())
    });
}
