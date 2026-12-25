//! `uitest.input` — the pointer and the keyboard of a scenario.
//!
//! Java has a driver with nine methods, a listener with six that hears of each, and an override of what the
//! system says about the cursor, the keys and the clipboard. An event is a value here, [`InputEvent`], and
//! [`Input::deliver`] is the only thing done with one. So hearing of them is keeping a copy, and a
//! [recording](super::record::Recording) is a list that can be delivered again.
//!
//! # What was dropped
//!
//! - `RealInputDriver`, see [`super::config`].
//! - `WindowInput`, for a UI in a window of its own. Deliver to that UI: this one has no screen in between.
//! - `CursorState`, `KeyState`, `RawInputGate` and `CursorOverlay`. Nothing here asks the system, so there is
//!   nothing to stand in for. `PrivateClipboard` is [`HarnessGame`](super::HarnessGame).
//! - `placeCursor` and `syncHover`: [`ModularUI`] looks for what is under the pointer by itself, with every
//!   event.
//! - `dragTo`, which is a move while a button is down, and `Keys.scanCodeOf`, which asks the keyboard.
//! - The constants of `Keys`. Those are in [`keys`](crate::gui::ui::elements::edit::keys), and their names in
//!   [`key_names`].

use std::path::PathBuf;
use std::time::Instant;

use glam::Vec2;
use serde::{Deserialize, Serialize};

use super::target::at_path;
use crate::editor::keymap::chord::key_names;
use crate::gui::ui::widget::{Modifiers, ModularUI};

/// `GLFW_MOUSE_BUTTON_LEFT`.
pub const MOUSE_LEFT: i32 = 0;
/// `GLFW_MOUSE_BUTTON_RIGHT`.
pub const MOUSE_RIGHT: i32 = 1;
/// `GLFW_MOUSE_BUTTON_MIDDLE`.
pub const MOUSE_MIDDLE: i32 = 2;

/// `GLFW_KEY_LEFT_SHIFT`.
pub const LEFT_SHIFT: i32 = 340;
/// `GLFW_KEY_LEFT_CONTROL`.
pub const LEFT_CONTROL: i32 = 341;
/// `GLFW_KEY_LEFT_ALT`.
pub const LEFT_ALT: i32 = 342;
/// How much further the number of a key on the right is.
const RIGHT_HAND: i32 = 4;

/// `PARKED` — where the pointer is before it is first moved: far enough out that nothing is hovered. The
/// corner of the screen would be on a tab or a menu bar.
const PARKED: Vec2 = Vec2::splat(-10_000.0);

/// `InputListener` — one thing done with the mouse or the keyboard. Buttons and the wheel are where the
/// pointer is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputEvent {
    /// `moveTo` and `dragTo`, to a point of the screen.
    Move(Vec2),
    /// `mouseDown`.
    Press(i32),
    /// `mouseUp`.
    Release(i32),
    /// `scroll`, by this much to the side and up.
    Scroll(Vec2),
    /// `keyDown`, by the number GLFW has for the key.
    KeyDown(i32),
    /// `keyUp`.
    KeyUp(i32),
    /// `charTyped`.
    Char(char),
    /// `onFilesDrop`.
    Files(Vec<PathBuf>),
    /// `requestFocus`, of the element at a [path](super::target::path_of), and `clearFocus` with none. No
    /// user does this, but scenarios do, and what is typed after it goes there.
    Focus(Option<String>),
}

/// `InputDriver` — where the pointer of a scenario is, and which keys it holds.
#[derive(Clone, Debug)]
pub struct Input {
    cursor: Vec2,
    held: Vec<i32>,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            cursor: PARKED,
            held: Vec::new(),
        }
    }
}

impl Input {
    /// `cursorX` and `cursorY`. Negative until the first [`InputEvent::Move`].
    pub fn cursor(&self) -> Vec2 {
        self.cursor
    }

    /// `heldModifiers`.
    pub fn modifiers(&self) -> Modifiers {
        let holds = |key| self.held.contains(&key) || self.held.contains(&(key + RIGHT_HAND));
        Modifiers {
            shift: holds(LEFT_SHIFT),
            ctrl: holds(LEFT_CONTROL),
            alt: holds(LEFT_ALT),
        }
    }

    /// Does it to `ui`. True when an element listened.
    ///
    /// A key counts as held before the UI hears that it went down, and until after it heard that it went
    /// up: a listener may ask for the very key it is told about.
    pub fn deliver(&mut self, ui: &ModularUI, event: &InputEvent, now: Instant) -> bool {
        if let InputEvent::KeyDown(key) = event
            && !self.held.contains(key)
        {
            self.held.push(*key);
        }
        let modifiers = self.modifiers();
        ui.set_modifiers(modifiers);
        match event {
            InputEvent::Move(to) => {
                self.cursor = *to;
                ui.mouse_moved(*to)
            }
            InputEvent::Press(button) => ui.mouse_pressed(self.cursor, *button),
            InputEvent::Release(button) => ui.mouse_released(self.cursor, *button, now),
            InputEvent::Scroll(by) => ui.mouse_scrolled(self.cursor, *by),
            InputEvent::KeyDown(key) => ui.key_pressed(*key, 0, modifiers),
            InputEvent::KeyUp(key) => {
                let is_heard = ui.key_released(*key, 0, modifiers);
                self.held.retain(|held| held != key);
                ui.set_modifiers(self.modifiers());
                is_heard
            }
            InputEvent::Char(character) => ui.char_typed(*character),
            InputEvent::Files(files) => ui.files_dropped(self.cursor, files.clone()),
            InputEvent::Focus(path) => {
                let element = path.as_deref().and_then(|path| at_path(ui, path));
                ui.request_focus(element.as_ref());
                element.is_some()
            }
        }
    }
}

/// `Keys.modifierKeysOf` — the keys to hold for these, for a listener asks what is held.
pub(super) fn modifier_keys(modifiers: Modifiers) -> Vec<i32> {
    let keys = [
        (modifiers.ctrl, LEFT_CONTROL),
        (modifiers.shift, LEFT_SHIFT),
        (modifiers.alt, LEFT_ALT),
    ];
    let held = keys.into_iter().filter(|(is_held, _)| *is_held);
    held.map(|(_, key)| key).collect()
}

/// The name of a modifier, of either side.
pub(super) fn modifier_name(key: i32) -> Option<&'static str> {
    Some(match key {
        340 | 344 => "Shift",
        341 | 345 => "Ctrl",
        342 | 346 => "Alt",
        343 | 347 => "Win",
        _ => return None,
    })
}

/// `Keys.nameOf`.
pub(super) fn name_of(key: i32) -> String {
    let modifier = modifier_name(key).map(str::to_owned);
    let name = modifier.or_else(|| Some(key_names(key)?.1));
    name.unwrap_or_else(|| format!("Key {key}"))
}

/// `Keys.describe` — `Ctrl+Shift+Z`.
pub(super) fn describe(key: i32, modifiers: Modifiers) -> String {
    let held = modifier_keys(modifiers).into_iter();
    let names: Vec<_> = held.chain([key]).map(name_of).collect();
    names.join("+")
}

/// `Keys.isPrintable` — whether typing it is a [`InputEvent::Char`], and not a key.
pub(super) fn is_printable(character: char) -> bool {
    !character.is_control()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::widget::{EventKind, UIEvent};
    use crate::math::Size;
    use crate::uitest::Stage;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A UI of one focused box, and what it heard.
    fn listening(kinds: &[EventKind]) -> (ModularUI, Rc<RefCell<Vec<UIEvent>>>) {
        let stage = Stage::new(());
        let xml = r#"<ui><root style="width: 100; height: 100; focusable: true"/></ui>"#;
        let ui = ModularUI::new(stage.load(xml).unwrap(), Instant::now());
        ui.init(Size::of(100, 100));
        ui.root().set_focusable(true);
        ui.request_focus(Some(ui.root()));
        let heard: Rc<RefCell<Vec<UIEvent>>> = Rc::default();
        for kind in kinds {
            let heard = Rc::clone(&heard);
            let hear = move |event: &mut UIEvent| heard.borrow_mut().push(event.clone());
            ui.root().on(*kind, hear);
        }
        (ui, heard)
    }

    #[test]
    fn a_held_key_modifies_what_comes_after_it() {
        let kinds = [EventKind::KeyDown, EventKind::KeyUp, EventKind::MouseDown];
        let (ui, heard) = listening(&kinds);
        let mut input = Input::default();
        for event in [
            InputEvent::Move(Vec2::splat(50.0)),
            InputEvent::KeyDown(LEFT_SHIFT + RIGHT_HAND),
            InputEvent::KeyDown(LEFT_SHIFT + RIGHT_HAND),
            InputEvent::Press(MOUSE_RIGHT),
            InputEvent::KeyUp(LEFT_SHIFT + RIGHT_HAND),
            InputEvent::Press(MOUSE_LEFT),
        ] {
            input.deliver(&ui, &event, Instant::now());
        }
        let heard = heard.take();
        let shifts: Vec<_> = heard.iter().map(|event| event.modifiers.shift).collect();
        assert_eq!(shifts, [true, true, true, true, false]);
        assert_eq!(heard[2].button, MOUSE_RIGHT);
        assert_eq!(input.modifiers(), Modifiers::default());
    }

    #[test]
    fn nothing_is_under_a_pointer_that_was_never_moved() {
        let (ui, heard) = listening(&[EventKind::MouseDown]);
        let mut input = Input::default();
        assert!(!input.deliver(&ui, &InputEvent::Press(MOUSE_LEFT), Instant::now()));
        assert!(heard.take().is_empty() && ui.hovered().is_none());
        assert!(input.cursor().x < 0.0);
    }

    #[test]
    fn keys_have_names() {
        let modifiers = Modifiers {
            shift: true,
            ctrl: true,
            alt: false,
        };
        assert_eq!(describe(90, modifiers), "Ctrl+Shift+Z");
        assert_eq!(describe(LEFT_ALT, Modifiers::default()), "Alt");
        assert_eq!(name_of(9999), "Key 9999");
        assert!(is_printable('é') && !is_printable('\n') && !is_printable('\u{7f}'));
    }

    #[test]
    fn an_event_is_saved_and_comes_back() {
        let events = vec![
            InputEvent::Move(Vec2::new(1.5, 2.0)),
            InputEvent::Press(0),
            InputEvent::Char('é'),
            InputEvent::Files(vec!["a.png".into()]),
        ];
        let saved = serde_json::to_string(&events).unwrap();
        assert!(saved.starts_with(r#"[{"move":[1.5,2.0]},{"press":0}"#));
        let read: Vec<InputEvent> = serde_json::from_str(&saved).unwrap();
        assert_eq!(read, events);
    }
}
