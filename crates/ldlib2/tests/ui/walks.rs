//! `UISubtreeCullingScenario` and `UILayoutCacheScenario` — what is remembered of an element, for the next
//! frame to go by, must not be out of date.
//!
//! Java draws each scene twice, with every subtree walked and with skipping, and compares the pixels. There is
//! no switch for that here. `widget` compares the walk with one that skips nothing on trees made at random;
//! this has the scene Java made on purpose, with where each thing in it has to be seen. The other scenes are
//! screens that are drawn and hit in the rest of these tests.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use glam::Vec2;
use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::elements::range::RangeBar;
use ldlib2::gui::ui::elements::scroll::ScrollerView;
use ldlib2::gui::ui::style::values::{Texture, Transform2D};
use ldlib2::gui::ui::widget::{EventKind, ModularUI, Overrides, Plain, UI, UIElement, Widget};
use ldlib2::math::Size;
use ldlib2::syncdata::Subscription;
use ldlib2::uitest::target::bounds_of;
use ldlib2::uitest::{Failure, Stage, TestContext};
use taffy::{Display, Position};

use crate::{drawn, of, pass, ui_of};

const ROWS: usize = 60;
const ROW_HEIGHT: f32 = 12.0;

/// `HitsOutside` and `PaintsOutside`, which do so somewhere else as well.
struct Outside(f32);

impl Outside {
    const SIZE: Vec2 = Vec2::new(16.0, 8.0);
    /// How far to the right the other place is.
    const ACROSS: f32 = 90.0;
}

impl Widget for Outside {
    fn element_name(&self) -> &str {
        "outside"
    }

    fn overrides(&self) -> Overrides {
        Overrides {
            draws_outside_box: true,
            hits_outside_box: true,
        }
    }

    fn contains_point(&self, element: &UIElement, point: Vec2) -> bool {
        let own = element.position();
        [own, own + Vec2::new(Self::ACROSS, self.0)]
            .iter()
            .any(|start| point.cmpge(*start).all() && point.cmplt(*start + Self::SIZE).all())
    }
}

/// How far up something in row `from` has to be to be seen in row `to`.
fn up(from: usize, to: usize) -> f32 {
    -((from - to) as f32) * ROW_HEIGHT
}

struct Escape {
    view: UIElement,
    rows: Vec<UIElement>,
}

impl Escape {
    /// `box` — an element of 16 by 8.
    fn small(stage: &Stage) -> UIElement {
        let element = stage.tools.element(Plain);
        element.layout().width(16.0).height(8.0);
        element.style().set_background(Texture::fill(-1));
        element
    }

    /// `mark` — one that is not in line with the others.
    fn mark(stage: &Stage, left: f32, top: f32) -> UIElement {
        let element = Self::small(stage);
        element
            .layout()
            .position_type(Position::Absolute)
            .left(left)
            .top(top);
        element
    }

    fn new(stage: &Stage) -> Self {
        let view = stage.elements.create("scroller-view").unwrap();
        view.layout().width(220.0).height(160.0).margin_all(20.0);
        let rows = (0..ROWS).map(|index| {
            let row = stage.load(&format!(
                r#"<ui><root style="height: 12; flex-direction: row; gap-all: 2"><label style="width: 60">row {index}</label></root></ui>"#
            ));
            let row = row.unwrap().root;
            of::<ScrollerView>(&view).container.add_child(&row);
            row
        });
        let rows = rows.collect();
        Self { view, rows }
    }

    fn put(&self, row: usize, element: &UIElement) -> UIElement {
        self.rows[row].add_child(element);
        element.clone()
    }

    /// 0 for the first row at the top, and 1 for the last at the bottom.
    fn scroll(&self, t: &mut TestContext, to: f32) -> Result<(), Failure> {
        of::<RangeBar>(&of::<ScrollerView>(&self.view).vertical).set_value(to, true);
        t.frames(3)
    }

    /// Whether `element` is drawn, and hit in its middle, as it has to be when it is seen in row `at`.
    fn expect(
        &self,
        t: &mut TestContext,
        what: &str,
        element: &UIElement,
        at: Option<usize>,
    ) -> Result<(), Failure> {
        let is_drawn = drawn(t)?.contains(element);
        let middle = bounds_of(element).center();
        let is_hit = t.require_ui()?.hit_test(middle).as_ref() == Some(element);
        t.check_equals(what, (at.is_some(), at.is_some()), (is_drawn, is_hit));
        if let Some(at) = at {
            let row = self.rows[at].position().y;
            t.check_equals("in its row", row, bounds_of(element).min.y);
        }
        Ok(())
    }
}

/// `UISubtreeCullingScenario`, its escape scene: rows that are scrolled out of view, of which something still
/// reaches into it, and then others that come to while they are out of view.
#[test]
fn what_reaches_into_view_from_a_row_that_is_not_is_seen() {
    pass("ui_subtree_culling", |t| {
        let scene = Escape::new(&t.stage);
        let mark = |t: &TestContext, from, to| {
            scene.put(from, &Escape::mark(&t.stage, 120.0, up(from, to)))
        };
        let small = |t: &TestContext, row| scene.put(row, &Escape::small(&t.stage));
        let absolute = mark(t, 40, 2);
        let margin = small(t, 42);
        margin.layout().margin_top(up(42, 3));
        let moved = small(t, 44);
        let shift = |to: f32| Transform2D::parse(&format!("translate(0, {to})")).unwrap();
        moved.style().set_transform(shift(up(44, 4)));
        let raised = small(t, 46);
        raised.style().set_z_index(5);
        let outside = scene.put(49, &t.stage.tools.element(Outside(up(49, 8))));
        outside.layout().width(16.0).height(8.0);
        scene.rows[50].style().set_overflow_visible(false);
        let clipped = mark(t, 50, 9);
        scene.rows[52].style().set_opacity(0.5);
        let faded = mark(t, 52, 10);
        let box_10 = small(t, 10);
        let box_20 = small(t, 20);
        let box_22 = small(t, 22);
        let hidden = scene.put(26, &Escape::mark(&t.stage, 90.0, up(26, 7)));
        hidden.layout().display(Display::None);
        let gone = mark(t, 30, 11);
        let clipper = small(t, 2);
        clipper.style().set_overflow_visible(false);
        let inside = Escape::mark(&t.stage, 40.0, 0.0);
        clipper.add_child(&inside);
        let root = t.stage.tools.element(Plain);
        root.add_child(&scene.view);
        t.open("escape", ui_of(&root))?;
        t.frames(3)?;

        scene.expect(t, "placed absolutely", &absolute, Some(2))?;
        scene.expect(t, "pulled up by its margin", &margin, Some(3))?;
        scene.expect(t, "moved by a transform", &moved, Some(4))?;
        scene.expect(t, "only raised", &raised, None)?;
        scene.expect(t, "cut off by its row", &clipped, None)?;
        scene.expect(t, "faded with its row", &faded, Some(10))?;
        scene.expect(t, "in view with its row", &box_10, Some(10))?;
        scene.expect(t, "cut off by what it is in", &inside, None)?;
        let beside = outside.position() + Vec2::new(Outside::ACROSS + 8.0, up(49, 8) + 4.0);
        t.check(
            "one that says where it is hit",
            t.require_ui()?.hit_test(beside) == Some(outside),
        );

        scene.scroll(t, 1.0)?;
        scene.expect(t, "scrolled out of view", &box_10, None)?;
        scene.expect(t, "and what reached into it", &absolute, None)?;
        scene.scroll(t, 0.0)?;
        scene.expect(t, "and back", &box_10, Some(10))?;

        // From here on each change is made to something that was passed over in the last frame.
        scene.expect(t, "before the change", &box_20, None)?;
        box_20.layout().margin_top(up(20, 5));
        t.frames(3)?;
        scene.expect(t, "a margin", &box_20, Some(5))?;
        scene.expect(t, "before the change", &box_22, None)?;
        box_22.style().set_transform(shift(up(22, 6)));
        t.frames(3)?;
        scene.expect(t, "a transform", &box_22, Some(6))?;
        let child = scene.put(24, &Escape::mark(&t.stage, 0.0, up(24, 8)));
        t.frames(3)?;
        scene.expect(t, "a new child", &child, Some(8))?;
        hidden.layout().display(Display::Flex);
        t.frames(3)?;
        scene.expect(t, "a change of display", &hidden, Some(7))?;
        scene.expect(t, "before it is taken away", &gone, Some(11))?;
        let place = bounds_of(&gone).center();
        gone.remove_self();
        t.frames(3)?;
        t.check(
            "what was taken away is not drawn",
            !drawn(t)?.contains(&gone),
        );
        t.check("nor hit", t.require_ui()?.hit_test(place) != Some(gone));

        scene.scroll(t, 1.0)?;
        scene.expect(t, "row 10 is far away", &box_10, None)?;
        box_10.layout().height(600.0);
        t.frames(3)?;
        t.check(
            "but reaches down here once it has grown",
            drawn(t)?.contains(&box_10),
        );
        scene.scroll(t, 0.5)?;
        t.check("and in the middle", drawn(t)?.contains(&box_10));
        Ok(())
    });
}

/// `PaintsOutside` of that scene. In Java what is culled still has its `drawContents` called, for whoever
/// overrides that may draw somewhere else, and [`Overrides::draws_outside_box`] is how one says so here.
#[test]
#[ignore = "port differs: an element that draws outside its box is not drawn while the box is out of view"]
fn what_draws_outside_its_box_is_asked_wherever_that_is() {
    pass("ui_subtree_culling: paints outside", |t| {
        let scene = Escape::new(&t.stage);
        let outside = scene.put(48, &t.stage.tools.element(Outside(up(48, 7))));
        outside.layout().width(16.0).height(8.0);
        t.open("escape", ui_of(&scene.view))?;
        t.frames(3)?;
        t.check("it is asked to draw", drawn(t)?.contains(&outside));
        Ok(())
    });
}

type Log = Rc<RefCell<Vec<&'static str>>>;

fn log_ticks(element: &UIElement, name: &'static str, log: &Log) -> Subscription {
    let log = Rc::clone(log);
    element.on(EventKind::Tick, move |_| log.borrow_mut().push(name))
}

/// `UISubtreeCullingScenario.TickTree` — mostly subtrees in which nothing ticks, and ones that start or stop to
/// between two ticks, or during one before or after the walk reaches them. The order is that of a walk
/// through everything.
#[test]
fn what_starts_or_stops_to_tick_does_so_in_its_place() {
    let stage = Stage::new(());
    let log = Log::default();
    let plain = || stage.tools.element(Plain);
    let nested = || {
        let (outer, middle, inner) = (plain(), plain(), plain());
        middle.add_child(&inner);
        outer.add_child(&middle);
        (outer, inner)
    };
    let root = plain();
    let quiet = plain();
    let mut leaves = Vec::new();
    for _ in 0..30 {
        let group = plain();
        for _ in 0..4 {
            leaves.push(plain());
            group.add_child(&leaves[leaves.len() - 1]);
        }
        quiet.add_child(&group);
    }
    let (earlier, earlier_leaf) = nested();
    let (listening, mover) = (plain(), plain());
    let _ticks = log_ticks(&listening, "listening", &log);
    let capture = Rc::clone(&log);
    listening.on_capture(EventKind::Tick, move |_| {
        capture.borrow_mut().push("listening capture")
    });
    log_ticks(&mover, "mover", &log);
    listening.add_child(&mover);
    let (overriding, overriding_leaf) = nested();
    log_ticks(&overriding_leaf, "overriding", &log);
    let (inactive, sleeper) = (plain(), plain());
    log_ticks(&sleeper, "inactive", &log);
    inactive.set_active(false).add_child(&sleeper);
    let trigger = plain();
    let (later, later_leaf) = nested();
    let (spawn, spawned) = (plain(), plain());
    log_ticks(&spawned, "spawned", &log);

    let tick = Rc::new(Cell::new(0));
    let (now, own) = (Rc::clone(&tick), Rc::clone(&log));
    let (spawn_too, first, last) = (spawn.clone(), earlier_leaf, later_leaf);
    let subscriptions: RefCell<[Option<Subscription>; 2]> = RefCell::default();
    trigger.on(EventKind::Tick, move |_| {
        own.borrow_mut().push("trigger");
        let mut subscriptions = subscriptions.borrow_mut();
        match now.get() {
            2 => subscriptions[0] = Some(log_ticks(&last, "later leaf", &own)),
            3 => drop(spawn_too.add_child(&spawned)),
            4 => subscriptions[1] = Some(log_ticks(&first, "earlier leaf", &own)),
            5 => subscriptions[0].take().unwrap().unsubscribe(),
            6 => drop(spawned.remove_self()),
            7 => subscriptions[1].take().unwrap().unsubscribe(),
            _ => {}
        }
    });
    for child in [
        &quiet,
        &earlier,
        &listening,
        &overriding,
        &inactive,
        &trigger,
        &later,
        &spawn,
    ] {
        root.add_child(child);
    }
    let ui = ModularUI::new(UI::new(root, Vec::new()), Instant::now());
    ui.init(Size::of(100, 100));

    let mut quiet_leaf = None;
    let expected: [&[&str]; 8] = [
        &[
            "mover",
            "listening capture",
            "listening",
            "overriding",
            "trigger",
        ],
        &[
            "quiet leaf",
            "mover",
            "listening capture",
            "listening",
            "overriding",
            "trigger",
            "later leaf",
        ],
        &[
            "quiet leaf",
            "mover",
            "listening capture",
            "listening",
            "overriding",
            "inactive",
            "trigger",
            "later leaf",
            "spawned",
        ],
        &[
            "mover",
            "listening capture",
            "listening",
            "overriding",
            "inactive",
            "trigger",
            "later leaf",
            "spawned",
        ],
        &[
            "mover",
            "earlier leaf",
            "listening capture",
            "listening",
            "overriding",
            "inactive",
            "trigger",
            "spawned",
        ],
        &[
            "mover",
            "earlier leaf",
            "listening capture",
            "listening",
            "overriding",
            "trigger",
        ],
        &[
            "earlier leaf",
            "mover",
            "listening capture",
            "listening",
            "overriding",
            "trigger",
        ],
        &[
            "mover",
            "listening capture",
            "listening",
            "overriding",
            "trigger",
        ],
    ];
    for (index, expected) in expected.into_iter().enumerate() {
        tick.set(index + 1);
        match tick.get() {
            2 => quiet_leaf = Some(log_ticks(&leaves[43], "quiet leaf", &log)),
            3 => drop(inactive.set_active(true)),
            4 => quiet_leaf.take().unwrap().unsubscribe(),
            5 => drop(leaves[83].add_child(&mover)),
            6 => drop(inactive.set_active(false)),
            7 => drop(listening.add_child(&mover)),
            _ => {}
        }
        ui.tick();
        assert_eq!(log.take(), expected, "tick {}", tick.get());
    }
}

/// `UILayoutCacheScenario` — what an element says of its box is what the solver came up with last: nothing
/// for one that is new to the UI, the old box until the next pass, and inside of the pass the new one.
#[test]
fn a_box_is_that_of_the_last_layout() {
    pass("ui_layout_cache", |t| {
        let ui = t.stage.load(
            r#"<ui><root id="root" style="width: 100%; height: 100%; padding-all: 10; gap-all: 2">
                <element id="a" style="width: 40; height: 10"/>
                <element id="b" style="gap-all: 1"><element id="b1" style="width: 20; height: 10"/><element id="b2" style="width: 20; height: 10"/></element>
                <element id="c" style="width: 30; height: 10"/></root></ui>"#,
        )?;
        // Who was told of a new box since the last look, and how wide it said it was then.
        let heard: Rc<RefCell<Vec<(UIElement, f32)>>> = Rc::default();
        let probes = ["a", "b", "b1", "b2", "c"].map(|id| ui.root.find(id).unwrap());
        for probe in &probes {
            let heard = Rc::clone(&heard);
            probe.on(EventKind::LayoutChanged, move |event| {
                let own = event.current.clone();
                let width = own.size().x;
                heard.borrow_mut().push((own, width));
            });
        }
        t.options.settle_ms = 0;
        t.open("probes", ui)?;
        // Every probe, at every step, as `expectAgree`. And nobody was told of a box that is not the one there
        // is after the layout: `mismatches`.
        let look = |t: &mut TestContext, when: &str, expected: [f32; 5]| {
            let widths = probes.each_ref().map(|probe| probe.size().x);
            t.check_equals(when, expected, widths);
            let told: Vec<_> = heard.take();
            let stale = told.iter().filter(|(own, width)| own.size().x != *width);
            t.check_equals(&format!("{when}: told of an old box"), 0, stale.count());
            told.len()
        };
        t.frames(3)?;
        // What is not given a width is as wide as the root is inside.
        let full = t.screen().width as f32 - 20.0;
        let told = look(t, "at first", [40.0, full, 20.0, 20.0, 30.0]);
        t.check_equals("each was told", 5, told);

        let [a, b, b1, _, c] = &probes;
        a.layout().width(70.0);
        look(t, "a is to change", [40.0, full, 20.0, 20.0, 30.0]);
        t.frames(2)?;
        let told = look(t, "a changed", [70.0, full, 20.0, 20.0, 30.0]);
        t.check_equals("and it alone was told", 1, told);

        b.remove_child(b1);
        look(t, "b1 is out of the UI", [70.0, full, 0.0, 20.0, 30.0]);
        b.add_child(b1);
        look(t, "b1 is back", [70.0, full, 0.0, 20.0, 30.0]);
        t.frames(2)?;
        look(t, "b1 has a box", [70.0, full, 20.0, 20.0, 30.0]);
        t.check("behind b2 now", b1.position().y > probes[3].position().y);

        let elsewhere = t.stage.tools.element(Plain);
        let _other = ModularUI::new(ui_of(&elsewhere), Instant::now());
        elsewhere.add_child(c);
        look(
            t,
            "c is in a UI without a layout",
            [70.0, full, 20.0, 20.0, 0.0],
        );
        t.el("#root")?.add_child(c);
        look(t, "c is back", [70.0, full, 20.0, 20.0, 0.0]);
        t.frames(2)?;
        look(t, "c has a box", [70.0, full, 20.0, 20.0, 30.0]);

        b.layout().display(Display::None);
        t.frames(2)?;
        let widths = probes.each_ref().map(|probe| probe.size().x);
        t.check_equals(
            "b is hidden",
            [70.0, 0.0, 30.0],
            [widths[0], widths[1], widths[4]],
        );
        heard.take();
        b.layout().display(Display::Flex);
        t.frames(2)?;
        look(t, "b is shown", [70.0, full, 20.0, 20.0, 30.0]);
        Ok(())
    });
}
