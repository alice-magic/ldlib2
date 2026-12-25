//! `gui.holder.DebugScreen` — a layer over the game's window, with the [`UiDebugger`] floating in it.
//!
//! It is not Minecraft's F3 screen, though the key is the same, and it reads nothing of a world. It shows what is in
//! a UI. All it needs is other UIs, so nearly all of it is here.
//!
//! A host opens one on F3, in place of `ModularUI.enableDebugger`, and as long as it is there gives it every input
//! first. What the panel has no use for goes on to the UI below, when that is in the same window. Its frame is one
//! more [`Client::build`](crate::client::Client::build) after the screen's, with [`DebugScreen::draw`] in it, and it
//! ticks by [`DebugScreen::ui`].
//!
//! # What was dropped
//!
//! - `REAL_MOUSE_POS`, and clearing the depth. The game draws what is below a layer as if the pointer were nowhere,
//!   and in the same depth. Here a UI is told where the pointer is, and layers are drawn in order.
//! - Ticking the UI below. The game ticks only the screen on top, and
//!   [`Client::tick`](crate::client::Client::tick) all there are.
//! - `applyPendingDebuggerHost`, which moves the panel into a window of its own. Only a host has windows: it puts the
//!   panel into one with [`UiDebugger::set_floating`].
//! - Finding the UIs that are embedded in another. `embedIn` is not there, so whoever shows one names it, with
//!   [`DebugScreen::set_others`]. Such a UI gets its input from what it is in.
//!
//! # Deviations
//!
//! - There is one panel, and it looks at another UI. In Java each UI has its own, and they are swapped.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Instant;

use glam::Vec2;
use taffy::{FlexDirection, Position};

use crate::client::hud::show;
use crate::client::paint::Painter;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::text::Text;
use crate::gui::ui::elements::{Toolkit, set_displayed};
use crate::gui::ui::rendering::GuiContext;
use crate::gui::ui::style::engine::Stylesheet;
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::Length;
use crate::gui::ui::widget::{Modifiers, ModularUI, Plain, UI, UIElement, WeakUIElement};
use crate::nodegraph::gui::debugger::{Overlay, Shortcut, UiDebugger};

const FULL: Length = Length::Percent(100.0);

struct State {
    kit: Toolkit,
    ui: ModularUI,
    /// `uiDebugger`.
    panel: UIElement,
    /// `targetPicker`, which lies over the panel and does not move it.
    picker: UIElement,
    /// `localUI`, by its root: a UI that was closed is not kept.
    local: WeakUIElement,
    others: RefCell<Vec<(String, WeakUIElement)>>,
}

/// `DebugScreen`. See [the module](self).
pub struct DebugScreen(Rc<State>);

impl DebugScreen {
    /// `new DebugScreen(debugger)` — looks at `target`. `local` is the UI in the game's own window, if there is one.
    /// Java gives it the stylesheet [`theme("modern")`](crate::gui::ui::style::engine::StylesheetManager::theme).
    pub fn new(
        kit: &Toolkit,
        stylesheets: Vec<Stylesheet>,
        target: &ModularUI,
        local: Option<&ModularUI>,
        now: Instant,
    ) -> Self {
        let root = kit.element(Plain);
        root.layout().width(FULL).height(FULL);
        let panel = kit.element(UiDebugger::new(kit, Some(target)));
        let picker = kit.element(Plain);
        let layout = picker.layout();
        layout.position_type(Position::Absolute).top(0.0).left(0.0);
        layout.flex_direction(FlexDirection::Row);
        layout.gap_all(2.0).padding_all(2.0);
        picker.style().set(P::Z_INDEX, 500);
        root.add_child(&panel);
        root.add_child(&picker);
        let screen = Self(Rc::new(State {
            kit: kit.clone(),
            ui: ModularUI::new(UI::new(root, stylesheets), now),
            panel,
            picker,
            local: local.map(|ui| ui.root().downgrade()).unwrap_or_default(),
            others: RefCell::default(),
        }));
        screen.0.fill_picker();
        screen
    }

    /// `modularUI` — the layer itself.
    pub fn ui(&self) -> &ModularUI {
        &self.0.ui
    }

    /// `uiDebugger`, a [`UiDebugger`].
    pub fn panel(&self) -> &UIElement {
        &self.0.panel
    }

    /// `targetUI`. `None` once it was closed.
    pub fn target(&self) -> Option<ModularUI> {
        self.0.debugger()?.target()
    }

    /// `setTarget`.
    pub fn set_target(&self, target: &ModularUI) {
        self.0.set_target(target);
    }

    /// `ModularUIWindow.openWindows` and `visitEmbeddedUIs` — the UIs to choose from besides the one in the game's
    /// window, by the names they are to have. With nothing to choose from the buttons for it are not shown.
    pub fn set_others(&self, others: &[(String, ModularUI)]) {
        let others = others
            .iter()
            .map(|(name, ui)| (name.clone(), ui.root().downgrade()));
        self.0.others.replace(others.collect());
        self.0.fill_picker();
    }

    /// `isTargetLocal` — the UI that is looked at, if it is in the window this is in. One in another gets its input
    /// there.
    fn local_target(&self) -> Option<ModularUI> {
        let local = self.0.local.upgrade()?.ui();
        self.target()
            .filter(|target| Some(target) == local.as_ref())
    }

    /// `renderHostOverlay` — what to draw over the UI that is looked at. [`Self::draw`] does it in this window, and
    /// the host in another.
    pub fn overlay(&self) -> Option<Overlay> {
        self.0.debugger()?.overlay()
    }

    /// `render`, after the UI below.
    pub fn draw(&self, context: &mut GuiContext<'_>, painter: &Painter, now: Instant) {
        if let Some(overlay) = self.overlay().filter(|_| self.local_target().is_some()) {
            overlay.paint(context);
        }
        show(context, painter, &self.0.ui, now);
    }

    // ---- input ----

    /// Asks this layer, and if it has no use for it the UI below.
    fn give(&self, input: impl Fn(&ModularUI) -> bool) -> bool {
        input(&self.0.ui) || self.local_target().is_some_and(|below| input(&below))
    }

    /// `mouseClicked`. In focus mode a press on the UI below selects what is there, and does nothing else.
    pub fn mouse_pressed(&self, position: Vec2, button: i32) -> bool {
        self.0.ui.mouse_pressed(position, button)
            || self.local_target().is_some_and(|below| {
                self.0.debugger().is_some_and(UiDebugger::pick)
                    || below.mouse_pressed(position, button)
            })
    }

    /// `mouseReleased`.
    pub fn mouse_released(&self, position: Vec2, button: i32, now: Instant) -> bool {
        self.give(|ui| ui.mouse_released(position, button, now))
    }

    /// `mouseMoved` and `mouseDragged` — both hear of it, for the panel points out what is under the pointer below.
    pub fn mouse_moved(&self, position: Vec2) -> bool {
        let is_taken = self.0.ui.mouse_moved(position);
        let below = self.local_target();
        below.is_some_and(|below| below.mouse_moved(position)) || is_taken
    }

    /// `mouseScrolled`.
    pub fn mouse_scrolled(&self, position: Vec2, delta: Vec2) -> bool {
        self.give(|ui| ui.mouse_scrolled(position, delta))
    }

    /// `keyPressed`. [`Shortcut::Close`] is `onClose`: the host drops this, and the UI below stays. `None` when
    /// nobody had a use for the key.
    pub fn key_pressed(&self, key: i32, scan_code: i32, modifiers: Modifiers) -> Option<Shortcut> {
        // First, for the UI below may know the same keys.
        let shortcut = self.0.debugger().and_then(|panel| panel.shortcut(key));
        shortcut.or_else(|| {
            let is_taken = self.give(|ui| ui.key_pressed(key, scan_code, modifiers));
            is_taken.then_some(Shortcut::Done)
        })
    }

    /// `keyReleased`.
    pub fn key_released(&self, key: i32, scan_code: i32, modifiers: Modifiers) -> bool {
        self.give(|ui| ui.key_released(key, scan_code, modifiers))
    }

    /// `charTyped`.
    pub fn char_typed(&self, character: char) -> bool {
        self.give(|ui| ui.char_typed(character))
    }
}

impl State {
    fn debugger(&self) -> Option<&UiDebugger> {
        self.panel.widget()
    }

    fn set_target(self: &Rc<Self>, target: &ModularUI) {
        if let Some(debugger) = self.debugger()
            && debugger.target().as_ref() != Some(target)
        {
            debugger.set_target(Some(target));
            self.fill_picker();
        }
    }

    /// `rebuildTargetPicker`.
    fn fill_picker(self: &Rc<Self>) {
        self.picker.clear_children();
        let local = ("Game Window".to_owned(), self.local.clone());
        let all = [local].into_iter().chain(self.others.borrow().clone());
        let all = all.filter_map(|(name, root)| Some((name, root.upgrade()?.ui()?)));
        let all: Vec<_> = all.collect();
        set_displayed(&self.picker, all.len() > 1);
        let target = self.debugger().and_then(UiDebugger::target);
        for (name, ui) in all {
            let is_shown = target.as_ref() == Some(&ui);
            let name = if is_shown { format!("[{name}]") } else { name };
            let button = self.kit.element(Button::new(&self.kit));
            button.layout().height(14.0);
            if let Some(own) = button.widget::<Button>() {
                let (screen, root) = (Rc::downgrade(self), ui.root().downgrade());
                own.set_text(Text::literal(name))
                    .on_click(move |_| Self::choose(&screen, &root));
            }
            self.picker.add_child(&button);
        }
    }

    fn choose(screen: &Weak<Self>, root: &WeakUIElement) {
        let ui = root.upgrade().and_then(|root| root.ui());
        if let (Some(screen), Some(ui)) = (screen.upgrade(), ui) {
            screen.set_target(&ui);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::client::fixture::{client, surface};
    use crate::gui::ui::elements::fixture::{Bench, NONE, click};
    use crate::gui::ui::rendering::FrameInput;
    use crate::gui::ui::rendering::fixture::outline;
    use crate::gui::ui::widget::EventKind;
    use crate::math::Size;

    /// `GLFW_KEY_F1` and `F3`.
    const F1: i32 = 290;
    const F3: i32 = 292;

    /// A UI with a `button` at the bottom right of 400 by 300, where no panel is, and how often it was pressed.
    fn game(bench: &Bench) -> (ModularUI, Rc<Cell<usize>>) {
        let root = bench.kit.element("root", "width: 400; height: 300");
        let place = "position: absolute; left: 380; top: 280; width: 20; height: 20";
        let button = bench.kit.child(&root, "button", place);
        let presses = Rc::new(Cell::new(0));
        let heard = Rc::clone(&presses);
        button.on(EventKind::MouseDown, move |_| heard.set(heard.get() + 1));
        button.on(EventKind::KeyDown, |_| {});
        button.set_focusable(true);
        (bench.kit.run(&root, 400, 300, ""), presses)
    }

    fn open(bench: &Bench, target: &ModularUI, local: Option<&ModularUI>) -> DebugScreen {
        let now = Instant::now();
        let screen = DebugScreen::new(&bench.tools, Vec::new(), target, local, now);
        screen.ui().init(Size::of(400, 300));
        screen
    }

    fn press(screen: &DebugScreen, x: f32, y: f32) -> bool {
        screen.mouse_moved(Vec2::new(x, y));
        let is_taken = screen.mouse_pressed(Vec2::new(x, y), 0);
        screen.mouse_released(Vec2::new(x, y), 0, Instant::now());
        is_taken
    }

    fn selected(screen: &DebugScreen) -> Option<UIElement> {
        screen.panel().widget::<UiDebugger>().unwrap().selected()
    }

    #[test]
    fn the_ui_below_goes_on_until_something_in_it_is_to_be_picked() {
        let bench = Bench::new();
        let (game, presses) = game(&bench);
        let screen = open(&bench, &game, Some(&game));
        assert!(press(&screen, 390.0, 290.0));
        assert_eq!((presses.get(), selected(&screen)), (1, None));
        // The key is one the UI below listens for, with the focus it got by the press.
        assert_eq!(screen.key_pressed(65, 0, NONE), Some(Shortcut::Done));
        assert!(!press(&screen, 390.0, 10.0), "there is nothing in either");
        assert_eq!(screen.key_pressed(65, 0, NONE), None);

        assert_eq!(screen.key_pressed(F1, 0, NONE), Some(Shortcut::Done));
        assert!(press(&screen, 390.0, 290.0));
        assert_eq!(presses.get(), 1, "it was picked and not pressed");
        assert_eq!(selected(&screen), game.find("button"));
        assert!(screen.overlay().is_some());

        assert_eq!(screen.key_pressed(F3, 0, NONE), Some(Shortcut::Close));
        drop(screen);
        assert!(game.root().ui().is_some(), "only the layer is gone");
    }

    #[test]
    fn another_ui_is_chosen_by_its_name_and_gets_its_input_elsewhere() {
        let bench = Bench::new();
        let ((game, _), (window, presses)) = (game(&bench), game(&bench));
        let screen = open(&bench, &game, Some(&game));
        let picker = || screen.0.picker.children();
        assert!(!screen.0.picker.is_displayed(), "there is no choice");
        screen.set_others(&[("Editor".to_owned(), window.clone())]);
        screen.ui().settle();
        assert!(screen.0.picker.is_displayed());
        let at = picker()[1].position() + Vec2::splat(3.0);
        click(screen.ui(), at.x, at.y);
        assert!(screen.target() == Some(window.clone()));
        assert_eq!(picker().len(), 2);
        assert!(!press(&screen, 390.0, 290.0));
        assert_eq!(presses.get(), 0);

        // It is closed, and is no choice any longer.
        window.close();
        assert!(screen.target().is_none());
        screen.set_target(&game);
        screen.ui().settle();
        assert!(screen.target() == Some(game) && !screen.0.picker.is_displayed());
    }

    #[test]
    fn with_nothing_in_the_game_s_window_all_input_is_the_layer_s() {
        let bench = Bench::new();
        let (window, presses) = game(&bench);
        let screen = open(&bench, &window, None);
        assert!(!press(&screen, 390.0, 290.0));
        assert_eq!(presses.get(), 0);
        assert_eq!(screen.key_pressed(65, 0, NONE), None);
        assert!(!screen.char_typed('a') && !screen.key_released(65, 0, NONE));
        assert!(!screen.mouse_scrolled(Vec2::new(390.0, 290.0), Vec2::ONE));
    }

    #[test]
    fn it_is_drawn_over_the_screen_with_what_it_points_out_under_it() {
        let mut client = client();
        let now = Instant::now();
        let root = client.kit.element(Plain);
        root.layout().width(FULL).height(FULL);
        let game = client.open_screen(UI::new(root, Vec::new()), now);
        client.draw_screen(surface(), FrameInput::default(), now, false);
        let debug = DebugScreen::new(&client.kit, Vec::new(), &game, Some(&game), now);
        let frame = || {
            let input = FrameInput::default();
            let draw = |context: &mut GuiContext<'_>| debug.draw(context, &client.painter, now);
            outline(&client.build(surface(), input, now, draw).list)
        };
        let panel = frame();
        assert!(!panel.is_empty());
        assert_eq!(debug.ui().screen(), Size::of(100, 100));
        debug.key_pressed(F1, 0, NONE);
        debug.mouse_moved(Vec2::splat(99.0));
        assert!(debug.overlay().is_some());
        assert!(frame().len() > panel.len());
    }
}
