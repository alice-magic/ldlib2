//! The input half of `ScenarioBuilder` — clicking, dragging and typing.
//!
//! Each is one step. What Java makes several of, for each part of a gesture needs a frame of its own, is one
//! after another in here with a frame in between.
//!
//! A gesture is aimed at a [`Target`]: a selector, an element, or a point. `ScenarioBuilder` has a method for
//! each of these and a third that takes a function, since what is looked for is not there yet when a step is
//! made.
//!
//! # Deviations
//!
//! - What goes down on a target comes up at the same place, wherever the target is by then. Java looks for it
//!   again if it was named by a selector, so a button that is gone once pressed is an error there.
//! - An element is looked at like a selector: one that cannot be hit is an error. Java aims at it regardless.

use glam::Vec2;

use super::context::TestContext;
use super::input::{
    InputEvent, LEFT_SHIFT, MOUSE_LEFT, MOUSE_MIDDLE, MOUSE_RIGHT, describe, is_printable,
    modifier_keys, name_of,
};
use super::record::pacing::{self, CursorPath, Move, Pause};
use super::report::{Failure, StepKind, TargetInfo};
use super::target::{bounds_of, label_of, path_of};
use crate::gui::ui::elements::edit::keys;
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::widget::{Modifiers, UIElement};
use std::path::PathBuf;

/// How often a pointer that travels follows a target that moved meanwhile.
const CORRECTIONS: usize = 2;
/// How much longer a hand takes that carries something.
const CARRYING: f32 = 1.3;
/// The `A` of ctrl+A.
const KEY_A: i32 = 65;

/// Where a gesture goes.
#[derive(Clone, Debug)]
pub struct Aim {
    /// The point.
    pub at: Vec2,
    /// The shorter side of what is there.
    pub size: f32,
    /// What is there, if it was asked for.
    pub element: Option<UIElement>,
}

/// Something to aim at.
pub trait Target {
    /// Where it is now.
    ///
    /// # Errors
    ///
    /// When it is not there, or a click on it would not reach it.
    fn aim(&self, context: &mut TestContext) -> Result<Aim, Failure>;

    /// What to call it.
    fn name(&self) -> String;
}

impl Target for &str {
    fn aim(&self, context: &mut TestContext) -> Result<Aim, Failure> {
        let element = context.el(self)?;
        aim_at(context, element, self)
    }

    fn name(&self) -> String {
        (*self).to_owned()
    }
}

impl Target for &UIElement {
    fn aim(&self, context: &mut TestContext) -> Result<Aim, Failure> {
        aim_at(context, (*self).clone(), &self.name())
    }

    fn name(&self) -> String {
        label_of(self)
    }
}

/// Any point of the screen, whatever is there.
impl Target for Vec2 {
    fn aim(&self, _: &mut TestContext) -> Result<Aim, Failure> {
        Ok(Aim {
            at: *self,
            size: 0.0,
            element: None,
        })
    }

    fn name(&self) -> String {
        format!("({:.0}, {:.0})", self.x, self.y)
    }
}

/// `resolveClickableRef` — the middle of an element, if that is where it would be clicked. An element that
/// has scrolled away, is covered or has no size is found by a selector all the same, and a scenario that
/// clicked it would have done nothing and gone on.
fn aim_at(t: &mut TestContext, element: UIElement, selector: &str) -> Result<Aim, Failure> {
    let ui = t.require_ui()?;
    let area = bounds_of(&element);
    let (at, size) = (area.center(), area.size());
    let hit = ui.hit_test(at);
    if let Some(step) = t.current() {
        step.target = Some(TargetInfo {
            selector: selector.to_owned(),
            path: path_of(&element),
            area,
            hit: hit.as_ref().map(label_of),
        });
    }
    let place = format!(
        "({:.1}, {:.1} {:.1}x{:.1})",
        area.min.x, area.min.y, size.x, size.y
    );
    let screen = t.screen();
    let screen = Vec2::new(screen.width as f32, screen.height as f32);
    let why = if element.ui().as_ref() != Some(&ui) {
        "is not in this UI".to_owned()
    } else if size.min_element() <= 0.0 {
        format!("has no size: {place}")
    } else if at.cmplt(Vec2::ZERO).any() || at.cmpgt(screen).any() {
        format!("is off the screen: {place} on {}x{}", screen.x, screen.y)
    } else if !hit.as_ref().is_some_and(|hit| element.is_ancestor_of(hit)) {
        let hit = hit.as_ref().map_or("nothing".to_owned(), label_of);
        format!("is covered or clipped: at the middle of {place} there is {hit}")
    } else {
        return Ok(Aim {
            at,
            size: size.min_element(),
            element: Some(element),
        });
    };
    Err(Failure::new(format!("{selector} {why}")))
}

/// `outermostMenu`.
fn outermost_menu(element: &UIElement) -> Option<UIElement> {
    let menus = element.ancestors();
    menus.filter(|own| own.widget::<Menu>().is_some()).last()
}

impl TestContext {
    // ---- the mouse ----

    /// `hover` and `hoverAt`.
    ///
    /// # Errors
    ///
    /// When it cannot be aimed at. So with all the others here that take a [`Target`].
    pub fn hover(&mut self, target: impl Target) -> Result<(), Failure> {
        self.run_step(StepKind::Input, format!("hover {}", target.name()), |t| {
            t.travel(&target, false).map(|_| ())
        })
    }

    /// `click` and `clickAt`, with the left button.
    ///
    /// Twice on the same element is a [double click](Self::double_click), unless 300 ms are between them.
    ///
    /// # Errors
    ///
    /// Those of [`Self::hover`].
    pub fn click(&mut self, target: impl Target) -> Result<(), Failure> {
        self.click_with(MOUSE_LEFT, target)
    }

    /// `rightClick`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::hover`].
    pub fn right_click(&mut self, target: impl Target) -> Result<(), Failure> {
        self.click_with(MOUSE_RIGHT, target)
    }

    /// `middleClick`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::hover`].
    pub fn middle_click(&mut self, target: impl Target) -> Result<(), Failure> {
        self.click_with(MOUSE_MIDDLE, target)
    }

    fn click_with(&mut self, button: i32, target: impl Target) -> Result<(), Failure> {
        let what = match button {
            MOUSE_RIGHT => "right click",
            MOUSE_MIDDLE => "middle click",
            _ => "click",
        };
        let name = format!("{what} {}", target.name());
        self.run_step(StepKind::Input, name, |t| {
            t.travel(&target, false)?;
            t.press_and_release(button)
        })
    }

    fn press_and_release(&mut self, button: i32) -> Result<(), Failure> {
        self.rest(&pacing::BEFORE_PRESS)?;
        self.deliver(InputEvent::Press(button))?;
        self.rest(&pacing::PRESS_HOLD)?;
        self.deliver(InputEvent::Release(button))?;
        self.rest(&pacing::AFTER_RELEASE)
    }

    /// `shiftClick`, with the key held and not only said to be.
    ///
    /// # Errors
    ///
    /// Those of [`Self::hover`].
    pub fn shift_click(&mut self, target: impl Target) -> Result<(), Failure> {
        let name = format!("shift click {}", target.name());
        self.run_step(StepKind::Input, name, |t| {
            t.travel(&target, false)?;
            t.deliver(InputEvent::KeyDown(LEFT_SHIFT))?;
            let result = t.press_and_release(MOUSE_LEFT);
            t.deliver(InputEvent::KeyUp(LEFT_SHIFT))?;
            result
        })
    }

    /// `doubleClick`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::hover`].
    pub fn double_click(&mut self, target: impl Target) -> Result<(), Failure> {
        let name = format!("double click {}", target.name());
        self.run_step(StepKind::Input, name, |t| {
            t.travel(&target, false)?;
            t.rest(&pacing::BEFORE_PRESS)?;
            for after in [pacing::DOUBLE_CLICK_GAP, pacing::AFTER_RELEASE] {
                t.deliver(InputEvent::Press(MOUSE_LEFT))?;
                t.rest(&pacing::QUICK_HOLD)?;
                t.deliver(InputEvent::Release(MOUSE_LEFT))?;
                t.rest(&after)?;
            }
            Ok(())
        })
    }

    /// `scroll` — turns the wheel by so many notches, up when there are more than none. In a take one after
    /// the other.
    ///
    /// # Errors
    ///
    /// Those of [`Self::hover`].
    pub fn scroll(&mut self, target: impl Target, amount: f32) -> Result<(), Failure> {
        let name = format!("scroll {} by {amount}", target.name());
        self.run_step(StepKind::Input, name, |t| {
            t.travel(&target, false)?;
            let is_whole = amount.fract() == 0.0;
            let notches = if t.take.is_some() && is_whole {
                amount.abs().max(1.0)
            } else {
                1.0
            };
            for _ in 0..notches as usize {
                t.deliver(InputEvent::Scroll(Vec2::new(0.0, amount / notches)))?;
                t.rest(&pacing::SCROLL_GAP)?;
            }
            Ok(())
        })
    }

    /// `drag` and `dragTo` — takes something at one place and drops it at another. Both are looked for before
    /// it starts.
    ///
    /// Some elements start a drag when they are pressed, and some when the pointer leaves them with the
    /// button down. So it is pressed, moved a little on what is there, taken away, and moved a little again
    /// where it goes, with a frame after each. If nothing is being dragged by then, the report says so.
    ///
    /// # Errors
    ///
    /// Those of [`Self::hover`], for either.
    pub fn drag(&mut self, from: impl Target, to: impl Target) -> Result<(), Failure> {
        let name = format!("drag {} to {}", from.name(), to.name());
        self.run_step(StepKind::Input, name, |t| {
            let to = to.aim(t)?.at;
            let from = t.travel(&from, false)?;
            t.rest(&pacing::BEFORE_PRESS)?;
            t.deliver(InputEvent::Press(MOUSE_LEFT))?;
            t.frame()?;
            t.move_to(from + Vec2::ONE)?;
            t.move_to(from.lerp(to, 0.35))?;
            t.travel(&to, true)?;
            if !t.require_ui()?.is_dragging() {
                t.log("Nothing is being dragged");
            }
            // Or what is there only hears that it came, and not that it is there.
            t.move_to(to + Vec2::X)?;
            t.rest(&pacing::BEFORE_DROP)?;
            t.deliver(InputEvent::Release(MOUSE_LEFT))?;
            t.rest(&pacing::AFTER_RELEASE)
        })
    }

    /// `onFilesDrop` — drops files from outside the game on something.
    ///
    /// # Errors
    ///
    /// Those of [`Self::hover`].
    pub fn drop_files(&mut self, target: impl Target, files: Vec<PathBuf>) -> Result<(), Failure> {
        let name = format!("drop files on {}", target.name());
        self.run_step(StepKind::Input, name, |t| {
            t.travel(&target, false)?;
            t.deliver(InputEvent::Files(files)).map(|_| ())
        })
    }

    // ---- the keyboard ----

    /// `focus`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::el`].
    pub fn focus(&mut self, selector: &str) -> Result<(), Failure> {
        self.run_step(StepKind::Input, format!("focus {selector}"), |t| {
            t.focus_on(selector)
        })
    }

    fn focus_on(&mut self, selector: &str) -> Result<(), Failure> {
        let path = path_of(&self.el(selector)?);
        self.deliver(InputEvent::Focus(Some(path))).map(|_| ())
    }

    /// `blur`.
    ///
    /// # Errors
    ///
    /// When no UI is open.
    pub fn blur(&mut self) -> Result<(), Failure> {
        self.run_step(StepKind::Input, "blur", |t| {
            t.deliver(InputEvent::Focus(None)).map(|_| ())
        })
    }

    /// `key` — presses a key and lets it go, with these held around it.
    ///
    /// # Errors
    ///
    /// When no UI is open.
    pub fn key(&mut self, key: i32, modifiers: Modifiers) -> Result<(), Failure> {
        let name = format!("key {}", describe(key, modifiers));
        self.run_step(StepKind::Input, name, |t| t.press_key(key, modifiers))
    }

    fn press_key(&mut self, key: i32, modifiers: Modifiers) -> Result<(), Failure> {
        let held = modifier_keys(modifiers);
        self.rest(&pacing::BEFORE_KEY)?;
        for modifier in &held {
            self.deliver(InputEvent::KeyDown(*modifier))?;
            self.rest(&pacing::MODIFIER_LEAD)?;
        }
        self.deliver(InputEvent::KeyDown(key))?;
        self.rest(&pacing::KEY_HOLD)?;
        self.deliver(InputEvent::KeyUp(key))?;
        for modifier in held.iter().rev() {
            self.deliver(InputEvent::KeyUp(*modifier))?;
        }
        self.rest(&pacing::AFTER_KEY)
    }

    /// `keyDown` — presses a key and holds it.
    ///
    /// # Errors
    ///
    /// When no UI is open.
    pub fn key_down(&mut self, key: i32) -> Result<(), Failure> {
        let name = format!("key down {}", name_of(key));
        self.run_step(StepKind::Input, name, |t| {
            t.rest(&pacing::BEFORE_KEY)?;
            t.deliver(InputEvent::KeyDown(key)).map(|_| ())
        })
    }

    /// `keyUp`.
    ///
    /// # Errors
    ///
    /// When no UI is open.
    pub fn key_up(&mut self, key: i32) -> Result<(), Failure> {
        let name = format!("key up {}", name_of(key));
        self.run_step(StepKind::Input, name, |t| {
            t.rest(&pacing::KEY_HOLD)?;
            t.deliver(InputEvent::KeyUp(key))?;
            t.rest(&pacing::AFTER_KEY)
        })
    }

    /// `type` — into whatever has the focus. A line break is the enter key, and a tab the tab key.
    ///
    /// # Errors
    ///
    /// When no UI is open.
    pub fn type_text(&mut self, text: &str) -> Result<(), Failure> {
        self.run_step(StepKind::Input, format!("type {text:?}"), |t| {
            t.type_characters(text)
        })
    }

    fn type_characters(&mut self, text: &str) -> Result<(), Failure> {
        let mut previous = None;
        for character in text.chars() {
            if self.take.is_some() {
                let gap = pacing::before_char(previous, &mut self.rng);
                self.idle(gap)?;
            }
            match character {
                '\n' => self.press_key(keys::ENTER, Modifiers::default())?,
                '\t' => self.press_key(keys::TAB, Modifiers::default())?,
                _ if is_printable(character) => {
                    self.deliver(InputEvent::Char(character))?;
                    self.frame()?;
                }
                _ => {}
            }
            previous = Some(character);
        }
        self.rest(&pacing::AFTER_TYPING)
    }

    /// `typeInto` — replaces what is in a field, as a user would: focus, ctrl+A, backspace, and type.
    ///
    /// # Errors
    ///
    /// Those of [`Self::el`].
    pub fn type_into(&mut self, selector: &str, text: &str) -> Result<(), Failure> {
        let name = format!("type {text:?} into {selector}");
        self.run_step(StepKind::Input, name, |t| {
            t.focus_on(selector)?;
            t.frame()?;
            let ctrl = Modifiers {
                ctrl: true,
                ..Modifiers::default()
            };
            t.press_key(KEY_A, ctrl)?;
            t.press_key(keys::BACKSPACE, Modifiers::default())?;
            t.type_characters(text)
        })
    }

    // ---- how ----

    /// `rhythm` — in a take as long as a person would, and otherwise a frame.
    fn rest(&mut self, pause: &Pause) -> Result<(), Failure> {
        let ms = if self.take.is_some() {
            pacing::draw(pause, &mut self.rng)
        } else {
            0
        };
        self.idle(ms)
    }

    fn move_to(&mut self, at: Vec2) -> Result<(), Failure> {
        self.deliver(InputEvent::Move(at))?;
        self.frame()
    }

    /// `glide` — brings the pointer to a target, and says where that is. In a take it goes there bit by bit,
    /// over whatever is on the way, and follows a target that moves.
    fn travel(&mut self, target: &impl Target, is_carrying: bool) -> Result<Vec2, Failure> {
        let mut aim = target.aim(self)?;
        for _ in 0..=CORRECTIONS {
            if self.take.is_none() {
                break;
            }
            let path = self.plan(&aim, is_carrying)?;
            let start = self.elapsed();
            loop {
                let (at, is_there) = path.at((self.elapsed() - start).as_secs_f32());
                if is_there {
                    break;
                }
                self.move_to(at)?;
            }
            let last = aim.at;
            aim = target.aim(self)?;
            if aim.at.distance(last) <= 1.0 {
                break;
            }
        }
        self.move_to(aim.at)?;
        Ok(aim.at)
    }

    /// `plan` — the way there. In a menu, across and then along.
    fn plan(&mut self, aim: &Aim, is_carrying: bool) -> Result<CursorPath, Failure> {
        let going = Move {
            from: self.cursor(),
            to: aim.at,
            target_size: aim.size,
            screen_height: self.screen().height as f32,
            slowdown: if is_carrying { CARRYING } else { 1.0 },
        };
        let menu = aim.element.as_ref().and_then(outermost_menu);
        let under = self.require_ui()?.hit_test(going.from);
        let is_in_menu = menu.is_some() && under.as_ref().and_then(outermost_menu) == menu;
        Ok(if is_in_menu && !is_carrying {
            CursorPath::elbow(&going, &mut self.rng)
        } else {
            CursorPath::curve(&going, &mut self.rng)
        })
    }
}
