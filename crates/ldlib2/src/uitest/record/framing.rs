//! `Framing` and `TakeOptions` — which part of the screen a take shows, and how large its video is.
//! Everything is in units of the UI but [`output_size`].

use std::num::NonZeroU32;

use glam::Vec2;

use crate::nodegraph::gui::Area;

/// `TakeOptions.region` — what a take shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Region {
    /// `region(selector)` — where that element is when the take starts.
    Element(String),
    /// `region(x, y, width, height)`.
    Area(Area),
}

/// `TakeOptions`. By default all of the screen, with everything drawn on top that can be.
#[derive(Clone, Debug, PartialEq)]
pub struct TakeOptions {
    /// `None` for the whole screen.
    pub region: Option<Region>,
    /// How much around a [`Self::region`] is shown too.
    pub padding: f32,
    /// `keyStrip` — whether there is room for the keys below a [`Self::region`], so that they do not cover
    /// what is in it.
    pub key_strip: bool,
    /// The size of the video in pixels. What is shown grows to the same shape, so nothing is stretched.
    pub size: Option<(u32, u32)>,
    /// The size of the video, as so many times that of what is shown. For a take without a
    /// [`Self::size`].
    pub scale: f32,
    /// Frames a second, in place of [`RunConfig::record_fps`](super::super::RunConfig::record_fps).
    pub fps: Option<NonZeroU32>,
    /// Whether the pointer shows.
    pub cursor: bool,
    /// Whether a click shows.
    pub clicks: bool,
    /// Whether keys show.
    pub keys: bool,
    /// `burnCaptions` — the language of the captions that are drawn. All are in the
    /// [recording](super::Recording) either way.
    pub burn_captions: Option<String>,
    /// How far into the take its poster is. `None` for no poster.
    pub poster_ms: Option<u64>,
}

impl Default for TakeOptions {
    fn default() -> Self {
        Self {
            region: None,
            padding: 12.0,
            key_strip: true,
            size: None,
            scale: 1.0,
            fps: None,
            cursor: true,
            clicks: true,
            keys: true,
            burn_captions: None,
            poster_ms: Some(0),
        }
    }
}

/// `keyHeight` — how high a key is drawn, for a region of that height.
pub fn key_height(region: f32) -> f32 {
    (region * 0.05).clamp(14.0, 24.0)
}

/// `keySpace`.
const KEY_ROWS: f32 = 2.0;
/// `captionSpace`.
const CAPTION_ROWS: f32 = 1.7;
/// How much higher the camera looks when keys or a caption are drawn at the bottom.
const ROOM_BELOW: f32 = 1.18;

/// `region` — what a take shows, always inside the screen. `target` is where the element of a
/// [`Region::Element`] is.
pub fn region(options: &TakeOptions, target: Option<Area>, screen: Vec2) -> Area {
    let whole = Area::new(Vec2::ZERO, screen);
    let shown = target.map_or(whole, |target| {
        let mut shown = target.grown(options.padding.max(0.0));
        let row = key_height(shown.size().y);
        if options.keys && options.key_strip {
            shown.max.y += row * KEY_ROWS;
        }
        if options.burn_captions.is_some() {
            shown.max.y += row * CAPTION_ROWS;
        }
        shown
    });
    let shown = match options.size {
        Some((width, height)) if width > 0 && height > 0 => {
            fit_aspect(shown, width as f32 / height as f32, screen)
        }
        _ => shown,
    };
    clamp(shown, screen)
}

/// `outputSize` — the size of the video in pixels, even in both directions as encoders want it. `None` when
/// nothing would be left.
pub fn output_size(options: &TakeOptions, region: Area, gui_scale: u32) -> Option<(u32, u32)> {
    let (width, height) = options.size.unwrap_or_else(|| {
        let pixels = region.size() * gui_scale as f32 * options.scale;
        (pixels.x as u32, pixels.y as u32)
    });
    let (width, height) = (width & !1, height & !1);
    (width >= 2 && height >= 2).then_some((width, height))
}

/// `zoom` — where the camera goes to show `target`. `has_room_below` for when something is drawn there.
pub fn zoom(target: Area, padding: f32, has_room_below: bool, home: Area, screen: Vec2) -> Area {
    let mut shown = target.grown(padding);
    if has_room_below {
        shown.max.y = shown.min.y + shown.size().y * ROOM_BELOW;
    }
    let home = home.size();
    clamp(fit_aspect(shown, home.x / home.y, screen), screen)
}

/// `fitAspect` — grows around its middle to that shape, and shrinks again as far as it is larger than the
/// screen.
fn fit_aspect(area: Area, aspect: f32, screen: Vec2) -> Area {
    let size = area.size().max(Vec2::splat(1e-3));
    let size = if size.x / size.y < aspect {
        Vec2::new(size.y * aspect, size.y)
    } else {
        Vec2::new(size.x, size.x / aspect)
    };
    let size = size * (screen / size).min_element().min(1.0);
    Area::new(area.center() - size / 2.0, size)
}

/// `clamp` — moved onto the screen, and only cut when it is larger.
fn clamp(area: Area, screen: Vec2) -> Area {
    let size = area.size().min(screen);
    Area::new(area.min.min(screen - size).max(Vec2::ZERO), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Vec2 = Vec2::new(960.0, 540.0);

    fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
        Area::new(Vec2::new(x, y), Vec2::new(width, height))
    }

    #[test]
    fn without_a_region_it_is_the_screen() {
        let options = TakeOptions::default();
        let shown = region(&options, None, SCREEN);
        assert_eq!(shown, area(0.0, 0.0, 960.0, 540.0));
        assert_eq!(output_size(&options, shown, 2), Some((1920, 1080)));
    }

    #[test]
    fn a_region_has_room_around_it_and_below() {
        let bare = TakeOptions {
            key_strip: false,
            ..TakeOptions::default()
        };
        let target = Some(area(100.0, 100.0, 200.0, 76.0));
        assert_eq!(
            region(&bare, target, SCREEN),
            area(88.0, 88.0, 224.0, 100.0)
        );
        // A row is 14 high, for a twentieth of 100 is less.
        let keys = TakeOptions::default();
        assert_eq!(
            region(&keys, target, SCREEN),
            area(88.0, 88.0, 224.0, 128.0)
        );
        let both = TakeOptions {
            burn_captions: Some("en".to_owned()),
            ..keys
        };
        let shown = region(&both, target, SCREEN);
        assert!((shown.size().y - 151.8).abs() < 1e-3);
        // At the edge it moves, and is not cut.
        let corner = region(&bare, Some(area(0.0, 500.0, 50.0, 40.0)), SCREEN);
        assert_eq!(corner, area(0.0, 476.0, 74.0, 64.0));
    }

    #[test]
    fn a_video_of_a_size_is_not_stretched() {
        let options = TakeOptions {
            size: Some((1281, 721)),
            key_strip: false,
            padding: 0.0,
            ..TakeOptions::default()
        };
        let shown = region(&options, Some(area(400.0, 200.0, 100.0, 100.0)), SCREEN);
        let size = shown.size();
        assert!((size.x / size.y - 1281.0 / 721.0).abs() < 1e-3 && size.y >= 100.0);
        assert_eq!(output_size(&options, shown, 2), Some((1280, 720)));
        let tiny = TakeOptions {
            scale: 0.001,
            ..TakeOptions::default()
        };
        assert_eq!(output_size(&tiny, shown, 1), None);
        let none = TakeOptions {
            size: Some((0, 5)),
            ..TakeOptions::default()
        };
        assert_eq!(region(&none, None, SCREEN), area(0.0, 0.0, 960.0, 540.0));
        assert_eq!(output_size(&none, shown, 1), None);
    }

    #[test]
    fn the_camera_keeps_its_shape_and_stays_on_the_screen() {
        let home = area(0.0, 0.0, 960.0, 540.0);
        let shown = zoom(area(900.0, 500.0, 40.0, 20.0), 16.0, true, home, SCREEN);
        let size = shown.size();
        assert!((size.x / size.y - 960.0 / 540.0).abs() < 1e-3);
        assert!(home.covers(shown) && shown.covers(area(900.0, 500.0, 40.0, 20.0)));
        assert_eq!(zoom(home, 16.0, false, home, SCREEN), home);
    }
}
