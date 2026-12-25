//! `MenuCloseFocusScenario`, `MenuSubmenuOverlapScenario` and the menu of `TestElements`.

use std::cell::RefCell;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::gui::ui::elements::controls::Button;
use ldlib2::gui::ui::elements::menu::Menu;
use ldlib2::gui::ui::elements::{Bindable, Toolkit};
use ldlib2::gui::ui::style::values::Length;
use ldlib2::gui::ui::util::{MenuBuilder, MenuNode};
use ldlib2::gui::ui::widget::{EventKind, Modifiers, Plain, UIElement};
use ldlib2::nodegraph::gui::{
    GraphCanvas, GraphLayoutAlgorithm, GraphView, MenuChoice, Preferences, Request,
};
use ldlib2::nodegraph::{
    Graph, GraphModel, Node, NodeType, PortDefinitionContext, PortKey, TypeHandle, TypeHandles,
};
use ldlib2::uitest::{Failure, TestContext};

use crate::{of, pass, ui_of};

/// Every menu that is open, the outermost first.
fn menus(t: &TestContext) -> Result<Vec<UIElement>, Failure> {
    Ok(t.query("*")?.of::<Menu>().list())
}

/// The entry of `menu` that says `name`.
fn entry(t: &TestContext, menu: &UIElement, name: &str) -> Option<UIElement> {
    let entries = of::<Menu>(menu).entries();
    let says = |entry: &UIElement| {
        let own = entry
            .children()
            .first()
            .map(UIElement::flatten)
            .unwrap_or_default();
        own.iter().any(|part| t.stage.text(part) == name)
    };
    entries.into_iter().map(|(_, entry)| entry).find(says)
}

fn find_entry(t: &TestContext, name: &str) -> Result<UIElement, Failure> {
    let found = menus(t)?.iter().rev().find_map(|menu| entry(t, menu, name));
    found.ok_or_else(|| Failure::new(format!("No entry says {name}")))
}

fn hover_entry(t: &mut TestContext, name: &str) -> Result<(), Failure> {
    let entry = find_entry(t, name)?;
    t.hover(&entry)
}

struct Add;

impl Node for Add {
    fn display_name(&self) -> String {
        "Add".into()
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        context.add_input_port("in1", TypeHandle::FLOAT);
        context.add_output_port("out", TypeHandle::FLOAT);
    }
}

struct Sums {
    types: TypeHandles,
    nodes: Vec<NodeType>,
}

impl Graph for Sums {
    fn name(&self) -> &str {
        "Sums"
    }

    fn support_nodes(&self) -> &[NodeType] {
        &self.nodes
    }

    fn types(&self) -> &TypeHandles {
        &self.types
    }
}

/// Opens the menu the canvas asks for, as an editor around it does.
fn serve_menus(kit: &Toolkit, canvas: &UIElement) {
    let (kit, weak) = (kit.clone(), canvas.downgrade());
    of::<GraphCanvas>(canvas).on_request(move |request| {
        let (Request::Menu(at), Some(own)) = (request, weak.upgrade()) else {
            return;
        };
        let (weak, game) = (weak.clone(), Rc::clone(&kit.game));
        let choose = move |choice: MenuChoice| {
            let Some(own) = weak.upgrade() else { return };
            let done =
                of::<GraphCanvas>(&own).with(|view, graph| view.choose(graph, choice, &*game));
            assert!(matches!(done, Some(Ok(()))), "{done:?}");
        };
        let menu =
            of::<GraphCanvas>(&own).with(|view, graph| view.menu(graph, *at, &*kit.game, choose));
        let at = own
            .local_to_world()
            .transform_point3(at.extend(0.0))
            .truncate();
        Menu::open(&kit, &own.ui().unwrap(), &menu.unwrap(), at);
    });
}

/// `MenuCloseFocusScenario` — an entry of a menu in a menu is picked, and the next chord goes where it went
/// before.
#[test]
fn a_menu_that_closed_does_not_keep_the_focus() {
    const NODES: usize = 3;
    pass("menu_close_focus", |t| {
        let sums = Sums {
            types: TypeHandles::with_builtins(),
            nodes: vec![NodeType::new("Add", Add)],
        };
        let mut graph = GraphModel::new(Rc::new(sums));
        let nodes: Vec<_> = (0..NODES)
            .map(|index| Vec2::new(400.0 - index as f32 * 200.0, index as f32 * 90.0))
            .map(|at| graph.create_node("Add", at).unwrap())
            .collect();
        for pair in nodes.windows(2) {
            let ends = (
                PortKey::output(pair[0], "out"),
                PortKey::input(pair[1], "in1"),
            );
            graph.create_wire(&ends.0, &ends.1).unwrap();
        }
        let view = GraphView::new(&graph, Preferences::default());
        let graph = Rc::new(RefCell::new(graph));
        let source = Rc::clone(&graph);
        let kit = t.stage.tools.clone();
        let canvas = GraphCanvas::new(&kit, view, move |run| run(&mut source.borrow_mut()));
        let canvas = kit.element(canvas.with_nodes());
        canvas.set_id("graph");
        canvas.layout().width(600.0).height(400.0);
        serve_menus(&kit, &canvas);
        // Not the root itself, for what is pressed in a menu goes up to that.
        let root = kit.element(Plain);
        root.add_child(&canvas);
        t.open("a small graph", ui_of(&root))?;
        t.wait_ticks(3)?;

        let own = of::<GraphCanvas>(&canvas);
        let corner = canvas.position() + Vec2::splat(4.0);
        t.right_click(corner)?;
        t.check_equals("the menu is open", 1, menus(t)?.len());
        hover_entry(t, "graph.auto_layout")?;
        t.check_equals("and the one in it", 2, menus(t)?.len());
        let layered = find_entry(t, GraphLayoutAlgorithm::Layered.translation_key())?;
        t.click(&layered)?;
        t.check_equals("both are gone", 0, menus(t)?.len());
        let focused = t.require_ui()?.focused();
        t.check(
            "the focus is back where it was",
            focused == Some(canvas.clone()),
        );
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        t.key(65, ctrl)?;
        let selected = own.value();
        t.check(
            "ctrl+A still reaches the graph",
            nodes.iter().all(|node| selected.contains(node)),
        );
        Ok(())
    });
}

/// `outer`, in it `open` and six entries below that, in it `deep`, and in it three.
fn four_levels() -> MenuNode {
    let mut menu = MenuBuilder::default();
    menu.branch("outer", |outer| {
        outer.branch("open", |open| {
            open.branch("deep", |deep| {
                for name in ["deep a", "deep b", "deep c"] {
                    deep.leaf(name, || {});
                }
            });
        });
        for index in 1..=6 {
            outer.leaf(&*format!("below {index}"), || {});
        }
    });
    menu.build()
}

/// `MenuSubmenuOverlapScenario` — at the edge of the screen a menu opens to the other side, over the one two
/// levels up. It is a part of an entry of that, and the entries after it must not be drawn over it.
#[test]
fn a_menu_that_turned_around_is_drawn_over_the_others() {
    pass("menu_submenu_overlap", |t| {
        let root = t.stage.tools.element(Plain);
        root.layout()
            .width(Length::Percent(100.0))
            .height(Length::Percent(100.0));
        t.open("a screen", ui_of(&root))?;
        let ui = t.require_ui()?;
        let width = t.screen().width as f32;
        // As far from the edge as three menus are wide: the fourth turns around.
        let outermost =
            Menu::open(&t.stage.tools, &ui, &four_levels(), Vec2::new(0.0, 40.0)).unwrap();
        t.frames(2)?;
        let one = outermost.size().x;
        for name in ["outer", "open"] {
            hover_entry(t, name)?;
            t.frames(3)?;
        }
        let all: f32 = menus(t)?.iter().map(|menu| menu.size().x).sum();
        t.check(
            "a menu is as wide as its entries",
            one > 0.0 && all > 2.0 * one,
        );
        of::<Menu>(&outermost).close();
        let at = Vec2::new((width - all).floor(), 40.0);
        Menu::open(&t.stage.tools, &ui, &four_levels(), at).unwrap();
        t.frames(3)?;
        for name in ["outer", "open", "deep"] {
            hover_entry(t, name)?;
            t.frames(5)?;
        }
        let open = menus(t)?;
        t.require("all four are open", open.len() == 4)?;
        let (second, third, deepest) = (&open[1], &open[2], &open[3]);
        let ends = |menu: &UIElement| (menu.position(), menu.position() + menu.size());
        let ((a, a_end), (b, b_end)) = (ends(second), ends(deepest));
        let is_over = a.cmplt(b_end).all() && b.cmplt(a_end).all();
        t.require("the last is over the second", is_over)?;
        for (menu, name) in [(second, "open"), (third, "deep")] {
            let last = menu.sorted_children().into_iter().next();
            t.check(
                &format!("{name} is drawn last"),
                last == entry(t, menu, name),
            );
        }
        hover_entry(t, "below 6")?;
        t.frames(3)?;
        t.check_equals("the menus in it closed", 2, menus(t)?.len());
        let entry = find_entry(t, "open")?;
        t.check_equals("and the entry is back in line", 0, entry.style().z_index());
        Ok(())
    });
}

/// `TestElements` — a right click opens a menu where it was, with a line in it and a menu.
#[test]
fn a_right_click_opens_a_menu_where_it_was() {
    pass("ui_elements: menu", |t| {
        let ui = t.stage.load(
            r#"<ui><root id="root" style="width: 250; height: 200; padding-all: 10"><button id="inside"/></root></ui>"#,
        )?;
        let picked: Rc<RefCell<Vec<&str>>> = Rc::default();
        let (log, kit) = (Rc::clone(&picked), t.stage.tools.clone());
        of::<Button>(&ui.root.find("inside").unwrap()).on_click(|_| {});
        let _down = ui.root.on(EventKind::MouseDown, move |event| {
            if event.button != 1 {
                return;
            }
            let picks = |name| {
                let log = Rc::clone(&log);
                move || log.borrow_mut().push(name)
            };
            let mut menu = MenuBuilder::default();
            menu.leaf("item1", picks("item1"))
                .leaf("item2", picks("item2"))
                .cross_line();
            menu.branch("branch1", |menu| {
                menu.leaf("item3", picks("item3"))
                    .leaf("item4", picks("item4"));
            });
            menu.leaf("item5", picks("item5"));
            Menu::open(
                &kit,
                &event.current.ui().unwrap(),
                &menu.build(),
                event.position,
            );
        });
        t.open("ui_elements", ui)?;
        let at = t.el("#root")?.position() + Vec2::new(60.0, 90.0);
        t.right_click(at)?;
        let menu = menus(t)?.remove(0);
        t.check(
            "where the click was",
            (menu.position() - at).length() < 0.01,
        );
        t.check_equals(
            "four entries and a line",
            5,
            of::<Menu>(&menu).entries().len(),
        );
        hover_entry(t, "branch1")?;
        let item = find_entry(t, "item4")?;
        t.click(&item)?;
        t.check_equals("what was picked", vec!["item4"], picked.borrow().clone());
        t.check_equals("and the menu is gone", 0, menus(t)?.len());
        Ok(())
    });
}
