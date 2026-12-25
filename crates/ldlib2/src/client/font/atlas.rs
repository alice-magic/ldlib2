//! `LDGlyphAtlas` and `SkylinePacker` — many glyphs in one large image, so that all of a screen's text is
//! one draw call.
//!
//! An atlas here says where a glyph goes, and what to write there: an [`AtlasUpload`]. The images are the
//! host's. It makes one of [`page_size`](GlyphAtlas::page_size) squared, empty, when it sees the first upload
//! for a page, and lets go of those that [`Fonts::take_dropped`](super::Fonts::take_dropped) names.
//!
//! Pages for [fields](super::field) are sampled smoothly, for the shader goes by what is between two pixels.
//! Pages for glyphs drawn as large as they are are not: a pixel of those is a pixel of the screen.

use glam::Vec2;

use super::bucket::Bucket;
use super::field::Bitmap;

/// `GUTTER` — free pixels right of and below a glyph, or smooth sampling would mix two.
const GUTTER: usize = 1;
/// `WHITE_BLOCK` — the side of the block on the first page that is all white. Lines under and through text
/// are drawn with it, and so in the same draw call.
const WHITE_BLOCK: usize = 8;
/// How far in from its edge that is used.
const WHITE_INSET: usize = 2;

/// `SkylinePacker` — places rectangles in a larger one, each as far up as it goes.
///
/// It remembers the skyline of what is there: from left to right, how far down each stretch is taken.
#[derive(Clone, Debug)]
pub struct SkylinePacker {
    width: usize,
    height: usize,
    skyline: Vec<Stretch>,
}

#[derive(Clone, Copy, Debug)]
struct Stretch {
    x: usize,
    /// The first free row.
    y: usize,
    width: usize,
}

impl SkylinePacker {
    /// An empty one. Without a width or a height nothing fits.
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            skyline: vec![Stretch { x: 0, y: 0, width }],
        }
    }

    /// `insert` — where a rectangle of this size went. `None` when there is no room, or nothing to place.
    pub fn insert(&mut self, width: usize, height: usize) -> Option<(usize, usize)> {
        if width == 0 || height == 0 || width > self.width || height > self.height {
            return None;
        }
        let fits = (0..self.skyline.len()).filter_map(|index| {
            let y = self.rest(index, width)?;
            (y + height <= self.height).then_some((y, self.skyline[index].width, index))
        });
        // The narrower of two that are as high, which keeps the wide ones for what is wide.
        let (y, _, index) = fits.min()?;
        let x = self.skyline[index].x;
        self.cover(index, x + width);
        self.skyline.insert(
            index,
            Stretch {
                x,
                y: y + height,
                width,
            },
        );
        self.skyline.dedup_by(|next, last| {
            let is_level = next.y == last.y;
            if is_level {
                last.width += next.width;
            }
            is_level
        });
        Some((x, y))
    }

    /// The first row that is free all along `width`, from the start of a stretch on.
    fn rest(&self, index: usize, width: usize) -> Option<usize> {
        let end = self.skyline[index].x + width;
        let under = self.skyline[index..].iter();
        (end <= self.width).then(|| {
            let under = under.take_while(|stretch| stretch.x < end);
            under.map(|stretch| stretch.y).max().unwrap_or(0)
        })
    }

    /// Takes away what is left of `end`, from a stretch on.
    fn cover(&mut self, index: usize, end: usize) {
        while let Some(stretch) = self.skyline.get_mut(index) {
            if stretch.x >= end {
                return;
            }
            let stop = stretch.x + stretch.width;
            if stop > end {
                (stretch.x, stretch.width) = (end, stop - end);
                return;
            }
            self.skyline.remove(index);
        }
    }
}

/// One image of an atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PageId {
    /// Which atlas.
    pub bucket: Bucket,
    /// Which of its pages.
    pub index: usize,
}

impl PageId {
    /// `ldlib2:font/sdf/0` and `ldlib2:font/raster/18/0` — what the host calls the image.
    pub fn name(&self) -> String {
        let index = self.index;
        match self.bucket {
            Bucket::Field => format!("ldlib2:font/sdf/{index}"),
            Bucket::Raster(size) => format!("ldlib2:font/raster/{size}/{index}"),
        }
    }
}

/// `_texSubImage2D` — a glyph to write into a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtlasUpload {
    /// The image.
    pub page: PageId,
    /// How large that is, both ways.
    pub page_size: usize,
    /// The corner up left of where it goes.
    pub at: (usize, usize),
    /// What.
    pub pixels: Bitmap,
}

/// `Slot` — where in a page something is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    /// The image.
    pub page: PageId,
    /// Its texture coordinates, up left and down right.
    pub uv: [Vec2; 2],
}

/// `LDGlyphAtlas`.
#[derive(Clone, Debug)]
pub struct GlyphAtlas {
    bucket: Bucket,
    page_size: usize,
    pages: Vec<SkylinePacker>,
    white: Option<Slot>,
    uploads: Vec<AtlasUpload>,
}

impl GlyphAtlas {
    /// An empty one, with pages so many pixels wide and high. Fewer than the white block takes are more.
    pub fn new(bucket: Bucket, page_size: usize) -> Self {
        Self {
            bucket,
            page_size: page_size.max(WHITE_BLOCK + GUTTER),
            pages: Vec::new(),
            white: None,
            uploads: Vec::new(),
        }
    }

    /// The side of its pages, in pixels.
    pub fn page_size(&self) -> usize {
        self.page_size
    }

    /// `pageCount`.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// `byteSize` — what the images take.
    pub fn byte_size(&self) -> usize {
        self.pages.len() * self.page_size * self.page_size
    }

    /// `add` — places a glyph, on a new page if it has to. `None` for one that is larger than a page.
    pub fn add(&mut self, pixels: Bitmap) -> Option<Slot> {
        let (width, height) = (pixels.width(), pixels.height());
        let largest = self.page_size - GUTTER;
        if width == 0 || height == 0 || width > largest || height > largest {
            return None;
        }
        let known = (0..self.pages.len()).find_map(|page| self.place(page, &pixels));
        known.or_else(|| {
            let page = self.add_page();
            self.place(page, &pixels)
        })
    }

    /// `whiteSlot`. The first page has it from the start, so there is always room.
    pub fn white(&mut self) -> Option<Slot> {
        if self.pages.is_empty() {
            self.add_page();
        }
        self.white
    }

    fn add_page(&mut self) -> usize {
        let index = self.pages.len();
        let packer = SkylinePacker::new(self.page_size, self.page_size);
        self.pages.push(packer);
        if index == 0 {
            let block = Bitmap::from_fn(WHITE_BLOCK, WHITE_BLOCK, |_, _| u8::MAX);
            self.white = self.place(0, &block).map(|slot| {
                let inset = Vec2::splat(WHITE_INSET as f32 / self.page_size as f32);
                Slot {
                    uv: [slot.uv[0] + inset, slot.uv[1] - inset],
                    ..slot
                }
            });
        }
        index
    }

    fn place(&mut self, index: usize, pixels: &Bitmap) -> Option<Slot> {
        let (width, height) = (pixels.width(), pixels.height());
        let at = self.pages[index].insert(width + GUTTER, height + GUTTER)?;
        let page = PageId {
            bucket: self.bucket,
            index,
        };
        self.uploads.push(AtlasUpload {
            page,
            page_size: self.page_size,
            at,
            pixels: pixels.clone(),
        });
        let part = |x: usize, y: usize| Vec2::new(x as f32, y as f32) / self.page_size as f32;
        Some(Slot {
            page,
            uv: [part(at.0, at.1), part(at.0 + width, at.1 + height)],
        })
    }

    /// What was placed since the last time, for the host to write before it draws.
    pub fn take_uploads(&mut self) -> Vec<AtlasUpload> {
        std::mem::take(&mut self.uploads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::Rng;

    #[test]
    fn nothing_is_placed_on_something_else() {
        let mut packer = SkylinePacker::new(64, 64);
        let mut rng = Rng::from_seed(3);
        let mut taken = [[false; 64]; 64];
        let (mut count, mut area) = (0, 0);
        for _ in 0..500 {
            let size = |rng: &mut Rng| 1 + rng.next_usize_below(12);
            let (width, height) = (size(&mut rng), size(&mut rng));
            let Some((x, y)) = packer.insert(width, height) else {
                continue;
            };
            for row in &mut taken[y..y + height] {
                for cell in &mut row[x..x + width] {
                    assert!(!std::mem::replace(cell, true), "{x} {y}");
                }
            }
            count += 1;
            area += width * height;
        }
        assert!(count > 50 && area > 64 * 64 * 3 / 4, "{count} {area}");
        let widths: usize = packer.skyline.iter().map(|stretch| stretch.width).sum();
        assert_eq!(widths, 64);
    }

    #[test]
    fn what_does_not_fit_changes_nothing() {
        let mut packer = SkylinePacker::new(8, 4);
        for (width, height) in [(9, 1), (1, 5), (0, 1), (1, 0)] {
            assert_eq!(packer.insert(width, height), None);
        }
        assert_eq!(packer.insert(5, 2), Some((0, 0)));
        assert_eq!(packer.insert(3, 1), Some((5, 0)));
        assert_eq!(packer.insert(3, 3), Some((5, 1)));
        assert_eq!(packer.insert(6, 2), None, "there are five");
        assert_eq!(packer.insert(5, 2), Some((0, 2)));
        assert_eq!(packer.insert(1, 1), None, "full");
        assert_eq!(SkylinePacker::new(0, 0).insert(1, 1), None);
    }

    #[test]
    fn an_atlas_goes_on_on_another_page() {
        let mut atlas = GlyphAtlas::new(Bucket::Raster(18), 32);
        assert_eq!((atlas.page_count(), atlas.byte_size()), (0, 0));
        let glyph = Bitmap::from_fn(20, 20, |x, _| x as u8);
        let slots: Vec<_> = (0..2).map(|_| atlas.add(glyph.clone()).unwrap()).collect();
        assert_eq!(slots[0].page.name(), "ldlib2:font/raster/18/0");
        assert_eq!(slots[1].page.name(), "ldlib2:font/raster/18/1");
        assert_eq!(slots[1].uv, [Vec2::ZERO, Vec2::splat(20.0 / 32.0)]);
        assert_eq!(atlas.byte_size(), 2 * 32 * 32);
        let uploads = atlas.take_uploads();
        let sizes: Vec<_> = uploads.iter().map(|upload| upload.pixels.width()).collect();
        assert_eq!(sizes, [WHITE_BLOCK, 20, 20], "the white block comes first");
        assert_eq!(atlas.take_uploads(), []);

        let large = Bitmap::from_fn(32, 1, |_, _| 1);
        assert_eq!(atlas.add(large), None, "there is no room for its gutter");
        assert_eq!(atlas.add(Bitmap::default()), None);
        assert_eq!(atlas.page_count(), 2, "and no page for either");
    }

    #[test]
    fn the_white_block_is_there_before_any_glyph() {
        let mut atlas = GlyphAtlas::new(Bucket::Field, 0);
        let white = atlas.white().unwrap();
        assert_eq!((atlas.page_count(), atlas.page_size()), (1, 9));
        assert_eq!(white.uv, [Vec2::splat(2.0 / 9.0), Vec2::splat(6.0 / 9.0)]);
        assert_eq!(atlas.white(), Some(white));
        assert_eq!(white.page.name(), "ldlib2:font/sdf/0");
        assert!(
            atlas.take_uploads()[0]
                .pixels
                .data()
                .iter()
                .all(|p| *p == 255)
        );
    }
}
