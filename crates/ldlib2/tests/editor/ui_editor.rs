//! `UIEditorHistoryScenario` and `UIEditorHudScenario` — a UI that is edited: what is undone keeps the elements
//! there are, and a HUD is as large as the game's screen. That the game is seen behind it is pixels.

use std::cell::RefCell;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::client::capture::GameFrame;
use ldlib2::editor::resource::kind::new_hud;
use ldlib2::gui::editor::EditorTools;
use ldlib2::gui::editor::hierarchy::{ElementNode, Hierarchy};
use ldlib2::gui::editor::template::TemplateView;
use ldlib2::gui::ui::elements::container::{Tab, TabView};
use ldlib2::gui::ui::elements::edit::keys;
use ldlib2::gui::ui::elements::graph_view::GraphView;
use ldlib2::gui::ui::elements::tree_list::TreeList;
use ldlib2::gui::ui::style::properties::PropertyRegistry as P;
use ldlib2::gui::ui::style::values::{Length, StyleValue};
use ldlib2::gui::ui::template::UITemplate;
use ldlib2::gui::ui::widget::{Modifiers, Plain, UI, UIElement};
use ldlib2::math::Size;
use ldlib2::uitest::{Failure, HarnessGame, Stage, TestContext};

use crate::desk::{Done, check_names, of, pick, scenario};

const CTRL: Modifiers = Modifiers {
    shift: false,
    ctrl: true,
    alt: false,
};
const SCREEN: Size = Size {
    width: 480,
    height: 270,
};

/// A `UIEditorView` on the whole screen, and what it was told to save.
struct View {
    tools: EditorTools,
    element: UIElement,
    saved: Rc<RefCell<Vec<UITemplate>>>,
}

impl View {
    fn open(
        t: &mut TestContext,
        template: impl Fn(&EditorTools) -> UITemplate,
    ) -> Result<Self, Failure> {
        let stage = Stage::new(HarnessGame::default());
        let game = Rc::new(GameFrame::default());
        game.set_screen(SCREEN);
        let tools = EditorTools {
            kit: stage.tools,
            elements: Rc::new(RefCell::new(stage.elements)),
            sheets: Rc::new(RefCell::new(stage.sheets)),
            game,
        };
        let element = tools.kit.element(TemplateView::new(&tools));
        element
            .layout()
            .width(Length::Percent(100.0))
            .height(Length::Percent(100.0));
        let saved = Rc::default();
        let view = Self {
            tools,
            element,
            saved,
        };
        t.open("ui_editor", UI::new(view.element.clone(), Vec::new()))?;
        view.load(&template(&view.tools));
        t.frames(5)?;
        Ok(view)
    }

    fn load(&self, template: &UITemplate) {
        let saved = Rc::clone(&self.saved);
        self.own().load(template, move |template| {
            saved.borrow_mut().push(template.clone());
            true
        });
    }

    fn own(&self) -> &TemplateView {
        of(&self.element)
    }

    fn hierarchy(&self) -> &Hierarchy {
        of(&self.own().hierarchy)
    }

    fn root(&self) -> UIElement {
        self.own().preview().expect("it is open").root().clone()
    }

    /// `Ctrl+Z` and `Ctrl+Y`, so often, with the focus on the editor.
    fn press(&self, t: &mut TestContext, letter: char, times: usize) -> Done {
        self.element.focus();
        (0..times).try_for_each(|_| t.key(letter as i32, CTRL))
    }
}

fn ids(parent: &UIElement) -> Vec<String> {
    parent
        .children()
        .iter()
        .map(|own| own.id().to_string())
        .collect()
}

/// `buildUI` — `doc` with `panel`, that has `a`, `b` and `c`, and a tab view with a tab.
fn document(tools: &EditorTools) -> UITemplate {
    let plain = |id: &str| {
        let element = tools.kit.element(Plain);
        element.set_id(id);
        element
    };
    let (root, panel) = (plain("doc"), plain("panel"));
    for id in ["a", "b", "c"] {
        panel.add_child(&plain(id));
    }
    let tabs = tools.kit.element(TabView::new(&tools.kit));
    let (tab, content) = (tools.kit.element(Tab::new(&tools.kit)), plain(""));
    of::<Tab>(&tab).set_text("one");
    content.add_child(&plain("inside"));
    of::<TabView>(&tabs).add_tab(&tab, &content, None);
    root.add_child(&panel);
    root.add_child(&tabs);
    UITemplate::of(&root, Vec::new())
}

/// `UIEditorHistoryScenario`, but for its tabs.
#[test]
fn ui_editor_history() {
    scenario("ui_editor_history", |t| {
        let view = View::open(t, document)?;
        let panel = view.root().children()[0].clone();
        let [a, b, c] = <[UIElement; 3]>::try_from(panel.children()).expect("three of them");
        let (abc, bc) = (["a", "b", "c"], ["b", "c"]);
        let hierarchy = view.hierarchy();

        // The first edit there is.
        t.check(
            "a is selected",
            hierarchy.focus(&a) && hierarchy.remove_selected(),
        );
        check_names(t, "a is gone", &bc, &ids(&panel));
        view.press(t, 'Z', 1)?;
        check_names(t, "it is back, and first", &abc, &ids(&panel));
        t.check("as the same element", panel.children()[0] == a);
        view.press(t, 'Y', 1)?;
        check_names(t, "it is gone again", &bc, &ids(&panel));
        view.press(t, 'Z', 1)?;
        check_names(t, "and back again", &abc, &ids(&panel));

        // A paste.
        t.check(
            "b is copied",
            hierarchy.focus(&b) && hierarchy.copy_selected(),
        );
        t.check(
            "into the panel",
            hierarchy.focus(&panel) && hierarchy.paste(),
        );
        check_names(
            t,
            "the copy is the last",
            &["a", "b", "c", "b"],
            &ids(&panel),
        );
        let pasted = panel.children()[3].clone();
        view.press(t, 'Z', 1)?;
        let same = [a.clone(), b.clone(), c.clone()];
        t.check("the others were left alone", panel.children() == same);
        view.press(t, 'Y', 1)?;
        t.check(
            "it is the same copy",
            panel.children().last() == Some(&pasted),
        );
        view.press(t, 'Z', 1)?;

        // The name of the panel, in the inspector, and then something in it.
        rename(t, &view, &panel, "panel_renamed")?;
        t.check(
            "c is selected",
            hierarchy.focus(&c) && hierarchy.remove_selected(),
        );
        check_names(t, "c is gone", &["a", "b"], &ids(&panel));
        // The first record of an object brings its state before that along, as a step of its own.
        view.press(t, 'Z', 3)?;
        t.check_equals("its name is back", "panel", &*panel.id());
        t.check("nothing in it was made again", panel.children() == same);
        view.press(t, 'Y', 3)?;
        t.check_equals("and gone", "panel_renamed", &*panel.id());
        check_names(t, "c is gone from this panel", &["a", "b"], &ids(&panel));
        t.check("and is nowhere", c.parent().is_none());

        // A name right after a paste is an edit of its own.
        t.check(
            "a is copied",
            hierarchy.focus(&a) && hierarchy.copy_selected(),
        );
        t.check(
            "into the panel",
            hierarchy.focus(&panel) && hierarchy.paste(),
        );
        rename(t, &view, &panel, "panel_edited")?;
        view.press(t, 'Z', 1)?;
        t.check_equals("the name goes first", "panel_renamed", &*panel.id());
        check_names(t, "the paste stays", &["a", "b", "a"], &ids(&panel));
        view.press(t, 'Z', 1)?;
        check_names(t, "and goes next", &["a", "b"], &ids(&panel));
        view.press(t, 'Y', 2)?;
        check_names(t, "it is pasted", &["a", "b", "a"], &ids(&panel));
        t.check_equals("and has the name", "panel_edited", &*panel.id());

        // With nothing selected, it goes into the root.
        t.check(
            "a is copied",
            hierarchy.focus(&a) && hierarchy.copy_selected(),
        );
        let list = of::<TreeList<ElementNode>>(&hierarchy.list);
        list.set_selected([], true);
        let area = &view.own().hierarchy;
        let below = area.position() + Vec2::new(area.size().x / 2.0, area.size().y - 3.0);
        t.right_click(below)?;
        t.check("nothing is selected", hierarchy.selected().is_empty());
        pick(t, "menu.paste")?;
        t.check_equals("the root has one more", 3, view.root().children().len());
        t.check_equals("which is a", "a", &*view.root().children()[2].id());
        view.press(t, 'Z', 1)?;
        t.check_equals("until it is undone", 2, view.root().children().len());
        Ok(())
    });
}

/// Types another id for an element into the inspector.
fn rename(t: &mut TestContext, view: &View, element: &UIElement, name: &str) -> Done {
    t.require("it is in the tree", view.hierarchy().focus(element))?;
    t.frames(3)?;
    let old = element.id();
    let fields = view.own().inspector.select("text-field").into_iter();
    let field = fields.into_iter().find(|own| t.stage.text(own) == *old);
    let field = field.ok_or_else(|| Failure::new(format!("No field says {old}")))?;
    field.set_id("the-id");
    t.type_into("#the-id", name)?;
    t.key(keys::ENTER, Modifiers::default())?;
    field.set_id("");
    t.require("it has the name", *element.id() == *name)
}

/// `UIEditorHistoryScenario`: a tab goes and comes with what it shows.
#[test]
fn ui_editor_history_of_tabs() {
    scenario("ui_editor_history_of_tabs", |t| {
        let view = View::open(t, document)?;
        let hierarchy = view.hierarchy();
        let element = view.root().children()[1].clone();
        let tabs = of::<TabView>(&element);
        let tab = tabs.tabs()[0].clone();
        let content = tabs.content_of(&tab).expect("it shows something");
        check_names(t, "with something in it", &["inside"], &ids(&content));
        t.check(
            "the tab is selected",
            hierarchy.focus(&tab) && hierarchy.remove_selected(),
        );
        t.check("it is gone", tabs.tabs().is_empty());
        t.check("with what it shows", content.parent().is_none());
        for _ in 0..2 {
            view.press(t, 'Z', 1)?;
            t.check(
                "it shows the same",
                tabs.content_of(&tab).as_ref() == Some(&content),
            );
            t.check(
                "where that is shown",
                content.parent().as_ref() == Some(&tabs.content),
            );
            t.check(
                "and is in front, as before",
                tabs.selected().as_ref() == Some(&tab),
            );
            view.press(t, 'Y', 1)?;
            t.check("gone again, with what it shows", content.parent().is_none());
        }
        view.press(t, 'Z', 1)?;

        t.check(
            "it is copied",
            hierarchy.focus(&tab) && hierarchy.copy_selected(),
        );
        t.check("and pasted", hierarchy.focus(&element) && hierarchy.paste());
        t.check_equals("there are two", 2, tabs.tabs().len());
        let pasted = tabs.tabs()[1].clone();
        let content = tabs.content_of(&pasted).expect("it shows something, too");
        view.press(t, 'Z', 1)?;
        t.check(
            "it is gone",
            tabs.tabs() == [tab.clone()] && content.parent().is_none(),
        );
        view.press(t, 'Y', 1)?;
        t.check(
            "it is back",
            tabs.content_of(&pasted).as_ref() == Some(&content),
        );
        t.check(
            "where that is shown",
            content.parent().as_ref() == Some(&tabs.content),
        );
        Ok(())
    });
}

const REGIONS: [&str; 9] = [
    "top_left",
    "top_center",
    "top_right",
    "middle_left",
    "middle_center",
    "middle_right",
    "bottom_left",
    "bottom_center",
    "bottom_right",
];

fn screen() -> Vec2 {
    Vec2::new(SCREEN.width as f32, SCREEN.height as f32)
}

/// `rootFillsScreen`.
fn fills_screen(root: &UIElement) -> bool {
    let is_full = |id| root.layout().own(id) == Some(StyleValue::Length(Length::Percent(100.0)));
    is_full(P::WIDTH) && is_full(P::HEIGHT) && (root.size() - screen()).abs().max_element() <= 1.0
}

/// `isThird`.
fn is_third(root: &UIElement, id: &str, column: f32, row: f32) -> bool {
    let region = root.find(id).expect("such a region");
    let third = screen() / 3.0;
    let at = root.position() + third * Vec2::new(column, row);
    let is_near = |a: Vec2, b: Vec2| (a - b).abs().max_element() <= 1.0;
    is_near(region.position(), at) && is_near(region.size(), third)
}

/// `UIEditorHudScenario` — turning it on is an edit like any other, its root fills the screen whatever is done to
/// it, and it runs at that size.
#[test]
fn ui_editor_hud() {
    scenario("ui_editor_hud", |t| {
        let view = View::open(t, |tools| {
            let (root, inner) = (tools.kit.element(Plain), tools.kit.element(Plain));
            root.layout().width(150.0).height(150.0);
            inner.set_id("box").layout().width(20.0).height(20.0);
            root.add_child(&inner);
            UITemplate::of(&root, Vec::new())
        })?;
        let own = view.own();
        let preview = || own.preview().unwrap().screen();
        let room = preview();
        let graphs: Vec<_> = view.element.flatten();
        let graph = graphs
            .iter()
            .find_map(|own| own.widget::<GraphView>())
            .expect("a graph");
        let content = graph_size(&view.element);
        let content = Size::of(content.x as i32, content.y as i32);
        t.check_equals("a UI is as large as there is room", content, room);

        let has_tip = |own: &UIElement| own.style().tooltips() == ["UIEditor.hud"];
        let toggle = view.element.flatten().into_iter().find(has_tip);
        t.click(&toggle.expect("a switch for it"))?;
        t.check(
            "it is one, and its template says so",
            own.is_hud() && own.template().unwrap().hud,
        );
        t.check_equals("as large as the screen", SCREEN, preview());
        t.check("and so is its root", fills_screen(&view.root()));
        view.root().layout().width(50.0);
        t.wait_until("it fills the screen again", |_| fills_screen(&view.root()))?;

        let fitted = graph.scale();
        view.press(t, 'Z', 1)?;
        t.check("it is none", !own.is_hud());
        let width = view.root().layout().own(P::WIDTH);
        t.check_equals(
            "and has its size",
            Some(StyleValue::Length(Length::Px(150.0))),
            width,
        );
        t.check_equals("where there is room", room, preview());
        t.check(
            "and is not as small as the screen made it",
            graph.scale() > fitted,
        );
        view.press(t, 'Y', 1)?;
        t.check(
            "it is one again",
            own.is_hud() && fills_screen(&view.root()),
        );

        own.simulate(true);
        t.frames(3)?;
        let running = own.simulated().map(|ui| ui.screen());
        t.check_equals("it runs as large as the screen", Some(SCREEN), running);
        own.set_hud(false);
        t.check("and is one for as long", own.is_hud());
        own.simulate(false);
        Ok(())
    });
}

/// The room of the graph, which its widget does not say.
fn graph_size(view: &UIElement) -> Vec2 {
    let elements = view.flatten().into_iter();
    let mut graphs = elements.filter(|own| own.widget::<GraphView>().is_some());
    graphs.next().expect("a graph").content_size()
}

/// `UIEditorHudScenario`: a new one has nine regions, each a third of the screen each way, whatever is in them
/// and in whichever order they are.
#[test]
fn ui_editor_new_hud() {
    scenario("ui_editor_new_hud", |t| {
        let view = View::open(t, |tools| new_hud(&tools.kit))?;
        let own = view.own();
        t.check("it is a HUD", own.is_hud() && fills_screen(&view.root()));
        check_names(t, "nine regions", &REGIONS, &ids(&view.root()));
        for region in view.root().children() {
            let aligns = [P::JUSTIFY_CONTENT, P::ALIGN_ITEMS].map(|id| region.layout().own(id));
            t.check("they align nothing", aligns == [None, None]);
        }
        let are_thirds = |t: &mut TestContext| {
            for (index, id) in REGIONS.iter().enumerate() {
                let (row, column) = ((index / 3) as f32, (index % 3) as f32);
                t.check(id, is_third(&view.root(), id, column, row));
            }
        };
        are_thirds(t);
        let wide = view.tools.kit.element(Plain);
        wide.layout()
            .width(screen().x / 2.0)
            .height(screen().y / 2.0);
        view.root().find("top_left").unwrap().add_child(&wide);
        t.frames(3)?;
        are_thirds(t);
        wide.remove_self();
        let last = view.root().find("bottom_right").unwrap();
        last.remove_self();
        view.root().add_child_at(&last, 0);
        t.frames(3)?;
        are_thirds(t);

        t.check("it is saved", own.save());
        let saved = view.saved.borrow().last().unwrap().clone();
        let text = serde_json::to_value(&saved).unwrap();
        let read: UITemplate = serde_json::from_value(text).unwrap();
        t.check("as a HUD, and read as one", saved.hud && read.hud);
        let plain = UITemplate::of(&view.tools.kit.element(Plain), Vec::new());
        let text = serde_json::to_value(&plain).unwrap();
        t.check(
            "one that is none does not say so",
            text.get("hud").is_none(),
        );
        Ok(())
    });
}
