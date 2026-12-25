//! `ResourceViewTabStripScenario` and `ResourceViewPinnedTabScenario` — the strip of tabs beside the resources:
//! its order, its sides and its thickness.
//!
//! `ResourceViewThemeStripScenario` is pictures, and what it checks is of theme files that are not in this
//! repository. That a tab fits its strip is checked here, on every side.

use glam::Vec2;
use ldlib2::editor::ui::resource_view::{ResourceView, StripSide};
use ldlib2::gui::ui::elements::container::TabView;
use ldlib2::gui::ui::elements::scroll::ScrollerView;
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::uitest::{InputEvent, TestContext};

use crate::desk::{Desk, Done, check_names, leaves, of, scenario, tabs};
use crate::folders::Folders;

pub const SIDES: [StripSide; 4] = StripSide::ALL;
const MARKER: &str = ".__resource-view_tab-placeholder__";
/// How far the seam is dragged to make room for a second tab in a line.
const WIDEN_BY: f32 = 22.0;
/// Two tabs to a line.
const WIDE: f32 = 46.0;

/// The tab view, the strip in it, and what the tabs are in.
pub fn parts(view: &ResourceView) -> (&TabView, UIElement) {
    let tabs = of::<TabView>(&view.tabs);
    let container = of::<ScrollerView>(&tabs.scroller).container.clone();
    (tabs, container)
}

/// The tabs in the strip that can be seen.
pub fn shown(view: &ResourceView) -> Vec<UIElement> {
    let mut tabs = parts(view).1.children();
    tabs.retain(UIElement::is_displayed);
    tabs
}

/// What they are called: the first line of what is said while the pointer is on them.
pub fn strip(view: &ResourceView) -> Vec<String> {
    let title = |tab: UIElement| tab.style().tooltips()[0].clone();
    shown(view).into_iter().map(title).collect()
}

#[track_caller]
pub fn tab(view: &ResourceView, title: &str) -> UIElement {
    let at = strip(view).iter().position(|own| own == title);
    shown(view).remove(at.unwrap_or_else(|| panic!("no tab {title}")))
}

pub fn middle(element: &UIElement) -> Vec2 {
    element.position() + element.size() / 2.0
}

/// `dragTabOntoTab` — onto the half of the other that is `by` from its middle. Java's leaves a gap where the
/// one that is dragged was, and here the others close up. So it is aimed at once they did.
pub fn drag_onto(t: &mut TestContext, from: &UIElement, to: &UIElement, by: Vec2) -> Done {
    let start = middle(from);
    t.deliver(InputEvent::Move(start))?;
    t.deliver(InputEvent::Press(0))?;
    for at in [start + 1.0, start.midpoint(middle(to))] {
        t.deliver(InputEvent::Move(at))?;
        t.frames(2)?;
    }
    let end = middle(to) + by;
    for at in [end, end + by.signum() * 0.5] {
        t.deliver(InputEvent::Move(at))?;
        t.frame()?;
    }
    let drag = t.require_ui()?.drag();
    t.require("it is dragged", drag.is_some())?;
    t.check_count(MARKER, 1);
    t.deliver(InputEvent::Release(0))?;
    t.frames(3)?;
    t.check_count(MARKER, 0);
    Ok(())
}

/// An editor with the five kinds of a `TestProject`, and a strip nobody has touched.
pub fn open(t: &mut TestContext) -> Result<Desk, ldlib2::uitest::Failure> {
    let desk = Desk::new(&t.stage.tools, Folders::new(), "ldlib2");
    desk.open(t)?;
    desk.load_project(None);
    t.frames(5)?;
    Ok(desk)
}

/// `ResourceViewPinnedTabScenario` — the tab of the files is not among those that scroll.
#[test]
fn resource_view_pinned_tab() {
    scenario("resource_view_pinned_tab", |t| {
        let desk = open(t)?;
        let view = desk.strip();
        let (tabs, container) = parts(view);
        let pinned = &view.browser_tab;
        t.check("it does not scroll", !tabs.scroller.is_ancestor_of(pinned));
        let header = tabs.header.children();
        t.check(
            "it is first, and a line after it",
            header[..2] == [pinned.clone(), view.separator.clone()],
        );
        t.check(
            "which can be seen",
            view.separator.size().cmpgt(Vec2::ZERO).all(),
        );
        let end = pinned.position().y + pinned.size().y;
        t.check(
            "the others are below",
            end <= tabs.scroller.position().y + 0.5,
        );
        t.check_equals("all five of them", 5, container.children().len());

        t.click(&shown(view)[0])?;
        t.check_equals(
            "one of them is in front",
            Some("color".to_owned()),
            view.selected(),
        );
        t.click(pinned)?;
        t.check(
            "the files are again",
            tabs.selected().as_ref() == Some(pinned),
        );
        t.check_equals("which are of no kind", None, view.selected());
        t.check(
            "and can be seen",
            desk.browser.ancestors().all(|own| own.is_displayed()),
        );
        Ok(())
    });
}

/// `rows` and `columns` — how many lines of tabs there are.
fn lines(view: &ResourceView) -> usize {
    let is_column = view.layout().side.is_column();
    let along = |tab: &UIElement| {
        if is_column {
            tab.position().y
        } else {
            tab.position().x
        }
    };
    let mut lines: Vec<_> = shown(view)
        .iter()
        .map(|tab| along(tab).round() as i32)
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines.len()
}

/// `checkPlacementGeometry` and `checkTabsFit`.
fn check_geometry(t: &mut TestContext, view: &ResourceView) {
    let (tabs, _) = parts(view);
    let side = view.layout().side;
    // Turned so that the strip is always thin along x.
    let turn = |at: Vec2| {
        if side.is_column() {
            at
        } else {
            Vec2::new(at.y, at.x)
        }
    };
    let of_part = |part: &UIElement| (turn(part.position()), turn(part.size()));
    let (all, header, content) = (
        of_part(&view.tabs),
        of_part(&tabs.header),
        of_part(&tabs.content),
    );
    let name = side.name();
    t.check(
        &format!("{name}: it runs all along"),
        header.1.y >= all.1.y - 1.0,
    );
    let both = header.1.x + content.1.x;
    t.check(
        &format!("{name}: the page has the rest"),
        (both - all.1.x).abs() < 1.5,
    );
    t.check_equals(
        &format!("{name}: it is on that side"),
        side.is_leading(),
        header.0.x < content.0.x,
    );
    let gap = if side.is_leading() {
        content.0.x - (header.0.x + header.1.x)
    } else {
        header.0.x - (content.0.x + content.1.x)
    };
    t.check(
        &format!("{name}: one begins where the other ends"),
        gap.abs() < 1.5,
    );
    let room = turn(tabs.header.content_size()).x;
    for tab in shown(view).iter().chain([&view.browser_tab]) {
        let margin = tab.computed_layout().margin;
        let around = Vec2::new(margin.left + margin.right, margin.top + margin.bottom);
        let needed = turn(tab.size() + around).x;
        t.check(&format!("{name}: a tab fits"), needed <= room + 0.01);
    }
}

/// A point of the seam between the strip and the page.
fn seam(view: &ResourceView) -> Vec2 {
    let header = &parts(view).0.header;
    let (near, far) = (header.position(), header.position() + header.size());
    let middle = near.midpoint(far);
    match view.layout().side {
        StripSide::Left => Vec2::new(far.x, middle.y),
        StripSide::Right => Vec2::new(near.x, middle.y),
        StripSide::Top => Vec2::new(middle.x, far.y),
        StripSide::Bottom => Vec2::new(middle.x, near.y),
    }
}

/// `ResourceViewTabStripScenario`. Its menu closes with a pick, and Java's does not: that is written down in
/// `resource_view`.
#[test]
fn resource_view_tab_strip() {
    scenario("resource_view_tab_strip", |t| {
        let desk = open(t)?;
        let view = desk.strip();
        let thickness = || parts(view).0.header.size().x;
        t.check_equals("it is on the left", StripSide::Left, view.layout().side);
        t.check_equals("one tab to a line", 5, lines(view));
        check_geometry(t, view);

        // After the third, by dropping it on the far half of that.
        let before = view.names();
        let own = shown(view);
        drag_onto(t, &own[0], &own[2], Vec2::new(0.0, 4.0))?;
        let expected = [1, 2, 0, 3, 4].map(|at| before[at].as_str());
        check_names(
            t,
            "it is after the one it was dropped on",
            &expected,
            &view.names(),
        );
        t.check_equals("and can be seen again", 5, shown(view).len());

        // Wider, and then two are in a line.
        let (first, at) = (thickness(), seam(view));
        t.check("the seam can be grabbed", view.is_over_edge(at));
        t.drag(at, at + Vec2::new(WIDEN_BY, 0.0))?;
        t.check("it is wider", thickness() > first + 1.0 && first == 18.0);
        t.check("two share a line", lines(view) < 5);
        check_geometry(t, view);
        let before = view.names();
        let own = shown(view);
        drag_onto(t, &own[4], &own[0], Vec2::new(4.0, 0.0))?;
        let expected = [0, 4, 1, 2, 3].map(|at| before[at].as_str());
        check_names(t, "the last is after the first", &expected, &view.names());

        // Its menu hides them, and they keep their place.
        let hidden = view.names()[1].clone();
        for (name, left) in [(hidden.clone(), 4), (view.names()[3].clone(), 3)] {
            open_strip_menu(t, view)?;
            hover_branch(t, "editor.resources.visible_tabs")?;
            let row = leaves(t, &name);
            t.require("it is offered once", row.len() == 1)?;
            t.click(&row[0])?;
            t.check("it is hidden", view.is_hidden(&name));
            t.check_equals("so many are left", left, shown(view).len());
            t.check_equals("each has its place", 5, view.names().len());
        }
        let second = view.names()[3].clone();
        view.set_hidden(&second, false);

        for side in SIDES {
            open_strip_menu(t, view)?;
            hover_branch(t, "editor.resources.placement")?;
            let row = leaves(t, &format!("placement.{}", side.name()));
            t.click(&row[0])?;
            t.check_equals("it goes there", side, view.layout().side);
            // As wide as two tabs, by its seam, wherever that is.
            let away = match side {
                StripSide::Left => Vec2::X,
                StripSide::Right => Vec2::NEG_X,
                StripSide::Top => Vec2::Y,
                StripSide::Bottom => Vec2::NEG_Y,
            };
            view.fit_strip();
            t.frames(3)?;
            let header = &parts(view).0.header;
            let thin = (header.size() * away.abs()).max_element();
            t.drag(seam(view), seam(view) + away * (WIDE - thin))?;
            let wide = (header.size() * away.abs()).max_element();
            t.check("it is thicker", wide > thin + 1.0);
            check_geometry(t, view);
            let children = header.children();
            t.check(
                "the files are first",
                children[0] == view.browser_tab && children[1] == view.separator,
            );
            let line = view.separator.size() * away.abs();
            t.check(
                "the line runs across",
                line.max_element() > view.separator.size().min_element(),
            );
            t.check(
                "the tabs go on in a second line",
                lines(view) < shown(view).len(),
            );
        }

        // All of it is remembered, for an editor of this kind.
        let saved = desk.options.store.tab_layout("test").unwrap();
        t.check(
            "as it is",
            saved == view.layout() && saved.strip_size().is_some(),
        );
        t.check_equals("in this order", view.names(), saved.order.clone());
        t.check(
            "without the hidden one",
            saved.hidden.contains(&hidden) && saved.hidden.len() == 1,
        );
        let names = view.names();
        view.clear();
        t.check("they are gone", view.names().is_empty());
        view.load(tabs(&t.stage.tools, &desk.host, &desk.resources.borrow()));
        t.frames(3)?;
        t.check_equals("they come back in their order", names, view.names());
        t.check_equals("and one is still hidden", 4, shown(view).len());
        Ok(())
    });
}

/// Below the tabs, for on one of them it is the tab's.
fn open_strip_menu(t: &mut TestContext, view: &ResourceView) -> Done {
    let header = &parts(view).0.header;
    let end = header.position() + header.size();
    let at = if view.layout().side.is_column() {
        Vec2::new(middle(header).x, end.y - 2.0)
    } else {
        Vec2::new(end.x - 2.0, middle(header).y)
    };
    t.right_click(at)
}

fn hover_branch(t: &mut TestContext, name: &str) -> Done {
    use ldlib2::gui::ui::elements::menu::Menu;
    use ldlib2::gui::ui::util::{ITreeNode, MenuKey};
    let menus = t.require_ui()?.select("menu");
    let mut rows = menus.iter().flat_map(|menu| of::<Menu>(menu).entries());
    let is_it = |key: &MenuKey| matches!(key, MenuKey::Entry { name: own, .. } if own == name);
    let found = rows.find(|(node, _)| is_it(node.key()));
    let row = found.ok_or_else(|| ldlib2::uitest::Failure::new(format!("No branch {name}")))?;
    t.hover(&row.1)?;
    t.frames(20)
}
