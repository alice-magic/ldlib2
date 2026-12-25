//! `PacingTest` — how long a person would take.
//!
//! `everyBeatStaysInItsRange` asserts ranges that are in two places in Java. Here the constant is the range, and
//! that what is drawn is in it is tested in `uitest::record::pacing`, as is that a seed gives one rhythm.

use ldlib2::uitest::record::pacing::{DOUBLE_CLICK_GAP, QUICK_HOLD, before_char, draw};
use ldlib2::utils::Rng;

/// `aDoubleClickFitsInsideTheThreeHundredMillisecondWindow`: with room for frames, and for the UI to settle.
#[test]
fn a_double_click_is_quick_enough_to_be_one() {
    let mut rng = Rng::from_seed(11);
    for _ in 0..500 {
        let between = draw(&QUICK_HOLD, &mut rng) + draw(&DOUBLE_CLICK_GAP, &mut rng);
        assert!(between < 200, "{between}");
    }
}

/// `typingPausesAfterSpacesAndPunctuation`.
#[test]
fn a_word_takes_a_moment_and_a_sentence_another() {
    let mut rng = Rng::from_seed(5);
    let mut after = |previous| -> u64 {
        let gaps = (0..300).map(|_| before_char(Some(previous), &mut rng));
        gaps.sum()
    };
    let (letter, space, stop) = (after('a'), after(' '), after('.'));
    assert!(letter < space && space < stop, "{letter} {space} {stop}");
}
