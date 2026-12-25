//! `UIHierarchy` and `UITreeNode` — the elements of a UI as a tree, to pick one, move it, and add others.
//!
//! The tree *is* the elements: an [`ElementNode`] is one of them, and its children are its children. So there is
//! nothing to keep up to date, and a [`TreeList`] looks again in every tick.
//!
//! What a move takes back is a `Placement`: where an element is, and for a tab the page it has, which leaves
//! with it. Everything here that changes the UI is one of those before and another after, told to
//! [`Hierarchy::on_record`].
//!
//! # Deviations
//!
//! - The clipboard is the system's, with the elements in it as text. In Java it is an object of the editor's, and
//!   does not outlive the game.
//! - An element cannot be dropped where it could not be added: something else than a tab beside a tab, say. Java
//!   tries, and the element is gone.
//! - The menu has all elements in one list. Java has them in groups, by an annotation.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use serde_json::{Value, from_str, json};

use super::EditorTools;
use super::canvas::name_of;
use crate::configurator::core::EditAction;
use crate::gui::ui::elements::container::{Tab, TabView};
use crate::gui::ui::elements::controls::{Toggle, ToggleGroupElement};
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::elements::scroll::ScrollerView;
use crate::gui::ui::elements::skin::{LIGHT_GRAY, WHITE, icon};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::tree_list::{DropMode, Reorder, TreeList, TreeOptions};
use crate::gui::ui::elements::{Own, method};
use crate::gui::ui::style::values::Length;
use crate::gui::ui::util::{ITreeNode, MenuBuilder};
use crate::gui::ui::widget::{EventKind, Plain, UIElement, UIEvent, WeakUIElement, Widget};
use crate::utils::ColorUtils;

const FULL: Length = Length::Percent(100.0);
/// What elements are under in the clipboard.
const COPIED: &str = "ldlib2:ui_nodes";
/// Where one is added or pasted, and what that is called.
const NEW: &str = "ldlib.gui.editor.menu.new";
const PASTE: &str = "ldlib.gui.editor.menu.paste";
const REMOVE: &str = "ldlib.gui.editor.menu.remove";

/// `UITreeNode` — an element, up to the root of what is edited.
#[derive(Clone)]
pub struct ElementNode {
    element: UIElement,
    root: WeakUIElement,
}

impl fmt::Debug for ElementNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.element.fmt(f)
    }
}

impl PartialEq for ElementNode {
    fn eq(&self, other: &Self) -> bool {
        self.element == other.element
    }
}

impl ElementNode {
    /// `new UITreeNode(root)`.
    pub fn root(root: &UIElement) -> Self {
        Self {
            element: root.clone(),
            root: root.downgrade(),
        }
    }

    fn with(&self, element: UIElement) -> Self {
        Self {
            element,
            root: self.root.clone(),
        }
    }
}

impl ITreeNode for ElementNode {
    type Key = UIElement;
    type Content = ();

    fn key(&self) -> &UIElement {
        &self.element
    }

    fn parent(&self) -> Option<Self> {
        let is_root = self.root.upgrade().as_ref() == Some(&self.element);
        let parent = self.element.parent().filter(|_| !is_root)?;
        Some(self.with(parent))
    }

    /// `getEditorVisibleChildren`.
    fn children(&self) -> Vec<Self> {
        let children = self.element.children().into_iter();
        children.map(|child| self.with(child)).collect()
    }
}

/// Where a tab is, besides in its parent.
#[derive(Clone, Debug, PartialEq)]
struct TabPlace {
    view: UIElement,
    page: UIElement,
    is_selected: bool,
}

/// `Placement` — where an element is.
#[derive(Clone, Debug, PartialEq)]
struct Placement {
    element: UIElement,
    parent: UIElement,
    /// `None` is at the end.
    index: Option<usize>,
    tab: Option<TabPlace>,
}

/// The tab view a tab is in.
fn tabs_of(tab: &UIElement) -> Option<UIElement> {
    tab.widget::<Tab>()?;
    let mut around = tab.ancestors();
    around.find(|around| {
        let view = around.widget::<TabView>();
        view.is_some_and(|view| view.tabs().contains(tab))
    })
}

impl Placement {
    /// `of`. `None` for one that is nowhere.
    fn of(element: &UIElement) -> Option<Self> {
        let tab = tabs_of(element).and_then(|view| {
            let own = view.widget::<TabView>()?;
            Some(TabPlace {
                page: own.content_of(element)?,
                is_selected: own.selected().as_ref() == Some(element),
                view: view.clone(),
            })
        });
        Some(Self {
            element: element.clone(),
            parent: element.parent()?,
            index: element.sibling_index(),
            tab,
        })
    }

    /// Takes the element away from where it is now, a tab with its page.
    fn detach(&self) {
        let view = tabs_of(&self.element);
        let view = view.as_ref().and_then(UIElement::widget::<TabView>);
        if !view.is_some_and(|view| view.remove_tab(&self.element)) {
            self.element.remove_self();
        }
    }

    /// `attach` — puts it there. When it cannot be there, say because that is too deep, it is where it was and
    /// this is false.
    fn attach(&self) -> bool {
        let before = Self::of(&self.element);
        self.detach();
        let is_there = self.put();
        if let Some(before) = before.filter(|_| !is_there) {
            before.put();
        }
        is_there
    }

    /// Adds the element, which is nowhere.
    fn put(&self) -> bool {
        let Some(tab) = &self.tab else {
            let index = self.index.unwrap_or(usize::MAX);
            return self.parent.add_child_at(&self.element, index);
        };
        let Some(view) = tab.view.widget::<TabView>() else {
            return false;
        };
        let is_there = view.add_tab(&self.element, &tab.page, self.index);
        if is_there && tab.is_selected {
            view.select_tab(&self.element);
        }
        is_there
    }
}

type Recorder = Rc<dyn Fn(&str, EditAction)>;
type SelectListener = Rc<dyn Fn(&[UIElement])>;

/// `UIHierarchy`. A widget.
pub struct Hierarchy {
    tools: EditorTools,
    own: Own,
    /// `scrollerView`.
    pub scroller: UIElement,
    /// `treeList`, of [`ElementNode`]s.
    pub list: UIElement,
    root: RefCell<Option<UIElement>>,
    on_record: RefCell<Option<Recorder>>,
    on_select: RefCell<Option<SelectListener>>,
}

impl Hierarchy {
    /// `new UIHierarchy()`, of nothing.
    pub fn new(tools: &EditorTools) -> Self {
        let kit = tools.kit.clone();
        let list = tools
            .kit
            .element(TreeList::new(&tools.kit, move |node: &ElementNode| {
                let row = kit.icon_row(Some(icon("widget_custom")), shown_name(&node.element));
                let element = node.element.downgrade();
                // It may be renamed or hidden while it is shown.
                row.on(EventKind::Tick, move |event| {
                    let label = event.current.children().pop();
                    let label = label.as_ref().and_then(UIElement::widget::<TextElement>);
                    if let Some((label, element)) = label.zip(element.upgrade()) {
                        label.set_text(shown_name(&element));
                    }
                });
                row
            }));
        if let Some(tree) = list.widget::<TreeList<ElementNode>>() {
            tree.set_options(TreeOptions {
                is_multiple: true,
                fits_content: true,
                ..tree.options()
            });
        }
        let scroller = tools.kit.element(ScrollerView::new(&tools.kit));
        scroller.layout().width(FULL).height(FULL);
        if let Some(view) = scroller.widget::<ScrollerView>() {
            view.container.add_child(&list);
        }
        Self {
            tools: tools.clone(),
            own: Own::default(),
            scroller,
            list,
            root: RefCell::default(),
            on_record: RefCell::default(),
            on_select: RefCell::default(),
        }
    }

    /// `setHistoryStack` — hears of every change that was made here, with what it is called. It is done already.
    pub fn on_record(&self, listener: impl Fn(&str, EditAction) + 'static) {
        self.on_record.replace(Some(Rc::new(listener)));
    }

    /// `setOnSelectedChanged`.
    pub fn on_select(&self, listener: impl Fn(&[UIElement]) + 'static) {
        self.on_select.replace(Some(Rc::new(listener)));
    }

    fn tree(&self) -> Option<&TreeList<ElementNode>> {
        self.list.widget()
    }

    /// `loadUI` — shows what is in `root`, or nothing: `clearUI`.
    pub fn load(&self, root: Option<&UIElement>) {
        self.root.replace(root.cloned());
        if let Some(tree) = self.tree() {
            tree.set_selected([], true);
            tree.set_root(root.map(ElementNode::root));
        }
    }

    // ---- selecting ----

    /// `getSelectedNodes`.
    pub fn selected(&self) -> Vec<UIElement> {
        let nodes = self.tree().map(TreeList::selected).unwrap_or_default();
        nodes.into_iter().map(|node| node.element).collect()
    }

    /// `getSelectedOne`. `None` when there are several.
    pub fn selected_one(&self) -> Option<UIElement> {
        let mut selected = self.selected();
        selected.pop().filter(|_| selected.is_empty())
    }

    /// `focusNode` — selects an element, and shows where it is. False when it is not in the UI.
    pub fn focus(&self, element: &UIElement) -> bool {
        let root = self.root.borrow().clone();
        let root = root.filter(|root| root == element || root.is_ancestor_of(element));
        let (Some(root), Some(tree)) = (root, self.tree()) else {
            return false;
        };
        let node = ElementNode::root(&root).with(element.clone());
        tree.expand_along_path(&node);
        tree.set_selected([node.clone()], true);
        let row = tree.rows().into_iter().find(|(own, _)| *own == node);
        let view = self.scroller.widget::<ScrollerView>();
        if let Some(((_, row), view)) = row.zip(view) {
            view.scroll_to_when_laid_out(&row);
        }
        true
    }

    /// `isSelectedNodeValid` — what is selected, in order, if it can be taken away: neither the root nor a part of
    /// an element, and all beside each other.
    fn removable(&self) -> Vec<UIElement> {
        let mut selected = self.selected();
        let root = self.root.borrow().clone();
        let parent = selected.first().and_then(UIElement::parent);
        let is_right = selected.iter().all(|element| {
            root.as_ref() != Some(element) && !element.is_internal() && element.parent() == parent
        });
        if !is_right || parent.is_none() {
            return Vec::new();
        }
        selected.sort_by_key(UIElement::sibling_index);
        selected
    }

    // ---- editing ----

    /// Tells of elements that were somewhere before, and are somewhere else now or nowhere.
    fn record(&self, name: &str, mut before: Vec<Placement>, mut after: Vec<Placement>) {
        // Put back in this order, each has the place it says.
        before.sort_by_key(|place| place.index);
        after.sort_by_key(|place| place.index);
        let listener = self.on_record.borrow().clone();
        let Some(listener) = listener.filter(|_| before != after) else {
            return;
        };
        let elements = |placed: &[Placement]| -> Vec<UIElement> {
            placed.iter().map(|place| place.element.clone()).collect()
        };
        let (were, are) = (elements(&before), elements(&after));
        let go = |from: Vec<UIElement>, to: Vec<Placement>| {
            move || {
                for element in &from {
                    if let Some(place) = Placement::of(element) {
                        place.detach();
                    }
                }
                for place in &to {
                    place.attach();
                }
            }
        };
        listener(name, EditAction::of(go(were, after), go(are, before)));
    }

    /// `canAddEditorChild` — whether an element of this kind can be put into `parent`.
    fn can_hold(parent: &UIElement, is_tab: bool, is_toggle: bool) -> bool {
        if parent.widget::<TabView>().is_some() {
            return is_tab;
        }
        if parent.widget::<ToggleGroupElement>().is_some() {
            return is_toggle;
        }
        // A tab without a view does nothing.
        !is_tab
    }

    fn can_take(parent: &UIElement, child: &UIElement) -> bool {
        let is_tab = child.widget::<Tab>().is_some();
        Self::can_hold(parent, is_tab, child.widget::<Toggle>().is_some())
    }

    /// Where `child` goes at the end of `parent`: `addEditorChild(child, -1)`.
    fn end_of(&self, parent: &UIElement, child: &UIElement) -> Placement {
        let tab = parent.widget::<TabView>().map(|_| TabPlace {
            view: parent.clone(),
            page: self.tools.kit.element(Plain),
            is_selected: false,
        });
        Placement {
            element: child.clone(),
            parent: parent.as_widget().content_host(parent),
            index: None,
            tab,
        }
    }

    /// Adds elements to one, and tells of it. False when none of them can be in there.
    fn add_all(&self, name: &str, parent: &UIElement, children: Vec<UIElement>) -> bool {
        let children = children.into_iter();
        let added: Vec<_> = children
            .filter(|child| Self::can_take(parent, child))
            .filter_map(|child| {
                let is_added = self.end_of(parent, &child).attach();
                Placement::of(&child).filter(|_| is_added)
            })
            .collect();
        let is_any = !added.is_empty();
        if is_any {
            self.record(name, Vec::new(), added);
        }
        is_any
    }

    /// Where something is added: to what is selected, or to all of it. `None` when several are.
    fn target(&self) -> Option<UIElement> {
        match &self.selected()[..] {
            [] => self.root.borrow().clone(),
            [one] => Some(one.clone()),
            _ => None,
        }
    }

    /// Adds a new element to the one that is selected. False when there is none of that name, or it cannot be in
    /// there.
    pub fn add(&self, name: &str) -> bool {
        let element = self.tools.elements.borrow().create(name);
        let (Some(element), Some(parent)) = (element, self.target()) else {
            return false;
        };
        self.add_all(NEW, &parent, vec![element])
    }

    /// `removeSelected`. False when it cannot be.
    pub fn remove_selected(&self) -> bool {
        let selected = self.removable();
        let before: Vec<_> = selected.iter().filter_map(Placement::of).collect();
        if before.is_empty() {
            return false;
        }
        before.iter().for_each(Placement::detach);
        if let Some(tree) = self.tree() {
            tree.set_selected([], true);
        }
        self.record(REMOVE, before, Vec::new());
        true
    }

    /// `copySelected`. False when there is nothing that can be.
    pub fn copy_selected(&self) -> bool {
        let saved: Vec<_> = self.removable().iter().map(UIElement::encode).collect();
        let is_any = !saved.is_empty();
        if is_any {
            let copied = json!({ COPIED: saved }).to_string();
            self.tools.kit.game.set_clipboard(&copied);
        }
        is_any
    }

    /// What is in the clipboard, if that is elements.
    fn copied(&self) -> Vec<Value> {
        let copied: Option<Value> = from_str(&self.tools.kit.game.clipboard()).ok();
        match copied.map(|mut copied| copied[COPIED].take()) {
            Some(Value::Array(all)) => all,
            _ => Vec::new(),
        }
    }

    /// `pasteToSelected`. False when there is nothing to paste, or several are selected.
    pub fn paste(&self) -> bool {
        let (copied, parent) = (self.copied(), self.target());
        let Some(parent) = parent.filter(|_| !copied.is_empty()) else {
            return false;
        };
        let made = {
            let elements = self.tools.elements.borrow();
            copied.iter().map(|saved| elements.decode(saved)).collect()
        };
        self.add_all(PASTE, &parent, made)
    }

    /// Where a dropped element would go. `None` when it cannot go there.
    fn dropped(&self, element: &UIElement, drop: &Reorder<ElementNode>) -> Option<Placement> {
        let target = &drop.target.element;
        let root = self.root.borrow().clone();
        let is_fixed = root.as_ref() == Some(element) || element.is_internal();
        // A tab has a page that goes with it, and is not in it.
        let page = Placement::of(element).and_then(|place| place.tab);
        let is_in = |around: &UIElement| around == target || around.is_ancestor_of(target);
        if is_fixed || is_in(element) || page.is_some_and(|tab| is_in(&tab.page)) {
            return None;
        }
        if drop.mode == DropMode::Into {
            let to = self.end_of(target, element);
            return Self::can_take(target, element).then_some(to);
        }
        if root.as_ref() == Some(target) {
            return None;
        }
        let now = Placement::of(element)?;
        let next = Placement::of(target)?;
        let is_tab = element.widget::<Tab>().is_some();
        if is_tab != next.tab.is_some() || !is_tab && !Self::can_take(&next.parent, element) {
            return None;
        }
        let after = usize::from(drop.mode == DropMode::After);
        let index = next.index? + after;
        // It is not there any more when it is put there.
        let is_before = now.parent == next.parent && now.index? < index;
        let tab = now.tab.zip(next.tab).map(|(now, next)| TabPlace {
            view: next.view,
            ..now
        });
        Some(Placement {
            element: element.clone(),
            parent: next.parent,
            index: Some(index - usize::from(is_before)),
            tab,
        })
    }

    /// `moveNode` and `recordMoved`.
    fn move_to(&self, drop: &Reorder<ElementNode>) {
        let dragged = drop.dragged.iter().map(|node| &node.element);
        let before: Vec<_> = dragged.clone().filter_map(Placement::of).collect();
        let mut drop = drop.clone();
        for element in dragged {
            let place = self.dropped(element, &drop);
            if place.is_some_and(|place| place.attach()) {
                // The next goes behind this one.
                if drop.mode != DropMode::Into {
                    drop.mode = DropMode::After;
                    drop.target.element = element.clone();
                }
            }
        }
        let after = before.iter();
        let after = after.filter_map(|place| Placement::of(&place.element));
        self.record("UIEditor.history.move", before.clone(), after.collect());
    }

    // ---- the menu ----

    /// `createMenu`. `None` when there is no UI.
    pub fn menu(&self) -> Option<MenuBuilder> {
        self.root.borrow().as_ref()?;
        let own = self.own.get()?;
        let act = |run: fn(&Self)| {
            let own = own.downgrade();
            move || {
                let own = own.upgrade();
                if let Some(hierarchy) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    run(hierarchy);
                }
            }
        };
        let mut menu = MenuBuilder::default();
        if let Some(parent) = self.target() {
            let names: Vec<String> = {
                let elements = self.tools.elements.borrow();
                let can = |name: &&str| Self::can_hold(&parent, *name == "tab", *name == "toggle");
                elements.names().filter(can).map(str::to_owned).collect()
            };
            menu.branch((icon("add_file"), NEW), |menu| {
                for name in names {
                    let (own, element) = (own.downgrade(), name.clone());
                    menu.leaf(name.as_str(), move || {
                        let own = own.upgrade();
                        if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                            own.add(&element);
                        }
                    });
                }
            });
        }
        if !self.removable().is_empty() {
            menu.leaf(
                (icon("remove_file"), REMOVE),
                act(|own| {
                    own.remove_selected();
                }),
            );
            menu.leaf(
                (icon("copy"), "ldlib.gui.editor.menu.copy"),
                act(|own| {
                    own.copy_selected();
                }),
            );
        }
        if self.target().is_some() && !self.copied().is_empty() {
            menu.leaf(
                (icon("paste"), PASTE),
                act(|own| {
                    own.paste();
                }),
            );
        }
        Some(menu)
    }

    fn on_mouse_down(&self, event: &mut UIEvent) {
        event.current.focus();
        if event.button != 1 {
            return;
        }
        let menu = self.menu().filter(|menu| !menu.is_empty());
        if let Some((menu, ui)) = menu.zip(event.current.ui()) {
            Menu::open(&self.tools.kit, &ui, &menu.build(), event.position);
        }
        event.stop_propagation();
    }

    fn on_command(&self, event: &mut UIEvent) {
        let runs = event.kind == EventKind::ExecuteCommand;
        let run: fn(&Self) -> bool = match event.command.as_deref() {
            Some("copy") => Self::copy_selected,
            Some("paste") => Self::paste,
            _ => return,
        };
        event.stop_propagation();
        if runs {
            run(self);
        }
    }
}

/// `getEditorName`, struck out while it is hidden, and gray for a part of another.
fn shown_name(element: &UIElement) -> Text {
    let color = if element.is_internal() {
        LIGHT_GRAY
    } else {
        WHITE
    };
    let color = ColorUtils::parse_color(color).unwrap_or(-1);
    let mut text = Text::literal(name_of(element)).colored(color);
    let is_hidden = !element.is_displayed();
    for run in &mut text.0 {
        run.style.strikethrough = is_hidden.then_some(true);
    }
    text
}

impl Widget for Hierarchy {
    fn element_name(&self) -> &str {
        "ui-hierarchy"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_class("__ui-editor-view_hierarchy__");
        element.layout().width(FULL).height(FULL);
        element.set_focusable(true);
        element.add_child(&self.scroller);
        element.on_capture(EventKind::MouseDown, method(element, Self::on_mouse_down));
        for kind in [EventKind::ValidateCommand, EventKind::ExecuteCommand] {
            element.on(kind, method(element, Self::on_command));
        }
        let Some(tree) = self.tree() else {
            return;
        };
        let own = element.downgrade();
        tree.on_select(move |nodes| {
            let own = own.upgrade();
            let own = own.as_ref().and_then(UIElement::widget::<Self>);
            let listener = own.and_then(|own| own.on_select.borrow().clone());
            if let Some(listener) = listener {
                let nodes: Vec<_> = nodes.iter().map(|node| node.element.clone()).collect();
                listener(&nodes);
            }
        });
        let (check, run) = (element.downgrade(), element.downgrade());
        tree.set_reorder(
            move |drop| {
                let own = check.upgrade();
                let own = own.as_ref().and_then(UIElement::widget::<Self>);
                let mut dragged = drop.dragged.iter();
                own.is_some_and(|own| {
                    dragged.all(|node| own.dropped(&node.element, drop).is_some())
                })
            },
            move |drop| {
                let own = run.upgrade();
                if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    own.move_to(drop);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::fixture::tools;
    use super::*;
    use crate::gui::ui::elements::fixture::of;
    use crate::gui::ui::widget::UI;
    use crate::math::Size;

    type Log = Rc<RefCell<Vec<(String, EditAction)>>>;

    struct Fixture {
        client: crate::client::Client,
        element: UIElement,
        root: UIElement,
        log: Log,
    }

    impl Fixture {
        /// `a` with `a1` and `a2` in it, `b`, and `tabs` with the tabs `one` and `two`.
        fn new() -> Self {
            let (client, tools) = tools();
            let xml = r#"<ui><root id="root">
                <element id="a"><element id="a1"/><element id="a2"/></element>
                <button id="b"/>
                <tab-view id="tabs"><tab id="one"><tab-content id="first"/></tab><tab id="two"/></tab-view>
            </root></ui>"#;
            let root = tools.load_xml(xml).unwrap().root;
            let element = tools.kit.element(Hierarchy::new(&tools));
            let own = of::<Hierarchy>(&element);
            let log = Log::default();
            let heard = Rc::clone(&log);
            own.on_record(move |name, action| heard.borrow_mut().push((name.to_owned(), action)));
            own.load(Some(&root));
            Self {
                client,
                element,
                root,
                log,
            }
        }

        fn own(&self) -> &Hierarchy {
            of(&self.element)
        }

        fn at(&self, id: &str) -> UIElement {
            if id == "root" {
                return self.root.clone();
            }
            self.root.find(id).unwrap_or_else(|| panic!("no {id}"))
        }

        fn select(&self, ids: &[&str]) {
            let nodes = ids.iter().map(|id| self.node(id));
            self.own().tree().unwrap().set_selected(nodes, true);
        }

        fn node(&self, id: &str) -> ElementNode {
            ElementNode::root(&self.root).with(self.at(id))
        }

        /// The ids of what is in an element, or of the tabs of a view.
        fn ids(&self, id: &str) -> Vec<String> {
            let element = self.at(id);
            let mut children = match element.widget::<TabView>() {
                Some(view) => view.tabs(),
                None => element.children(),
            };
            children.sort_by_key(UIElement::sibling_index);
            children
                .iter()
                .map(|child| child.id().to_string())
                .collect()
        }

        fn drop(&self, ids: &[&str], mode: DropMode, target: &str) -> bool {
            let drop = Reorder {
                dragged: ids.iter().map(|id| self.node(id)).collect(),
                target: self.node(target),
                mode,
            };
            let mut dragged = drop.dragged.iter();
            let can = dragged.all(|node| self.own().dropped(&node.element, &drop).is_some());
            if can {
                self.own().move_to(&drop);
            }
            can
        }

        /// Undoes the last change, does it again, and leaves it undone.
        fn check_undo(&self, state: impl Fn() -> Vec<Vec<String>>, before: Vec<Vec<String>>) {
            let (_, action) = self.log.borrow_mut().pop().unwrap();
            let after = state();
            for _ in 0..2 {
                assert!(action.undo());
                assert_eq!(state(), before);
                assert!(action.execute());
                assert_eq!(state(), after);
            }
            assert!(action.undo());
        }
    }

    #[test]
    fn the_tree_is_the_elements() {
        let test = Fixture::new();
        let root = ElementNode::root(&test.root);
        assert_eq!(root.parent(), None);
        let a = test.node("a");
        assert_eq!((a.parent(), a.depth()), (Some(root.clone()), 1));
        assert_eq!(a.children(), [test.node("a1"), test.node("a2")]);
        let names: Vec<_> = root
            .children()
            .iter()
            .map(|node| name_of(node.key()))
            .collect();
        assert_eq!(names, ["element#a", "button#b", "tab-view#tabs"]);
        let ui = test
            .client
            .run(UI::new(test.root.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(100, 100));
        test.at("b").layout().display(taffy::Display::None);
        ui.settle();
        assert_eq!(
            shown_name(&test.at("b")).0[0].style.strikethrough,
            Some(true)
        );
    }

    #[test]
    fn a_row_that_is_dragged_takes_its_element_along() {
        let test = Fixture::new();
        let state = || vec![test.ids("root"), test.ids("a")];
        let before = state();
        assert!(test.drop(&["b"], DropMode::Before, "a"));
        assert_eq!(test.ids("root"), ["b", "a", "tabs"]);
        assert!(test.drop(&["b"], DropMode::After, "a"));
        assert_eq!(state(), before);
        test.log.borrow_mut().pop();
        assert!(test.log.borrow_mut().pop().unwrap().1.undo());
        assert!(test.drop(&["b"], DropMode::After, "tabs"));
        test.check_undo(state, before.clone());
        assert!(test.drop(&["a1", "a2"], DropMode::After, "a"));
        assert_eq!(state(), [vec!["a", "a1", "a2", "b", "tabs"], vec![]]);
        test.check_undo(state, before.clone());
        assert!(test.drop(&["b"], DropMode::Into, "a1"));
        assert_eq!(test.ids("a1"), ["b"]);

        for (dragged, mode, target) in [
            ("a", DropMode::Into, "a1"),
            ("a", DropMode::Into, "a"),
            ("root", DropMode::Into, "a"),
            ("b", DropMode::After, "root"),
            ("b", DropMode::Into, "tabs"),
            ("b", DropMode::Before, "two"),
            ("one", DropMode::Into, "a"),
            ("one", DropMode::After, "a"),
        ] {
            assert!(
                !test.drop(&[dragged], mode, target),
                "{dragged} {mode:?} {target}"
            );
        }
    }

    #[test]
    fn a_tab_has_its_page_wherever_it_goes() {
        let test = Fixture::new();
        let tabs = test.at("tabs");
        let view = of::<TabView>(&tabs);
        let (one, page) = (test.at("one"), test.at("first"));
        assert_eq!(view.selected(), Some(one.clone()));
        let state = || vec![test.ids("tabs")];
        assert!(test.drop(&["one"], DropMode::After, "two"));
        assert_eq!(test.ids("tabs"), ["two", "one"]);
        assert_eq!(view.content_of(&one), Some(page.clone()));
        test.check_undo(state, vec![vec!["one".into(), "two".into()]]);

        test.select(&["one"]);
        assert!(test.own().remove_selected());
        assert_eq!(test.ids("tabs"), ["two"]);
        test.check_undo(state, vec![vec!["one".into(), "two".into()]]);
        assert_eq!(view.selected(), Some(one));
        let (_, action) = {
            test.own().tree().unwrap().set_selected([], false);
            assert!(test.own().add("button"));
            test.log.borrow_mut().pop().unwrap()
        };
        assert!(action.undo());
        // A new one has a page as well.
        test.select(&["tabs"]);
        assert!(!test.own().add("button") && test.own().add("tab"));
        let new = view.tabs().pop().unwrap();
        assert!(view.content_of(&new).is_some());
    }

    #[test]
    fn nothing_is_lost_where_it_cannot_go() {
        let test = Fixture::new();
        let kit = &test.own().tools.kit;
        // A view in the page of a tab: that tab cannot go in there.
        let inner = kit.element(TabView::new(kit));
        inner.set_id("inner");
        test.at("first").add_child(&inner);
        assert!(!test.drop(&["one"], DropMode::Into, "inner"));
        assert!(test.drop(&["two"], DropMode::Into, "inner"));
        assert_eq!(
            (test.ids("tabs"), test.ids("inner")),
            (vec!["one".into()], vec!["two".into()])
        );

        // As deep as elements can be.
        let mut deepest = test.at("a1");
        loop {
            let next = kit.element(Plain);
            if !deepest.add_child(&next) {
                break;
            }
            deepest = next;
        }
        deepest.set_id("deepest");
        test.log.borrow_mut().clear();
        test.drop(&["b"], DropMode::Into, "deepest");
        assert_eq!(test.ids("root"), ["a", "b", "tabs"], "it is where it was");
        assert!(test.log.borrow().is_empty());
        test.select(&["deepest"]);
        assert!(!test.own().add("button"));
    }

    #[test]
    fn what_is_selected_can_be_removed_and_copied() {
        let test = Fixture::new();
        let state = || vec![test.ids("root"), test.ids("a")];
        let before = state();
        for ids in [&["root"][..], &["a", "a1"], &[]] {
            test.select(ids);
            assert!(!test.own().remove_selected(), "{ids:?}");
            assert!(!test.own().copy_selected());
        }
        assert!(!test.own().paste(), "there is nothing in the clipboard");
        test.select(&["b", "a"]);
        assert!(test.own().copy_selected());
        assert!(!test.own().paste(), "into which of them?");
        assert!(test.own().remove_selected());
        assert_eq!(
            (test.ids("root"), test.own().selected()),
            (vec!["tabs".to_owned()], vec![])
        );
        test.log.borrow().last().unwrap().1.undo();
        assert_eq!(state(), before);

        test.select(&["a1"]);
        assert_eq!(test.own().selected_one(), Some(test.at("a1")));
        assert!(test.own().paste());
        assert_eq!(test.ids("a1"), ["a", "b"], "in the order they were in");
        let copy = &test.at("a1").children()[0];
        assert_eq!(copy.children().len(), 2);
        assert_ne!(*copy, test.at("a"));
        assert_eq!(test.log.borrow().last().unwrap().0, PASTE);
    }

    #[test]
    fn an_element_is_found_in_the_tree() {
        let test = Fixture::new();
        let heard: Rc<RefCell<Vec<UIElement>>> = Rc::default();
        let log = Rc::clone(&heard);
        test.own().on_select(move |elements| {
            log.replace(elements.to_vec());
        });
        let a2 = test.at("a2");
        assert!(test.own().focus(&a2));
        assert_eq!(
            (heard.take(), test.own().selected_one()),
            (vec![a2.clone()], Some(a2))
        );
        let tree = test.own().tree().unwrap();
        assert!(tree.is_expanded(&test.node("a")));
        let other = Fixture::new();
        assert!(!test.own().focus(&other.root));
        test.own().load(None);
        assert!(test.own().menu().is_none() && !test.own().add("button"));
        assert!(test.own().selected().is_empty());
    }

    #[test]
    fn the_menu_has_what_can_be_done_with_what_is_selected() {
        let test = Fixture::new();
        let entries = |test: &Fixture| {
            let menu = test.own().menu().unwrap().build();
            let children = menu.children();
            (children.len(), children[0].children().len())
        };
        let all = test.own().tools.elements.borrow().names().count();
        assert_eq!(entries(&test), (1, all - 1), "no tab without a view");
        test.select(&["tabs"]);
        assert_eq!(entries(&test), (3, 1));
        test.own().copy_selected();
        assert_eq!(entries(&test).0, 4);
        test.select(&["a", "b"]);
        let menu = test.own().menu().unwrap().build();
        assert_eq!(menu.children().len(), 2);
    }
}
