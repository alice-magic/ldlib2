//! `KeyChord` and `KeyNames` — one key and the modifiers held with it, and what keys are called.
//!
//! The names are this library's own and not GLFW's numbers, for they are in the settings file, where
//! somebody may read them. Java has three maps for them. Here they are one function from a key to its two
//! names, and the way back is a search: a chord is read from a file once.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::gui::ui::elements::edit::keys;
use crate::gui::ui::widget::Modifiers;

/// The keys whose names do not follow from their number: that, how it is stored, and how it is shown.
const NAMED: [(i32, &str, &str); 39] = [
    (330, "kp_decimal", "Num ."),
    (331, "kp_divide", "Num /"),
    (332, "kp_multiply", "Num *"),
    (333, "kp_subtract", "Num -"),
    (334, "kp_add", "Num +"),
    (keys::KEYPAD_ENTER, "kp_enter", "Num Enter"),
    (336, "kp_equal", "Num ="),
    (keys::SPACE, "space", "Space"),
    (39, "apostrophe", "'"),
    (44, "comma", ","),
    (45, "minus", "-"),
    (46, "period", "."),
    (keys::SLASH, "slash", "/"),
    (59, "semicolon", ";"),
    (61, "equal", "="),
    (91, "left_bracket", "["),
    (92, "backslash", "\\"),
    (93, "right_bracket", "]"),
    (96, "grave_accent", "`"),
    (keys::ESCAPE, "escape", "Esc"),
    (keys::ENTER, "enter", "Enter"),
    (keys::TAB, "tab", "Tab"),
    (keys::BACKSPACE, "backspace", "Backspace"),
    (260, "insert", "Insert"),
    (keys::DELETE, "delete", "Delete"),
    (keys::RIGHT, "right", "Right"),
    (keys::LEFT, "left", "Left"),
    (keys::DOWN, "down", "Down"),
    (keys::UP, "up", "Up"),
    (keys::PAGE_UP, "page_up", "Page Up"),
    (keys::PAGE_DOWN, "page_down", "Page Down"),
    (keys::HOME, "home", "Home"),
    (keys::END, "end", "End"),
    (280, "caps_lock", "Caps Lock"),
    (281, "scroll_lock", "Scroll Lock"),
    (282, "num_lock", "Num Lock"),
    (283, "print_screen", "Print Screen"),
    (284, "pause", "Pause"),
    (348, "menu", "Menu"),
];

/// `nameOf` and `displayOf` — how a key is stored, and how it is shown. `None` for a modifier, and for a
/// key there is no name for.
pub fn key_names(key: i32) -> Option<(String, String)> {
    let same = |name: String| (name.to_ascii_lowercase(), name);
    match key {
        // GLFW numbers these as ASCII does.
        48..=57 | 65..=90 => {
            let letter = char::from(u8::try_from(key).ok()?);
            Some(same(letter.to_string()))
        }
        290..=314 => Some(same(format!("F{}", key - 289))),
        320..=329 => {
            let digit = key - 320;
            Some((format!("kp_{digit}"), format!("Num {digit}")))
        }
        _ => {
            let (_, name, shown) = NAMED.iter().find(|(own, ..)| *own == key)?;
            Some(((*name).to_owned(), (*shown).to_owned()))
        }
    }
}

/// `codeOf` — the key with that stored name.
pub fn key_of(name: &str) -> Option<i32> {
    let name = name.to_ascii_lowercase();
    (0..=348).find(|key| key_names(*key).is_some_and(|(own, _)| own == name))
}

/// `isModifier` — shift, control, alt and the one between them, of either side.
pub fn is_modifier(key: i32) -> bool {
    (340..=347).contains(&key)
}

/// `KeyChord` — what a user presses to do something. The default is `UNBOUND`, no key at all.
///
/// The modifiers have to be exactly these: `Ctrl+S` is not `Ctrl+Shift+S`. Its text, `ctrl+shift+s`, is
/// how it is saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct KeyChord(Option<(i32, Modifiers)>);

impl KeyChord {
    /// `UNBOUND`.
    pub const UNBOUND: Self = Self(None);

    /// `new KeyChord(key, modifiers)`. A modifier alone is no chord, and neither is a key without a
    /// name, which could not be saved.
    pub fn new(key: i32, modifiers: Modifiers) -> Self {
        Self(key_names(key).map(|_| (key, modifiers)))
    }

    /// `KeyChord.key`.
    pub fn key(key: i32) -> Self {
        Self::new(key, Modifiers::default())
    }

    /// `KeyChord.ctrl`. The others are this and [`Self::with_shift`] or [`Self::with_alt`].
    pub fn ctrl(key: i32) -> Self {
        Self::key(key).with(|held| held.ctrl = true)
    }

    /// The same, with shift.
    pub fn with_shift(self) -> Self {
        self.with(|held| held.shift = true)
    }

    /// The same, with alt.
    pub fn with_alt(self) -> Self {
        self.with(|held| held.alt = true)
    }

    fn with(self, hold: impl FnOnce(&mut Modifiers)) -> Self {
        Self(self.0.map(|(key, mut held)| {
            hold(&mut held);
            (key, held)
        }))
    }

    /// `isBound`.
    pub fn is_bound(&self) -> bool {
        self.0.is_some()
    }

    /// Whether it is [`Self::UNBOUND`].
    pub fn is_unbound(&self) -> bool {
        self.0.is_none()
    }

    /// `parse` — with the modifiers in any order and any case. Nothing at all is [`Self::UNBOUND`], and
    /// `None` is for a name no key has.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return Some(Self::UNBOUND);
        }
        let (held, key) = text.rsplit_once('+').unwrap_or(("", text));
        let mut chord = Self::key(key_of(key.trim())?);
        for modifier in held.split('+').filter(|_| !held.is_empty()) {
            chord = match modifier.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "cmd" | "command" => chord.with(|held| held.ctrl = true),
                "shift" => chord.with_shift(),
                "alt" | "option" => chord.with_alt(),
                _ => return None,
            };
        }
        Some(chord)
    }

    /// The names of the modifiers in it and of its key, picked from the two each has.
    fn join(&self, pick: impl Fn((String, String)) -> String) -> String {
        let Some((key, held)) = self.0 else {
            return String::new();
        };
        let modifiers = [
            (held.ctrl, "Ctrl"),
            (held.shift, "Shift"),
            (held.alt, "Alt"),
        ];
        let modifiers = modifiers.into_iter().filter(|(is_held, _)| *is_held);
        let modifiers = modifiers.map(|(_, name)| (name.to_ascii_lowercase(), name.to_owned()));
        let names: Vec<_> = modifiers.chain(key_names(key)).map(pick).collect();
        names.join("+")
    }

    /// `serialize` — `ctrl+shift+s`, in that order. Empty for none.
    pub fn serialize_text(&self) -> String {
        self.join(|(stored, _)| stored)
    }

    /// `toDisplayString` — `Ctrl+Shift+S`. Empty for none.
    pub fn shown(&self) -> String {
        self.join(|(_, shown)| shown)
    }
}

/// `toString`.
impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_bound() {
            f.write_str(&self.shown())
        } else {
            f.write_str("Unbound")
        }
    }
}

impl From<KeyChord> for String {
    fn from(chord: KeyChord) -> Self {
        chord.serialize_text()
    }
}

impl TryFrom<String> for KeyChord {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        Self::parse(&text).ok_or_else(|| format!("Not a key chord: {text}"))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    const S: i32 = 83;

    #[test]
    fn every_key_has_a_name_that_leads_back_to_it() {
        let named: Vec<_> = (0..=400)
            .filter_map(|key| Some((key, key_names(key)?)))
            .collect();
        // Letters, digits, F1 to F25, the digits of the number pad, and those with a name.
        assert_eq!(named.len(), 26 + 10 + 25 + 10 + 39);
        let names: HashSet<_> = named.iter().map(|(_, (name, _))| name).collect();
        assert_eq!(names.len(), named.len());
        for (key, (name, _)) in &named {
            assert_eq!(key_of(name), Some(*key), "{name}");
            assert!(!is_modifier(*key));
        }
        let shown = |key| key_names(key).unwrap().1;
        assert_eq!(
            (shown(S), shown(290), shown(314)),
            ("S".into(), "F1".into(), "F25".into())
        );
        assert_eq!(shown(325), "Num 5");
    }

    #[test]
    fn a_chord_is_written_and_read_again() {
        let chord = KeyChord::ctrl(S).with_shift();
        assert_eq!(chord.serialize_text(), "ctrl+shift+s");
        assert_eq!(chord.to_string(), "Ctrl+Shift+S");
        let alt = KeyChord::key(keys::PAGE_DOWN).with_alt();
        for chord in [chord, alt, KeyChord::key(334), KeyChord::UNBOUND] {
            assert_eq!(KeyChord::parse(&chord.serialize_text()), Some(chord));
            let saved = serde_json::to_string(&chord).unwrap();
            assert_eq!(serde_json::from_str::<KeyChord>(&saved).unwrap(), chord);
        }
        assert_eq!(KeyChord::parse(" Shift + CMD+s "), Some(chord));
        assert_eq!(KeyChord::parse("  "), Some(KeyChord::UNBOUND));
        for wrong in ["+", "ctrl+", "hyper+s", "ctrl+nothing", "ctrl", "s+ctrl"] {
            assert_eq!(KeyChord::parse(wrong), None, "{wrong}");
        }
        assert!(serde_json::from_str::<KeyChord>("\"ctrl+nothing\"").is_err());
        assert_eq!(KeyChord::UNBOUND.to_string(), "Unbound");
    }

    #[test]
    fn a_modifier_alone_is_no_chord() {
        for key in 340..=347 {
            assert!(is_modifier(key));
            assert!(KeyChord::ctrl(key).is_unbound());
        }
        assert!(KeyChord::key(-1).is_unbound() && KeyChord::key(161).is_unbound());
        // And stays none, whatever is held.
        assert_eq!(KeyChord::UNBOUND.with_shift(), KeyChord::UNBOUND);
        assert_ne!(KeyChord::key(S), KeyChord::ctrl(S));
    }
}
