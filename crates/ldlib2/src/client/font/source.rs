//! `client.font.glyph` — where glyphs come from: an outline, a sheet of pixels, Unifont, or nowhere but a
//! width.
//!
//! A font is a list of these, and the first that knows a character draws it. All of them speak the units of
//! the game: a line is nine high and the letters stand on the seventh. So what the game measures is where
//! they go, whoever draws them.
//!
//! # What the host opens
//!
//! Everything here is what is made *of* the pixels: where a glyph goes, how far it is to the next, and the
//! [field](super::field) of it. Getting them takes a decoder this crate does not depend on, and is
//! [`FontHost`]'s:
//!
//! | In Java | Here |
//! |---|---|
//! | `NativeImage.read` | [`FontHost::sheet`] — an image, of which only the alpha counts |
//! | `ZipInputStream` | [`FontHost::hex`] — the `.hex` files in an archive |
//! | FreeType | [`FontHost::face`] — an [`OutlineFace`] |
//!
//! An [`OutlineFace`] is two questions, which every library that draws fonts can answer. Which size to ask
//! for, whether with hinting, and what becomes of the answer is [`OutlineSource`]'s.
//!
//! # Deviations
//!
//! - A line of a `.hex` file that is none is passed over. In Java it costs the whole font.
//! - A sheet that is smaller than its grid has no glyphs, as in Java, and one that is not a multiple of it
//!   has its last pixels left out.

use std::collections::HashMap;

use glam::{IVec2, Vec2};
use serde_json::Value;

use super::field::Bitmap;

/// Where the letters stand, from the top of the line.
const BASELINE: f32 = 7.0;
/// `PADDING` of the sheets — how many of their pixels the field reaches past a glyph.
const SHEET_PADDING: usize = 2;
/// `UPSCALE` — how much larger a sheet is made, for a field of eight rows says too little.
const SHEET_UPSCALE: usize = 4;
/// The same for Unifont, which has sixteen.
const HEX_UPSCALE: usize = 2;
/// `GLYPH_HEIGHT`.
const HEX_ROWS: usize = 16;
/// `OVERSAMPLE` — how many pixels of Unifont a unit is.
const HEX_OVERSAMPLE: f32 = 2.0;
/// `PADDING` of an outline, which is also how far its field reaches.
const OUTLINE_PADDING: usize = 6;
/// `EXACT_TOLERANCE` — how far from a whole one a size may be, as a share of it, and still be drawn pixel
/// for pixel.
const EXACT: f32 = 0.01;

/// `GlyphMetrics` — what laying out text needs to know. Asking for it draws nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphMetrics {
    /// How far it is to the next one.
    pub advance: f32,
    /// How far aside a bold one is drawn a second time.
    pub bold_offset: f32,
    /// How far down and right the shadow is.
    pub shadow_offset: f32,
}

impl GlyphMetrics {
    /// `of`.
    pub fn new(advance: f32) -> Self {
        Self {
            advance,
            bold_offset: 1.0,
            shadow_offset: 1.0,
        }
    }

    /// That of a pixel font twice as fine.
    fn fine(advance: f32) -> Self {
        Self {
            advance,
            bold_offset: 0.5,
            shadow_offset: 0.5,
        }
    }
}

/// `RawGlyph` — a glyph on its way into an atlas.
#[derive(Clone, Debug, PartialEq)]
pub struct RawGlyph {
    /// Its pixels. `None` when there is nothing to see, as for a space.
    pub pixels: Option<Bitmap>,
    /// Where they go: the corners up left and down right, from the pen at the top of the line.
    pub bounds: [Vec2; 2],
    /// The rest.
    pub metrics: GlyphMetrics,
}

impl RawGlyph {
    /// `space`.
    fn space(metrics: GlyphMetrics) -> Self {
        Self {
            pixels: None,
            bounds: [Vec2::ZERO; 2],
            metrics,
        }
    }
}

/// `GlyphSource` — one link of the chain a font is.
pub trait GlyphSource {
    /// `metrics`. `None` when it does not have this character.
    fn metrics(&self, character: char) -> Option<GlyphMetrics>;

    /// `glyph` — as a [field](super::field).
    fn glyph(&self, character: char) -> Option<RawGlyph>;

    /// `rasterGlyph` — as it looks with so many pixels to the unit. With `is_exact`, `None` when a pixel of
    /// it would not be one of the screen's.
    fn raster(&self, character: char, oversample: f32, is_exact: bool) -> Option<RawGlyph>;
}

/// Whether so many pixels for each of its own can be drawn without some being wider than others.
fn is_whole_multiple(ratio: f32) -> bool {
    let whole = ratio.round();
    whole >= 1.0 && (ratio - whole).abs() <= EXACT * whole
}

// ---- spaces ----

/// `SpaceSource` — characters that are only a width.
pub struct SpaceSource(HashMap<char, f32>);

impl SpaceSource {
    /// `new SpaceSource(advances)`, of an `advances` as a font file has it.
    pub fn new(advances: &Value) -> Self {
        let all = advances.as_object().into_iter().flatten();
        let known = all.filter_map(|(character, advance)| {
            Some((character.chars().next()?, advance.as_f64()? as f32))
        });
        Self(known.collect())
    }
}

impl GlyphSource for SpaceSource {
    fn metrics(&self, character: char) -> Option<GlyphMetrics> {
        self.0.get(&character).copied().map(GlyphMetrics::new)
    }

    fn glyph(&self, character: char) -> Option<RawGlyph> {
        self.metrics(character).map(RawGlyph::space)
    }

    fn raster(&self, character: char, _: f32, _: bool) -> Option<RawGlyph> {
        self.glyph(character)
    }
}

// ---- sheets ----

/// `BitmapSdfSource` — glyphs in the cells of an image.
pub struct SheetSource {
    /// The alpha of the image.
    sheet: Bitmap,
    /// The first column and row of each character's cell, and how many columns of that are used.
    cells: HashMap<char, (usize, usize, usize)>,
    cell: (usize, usize),
    /// How large a pixel of it is.
    scale: f32,
    ascent: f32,
}

impl SheetSource {
    /// `load` — `chars` has a string for each row of cells, `height` and `ascent` are in units. `None` when
    /// there is no grid, its rows are not as long as each other, or it has more cells than the sheet has
    /// pixels.
    pub fn new(sheet: Bitmap, chars: &[String], height: f32, ascent: f32) -> Option<Self> {
        let columns = chars.first()?.chars().count();
        if !chars.iter().all(|row| row.chars().count() == columns) {
            return None;
        }
        let width = sheet.width().checked_div(columns)?;
        let rows = sheet.height() / chars.len();
        if width == 0 || rows == 0 {
            return None;
        }
        let used = |left: usize, top: usize| {
            let has_ink = |x: &usize| (0..rows).any(|y| sheet.get(left + x, top + y) != 0);
            (0..width).rev().find(has_ink).map_or(0, |last| last + 1)
        };
        let mut cells = HashMap::new();
        for (row, line) in chars.iter().enumerate() {
            for (column, character) in line.chars().enumerate().filter(|(_, c)| *c != '\0') {
                let (left, top) = (column * width, row * rows);
                let cell = || (left, top, used(left, top));
                cells.entry(character).or_insert_with(cell);
            }
        }
        Some(Self {
            sheet,
            cells,
            cell: (width, rows),
            scale: height / rows as f32,
            ascent,
        })
    }

    /// `getActualGlyphWidth`, and a pixel after it.
    fn advance(&self, used: usize) -> GlyphMetrics {
        GlyphMetrics::new((0.5 + used as f32 * self.scale).floor() + 1.0)
    }

    fn cut(&self, character: char, make: impl Fn(Bitmap) -> (Bitmap, f32)) -> Option<RawGlyph> {
        let (left, top, used) = *self.cells.get(&character)?;
        let metrics = self.advance(used);
        if used == 0 {
            return Some(RawGlyph::space(metrics));
        }
        let (width, height) = self.cell;
        let cell = Bitmap::from_fn(width, height, |x, y| self.sheet.get(left + x, top + y));
        let (pixels, padding) = make(cell);
        let from = Vec2::new(0.0, BASELINE - self.ascent);
        let size = Vec2::new(width as f32, height as f32) * self.scale;
        let padding = Vec2::splat(padding * self.scale);
        Some(RawGlyph {
            pixels: Some(pixels),
            bounds: [from - padding, from + size + padding],
            metrics,
        })
    }
}

impl GlyphSource for SheetSource {
    fn metrics(&self, character: char) -> Option<GlyphMetrics> {
        let (_, _, used) = self.cells.get(&character)?;
        Some(self.advance(*used))
    }

    fn glyph(&self, character: char) -> Option<RawGlyph> {
        self.cut(character, |cell| {
            let padding = SHEET_PADDING * SHEET_UPSCALE;
            let field = cell.upscaled(SHEET_UPSCALE);
            let field = field.field_of_mask(padding, padding as f32);
            (field, SHEET_PADDING as f32)
        })
    }

    fn raster(&self, character: char, oversample: f32, is_exact: bool) -> Option<RawGlyph> {
        if is_exact && !is_whole_multiple(oversample * self.scale) {
            return None;
        }
        self.cut(character, |cell| (cell, 0.0))
    }
}

// ---- Unifont ----

/// `Entry` — sixteen rows of bits, the leftmost pixel being the highest bit.
struct HexGlyph {
    rows: [u32; HEX_ROWS],
    /// The first and the last column that is used.
    columns: (u32, u32),
}

impl HexGlyph {
    fn width(&self) -> u32 {
        (self.columns.1 + 1).saturating_sub(self.columns.0)
    }

    fn metrics(&self) -> GlyphMetrics {
        GlyphMetrics::fine((self.width() / 2 + 1) as f32)
    }

    fn pixels(&self) -> Bitmap {
        let is_set = |x: usize, y: usize| {
            let column = self.columns.0 + x as u32;
            let bit = 31_u32.checked_sub(column);
            bit.is_some_and(|bit| self.rows[y] >> bit & 1 != 0)
        };
        Bitmap::from_fn(self.width() as usize, HEX_ROWS, |x, y| {
            if is_set(x, y) { u8::MAX } else { 0 }
        })
    }
}

/// `UnihexSdfSource` — GNU Unifont, which has about every character there is, one bit to the pixel. The end
/// of every chain, so that nothing is a box that could be read.
pub struct HexSource(HashMap<char, HexGlyph>);

impl HexSource {
    /// `load` — the text of the `.hex` files, and `size_overrides` as a font file has it: which columns to
    /// use for the characters from one to another.
    pub fn new(files: &[String], overrides: &Value) -> Self {
        let lines = files.iter().flat_map(|file| file.lines());
        let mut glyphs: HashMap<_, _> = lines.filter_map(Self::glyph_in).collect();
        // The first that is about a character counts, so it goes last.
        for entry in overrides.as_array().into_iter().flatten().rev() {
            let end = |name: &str| entry.get(name)?.as_str()?.chars().next();
            let column = |name: &str| u32::try_from(entry.get(name)?.as_u64()?).ok();
            let range = end("from").zip(end("to"));
            let columns = column("left").zip(column("right"));
            let (Some((from, to)), Some(columns)) = (range, columns) else {
                continue;
            };
            // Of 32 there are, and Java takes any.
            let columns = (columns.0.min(31), columns.1.min(31));
            let known = glyphs.iter_mut();
            let known = known.filter(|(character, _)| (from..=to).contains(*character));
            known.for_each(|(_, glyph)| glyph.columns = columns);
        }
        Self(glyphs)
    }

    /// `readHex` — `CODEPOINT:BITS`, where the bits are 32, 64, 96 or 128 digits for 16 rows.
    fn glyph_in(line: &str) -> Option<(char, HexGlyph)> {
        let (code, bits) = line.trim().split_once(':')?;
        if !(4..=6).contains(&code.len()) || !matches!(bits.len(), 32 | 64 | 96 | 128) {
            return None;
        }
        let character = char::from_u32(u32::from_str_radix(code, 16).ok()?)?;
        let digits = bits.len() / HEX_ROWS;
        let width = digits as u32 * 4;
        let mut rows = [0; HEX_ROWS];
        for (index, row) in rows.iter_mut().enumerate() {
            let own = bits.get(index * digits..(index + 1) * digits)?;
            *row = u32::from_str_radix(own, 16).ok()? << (32 - width);
        }
        let used = rows.iter().fold(0, |all, row| all | row);
        let columns = if used == 0 {
            (0, width)
        } else {
            (used.leading_zeros(), 31 - used.trailing_zeros())
        };
        Some((character, HexGlyph { rows, columns }))
    }

    fn cut(&self, character: char, make: impl Fn(Bitmap) -> (Bitmap, f32)) -> Option<RawGlyph> {
        let glyph = self.0.get(&character)?;
        let (metrics, pixels) = (glyph.metrics(), glyph.pixels());
        if pixels.is_blank() {
            return Some(RawGlyph::space(metrics));
        }
        let size = Vec2::new(pixels.width() as f32, pixels.height() as f32) / HEX_OVERSAMPLE;
        let (pixels, padding) = make(pixels);
        let padding = Vec2::splat(padding / HEX_OVERSAMPLE);
        Some(RawGlyph {
            pixels: Some(pixels),
            bounds: [-padding, size + padding],
            metrics,
        })
    }
}

impl GlyphSource for HexSource {
    fn metrics(&self, character: char) -> Option<GlyphMetrics> {
        self.0.get(&character).map(HexGlyph::metrics)
    }

    fn glyph(&self, character: char) -> Option<RawGlyph> {
        self.cut(character, |pixels| {
            let padding = SHEET_PADDING * HEX_UPSCALE;
            let field = pixels.upscaled(HEX_UPSCALE);
            let field = field.field_of_mask(padding, padding as f32);
            (field, SHEET_PADDING as f32)
        })
    }

    fn raster(&self, character: char, oversample: f32, is_exact: bool) -> Option<RawGlyph> {
        if is_exact && !is_whole_multiple(oversample / HEX_OVERSAMPLE) {
            return None;
        }
        self.cut(character, |pixels| (pixels, 0.0))
    }
}

// ---- outlines ----

/// `FT_Face` — a font of outlines, opened by whoever can draw them. Sizes are in pixels for one em.
pub trait OutlineFace {
    /// `FT_Load_Glyph` for the metrics alone — how far it is to the next glyph, in pixels. `None` when the
    /// font does not have this character.
    fn advance(&self, character: char, size: u32) -> Option<f32>;

    /// The same with `FT_LOAD_RENDER` — how much of each pixel is covered, and where the corner up left of
    /// that is: right of the pen, and up from the line the letters stand on. The bitmap is empty for a space.
    ///
    /// Hinting moves the outline onto the pixels of this size. Without it, it has to be left where it is.
    fn render(&self, character: char, size: u32, is_hinted: bool) -> Option<(Bitmap, IVec2)>;
}

/// `TrueTypeGlyphProviderDefinition` — how a font file wants an outline used.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineOptions {
    /// `size` — how many units an em is.
    pub size: f32,
    /// `shift` — how far every glyph is moved, right and down.
    pub shift: Vec2,
    /// `skip` — characters it is not asked for.
    pub skip: String,
}

/// `TrueTypeSdfSource`.
pub struct OutlineSource {
    face: Box<dyn OutlineFace>,
    options: OutlineOptions,
    /// How large an em is in the field.
    em: u32,
}

impl OutlineSource {
    /// `load`, of a font that is open. `em` is `sdfEmSize`. `None` for one without a size.
    pub fn new(face: Box<dyn OutlineFace>, options: OutlineOptions, em: u32) -> Option<Self> {
        let is_size = options.size.is_finite() && options.size > 0.0 && em > 0;
        is_size.then_some(Self { face, options, em })
    }

    /// Where pixels go of which so many are a unit, and that reach `padding` past the glyph.
    fn place(&self, pixels: Bitmap, corner: IVec2, padding: usize, oversample: f32) -> RawGlyph {
        let up = Vec2::new(corner.x as f32, -corner.y as f32) - Vec2::splat(padding as f32);
        let from = up / oversample + Vec2::new(0.0, BASELINE) + self.options.shift;
        let size = Vec2::new(pixels.width() as f32, pixels.height() as f32) / oversample;
        RawGlyph {
            pixels: Some(pixels),
            bounds: [from, from + size],
            metrics: GlyphMetrics::new(0.0),
        }
    }
}

impl GlyphSource for OutlineSource {
    fn metrics(&self, character: char) -> Option<GlyphMetrics> {
        if self.options.skip.contains(character) {
            return None;
        }
        let advance = self.face.advance(character, self.em)?;
        let oversample = self.em as f32 / self.options.size;
        Some(GlyphMetrics::new(advance / oversample))
    }

    fn glyph(&self, character: char) -> Option<RawGlyph> {
        let metrics = self.metrics(character)?;
        let (covered, corner) = self.face.render(character, self.em, false)?;
        if covered.data().is_empty() {
            return Some(RawGlyph::space(metrics));
        }
        let field = covered.field_of_coverage(OUTLINE_PADDING, OUTLINE_PADDING as f32);
        let oversample = self.em as f32 / self.options.size;
        let glyph = self.place(field, corner, OUTLINE_PADDING, oversample);
        Some(RawGlyph { metrics, ..glyph })
    }

    fn raster(&self, character: char, oversample: f32, is_exact: bool) -> Option<RawGlyph> {
        // As far as the field has it, so that text does not move when it is drawn the other way.
        let metrics = self.metrics(character)?;
        let wanted = self.options.size * oversample;
        let size = wanted.round();
        if size < 1.0 || is_exact && (wanted - size).abs() / size > EXACT {
            return None;
        }
        let (covered, corner) = self.face.render(character, size as u32, true)?;
        if covered.data().is_empty() {
            return Some(RawGlyph::space(metrics));
        }
        let glyph = self.place(covered, corner, 0, oversample);
        Some(RawGlyph { metrics, ..glyph })
    }
}

/// The glyph for what no source has: a hollow box, five by eight.
pub(super) fn missing() -> RawGlyph {
    let (width, height) = (5, 8);
    let edge = Bitmap::from_fn(width, height, |x, y| {
        let is_edge = x == 0 || x + 1 == width || y == 0 || y + 1 == height;
        if is_edge { u8::MAX } else { 0 }
    });
    let padding = SHEET_PADDING * SHEET_UPSCALE;
    let field = edge.upscaled(SHEET_UPSCALE);
    let margin = Vec2::splat(SHEET_PADDING as f32);
    RawGlyph {
        pixels: Some(field.field_of_mask(padding, padding as f32)),
        bounds: [-margin, Vec2::new(width as f32, height as f32) + margin],
        metrics: GlyphMetrics::new(width as f32 + 1.0),
    }
}

/// What opening a font takes besides reading its file. `()` cannot open any.
pub trait FontHost {
    /// `NativeImage.read` — the alpha of an image: `minecraft:textures/font/ascii.png`.
    fn sheet(&self, _location: &str) -> Option<Bitmap> {
        None
    }

    /// `ZipInputStream` — the text of the files in an archive that end in `.hex`:
    /// `minecraft:font/unifont.zip`.
    fn hex(&self, _location: &str) -> Option<Vec<String>> {
        None
    }

    /// `FT_New_Memory_Face` — a font of outlines: `ldlib2:font/jetbrains_mono_bold.ttf`.
    fn face(&self, _location: &str) -> Option<Box<dyn OutlineFace>> {
        None
    }

    /// `FileToIdConverter.json("font").listMatchingResourceStacks` — the font files there are, each with the
    /// id of its font: `minecraft:default` for `assets/minecraft/font/default.json`. Of those for one font
    /// that of the highest pack comes first.
    fn definitions(&self) -> Vec<(String, Value)> {
        Vec::new()
    }

    /// `Options.forceUnicodeFont` and `japaneseGlyphVariants`.
    fn options(&self) -> FontOptions {
        FontOptions::default()
    }
}

impl FontHost for () {}

/// `FontOption` — what the player has set about the game's own fonts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FontOptions {
    /// `UNIFORM` — everything is written in Unifont.
    pub is_uniform: bool,
    /// `JAPANESE_VARIANTS`.
    pub is_japanese: bool,
}

/// Whether a pixel of a field is inside the outline.
#[cfg(test)]
pub(super) fn is_inside(field: &Bitmap, x: usize, y: usize) -> bool {
    field.get(x, y) >= super::field::ON_EDGE
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_sheet_is_cut_along_its_grid() {
        // Two cells of four by four: a bar two wide, and nothing.
        let sheet = Bitmap::from_fn(8, 4, |x, _| if x < 2 { 200 } else { 0 });
        let rows = ["I ".to_owned()];
        let source = SheetSource::new(sheet.clone(), &rows, 8.0, 7.0).unwrap();
        // Twice as large as it is, so four units and one.
        assert_eq!(source.metrics('I'), Some(GlyphMetrics::new(5.0)));
        assert_eq!(source.metrics(' '), Some(GlyphMetrics::new(1.0)));
        assert_eq!(source.metrics('?'), None);
        assert_eq!(source.glyph(' ').unwrap().pixels, None);

        let exact = source.raster('I', 2.0, true).unwrap();
        assert_eq!(exact.bounds, [Vec2::ZERO, Vec2::splat(8.0)]);
        let pixels = exact.pixels.unwrap();
        assert_eq!(pixels.data()[..4], [200, 200, 0, 0]);
        let field = source.glyph('I').unwrap();
        assert_eq!(field.bounds, [Vec2::splat(-4.0), Vec2::splat(12.0)]);
        let pixels = field.pixels.unwrap();
        assert_eq!(pixels.width(), 4 * 4 + 2 * 8);
        assert!(is_inside(&pixels, 8, 10) && !is_inside(&pixels, 7, 10));

        // A pixel is two units, and a third of one cannot be drawn exactly.
        assert_eq!(source.raster('I', 1.0 / 3.0, true), None);
        assert!(source.raster('I', 1.0 / 3.0, false).is_some());

        for rows in [vec![], vec![String::new()], vec!["ab".into(), "c".into()]] {
            assert!(SheetSource::new(sheet.clone(), &rows, 8.0, 7.0).is_none());
        }
        let many = ["a".repeat(9)];
        assert!(SheetSource::new(sheet, &many, 8.0, 7.0).is_none());
    }

    #[test]
    fn the_first_cell_of_a_character_is_its_own_and_a_zero_is_no_cell() {
        let sheet = Bitmap::from_fn(3, 1, |x, _| x as u8);
        let source = SheetSource::new(sheet, &["a\0a".to_owned()], 1.0, 1.0).unwrap();
        assert_eq!(source.metrics('a'), Some(GlyphMetrics::new(1.0)));
        assert_eq!(source.metrics('\0'), None);
    }

    /// `A` as eight columns, of which the second to the sixth are used.
    const A: &str = "0041:00000000007C7C7C7C7C7C7C7C000000";

    #[test]
    fn unifont_is_read_from_its_lines() {
        let wide = format!("4E00:{}", "7FFE".repeat(16));
        let file = format!(
            "{A}\nnonsense\n0042:12\nZZZZ:{0}\r\n{wide}\r\n0020:{0}\n",
            "0".repeat(32)
        );
        let source = HexSource::new(&[file], &Value::Null);
        assert_eq!(source.0.len(), 3);
        assert_eq!(source.metrics('A'), Some(GlyphMetrics::fine(3.0)));
        assert_eq!(source.metrics('一'), Some(GlyphMetrics::fine(8.0)));
        assert_eq!(source.metrics(' '), Some(GlyphMetrics::fine(5.0)));
        let space = source.glyph(' ').unwrap();
        assert_eq!((space.pixels, space.metrics.advance), (None, 5.0));

        let glyph = source.raster('A', 2.0, true).unwrap();
        assert_eq!(glyph.bounds, [Vec2::ZERO, Vec2::new(2.5, 8.0)]);
        let pixels = glyph.pixels.unwrap();
        assert_eq!((pixels.width(), pixels.height()), (5, 16));
        assert_eq!((pixels.get(0, 4), pixels.get(0, 5)), (0, 255));
        assert_eq!(source.raster('A', 3.0, true), None);
        let field = source.glyph('A').unwrap();
        assert_eq!(field.bounds, [Vec2::splat(-1.0), Vec2::new(3.5, 9.0)]);
        assert_eq!(field.pixels.unwrap().width(), 5 * 2 + 2 * 4);
    }

    #[test]
    fn some_characters_have_the_columns_a_file_says() {
        let overrides = json!([
            { "from": "A", "to": "Z", "left": 0, "right": 7 },
            { "from": "A", "to": "A", "left": 0, "right": 15 },
            { "from": "A", "to": "A", "left": 0 },
            { "from": "A", "to": "B", "left": 0, "right": 9999 },
        ]);
        let source = HexSource::new(&[A.to_owned()], &overrides);
        assert_eq!(source.metrics('A'), Some(GlyphMetrics::fine(5.0)));
        let pixels = source.raster('A', 2.0, true).unwrap().pixels.unwrap();
        assert_eq!(
            (pixels.width(), pixels.get(0, 6), pixels.get(1, 6)),
            (8, 0, 255)
        );
    }

    /// A font whose letters are half an em wide, solid, and stand on the line.
    struct Blocks;

    impl OutlineFace for Blocks {
        fn advance(&self, character: char, size: u32) -> Option<f32> {
            character.is_ascii().then_some(size as f32 / 2.0)
        }

        fn render(&self, character: char, size: u32, _: bool) -> Option<(Bitmap, IVec2)> {
            let side = if character == ' ' {
                0
            } else {
                size as usize / 2
            };
            let pixels = Bitmap::from_fn(side, side, |_, _| 255);
            Some((pixels, IVec2::new(1, side as i32)))
        }
    }

    #[test]
    fn an_outline_is_where_it_was_whatever_size_it_is_drawn_at() {
        let options = OutlineOptions {
            size: 8.0,
            shift: Vec2::new(0.0, 0.5),
            skip: "x".to_owned(),
        };
        let source = OutlineSource::new(Box::new(Blocks), options.clone(), 32).unwrap();
        assert_eq!(source.metrics('a'), Some(GlyphMetrics::new(4.0)));
        assert_eq!((source.metrics('x'), source.metrics('é')), (None, None));
        assert_eq!(source.glyph(' ').unwrap().pixels, None);

        // Sixteen pixels for four units, a pixel in and on the line.
        let field = source.glyph('a').unwrap();
        let margin = Vec2::splat(1.5);
        let corner = Vec2::new(0.25, 3.5);
        assert_eq!(field.bounds, [corner - margin, corner + 4.0 + margin]);
        assert_eq!(field.metrics.advance, 4.0);
        let glyph = source.raster('a', 2.0, true).unwrap();
        assert_eq!(glyph.bounds, [Vec2::new(0.5, 3.5), Vec2::new(4.5, 7.5)]);
        assert_eq!(glyph.pixels.unwrap().width(), 8);
        assert_eq!(glyph.metrics, field.metrics);

        assert_eq!(source.raster('a', 2.05, true), None);
        assert!(source.raster('a', 2.05, false).is_some());
        assert_eq!(source.raster('a', 0.01, false), None, "no pixel at all");
        for size in [0.0, -1.0, f32::NAN] {
            let options = OutlineOptions {
                size,
                ..options.clone()
            };
            assert!(OutlineSource::new(Box::new(Blocks), options, 32).is_none());
        }
    }

    #[test]
    fn a_space_has_a_width_and_nothing_else() {
        let source = SpaceSource::new(&json!({ " ": 4, "\u{200c}": 0, "": 3, "x": "wide" }));
        assert_eq!(source.0.len(), 2);
        assert_eq!(source.metrics(' '), Some(GlyphMetrics::new(4.0)));
        assert_eq!(
            source.raster('\u{200c}', 3.0, true),
            source.glyph('\u{200c}')
        );
        assert_eq!(source.glyph('a'), None);
        assert!(SpaceSource::new(&Value::Null).0.is_empty());
        let box_ = missing().pixels.unwrap();
        assert!(is_inside(&box_, 8, 8) && !is_inside(&box_, 18, 24));
    }
}
