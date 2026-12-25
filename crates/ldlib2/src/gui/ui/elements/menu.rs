//! `Menu` — a list of things to do, that opens at the pointer and closes when one is done.
//!
//! What is in it is a [`MenuNode`], which a [`MenuBuilder`] makes, and picking something is
//! [`MenuBuilder::handle`]. So this has no types and no listeners of its own: all but one of Java's
//! menus are given `TreeBuilder.Menu::uiProvider`, `::hoverTextureProvider` and `::handle`, and the other
//! passes on what it is given, which is the same three.
//!
//! A menu in a menu is a child of the entry it opened from. That is how it finds the one it belongs to,
//! and whether the outermost closes when something is picked is asked of that one.
//!
//! # Deviations
//!
//! - A menu that has nothing in it does not open, whoever opens it. In Java each caller checks.
//! - A menu larger than the screen has its start on it. Java moves it back and forth in every frame.
//! - `onClose` is called once. In Java it is called again when what was picked took the focus.
//! - Nothing can be picked from a line between two groups. In Java that closes the menu.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use taffy::{AlignItems, FlexDirection, Position};

use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::Length;
use super::super::util::{ITreeNode, MenuAction, MenuBuilder, MenuKey, MenuNode};
use super::super::widget::{
    EventKind, ModularUI, StyleGroup, UIElement, UIEvent, WeakUIElement, Widget,
};
use super::keywords::{TextWrap, Vertical};
use super::skin::{self, texture};
use super::text::TextElement;
use super::{Own, Plain, ReadStyle, Toolkit, method, watch};

/// `Menu`.
pub struct Menu {
    kit: Toolkit,
    own: Own,
    node: MenuNode,
    entries: RefCell<Vec<Entry>>,
    /// `opened` — the menu that is open in this one.
    opened: RefCell<Option<UIElement>>,
    on_close: RefCell<Option<Rc<dyn Fn()>>>,
    /// `autoClose`.
    closes: Cell<bool>,
    /// `closeOnClick`.
    closes_on_pick: Cell<bool>,
    /// `focusBeforeOpen`.
    focus_before: RefCell<WeakUIElement>,
    is_closing: Cell<bool>,
}

/// One of the `nodeUIs`.
#[derive(Clone)]
struct Entry {
    node: MenuNode,
    element: UIElement,
}

impl Entry {
    fn is_line(&self) -> bool {
        *self.node.key() == MenuKey::CrossLine
    }

    /// `isEnabled`. One that is not is still shown, for its absence would hide that the thing exists.
    fn is_enabled(&self) -> bool {
        !self.is_line() && !matches!(self.node.content(), Some(MenuAction::Disabled))
    }
}

/// The menu something is in, `element` itself if it is one.
fn menu_around(element: &UIElement) -> Option<UIElement> {
    element
        .ancestors()
        .find(|above| above.widget::<Menu>().is_some())
}

impl Menu {
    /// `new Menu(root, uiProvider)` — of what is in `node`.
    pub fn new(kit: &Toolkit, node: &MenuNode) -> Self {
        Self {
            kit: kit.clone(),
            own: Own::default(),
            node: node.clone(),
            entries: RefCell::default(),
            opened: RefCell::default(),
            on_close: RefCell::default(),
            closes: Cell::new(true),
            closes_on_pick: Cell::new(true),
            focus_before: RefCell::default(),
            is_closing: Cell::new(false),
        }
    }

    /// Opens one in the root of `ui`, at a point of it, as every caller in Java does by hand. `None` when
    /// there is nothing in it.
    pub fn open(kit: &Toolkit, ui: &ModularUI, node: &MenuNode, at: Vec2) -> Option<UIElement> {
        if node.is_leaf() {
            return None;
        }
        let menu = kit.element(Self::new(kit, node));
        let root = ui.root();
        let at = root.to_local(at) - root.position();
        menu.layout().left(at.x).top(at.y);
        root.add_child(&menu).then_some(menu)
    }

    /// `setOnClose`.
    pub fn on_close(&self, listener: impl Fn() + 'static) -> &Self {
        self.on_close.replace(Some(Rc::new(listener)));
        self
    }

    /// `setAutoClose` — whether it closes when it loses the focus, and when something is picked.
    pub fn set_auto_close(&self, closes: bool) -> &Self {
        self.closes.set(closes);
        self
    }

    /// `setCloseOnClick` — false for a menu whose entries are switches, so that several can be flipped in
    /// one go. It still closes when it loses the focus.
    pub fn set_close_on_pick(&self, closes: bool) -> &Self {
        self.closes_on_pick.set(closes);
        self
    }

    /// `nodeUIs` — the element of each entry, lines included.
    pub fn entries(&self) -> Vec<(MenuNode, UIElement)> {
        let entries = self.entries.borrow();
        let pair = |entry: &Entry| (entry.node.clone(), entry.element.clone());
        entries.iter().map(pair).collect()
    }

    /// `opened` — the menu that is open in this one, if any.
    pub fn opened(&self) -> Option<UIElement> {
        let opened = self.opened.borrow().clone();
        opened.filter(|menu| menu.parent().is_some())
    }

    /// `parentMenu` — the menu this one opened from.
    pub fn parent_menu(&self) -> Option<UIElement> {
        menu_around(&self.own.get()?.parent()?)
    }

    /// `close`, with what is open in it. The focus goes back to who had it before.
    pub fn close(&self) {
        let own = self.own.get();
        let Some((own, holder)) = own.and_then(|own| Some((own.clone(), own.parent()?))) else {
            return;
        };
        if self.is_closing.replace(true) {
            return;
        }
        let above = self.parent_menu();
        if let Some(ui) = own.ui().filter(|_| own.is_self_or_child_focused()) {
            // On a menu that is gone it would swallow every key until something else took it.
            let before = self.focus_before.take().upgrade();
            let before = before.filter(|before| before.ui().as_ref() == Some(&ui));
            ui.request_focus(before.or_else(|| above.clone()).as_ref());
        }
        own.remove_self();
        if above.is_some() {
            holder.style().unset(P::Z_INDEX);
        }
        self.is_closing.set(false);
        let listener = self.on_close.borrow().clone();
        if let Some(listener) = listener {
            listener();
        }
    }

    // ---- entries ----

    fn add_entry(&self, own: &UIElement, node: MenuNode) {
        let class = if node.is_leaf() {
            "__menu_leaf-node__"
        } else {
            "__menu_branch-node__"
        };
        let element = self.kit.part(class);
        let layout = element.layout();
        layout.flex_direction(FlexDirection::Row);
        layout.align_items(Some(AlignItems::Center));
        let entry = Entry { node, element };
        // It grows, and has no basis of zero, which would keep the menu from being as wide as this.
        let holder = self.kit.element(Plain);
        holder.layout().flex_grow(Some(1.0));
        holder.add_child(&self.row(&entry));
        entry.element.add_child(&holder);
        if !entry.is_enabled() && !entry.is_line() {
            entry.element.add_class("__menu_disabled-node__");
        }
        if !entry.node.is_leaf() {
            let arrow = self.kit.element(Plain);
            arrow.layout().width(8.0).height(8.0).margin_horizontal(2.0);
            entry.element.add_child(&arrow);
        }
        // They look the entry up. One that held it would be held by it, and neither ever go.
        entry.element.on(
            EventKind::MouseDown,
            method(own, |menu: &Self, event| {
                // One in a menu that is open in this entry is not this one.
                let is_here = menu_around(&event.target) == menu.own.get();
                let entry = menu.entry_of(&event.current);
                let entry = entry.filter(|entry| entry.is_enabled() && entry.node.is_leaf());
                if let Some(entry) = entry.filter(|_| event.button == 0 && is_here) {
                    menu.pick(&entry.node);
                }
            }),
        );
        entry.element.on_capture(
            EventKind::MouseEnter,
            method(own, |menu: &Self, event| {
                if let Some(entry) = menu.entry_of(&event.current) {
                    menu.enter(&entry);
                }
            }),
        );
        entry.element.on_capture(
            EventKind::MouseLeave,
            method(own, |menu: &Self, event| {
                if let Some(entry) = menu.entry_of(&event.current) {
                    menu.paint(&entry, false);
                }
            }),
        );
        own.add_child(&entry.element);
        self.paint(&entry, false);
        self.entries.borrow_mut().push(entry);
    }

    fn entry_of(&self, element: &UIElement) -> Option<Entry> {
        let entries = self.entries.borrow();
        let entry = entries.iter().find(|entry| entry.element == *element);
        entry.cloned()
    }

    /// `TreeBuilder.Menu.uiProvider`.
    fn row(&self, entry: &Entry) -> UIElement {
        let row = self.kit.element(Plain);
        let MenuKey::Entry { icon, name } = entry.node.key() else {
            row.layout().height(1.0).margin_horizontal(3.0);
            row.style().set_background(texture(skin::GRAY));
            return row;
        };
        let layout = row.layout();
        layout.height(12.0).width(Length::Percent(100.0));
        layout.flex_direction(FlexDirection::Row).gap_all(2.0);
        layout.align_items(Some(AlignItems::Center));
        let picture = self.kit.element(Plain);
        picture.layout().margin_left(2.0).width(10.0).height(10.0);
        picture.style().set_background(icon.clone());
        let label = self.kit.element(TextElement::label(&self.kit));
        label.layout().flex_grow(Some(1.0));
        let style = label.style();
        style.set(P::VERTICAL_ALIGN, Vertical::Center);
        style.set(P::TEXT_WRAP, TextWrap::HoverRoll);
        // As wide as its text, so that the menu is as wide as the longest.
        style.set(P::ADAPTIVE_WIDTH, true);
        style.set_overflow_visible(false);
        if !entry.is_enabled() {
            // By its colour. Drawn at an opacity, it came out blank.
            style.lss("text-color", skin::GRAY);
        }
        if let Some(text) = label.widget::<TextElement>() {
            text.set_text(name.as_str());
        }
        row.add_child(&picture);
        row.add_child(&label);
        row
    }

    /// `textureProvider` and `hoverTextureProvider`.
    fn paint(&self, entry: &Entry, is_lit: bool) {
        let Some(own) = self.own.get() else {
            return;
        };
        let is_lit = is_lit && entry.is_enabled();
        let background = match (entry.node.is_leaf(), is_lit) {
            (true, true) => P::LEAF_HOVER_BACKGROUND,
            (true, false) => P::LEAF_BACKGROUND,
            (false, true) => P::NODE_HOVER_BACKGROUND,
            (false, false) => P::NODE_BACKGROUND,
        };
        let background = own.texture(background);
        entry.element.style().set_background(background);
        if let Some(arrow) = entry.element.children().get(1)
            && !entry.node.is_leaf()
        {
            arrow.style().set_background(own.texture(P::ARROW));
        }
    }

    fn repaint(&self) {
        let entries = self.entries.borrow().clone();
        for entry in &entries {
            self.paint(entry, entry.element.is_self_or_child_hovered());
        }
    }

    fn pick(&self, node: &MenuNode) {
        let Some(own) = self.own.get() else {
            return;
        };
        // Found before, for what it does may be to take this away.
        let menus = own
            .ancestors()
            .filter(|menu| menu.widget::<Self>().is_some());
        let outermost = menus.last();
        MenuBuilder::handle(node);
        let outermost = outermost.as_ref().and_then(UIElement::widget::<Self>);
        if let Some(menu) = outermost
            && menu.closes.get()
            && menu.closes_on_pick.get()
        {
            menu.close();
        }
    }

    /// The pointer came over an entry. That opens the menu it stands for, in place of the one that is.
    fn enter(&self, entry: &Entry) {
        self.paint(entry, true);
        let opened = self.opened();
        let is_open = |menu: &UIElement| menu.parent().as_ref() == Some(&entry.element);
        if opened.as_ref().is_some_and(is_open) {
            return;
        }
        if let Some(menu) = opened.as_ref().and_then(UIElement::widget::<Self>) {
            menu.close();
        }
        let Some(own) = self.own.get() else {
            return;
        };
        if entry.node.is_leaf() {
            if opened.is_some() {
                own.focus();
            }
            return;
        }
        let menu = self.kit.element(Self::new(&self.kit, &entry.node));
        let layout = menu.layout();
        layout.align_self(Some(AlignItems::FlexStart));
        layout.left(entry.element.size().x);
        // `copyFrom`, for what code set on this one. The stylesheets find both.
        let (from, to) = (own.style(), menu.style());
        for (id, _) in from.properties() {
            if let Some(value) = from.own(id) {
                to.set(id, value);
            }
        }
        for id in STYLE[0].1 {
            if let Some(value) = from.own(*id) {
                to.set(*id, value);
            }
        }
        if let Some(menu) = menu.widget::<Self>() {
            menu.closes.set(self.closes.get());
        }
        // The entries after this one are drawn after it, and over a menu that is a part of it.
        entry.element.style().set_z_index(1);
        self.opened.replace(Some(menu.clone()));
        entry.element.add_child(&menu);
    }

    // ---- events ----

    /// It lost the focus to something that is not in it.
    fn on_focus_lost(&self, event: &mut UIEvent) {
        let is_closing = |menu: UIElement| {
            let menu = menu.widget::<Self>();
            menu.is_some_and(|menu| menu.is_closing.get())
        };
        if event.current.ancestors().any(is_closing) {
            return;
        }
        let entry = event
            .current
            .parent()
            .filter(|_| self.parent_menu().is_some());
        let is_on_entry = entry.is_some_and(|entry| entry.is_self_or_child_hovered());
        if event.target == event.current && is_on_entry {
            event.current.focus();
        } else if self.closes.get() {
            self.close();
        }
    }

    /// `onLayoutChanged` — stays on the screen. A menu in a menu goes to the other side of that first.
    fn keep_on_screen(&self) {
        let Some((own, ui)) = self
            .own
            .get()
            .and_then(|own| Some((own.clone(), own.ui()?)))
        else {
            return;
        };
        let (position, size) = (own.position(), own.size());
        let sticks_out = position.x + size.x > ui.screen().width as f32;
        let entry = own.parent().filter(|_| self.parent_menu().is_some());
        match entry.filter(|entry| sticks_out && entry.position().x >= size.x) {
            Some(_) => {
                own.layout().left(-size.x);
            }
            None => own.adapt_position_to_screen(),
        }
    }
}

const STYLE: &[StyleGroup] = &[(
    "MenuStyle",
    &[
        P::NODE_BACKGROUND,
        P::LEAF_BACKGROUND,
        P::NODE_HOVER_BACKGROUND,
        P::LEAF_HOVER_BACKGROUND,
        P::ARROW,
    ],
)];

impl Widget for Menu {
    fn element_name(&self) -> &str {
        "menu"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        let layout = element.layout();
        layout.padding_all(2.0).gap_all(2.0).min_width(120.0);
        layout.position_type(Position::Absolute);
        let style = element.style();
        style.set_background(texture(skin::RECT_SOLID));
        style.set_z_index(100);
        element.set_enforce_focus(method(element, Self::on_focus_lost));
        element.on(
            EventKind::Focus,
            method(element, |own: &Self, event| {
                let Some(lost) = &event.related else {
                    return;
                };
                let is_first = own.focus_before.borrow().upgrade().is_none();
                if is_first && menu_around(lost).is_none() {
                    own.focus_before.replace(lost.downgrade());
                }
            }),
        );
        element.on(EventKind::Added, |event: &mut UIEvent| {
            event.current.focus();
        });
        element.on(
            EventKind::LayoutChanged,
            method(element, |own: &Self, _| own.keep_on_screen()),
        );
        watch(element, STYLE[0].1, Self::repaint);
        for node in self.node.children() {
            self.add_entry(element, node);
        }
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        STYLE
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Bench, click, of};
    use super::*;
    use crate::gui::ui::style::values::Texture;

    /// The names of the entries, with a `-` for a line.
    fn names(menu: &UIElement) -> Vec<String> {
        let name = |(node, _): (MenuNode, UIElement)| match node.key() {
            MenuKey::Entry { name, .. } => name.clone(),
            MenuKey::CrossLine => "-".to_owned(),
        };
        of::<Menu>(menu).entries().into_iter().map(name).collect()
    }

    fn entry(menu: &UIElement, index: usize) -> UIElement {
        of::<Menu>(menu).entries()[index].1.clone()
    }

    /// The middle of an element.
    fn middle(element: &UIElement) -> Vec2 {
        element.position() + element.size() / 2.0
    }

    struct Fixture {
        bench: Bench,
        ui: ModularUI,
        field: UIElement,
        picked: Rc<RefCell<Vec<&'static str>>>,
    }

    impl Fixture {
        /// A UI of 400 by 200 with a text field that has the focus.
        fn new() -> Self {
            let bench = Bench::new();
            let root = bench.kit.element("root", "width: 100%; height: 100%");
            let field = bench.load(r#"<text-field style="width: 50"/>"#);
            root.add_child(&field);
            let ui = bench.kit.run(&root, 400, 200, "");
            field.focus();
            Self {
                bench,
                ui,
                field,
                picked: Rc::default(),
            }
        }

        fn log(&self, name: &'static str) -> impl Fn() + 'static + use<> {
            let picked = Rc::clone(&self.picked);
            move || picked.borrow_mut().push(name)
        }

        /// `open`, a line, `more` with `one` and `two` in it, and `save`, which is disabled.
        fn node(&self) -> MenuNode {
            let mut menu = MenuBuilder::default();
            menu.leaf("open", self.log("open"))
                .cross_line()
                .branch("more", |more| {
                    more.leaf("one", self.log("one"))
                        .leaf("two", self.log("two"));
                })
                .disabled_leaf("save");
            menu.build()
        }

        fn open(&self, at: Vec2) -> UIElement {
            let menu = Menu::open(&self.bench.tools, &self.ui, &self.node(), at).unwrap();
            of::<Menu>(&menu).on_close(self.log("closed"));
            self.ui.settle();
            menu
        }

        fn press(&self, element: &UIElement) {
            let at = middle(element);
            click(&self.ui, at.x, at.y);
        }

        fn point_at(&self, element: &UIElement) {
            self.ui.mouse_moved(middle(element));
            self.ui.settle();
        }
    }

    #[test]
    fn picking_something_runs_it_closes_the_menu_and_gives_the_focus_back() {
        let test = Fixture::new();
        let menu = test.open(Vec2::new(60.0, 20.0));
        assert_eq!(names(&menu), ["open", "-", "more", "save"]);
        assert_eq!(menu.position(), Vec2::new(60.0, 20.0));
        assert!(menu.is_focused());

        // Neither a line nor what is disabled does anything.
        test.press(&entry(&menu, 3));
        test.press(&entry(&menu, 1));
        assert!(menu.parent().is_some() && test.picked.borrow().is_empty());
        test.press(&entry(&menu, 0));
        assert_eq!(test.picked.take(), ["open", "closed"]);
        assert!(menu.parent().is_none() && test.field.is_focused());
    }

    #[test]
    fn a_menu_with_nothing_in_it_does_not_open() {
        let test = Fixture::new();
        let empty = MenuBuilder::default().build();
        let open = |node: &MenuNode| Menu::open(&test.bench.tools, &test.ui, node, Vec2::ZERO);
        assert_eq!(open(&empty), None);
        let mut lines = MenuBuilder::default();
        lines.leaf("gone", || {}).cross_line().remove("gone");
        assert_eq!(open(&lines.build()), None);
        assert!(test.field.is_focused());

        // Made by hand, it is an empty box.
        let menu = test
            .bench
            .tools
            .element(Menu::new(&test.bench.tools, &empty));
        test.ui.root().add_child(&menu);
        test.ui.settle();
        assert_eq!((names(&menu).len(), menu.size().y), (0, 4.0));
        of::<Menu>(&menu).close();
        assert!(test.field.is_focused());
    }

    #[test]
    fn a_menu_opens_beside_its_entry_and_closes_with_the_whole() {
        let test = Fixture::new();
        let menu = test.open(Vec2::new(60.0, 20.0));
        let more = entry(&menu, 2);
        test.point_at(&more);
        let inner = of::<Menu>(&menu).opened().unwrap();
        assert_eq!(names(&inner), ["one", "two"]);
        assert_eq!(inner.position().x, more.position().x + more.size().x);
        assert_eq!(of::<Menu>(&inner).parent_menu(), Some(menu.clone()));
        assert!(inner.is_focused() && menu.parent().is_some());
        assert_eq!(more.style().z_index(), 1);

        // It stays while the pointer is in it, and goes when that is on another entry.
        test.point_at(&entry(&inner, 1));
        assert_eq!(of::<Menu>(&menu).opened(), Some(inner.clone()));
        test.point_at(&entry(&menu, 0));
        assert_eq!(of::<Menu>(&menu).opened(), None);
        assert!(menu.is_focused());
        test.ui.settle();
        assert_eq!(more.style().z_index(), 0);

        test.point_at(&more);
        let inner = of::<Menu>(&menu).opened().unwrap();
        test.press(&entry(&inner, 1));
        assert_eq!(test.picked.take(), ["two", "closed"]);
        assert!(menu.parent().is_none() && test.field.is_focused());
    }

    #[test]
    fn a_press_somewhere_else_closes_it_unless_it_should_stay() {
        let test = Fixture::new();
        let menu = test.open(Vec2::new(60.0, 20.0));
        click(&test.ui, 390.0, 190.0);
        assert_eq!(test.picked.take(), ["closed"]);
        assert!(menu.parent().is_none());

        let menu = test.open(Vec2::new(60.0, 20.0));
        of::<Menu>(&menu).set_close_on_pick(false);
        test.press(&entry(&menu, 0));
        test.press(&entry(&menu, 0));
        assert_eq!(test.picked.take(), ["open", "open"]);
        assert!(menu.parent().is_some() && menu.is_focused());
        of::<Menu>(&menu).set_auto_close(false);
        click(&test.ui, 390.0, 190.0);
        assert!(menu.parent().is_some());
    }

    #[test]
    fn a_menu_stays_on_the_screen() {
        let test = Fixture::new();
        let menu = test.open(Vec2::new(390.0, 190.0));
        assert_eq!(menu.position() + menu.size(), Vec2::new(400.0, 200.0));
        let more = entry(&menu, 2);
        test.point_at(&more);
        let inner = of::<Menu>(&menu).opened().unwrap();
        assert_eq!(
            inner.position().x + inner.size().x,
            more.position().x,
            "on the other side"
        );
        of::<Menu>(&menu).close();

        let mut long = MenuBuilder::default();
        for name in [
            "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o",
        ] {
            long.leaf(name, || {});
        }
        let long = Menu::open(
            &test.bench.tools,
            &test.ui,
            &long.build(),
            Vec2::splat(50.0),
        );
        let long = long.unwrap();
        assert!(test.ui.settle(), "it does not go back and forth");
        assert!(long.size().y > 200.0);
        assert_eq!(long.position(), Vec2::new(50.0, 0.0));
    }

    #[test]
    fn an_entry_is_lit_while_the_pointer_is_on_it_and_can_be_picked() {
        let test = Fixture::new();
        let menu = test.open(Vec2::new(60.0, 20.0));
        let look = |index| {
            test.ui.settle();
            entry(&menu, index).style().background()
        };
        let lit = Texture::fill(0xff48_52ff_u32 as i32);
        test.point_at(&entry(&menu, 0));
        assert_eq!((look(0), look(2)), (lit.clone(), Texture::default()));
        test.point_at(&entry(&menu, 3));
        assert_eq!((look(0), look(3)), (Texture::default(), Texture::default()));
        menu.style().set(P::NODE_BACKGROUND, Texture::fill(7));
        test.ui.settle();
        assert_eq!(look(2), Texture::fill(7));

        // What code did to it, one that opens from it has as well.
        test.point_at(&entry(&menu, 2));
        let inner = of::<Menu>(&menu).opened().unwrap();
        test.ui.settle();
        assert_eq!(inner.texture(P::NODE_BACKGROUND), Texture::fill(7));
    }
}
