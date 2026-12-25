//! `OsWindowManager`, `EditorOsWindow` and `Minecraft.setScreen`, as far as an editor can tell: an
//! [`EditorHost`] without a system.
//!
//! It has to run a UI in the moment it is asked for a window, so these UIs are its own, with a clock they share,
//! and not the harness's.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use glam::Vec2;
use ldlib2::editor::settings::pages::{
    Appearance, AppearanceHost, AppearanceSettings, FOLLOW_GAME,
};
use ldlib2::editor::ui::floating::Placement;
use ldlib2::editor::ui::shell::{Editor, EditorOptions};
use ldlib2::editor::ui::store::EditorStore;
use ldlib2::editor::ui::window::{
    EditorHost, EditorWindow, EditorWindows, OsWindow, WindowRequest,
};
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::style::engine::Stylesheet;
use ldlib2::gui::ui::widget::{EventKind, ModularUI, UI, UIElement};
use ldlib2::math::Size;
use ldlib2::uitest::{HarnessGame, Stage};

use crate::desk::{Count, Desk, TestProjectType, of};
use crate::folders::Folders;

/// The scale the player has.
pub const GAME_SCALE: i32 = 2;
/// A window of the system.
pub struct Window {
    pub ui: RefCell<Option<ModularUI>>,
    pub place: Cell<Placement>,
    pub request: WindowRequest,
    pub is_full: Cell<bool>,
}

impl OsWindow for Window {
    fn close(&self) {
        if let Some(ui) = self.ui.take() {
            ui.close();
        }
    }

    fn placement(&self) -> Placement {
        self.place.get()
    }

    fn set_scale(&self, scale: i32) {
        self.place.set(Placement {
            scale,
            ..self.place.get()
        });
    }

    fn max_scale(&self) -> i32 {
        4
    }

    fn is_maximized(&self) -> bool {
        self.is_full.get()
    }

    fn toggle_maximized(&self) {
        self.is_full.set(!self.is_full.get());
    }
}

/// The game's window, those beside it, and the scale of the first.
pub struct Desktop {
    pub now: Cell<Instant>,
    pub windows: RefCell<Vec<Rc<Window>>>,
    pub screen: RefCell<Option<ModularUI>>,
    /// `options.guiScale`, and what the player had before an editor was shown.
    pub scale: Cell<i32>,
    pub before: Cell<i32>,
    pub kit: Toolkit,
}

/// The host is a value, and what it is of is shared.
#[derive(Clone)]
pub struct Host(pub Rc<Desktop>);

impl Desktop {
    pub fn run(&self, root: &UIElement) -> ModularUI {
        let ui = ModularUI::new(UI::new(root.clone(), Vec::new()), self.now.get());
        ui.init(Size::of(600, 400));
        ui
    }

    pub fn screen(&self) -> ModularUI {
        self.screen.borrow().clone().expect("a screen")
    }

    /// The window that was opened last.
    pub fn window(&self) -> Rc<Window> {
        self.windows.borrow().last().expect("a window").clone()
    }

    /// `OsWindowManager.hasWindows()`.
    pub fn open_windows(&self) -> usize {
        self.windows
            .borrow()
            .iter()
            .filter(|own| own.ui.borrow().is_some())
            .count()
    }

    /// Turns so many frames, of a sixtieth of a second, and a tick with every third.
    pub fn frames(&self, count: usize) {
        for frame in 0..count {
            self.now
                .set(self.now.get() + Duration::from_nanos(16_666_667));
            let windows = self.windows.borrow().clone();
            let uis = windows.iter().filter_map(|own| own.ui.borrow().clone());
            for ui in uis.chain(self.screen.borrow().clone()).collect::<Vec<_>>() {
                if frame % 3 == 0 {
                    ui.tick();
                }
                ui.frame(self.now.get());
                ui.settle();
            }
        }
    }

    pub fn press(&self, ui: &ModularUI, element: &UIElement, button: i32) {
        ui.settle();
        let at = element.position() + element.size() / 2.0;
        ui.mouse_moved(at);
        ui.mouse_pressed(at, button);
        ui.mouse_released(at, button, self.now.get());
        self.frames(3);
    }
}

impl AppearanceHost for Host {
    fn stylesheet(&self, location: &str) -> Option<Stylesheet> {
        // A theme says how large text is, and that code is in a font of its own.
        let size = match location.rsplit('/').next()? {
            "carbon" => 11,
            "modern" => 9,
            _ => return None,
        };
        let lss = format!(
            "text, label, text-field {{ font: test:theme; font-size: {size}; }}
             code-editor {{ font: ldlib2:mono; }}
             .__editor__ code-editor {{ z-index: 7; }}"
        );
        let sheet = Stylesheet::parse(&self.0.kit.properties, &lss);
        sheet.set_name(location);
        Some(sheet)
    }

    fn has_font(&self, id: &str) -> bool {
        id.starts_with("minecraft:")
    }

    fn max_scale(&self) -> i32 {
        3
    }

    fn set_scale(&self, scale: i32) {
        self.0.scale.set(scale);
    }
}

impl EditorHost for Host {
    fn open_window(&self, request: WindowRequest) -> Option<Rc<dyn OsWindow>> {
        let from = request.root.ui().or_else(|| self.0.screen.borrow().clone());
        let ui = self.0.run(&request.root);
        for sheet in from.iter().flat_map(|from| from.styles().stylesheets()) {
            ui.styles().add_stylesheet(sheet);
        }
        let first = || {
            let over = request.over.map(|over| (over.min, over.size()));
            let (at, size) = over.unwrap_or((Vec2::ZERO, Vec2::new(300.0, 200.0)));
            let scale = GAME_SCALE as f32;
            Placement::new(
                (at * scale).as_ivec2(),
                (size * scale).as_ivec2(),
                FOLLOW_GAME,
            )
        };
        let window = Rc::new(Window {
            ui: RefCell::new(Some(ui)),
            place: Cell::new(request.placement.unwrap_or_else(first)),
            request,
            is_full: Cell::new(false),
        });
        self.0.windows.borrow_mut().push(Rc::clone(&window));
        Some(window)
    }

    fn has_windows(&self) -> bool {
        true
    }

    fn show_screen(&self, root: &UIElement) {
        self.0.before.set(self.0.scale.get());
        let ui = self.0.run(root);
        if let Some(before) = self.0.screen.replace(Some(ui)) {
            before.close();
        }
    }

    fn close_screen(&self) {
        let screen = self.0.screen.take();
        if let Some(ui) = screen {
            ui.close();
            self.0.scale.set(self.0.before.get());
        }
    }
}

/// Editor windows on a desktop, by their ids.
pub struct Fixture {
    pub kit: Toolkit,
    pub desktop: Rc<Desktop>,
    pub host: Rc<dyn EditorHost>,
    pub options: EditorOptions,
    pub windows: Rc<EditorWindows>,
    pub folders: Rc<Folders>,
}

impl Fixture {
    pub fn new() -> Self {
        let kit = Stage::new(HarnessGame::default()).tools;
        let desktop = Rc::new(Desktop {
            now: Cell::new(Instant::now()),
            windows: RefCell::default(),
            screen: RefCell::default(),
            scale: Cell::new(GAME_SCALE),
            before: Cell::new(GAME_SCALE),
            kit: kit.clone(),
        });
        let host: Rc<dyn EditorHost> = Rc::new(Host(Rc::clone(&desktop)));
        let folders = Rc::new(Folders::new());
        let store = EditorStore::new(folders.game(), &folders.files());
        let options = EditorOptions {
            host: Rc::clone(&host),
            project_types: vec![Rc::new(TestProjectType)],
            ..EditorOptions::new("test", store)
        };
        Self {
            kit,
            desktop,
            host,
            options,
            windows: Rc::default(),
            folders,
        }
    }

    pub fn make(&self) -> impl Fn() -> Editor + 'static {
        let (kit, options) = (self.kit.clone(), self.options.clone());
        move || Editor::new(&kit, options.clone())
    }

    /// `EditorWindow.open(id, …)` and `hostAsScreen`.
    pub fn show(&self) -> UIElement {
        let shown = self
            .windows
            .show(&self.kit, &self.host, "test:editor", self.make());
        self.desktop.frames(2);
        shown.expect("it is shown")
    }

    /// An editor alone in the game's window.
    pub fn desk(&self) -> (Desk, ModularUI) {
        let (folders, files) = (Rc::clone(&self.folders), self.folders.files());
        let desk = Desk::with(&self.kit, folders, files, "ldlib2", self.options.clone());
        self.host.show_screen(&desk.element);
        self.desktop.frames(3);
        (desk, self.desktop.screen())
    }
}

pub fn editor_of(window: &UIElement) -> UIElement {
    of::<EditorWindow>(window).current().expect("an editor")
}

/// `change.accept(appearance)`.
pub fn change(page: &AppearanceSettings, change: impl FnOnce(&mut Appearance)) {
    let mut appearance = page.get();
    change(&mut appearance);
    page.set(appearance);
}

/// Whether something in there was taken out of a UI: `editor.addEventListener(UIEvents.REMOVED, …)`.
pub fn count_removals(element: &UIElement) -> Count {
    let count = Count::default();
    let counted = Rc::clone(&count);
    element.on(EventKind::Removed, move |_| counted.set(counted.get() + 1));
    count
}
