//! `KeyDisplayTest` — the keys a video shows.
//!
//! `keysWithoutANameOfTheirOwnAskTheLayout` asserts that the game is asked what a semicolon is called. Nobody is
//! asked here: the names are those of [`key_names`](ldlib2::editor::keymap::chord::key_names), which has one for it,
//! so what a keyboard of another country has there is not shown. The header of `uitest::record::key_display` says
//! so.
//!
//! Not repeated from there: chords and how often, typed text and its end, a click with a modifier, that a modifier
//! which was let go is gone, that keys fade, and that there are never many.

use std::time::Duration;

use ldlib2::uitest::record::key_display::KeyDisplay;

const SEMICOLON: i32 = 59;
/// A key between two letters that only some keyboards have, `GLFW_KEY_WORLD_1`.
const WORLD_1: i32 = 161;

fn at(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn shown(display: &KeyDisplay, ms: u64) -> Vec<String> {
    let keys = display.visible(at(ms)).into_iter();
    keys.map(|key| key.text).collect()
}

/// `scrollingCountsNotches`.
#[test]
fn notches_the_same_way_are_counted() {
    let mut display = KeyDisplay::default();
    display.scroll(-1.0, at(0));
    display.scroll(-1.0, at(100));
    display.scroll(1.0, at(200));
    assert_eq!(shown(&display, 250), ["Scroll ↓  ×2", "Scroll ↑"]);
}

/// `keysWithoutANameOfTheirOwnAskTheLayout`, as it is here.
#[test]
fn a_key_without_a_name_is_a_number() {
    let mut display = KeyDisplay::default();
    display.key_down(SEMICOLON, at(0));
    display.key_down(WORLD_1, at(10));
    assert_eq!(shown(&display, 10), [";", "Key 161"]);
}
