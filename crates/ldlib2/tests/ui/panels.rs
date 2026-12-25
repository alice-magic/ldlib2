//! `FileDialogPathsScenario`, `WindowTooltipBoundsScenario` and the three `UIDebugger…Scenario`s — a dialog, a
//! tooltip and a tool that is about another UI.
//!
//! The last four are about windows of the operating system in Java. A window here is another
//! [side](TestContext::as_role) of the scenario, with a screen and a pointer of its own. That a real one opens,
//! can be pinned and is drawn into is the host's.

use std::cell::{Cell, RefCell};
use std::env::temp_dir;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use glam::Vec2;
use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::elements::controls::Button;
use ldlib2::gui::ui::elements::dialog::Dialog;
use ldlib2::gui::ui::elements::file_dialog::{FileBrowser, FileRequest, file_dialog};
use ldlib2::gui::ui::elements::text_field::TextField;
use ldlib2::gui::ui::elements::tree_list::TreeList;
use ldlib2::gui::ui::util::{ClampedTooltipPositioner, FileNode, ITreeNode};
use ldlib2::gui::ui::widget::{ModularUI, Plain, UIElement};
use ldlib2::math::{Position, Size};
use ldlib2::nodegraph::gui::UiDebugger;
use ldlib2::uitest::{Failure, TestContext};
use ldlib2::utils::assets::{AssetFiles, AssetMounts, PackAssets};
use uuid::Uuid;

use crate::{of, pass, ui_of};

/// A folder that is gone with its owner.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn dialogs(t: &TestContext) -> Result<Vec<UIElement>, Failure> {
    Ok(t.query("*")?.of::<Dialog>().list())
}

fn browser(dialog: &UIElement) -> UIElement {
    let parts = dialog.flatten();
    parts
        .into_iter()
        .find(|part| part.widget::<FileBrowser>().is_some())
        .unwrap()
}

/// `FileDialogPathsScenario`.
#[test]
fn a_path_can_be_typed_as_it_is_shown_and_not_lead_out() {
    let name = format!("ldlib2-ui-file-dialog-{}", Uuid::new_v4());
    let folder = Rc::new(Folder(temp_dir().join(name)));
    let files = folder.0.join("files");
    fs::create_dir_all(files.join("inner/deep")).unwrap();
    fs::write(files.join("inner/a.txt"), "a").unwrap();
    pass("file_dialog_paths", move |t| {
        let (root, host) = (files.clone(), t.stage.tools.element(Plain));
        host.set_id("host").layout().width(400.0).height(240.0);
        t.open("a host for the dialog", ui_of(&host))?;
        let assets = Rc::new(AssetFiles {
            mounts: AssetMounts::new(&folder.0),
            packs: PackAssets::new([]),
        });
        let result: Rc<RefCell<Option<PathBuf>>> = Rc::default();
        let open = |t: &mut TestContext| {
            let result = Rc::clone(&result);
            let picked = move |path: &Path| drop(result.replace(Some(path.to_owned())));
            let request = FileRequest::new(&root, true);
            let dialog =
                file_dialog(&t.stage.tools, &assets, "file dialog", request, picked).unwrap();
            of::<Dialog>(&dialog).show(&host);
            t.frames(2)?;
            Ok::<_, Failure>(dialog)
        };
        let dialog = open(t)?;
        let own = browser(&dialog);
        let (field, tree) = (
            &of::<FileBrowser>(&own).field,
            &of::<FileBrowser>(&own).tree,
        );
        let selected = || {
            let selected = of::<TreeList<FileNode>>(tree).selected();
            selected.first().map(|node| node.key().clone())
        };
        let shown = || PathBuf::from(of::<TextField>(field).raw_text());
        // Down and up at once, for the button acts on the first and what it opens may cover it.
        let press = |t: &mut TestContext, dialog: &UIElement, class: &str| {
            let button = dialog.select(class).remove(0);
            let at = button.position() + button.size() / 2.0;
            t.require_ui()?.mouse_pressed(at, 0);
            t.require_ui()?.mouse_released(at, 0, Instant::now());
            t.frames(2)
        };
        let go = |t: &mut TestContext, path: &Path| {
            of::<TextField>(field).set_value(path.to_string_lossy().into_owned(), false);
            press(t, &dialog, ".__file-dialog_jump-to__")
        };

        let whole = of::<TreeList<FileNode>>(tree).root().unwrap();
        of::<TreeList<FileNode>>(tree).set_selected([whole], true);
        t.check_equals("the root as the tree spells it", root.clone(), shown());
        go(t, &shown())?;
        t.check_equals("which leads there, without an error", 1, dialogs(t)?.len());
        t.check_equals("and it stays selected", Some(root.clone()), selected());

        for inside in ["inner/deep", "inner"] {
            let path = root.join(inside);
            go(t, &path)?;
            t.check_equals("without an error", 1, dialogs(t)?.len());
            t.check(
                inside,
                selected().is_some_and(|own| {
                    fs::canonicalize(own).unwrap() == fs::canonicalize(&path).unwrap()
                }),
            );
        }
        let before = selected();
        go(t, &fs::canonicalize(root.join("inner")).unwrap())?;
        t.check_equals("another spelling of it", 1, dialogs(t)?.len());
        t.check_equals("is the same place", before.clone(), selected());

        go(t, root.parent().unwrap())?;
        t.check_equals("an error says why", 2, dialogs(t)?.len());
        t.check_equals("and nothing moved", before, selected());
        of::<Dialog>(&dialogs(t)?[1]).close();
        t.frames(2)?;
        press(t, &dialog, ".__confirm-button__")?;
        t.check_equals("nor is it picked", None, result.borrow().clone());
        for error in dialogs(t)? {
            of::<Dialog>(&error).close();
        }

        let dialog = open(t)?;
        let own = browser(&dialog);
        let expected = root.join("inner").join("a.txt");
        of::<TextField>(&of::<FileBrowser>(&own).field)
            .set_value(expected.to_string_lossy().into_owned(), false);
        press(t, &dialog, ".__file-dialog_jump-to__")?;
        press(t, &dialog, ".__confirm-button__")?;
        t.check_equals(
            "a file is spelled like the root",
            Some(expected),
            result.borrow().clone(),
        );
        Ok(())
    });
}

/// `WindowTooltipBoundsScenario` — a tooltip stays inside the window its UI is in, and not that of the game,
/// which is larger. Java looks for changed pixels in the band at the right edge; here it is where it goes.
#[test]
fn a_tooltip_stays_in_the_window_of_its_ui() {
    const LINES: [&str; 2] = [
        "A tooltip long enough to reach the window edge",
        "and short enough to fit once it is flipped",
    ];
    /// As `640 x 360` pixels are at a GUI scale of 2.
    const WINDOW: Size = Size::of(320, 180);
    pass("window_tooltip_bounds", |t| {
        let xml = r#"<ui><root style="width: 100%; height: 100%"><button id="hover_me" style="position: absolute; left: 55%; top: 45%; width: 52; height: 16"/></root></ui>"#;
        let root = t.stage.load(xml)?.root;
        root.find("hover_me")
            .unwrap()
            .style()
            .set_tooltips(LINES.map(str::to_owned).to_vec());
        let window = ModularUI::new(ui_of(&root), Instant::now());
        window.init(WINDOW);
        t.check(
            "it is not as large as the game's",
            window.screen() != t.screen(),
        );
        let target = window.find("hover_me").unwrap();
        let pointer = target.position() + target.size() / 2.0;
        window.mouse_moved(pointer);
        t.check_equals(
            "the tooltips",
            Some(LINES.map(str::to_owned).to_vec()),
            window.tooltips(),
        );

        let widest = LINES
            .iter()
            .map(|line| line.chars().count() * 6)
            .max()
            .unwrap() as i32;
        let whole = WINDOW.width;
        t.require(
            "it is wide enough to stick out",
            widest as f32 > 0.53 * whole as f32,
        )?;
        t.require(
            "and narrow enough to fit",
            (widest as f32) < 0.92 * whole as f32 - 8.0,
        )?;
        let place = |screen| {
            let pointer = Position::of(pointer.x as i32, pointer.y as i32);
            ClampedTooltipPositioner::position_tooltip(screen, pointer, Size::of(widest, 20))
        };
        let own = place(window.screen());
        t.check("inside of the window", own.x >= 0);
        let end = (own.x + widest) as f32;
        t.check("and off its right edge", end <= 0.92 * whole as f32);
        t.check("on the left of the pointer", (own.x as f32) < pointer.x);
        let wrong = place(t.screen());
        t.check(
            "where that of the game would not have it",
            wrong.x + widest > whole,
        );
        Ok(())
    });
}

/// A screen with a button in its corner, that counts how often it was pressed.
fn counting_screen(t: &TestContext, id: &str) -> (UIElement, Rc<Cell<u32>>) {
    let root = t.stage.load(&format!(
        r#"<ui><root style="width: 100%; height: 100%"><button id="{id}" style="position: absolute; right: 20; bottom: 20; width: 60; height: 20"/></root></ui>"#
    ));
    let (root, presses) = (root.unwrap().root, Rc::new(Cell::new(0)));
    let count = Rc::clone(&presses);
    of::<Button>(&root.find(id).unwrap()).on_click(move |_| count.set(count.get() + 1));
    (root, presses)
}

/// A press as a host makes one: the debugger has the first say.
fn press(own: &UiDebugger, ui: &ModularUI, at: Vec2) {
    ui.mouse_moved(at);
    if !own.pick() {
        ui.mouse_pressed(at, 0);
        ui.mouse_released(at, 0, Instant::now());
    }
}

/// `UIDebuggerScenario` and `UIDebuggerMultiWindowScenario`: what is picked is not pressed, in the UI the
/// debugger lies over and in one of another window, and the UI it turned away from is its own again.
#[test]
fn what_a_debugger_picks_is_not_pressed() {
    pass("ui_debugger", |t| {
        let (root, presses) = counting_screen(t, "game_button");
        t.open("the UI of the game", ui_of(&root))?;
        let (tool_root, tool_presses) = counting_screen(t, "tool_button");
        t.as_role("tool", |t| t.open("a UI in a window", ui_of(&tool_root)))?;
        let (game, mut tool) = (t.require_ui()?, None);
        t.as_role("tool", |t| {
            tool = Some(t.require_ui()?);
            Ok(())
        })?;
        let tool = tool.unwrap();

        // F3: it lies over the UI it is about.
        let element = t
            .stage
            .tools
            .element(UiDebugger::new(&t.stage.tools, Some(&game)));
        let own = of::<UiDebugger>(&element);
        root.add_child(&element);
        own.set_floating(true);
        t.frames(3)?;
        t.check("it floats", own.is_floating());
        let button = root.find("game_button").unwrap();
        let at = button.position() + button.size() / 2.0;
        t.check(
            "without focus mode a press is a press",
            !own.is_focus_mode(),
        );
        press(own, &game, at);
        t.check_equals("of the button", 1, presses.get());

        let toggle = own.focus_toggle.clone();
        own.set_focus_mode(true);
        game.mouse_moved(at);
        let pointed_out = own.pointed_out();
        t.check(
            "it points out what is under the pointer",
            pointed_out
                .as_ref()
                .is_some_and(|hit| button.is_ancestor_of(hit)),
        );
        press(own, &game, at);
        t.check(
            "which is selected",
            own.selected().is_some_and(|picked| {
                button.is_ancestor_of(&picked) || picked.is_ancestor_of(&button)
            }),
        );
        t.check(
            "and not the whole screen",
            own.selected() != Some(root.clone()),
        );
        t.check_equals("and not pressed", 1, presses.get());
        own.set_focus_mode(false);
        t.check(
            "the toggle follows",
            !of::<ldlib2::gui::ui::elements::controls::Toggle>(&toggle).value(),
        );

        // The title bar's toggle: the same debugger, in a window.
        let picked = own.selected();
        let holder = t.stage.tools.element(Plain);
        holder.layout().width(400.0).height(230.0);
        holder.add_child(&element);
        own.set_floating(false);
        t.as_role("debugger", |t| {
            t.open("the window of the debugger", ui_of(&holder))
        })?;
        t.frames(3)?;
        t.check(
            "it left the UI of the game",
            game.elements().iter().all(|part| *part != element),
        );
        t.check("and fills its window", element.size() == holder.size());

        // Pointed at the other window.
        own.set_target(Some(&game));
        t.check(
            "it goes on where it was",
            picked.is_none_or(|picked| own.select(&picked)),
        );
        own.set_target(Some(&tool));
        t.check(
            "now it is about the other",
            own.target() == Some(tool.clone()),
        );
        t.frames(3)?;
        own.set_focus_mode(true);
        let tool_button = tool_root.find("tool_button").unwrap();
        let there = tool_button.position() + tool_button.size() / 2.0;
        press(own, &tool, there);
        t.check(
            "it picks in the space of that window",
            own.selected()
                .is_some_and(|picked| tool_button.is_ancestor_of(&picked) || picked == tool_button),
        );
        t.check_equals("without a press", 0, tool_presses.get());

        game.mouse_pressed(at, 0);
        t.check_equals("the UI it left is its own again", 2, presses.get());
        tool.close();
        t.check(
            "and with its window it has nothing to look at",
            !own.is_target_there(),
        );
        Ok(())
    });
}
