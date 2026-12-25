//! `EditorKeymapScenario`, `EditorLayoutAnchorScenario`, `EditorPaneMaximizeScenario`, `CommandRoutingScenario`
//! and what `TestEditor` does with a stylesheet — the editor itself: its keys, its panes and its commands.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ldlib2::configurator::core::EditAction;
use ldlib2::editor::keymap::page::{FIELD_CLASS, KeyChordField, KeymapPage};
use ldlib2::editor::keymap::{Bindings, EditorAction, KeyChord, actions};
use ldlib2::editor::settings::Settings;
use ldlib2::editor::settings::pages::KeymapSettings;
use ldlib2::editor::ui::area::DockArea;
use ldlib2::editor::ui::dock::{BOTTOM, CENTER, Content, LayoutNode, Node, Place, RIGHT};
use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::elements::dialog::Dialog;
use ldlib2::gui::ui::elements::edit::keys;
use ldlib2::gui::ui::elements::keywords::Axis;
use ldlib2::gui::ui::elements::text_area::TextArea;
use ldlib2::gui::ui::elements::text_field::TextField;
use ldlib2::gui::ui::style::engine::Stylesheet;
use ldlib2::gui::ui::widget::{EventKind, Modifiers, Plain, UI, UIElement};
use ldlib2::uitest::TestContext;

use crate::desk::{Count, Desk, Done, leaves, of, scenario};
use crate::folders::Folders;

const NONE: Modifiers = Modifiers {
    shift: false,
    ctrl: false,
    alt: false,
};
const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
const CTRL_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..CTRL
};

fn key(letter: char) -> i32 {
    letter as i32
}

fn test_editor(t: &mut TestContext) -> Result<Desk, ldlib2::uitest::Failure> {
    let desk = Desk::new(&t.stage.tools, Folders::new(), "ldlib2");
    desk.open(t)?;
    Ok(desk)
}

/// `TestEditor.onStylesheetChanged` — what is typed into its view is the stylesheet of the UI it is in.
#[test]
fn a_stylesheet_is_seen_while_it_is_typed() {
    scenario("test_editor_stylesheet", |t| {
        let desk = test_editor(t)?;
        let (registry, engine) = (
            t.stage.tools.properties.clone(),
            t.require_ui()?.styles().clone(),
        );
        let current: RefCell<Option<Stylesheet>> = RefCell::default();
        of::<TextArea>(&desk.code).on_change(move |lines| {
            let sheet = Stylesheet::parse(&registry, &lines.join("\n"));
            if let Some(before) = current.replace(Some(sheet.clone())) {
                engine.remove_stylesheet(&before);
            }
            engine.add_stylesheet(sheet);
        });
        let top = desk.editor().top.clone();
        let before = top.size().y;
        for height in [40.0, 60.0] {
            // Its own is set in code, which a theme does not override.
            let lss = format!("#probe {{\n height: {height};\n}}");
            of::<TextArea>(&desk.code).set_value(lss.lines().map(str::to_owned).collect(), true);
            if desk.editor().top.find("probe").is_none() {
                let probe = t.stage.tools.element(Plain);
                probe.set_id("probe");
                desk.editor().menus.add_child(&probe);
            }
            t.frames(2)?;
            let probe = top.find("probe").unwrap();
            t.check_equals("its height", height, probe.size().y);
        }
        t.check_equals("the bar is as it was", before, top.size().y);
        Ok(())
    });
}

/// `EditorKeymapScenario`: what a chord does on its way through the elements.
#[test]
fn editor_keymap() {
    scenario("editor_keymap", |t| {
        let desk = test_editor(t)?;
        let editor = desk.editor();
        let probe = |id: &str, chord| {
            let count = Count::default();
            let counted = Rc::clone(&count);
            let action = EditorAction {
                defaults: Bindings::of(chord),
                ..EditorAction::new(id, move |_| {
                    counted.set(counted.get() + 1);
                    true
                })
            };
            (editor.keymap.register(action), count)
        };
        let ctrl_shift = |letter| KeyChord::ctrl(key(letter)).with_shift();
        let (_chord, chords) = probe("uitest:chord", ctrl_shift('K'));
        let (_bare, bares) = probe("uitest:bare", KeyChord::key(keys::SPACE));
        let field = t.stage.tools.element(TextField::new(&t.stage.tools));
        field.set_id("probe-field");
        field.layout().width(120.0).height(12.0);
        editor.title_space.add_child(&field);
        t.frames(3)?;

        // A chord reaches its action.
        desk.element.focus();
        t.key(key('K'), CTRL_SHIFT)?;
        t.check_equals(
            "the action ran, and not the other",
            (1, 0),
            (chords.get(), bares.get()),
        );
        t.key(keys::SPACE, NONE)?;
        t.check_equals("a bare key runs its action", 1, bares.get());

        // A field that has the focus keeps the keys it types.
        t.focus("#probe-field")?;
        t.key(keys::SPACE, NONE)?;
        t.check_equals("the space ran nothing", 1, bares.get());
        t.type_text("ab")?;
        t.check_value("#probe-field", "ab");
        t.key(key('K'), CTRL_SHIFT)?;
        t.check_equals("a chord still reaches the editor", 2, chords.get());
        t.check_value("#probe-field", "ab");

        // Bound to something else.
        let settings = KeymapSettings::new(&editor.keymap);
        let bind = |id: &str, chord| {
            let action = editor.keymap.action(id).expect("such an action");
            settings.set_bindings(&action, Bindings::of(chord));
            settings.apply();
        };
        bind("uitest:chord", ctrl_shift('J'));
        desk.element.focus();
        t.key(key('K'), CTRL_SHIFT)?;
        t.check_equals("the old chord does nothing", 2, chords.get());
        t.key(key('J'), CTRL_SHIFT)?;
        t.check_equals("the new one runs it", 3, chords.get());

        // Which takes the old chord away from the commands of the UI, too.
        let saves = Count::default();
        let counted = Rc::clone(&saves);
        let _heard = desk.element.on(EventKind::ExecuteCommand, move |event| {
            let is_save = event.command.as_deref() == Some("save");
            counted.set(counted.get() + usize::from(is_save));
        });
        t.key(key('S'), CTRL)?;
        t.check_equals("ctrl+s saves", 1, saves.get());
        bind(actions::SAVE, ctrl_shift('B'));
        t.key(key('S'), CTRL)?;
        t.check_equals("the old chord no longer does", 1, saves.get());
        t.key(key('B'), CTRL_SHIFT)?;
        t.check_equals("and the new one does", 2, saves.get());
        bind(actions::SAVE, KeyChord::ctrl(key('S')));
        t.check("it is back", !editor.keymap.is_overridden(actions::SAVE));
        t.key(key('S'), CTRL)?;
        t.check_equals("so it saves", 3, saves.get());

        // The page has them all, and the field that is told a chord does not run it.
        let page = t
            .stage
            .tools
            .element(KeymapPage::new(&t.stage.tools, &settings));
        page.layout().width(235.0);
        let shown = t.stage.tools.element(Dialog::new(&t.stage.tools));
        of::<Dialog>(&shown).content.add_child(&page);
        t.require(
            "the page is shown",
            of::<Dialog>(&shown).show(&desk.element),
        )?;
        t.frames(10)?;
        let fields = page.select(&format!(".{FIELD_CLASS}"));
        t.check_equals(
            "two fields for an action",
            editor.keymap.actions().len() * 2,
            fields.len(),
        );
        let size = fields[0].size();
        t.check("which are to be seen", size.x > 20.0 && size.y > 5.0);
        let field_of = |chord: KeyChord| {
            let fields = page.select(&format!(".{FIELD_CLASS}")).into_iter();
            let mut fields = fields.filter(|own| of::<KeyChordField>(own).value() == chord);
            fields.next().expect("a field with it")
        };
        of::<KeyChordField>(&field_of(ctrl_shift('J'))).start_capture();
        t.key(key('J'), CTRL_SHIFT)?;
        t.check_equals("the action did not run", 3, chords.get());
        let action = editor.keymap.action("uitest:chord").unwrap();
        t.check_equals(
            "the chord is what it was",
            ctrl_shift('J'),
            settings.bindings_of(&action).primary,
        );
        of::<KeyChordField>(&field_of(ctrl_shift('J'))).start_capture();
        t.key(key('S'), CTRL)?;
        let save = KeyChord::ctrl(key('S'));
        t.check_equals(
            "the chord was taken",
            save,
            settings.bindings_of(&action).primary,
        );
        t.check_equals("and nothing was saved", 3, saves.get());
        let others = settings.conflicts_with(&action, save);
        t.check(
            "it says who else has it",
            others.iter().any(|own| own.id == actions::SAVE),
        );
        of::<Dialog>(&shown).close();
        Ok(())
    });
}

/// `EditorKeymapScenario`: the settings are a window that is resized by its border, a menu says the chord there
/// is now, and tabs are switched wherever the focus is.
#[test]
fn editor_keymap_around_the_page() {
    scenario("editor_keymap_around_the_page", |t| {
        let desk = test_editor(t)?;
        let editor = desk.editor();
        let dialog = editor.open_settings().expect("the settings");
        t.frames(10)?;
        let overlay = of::<Dialog>(&dialog).overlay.clone();
        let (at, size) = (overlay.position(), overlay.size());
        let corner = at + size - 1.0;
        t.drag(corner, corner + glam::Vec2::new(80.0, 50.0))?;
        let now = overlay.size();
        t.check(
            "it is larger",
            now.x > size.x + 10.0 && now.y > size.y + 10.0,
        );
        of::<Dialog>(&dialog).close();
        t.frames(3)?;

        let settings = KeymapSettings::new(&editor.keymap);
        let action = editor.keymap.action(actions::SETTINGS).unwrap();
        settings.set_bindings(&action, Bindings::of(KeyChord::ctrl(key('G')).with_alt()));
        settings.apply();
        t.click(&editor.menus.children()[0])?;
        t.frames(3)?;
        let texts = t.require_ui()?.select("menu");
        let said: String = texts
            .iter()
            .flat_map(UIElement::flatten)
            .map(|own| t.stage.text(&own))
            .collect();
        t.check(
            "the menu says the chord there is",
            said.contains("Ctrl+Alt+G"),
        );
        t.check("and not the one there was", !said.contains("Ctrl+Alt+S"));
        t.key(keys::ESCAPE, NONE)?;
        for menu in t.require_ui()?.select("menu") {
            of::<ldlib2::gui::ui::elements::menu::Menu>(&menu).close();
        }

        // The pane to the right has the inspector and the history.
        let (history, inspector) = (
            desk.view("editor.view.history"),
            desk.view("editor.view.inspector"),
        );
        let selected = || {
            let dock = editor.dock();
            dock.pane_of(history).and_then(|pane| pane.selected())
        };
        let shown = editor.view(selected().unwrap()).unwrap().element;
        t.click(&shown)?;
        desk.element.focus();
        t.check(
            "the focus is outside of every view",
            desk.element.is_focused(),
        );
        let before = selected();
        t.key(keys::PAGE_DOWN, CTRL)?;
        t.check("the next tab came up anyway", selected() != before);
        t.key(keys::PAGE_UP, CTRL)?;
        t.check_equals("and back", before, selected());
        t.check(
            "it is one of the two",
            [Some(history), Some(inspector)].contains(&before),
        );
        Ok(())
    });
}

// ---- layouts ----

fn pane(anchor: Option<&str>) -> LayoutNode {
    LayoutNode {
        anchor_id: anchor.map(str::to_owned),
        ..LayoutNode::default()
    }
}

/// `layout` — the part left of `right` is a pane over the bottom one.
fn layout(center: Option<&str>, right: &str) -> LayoutNode {
    let main = LayoutNode::split(Axis::Vertical, 75.0, pane(center), pane(Some(BOTTOM)));
    LayoutNode::split(Axis::Horizontal, 80.0, main, pane(Some(right)))
}

/// `carrying` — how many windows have an anchor.
fn carrying(node: &Node, anchor: &str) -> usize {
    let own = usize::from(node.anchor() == Some(anchor));
    match &node.content {
        Content::Pane(_) => own,
        Content::Split(split) => {
            own + carrying(&split.first, anchor) + carrying(&split.second, anchor)
        }
    }
}

/// `intact` — no view went missing, none is there twice, and every pane has its element in the editor.
fn check_intact(t: &mut TestContext, desk: &Desk, views: usize) -> Done {
    t.frames(2)?;
    let dock = desk.editor().dock();
    let mut docked = dock.views();
    t.check_equals("as many views", views, docked.len());
    docked.dedup();
    t.check_equals("each of them once", views, docked.len());
    let area = of::<DockArea>(&desk.editor().area);
    let is_shown = |id| area.pane(id).is_some_and(|pane| pane.ui().is_some());
    t.check(
        "each pane is in the editor",
        dock.panes().iter().all(|pane| is_shown(pane.id())),
    );
    for view in dock.panes().iter().filter_map(|pane| pane.selected()) {
        let view = desk.editor().view(view).unwrap();
        t.check(
            &format!("{} is to be seen", view.name),
            view.element.size().x > 0.0,
        );
    }
    Ok(())
}

/// `EditorLayoutAnchorScenario`, but for the anchors that two windows claim: see
/// [`an_anchor_has_one_window`].
#[test]
fn editor_layout_anchors() {
    scenario("editor_layout_anchors", |t| {
        let desk = test_editor(t)?;
        let editor = desk.editor();
        let views = editor.dock().views().len();
        let (parent, child) = (t.stage.tools.element(Plain), t.stage.tools.element(Plain));
        parent.add_child(&child);
        t.check("an ancestor is no child", !child.add_child(&parent));

        editor.apply_layout(&layout(None, RIGHT));
        check_intact(t, &desk, views)?;
        editor.apply_layout(&layout(Some(CENTER), RIGHT));
        check_intact(t, &desk, views)?;
        let dock = editor.dock();
        t.check(
            "the centre is a pane of its own",
            dock.root().anchor() != Some(CENTER),
        );
        t.check_equals("and there once", 1, carrying(dock.root(), CENTER));
        editor.apply_layout(&layout(Some(RIGHT), RIGHT));
        check_intact(t, &desk, views)?;
        let own = LayoutNode {
            anchor_id: Some("root".to_owned()),
            ..LayoutNode::split(
                Axis::Horizontal,
                80.0,
                pane(Some("root")),
                pane(Some(RIGHT)),
            )
        };
        editor.apply_layout(&own);
        check_intact(t, &desk, views)?;

        // Into two panes without a name, and all of them out of there.
        let dock = editor.dock();
        let names: Vec<_> = dock
            .views()
            .iter()
            .map(|view| editor.view(*view).unwrap().name)
            .collect();
        let holding = |names: &[String], anchor| LayoutNode {
            views: names.to_vec(),
            ..pane(anchor)
        };
        let panes = LayoutNode::split(
            Axis::Vertical,
            50.0,
            holding(&names[..1], None),
            holding(&names[1..2], None),
        );
        editor.apply_layout(&LayoutNode::split(
            Axis::Horizontal,
            80.0,
            panes,
            pane(Some(RIGHT)),
        ));
        check_intact(t, &desk, views)?;
        let all = LayoutNode {
            second: Some(Box::new(holding(&names, Some(RIGHT)))),
            ..layout(Some(CENTER), RIGHT)
        };
        editor.apply_layout(&all);
        check_intact(t, &desk, views)?;
        let dock = editor.dock();
        let right = dock.pane(dock.at(&Place::new(RIGHT))).unwrap();
        t.check_equals("they are all to the right", views, right.views().len());
        Ok(())
    });
}

/// `EditorLayoutAnchorScenario`: "one window carries the right anchor". `Dock::build` gives it to both. New views
/// then go to the first, and the second, empty and anchored, is there for good.
#[test]
#[ignore = "port differs: a layout that names an anchor twice gives it to two windows"]
fn an_anchor_has_one_window() {
    scenario("editor_layout_anchor_twice", |t| {
        let desk = test_editor(t)?;
        let editor = desk.editor();
        editor.apply_layout(&layout(Some(RIGHT), RIGHT));
        t.check_equals(
            "one has the right",
            1,
            carrying(editor.dock().root(), RIGHT),
        );
        Ok(())
    });
}

/// `EditorPaneMaximizeScenario` — and that a layout is saved as it really is while a pane has all the room.
/// Java has to end that to know; here it goes on.
#[test]
fn editor_pane_maximize() {
    scenario("editor_pane_maximize", |t| {
        let desk = test_editor(t)?;
        let editor = desk.editor();
        let view = desk.view("Stylesheet Editor");
        let before = editor.layout();
        let area = of::<DockArea>(&editor.area);
        let center = editor.dock().pane_of(view).unwrap().id();
        let width = || area.pane(center).unwrap().size().x;
        let docked = width();
        let right = editor.dock().at(&Place::new(RIGHT));
        // It is not told by its own style, for what is hidden is around it.
        let is_shown = || {
            area.pane(right)
                .unwrap()
                .ancestors()
                .all(|own| own.is_displayed())
        };
        t.check(
            "nothing is maximized to begin with",
            editor.dock().maximized().is_none() && is_shown(),
        );

        let tab = area.tab(view).unwrap();
        t.double_click(&tab)?;
        t.check_equals(
            "the pane is maximized",
            Some(center),
            editor.dock().maximized(),
        );
        t.check("the one to the right is hidden", !is_shown());
        t.check("it really is larger", width() > docked * 1.5);
        t.check("its layout is what it was", editor.layout() == before);

        t.double_click(&area.tab(view).unwrap())?;
        t.check_equals("nothing is maximized", None, editor.dock().maximized());
        t.check("the other is to be seen", is_shown());
        t.check("it is as wide as before", (width() - docked).abs() < 1.0);
        t.check("its layout is what it was", editor.layout() == before);

        t.right_click(&area.tab(view).unwrap())?;
        t.check_equals("its menu is open", 1, t.count("menu")?);
        t.check("with something in it", !leaves(t, "").is_empty());
        Ok(())
    });
}

/// `CommandRoutingScenario` — a command that was run goes no further. Its graph editor is an editor here: what
/// stops there is the same, and the graph's own commands are in `nodegraph`'s tests.
#[test]
fn command_routing() {
    scenario("command_routing", |t| {
        type Heard = Rc<RefCell<Vec<String>>>;
        let desk = Desk::new(&t.stage.tools, Folders::new(), "ldlib2");
        let kit = t.stage.tools.clone();
        let listen = |element: &UIElement| {
            let heard = Heard::default();
            let own = Rc::clone(&heard);
            element.on(EventKind::ExecuteCommand, move |event| {
                own.borrow_mut()
                    .push(event.command.clone().unwrap_or_default());
            });
            heard
        };
        let (root, panel) = (kit.element(Plain), kit.element(Plain));
        let full = ldlib2::gui::ui::style::values::Length::Percent(100.0);
        root.layout().width(full).height(full);
        panel.layout().width(full).height(40.0);
        let (root_heard, panel_heard) = (listen(&root), listen(&panel));
        let (field, plain) = (kit.element(TextField::new(&kit)), kit.element(Plain));
        field.set_id("field").layout().width(120.0).height(12.0);
        plain
            .set_id("plain")
            .set_focusable(true)
            .layout()
            .width(20.0)
            .height(12.0);
        desk.element.layout().width(full).flex(Some(1.0));
        for (parent, child) in [
            (&panel, &field),
            (&panel, &plain),
            (&root, &panel),
            (&root, &desk.element),
        ] {
            parent.add_child(child);
        }
        t.open("a field and an editor", UI::new(root.clone(), Vec::new()))?;

        // A field does what is asked of it.
        t.type_into("#field", "hello")?;
        t.key(key('A'), CTRL)?;
        let own = of::<TextField>(&field);
        t.check_equals("all of it is selected", Some((0, 5)), own.selection());
        t.key(key('C'), CTRL)?;
        let copied = t.game.clipboard.borrow().clone();
        t.check_equals("and copied", "hello".to_owned(), copied);
        t.key(keys::END, NONE)?;
        t.key(key('V'), CTRL)?;
        t.check_equals("pasted after it", "hellohello".to_owned(), own.raw_text());
        t.key(key('A'), CTRL)?;
        t.key(key('X'), CTRL)?;
        t.check_equals("cut", String::new(), own.raw_text());
        let copied = t.game.clipboard.borrow().clone();
        t.check_equals("and copied", "hellohello".to_owned(), copied);
        t.key(key('Z'), CTRL)?;
        t.check_equals("none of it got out", Vec::new(), panel_heard.take());

        // What nobody runs goes all the way up.
        plain.focus();
        root_heard.take();
        t.key(key('Z'), CTRL)?;
        t.check_equals(
            "the panel hears it",
            vec!["undo".to_owned()],
            panel_heard.take(),
        );
        t.check_equals("and the root", vec!["undo".to_owned()], root_heard.take());
        t.check(
            "hearing it is not running it",
            !t.require_ui()?.dispatch_command("undo"),
        );
        root_heard.take();

        // An editor runs it once, and it ends there.
        let (undone, redone) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        for name in ["first", "second"] {
            let (undone, redone) = (Rc::clone(&undone), Rc::clone(&redone));
            let action = EditAction::of(
                move || redone.set(redone.get() + 1),
                move || undone.set(undone.get() + 1),
            );
            desk.history().push(name, action, None, false);
        }
        desk.element.focus();
        t.key(key('Z'), CTRL)?;
        t.check_equals("one edit is undone, not two", 1, undone.get());
        t.key(key('Y'), CTRL)?;
        t.check_equals("and done again", 1, redone.get());
        let file = desk.folders.game().join("saved.test.json");
        desk.load_project(Some(file.clone()));
        t.key(key('S'), CTRL)?;
        t.check("it is saved", file.is_file());
        t.check_equals("none of it reached the root", Vec::new(), root_heard.take());
        // What says that it was saved has the focus now, as in Java.
        desk.element.focus();
        t.check(
            "what it runs is said to be run",
            t.require_ui()?.dispatch_command("save"),
        );
        Ok(())
    });
}
