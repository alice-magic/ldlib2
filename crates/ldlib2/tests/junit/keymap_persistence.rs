//! `KeymapPersistenceTest` — the keymap in the settings file, which people edit and every editor shares.
//!
//! Java's test has a copy of the codec, for the one that is used "reaches into the editor UI and cannot be loaded
//! without a game". Here it is the type: [`Overrides`] is what is written.
//!
//! Not repeated: that a chord which is not there is left out, that an action without any is an empty entry, and
//! that this is read back the same. `editor::keymap::what_the_user_changed_is_kept_and_nothing_else` has it.

use ldlib2::editor::keymap::{Bindings, KeyChord, Keymap, Overrides};
use serde_json::{Value, from_value, json};

use crate::keymap::SAVE;

const F2: i32 = 291;
const W: i32 = 87;

fn read(saved: Value) -> Result<Overrides, String> {
    from_value(saved).map_err(|error| error.to_string())
}

/// `bindingsRoundTripThroughJson`, `aMissingFieldMeansUnbound` and `anEmptyKeymapWritesAnEmptyObject`.
#[test]
fn both_chords_are_written_and_one_that_is_missing_is_none() {
    let both = Bindings {
        primary: KeyChord::ctrl(W),
        secondary: KeyChord::key(F2),
    };
    let saved = json!({ SAVE: { "primary": "ctrl+w", "secondary": "f2" } });
    let overrides = Overrides::from([(SAVE.to_owned(), both)]);
    assert_eq!(json!(overrides), saved);
    assert_eq!(read(saved), Ok(overrides));

    let one = read(json!({ SAVE: { "primary": "ctrl+w" } })).unwrap();
    assert_eq!(one[SAVE], Bindings::of(KeyChord::ctrl(W)));
    assert_eq!(json!(Overrides::new()), json!({}));
}

/// `anEditorWritesBackTheEntriesItDoesNotKnow`.
#[test]
fn an_editor_writes_back_what_it_does_not_know() {
    let stored = json!({
        SAVE: { "primary": "ctrl+w" },
        "othermod:editor.frobnicate": { "primary": "f6" },
    });
    let keymap = Keymap::default();
    keymap.set_overrides(read(stored.clone()).unwrap());
    assert_eq!(json!(keymap.overrides()), stored);
}

/// `anUnreadableChordFailsItsOwnEntryRatherThanTheFile`, which says the one and asserts the other: the whole map
/// is refused. So it is here. The settings read entry by entry, with [`Bindings::read`], and lose just that one.
#[test]
fn a_chord_nobody_can_read_is_not_taken_for_another() {
    let entry = json!({ "primary": "ctrl+nonsense" });
    let error = read(json!({ SAVE: entry })).unwrap_err();
    assert!(error.contains("nonsense"), "{error}");
    assert_eq!(Bindings::read(&entry), None);
}
