//! `LDTextLayoutCache` — where the glyphs of a text go, and the triangles of that.
//!
//! The first is a [`TextLayout`]. It does not depend on where the text is, on its colour, or on whether it has
//! a shadow, so one is kept for a text however it is drawn. The second is [`TextLayout::meshes`], and is
//! what `Font.StringRenderOutput` does: the shadow first, a bold letter twice, a slanted one pushed aside.
//!
//! # Deviations
//!
//! - The line under a text is one, and not one for each letter. Those overlap by a unit, which shows where
//!   the colour is not opaque.
//! - A colour is as opaque as it says. Java takes one that is nearly transparent for one whose alpha was
//!   forgotten, so a text that fades out is there again in its last frame.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use glam::Vec2;

use super::atlas::{PageId, Slot};
use super::bucket::Bucket;
use super::source::GlyphMetrics;
use crate::gui::ui::rendering::batch::{Material, Mesh, VertexFormat};
use crate::utils::ColorUtils;
use crate::utils::xml::TextStyle;

/// `MAX_ENTRIES`.
const MAX_LAYOUTS: usize = 2048;
/// How much darker a shadow is.
const SHADOW: f32 = 0.25;
/// Where the lines are, from the top of the text: from, and to.
const UNDERLINE: (f32, f32) = (8.0, 9.0);
const STRIKETHROUGH: (f32, f32) = (3.5, 4.5);
/// How far a slanted glyph leans for each unit, and what at the top of the line.
const SLANT: (f32, f32) = (-0.25, 1.0);

/// `BakedGlyph` — a glyph in an atlas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakedGlyph {
    /// Where.
    pub slot: Slot,
    /// [`RawGlyph::bounds`](super::source::RawGlyph::bounds).
    pub bounds: [Vec2; 2],
}

/// `PositionedGlyph`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedGlyph {
    /// What.
    pub glyph: BakedGlyph,
    /// Where the pen is.
    pub x: f32,
    /// How far aside it is drawn again, and how far its shadow is.
    pub metrics: GlyphMetrics,
}

/// `Layout` — a text in one style, from the top of its line at its left end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayout {
    /// What there is to see.
    pub glyphs: Vec<PlacedGlyph>,
    /// How wide it is.
    pub width: f32,
    /// White, for the lines. `None` when there are none.
    pub(super) white: Option<Slot>,
}

/// Which style a text is laid out in. A colour, a link and what is said on hovering do not move it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    font: Option<String>,
    switches: [bool; 4],
    bucket: Bucket,
}

impl Key {
    fn new(text: &str, style: &TextStyle, bucket: Bucket) -> Self {
        let switches = [
            style.bold,
            style.italic,
            style.underlined,
            style.strikethrough,
        ];
        Self {
            text: text.to_owned(),
            font: style.font.clone(),
            switches: switches.map(|switch| switch == Some(true)),
            bucket,
        }
    }
}

/// `CACHE`.
#[derive(Default)]
pub(super) struct LayoutCache {
    known: HashMap<Key, (Rc<TextLayout>, u64)>,
    /// Goes up with every question, and says which layout was asked for last.
    clock: u64,
}

impl LayoutCache {
    pub fn get(&mut self, text: &str, style: &TextStyle, bucket: Bucket) -> Option<Rc<TextLayout>> {
        self.clock += 1;
        let (layout, used) = self.known.get_mut(&Key::new(text, style, bucket))?;
        *used = self.clock;
        Some(Rc::clone(layout))
    }

    pub fn put(&mut self, text: &str, style: &TextStyle, bucket: Bucket, layout: &Rc<TextLayout>) {
        if self.known.len() >= MAX_LAYOUTS {
            // Half of them at a time, so that this does not come up with every new text.
            let mut uses: Vec<u64> = self.known.values().map(|(_, used)| *used).collect();
            let (_, middle, _) = uses.select_nth_unstable(MAX_LAYOUTS / 2);
            let middle = *middle;
            self.known.retain(|_, (_, used)| *used > middle);
        }
        let entry = (Rc::clone(layout), self.clock);
        self.known.insert(Key::new(text, style, bucket), entry);
    }

    pub fn len(&self) -> usize {
        self.known.len()
    }

    /// `clearBucket`.
    pub fn forget(&mut self, bucket: Bucket) {
        self.known.retain(|key, _| key.bucket != bucket);
    }

    pub fn clear(&mut self) {
        self.known.clear();
    }
}

impl TextLayout {
    /// The pages it is drawn from.
    pub fn pages(&self) -> impl Iterator<Item = PageId> {
        let glyphs = self.glyphs.iter().map(|placed| placed.glyph.slot.page);
        glyphs.chain(self.white.map(|white| white.page))
    }

    /// `draw` — a mesh for each page. `position` is the corner up left of the text, and `color` ARGB.
    pub fn meshes(
        &self,
        style: &TextStyle,
        position: Vec2,
        color: i32,
        has_shadow: bool,
    ) -> Vec<(Material, Mesh)> {
        let color = ColorUtils::to_vec4(color);
        let dimmed = (color.truncate() * SHADOW).extend(color.w);
        let shadow = has_shadow.then_some((dimmed, true));
        let is = |switch: Option<bool>| switch == Some(true);
        let mut meshes: BTreeMap<PageId, Mesh> = BTreeMap::new();
        for (color, is_shadow) in shadow.into_iter().chain([(color, false)]) {
            let mut draw = |slot: &Slot, corners: [Vec2; 2], is_slanted: bool| {
                let mesh = meshes.entry(slot.page);
                let mesh = mesh.or_insert_with(|| Mesh::new(VertexFormat::Plain));
                quad(
                    mesh,
                    slot.uv,
                    corners,
                    position,
                    is_slanted,
                    &color.to_array(),
                );
            };
            for PlacedGlyph { glyph, x, metrics } in &self.glyphs {
                let aside = if is_shadow {
                    metrics.shadow_offset
                } else {
                    0.0
                };
                let at = Vec2::new(*x, 0.0) + aside;
                let copies = if is(style.bold) { 2 } else { 1 };
                for copy in 0..copies {
                    let at = at + Vec2::new(metrics.bold_offset * copy as f32, 0.0);
                    let corners = glyph.bounds.map(|corner| corner + at);
                    draw(&glyph.slot, corners, is(style.italic));
                }
            }
            let lines = [
                (style.underlined, UNDERLINE),
                (style.strikethrough, STRIKETHROUGH),
            ];
            let Some(white) = &self.white else {
                continue;
            };
            for (_, (top, bottom)) in lines.into_iter().filter(|(line, _)| is(*line)) {
                let aside = Vec2::splat(if is_shadow { 1.0 } else { 0.0 });
                let corners = [Vec2::new(-1.0, top), Vec2::new(self.width, bottom)];
                draw(white, corners.map(|corner| corner + aside), false);
            }
        }
        let materials = meshes.into_iter().map(|(page, mesh)| {
            let material = Material::Glyphs {
                page: page.name(),
                is_field: page.bucket == Bucket::Field,
            };
            (material, mesh)
        });
        materials.collect()
    }
}

/// `BakedGlyph.render` — a quad, `corners` from `position` on. The top of a slanted one goes right.
fn quad(
    mesh: &mut Mesh,
    [uv_from, uv_to]: [Vec2; 2],
    [from, to]: [Vec2; 2],
    position: Vec2,
    is_slanted: bool,
    color: &[f32],
) {
    let lean = |y: f32| {
        if is_slanted {
            SLANT.0 * y + SLANT.1
        } else {
            0.0
        }
    };
    let corners = [
        (Vec2::new(from.x, to.y), Vec2::new(uv_from.x, uv_to.y)),
        (to, uv_to),
        (Vec2::new(to.x, from.y), Vec2::new(uv_to.x, uv_from.y)),
        (from, uv_from),
    ];
    let [a, b, c, d] = corners.map(|(corner, uv)| {
        let corner = corner + Vec2::new(lean(corner.y), 0.0);
        mesh.vertex(position + corner, uv, color)
    });
    mesh.triangle([a, b, c]);
    mesh.triangle([c, d, a]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(index: usize) -> Slot {
        Slot {
            page: PageId {
                bucket: Bucket::Raster(9),
                index,
            },
            uv: [Vec2::ZERO, Vec2::ONE],
        }
    }

    fn glyph(index: usize, x: f32) -> PlacedGlyph {
        PlacedGlyph {
            glyph: BakedGlyph {
                slot: slot(index),
                bounds: [Vec2::ZERO, Vec2::new(4.0, 8.0)],
            },
            x,
            metrics: GlyphMetrics::new(5.0),
        }
    }

    fn on(style: impl Fn(&mut TextStyle)) -> TextStyle {
        let mut own = TextStyle::default();
        style(&mut own);
        own
    }

    #[test]
    fn a_text_is_a_mesh_for_each_page_it_is_on() {
        let layout = TextLayout {
            glyphs: vec![glyph(0, 0.0), glyph(1, 5.0), glyph(0, 10.0)],
            width: 15.0,
            white: Some(slot(0)),
        };
        let draw = |style: &TextStyle, has_shadow| {
            layout.meshes(style, Vec2::new(100.0, 50.0), -1, has_shadow)
        };
        let counts = |meshes: &[(Material, Mesh)]| {
            let counts = meshes.iter().map(|(_, mesh)| mesh.vertex_count() / 4);
            counts.collect::<Vec<_>>()
        };
        let plain = draw(&TextStyle::default(), false);
        assert_eq!(counts(&plain), [2, 1]);
        let page = "ldlib2:font/raster/9/1".to_owned();
        let is_field = false;
        assert_eq!(plain[1].0, Material::Glyphs { page, is_field });
        let bounds = (Vec2::new(105.0, 50.0), Vec2::new(109.0, 58.0));
        assert_eq!(plain[1].1.bounds(), bounds);

        // Down and right, and under the text.
        let shadowed = draw(&TextStyle::default(), true);
        assert_eq!(counts(&shadowed), [4, 2]);
        assert_eq!(shadowed[1].1.bounds(), (bounds.0, bounds.1 + 1.0));
        let bold = draw(&on(|style| style.bold = Some(true)), false);
        assert_eq!(counts(&bold), [4, 2]);
        assert_eq!(bold[1].1.bounds().1.x, 110.0);
        let slanted = draw(&on(|style| style.italic = Some(true)), false);
        assert_eq!(
            slanted[1].1.bounds(),
            (Vec2::new(104.0, 50.0), Vec2::new(110.0, 58.0))
        );

        let lined = on(|style| {
            style.underlined = Some(true);
            style.strikethrough = Some(true);
        });
        let lined = draw(&lined, false);
        assert_eq!(counts(&lined), [4, 1]);
        assert_eq!(lined[0].1.bounds().0.x, 99.0);
        assert_eq!(lined[0].1.bounds().1, Vec2::new(115.0, 59.0));
        assert!(
            TextLayout::default()
                .meshes(&lined_style(), Vec2::ZERO, -1, true)
                .is_empty()
        );
    }

    fn lined_style() -> TextStyle {
        on(|style| style.underlined = Some(true))
    }

    #[test]
    fn a_layout_is_kept_for_a_text_and_not_for_its_colour() {
        let mut cache = LayoutCache::default();
        let layout = Rc::new(TextLayout::default());
        let plain = TextStyle::default();
        cache.put("a", &plain, Bucket::Field, &layout);
        let red = on(|style| style.color = Some(0xff_0000));
        assert!(cache.get("a", &red, Bucket::Field).is_some());
        for (text, style, bucket) in [
            ("b", &plain, Bucket::Field),
            ("a", &lined_style(), Bucket::Field),
            (
                "a",
                &on(|style| style.font = Some("b".into())),
                Bucket::Field,
            ),
            ("a", &plain, Bucket::Raster(9)),
        ] {
            assert!(cache.get(text, style, bucket).is_none());
            cache.put(text, style, bucket, &layout);
        }
        cache.forget(Bucket::Raster(9));
        assert_eq!(cache.len(), 4);
    }

    #[test]
    fn the_layouts_that_were_not_asked_for_go_first() {
        let mut cache = LayoutCache::default();
        let (layout, style) = (Rc::default(), TextStyle::default());
        for index in 0..MAX_LAYOUTS {
            assert!(cache.get("0", &style, Bucket::Field).is_some() || index == 0);
            cache.put(&index.to_string(), &style, Bucket::Field, &layout);
        }
        assert_eq!(cache.len(), MAX_LAYOUTS);
        cache.put("new", &style, Bucket::Field, &layout);
        assert!(cache.len() <= MAX_LAYOUTS / 2 + 1, "{}", cache.len());
        for (text, is_there) in [("0", true), ("new", true), ("2047", true), ("1", false)] {
            let known = cache.get(text, &style, Bucket::Field);
            assert_eq!(known.is_some(), is_there, "{text}");
        }
    }
}
