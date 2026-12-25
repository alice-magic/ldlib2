//! `GlyphBucket` — whether a text is drawn from the field, or from glyphs as large as it is on the screen.
//!
//! A field has no hinting. A stem one pixel wide that falls between two pixels is two grey ones. Glyphs made
//! at the size they are drawn at are sharp, but only at that size, and a text that grows would have all of
//! its letters made again in every frame. So [`Buckets::select`] does not open new sizes when they come too
//! fast, and what is turned or between two sizes is drawn from the field anyway.
//!
//! The bucket of the text that is being drawn is a static in Java, which the font set reads. Here it is an
//! argument, and so is the time.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use glam::Mat4;

use crate::client::config::{FontConfig, FontRenderMode};

/// `DESIGN_LINE_HEIGHT` — how high a line of any of the game's fonts is, in its own units.
pub const DESIGN_LINE_HEIGHT: f32 = 9.0;

/// `MIN_RASTER_LINE_HEIGHT` — below this a letter has too few pixels to be worth it.
const LEAST_SIZE: u32 = 6;
/// `EXACT_EPSILON` — how far from a whole number of pixels a line may be to count as one.
const EXACT: f32 = 0.02;
/// `AXIS_EPSILON` — how much a pose may be turned, or wider than high, and still count as neither.
const UPRIGHT: f32 = 1e-4;
/// `NEW_BUCKET_BURST` and `BURST_WINDOW_MS` — how many sizes may be new within what time. It has to be more
/// than a screen has, or that would become sharp bit by bit.
const BURST: (usize, Duration) = (16, Duration::from_millis(500));

/// Which atlas a glyph is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Bucket {
    /// `SDF` — the one with [fields](super::field), for any size.
    #[default]
    Field,
    /// The one for lines so many pixels high.
    Raster(u32),
}

impl Bucket {
    /// `oversample` — how many pixels a unit of the font is. One in the field.
    pub fn oversample(self) -> f32 {
        match self {
            Self::Field => 1.0,
            Self::Raster(size) => size as f32 / DESIGN_LINE_HEIGHT,
        }
    }
}

/// `KNOWN_BUCKETS` and `LAST_USED` — the sizes there are glyphs of.
#[derive(Clone, Debug, Default)]
pub struct Buckets {
    known: BTreeMap<u32, Instant>,
    /// How many were new since when.
    burst: Option<(Instant, usize)>,
}

impl Buckets {
    /// `select` — for a text with this pose, on a surface with so many pixels to the unit.
    pub fn select(
        &mut self,
        pose: &Mat4,
        gui_scale: f32,
        config: &FontConfig,
        now: Instant,
    ) -> Bucket {
        let is_exact = match config.font_render_mode {
            FontRenderMode::Vanilla | FontRenderMode::Sdf => return Bucket::Field,
            FontRenderMode::Raster => false,
            FontRenderMode::Auto => true,
        };
        // Along the rows, for a turned text is as large as one that is not.
        let scale = |row: usize| pose.row(row).truncate().truncate().length();
        let (across, down) = (scale(0), scale(1));
        if !(across > 0.0 && down > 0.0) {
            return Bucket::Field;
        }
        let height = DESIGN_LINE_HEIGHT * across.max(down) * gui_scale;
        let is_upright = pose.x_axis.y.abs().max(pose.y_axis.x.abs()) <= UPRIGHT;
        let is_whole = (height - height.round()).abs() <= EXACT;
        let is_even = (across - down).abs() <= UPRIGHT;
        if is_exact && !(is_upright && is_even && is_whole && height.round() >= LEAST_SIZE as f32) {
            return Bucket::Field;
        }
        let most = config.font_raster_max_size as f32;
        if height.is_nan() || height > most && !(is_exact && height.round() <= most) {
            return Bucket::Field;
        }
        self.admit((height.round() as u32).max(LEAST_SIZE), now)
    }

    /// `admit` — a size there is, or a new one if there are not too many.
    fn admit(&mut self, size: u32, now: Instant) -> Bucket {
        if let Some(used) = self.known.get_mut(&size) {
            *used = now;
            return Bucket::Raster(size);
        }
        let (since, count) = self
            .burst
            .filter(|(since, _)| now.saturating_duration_since(*since) <= BURST.1)
            .unwrap_or((now, 0));
        if count >= BURST.0 {
            return Bucket::Field;
        }
        self.burst = Some((since, count + 1));
        self.known.insert(size, now);
        Bucket::Raster(size)
    }

    /// `evictStaleRasterSizes`, its half — takes out the sizes that nothing was drawn in for that long.
    pub fn take_stale(&mut self, unused_for: Duration, now: Instant) -> Vec<Bucket> {
        let is_stale =
            |_: &u32, used: &mut Instant| now.saturating_duration_since(*used) > unused_for;
        let stale = self.known.extract_if(.., is_stale);
        stale.map(|(size, _)| Bucket::Raster(size)).collect()
    }

    /// `knownBuckets`.
    pub fn sizes(&self) -> impl Iterator<Item = u32> {
        self.known.keys().copied()
    }

    /// `reset`.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    fn config(mode: FontRenderMode) -> FontConfig {
        FontConfig {
            font_render_mode: mode,
            ..FontConfig::default()
        }
    }

    fn scaled(scale: f32) -> Mat4 {
        Mat4::from_scale(Vec3::splat(scale))
    }

    #[test]
    fn text_that_stands_still_on_whole_pixels_is_as_sharp_as_it_gets() {
        let now = Instant::now();
        let select = |pose: &Mat4, scale: f32, mode| {
            Buckets::default().select(pose, scale, &config(mode), now)
        };
        let turned = Mat4::from_rotation_z(0.3);
        let wide = Mat4::from_scale(Vec3::new(2.0, 1.0, 1.0));
        use Bucket::{Field, Raster};
        for (pose, scale, auto, raster) in [
            (Mat4::IDENTITY, 2.0, Raster(18), Raster(18)),
            (scaled(2.0), 1.5, Raster(27), Raster(27)),
            (scaled(1.03), 2.0, Field, Raster(19)),
            (turned, 2.0, Field, Raster(18)),
            (wide, 1.0, Field, Raster(18)),
            (scaled(0.4), 1.0, Field, Raster(6)),
            (scaled(30.0), 1.0, Field, Field),
            (scaled(256.3 / 9.0), 1.0, Field, Field),
            (scaled(256.0 / 9.0), 1.0, Raster(256), Raster(256)),
            (scaled(0.0), 1.0, Field, Field),
            (scaled(f32::NAN), 1.0, Field, Field),
        ] {
            assert_eq!(select(&pose, scale, FontRenderMode::Auto), auto, "{pose}");
            assert_eq!(
                select(&pose, scale, FontRenderMode::Raster),
                raster,
                "{pose}"
            );
            for mode in [FontRenderMode::Sdf, FontRenderMode::Vanilla] {
                assert_eq!(select(&pose, scale, mode), Field);
            }
        }
        assert_eq!((Raster(18).oversample(), Field.oversample()), (2.0, 1.0));
    }

    #[test]
    fn sizes_that_come_too_fast_are_not_opened() {
        let mut buckets = Buckets::default();
        let (now, config) = (Instant::now(), config(FontRenderMode::Auto));
        let mut at = |size: f32, after: u64| {
            let now = now + Duration::from_millis(after);
            buckets.select(&scaled(size / 9.0), 1.0, &config, now)
        };
        let opened = (10..40).filter(|size| at(*size as f32, 0) != Bucket::Field);
        assert_eq!(opened.count(), BURST.0);
        assert_eq!(at(12.0, 1), Bucket::Raster(12), "one that is there");
        assert_eq!(at(39.0, 500), Bucket::Field);
        assert_eq!(at(39.0, 501), Bucket::Raster(39));
    }

    #[test]
    fn a_size_nobody_draws_in_is_let_go() {
        let mut buckets = Buckets::default();
        let (start, config) = (Instant::now(), config(FontRenderMode::Auto));
        let second = Duration::from_secs(1);
        for (scale, after) in [(2.0, 0), (3.0, 0), (3.0, 20)] {
            buckets.select(&scaled(scale), 1.0, &config, start + second * after);
        }
        assert_eq!(buckets.take_stale(second * 30, start + second * 30), []);
        let stale = buckets.take_stale(second * 30, start + second * 31);
        assert_eq!(stale, [Bucket::Raster(18)]);
        assert_eq!(buckets.sizes().collect::<Vec<_>>(), [27]);
        buckets.clear();
        assert_eq!(buckets.sizes().count(), 0);
    }
}
