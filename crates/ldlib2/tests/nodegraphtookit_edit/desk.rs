//! A graph editor on the screen of a scenario: what `buildGraphUI` of each `Ngt…Scenario` puts together, and
//! what `ContextMenus` and `CanvasPoints` find in it.
//!
//! A canvas asks whoever is around it to open its menu, its library and its editors. In Java it opens them
//! itself. [`open`] does it the way the header of `nodegraph::gui` says a host should.
//!
//! Nodes and wires are no elements here, so a scenario does not find them by a selector. It asks the canvas
//! where they are, and clicks there.

use std::cell::RefCell;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::elements::menu::Menu;
use ldlib2::gui::ui::style::values::Length;
use ldlib2::gui::ui::util::{ITreeNode, MenuKey, MenuNode};
use ldlib2::gui::ui::widget::{Modifiers, Plain, UI, UIElement};
use ldlib2::nodegraph::gui::library::Describe;
use ldlib2::nodegraph::gui::{
    Area, CanvasLink, GraphCanvas, GraphView, Hit, NodePart, Preferences, Request, inline, library,
};
use ldlib2::nodegraph::*;
use ldlib2::uitest::{Failure, RunConfig, Scenario, TestContext, run};
use taffy::FlexDirection;
use uuid::Uuid;

pub const CTRL: Modifiers = Modifiers {
    shift: false,
    ctrl: true,
    alt: false,
};
pub const KEY_A: i32 = 65;
pub const KEY_V: i32 = 86;
pub const KEY_Z: i32 = 90;
pub const KEY_DELETE: i32 = 261;
pub const LEFT_ALT: i32 = 342;

/// Runs a scenario that has to pass.
#[track_caller]
pub fn pass(name: &str, body: impl Fn(&mut TestContext) -> Result<(), Failure> + 'static) {
    let report = run(&RunConfig::default(), &[Scenario::new(name, "ngt", body)]);
    assert!(report.is_pass(), "{}", report.summary());
}

/// The canvas a scenario has open.
#[derive(Clone)]
pub struct Desk {
    pub kit: Toolkit,
    pub canvas: UIElement,
    /// Around the canvas, for what goes beside it.
    pub root: UIElement,
    /// What the canvas asked for that it needs an element for, and that element.
    opened: Rc<RefCell<Vec<(Request, UIElement)>>>,
}

/// Opens a graph on the whole of the screen, all of it in view.
pub fn open(t: &mut TestContext, name: &str, graph: GraphModel) -> Result<Desk, Failure> {
    let desk = Desk::new(t, graph, None);
    t.open(name, UI::new(desk.root.clone(), Vec::new()))?;
    desk.wait_for_nodes(t)?;
    Ok(desk)
}

impl Desk {
    /// One that is not on the screen yet.
    pub fn new(t: &TestContext, graph: GraphModel, describe: Option<Describe>) -> Self {
        let kit = t.stage.tools.clone();
        let view = GraphView::new(&graph, Preferences::default());
        let source = RefCell::new(graph);
        let widget = GraphCanvas::new(&kit, view, move |run| run(&mut source.borrow_mut()));
        let canvas = kit.element(widget.with_nodes());
        canvas.set_id("graph");
        const FULL: Length = Length::Percent(100.0);
        canvas.layout().flex(Some(1.0)).height(FULL);
        let root = kit.element(Plain);
        root.set_id("root");
        let layout = root.layout();
        layout
            .width(FULL)
            .height(FULL)
            .flex_direction(FlexDirection::Row);
        root.add_child(&canvas);
        let desk = Self {
            kit,
            canvas,
            root,
            opened: Rc::default(),
        };
        let own = desk.clone();
        let widget = desk.canvas.widget::<GraphCanvas>().unwrap();
        widget.on_request(move |request| {
            let (kit, canvas) = (&own.kit, &own.canvas);
            let opened = match request {
                Request::Menu(at) => own.open_menu(*at),
                Request::Library { .. } | Request::BlockLibrary(_) => {
                    library::open(kit, canvas, request, describe.clone())
                }
                Request::Rename(uid) => inline::rename(kit, canvas, *uid),
                Request::EditValue(place) => inline::edit_value(kit, canvas, place),
                _ => None,
            };
            if let Some(element) = opened {
                own.opened.borrow_mut().push((request.clone(), element));
            }
        });
        desk
    }

    fn open_menu(&self, at: Vec2) -> Option<UIElement> {
        let link = CanvasLink::new(&self.canvas)?;
        let game = Rc::clone(&self.kit.game);
        let chosen = link.clone();
        let menu = link.with(|view, graph| {
            view.menu(graph, at, &*self.kit.game, move |choice| {
                chosen.attempt(|view, graph| view.choose(graph, choice, &*game));
            })
        })?;
        Menu::open(&self.kit, &self.canvas.ui()?, &menu, at)
    }

    /// Until every node has a size.
    pub fn wait_for_nodes(&self, t: &mut TestContext) -> Result<(), Failure> {
        let own = self.clone();
        t.wait_until("the nodes are laid out", move |_| {
            own.with(|view, graph| graph.nodes().all(|node| view.layout(node.uid).is_some()))
        })
    }

    pub fn with<R>(&self, run: impl FnOnce(&mut GraphView, &mut GraphModel) -> R) -> R {
        let canvas = self.canvas.widget::<GraphCanvas>().unwrap();
        canvas.with(run).expect("nobody has the canvas")
    }

    /// What was asked for last, and what was opened for it.
    pub fn last_opened(&self) -> Result<(Request, UIElement), Failure> {
        let opened = self.opened.borrow().last().cloned();
        opened.ok_or_else(|| Failure::new("The canvas asked for nothing"))
    }

    /// Where a place on the canvas is on screen.
    pub fn on_screen(&self, at: Vec2) -> Vec2 {
        let link = CanvasLink::new(&self.canvas).unwrap();
        link.to_ui(at).expect("the canvas is on the screen")
    }

    /// `rect` — where a node or a placemat is on the canvas, by its position in the graph.
    #[track_caller]
    pub fn area(&self, uid: Uuid) -> Area {
        self.with(|view, graph| view.scene(graph).area(uid))
            .unwrap()
    }

    /// The middle of a node's title on screen.
    pub fn title(&self, node: Uuid) -> Vec2 {
        let corner = self.area(node).min;
        let title = self.with(|view, _| view.layout(node).unwrap().title);
        self.on_screen(corner + title.center())
    }

    /// The middle of a part of a node on screen, if the node has it.
    pub fn part(&self, node: Uuid, part: &NodePart) -> Option<Vec2> {
        let corner = self.area(node).min;
        let area = self.with(|view, _| {
            let mut parts = view.layout(node)?.parts.iter();
            parts.find(|(own, _)| own == part).map(|(_, area)| *area)
        })?;
        Some(self.on_screen(corner + area.center()))
    }

    /// `connectorIcon` — the connector of a port on screen.
    #[track_caller]
    pub fn connector(&self, port: &PortKey) -> Vec2 {
        let at = self.with(|view, graph| view.scene(graph).port_position(port));
        self.on_screen(at.unwrap())
    }

    /// What a press there would be on.
    pub fn hit(&self, at: Vec2) -> Option<Hit> {
        let at = self.canvas.to_local(at);
        self.with(|view, graph| view.hit_test(graph, at))
    }

    /// `CanvasPoints.emptySpot` — a place on the canvas with nothing there.
    pub fn empty_spot(&self) -> Result<Vec2, Failure> {
        let (corner, size) = (self.canvas.position(), self.canvas.size());
        let rows = (3..=16).rev().map(|row| row as f32 * 0.05);
        let spots = rows.flat_map(|y| (2..=18).map(move |x| Vec2::new(x as f32 * 0.05, y)));
        let mut spots = spots.map(|part| corner + size * part);
        let spot = spots.find(|at| self.hit(*at).is_none());
        spot.ok_or_else(|| Failure::new("There is no empty spot on the canvas"))
    }

    /// `rightClickEmptyCanvas`, and what opens then.
    pub fn open_context_menu(&self, t: &mut TestContext) -> Result<UIElement, Failure> {
        let spot = self.empty_spot()?;
        t.right_click(spot)?;
        let (request, menu) = self.last_opened()?;
        t.require("the contextual menu is open", menu.parent().is_some())?;
        t.check_equals("it is asked for there", Request::Menu(spot), request);
        Ok(menu)
    }

    /// `fitGraphChildren`.
    pub fn frame(&self, t: &mut TestContext) -> Result<(), Failure> {
        self.with(|view, graph| view.frame_all(graph));
        t.frame()
    }
}

/// Hovers every branch on the way, and clicks the last.
pub fn pick_from(t: &mut TestContext, mut menu: UIElement, path: &[&str]) -> Result<(), Failure> {
    let (last, branches) = path.split_last().expect("something to pick");
    for name in branches {
        menu = open_branch(t, &menu, name)?;
    }
    let entry = entry(&menu, last)?;
    t.click(&entry)
}

/// `openBranch` — what is behind an entry of a menu.
pub fn open_branch(
    t: &mut TestContext,
    menu: &UIElement,
    name: &str,
) -> Result<UIElement, Failure> {
    t.hover(&entry(menu, name)?)?;
    let own = menu.clone();
    t.wait_until("the branch is open", move |_| {
        own.widget::<Menu>()
            .is_some_and(|menu| menu.opened().is_some())
    })?;
    let opened = menu.widget::<Menu>().and_then(Menu::opened);
    opened.ok_or_else(|| Failure::new("The branch closed again"))
}

fn name_of(node: &MenuNode) -> String {
    match node.key() {
        MenuKey::Entry { name, .. } => name.clone(),
        MenuKey::CrossLine => String::new(),
    }
}

/// `leafCount` and `branchCount` — how often a menu has an entry of that name.
pub fn count(menu: &UIElement, name: &str) -> usize {
    let entries = menu.widget::<Menu>().map(Menu::entries).unwrap_or_default();
    let named = entries.iter().filter(|(node, _)| name_of(node) == name);
    named.count()
}

fn entry(menu: &UIElement, name: &str) -> Result<UIElement, Failure> {
    let entries = menu.widget::<Menu>().map(Menu::entries).unwrap_or_default();
    let mut entries = entries.into_iter();
    let entry = entries.find(|(node, _)| name_of(node) == name);
    let entry = entry.ok_or_else(|| Failure::new(format!("The menu has no {name}")))?;
    Ok(entry.1)
}
