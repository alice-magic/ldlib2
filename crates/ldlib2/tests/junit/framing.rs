//! `FramingTest` — what part of the screen a take shows.
//!
//! `keySpace` and `captionSpace` are private, as is `fitAspect`. What they do is seen in
//! [`region`] and [`zoom`], and [`key_height`] is a row of keys, of which there is room for two.
//!
//! Not repeated from `uitest::record::framing`: without a region it is the screen, the padding and the room below,
//! that a size gives its shape to what is shown, and that a video of nothing is refused.

use glam::Vec2;
use ldlib2::nodegraph::gui::Area;
use ldlib2::uitest::record::TakeOptions;
use ldlib2::uitest::record::framing::{key_height, output_size, region, zoom};

const SCREEN: Vec2 = Vec2::new(960.0, 540.0);
const WIDE: f32 = 16.0 / 9.0;

fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
    Area::new(Vec2::new(x, y), Vec2::new(width, height))
}

fn aspect(area: Area) -> f32 {
    area.size().x / area.size().y
}

fn bare() -> TakeOptions {
    TakeOptions {
        padding: 0.0,
        key_strip: false,
        ..TakeOptions::default()
    }
}

/// `theStripGrowsForABurnedCaptionAndGoesWithoutKeys`: it goes with either of the two.
#[test]
fn there_is_room_below_for_keys_that_are_shown_there() {
    let target = Some(area(100.0, 100.0, 200.0, 80.0));
    let height = |options: TakeOptions| region(&options, target, SCREEN).size().y;
    let plain = 80.0 + 24.0;
    let with_keys = height(TakeOptions::default());
    assert!((with_keys - plain - 2.0 * key_height(plain)).abs() < 1e-3);
    for without in [
        TakeOptions {
            keys: false,
            ..TakeOptions::default()
        },
        TakeOptions {
            key_strip: false,
            ..TakeOptions::default()
        },
    ] {
        assert!((height(without) - plain).abs() < 1e-3);
    }
}

/// `aFixedSizeGrowsTheRegionToItsAspectAroundTheCentre`.
#[test]
fn a_shape_is_grown_to_around_the_middle() {
    let options = TakeOptions {
        size: Some((1600, 900)),
        ..bare()
    };
    let shown = region(&options, Some(area(400.0, 200.0, 100.0, 100.0)), SCREEN);
    assert!((aspect(shown) - WIDE).abs() < 1e-4);
    assert!(shown.center().abs_diff_eq(Vec2::new(450.0, 250.0), 1e-3));
}

/// `aRegionNeverLeavesTheScreen`, `aRegionBiggerThanTheScreenShrinksKeepingItsAspect` and
/// `aDegenerateRegionStillGetsAnAspect`.
#[test]
fn whatever_the_target_is_a_part_of_the_screen_is_shown() {
    let screen = Area::new(Vec2::ZERO, SCREEN);
    let padded = TakeOptions {
        padding: 30.0,
        ..TakeOptions::default()
    };
    let shown = region(&padded, Some(area(-50.0, 500.0, 300.0, 100.0)), SCREEN);
    assert!(screen.covers(shown), "{shown:?}");

    let twice = TakeOptions {
        size: Some((200, 100)),
        ..bare()
    };
    for target in [
        area(0.0, 0.0, 2000.0, 100.0),
        area(10.0, 10.0, 0.0, 0.0),
        area(0.0, 0.0, 10.0, 4000.0),
    ] {
        let shown = region(&twice, Some(target), SCREEN);
        assert!((aspect(shown) - 2.0).abs() < 1e-3, "{shown:?}");
        assert!(screen.grown(1e-3).covers(shown), "{shown:?}");
    }
}

/// `theVideoIsAlwaysEvenSized`.
#[test]
fn a_video_has_no_odd_side() {
    let shown = area(0.0, 0.0, 100.4, 67.0);
    let sized = TakeOptions {
        size: Some((1601, 901)),
        ..TakeOptions::default()
    };
    assert_eq!(output_size(&sized, shown, 2), Some((1600, 900)));
    // 301.2 by 201, and half of that.
    let scaled = |scale| TakeOptions {
        scale,
        ..TakeOptions::default()
    };
    assert_eq!(output_size(&scaled(1.0), shown, 3), Some((300, 200)));
    assert_eq!(output_size(&scaled(0.5), shown, 3), Some((150, 100)));
}

/// `aZoomKeepsTheVideosAspectAndLeavesRoomBelowWhenAsked`.
#[test]
fn a_zoom_sees_more_when_something_is_drawn_below() {
    let home = area(0.0, 0.0, 1600.0, 900.0);
    let target = area(300.0, 200.0, 100.0, 60.0);
    let [plain, roomy] = [false, true].map(|room| zoom(target, 10.0, room, home, SCREEN));
    for shown in [plain, roomy] {
        assert!((aspect(shown) - WIDE).abs() < 1e-4);
        assert!(shown.covers(target.grown(9.99)), "{shown:?}");
    }
    assert!(roomy.size().y > plain.size().y);
}
