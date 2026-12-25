//! `KeyDisplay` — the keys a video shows, put together the way somebody watching reads them: a chord as
//! `Ctrl + Z`, typed text as one key that grows, and the same key again as a count.
//!
//! What a key is called is [`key_names`](crate::editor::keymap::chord::key_names), so the arrows are words
//! and not arrows. Java asks the keyboard for a key it has no name of its own for, and here that is its
//! number.

use std::time::Duration;

use super::super::input::{MOUSE_MIDDLE, MOUSE_RIGHT, modifier_name, name_of};

/// `APPEAR_NANOS`, while it fades in.
const APPEAR: Duration = Duration::from_millis(120);
/// `LINGER_NANOS` — how long it stays after it was last touched.
const LINGER: Duration = Duration::from_millis(1_500);
/// `FADE_NANOS`, while it fades out.
const FADE: Duration = Duration::from_millis(300);
/// `JOIN_NANOS` — within this, the next key belongs to the last.
const JOIN: Duration = Duration::from_millis(1_200);
/// `MAX_KEYS`.
const MAX_KEYS: usize = 4;
/// `TYPED_TAIL` — how much of a typed text is shown.
const TYPED_TAIL: usize = 28;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Modifiers that are held, with nothing pressed yet. With something it is a [`Kind::Chord`].
    Modifiers,
    Chord,
    Typed,
    Scroll,
}

#[derive(Clone, Debug)]
struct Key {
    kind: Kind,
    label: String,
    count: usize,
    created: Duration,
    updated: Duration,
}

/// A key as it is to be drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownKey {
    /// What is on it.
    pub text: String,
    /// How much of it is there, from 0 to 1.
    pub alpha: f32,
}

impl Key {
    fn text(&self) -> String {
        let length = self.label.chars().count();
        if self.kind == Kind::Typed && length > TYPED_TAIL {
            let tail = self.label.chars().skip(length - TYPED_TAIL + 1);
            return format!("…{}", tail.collect::<String>());
        }
        if self.count > 1 {
            return format!("{}  ×{}", self.label, self.count);
        }
        self.label.clone()
    }

    fn alpha(&self, now: Duration) -> f32 {
        let part = |of: Duration, whole: Duration| of.as_secs_f32() / whole.as_secs_f32();
        let appeared = part(now.saturating_sub(self.created), APPEAR).min(1.0);
        let faded = part((now - self.updated.min(now)).saturating_sub(LINGER), FADE);
        appeared * (1.0 - faded).max(0.0)
    }
}

/// `KeyDisplay`. Times are of the video.
#[derive(Clone, Debug, Default)]
pub struct KeyDisplay {
    keys: Vec<Key>,
    /// The modifiers that are held.
    held: Vec<&'static str>,
}

impl KeyDisplay {
    /// `visible` — what shows now, the oldest first.
    pub fn visible(&self, now: Duration) -> Vec<ShownKey> {
        let gone = LINGER + FADE;
        let keys = self.keys.iter();
        let keys = keys.filter(|key| now.saturating_sub(key.updated) < gone);
        keys.map(|key| ShownKey {
            text: key.text(),
            alpha: key.alpha(now),
        })
        .collect()
    }

    /// `mouseDown` — only shows with a modifier, for the pointer shows the rest.
    pub fn mouse_down(&mut self, button: i32, now: Duration) {
        let name = match button {
            MOUSE_RIGHT => "Right Click",
            MOUSE_MIDDLE => "Middle Click",
            _ => "Click",
        };
        if let Some(last) = self.last(Kind::Modifiers) {
            last.label += " + ";
            last.label += name;
            last.updated = now;
        }
    }

    /// `scroll`.
    pub fn scroll(&mut self, amount: f32, now: Duration) {
        let label = if amount > 0.0 {
            "Scroll ↑"
        } else {
            "Scroll ↓"
        };
        self.push(Kind::Scroll, label.to_owned(), now);
    }

    /// `keyDown`.
    pub fn key_down(&mut self, key: i32, now: Duration) {
        if let Some(modifier) = modifier_name(key) {
            if !self.held.contains(&modifier) {
                self.held.push(modifier);
            }
            let label = self.modifiers().join(" + ");
            match self.last(Kind::Modifiers) {
                Some(last) if now.saturating_sub(last.updated) < JOIN => {
                    last.label = label;
                    last.updated = now;
                }
                _ => self.push(Kind::Modifiers, label, now),
            }
            return;
        }
        if !self.held.is_empty() && self.last(Kind::Modifiers).is_some() {
            self.keys.pop();
        }
        let name = name_of(key);
        let mut parts = self.modifiers();
        parts.push(&name);
        let label = parts.join(" + ");
        self.push(Kind::Chord, label, now);
    }

    /// `keyUp`.
    pub fn key_up(&mut self, key: i32) {
        let modifier = modifier_name(key);
        self.held.retain(|held| Some(*held) != modifier);
    }

    /// `charTyped`.
    pub fn char_typed(&mut self, character: char, now: Duration) {
        match self.last(Kind::Typed) {
            Some(last) if now.saturating_sub(last.updated) < JOIN => {
                last.label.push(character);
                last.updated = now;
            }
            _ => self.push(Kind::Typed, character.to_string(), now),
        }
    }

    /// The last key, if it is of that kind.
    fn last(&mut self, kind: Kind) -> Option<&mut Key> {
        self.keys.last_mut().filter(|key| key.kind == kind)
    }

    /// The modifiers that are held, in the order they are written in.
    fn modifiers(&self) -> Vec<&str> {
        let order = ["Ctrl", "Shift", "Alt", "Win"];
        let held = order.into_iter().filter(|name| self.held.contains(name));
        held.collect()
    }

    fn push(&mut self, kind: Kind, label: String, now: Duration) {
        let counts = matches!(kind, Kind::Chord | Kind::Scroll);
        if let Some(last) = self.last(kind)
            && counts
            && last.label == label
            && now.saturating_sub(last.updated) < JOIN
        {
            last.count += 1;
            last.updated = now;
            return;
        }
        self.keys.push(Key {
            kind,
            label,
            count: 1,
            created: now,
            updated: now,
        });
        let extra = self.keys.len().saturating_sub(MAX_KEYS);
        self.keys.drain(..extra);
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::input::{LEFT_CONTROL, LEFT_SHIFT, MOUSE_LEFT};
    use super::*;
    use crate::gui::ui::elements::edit::keys;

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn texts(display: &KeyDisplay, ms: u64) -> Vec<String> {
        let shown = display.visible(at(ms)).into_iter();
        shown.map(|key| key.text).collect()
    }

    #[test]
    fn a_chord_is_one_key_and_again_is_a_count() {
        let mut display = KeyDisplay::default();
        display.key_down(LEFT_SHIFT, at(0));
        display.key_down(LEFT_CONTROL, at(50));
        assert_eq!(texts(&display, 60), ["Ctrl + Shift"]);
        display.key_down(90, at(100));
        display.key_up(90);
        display.key_down(90, at(200));
        assert_eq!(texts(&display, 210), ["Ctrl + Shift + Z  ×2"]);
        display.key_up(LEFT_SHIFT);
        display.key_up(LEFT_CONTROL);
        display.key_down(keys::ENTER, at(300));
        assert_eq!(texts(&display, 310), ["Ctrl + Shift + Z  ×2", "Enter"]);
    }

    #[test]
    fn typed_text_grows_and_shows_its_end() {
        let mut display = KeyDisplay::default();
        for (i, c) in "a text that is longer than what fits".chars().enumerate() {
            display.char_typed(c, at(i as u64 * 100));
        }
        let end = "…at is longer than what fits";
        assert_eq!(end.chars().count(), TYPED_TAIL);
        assert_eq!(texts(&display, 3_600), [end]);
        display.char_typed('!', at(9_000));
        assert_eq!(texts(&display, 9_000), ["!"], "too late to belong to it");
    }

    #[test]
    fn a_click_shows_with_a_modifier_only() {
        let mut display = KeyDisplay::default();
        display.mouse_down(MOUSE_LEFT, at(0));
        assert!(texts(&display, 0).is_empty());
        display.key_down(LEFT_SHIFT, at(0));
        display.mouse_down(MOUSE_RIGHT, at(10));
        assert_eq!(texts(&display, 20), ["Shift + Right Click"]);
    }

    #[test]
    fn a_key_comes_and_goes_and_there_are_never_many() {
        let mut display = KeyDisplay::default();
        assert!(display.visible(at(0)).is_empty());
        display.scroll(1.0, at(0));
        let alpha = |display: &KeyDisplay, ms| display.visible(at(ms)).first().map(|key| key.alpha);
        assert_eq!(alpha(&display, 0), Some(0.0));
        assert_eq!(alpha(&display, 60), Some(0.5));
        assert_eq!(alpha(&display, 1_500), Some(1.0));
        assert!((alpha(&display, 1_650).unwrap() - 0.5).abs() < 1e-5);
        assert_eq!(alpha(&display, 1_800), None);
        for key in 65..75 {
            display.key_down(key, at(2_000));
        }
        assert_eq!(texts(&display, 2_100), ["G", "H", "I", "J"]);
    }
}
