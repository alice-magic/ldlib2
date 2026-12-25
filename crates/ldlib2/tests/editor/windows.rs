//! `EditorSaveNotificationScenario`, `EditorWindowShortcutScenario`, `EditorCloseGuiScaleScenario`,
//! `EditorDockMenuHostScenario`, `EditorCustomFontScenario`, `FloatingViewScenario`, `FloatingSceneScenario` and
//! `OsWindowGuiScaleScenario` — an editor and its views in several windows.
//!
//! They are on a [`Desktop`](crate::desktop::Desktop), which has a clock of its own. What Java says about GLFW,
//! framebuffers and contexts is about its host, and stays there.

use std::cell::RefCell;
use std::rc::Rc;

use glam::{IVec2, Mat4};
use ldlib2::client::scene::ScenePass;
use ldlib2::editor::keymap::{Bindings, KeyChord, actions};
use ldlib2::editor::settings::Settings;
use ldlib2::editor::settings::pages::{Appearance, FOLLOW_GAME};
use ldlib2::editor::ui::View;
use ldlib2::editor::ui::area::DockArea;
use ldlib2::editor::ui::dock::{CENTER, Place};
use ldlib2::editor::ui::floating::{FloatingLayout, FloatingWindow, Placement};
use ldlib2::editor::ui::scene::SceneEditor;
use ldlib2::editor::ui::shell::Editor;
use ldlib2::editor::ui::window::{EditorWindow, OsWindow};
use ldlib2::gui::ui::elements::dialog::Dialog;
use ldlib2::gui::ui::elements::edit::keys;
use ldlib2::gui::ui::elements::menu::Menu;
use ldlib2::gui::ui::elements::text::{Text, TextElement};
use ldlib2::gui::ui::elements::text_area::TextArea;
use ldlib2::gui::ui::style::engine::{StyleOrigin, Stylesheet, StylesheetManager};
use ldlib2::gui::ui::style::properties::PropertyRegistry as P;
use ldlib2::gui::ui::style::values::{StyleValue, Texture};
use ldlib2::gui::ui::util::{ITreeNode, MenuKey};
use ldlib2::gui::ui::widget::{Modifiers, ModularUI, UIElement};
use ldlib2::math::{Position, Rect, Size};
use ldlib2::utils::data::{BlockPos, BlockState};
use ldlib2::utils::virtual_level::VirtualLevel;
use serde_json::{from_value, json, to_value};

use crate::desk::of;
use crate::desktop::{Fixture, GAME_SCALE, change, count_removals, editor_of};

const CTRL_ALT: Modifiers = Modifiers {
    shift: false,
    ctrl: true,
    alt: true,
};
const CTRL: Modifiers = Modifiers {
    shift: false,
    ctrl: true,
    alt: false,
};
const NONE: Modifiers = Modifiers {
    shift: false,
    ctrl: false,
    alt: false,
};

/// `EditorSaveNotificationScenario` — what says that something was saved goes by itself, also when the editor
/// is put away meanwhile and comes back in another UI, where nothing turns the animation it had.
#[test]
fn editor_save_notification() {
    let test = Fixture::new();
    let window = test.show();
    let element = editor_of(&window);
    let editor = of::<Editor>(&element);
    let ui = test.desktop.screen();
    let dialogs = |ui: &ModularUI| ui.select("dialog").len();
    assert_eq!(dialogs(&ui), 0);
    let file = test.folders.game().join("save-notification.test.json");
    let kind = Rc::clone(&test.options.project_types[0]);
    editor.load_project(&kind, kind.new_project(), Some(file.clone()));

    // With nothing focused, the chord is a command that whoever wants it takes.
    ui.request_focus(None);
    ui.key_pressed(i32::from(b'S'), 0, CTRL);
    ui.set_modifiers(NONE);
    test.desktop.frames(2);
    assert!(dialogs(&ui) == 1 && file.is_file());
    assert_eq!(ui.select(".__dialog_progress-bar__").len(), 1);
    test.desktop.frames(130);
    assert_eq!(dialogs(&ui), 0, "it goes by itself, after two seconds");

    editor.save_project(None, true);
    test.desktop.frames(20);
    assert_eq!(dialogs(&ui), 1);
    assert!(of::<EditorWindow>(&window).minimize());
    assert!(test.desktop.screen.borrow().is_none());
    assert_eq!(window.select("dialog").len(), 1, "it is put away with it");
    assert_eq!(test.show(), window, "the very same window");
    let again = test.desktop.screen();
    assert!(again != ui);
    test.desktop.frames(130);
    assert_eq!(dialogs(&again), 0, "it is stranded");
}

/// `EditorWindowShortcutScenario` — a window without an id cannot be minimized, not by its keys either.
#[test]
fn editor_window_shortcuts() {
    let test = Fixture::new();
    let window = EditorWindow::new(&test.kit, &test.host, test.make());
    let window = test.kit.element(window);
    let own = of::<EditorWindow>(&window);
    own.show();
    test.desktop.frames(2);
    let element = editor_of(&window);
    let keymap = &of::<Editor>(&element).keymap;
    let chord = |id| keymap.bindings_of(id).primary;
    assert_eq!(
        chord(actions::MINIMIZE_WINDOW),
        KeyChord::ctrl(keys::DOWN).with_alt()
    );
    assert_eq!(
        chord(actions::MAXIMIZE_WINDOW),
        KeyChord::ctrl(keys::UP).with_alt()
    );
    let ui = test.desktop.screen();
    let press = |key| {
        element.focus();
        ui.key_pressed(key, 0, CTRL_ALT);
        ui.set_modifiers(NONE);
        test.desktop.frames(2);
    };
    press(keys::DOWN);
    assert!(test.desktop.screen.borrow().is_some() && own.editors().len() == 1);
    assert!(own.is_maximized());
    press(keys::UP);
    assert!(!own.is_maximized());
    press(keys::UP);
    assert!(own.is_maximized());
}

/// `EditorCloseGuiScaleScenario` — whatever takes an editor off the screen tells the host, which gives the
/// player their scale back; and one in a window of its own leaves the game's alone. Two of Java's five ways off
/// are the host's own doing, and nothing here could hear of them: escape in a screen that closes itself, and
/// another screen in its place.
#[test]
fn editor_close_gui_scale() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let set_scale = |window: &UIElement, screen_scale| {
        let element = editor_of(window);
        let page = of::<Editor>(&element).appearance().unwrap();
        change(&page, |own| own.screen_scale = screen_scale);
        page.apply();
    };
    // Escape, once it is bound to closing the editor.
    let window = test.show();
    set_scale(&window, 1);
    assert_eq!(desktop.scale.get(), 1);
    let element = editor_of(&window);
    let escape = Bindings::of(KeyChord::key(keys::ESCAPE));
    of::<Editor>(&element)
        .keymap
        .set_bindings(actions::CLOSE_EDITOR, escape);
    element.focus();
    desktop.screen().key_pressed(keys::ESCAPE, 0, NONE);
    assert!(desktop.screen.borrow().is_none());
    assert_eq!(desktop.scale.get(), GAME_SCALE);

    // Minimizing, and closing it once it is shown again.
    let window = test.show();
    set_scale(&window, 1);
    assert!(of::<EditorWindow>(&window).minimize());
    assert_eq!(
        (desktop.screen.borrow().is_none(), desktop.scale.get()),
        (true, GAME_SCALE)
    );
    assert_eq!(test.show(), window);
    of::<EditorWindow>(&window).close_window();
    assert_eq!(
        (desktop.screen.borrow().is_none(), desktop.scale.get()),
        (true, GAME_SCALE)
    );

    // In a window of its own it never had the game's.
    let window = test.show();
    let own = of::<EditorWindow>(&window);
    set_scale(&window, FOLLOW_GAME);
    assert!(own.pop_out());
    desktop.scale.set(3);
    own.close_window();
    assert!(own.os_window().is_none() && desktop.open_windows() == 0);
    assert_eq!(desktop.scale.get(), 3, "the player's stands");
}

/// The same, "closing an editor in its own window leaves the game's scale alone", for one whose window has a
/// scale, and for putting it away. Where the window was is remembered once it is gone, and settings that are
/// applied then have nowhere to go but the game's.
#[test]
fn a_scale_of_its_own_goes_with_its_window() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let window = test.show();
    let own = of::<EditorWindow>(&window);
    assert!(own.pop_out());
    let element = editor_of(&window);
    let editor = of::<Editor>(&element);
    change(&editor.appearance().unwrap(), |own| own.screen_scale = 1);
    editor.save_settings();
    assert_eq!(
        (desktop.window().place.get().scale, desktop.scale.get()),
        (1, GAME_SCALE)
    );
    assert!(own.minimize());
    assert_eq!(desktop.scale.get(), GAME_SCALE);
    assert_eq!(test.show(), window);
    assert_eq!(desktop.window().place.get().scale, 1, "it still has it");
    own.close_window();
    assert_eq!(desktop.scale.get(), GAME_SCALE);
}

/// Sets the scale of an editor and saves it, the way its settings do.
fn save_scale(window: &UIElement, screen_scale: i32) {
    let element = editor_of(window);
    let editor = of::<Editor>(&element);
    change(&editor.appearance().unwrap(), |own| {
        own.screen_scale = screen_scale;
    });
    editor.save_settings();
}

fn scale_of(window: &UIElement) -> i32 {
    let page = of::<Editor>(&editor_of(window)).appearance().unwrap();
    page.get().screen_scale
}

/// `EditorWindow.initialScreenScale` — an editor that has a scale from the last time takes it once it is on the
/// screen, and the player gets theirs back. In Java the window looks what that is before it makes an editor.
#[test]
fn a_saved_scale_is_the_games_only_while_the_editor_is_shown() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let first = test.show();
    assert_eq!(
        (scale_of(&first), desktop.scale.get()),
        (FOLLOW_GAME, GAME_SCALE),
        "without one of its own it leaves the game's alone"
    );
    save_scale(&first, 1);
    of::<EditorWindow>(&first).close_window();
    assert_eq!(desktop.scale.get(), GAME_SCALE);

    // Another editor, that reads it.
    let window = test.show();
    assert!(window != first && scale_of(&window) == 1);
    assert_eq!(desktop.scale.get(), 1);
    of::<EditorWindow>(&window).close_window();
    assert_eq!(desktop.scale.get(), GAME_SCALE, "it was the player's");

    // One that is made and never shown is nobody's business.
    let hidden = EditorWindow::new(&test.kit, &test.host, test.make());
    let hidden = test.kit.element(hidden);
    assert_eq!((scale_of(&hidden), desktop.scale.get()), (1, GAME_SCALE));
}

/// The same for one that opens in a window of its own, which is as large as it was there, though the game's has no
/// room for that.
#[test]
fn a_saved_scale_never_touches_the_game_from_a_window_of_its_own() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let window = test.show();
    assert!(of::<EditorWindow>(&window).pop_out());
    save_scale(&window, 4);
    of::<EditorWindow>(&window).close_window();
    assert_eq!(desktop.scale.get(), GAME_SCALE);

    let window = test.show();
    let own = of::<EditorWindow>(&window);
    assert!(own.os_window().is_some(), "where it was last");
    assert_eq!(
        (desktop.window().place.get().scale, scale_of(&window)),
        (4, 4)
    );
    assert_eq!(desktop.scale.get(), GAME_SCALE);
    // In the game's it is as large as it gets there, and no longer once it is out again.
    assert!(own.dock_into_game());
    assert_eq!(desktop.scale.get(), 3);
    assert!(own.pop_out());
    assert_eq!(
        (desktop.window().place.get().scale, desktop.scale.get()),
        (3, GAME_SCALE)
    );
    own.close_window();
    assert_eq!(desktop.scale.get(), GAME_SCALE);
}

/// `backInGameWindow` — an editor that was put away has its scale again when it is back, and what the player has
/// is what they had when it came, and not when it was made.
#[test]
fn a_minimized_editor_has_its_scale_when_it_is_back() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let window = test.show();
    let own = of::<EditorWindow>(&window);
    save_scale(&window, 1);
    assert!(own.minimize());
    assert_eq!(desktop.scale.get(), GAME_SCALE);
    // The player picks another one meanwhile.
    desktop.scale.set(3);
    assert_eq!(test.show(), window);
    assert_eq!(desktop.scale.get(), 1);
    assert!(own.minimize());
    assert_eq!(desktop.scale.get(), 3);

    // And when somebody else shows it, as a menu that is opened from the server does.
    let again = test
        .windows
        .open(&test.kit, &test.host, "test:editor", test.make());
    test.host.show_screen(&again);
    desktop.frames(1);
    assert!(again == window && desktop.scale.get() == 1);
    own.close_window();
    assert_eq!(desktop.scale.get(), 3);
}

/// Of two editors in a window it is the one in front whose scale it is.
#[test]
fn the_scale_is_that_of_the_editor_in_front() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let window = test.show();
    let own = of::<EditorWindow>(&window);
    save_scale(&window, 1);
    let first = editor_of(&window);
    assert!(own.create_editor().is_some());
    desktop.frames(2);
    assert_eq!(desktop.scale.get(), 1);
    save_scale(&window, 3);
    assert!(editor_of(&window) != first && own.minimize());
    assert_eq!(test.show(), window);
    assert_eq!(desktop.scale.get(), 3);
    desktop.frames(4);
    assert_eq!(desktop.scale.get(), 3, "the other is not asked");
    // Until it is in front.
    assert!(own.show_editor(&first) && desktop.scale.get() == 1);
    assert!(own.remove_editor(&first) && desktop.scale.get() == 3);
    own.close_window();
    assert_eq!(desktop.scale.get(), GAME_SCALE);
}

/// `EditorDockMenuHostScenario`, without the recipe viewers it is about: the same editor goes out into a window
/// and back, is restored as it was, and is torn down when it is closed and never on the way.
#[test]
fn editor_dock_host() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let window = test.show();
    let own = of::<EditorWindow>(&window);
    let element = editor_of(&window);
    let floated = of::<Editor>(&element).all_views()[0];
    own.toggle_maximized();
    // A view that floats is what is lost first when an editor is torn down.
    assert!(of::<Editor>(&element).float(floated));
    desktop.frames(2);
    let toggle = || element.select(".__editor_host-toggle__").remove(0);
    desktop.press(&desktop.screen(), &toggle(), 0);
    assert!(own.os_window().is_some() && own.is_maximized());
    assert!(desktop.screen.borrow().is_none());
    let prefers = || {
        of::<Editor>(&element)
            .appearance()
            .unwrap()
            .get()
            .prefer_os_window
    };
    assert!(prefers());
    assert!(
        of::<Editor>(&element).is_floating(floated),
        "torn down on the way out"
    );

    let ui = element.ui().unwrap();
    desktop.press(&ui, &toggle(), 0);
    assert!(own.os_window().is_none() && !own.is_maximized() && !prefers());
    assert!(element.ui() == Some(desktop.screen()));
    assert!(
        of::<Editor>(&element).is_floating(floated),
        "torn down on the way"
    );

    // Minimized from its own window, it comes back.
    assert!(own.pop_out() && own.minimize());
    assert!(
        of::<Editor>(&element).is_floating(floated),
        "or by being put away"
    );
    of::<Editor>(&element).close_all_floating();
    assert_eq!(desktop.open_windows(), 0);
    let shown = test
        .windows
        .show(&test.kit, &test.host, "test:editor", test.make());
    assert_eq!(
        (shown, editor_of(&window)),
        (Some(window.clone()), element.clone())
    );

    // Closed, it is gone, and the next one is another.
    let removals = count_removals(&element);
    own.close_window();
    assert!(removals.get() > 0 && own.current().is_none());
    let next = test.show();
    assert!(next != window);
    let element = editor_of(&next);
    let removals = count_removals(&element);
    assert!(of::<EditorWindow>(&next).pop_out());
    let ui = desktop.window().ui.borrow().clone().unwrap();
    of::<EditorWindow>(&next).close_window();
    assert!(desktop.open_windows() == 0 && ui.select("editor").is_empty());
    assert!(removals.get() > 0 && test.show() != next);
}

/// `EditorDockMenuHostScenario`: "minimized from its own window, it is restored as it was before popping out",
/// which maximized it.
#[test]
fn a_window_minimized_from_its_own_is_restored() {
    let test = Fixture::new();
    let window = test.show();
    let own = of::<EditorWindow>(&window);
    own.toggle_maximized();
    assert!(!own.is_maximized() && own.pop_out() && own.minimize());
    let again = test
        .windows
        .open(&test.kit, &test.host, "test:editor", test.make());
    test.host.show_screen(&again);
    assert!(again == window && !own.is_maximized());
}

/// `FloatingViewScenario` — a view is torn off into a window over its pane, remembers where that was left, is
/// styled as in the editor, and comes home whichever way the window goes.
#[test]
fn floating_view() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let (desk, screen) = test.desk();
    let editor = desk.editor();
    let view = desk.view("editor.view.inspector");
    let inspector = editor.view(view).unwrap().element;
    assert_eq!(desktop.open_windows(), 0);
    let area = of::<DockArea>(&editor.area);
    let pane = area
        .pane(editor.dock().pane_of(view).unwrap().id())
        .unwrap();
    let (at, size) = (pane.position(), pane.size());
    assert!(editor.float(view));
    desktop.frames(20);
    let window = desktop.window();
    let over = window.request.over.expect("it is over its pane");
    assert_eq!((over.min, over.size()), (at, size));
    let scale = GAME_SCALE as f32;
    assert_eq!(window.placement().size(), (size * scale).as_ivec2());
    assert!(!editor.dock().views().contains(&view) && editor.all_views().contains(&view));
    let ui = window.ui.borrow().clone().unwrap();
    assert!(ui != screen && inspector.ui() == Some(ui.clone()));

    // Where it was left it is the next time.
    let moved = Placement::new(IVec2::new(180, 140), IVec2::new(520, 380), FOLLOW_GAME);
    window.place.set(moved);
    assert!(editor.dock_back(view));
    desktop.frames(10);
    assert_eq!(desktop.open_windows(), 0);
    assert!(editor.dock().views().contains(&view) && inspector.ui() == Some(screen.clone()));
    assert!(editor.float(view));
    assert_eq!(desktop.window().placement(), moved);

    // Its cross.
    let window = desktop.window();
    let ui = window.ui.borrow().clone().unwrap();
    (window.request.on_close)();
    desktop.frames(10);
    assert_eq!(desktop.open_windows(), 0);
    assert!(ui.select("inspector").is_empty() && inspector.ui() == Some(screen));
    assert!(editor.dock().views().contains(&view));

    // A theme says `.__editor__ code-editor`, and it is not in the editor any more.
    let page = editor.appearance().unwrap();
    change(&page, |own| {
        own.stylesheet = StylesheetManager::theme("modern")
    });
    page.apply();
    desktop.frames(2);
    assert_eq!(desk.code.style().z_index(), 7, "it is themed at all");
    assert!(editor.float(desk.view("Stylesheet Editor")));
    desktop.frames(20);
    let element = editor.floating_windows().remove(0);
    let states = ["__focused__", "__hovered__"].map(str::to_owned);
    let classes = desk
        .element
        .classes()
        .into_iter()
        .filter(|own| !states.contains(own));
    assert!(classes.into_iter().all(|class| element.has_class(&class)));
    assert_eq!(desk.code.style().z_index(), 7);

    // And with the editor its windows go.
    test.host.close_screen();
    assert_eq!(desktop.open_windows(), 0);
}

/// `FloatingSceneScenario` — a scene that is torn off is drawn where it is then, as large as it is there. That
/// something is to be seen in it is pixels: here it is the blocks its pass has.
#[test]
fn floating_scene() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let (desk, _) = test.desk();
    let editor = desk.editor();
    let element = test.kit.element(SceneEditor::new(&test.kit));
    let own = of::<SceneEditor>(&element);
    let around = [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)].map(|(x, z)| BlockPos::new(x, 0, z));
    let mut level = VirtualLevel::default();
    for at in around {
        level.set_block(at, BlockState::of("minecraft:stone"));
    }
    let scene = own.view().unwrap();
    scene.set_level(&Rc::new(RefCell::new(level)));
    scene.show(around, true);
    let view = editor.add_view(
        View::new("Scene", Texture::default(), &element),
        Place::new(CENTER),
    );
    // One that is not in front is not drawn at all.
    editor.edit_dock(|dock| dock.select(view));
    desktop.frames(5);
    let pass = || {
        let size = own.scene.size();
        let pixels = Size::of(size.x as i32, size.y as i32);
        (
            size,
            ScenePass::new("scene", pixels, own.view().unwrap()).expect("it can be drawn"),
        )
    };
    // That it is drawn at all, and where: a pass can be made of a scene that nobody sees.
    let is_drawn = |ui: &ModularUI| {
        let (viewport, mut is_seen) = (Rect::of(Position::ORIGIN, ui.screen()), false);
        ui.draw(Mat4::IDENTITY, viewport, &mut |_, element, _| {
            is_seen |= *element == own.scene;
        });
        is_seen
    };
    let (docked, seen) = pass();
    assert!(is_drawn(&desktop.screen()));
    assert_eq!(seen.blocks.len(), around.len());
    assert!(editor.float(view));
    let window = desktop.window();
    window
        .ui
        .borrow()
        .as_ref()
        .unwrap()
        .init(Size::of(900, 300));
    desktop.frames(5);
    let (floating, seen) = pass();
    let shown = window.ui.borrow().clone().unwrap();
    assert!(is_drawn(&shown) && !is_drawn(&desktop.screen()));
    assert!(
        floating != docked && floating.x > 800.0,
        "{docked} {floating}"
    );
    assert_eq!(seen.blocks.len(), around.len());
    // As wide as it is seen there, and not as in the editor.
    let ratio = seen.projection.y_axis.y / seen.projection.x_axis.x;
    assert!((ratio - floating.x / floating.y).abs() < 0.05, "{ratio}");
    assert!(editor.dock_back(view));
    editor.edit_dock(|dock| dock.select(view));
    desktop.frames(5);
    assert_eq!((desktop.open_windows(), pass().0), (0, docked));
    assert!(is_drawn(&desktop.screen()));
}

/// The rows of the menus in a UI, by the ends of their keys.
#[track_caller]
fn row(ui: &ModularUI, name: &str) -> UIElement {
    let menus = ui.select("menu");
    let mut rows = menus.iter().flat_map(|menu| of::<Menu>(menu).entries());
    let is_it = |key: &MenuKey| match key {
        MenuKey::Entry { name: own, .. } => own.ends_with(name),
        MenuKey::CrossLine => false,
    };
    let found = rows.find(|(node, _)| is_it(node.key()));
    found.unwrap_or_else(|| panic!("no {name}")).1
}

/// `OsWindowGuiScaleScenario` — a window has a scale of its own, from the menu of its bar, of a tab in it, or
/// for a whole editor from the View menu; it is kept with the view, and the game's stays as it is. That a UI
/// is laid out at that scale, and what fits a small window, is up to who has the window.
#[test]
fn os_window_gui_scale() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let (desk, _) = test.desk();
    let editor = desk.editor();
    let view = desk.view("editor.view.inspector");
    assert!(editor.float(view));
    desktop.frames(5);
    let window = desktop.window();
    let ui = window.ui.borrow().clone().unwrap();
    let element = editor.floating_windows().remove(0);
    let scale = || window.placement().scale;
    assert_eq!(scale(), FOLLOW_GAME);
    let floating = of::<FloatingWindow>(&element);
    let area = of::<DockArea>(&floating.area);
    let tab = area.tab(view).unwrap();
    assert!(
        tab.size().y > 0.0,
        "its strip was empty when it was first laid out"
    );

    let pick = |on: &UIElement, name: &str| {
        desktop.press(&ui, on, 1);
        let branch = row(&ui, "editor.window.scale");
        ui.mouse_moved(branch.position() + branch.size() / 2.0);
        desktop.frames(10);
        desktop.press(&ui, &row(&ui, name), 0);
        assert!(ui.select("menu").is_empty(), "it stays open");
    };
    pick(&floating.title_bar, "1");
    assert_eq!((scale(), desktop.scale.get()), (1, GAME_SCALE));
    pick(&floating.title_bar, "options.guiScale.auto");
    assert_eq!(scale(), 0);
    pick(&tab, "editor.window.scale.follow_game");
    assert_eq!(scale(), FOLLOW_GAME);

    // It goes with the view, and into the file of a layout.
    pick(&tab, "4");
    assert!(editor.dock_back(view) && editor.float(view));
    let again = desktop.window();
    assert_eq!(again.placement().scale, 4);
    desk.load_project(None);
    if !editor.is_floating(view) {
        assert!(editor.float(view));
    }
    editor.close_project(None);
    let game = desktop.screen();
    let parts = game.root().flatten();
    let question = parts.iter().rev().find_map(|part| part.widget::<Dialog>());
    let no = question
        .expect("whether to save it")
        .buttons
        .children()
        .remove(1);
    desktop.press(&game, &no, 0);
    let kind = desk.options.project_types[0].name().to_owned();
    let layouts = desk.options.store.layout(&kind).unwrap().floating;
    let [layout] = <[FloatingLayout; 1]>::try_from(layouts).unwrap();
    assert_eq!(layout.placement.scale, 4);
    let mut saved = to_value(&layout).unwrap();
    assert_eq!(saved["guiScale"], json!(4));
    assert_eq!(from_value::<FloatingLayout>(saved.clone()).unwrap(), layout);
    saved.as_object_mut().unwrap().remove("guiScale");
    let older: FloatingLayout = from_value(saved).unwrap();
    assert_eq!(older.placement.scale, FOLLOW_GAME);
    editor.close_all_floating();
    test.host.close_screen();

    // A whole editor.
    let window = test.show();
    let own = of::<EditorWindow>(&window);
    assert!(own.pop_out());
    desktop.frames(5);
    let os = desktop.window();
    let ui = os.ui.borrow().clone().unwrap();
    let element = editor_of(&window);
    let editor = of::<Editor>(&element);
    let page = editor.appearance().unwrap();
    assert!(
        page.get().prefer_os_window,
        "or its own settings would take it back"
    );
    desktop.press(&ui, &editor.menus.children()[1], 0);
    let branch = row(&ui, "menu.view.window_size");
    ui.mouse_moved(branch.position() + branch.size() / 2.0);
    desktop.frames(10);
    row(&ui, "editor.window.scale.follow_game");
    desktop.press(&ui, &row(&ui, "1"), 0);
    assert_eq!((os.placement().scale, page.get().screen_scale), (1, 1));
    assert_eq!(desktop.scale.get(), GAME_SCALE);
    change(&page, |own| own.screen_scale = FOLLOW_GAME);
    editor.settings.apply();
    assert!(own.os_window().is_some());
    assert_eq!(os.placement().scale, FOLLOW_GAME);
}

/// The font of whatever has a text in a UI.
fn fonts(ui: &ModularUI) -> Vec<(UIElement, Option<StyleValue>)> {
    let elements = ui.elements().into_iter();
    let has_text = |own: &UIElement| {
        own.widget::<TextElement>().is_some()
            || ["text-field", "code-editor"].contains(&&*own.element_name())
    };
    let texts = elements.filter(has_text);
    texts
        .map(|own| (own.clone(), own.style_bag().computed(P::FONT)))
        .collect()
}

/// `EditorCustomFontScenario` — the font the user wants beats every one of the theme's, but for code and for
/// what is set in code; it outlives a change of the theme and a cancel, goes along into another UI, and is gone
/// without a trace once it is turned off.
#[test]
fn editor_custom_font() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let (desk, screen) = test.desk();
    let editor = desk.editor();
    let page = editor.appearance().unwrap();
    let apply = |edit: &dyn Fn(&mut Appearance)| {
        change(&page, edit);
        editor.settings.apply();
        desktop.frames(2);
    };
    let sheets = |origin| {
        let sheets = screen.styles().stylesheets().into_iter();
        sheets
            .filter(|own: &Stylesheet| own.origin() == origin)
            .map(|own| own.name())
            .collect::<Vec<_>>()
    };
    let font = |name: &str| Some(StyleValue::Identifier(name.to_owned()));
    let label = |id: &str| {
        let label = test.kit.element(TextElement::label(&test.kit));
        of::<TextElement>(&label).set_text(Text::literal(id));
        label.set_id(id);
        desk.element.add_child(&label);
        label
    };
    let (themed, inline) = (label("themed"), label("inline"));
    inline
        .style()
        .set(P::FONT, StyleValue::Identifier("ldlib2:mono".to_owned()));
    let more = "#themed:not(code-editor):not(text-field) { font: ldlib2:mono; }";
    screen
        .styles()
        .add_stylesheet(Stylesheet::parse(&test.kit.properties, more));
    apply(&|own| own.stylesheet = StylesheetManager::theme("modern"));
    let before = fonts(&screen);
    assert!(
        before
            .iter()
            .all(|(_, own)| *own != font("minecraft:uniform"))
    );
    assert_eq!(themed.style_bag().get(P::FONT), font("ldlib2:mono"));
    assert!(sheets(StyleOrigin::User).is_empty());

    let is_all_in = |ui: &ModularUI, wanted: &str| {
        let texts = fonts(ui);
        let own = texts
            .iter()
            .filter(|(own, _)| *own != inline && *own != desk.code);
        let wrong: Vec<_> = own
            .clone()
            .filter(|(_, own)| *own != font(wanted))
            .collect();
        assert!(own.count() > 10 && wrong.is_empty(), "{wrong:?}");
    };
    let set_font = |own: &mut Appearance, font: &str| {
        own.custom_font = true;
        own.font = font.to_owned();
    };
    let uniform = |own: &mut Appearance| set_font(own, "minecraft:uniform");
    apply(&uniform);
    is_all_in(&screen, "minecraft:uniform");
    let is_field = |(own, _): &(UIElement, _)| &*own.element_name() == "text-field";
    assert!(
        fonts(&screen).iter().any(is_field),
        "there are fields among them"
    );
    assert_eq!(inline.style_bag().get(P::FONT), font("ldlib2:mono"));
    assert_eq!(
        desk.code.style_bag().get(P::FONT),
        font("ldlib2:mono"),
        "code has its own"
    );
    assert_eq!(
        screen.root().style_bag().get(P::FONT),
        font("minecraft:uniform"),
        "and tooltips"
    );
    assert_eq!(sheets(StyleOrigin::User).len(), 1);
    let dialog = editor.open_settings().unwrap();
    desktop.frames(3);
    is_all_in(&screen, "minecraft:uniform");
    of::<Dialog>(&dialog).close();

    apply(&|own| own.stylesheet = StylesheetManager::theme("carbon"));
    let themes = || sheets(StyleOrigin::Stylesheet).join(" ");
    assert!(
        themes().contains("carbon") && !themes().contains("modern"),
        "{}",
        themes()
    );
    is_all_in(&screen, "minecraft:uniform");

    // Whatever a cancel puts back, the next change takes off what there was.
    editor.settings.restore();
    editor.settings.apply();
    apply(&|own| {
        own.stylesheet = StylesheetManager::theme("modern");
        set_font(own, "minecraft:default");
    });
    assert!(
        themes().contains("modern") && !themes().contains("carbon"),
        "{}",
        themes()
    );
    assert_eq!(sheets(StyleOrigin::User).len(), 1);
    is_all_in(&screen, "minecraft:default");

    for off in [
        &(|own: &mut Appearance| own.custom_font = false) as &dyn Fn(&mut Appearance),
        &|own| set_font(own, "ldlib2:no_such_font"),
    ] {
        apply(off);
        assert!(sheets(StyleOrigin::User).is_empty());
        let still = |(own, _): &&(UIElement, Option<StyleValue>)| own.ui().is_some();
        for (own, before) in before.iter().filter(still) {
            assert_eq!(
                own.style_bag().computed(P::FONT),
                *before,
                "{}",
                own.element_name()
            );
        }
        assert_eq!(screen.root().style_bag().computed(P::FONT), None);
    }

    // To another UI.
    apply(&uniform);
    let other = test
        .desktop
        .run(&test.kit.element(ldlib2::gui::ui::widget::Plain));
    desk.element.remove_self();
    other.root().add_child(&desk.element);
    other.settle();
    is_all_in(&other, "minecraft:uniform");
    let users = other.styles().stylesheets().into_iter();
    assert_eq!(
        users
            .filter(|own| own.origin() == StyleOrigin::User)
            .count(),
        1
    );
    assert!(desk.code.widget::<TextArea>().is_some());
}
