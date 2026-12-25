//! `gui.hud.ModularHudLayer` — UIs over the game, without a screen.
//!
//! In Java a layer is an object the game calls to draw, and `ModularHudLayer` gives it a UI to do it with. Here a
//! layer is a function that has the UI, or has none now, and all of them go into one frame.
//!
//! [`font_overlay`] is one of them: `LDFontStatsOverlay`, a readout of what drawing text costs.
//!
//! # Deviations
//!
//! - A layer is ticked with the game. In Java it is ticked while it is drawn, by as many ticks as went by.

use std::rc::Rc;
use std::time::Instant;

use taffy::AlignItems;

use super::config::{FontConfig, FontRenderMode};
use super::font::FontStats;
use super::paint::Painter;
use super::window::OUTSIDE;
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::rendering::GuiContext;
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, StyleValue, Texture};
use crate::gui::ui::widget::{ModularUI, Plain, UI, UIElement};

/// `getModularUI` — the UI of a layer. `None` while there is nothing to show.
pub type HudSource = Rc<dyn Fn() -> Option<ModularUI>>;

/// `RegisterGuiLayersEvent` — the layers, the lowest first, by their names.
#[derive(Clone, Default)]
pub struct Huds(Vec<(String, HudSource)>);

impl Huds {
    /// `registerAboveAll`. False when there is one of that name, which stays.
    pub fn add(&mut self, name: &str, ui: impl Fn() -> Option<ModularUI> + 'static) -> bool {
        let is_new = !self.0.iter().any(|(known, _)| known == name);
        if is_new {
            self.0.push((name.to_owned(), Rc::new(ui)));
        }
        is_new
    }

    /// Takes one away. False when there is none.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|(known, _)| known != name);
        self.0.len() < before
    }

    /// Those there are to see now.
    pub fn shown(&self) -> Vec<ModularUI> {
        self.0.iter().filter_map(|(_, ui)| ui()).collect()
    }

    /// `render` of all layers. A UI that is not as large as the screen is laid out for it.
    pub fn draw(&self, context: &mut GuiContext<'_>, painter: &Painter, now: Instant) {
        // The pointer is the game's.
        context.input.mouse = OUTSIDE;
        for ui in self.shown() {
            show(context, painter, &ui, now);
        }
    }
}

/// `validModularUI` and `render` — a UI on all of the surface.
pub(super) fn show(context: &mut GuiContext<'_>, painter: &Painter, ui: &ModularUI, now: Instant) {
    let size = context.surface().gui_size();
    if ui.screen() != size {
        ui.init(size);
    }
    ui.frame(now);
    painter.draw_ui(context, ui);
}

/// `HEADING_COLOR`, `VALUE_COLOR` and `WARN_COLOR`.
const HEADING: i32 = 0xff88_ccff_u32 as i32;
const VALUE: i32 = -1;
const WARNING: i32 = 0xffff_aa55_u32 as i32;
/// `RENDER_TYPE_WARN_THRESHOLD` — from more images than this on, text is not as cheap as it should be.
const MANY_PAGES: usize = 4;

/// The lines of [`font_overlay`], and their colours.
pub fn font_report(stats: &FontStats, config: &FontConfig) -> Vec<(String, i32)> {
    let mode = config.font_render_mode;
    let asked = stats.hits + stats.misses;
    let share = 100.0 * stats.hits as f32 / asked.max(1) as f32;
    let megabytes = stats.bytes.map(|bytes| bytes as f32 / 1_048_576.0);
    let baked = stats.field_glyphs + stats.raster_glyphs;
    let warn_if = |is_odd: bool| if is_odd { WARNING } else { VALUE };
    // Then every glyph was drawn from the field, and the mode does nothing.
    let has_no_raster = mode != FontRenderMode::Sdf && stats.raster_glyphs == 0;
    vec![
        (format!("LDLib text  [{}]", mode.name()), HEADING),
        (
            format!("images drawn from          {}", stats.pages.len()),
            warn_if(stats.pages.len() > MANY_PAGES),
        ),
        (format!("text draws                 {}", stats.draws), VALUE),
        (
            format!("layout cache               {share:.1}% of {asked}"),
            VALUE,
        ),
        (
            format!("cached layouts             {}", stats.layouts),
            VALUE,
        ),
        (
            format!(
                "glyphs baked               {baked}  (raster {}, sdf {})",
                stats.raster_glyphs, stats.field_glyphs
            ),
            warn_if(has_no_raster),
        ),
        (
            format!(
                "atlas memory               sdf {:.2} MB, raster {:.2} MB",
                megabytes[0], megabytes[1]
            ),
            VALUE,
        ),
        (
            format!(
                "raster sizes live          {} {:?}",
                stats.sizes.len(),
                stats.sizes
            ),
            VALUE,
        ),
    ]
}

/// `LDFontStatsOverlay.buildUI` — the report in the corner of the screen.
pub fn font_overlay(kit: &Toolkit, report: &[(String, i32)], now: Instant) -> ModularUI {
    let full = Length::Percent(100.0);
    let root = kit.element(Plain);
    root.layout().width(full).height(full).padding_all(4.0);
    let panel = kit.element(Plain);
    let layout = panel.layout();
    layout.padding_all(3.0).gap_all(1.0);
    layout.align_self(AlignItems::FlexStart);
    panel
        .style()
        .set_background(Texture::fill(0xff22_2222_u32 as i32));
    for (text, color) in report {
        panel.add_child(&report_line(kit, text, *color));
    }
    root.add_child(&panel);
    ModularUI::new(UI::new(root, Vec::new()), now)
}

fn report_line(kit: &Toolkit, text: &str, color: i32) -> UIElement {
    let line = kit.element(TextElement::label(kit));
    let style = line.style();
    style.set(P::ADAPTIVE_WIDTH, true);
    style.set(P::ADAPTIVE_HEIGHT, true);
    style.set(P::TEXT_SHADOW, false);
    style.set(P::TEXT_COLOR, StyleValue::Color(color));
    if let Some(own) = line.widget::<TextElement>() {
        own.set_text(Text::literal(text));
    }
    line
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::gui::ui::elements::fixture::Bench;
    use crate::gui::ui::rendering::FrameInput;
    use crate::gui::ui::rendering::fixture::{TestHost, boxes, drawn, outline};
    use crate::math::Size;

    #[test]
    fn layers_are_drawn_from_the_lowest_and_fill_the_screen() {
        let bench = Bench::new();
        let layer = |color: i32| {
            let full = Length::Percent(100.0);
            let root = bench.tools.element(Plain);
            root.layout().width(full).height(full);
            root.style().set_background(Texture::fill(color));
            ModularUI::new(UI::new(root, Vec::new()), Instant::now())
        };
        let mut huds = Huds::default();
        let shown = Rc::new(RefCell::new(None));
        let (first, second) = (layer(1), Rc::clone(&shown));
        let own = first.clone();
        assert!(huds.add("first", move || Some(own.clone())));
        assert!(!huds.add("first", || None));
        assert!(huds.add("second", move || second.borrow().clone()));
        let draw = |huds: &Huds| {
            drawn(&TestHost::default(), FrameInput::default(), |context| {
                huds.draw(context, &Painter::default(), Instant::now());
                assert_eq!(context.input.mouse, OUTSIDE);
            })
        };
        let list = draw(&huds);
        assert_eq!(first.screen(), Size::of(100, 100));
        let batch = list.batches().next().unwrap();
        assert_eq!(boxes(&list, batch), [[0.0, 0.0, 100.0, 100.0]]);

        shown.replace(Some(layer(2)));
        let list = draw(&huds);
        let batch = list.batches().next().unwrap();
        assert_eq!(boxes(&list, batch).len(), 2, "in one draw call");
        assert!(huds.remove("first") && !huds.remove("first"));
        assert_eq!(huds.shown().len(), 1);
    }

    #[test]
    fn the_report_points_at_what_is_odd() {
        let config = FontConfig::default();
        let stats = FontStats {
            hits: 3,
            misses: 1,
            raster_glyphs: 2,
            bytes: [1_048_576, 524_288],
            sizes: vec![9, 18],
            ..FontStats::default()
        };
        let report = font_report(&stats, &config);
        assert_eq!(report[0], ("LDLib text  [AUTO]".to_owned(), HEADING));
        assert!(report[3].0.ends_with("75.0% of 4"));
        assert!(report[6].0.ends_with("sdf 1.00 MB, raster 0.50 MB"));
        assert!(report[7].0.ends_with("2 [9, 18]"));
        assert!(report[1..].iter().all(|(_, color)| *color == VALUE));
        let nothing = font_report(&FontStats::default(), &config);
        assert_eq!(nothing[5].1, WARNING);

        let bench = Bench::new();
        let ui = font_overlay(&bench.tools, &report, Instant::now());
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            show(context, &Painter::default(), &ui, Instant::now());
        });
        let lines = outline(&list);
        assert_eq!((lines.len(), &*lines[0]), (1 + report.len(), "fill"));
    }
}
