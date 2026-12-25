//! `KeyChordTest` — a chord as text. "It has to survive a round trip, and it has to refuse input it cannot represent
//! rather than silently binding the wrong key."
//!
//! `matches` is of the [`Bindings`] here, which have one chord or two.
//!
//! `modifiersOutsideTheThreeAreDropped` cannot go wrong: [`Modifiers`] has three.
//!
//! Not repeated: the text of the file for ctrl and shift, reading in any order and case, what cannot be read, a
//! modifier on its own, and that every key has a name that leads back to it. `editor::keymap::chord` has these.

use ldlib2::editor::keymap::{Bindings, KeyChord};
use ldlib2::gui::ui::elements::edit::keys;
use ldlib2::gui::ui::widget::Modifiers;

const S: i32 = 83;
const F4: i32 = 293;
const F5: i32 = 294;
const KEYPAD_ADD: i32 = 334;

/// `chordsRoundTripThroughTheirTextForm` and `theTextFormIsTheOneWrittenIntoTheSettingsFile`.
#[test]
fn a_chord_is_written_with_its_modifiers_in_order() {
    let all = Modifiers {
        shift: true,
        ctrl: true,
        alt: true,
    };
    for (chord, text) in [
        (KeyChord::ctrl(S), "ctrl+s"),
        (KeyChord::ctrl(S).with_alt(), "ctrl+alt+s"),
        (KeyChord::key(F4).with_alt(), "alt+f4"),
        (KeyChord::key(keys::DELETE), "delete"),
        (KeyChord::key(keys::KEYPAD_ENTER), "kp_enter"),
        (KeyChord::key(KEYPAD_ADD), "kp_add"),
        (KeyChord::new(keys::TAB, all), "ctrl+shift+alt+tab"),
        (KeyChord::UNBOUND, ""),
    ] {
        assert_eq!(chord.serialize_text(), text);
        assert_eq!(KeyChord::parse(text), Some(chord), "{text}");
    }
}

/// `matchingIsExactAboutModifiers`.
#[test]
fn save_is_not_save_as() {
    let save = Bindings::of(KeyChord::ctrl(S));
    assert!(save.matches(KeyChord::ctrl(S)));
    for other in [
        KeyChord::ctrl(S).with_shift(),
        KeyChord::key(S),
        KeyChord::ctrl(65),
        KeyChord::UNBOUND,
    ] {
        assert!(!save.matches(other), "{other}");
    }
    assert!(!Bindings::default().matches(KeyChord::UNBOUND));
}

/// `displayStringsReadLikeTheKeyboard`.
#[test]
fn a_chord_is_shown_as_it_is_on_the_keyboard() {
    for (chord, shown) in [
        (KeyChord::ctrl(S).with_shift(), "Ctrl+Shift+S"),
        (KeyChord::key(keys::DELETE), "Delete"),
        (KeyChord::key(keys::KEYPAD_ENTER), "Num Enter"),
        (KeyChord::key(F5), "F5"),
        (KeyChord::UNBOUND, ""),
    ] {
        assert_eq!(chord.shown(), shown);
    }
}
