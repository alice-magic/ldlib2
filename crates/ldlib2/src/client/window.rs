//! `client.window` — windows of the system beside the game's, each with a UI of its own.
//!
//! # What is left without GLFW
//!
//! Java's `OsWindow` is a handle with callbacks, and `ModularUIWindow` turns what they report into calls on a UI.
//! The first is the host's, and [`WindowEvent`] is what it reports. The second is [`UiWindow`]: where in its UI
//! the pointer is, which scale it has, and what a frame of it is drawn on.
//!
//! What a callback reports is kept until the frame begins, as in Java. The system calls them while the game waits
//! for the next frame, or while the user drags a window and nothing else runs, and neither is a time to run a UI.
//!
//! | Java | Here |
//! |---|---|
//! | `OsWindowEvent` | [`WindowEvent`] |
//! | the queue in `OsWindow` | [`Windows::post`] |
//! | `OsWindowHost`, `ModularUIWindow` | [`UiWindow`] |
//! | `OsWindowManager` | [`Windows`] |
//!
//! `mod-ldlib2` makes the window when [`Windows::open`] gave it an id, draws the frames that
//! [`Client::end_frame`](super::Client::end_frame) has for it, and implements
//! [`EditorHost::open_window`](crate::editor::ui::window::EditorHost::open_window) with both.
//!
//! # What was dropped
//!
//! - `OsWindowHints`, `OsWindowPresenter` and `GlContextScope`: making a window, copying an image into it, and
//!   taking care that two contexts of OpenGL do not get mixed up.
//! - `FAILURE_LIMIT`. A host that throws twice is closed, and nothing here throws.
//! - Moving and resizing a window by what is in it. The host moves it, by the
//!   [area](crate::editor::ui::window::WindowRequest::drag_area) it was told of, and has to keep that press to
//!   itself.
//! - `WindowPos`, which nothing in a UI goes by.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use glam::Vec2;

use crate::gui::ui::rendering::{GuiScale, Surface};
use crate::gui::ui::widget::{Modifiers, ModularUI};
use crate::math::Size;

/// `CURSOR_OUTSIDE` — where the pointer is while it is in no window, so that nothing is under it.
pub const OUTSIDE: Vec2 = Vec2::splat(-10_000.0);

/// `OsWindowEvent`. Positions are in the system's units, which on some are not pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowEvent {
    /// `CursorPos`, from the corner up left of the window.
    PointerMoved(Vec2),
    /// `CursorEnter(false)`.
    PointerLeft,
    /// `MouseButton`.
    Button {
        /// Where the pointer is, asked when it happened: a window that opens under it hears of no move before.
        at: Vec2,
        /// Which, from 0.
        button: i32,
        /// `GLFW_PRESS`.
        is_down: bool,
        /// `mods`.
        modifiers: Modifiers,
    },
    /// `Scroll`.
    Scrolled(Vec2),
    /// `Key`.
    Key {
        /// As GLFW numbers keys.
        key: i32,
        /// `scancode`.
        scan_code: i32,
        /// `GLFW_PRESS` or `GLFW_REPEAT`, so that a key that is held goes on.
        is_down: bool,
        /// `mods`.
        modifiers: Modifiers,
    },
    /// `Char`.
    Typed(char),
    /// `FramebufferSize`.
    Resized {
        /// Its size in the system's units.
        size: Size,
        /// And in pixels.
        framebuffer: Size,
    },
    /// `Focus`.
    Focused(bool),
    /// `FileDrop`.
    FilesDropped(Vec<PathBuf>),
    /// `CloseRequest` — the user wants it closed. It is still there.
    CloseRequested,
}

/// Which modifier keys `mods` has, as GLFW gives them. On macOS the command key counts as control.
pub fn modifiers(mods: i32) -> Modifiers {
    const COMMAND: i32 = if cfg!(target_os = "macos") { 8 } else { 2 };
    Modifiers {
        shift: mods & 1 != 0,
        ctrl: mods & COMMAND != 0,
        alt: mods & 4 != 0,
    }
}

/// Which of the [`Windows`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(u64);

type OnClose = Rc<dyn Fn(WindowId)>;

/// `ModularUIWindow` — a UI in a window of its own.
pub struct UiWindow {
    /// What is in it.
    pub ui: ModularUI,
    /// `setGuiScale`. The game's at first.
    pub scale: Cell<GuiScale>,
    size: Cell<Size>,
    framebuffer: Cell<Size>,
    pointer: Cell<Vec2>,
    pending: RefCell<Vec<WindowEvent>>,
    on_close: RefCell<Option<OnClose>>,
}

impl UiWindow {
    /// `setOnCloseRequested` — calls this when the user wants it closed, in place of closing it.
    pub fn on_close(&self, listener: impl Fn(WindowId) + 'static) {
        self.on_close.replace(Some(Rc::new(listener)));
    }

    /// Its size in the system's units, and in pixels.
    pub fn size(&self) -> (Size, Size) {
        (self.size.get(), self.framebuffer.get())
    }

    /// `OffscreenSurface` — what it is drawn on. `game_scale` is the scale of the game's window.
    fn surface(&self, id: WindowId, game_scale: f32) -> Surface {
        let framebuffer = self.framebuffer.get();
        let scale = self.scale.get().resolve(framebuffer, game_scale, false);
        Surface::new(format!("ldlib2:window/{}", id.0), framebuffer, scale)
    }

    /// `enqueue` — only the last of several moves counts.
    fn post(&self, event: WindowEvent) {
        let mut pending = self.pending.borrow_mut();
        let is_move = |event: &WindowEvent| matches!(event, WindowEvent::PointerMoved(_));
        match pending.last_mut() {
            Some(last) if is_move(last) && is_move(&event) => *last = event,
            _ => pending.push(event),
        }
    }

    /// `toGuiX` and `toGuiY`.
    fn to_gui(&self, at: Vec2, surface: &Surface) -> Vec2 {
        let vec = |size: Size| Vec2::new(size.width as f32, size.height as f32);
        at * vec(surface.gui_size()) / vec(self.size.get()).max(Vec2::ONE)
    }

    /// `handleEvent`. True when the user wants it closed and nobody else has a say.
    fn handle(&self, id: WindowId, event: WindowEvent, game_scale: f32, now: Instant) -> bool {
        let surface = self.surface(id, game_scale);
        let ui = &self.ui;
        match event {
            WindowEvent::PointerMoved(at) => {
                self.pointer.set(self.to_gui(at, &surface));
                ui.mouse_moved(self.pointer.get());
            }
            WindowEvent::PointerLeft => {
                self.pointer.set(OUTSIDE);
                ui.mouse_moved(OUTSIDE);
            }
            WindowEvent::Button {
                at,
                button,
                is_down,
                modifiers,
            } => {
                self.pointer.set(self.to_gui(at, &surface));
                ui.set_modifiers(modifiers);
                if is_down {
                    ui.mouse_pressed(self.pointer.get(), button);
                } else {
                    ui.mouse_released(self.pointer.get(), button, now);
                }
            }
            WindowEvent::Scrolled(by) => {
                ui.mouse_scrolled(self.pointer.get(), by);
            }
            WindowEvent::Key {
                key,
                scan_code,
                is_down,
                modifiers,
            } => {
                ui.set_modifiers(modifiers);
                if is_down {
                    ui.key_pressed(key, scan_code, modifiers);
                } else {
                    ui.key_released(key, scan_code, modifiers);
                }
            }
            WindowEvent::Typed(character) => {
                ui.char_typed(character);
            }
            WindowEvent::Resized { size, framebuffer } => {
                self.size.set(size);
                self.framebuffer.set(framebuffer);
            }
            // A button that is let go elsewhere is not reported, and a drag would never end.
            WindowEvent::Focused(false) => ui.stop_drag(None),
            WindowEvent::Focused(true) => {}
            WindowEvent::FilesDropped(files) => {
                ui.files_dropped(self.pointer.get(), files);
            }
            WindowEvent::CloseRequested => {
                let listener = self.on_close.borrow().clone();
                match listener {
                    Some(listener) => listener(id),
                    None => return true,
                }
            }
        }
        false
    }
}

#[derive(Default)]
struct State {
    all: RefCell<BTreeMap<WindowId, Rc<UiWindow>>>,
    next: Cell<u64>,
}

/// `OsWindowManager` — all windows there are. A clone has the same ones, so what is in one can open another.
#[derive(Clone, Default)]
pub struct Windows(Rc<State>);

impl Windows {
    /// `open` — a window of that size with this UI in it, for the host to make.
    pub fn open(&self, ui: ModularUI, size: Size, framebuffer: Size) -> WindowId {
        let id = WindowId(self.0.next.get());
        self.0.next.set(id.0 + 1);
        let window = UiWindow {
            ui,
            scale: Cell::default(),
            size: Cell::new(size),
            framebuffer: Cell::new(framebuffer),
            pointer: Cell::new(OUTSIDE),
            pending: RefCell::default(),
            on_close: RefCell::default(),
        };
        self.0.all.borrow_mut().insert(id, Rc::new(window));
        id
    }

    /// `hosts`.
    pub fn ids(&self) -> Vec<WindowId> {
        self.0.all.borrow().keys().copied().collect()
    }

    /// One of them.
    pub fn get(&self, id: WindowId) -> Option<Rc<UiWindow>> {
        self.0.all.borrow().get(&id).cloned()
    }

    /// `windowOf` — the window a UI is in. `None` for one in the game's.
    pub fn window_of(&self, ui: &ModularUI) -> Option<WindowId> {
        let all = self.0.all.borrow();
        let own = all.iter().find(|(_, window)| window.ui == *ui);
        own.map(|(id, _)| *id)
    }

    /// `post`, and what the callbacks do. False when there is no such window.
    pub fn post(&self, id: WindowId, event: WindowEvent) -> bool {
        let window = self.get(id);
        window.map(|window| window.post(event)).is_some()
    }

    /// `close` — its UI ends, unless that is somewhere else by now. The host sees that the window is not among
    /// [`Self::ids`], and lets go of it.
    pub fn close(&self, id: WindowId) -> bool {
        let window = self.0.all.borrow_mut().remove(&id);
        window.map(|window| window.ui.close()).is_some()
    }

    /// `onGameShuttingDown`.
    pub fn close_all(&self) {
        for id in self.ids() {
            self.close(id);
        }
    }

    /// `drainInput` — hands every window what happened since the last frame. What comes of that and happens to a
    /// window is for the next.
    pub fn handle_events(&self, game_scale: f32, now: Instant) {
        for id in self.ids() {
            let Some(window) = self.get(id) else {
                continue;
            };
            for event in window.pending.take() {
                // It may have closed itself.
                if self.get(id).is_none() {
                    break;
                }
                if window.handle(id, event, game_scale, now) {
                    self.close(id);
                }
            }
        }
    }

    /// The windows there is something to draw in, with what they are drawn on. One that is minimized has no
    /// pixels.
    pub(super) fn to_draw(&self, game_scale: f32) -> Vec<(WindowId, Rc<UiWindow>, Surface)> {
        let all = self.0.all.borrow();
        let seen = all.iter().filter(|(_, window)| {
            let size = window.framebuffer.get();
            size.width > 0 && size.height > 0
        });
        seen.map(|(id, window)| (*id, Rc::clone(window), window.surface(*id, game_scale)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::elements::Bindable;
    use crate::gui::ui::elements::controls::Button;
    use crate::gui::ui::elements::fixture::{Bench, of};
    use crate::gui::ui::elements::text_field::TextField;
    use crate::gui::ui::widget::{Drag, EventKind, UI, UIElement};

    const NONE: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: false,
    };

    /// A window of 100 by 50 at two pixels to the unit, with `element` filling it.
    fn window(windows: &Windows, element: &UIElement) -> WindowId {
        element.layout().width(100.0).height(50.0);
        let ui = ModularUI::new(UI::new(element.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(100, 50));
        windows.open(ui, Size::of(100, 50), Size::of(200, 100))
    }

    fn press(at: (f32, f32), is_down: bool) -> WindowEvent {
        WindowEvent::Button {
            at: at.into(),
            button: 0,
            is_down,
            modifiers: NONE,
        }
    }

    fn post(windows: &Windows, id: WindowId, events: impl IntoIterator<Item = WindowEvent>) {
        for event in events {
            assert!(windows.post(id, event));
        }
        windows.handle_events(2.0, Instant::now());
    }

    #[test]
    fn what_happens_to_a_window_waits_for_the_frame() {
        let (bench, windows) = (Bench::new(), Windows::default());
        let button = bench.tools.element(Button::new(&bench.tools));
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let heard = Rc::clone(&clicks);
        of::<Button>(&button).on_click(move |event| heard.borrow_mut().push(event.position));
        let id = window(&windows, &button);
        let moves = [5.0, 6.0, 40.0].map(|x| WindowEvent::PointerMoved(Vec2::new(x, 20.0)));
        for event in moves {
            windows.post(id, event);
        }
        windows.post(id, press((40.0, 20.0), true));
        assert_eq!(clicks.take(), []);
        assert_eq!(windows.get(id).unwrap().pending.borrow().len(), 2);
        windows.handle_events(2.0, Instant::now());
        assert_eq!(clicks.take(), [Vec2::new(40.0, 20.0)]);

        // The same place at half as many units.
        let window = windows.get(id).unwrap();
        window.scale.set(GuiScale::Follow);
        windows.post(id, WindowEvent::PointerMoved(Vec2::new(40.0, 20.0)));
        windows.handle_events(4.0, Instant::now());
        assert_eq!(window.ui.pointer(), Vec2::new(20.0, 10.0));
        post(&windows, id, [WindowEvent::PointerLeft]);
        assert_eq!(window.ui.hovered(), None);
        // It comes back with the button already down.
        post(&windows, id, [press((60.0, 10.0), true)]);
        assert_eq!(clicks.take(), [Vec2::new(60.0, 10.0)]);
    }

    #[test]
    fn text_can_be_typed_into_a_window() {
        let (bench, windows) = (Bench::new(), Windows::default());
        let field = bench.tools.element(TextField::new(&bench.tools));
        let id = window(&windows, &field);
        let at = WindowEvent::PointerMoved(Vec2::new(10.0, 25.0));
        let typed = "hi!".chars().map(WindowEvent::Typed);
        post(
            &windows,
            id,
            [at, press((10.0, 25.0), true), press((10.0, 25.0), false)]
                .into_iter()
                .chain(typed),
        );
        assert_eq!(of::<TextField>(&field).value(), "hi!");
        let backspace = WindowEvent::Key {
            key: 259,
            scan_code: 0,
            is_down: true,
            modifiers: NONE,
        };
        post(&windows, id, [backspace]);
        assert_eq!(of::<TextField>(&field).value(), "hi");
        assert_eq!(
            modifiers(1 | 4),
            Modifiers {
                shift: true,
                ctrl: false,
                alt: true
            }
        );
    }

    #[test]
    fn a_window_is_closed_when_nobody_objects() {
        let (bench, windows) = (Bench::new(), Windows::default());
        let element = || bench.tools.element(Button::new(&bench.tools));
        let (first, second) = (window(&windows, &element()), window(&windows, &element()));
        let asked = Rc::new(Cell::new(None));
        let heard = Rc::clone(&asked);
        let own = windows.get(second).unwrap();
        own.on_close(move |id| heard.set(Some(id)));
        assert_eq!(windows.window_of(&own.ui), Some(second));
        for id in [first, second] {
            windows.post(id, WindowEvent::CloseRequested);
            // Too late for the first.
            windows.post(id, WindowEvent::Typed('a'));
        }
        windows.handle_events(1.0, Instant::now());
        assert_eq!((windows.ids(), asked.get()), (vec![second], Some(second)));
        assert!(!windows.post(first, WindowEvent::PointerLeft) && !windows.close(first));
        windows.close_all();
        assert_eq!(windows.ids(), []);
        assert!(own.ui.root().ui().is_none(), "its elements were told");
        assert!(
            window(&windows, &element()) > second,
            "an id is never used again"
        );
    }

    #[test]
    fn a_window_that_is_minimized_is_not_drawn() {
        let (bench, windows) = (Bench::new(), Windows::default());
        let id = window(&windows, &bench.tools.element(Button::new(&bench.tools)));
        let drawn = windows.to_draw(2.0);
        assert_eq!(drawn[0].2.name, "ldlib2:window/0");
        assert_eq!(drawn[0].2.gui_size(), Size::of(100, 50));
        let resized = |width, height| WindowEvent::Resized {
            size: Size::of(width, height),
            framebuffer: Size::of(width, height),
        };
        post(&windows, id, [resized(0, 0)]);
        assert!(windows.to_draw(2.0).is_empty());
        post(&windows, id, [resized(1280, 960)]);
        let window = windows.get(id).unwrap();
        window.scale.set(GuiScale::Auto);
        let surface = windows.to_draw(2.0).remove(0).2;
        assert_eq!(
            (surface.gui_scale, surface.gui_size()),
            (4.0, Size::of(320, 240))
        );
        assert_eq!(window.size().0, Size::of(1280, 960));
    }

    #[test]
    fn a_drag_ends_when_the_window_is_left_for_another() {
        let (bench, windows) = (Bench::new(), Windows::default());
        let button = bench.tools.element(Button::new(&bench.tools));
        button.on(EventKind::MouseDown, |event| {
            event.current.start_drag(Drag::new((), Default::default()));
        });
        let id = window(&windows, &button);
        let at = WindowEvent::PointerMoved(Vec2::splat(10.0));
        post(&windows, id, [at, press((10.0, 10.0), true)]);

        let ui = windows.get(id).unwrap().ui.clone();
        assert!(ui.is_dragging());
        post(&windows, id, [WindowEvent::Focused(true)]);
        assert!(ui.is_dragging());
        post(&windows, id, [WindowEvent::Focused(false)]);
        assert!(!ui.is_dragging());
    }
}
