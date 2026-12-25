//! `client.font` — text that is sharp at any size, from the game's own fonts.
//!
//! # A font is a width function, and the triangles that go with it
//!
//! `gui/ui/elements` asks a caller how wide a text is, and that is all laying out a UI takes. A font answers
//! it, and one question more: what a line looks like. So [`Fonts`] is what stands behind both
//! [`Game::text_width`](crate::gui::ui::elements::Game::text_width) and
//! [`GuiHost::glyphs`](crate::gui::ui::rendering::GuiHost::glyphs). The second gives triangles, which go
//! through the same batcher as everything else, and there is no other way for text to the screen.
//!
//! Both answers are in the units of the game's own font, and widths are read from the same files by the same
//! rules. So a UI that was measured by the game may be drawn by this, and the other way round.
//!
//! # How it is split
//!
//! | File | Java |
//! |---|---|
//! | [`field`] | `glyph.DistanceTransform` |
//! | [`source`] | `glyph`: where glyphs come from, and what of that the host opens |
//! | [`atlas`] | `LDGlyphAtlas`, `SkylinePacker` |
//! | [`bucket`] | `GlyphBucket` |
//! | [`layout`] | `LDTextLayoutCache` |
//! | here | `LDFontManager`, `LDFontSet`, `LDFontStats` |
//!
//! `LDFontStatsOverlay` is [`font_overlay`](super::hud::font_overlay).
//!
//! # The rasteriser
//!
//! Is not here. Java has FreeType, through the game. What a glyph *is* once it has pixels, and where it goes,
//! is maths and is here. The pixels are asked for: see [`source`].
//!
//! # What was dropped
//!
//! - The see-through and the polygon-offset kind of each render type, for text in the world.
//! - `refreshVanillaFontOptions`. [`Fonts::update`] is told the options with everything else.
//! - Characters whose width makes no sense count as missing in one of Java's two ways to ask. Here there is
//!   one.
//!
//! # Deviations
//!
//! - A file that is not a font is named by [`Fonts::update`] and passed over, all of it. In Java what comes
//!   before the mistake is used.

pub mod atlas;
pub mod bucket;
pub mod field;
pub mod layout;
pub mod source;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::mem;
use std::rc::Rc;
use std::time::Instant;

use glam::{Mat4, Vec2};
use serde_json::Value;

use self::atlas::{AtlasUpload, GlyphAtlas, PageId, Slot};
use self::bucket::{Bucket, Buckets};
use self::layout::{BakedGlyph, LayoutCache, PlacedGlyph, TextLayout};
use self::source::{
    FontHost, FontOptions, GlyphMetrics, GlyphSource, HexSource, OutlineOptions, OutlineSource,
    RawGlyph, SheetSource, SpaceSource, missing,
};
use super::config::{FontConfig, FontRenderMode};
use crate::gui::ui::rendering::TextDraw;
use crate::gui::ui::rendering::batch::{Material, Mesh};
use crate::utils::Rng;
use crate::utils::xml::TextStyle;

/// `Style.DEFAULT_FONT`.
pub const DEFAULT_FONT: &str = "minecraft:default";
/// `UNIFONT` — the font that has everything. It is at the end of every other.
pub const UNIFONT: &str = "minecraft:include/unifont";

/// `rasterPageSize` — large enough for many glyphs of a size, and no larger.
fn page_size(bucket: Bucket, config: &FontConfig) -> usize {
    match bucket {
        Bucket::Field => config.font_atlas_size,
        Bucket::Raster(..=16) => 256,
        Bucket::Raster(..=32) => 512,
        Bucket::Raster(_) => config.font_atlas_size.min(1024),
    }
}

/// `ProviderEntry` — one entry of a font file.
struct Provider {
    definition: Definition,
    /// `FontOption.Filter` — which options have to be on, and which off.
    is_uniform: Option<bool>,
    is_japanese: Option<bool>,
}

/// `GlyphProviderDefinition`.
enum Definition {
    /// `ProviderReferenceDefinition` — all of another font.
    Reference(String),
    /// Something of its own. One that is in several fonts is opened once, and found by this.
    Source(Value),
}

impl Provider {
    fn parse(entry: &Value) -> Option<Self> {
        let filter = |name: &str| entry["filter"][name].as_bool();
        let text = |name: &str| entry[name].as_str().map(str::to_owned);
        let definition = match entry["type"].as_str()? {
            "reference" => Definition::Reference(text("id")?),
            "bitmap" => {
                text("file")?;
                entry["chars"].as_array()?;
                // It would be further up than it is high.
                let ascent = entry["ascent"].as_f64()?;
                if ascent > entry["height"].as_f64().unwrap_or(8.0) {
                    return None;
                }
                Definition::Source(entry.clone())
            }
            "ttf" => {
                text("file")?;
                Definition::Source(entry.clone())
            }
            "unihex" => {
                text("hex_file")?;
                Definition::Source(entry.clone())
            }
            "space" => {
                entry["advances"].as_object()?;
                Definition::Source(entry.clone())
            }
            _ => return None,
        };
        Some(Self {
            definition,
            is_uniform: filter("uniform"),
            is_japanese: filter("jp"),
        })
    }

    /// `Filter.apply`.
    fn is_for(&self, options: FontOptions) -> bool {
        self.is_uniform.is_none_or(|own| own == options.is_uniform)
            && self
                .is_japanese
                .is_none_or(|own| own == options.is_japanese)
    }
}

/// `file.withPrefix(folder)` — `minecraft:textures/font/ascii.png` for `minecraft:font/ascii.png`.
fn in_folder(location: &str, folder: &str) -> String {
    let (namespace, path) = location.split_once(':').unwrap_or(("minecraft", location));
    format!("{namespace}:{folder}/{path}")
}

/// `sourceFor` — `None` when what it is about is not there.
fn open(entry: &Value, em: u32, host: &dyn FontHost) -> Option<Rc<dyn GlyphSource>> {
    let number = |name: &str| entry[name].as_f64().map(|number| number as f32);
    let file = |name: &str| entry[name].as_str().unwrap_or_default();
    Some(match entry["type"].as_str()? {
        "bitmap" => {
            let sheet = host.sheet(&in_folder(file("file"), "textures"))?;
            let rows = entry["chars"].as_array()?.iter();
            let rows: Vec<_> = rows
                .filter_map(|row| row.as_str().map(str::to_owned))
                .collect();
            let height = number("height").unwrap_or(8.0);
            Rc::new(SheetSource::new(sheet, &rows, height, number("ascent")?)?)
        }
        "ttf" => {
            let face = host.face(&in_folder(file("file"), "font"))?;
            let shift = |axis: usize| entry["shift"][axis].as_f64().unwrap_or(0.0) as f32;
            let skip = match &entry["skip"] {
                Value::Array(parts) => parts.iter().filter_map(Value::as_str).collect(),
                skip => skip.as_str().unwrap_or_default().to_owned(),
            };
            let options = OutlineOptions {
                size: number("size").unwrap_or(11.0),
                shift: Vec2::new(shift(0), shift(1)),
                skip,
            };
            Rc::new(OutlineSource::new(face, options, em)?)
        }
        "unihex" => {
            let location = file("hex_file");
            let location = match location.contains(':') {
                true => location.to_owned(),
                false => format!("minecraft:{location}"),
            };
            let files = host.hex(&location)?;
            Rc::new(HexSource::new(&files, &entry["size_overrides"]))
        }
        _ => Rc::new(SpaceSource::new(&entry["advances"])),
    })
}

/// `LDFontSet` — a font, as the sources of it and what was made of them.
#[derive(Default)]
struct FontSet {
    sources: Vec<Rc<dyn GlyphSource>>,
    metrics: HashMap<char, Option<GlyphMetrics>>,
    /// `None` for what there is nothing to see of.
    baked: HashMap<(char, Bucket), Option<BakedGlyph>>,
    /// `glyphsByWidth` — the characters that were drawn, by how wide they are. Obfuscated text is made of
    /// them.
    by_width: BTreeMap<i32, Vec<char>>,
}

impl FontSet {
    /// `getGlyphInfo`.
    fn metrics(&mut self, character: char) -> GlyphMetrics {
        let sources = &self.sources;
        let find = || sources.iter().find_map(|source| source.metrics(character));
        let known = self.metrics.entry(character).or_insert_with(find);
        known.unwrap_or_else(|| missing().metrics)
    }

    /// `resolve` — the glyph, and which atlas is for it. A source that cannot draw it at that size exactly
    /// has it in its field.
    fn find(&self, character: char, bucket: Bucket, is_exact: bool) -> Option<(RawGlyph, Bucket)> {
        self.sources.iter().find_map(|source| {
            let raster = match bucket {
                Bucket::Field => None,
                Bucket::Raster(_) => source.raster(character, bucket.oversample(), is_exact),
            };
            let raster = raster.map(|glyph| (glyph, bucket));
            raster.or_else(|| Some((source.glyph(character)?, Bucket::Field)))
        })
    }

    fn widest(metrics: GlyphMetrics) -> i32 {
        metrics.advance.ceil() as i32
    }
}

/// `LDFontStats.Snapshot` — what drawing text took since the last [`Fonts::take_stats`], and what there is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontStats {
    /// `textDraws`.
    pub draws: usize,
    /// `renderTypes` — the images it was drawn from. Text that is not mixed with anything else takes as many
    /// draw calls.
    pub pages: BTreeSet<PageId>,
    /// `cacheHits`.
    pub hits: usize,
    /// `cacheMisses`.
    pub misses: usize,
    /// `cachedLayouts`.
    pub layouts: usize,
    /// `bakedGlyphs` — made for the field, since the fonts were read.
    pub field_glyphs: usize,
    /// `bakedRasterGlyphs` — made for one size.
    pub raster_glyphs: usize,
    /// `atlasBytes` — of the field, and of all the others.
    pub bytes: [usize; 2],
    /// `rasterSizeCount` — the sizes there are glyphs of.
    pub sizes: Vec<u32>,
}

/// `LDFontManager` — all fonts, and the atlases they are in. See [the module](self).
#[derive(Default)]
pub struct Fonts {
    definitions: BTreeMap<String, Vec<Provider>>,
    config: FontConfig,
    options: FontOptions,
    sources: HashMap<String, Option<Rc<dyn GlyphSource>>>,
    sets: HashMap<String, FontSet>,
    atlases: BTreeMap<Bucket, GlyphAtlas>,
    buckets: Buckets,
    layouts: LayoutCache,
    dropped: Vec<PageId>,
    missing: Option<BakedGlyph>,
    stats: FontStats,
}

impl Fonts {
    /// `onResourceManagerReload` — reads the font files again, and forgets every glyph. Returns the fonts one
    /// of whose files is none.
    pub fn reload(&mut self, host: &dyn FontHost) -> Vec<String> {
        self.definitions.clear();
        let mut broken = Vec::new();
        for (id, file) in host.definitions() {
            let entries = file["providers"].as_array();
            let read = entries.and_then(|all| all.iter().map(Provider::parse).collect());
            let read: Option<Vec<_>> = read;
            match read {
                Some(read) => self.definitions.entry(id).or_default().extend(read),
                None => broken.push(id),
            }
        }
        self.invalidate();
        broken
    }

    /// `onConfigReloaded`, `refreshVanillaFontOptions` and `evictStaleRasterSizes` — once in every tick, and
    /// between two frames, for images may go. Makes the fonts anew when something was set about them.
    pub fn update(&mut self, config: &FontConfig, host: &dyn FontHost, now: Instant) {
        let options = host.options();
        if self.config != *config || self.options != options {
            (self.config, self.options) = (config.clone(), options);
            self.invalidate();
            return;
        }
        for bucket in self.buckets.take_stale(config.evict_after(), now) {
            self.drop_atlas(bucket);
            self.layouts.forget(bucket);
            for set in self.sets.values_mut() {
                set.baked.retain(|(_, own), _| *own != bucket);
            }
        }
    }

    /// `invalidate`.
    fn invalidate(&mut self) {
        for bucket in self.atlases.keys().copied().collect::<Vec<_>>() {
            self.drop_atlas(bucket);
        }
        self.layouts.clear();
        self.sets.clear();
        self.sources.clear();
        self.buckets.clear();
        self.missing = None;
        self.stats = FontStats::default();
    }

    fn drop_atlas(&mut self, bucket: Bucket) {
        let pages = self
            .atlases
            .remove(&bucket)
            .map_or(0, |atlas| atlas.page_count());
        let gone = (0..pages).map(|index| PageId { bucket, index });
        self.dropped.extend(gone);
    }

    /// The images there are no more, for the host to let go of, before it looks at
    /// [`Self::take_uploads`]: there may be another of the same name.
    pub fn take_dropped(&mut self) -> Vec<PageId> {
        mem::take(&mut self.dropped)
    }

    /// What has to be in the images before the frame that was built is drawn.
    pub fn take_uploads(&mut self) -> Vec<AtlasUpload> {
        let atlases = self.atlases.values_mut();
        atlases.flat_map(GlyphAtlas::take_uploads).collect()
    }

    /// `endFrame` and `last`.
    pub fn take_stats(&mut self) -> FontStats {
        let bytes = |is_field: bool| {
            let atlases = self.atlases.iter();
            let own = atlases.filter(|(bucket, _)| (**bucket == Bucket::Field) == is_field);
            own.map(|(_, atlas)| atlas.byte_size()).sum()
        };
        let next = FontStats {
            field_glyphs: self.stats.field_glyphs,
            raster_glyphs: self.stats.raster_glyphs,
            ..FontStats::default()
        };
        FontStats {
            layouts: self.layouts.len(),
            bytes: [bytes(true), bytes(false)],
            sizes: self.buckets.sizes().collect(),
            ..mem::replace(&mut self.stats, next)
        }
    }

    // ---- fonts ----

    /// `buildFontSet`.
    fn open_set(&mut self, id: &str, host: &dyn FontHost) {
        if self.sets.contains_key(id) {
            return;
        }
        let mut entries = Vec::new();
        self.collect(id, &mut HashSet::new(), &mut entries);
        self.collect(UNIFONT, &mut HashSet::new(), &mut entries);
        let entries: Vec<Value> = entries.into_iter().cloned().collect();
        let mut sources: Vec<Rc<dyn GlyphSource>> = Vec::new();
        for entry in entries {
            let known = self.sources.entry(entry.to_string());
            let source = known.or_insert_with(|| open(&entry, self.config.sdf_em_size, host));
            if let Some(source) = source
                && !sources.iter().any(|other| Rc::ptr_eq(other, source))
            {
                sources.push(Rc::clone(source));
            }
        }
        let set = FontSet {
            sources,
            ..FontSet::default()
        };
        self.sets.insert(id.to_owned(), set);
    }

    /// `collect` — the entries of a font, and of those it refers to in their place. One that is in itself is
    /// not gone into again.
    fn collect<'a>(&'a self, id: &'a str, open: &mut HashSet<&'a str>, all: &mut Vec<&'a Value>) {
        if !open.insert(id) {
            return;
        }
        let entries = self.definitions.get(id).into_iter().flatten();
        for entry in entries.filter(|entry| entry.is_for(self.options)) {
            match &entry.definition {
                Definition::Reference(other) => self.collect(other, open, all),
                Definition::Source(source) => all.push(source),
            }
        }
        open.remove(id);
    }

    /// `containsKey` — whether there is a file for a font.
    pub fn has_font(&self, id: &str) -> bool {
        self.definitions.contains_key(id)
    }

    /// `Font.width` — how wide a text is. A character no font has is as wide as the box that stands for it.
    pub fn text_width(&mut self, text: &str, style: &TextStyle, host: &dyn FontHost) -> f32 {
        let font = style.font.as_deref().unwrap_or(DEFAULT_FONT);
        self.open_set(font, host);
        let is_bold = style.bold == Some(true);
        let Some(set) = self.sets.get_mut(font) else {
            return 0.0;
        };
        let widths = text.chars().map(|character| {
            let metrics = set.metrics(character);
            metrics.advance + if is_bold { metrics.bold_offset } else { 0.0 }
        });
        widths.sum()
    }

    // ---- drawing ----

    /// `LDLibFonts.drawText` — see [`GuiHost::glyphs`](crate::gui::ui::rendering::GuiHost::glyphs). `None`
    /// when the game is to draw text itself. `rng` is for obfuscated text, which is another in every frame.
    pub fn draw(
        &mut self,
        line: &TextDraw<'_>,
        now: Instant,
        host: &dyn FontHost,
        rng: &mut Rng,
    ) -> Option<Vec<(Material, Mesh)>> {
        if self.config.font_render_mode == FontRenderMode::Vanilla {
            return None;
        }
        let bucket = self.select(&line.pose, line.gui_scale, now);
        let layout = self.layout(line.text, line.style, bucket, host, rng);
        self.stats.draws += 1;
        self.stats.pages.extend(layout.pages());
        Some(layout.meshes(line.style, line.position, line.color, line.has_shadow))
    }

    fn select(&mut self, pose: &Mat4, gui_scale: f32, now: Instant) -> Bucket {
        self.buckets.select(pose, gui_scale, &self.config, now)
    }

    /// `LDTextLayoutCache.layout`.
    fn layout(
        &mut self,
        text: &str,
        style: &TextStyle,
        bucket: Bucket,
        host: &dyn FontHost,
        rng: &mut Rng,
    ) -> Rc<TextLayout> {
        let is_kept = self.config.text_layout_cache && style.obfuscated != Some(true);
        if let Some(layout) = is_kept
            .then(|| self.layouts.get(text, style, bucket))
            .flatten()
        {
            self.stats.hits += 1;
            return layout;
        }
        self.stats.misses += 1;
        let layout = Rc::new(self.lay_out(text, style, bucket, host, rng));
        if is_kept {
            self.layouts.put(text, style, bucket, &layout);
        }
        layout
    }

    /// `build`.
    fn lay_out(
        &mut self,
        text: &str,
        style: &TextStyle,
        bucket: Bucket,
        host: &dyn FontHost,
        rng: &mut Rng,
    ) -> TextLayout {
        let font = style.font.as_deref().unwrap_or(DEFAULT_FONT);
        self.open_set(font, host);
        // Out of the map while the atlases are written to.
        let Some(mut set) = self.sets.remove(font) else {
            return TextLayout::default();
        };
        let is = |switch: Option<bool>| switch == Some(true);
        let mut layout = TextLayout::default();
        for character in text.chars() {
            let metrics = set.metrics(character);
            let shown = if is(style.obfuscated) && character != ' ' {
                let alike = set.by_width.get(&FontSet::widest(metrics));
                alike.map_or(character, |all| all[rng.next_usize_below(all.len())])
            } else {
                character
            };
            if let Some(glyph) = self.bake(&mut set, shown, bucket) {
                layout.glyphs.push(PlacedGlyph {
                    glyph,
                    x: layout.width,
                    metrics,
                });
            }
            layout.width += metrics.advance;
            if is(style.bold) {
                layout.width += metrics.bold_offset;
            }
        }
        self.sets.insert(font.to_owned(), set);
        if layout.width > 0.0 && (is(style.underlined) || is(style.strikethrough)) {
            layout.white = self.white(bucket);
        }
        layout
    }

    fn atlas(&mut self, bucket: Bucket) -> &mut GlyphAtlas {
        let make = || GlyphAtlas::new(bucket, page_size(bucket, &self.config));
        self.atlases.entry(bucket).or_insert_with(make)
    }

    /// `whiteGlyph`.
    fn white(&mut self, bucket: Bucket) -> Option<Slot> {
        self.atlas(bucket).white()
    }

    /// `getGlyph` — `None` when there is nothing to see.
    fn bake(&mut self, set: &mut FontSet, character: char, bucket: Bucket) -> Option<BakedGlyph> {
        if let Some(known) = set.baked.get(&(character, bucket)) {
            return *known;
        }
        let is_exact = self.config.font_render_mode == FontRenderMode::Auto;
        let baked = match set.find(character, bucket, is_exact) {
            Some((RawGlyph { pixels: None, .. }, _)) => None,
            Some((glyph, own)) => {
                let baked = self.write(glyph, own).or_else(|| {
                    // Larger than a page. The one in the field is not, unless the config is absurd.
                    let (glyph, _) = set.find(character, Bucket::Field, false)?;
                    self.write(glyph, Bucket::Field)
                });
                if baked.is_some() {
                    let width = FontSet::widest(set.metrics(character));
                    let alike = set.by_width.entry(width).or_default();
                    if !alike.contains(&character) {
                        alike.push(character);
                    }
                }
                baked.or_else(|| self.missing())
            }
            None => self.missing(),
        };
        set.baked.insert((character, bucket), baked);
        baked
    }

    /// `missingGlyph`.
    fn missing(&mut self) -> Option<BakedGlyph> {
        if self.missing.is_none() {
            self.missing = self.write(missing(), Bucket::Field);
        }
        self.missing
    }

    fn write(&mut self, glyph: RawGlyph, bucket: Bucket) -> Option<BakedGlyph> {
        let slot = self.atlas(bucket).add(glyph.pixels?)?;
        match bucket {
            Bucket::Field => self.stats.field_glyphs += 1,
            Bucket::Raster(_) => self.stats.raster_glyphs += 1,
        }
        Some(BakedGlyph {
            slot,
            bounds: glyph.bounds,
        })
    }
}

/// Fonts to try things with.
#[cfg(test)]
pub(crate) mod fixture {
    use serde_json::json;

    use super::field::Bitmap;
    use super::*;

    /// Has a sheet with `a`, `b` and `I`, eight by eight: the first two are six wide, and the last one.
    #[derive(Clone, Default)]
    pub struct TestFonts {
        pub files: Vec<(String, Value)>,
        pub options: FontOptions,
    }

    impl TestFonts {
        /// The default font of [`Self::sheet`], and spaces.
        pub fn standard() -> Self {
            Self {
                files: vec![(
                    DEFAULT_FONT.to_owned(),
                    json!({ "providers": [
                        { "type": "space", "advances": { " ": 4 } },
                        { "type": "bitmap", "file": "test:font/a.png", "ascent": 7, "chars": ["abI"] },
                    ] }),
                )],
                options: FontOptions::default(),
            }
        }
    }

    impl FontHost for TestFonts {
        fn sheet(&self, location: &str) -> Option<Bitmap> {
            (location == "test:textures/font/a.png").then(|| {
                Bitmap::from_fn(24, 8, |x, y| {
                    let is_set = y < 7 && if x < 16 { x % 8 < 5 } else { x == 16 };
                    if is_set { 255 } else { 0 }
                })
            })
        }

        fn hex(&self, location: &str) -> Option<Vec<String>> {
            let line = format!("00E9:{}", "FF".repeat(16));
            (location == "test:font/unifont.zip").then(|| vec![line])
        }

        fn definitions(&self) -> Vec<(String, Value)> {
            self.files.clone()
        }

        fn options(&self) -> FontOptions {
            self.options
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use glam::Vec3;
    use serde_json::json;

    use super::fixture::TestFonts;
    use super::*;

    fn fonts(host: &TestFonts) -> Fonts {
        let mut fonts = Fonts::default();
        assert_eq!(fonts.reload(host), [""; 0]);
        fonts
    }

    fn line(text: &str, scale: f32) -> TextDraw<'_> {
        static PLAIN: TextStyle = TextStyle {
            color: None,
            bold: None,
            italic: None,
            underlined: None,
            strikethrough: None,
            obfuscated: None,
            font: None,
            hover_info: None,
            click_url: None,
        };
        TextDraw {
            text,
            style: &PLAIN,
            position: Vec2::ZERO,
            color: -1,
            has_shadow: false,
            pose: Mat4::from_scale(Vec3::splat(scale)),
            gui_scale: 1.0,
        }
    }

    /// How many glyphs each material has.
    fn drawn(fonts: &mut Fonts, line: &TextDraw<'_>, host: &TestFonts) -> Vec<(String, usize)> {
        let mut rng = Rng::from_seed(1);
        let meshes = fonts.draw(line, Instant::now(), host, &mut rng);
        let name = |(material, mesh): (Material, Mesh)| match material {
            Material::Glyphs { page, is_field } => {
                assert_eq!(is_field, page.contains("sdf"));
                (page, mesh.vertex_count() / 4)
            }
            other => panic!("{other:?}"),
        };
        meshes.unwrap().into_iter().map(name).collect()
    }

    #[test]
    fn a_text_is_as_wide_as_its_glyphs() {
        let host = TestFonts::standard();
        let mut fonts = fonts(&host);
        let mut width = |text: &str, style: &TextStyle| fonts.text_width(text, style, &host);
        let plain = TextStyle::default();
        assert_eq!(width("", &plain), 0.0);
        assert_eq!(width("ab I", &plain), 6.0 + 6.0 + 4.0 + 2.0);
        assert_eq!(width("é", &plain), 6.0, "the box for what is missing");
        let bold = TextStyle {
            bold: Some(true),
            ..TextStyle::default()
        };
        assert_eq!(width("ab", &bold), 14.0);
        let other = TextStyle {
            font: Some("test:gone".to_owned()),
            ..TextStyle::default()
        };
        assert_eq!(width("ab", &other), 12.0, "all of it is missing");
    }

    #[test]
    fn a_font_without_anything_in_it_draws_boxes_and_nothing_draws_nothing() {
        for file in [json!({ "providers": [] }), json!({}), json!(null)] {
            let host = TestFonts {
                files: vec![(DEFAULT_FONT.to_owned(), file.clone())],
                ..TestFonts::default()
            };
            let mut fonts = Fonts::default();
            let is_font = file["providers"].is_array();
            assert_eq!(fonts.reload(&host).len(), usize::from(!is_font));
            assert_eq!(fonts.text_width("ab", &TextStyle::default(), &host), 12.0);
            // The box is in the field, whatever the size.
            let boxes = drawn(&mut fonts, &line("ab", 2.0), &host);
            assert_eq!(boxes, [("ldlib2:font/sdf/0".to_owned(), 2)]);
            assert_eq!(drawn(&mut fonts, &line("", 1.0), &host), []);
            assert_eq!(fonts.take_stats().field_glyphs, 1);
        }
        let mut fonts = Fonts::default();
        assert_eq!(fonts.text_width("a", &TextStyle::default(), &()), 6.0);
        assert_eq!(
            (fonts.take_uploads(), fonts.take_dropped()),
            (vec![], vec![])
        );
    }

    #[test]
    fn a_glyph_is_written_once_for_each_size_it_is_drawn_in() {
        let host = TestFonts::standard();
        let mut fonts = fonts(&host);
        let raster = |size: u32| format!("ldlib2:font/raster/{size}/0");
        assert_eq!(
            drawn(&mut fonts, &line("a ba", 2.0), &host),
            [(raster(18), 3)]
        );
        let uploads = fonts.take_uploads();
        assert_eq!(uploads.len(), 3, "the white block, and two letters");
        assert!(uploads.iter().all(|upload| upload.page_size == 512));
        assert_eq!(
            drawn(&mut fonts, &line("ab", 2.0), &host),
            [(raster(18), 2)]
        );
        assert_eq!(fonts.take_uploads(), []);
        drawn(&mut fonts, &line("a", 3.0), &host);
        assert_eq!(fonts.take_uploads().len(), 2);

        // One and a half pixels for a pixel are none.
        let field = "ldlib2:font/sdf/0".to_owned();
        assert_eq!(
            drawn(&mut fonts, &line("a", 4.0 / 3.0), &host),
            [(field, 1)]
        );
        let stats = fonts.take_stats();
        assert_eq!((stats.field_glyphs, stats.raster_glyphs), (1, 3));
        assert_eq!((stats.draws, stats.pages.len(), stats.misses), (4, 3, 4));
        assert_eq!(stats.bytes, [1024 * 1024, 2 * 512 * 512]);
        assert_eq!(stats.sizes, [12, 18, 27]);
        assert_eq!(fonts.take_stats().draws, 0);
    }

    #[test]
    fn a_layout_is_worked_out_once() {
        let host = TestFonts::standard();
        let mut fonts = fonts(&host);
        for color in [-1, 0x7fff_0000] {
            let line = TextDraw {
                color,
                ..line("ab", 1.0)
            };
            drawn(&mut fonts, &line, &host);
        }
        let stats = fonts.take_stats();
        assert_eq!((stats.hits, stats.misses, stats.layouts), (1, 1, 1));
        let config = FontConfig {
            text_layout_cache: false,
            ..FontConfig::default()
        };
        fonts.update(&config, &host, Instant::now());
        drawn(&mut fonts, &line("ab", 1.0), &host);
        drawn(&mut fonts, &line("ab", 1.0), &host);
        assert_eq!(fonts.take_stats().misses, 2);
    }

    #[test]
    fn what_a_font_does_not_have_is_in_unifont_at_its_end() {
        let mut host = TestFonts::standard();
        let unifont = json!({ "type": "unihex", "hex_file": "test:font/unifont.zip" });
        host.files.extend([
            (UNIFONT.to_owned(), json!({ "providers": [unifont] })),
            (
                "test:more".to_owned(),
                json!({ "providers": [
                    { "type": "reference", "id": "test:more" },
                    { "type": "reference", "id": DEFAULT_FONT, "filter": { "uniform": false } },
                    { "type": "space", "advances": { "x": 9 }, "filter": { "jp": true } },
                    { "type": "bitmap", "file": "test:font/gone.png", "ascent": 7, "chars": ["z"] },
                ] }),
            ),
        ]);
        let mut fonts = fonts(&host);
        let style = TextStyle {
            font: Some("test:more".to_owned()),
            ..TextStyle::default()
        };
        assert!(fonts.has_font("test:more") && !fonts.has_font("test:less"));
        let mut widths = |host: &TestFonts| {
            fonts.update(&FontConfig::default(), host, Instant::now());
            ["é", "I", "x", "z"].map(|text| fonts.text_width(text, &style, host))
        };
        assert_eq!(widths(&host), [5.0, 2.0, 6.0, 6.0]);
        host.options = FontOptions {
            is_uniform: true,
            is_japanese: true,
        };
        assert_eq!(widths(&host), [5.0, 6.0, 9.0, 6.0]);
    }

    #[test]
    fn a_file_that_is_no_font_does_not_cost_the_others() {
        let mut host = TestFonts::standard();
        for entry in [
            json!({ "type": "comic" }),
            json!({ "type": "bitmap", "file": "a", "ascent": 9, "chars": ["a"] }),
            json!({ "type": "bitmap", "ascent": 7, "chars": ["a"] }),
            json!(7),
        ] {
            let file = json!({ "providers": [{ "type": "space", "advances": {} }, entry] });
            host.files.insert(0, ("test:broken".to_owned(), file));
        }
        let mut fonts = Fonts::default();
        assert_eq!(fonts.reload(&host), ["test:broken"; 4]);
        assert_eq!(fonts.text_width("I", &TextStyle::default(), &host), 2.0);
    }

    #[test]
    fn a_size_that_is_not_drawn_in_goes_and_a_change_costs_everything() {
        let host = TestFonts::standard();
        let mut fonts = fonts(&host);
        let config = FontConfig::default();
        drawn(&mut fonts, &line("a", 2.0), &host);
        drawn(&mut fonts, &line("a", 1.4), &host);
        fonts.take_uploads();
        fonts.update(&config, &host, Instant::now());
        assert_eq!(fonts.take_dropped(), []);
        fonts.update(&config, &host, Instant::now() + Duration::from_secs(60));
        let names = |fonts: &mut Fonts| {
            let dropped = fonts.take_dropped().into_iter();
            dropped.map(|page| page.name()).collect::<Vec<_>>()
        };
        assert_eq!(names(&mut fonts), ["ldlib2:font/raster/18/0"]);
        drawn(&mut fonts, &line("a", 2.0), &host);
        assert_eq!(fonts.take_uploads().len(), 2, "it is made again");

        let vanilla = FontConfig {
            font_render_mode: FontRenderMode::Vanilla,
            ..config
        };
        fonts.update(&vanilla, &host, Instant::now());
        assert_eq!(
            names(&mut fonts),
            ["ldlib2:font/sdf/0", "ldlib2:font/raster/18/0"]
        );
        let line = line("a", 2.0);
        let mut rng = Rng::from_seed(1);
        assert_eq!(fonts.draw(&line, Instant::now(), &host, &mut rng), None);
    }

    #[test]
    fn obfuscated_text_is_other_letters_as_wide() {
        let host = TestFonts::standard();
        let mut fonts = fonts(&host);
        drawn(&mut fonts, &line("abI", 1.0), &host);
        let style = TextStyle {
            obfuscated: Some(true),
            ..TextStyle::default()
        };
        let mut rng = Rng::from_seed(2);
        let mut seen = HashSet::new();
        for _ in 0..40 {
            let layout = fonts.lay_out("a I", &style, Bucket::Raster(9), &host, &mut rng);
            assert_eq!((layout.glyphs.len(), layout.width), (2, 12.0));
            let part = |index: usize| layout.glyphs[index].glyph.slot.uv[0].x.to_bits();
            seen.insert((part(0), part(1)));
        }
        assert_eq!(seen.len(), 2, "an a or a b, and only one I");
    }

    #[test]
    fn a_line_under_a_text_is_in_the_same_draw_call() {
        let host = TestFonts::standard();
        let mut fonts = fonts(&host);
        let style = TextStyle {
            underlined: Some(true),
            ..TextStyle::default()
        };
        let line = TextDraw {
            style: &style,
            ..line("ab", 1.0)
        };
        let page = "ldlib2:font/raster/9/0".to_owned();
        assert_eq!(drawn(&mut fonts, &line, &host), [(page, 3)]);
    }
}
