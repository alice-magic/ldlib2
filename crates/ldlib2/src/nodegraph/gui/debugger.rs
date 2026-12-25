//! `gui/ui/debugger/` — a panel that shows what is in a UI while that goes on running.
//!
//! It has nothing to do with graphs, and is here because this package is what it was ported with. All
//! it uses is [`gui::ui`](crate::gui::ui) and the [`DrawItem`]s of the canvas.
//!
//! # What survives without a running game
//!
//! Nearly everything, for a UI is a value that can be asked: the tree, by [`ElementNode`], what is set
//! on an element, as the [`IConfigurable`](crate::configurator::core::IConfigurable) it is, what comes
//! of that, by its [`StyleBag`](crate::gui::ui::style::engine::StyleBag), the box the solver gave it, a
//! stylesheet for it alone, and which one is under the pointer.
//!
//! What it draws over the UI it inspects is an [`Overlay`], a value too. It belongs into the frame of
//! *that* UI, so whoever draws that calls [`Overlay::paint`] afterwards, and hands presses on it to
//! [`UiDebugger::pick`] first.
//!
//! # `UIDebuggerWindow`
//!
//! Is a window of the operating system, which this crate has none of. What is left of its 20 KB is what
//! it decides and not what it is: the keys, [`UiDebugger::shortcut`]; looking at another UI,
//! [`UiDebugger::set_target`]; giving up when that is gone, [`UiDebugger::is_target_there`]; and where
//! it was last, [`DebuggerWindowState`], which whoever has windows and files saves. Which UIs there are
//! to choose from only the host knows, and so the buttons for that are its own.
//!
//! # Deviations
//!
//! - All elements are in the tree, also the parts of others. Java has a flag for those an editor should
//!   not see, and the only one to set it is this panel, which is left out here as well.
//! - It lets go of the UI when it is taken out of one, for it may be in the one it inspects, and they
//!   would hold each other for ever.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::{Mat4, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use taffy::{AlignItems, FlexDirection, JustifyContent, Position};

use super::area::Area;
use super::draw::{DrawItem, paint};
use crate::gui::texture::Icons;
use crate::gui::ui::elements::code::Language;
use crate::gui::ui::elements::container::{SplitView, Tab, TabView};
use crate::gui::ui::elements::controls::Toggle;
use crate::gui::ui::elements::inspector::Inspector;
use crate::gui::ui::elements::keywords::{Axis, Horizontal, Vertical};
use crate::gui::ui::elements::scroll::ScrollerView;
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::text_area::TextArea;
use crate::gui::ui::elements::tree_list::TreeList;
use crate::gui::ui::elements::{Bindable, Toolkit};
use crate::gui::ui::rendering::GuiContext;
use crate::gui::ui::style::engine::Stylesheet;
use crate::gui::ui::style::properties::{PropertyId, PropertyRegistry as P};
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::util::{BorderResize, ITreeNode, ResizeHandle, WindowDragHelper};
use crate::gui::ui::widget::{EventKind, ModularUI, Plain, UIElement, WeakUIElement, Widget};

const FULL: Length = Length::Percent(100.0);
/// How large it is while it floats, and the least it is made.
const FLOATING_SIZE: Vec2 = Vec2::splat(200.0);
const LEAST_SIZE: Vec2 = Vec2::splat(40.0);
const RESIZE_BORDER: f32 = 4.0;
/// `setName("DEBUG_LOCAL")` — what tells its stylesheet from others.
const SHEET_NAME: &str = "DEBUG_LOCAL";

/// The boxes of the element that is pointed out: `T_ORANGE` for the margin, and three without a name.
const MARGIN_COLOR: i32 = 0x88FF_8800_u32 as i32;
const BORDER_COLOR: i32 = 0x80FF_0000_u32 as i32;
const PADDING_COLOR: i32 = 0x8000_FF00_u32 as i32;
const CONTENT_COLOR: i32 = 0x8000_00FF_u32 as i32;
/// The lines through the pointer, and what is written next to it: `YELLOW`.
const CROSS_COLOR: i32 = 0xFFFF_0000_u32 as i32;
const POSITION_COLOR: i32 = 0xFFFF_FF33_u32 as i32;
/// `getDebugInfo`, its two lines.
const INFO_COLORS: [i32; 2] = [0xFFFF_00FF_u32 as i32, 0xFF00_FFFF_u32 as i32];
const FONT_SIZE: f32 = 9.0;
const INFO_LINE: f32 = 10.0;

/// `GLFW_KEY_F1`, `F3` and `F4`.
const KEY_FOCUS: i32 = 290;
const KEY_CLOSE: i32 = 292;
const KEY_SHAPES: i32 = 293;

/// `UITreeNode` — an element in the tree.
#[derive(Clone, PartialEq)]
pub struct ElementNode {
    element: UIElement,
    /// `dimension`. One that is moved to another depth has another row there.
    depth: usize,
}

impl ElementNode {
    /// `new UITreeNode(root)`.
    pub fn new(root: UIElement) -> Self {
        Self {
            element: root,
            depth: 0,
        }
    }

    /// What its row says: the element's name, and its id if it has one.
    fn name(&self) -> String {
        match &*self.element.id() {
            "" => self.element.element_name().to_string(),
            id => format!("{} #{id}", self.element.element_name()),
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
        Some(Self {
            depth: self.depth.checked_sub(1)?,
            element: self.element.parent()?,
        })
    }

    /// `getEditorVisibleChildren`.
    fn children(&self) -> Vec<Self> {
        let children = self.element.children().into_iter();
        let others = children.filter(|child| child.widget::<UiDebugger>().is_none());
        let node = |element| Self {
            element,
            depth: self.depth + 1,
        };
        others.map(node).collect()
    }
}

type Tree = TreeList<ElementNode>;

/// `LayoutPanel` — a box with a number at each of its sides, and room for another in the middle.
struct SidePanel {
    element: UIElement,
    /// Top, right, bottom and left.
    sides: [UIElement; 4],
    center: UIElement,
}

fn small_label(kit: &Toolkit) -> UIElement {
    let label = kit.element(TextElement::label(kit));
    let style = label.style();
    style.set(P::ADAPTIVE_WIDTH, true);
    style.set(P::FONT_SIZE, 4.5);
    style.set(P::HORIZONTAL_ALIGN, Horizontal::Center);
    style.set(P::VERTICAL_ALIGN, Vertical::Center);
    label.layout().height(10.0).min_width(10.0);
    label
}

fn set_text(label: &UIElement, text: String) {
    if let Some(label) = label.widget::<TextElement>() {
        label.set_value(Text::literal(text), true);
    }
}

impl SidePanel {
    fn new(kit: &Toolkit, name: &str, color: &str) -> Self {
        let element = kit.element(Plain);
        element.layout().width(FULL).flex(Some(1.0));
        element.layout().align_items(Some(AlignItems::Center));
        let look = Texture::parse(&format!("sdf({color}, 4)"));
        element.style().set_background(look.unwrap_or_default());
        element.style().set_tooltips(vec![name.to_owned()]);
        let sides = [(); 4].map(|()| small_label(kit));
        let center = kit.element(Plain);
        center.layout().flex(Some(1.0)).height(FULL);
        let middle = kit.element(Plain);
        let layout = middle.layout();
        layout.flex_direction(FlexDirection::Row).width(FULL);
        layout.align_items(Some(AlignItems::Center));
        layout.flex(Some(1.0));
        let [top, right, bottom, left] = &sides;
        for part in [left, &center, right] {
            middle.add_child(part);
        }
        for part in [top, &middle, bottom] {
            element.add_child(part);
        }
        Self {
            element,
            sides,
            center,
        }
    }

    /// `setValue`.
    fn show(&self, rect: Option<taffy::Rect<f32>>) {
        let values = rect.map(|rect| [rect.top, rect.right, rect.bottom, rect.left]);
        for (index, label) in self.sides.iter().enumerate() {
            let text = values.map_or("-".to_owned(), |values| format!("{:.1}", values[index]));
            set_text(label, text);
        }
    }
}

/// What a key does that the panel has a use for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    /// It was one of its own, and is done.
    Done,
    /// `onCloseRequested` — take the debugger away.
    Close,
}

/// `UIDebugger`. Inspects a UI, its own or another.
pub struct UiDebugger {
    kit: Toolkit,
    own: RefCell<WeakUIElement>,
    /// The root of `modularUI`.
    target: RefCell<WeakUIElement>,
    /// `titleBar`, for a host to put its own buttons into.
    pub title_bar: UIElement,
    /// The toggle for [`Self::set_focus_mode`].
    pub focus_toggle: UIElement,
    /// The toggle for [`Self::set_shapes_shown`].
    pub shape_toggle: UIElement,
    /// `hierarchy.treeList`, a [`TreeList`] of [`ElementNode`]s.
    pub tree: UIElement,
    /// `inspector`, an [`Inspector`].
    pub inspector: UIElement,
    /// `tabView`, a [`TabView`].
    pub tabs: UIElement,
    /// `computedView`, a [`ScrollerView`].
    pub computed: UIElement,
    /// `codeEditor`, a [`TextArea`].
    pub sheet: UIElement,
    /// `margin`, `border` and `padding`, one in the other.
    boxes: [SidePanel; 3],
    /// `content`.
    size: UIElement,
    /// What is in `computed`.
    lines: RefCell<Vec<(PropertyId, UIElement)>>,
    is_floating: Cell<bool>,
}

fn toggle(kit: &Toolkit, icon: &str, tooltips: &[&str], is_on: bool) -> UIElement {
    let element = kit.element(Toggle::new(kit));
    if let Some(toggle) = element.widget::<Toggle>() {
        toggle.show_text(false).set_value(is_on, false);
        // The same picture, and a paler one for off.
        let mark = Icons::get(icon).unwrap_or_default();
        let unmark = Texture {
            color: Some(0xFF66_6666_u32 as i32),
            ..mark.clone()
        };
        element.style().set(P::MARK_BACKGROUND, mark);
        element.style().set(P::UNMARK_BACKGROUND, unmark);
    }
    element.layout().width(14.0).height(14.0);
    let tooltips = tooltips.iter().map(|line| (*line).to_owned());
    element.style().set_tooltips(tooltips.collect());
    element
}

impl UiDebugger {
    /// `new UIDebugger(modularUI)`, or with `None` one that has nothing to show yet.
    pub fn new(kit: &Toolkit, target: Option<&ModularUI>) -> Self {
        let make_row = {
            let kit = kit.clone();
            move |node: &ElementNode| kit.icon_row(None, Text::literal(node.name()))
        };
        let sheet = kit.element(TextArea::code_editor(kit));
        if let Some(sheet) = sheet.widget::<TextArea>() {
            sheet.set_language(Language::LSS);
        }
        let boxes = [
            ("margin", "#80646669"),
            ("border", "#8000ff00"),
            ("padding", "#800000ff"),
        ];
        Self {
            kit: kit.clone(),
            own: RefCell::default(),
            target: RefCell::new(target.map(|ui| ui.root().downgrade()).unwrap_or_default()),
            title_bar: kit.element(Plain),
            focus_toggle: toggle(
                kit,
                "page_fit",
                &["debugger.focus_mode.0", "debugger.focus_mode.1"],
                false,
            ),
            shape_toggle: toggle(kit, "information", &["debugger.ui_shaping.0"], true),
            tree: kit.element(Tree::new(kit, make_row)),
            inspector: kit.element(Inspector::new(kit)),
            tabs: kit.element(TabView::new(kit)),
            computed: kit.element(ScrollerView::new(kit)),
            sheet,
            boxes: boxes.map(|(name, color)| SidePanel::new(kit, name, color)),
            size: small_label(kit),
            lines: RefCell::default(),
            is_floating: Cell::new(true),
        }
    }

    // ---- what it looks at ----

    /// The UI it inspects, while there is one.
    pub fn target(&self) -> Option<ModularUI> {
        self.target.borrow().upgrade()?.ui()
    }

    /// `isTargetShown` — false once what it inspects was closed.
    pub fn is_target_there(&self) -> bool {
        self.target().is_some()
    }

    /// `setTarget` — inspects another UI, or none.
    pub fn set_target(&self, target: Option<&ModularUI>) {
        let root = target.map(|ui| ui.root().downgrade());
        self.target.replace(root.unwrap_or_default());
        self.load();
    }

    /// `hierarchy.loadUI`.
    fn load(&self) {
        if let Some(tree) = self.tree.widget::<Tree>() {
            tree.set_root(self.target.borrow().upgrade().map(ElementNode::new));
        }
        self.show(None);
    }

    /// `getSelectedOne`.
    pub fn selected(&self) -> Option<UIElement> {
        let selected = self.tree.widget::<Tree>()?.selected();
        match &selected[..] {
            [node] => Some(node.element.clone()),
            _ => None,
        }
    }

    /// `focusElement` — selects an element, and unfolds the way to it. False when it is not in the
    /// tree.
    pub fn select(&self, element: &UIElement) -> bool {
        let Some(tree) = self.tree.widget::<Tree>() else {
            return false;
        };
        let mut path = element.path().into_iter();
        let is_there = path.next() == tree.root().map(|root| root.element);
        let is_own = element
            .ancestors()
            .any(|above| above.widget::<Self>().is_some());
        if !is_there || is_own {
            return false;
        }
        let node = ElementNode {
            element: element.clone(),
            depth: path.count(),
        };
        tree.expand_along_path(&node);
        tree.set_selected([node], true);
        true
    }

    /// `onNodeSelected`.
    fn show(&self, element: Option<UIElement>) {
        if let Some(inspector) = self.inspector.widget::<Inspector>() {
            match &element {
                Some(element) => {
                    inspector.inspect(Rc::new(element.clone()));
                }
                None => inspector.clear(),
            }
        }
        self.load_computed(element.as_ref());
        self.load_sheet(element.as_ref());
        self.follow();
    }

    /// `loadComputedView` — a line for every property the element has a value for.
    fn load_computed(&self, element: Option<&UIElement>) {
        let Some(view) = self.computed.widget::<ScrollerView>() else {
            return;
        };
        view.container.clear_children();
        let Some(element) = element else {
            self.lines.take();
            return;
        };
        let own = element.as_widget().style_groups().iter();
        let own = own.flat_map(|(_, properties)| properties.iter().copied());
        let (basic, layout) = (element.style(), element.layout());
        let basic = basic.properties().map(|(id, _)| id);
        let ids = own
            .chain(basic)
            .chain(layout.properties().map(|(id, _)| id));
        let lines = ids.map(|id| {
            let line = self.kit.element(TextElement::label(&self.kit));
            line.style().set(P::ADAPTIVE_WIDTH, true);
            view.container.add_child(&line);
            (id, line)
        });
        self.lines.replace(lines.collect());
    }

    /// `loadLocalLSS` — the stylesheet that was written for it in here, if one was.
    fn load_sheet(&self, element: Option<&UIElement>) {
        let Some(sheet) = self.sheet.widget::<TextArea>() else {
            return;
        };
        let own = element.and_then(debug_sheet);
        let raw = own.and_then(|own| own.raw_lss().map(str::to_owned));
        let raw = raw.unwrap_or_default();
        sheet.set_value(raw.split('\n').map(str::to_owned).collect(), false);
        self.sheet.set_active(element.is_some());
    }

    /// What was typed is the stylesheet of the element that is selected.
    fn apply_sheet(&self, lines: &[String]) {
        let Some(element) = self.selected() else {
            return;
        };
        if let Some(before) = debug_sheet(&element) {
            element.remove_local_stylesheet(&before);
        }
        let sheet = Stylesheet::parse(&self.kit.properties, &lines.join("\n"));
        sheet.set_name(SHEET_NAME);
        element.add_local_stylesheet(sheet);
    }

    /// `screenTick` — the numbers, as they are now.
    fn follow(&self) {
        let element = self.selected();
        let layout = element.as_ref().map(UIElement::computed_layout);
        let sides = layout.map(|layout| [layout.margin, layout.border, layout.padding]);
        for (index, panel) in self.boxes.iter().enumerate() {
            panel.show(sides.map(|sides| sides[index]));
        }
        let size = layout.map(|layout| layout.size);
        let size = size.map(|size| format!("{:.1} X {:.1}", size.width, size.height));
        set_text(&self.size, size.unwrap_or_else(|| "- X -".to_owned()));
        let Some(element) = element else {
            return;
        };
        let bag = element.style_bag();
        for (id, line) in self.lines.borrow().iter() {
            let name = bag
                .registry()
                .get(*id)
                .map_or("", |property| property.name());
            let value = bag.computed(*id).map(|value| match value.to_json() {
                Value::String(text) => text,
                value => value.to_string(),
            });
            let value = value.unwrap_or_else(|| "null".to_owned());
            set_text(line, format!("{name}: {value}"));
        }
    }

    // ---- pointing something out ----

    fn is_on(toggle: &UIElement) -> bool {
        toggle.widget::<Toggle>().is_some_and(Bindable::value)
    }

    fn turn(toggle: &UIElement, is_on: bool) {
        if let Some(toggle) = toggle.widget::<Toggle>() {
            toggle.set_value(is_on, true);
        }
    }

    /// `isFocusMode` — whether a press on the UI selects what is there, and does nothing else.
    pub fn is_focus_mode(&self) -> bool {
        Self::is_on(&self.focus_toggle)
    }

    /// `setFocusMode`.
    pub fn set_focus_mode(&self, is_on: bool) {
        Self::turn(&self.focus_toggle, is_on);
    }

    /// `isRenderUIShaping` — whether the element whose row is under the pointer is pointed out in the
    /// UI.
    pub fn are_shapes_shown(&self) -> bool {
        Self::is_on(&self.shape_toggle)
    }

    /// `setRenderUIShaping`.
    pub fn set_shapes_shown(&self, is_on: bool) {
        Self::turn(&self.shape_toggle, is_on);
    }

    /// `handleShortcut` — F1 and F4 for the two toggles, and F3. Ask before anything else has the key.
    pub fn shortcut(&self, key: i32) -> Option<Shortcut> {
        match key {
            KEY_FOCUS => self.set_focus_mode(!self.is_focus_mode()),
            KEY_SHAPES => self.set_shapes_shown(!self.are_shapes_shown()),
            KEY_CLOSE => return Some(Shortcut::Close),
            _ => return None,
        }
        Some(Shortcut::Done)
    }

    /// What of the UI is under the pointer, and is not this.
    fn hovered(&self) -> Option<UIElement> {
        let hovered = self.target()?.hovered()?;
        let own = self.own.borrow().upgrade();
        let is_own = own.is_some_and(|own| own.is_ancestor_of(&hovered));
        (!is_own).then_some(hovered)
    }

    /// `pickHovered` — the button went down on the UI. True in focus mode, and then nobody else may
    /// have it, for picking a button must not press it, and neither must a press where there is nothing
    /// to pick.
    pub fn pick(&self) -> bool {
        let picks = self.is_focus_mode();
        if let Some(hovered) = self.hovered().filter(|_| picks) {
            self.select(&hovered);
        }
        picks
    }

    /// `getShapingElement` — the element to point out: what is under the pointer, or whose row is.
    pub fn pointed_out(&self) -> Option<UIElement> {
        if self.is_focus_mode() {
            return self.hovered();
        }
        let row = self.tree.widget::<Tree>()?.hovered();
        row.filter(|_| self.are_shapes_shown())
            .map(|node| node.element)
    }

    /// `renderHostOverlay` — what to draw over the UI it inspects. `None` when nothing is pointed out.
    pub fn overlay(&self) -> Option<Overlay> {
        let (ui, element) = (self.target()?, self.pointed_out()?);
        Some(Overlay::new(&ui, &element, self.is_focus_mode()))
    }

    // ---- where it is ----

    /// `isFloating` — whether it lies over a UI, and is moved by its title and resized by its edges, or
    /// fills what it is in.
    pub fn is_floating(&self) -> bool {
        self.is_floating.get()
    }

    /// `setFloating`.
    pub fn set_floating(&self, is_floating: bool) {
        self.is_floating.set(is_floating);
        let Some(own) = self.own.borrow().upgrade() else {
            return;
        };
        let layout = own.layout();
        if is_floating {
            layout.position_type(Position::Absolute);
            layout.width(FLOATING_SIZE.x).height(FLOATING_SIZE.y);
        } else {
            layout.position_type(Position::Relative);
            layout.left(Length::Auto).top(Length::Auto);
            layout.width(FULL).height(FULL);
        }
    }

    fn build_title(&self) {
        let layout = self.title_bar.layout();
        layout.flex_direction(FlexDirection::Row);
        layout.align_items(Some(AlignItems::Center));
        layout.padding_all(4.0).gap_all(2.0);
        self.title_bar.add_class("__editor_top__");
        let title = self.kit.text_row("Debugger");
        title.layout().flex(Some(1.0)).height(14.0);
        for part in [&title, &self.focus_toggle, &self.shape_toggle] {
            self.title_bar.add_child(part);
        }
    }

    /// The numbers above, and below them what can be set.
    fn build_inline(&self) -> UIElement {
        let [margin, border, padding] = &self.boxes;
        let content = self.kit.element(Plain);
        let layout = content.layout();
        layout.width(FULL).height(FULL);
        layout.align_items(Some(AlignItems::Center));
        layout.justify_content(Some(JustifyContent::Center));
        content.style().set_background(Texture::fill(0x6666_6666));
        content.style().set_tooltips(vec!["size".to_owned()]);
        content.add_child(&self.size);
        padding.center.add_child(&content);
        border.center.add_child(&padding.element);
        margin.center.add_child(&border.element);
        margin.element.layout().height(FULL);
        self.inspector.layout().width(FULL).height(FULL);

        let split = self.kit.element(SplitView::new(&self.kit, Axis::Vertical));
        split.layout().width(FULL).height(FULL);
        if let Some(view) = split.widget::<SplitView>() {
            view.set_first(&margin.element).set_second(&self.inspector);
            view.set_percentage(30.0);
            view.first.layout().min_height(68.0);
        }
        split
    }

    fn build_tabs(&self) {
        self.tabs.layout().width(FULL).height(FULL);
        let pages = [
            ("inline", self.build_inline()),
            ("computed", self.computed.clone()),
            ("local lss", self.sheet.clone()),
        ];
        let Some(tabs) = self.tabs.widget::<TabView>() else {
            return;
        };
        for (name, page) in pages {
            page.layout().width(FULL).height(FULL);
            let tab = self.kit.element(Tab::new(&self.kit));
            if let Some(tab) = tab.widget::<Tab>() {
                tab.set_text(name);
            }
            tabs.add_tab(&tab, &page, None);
        }
    }

    fn listen(&self, element: &UIElement) {
        let own = element.downgrade();
        let with = move |run: &dyn Fn(&Self)| {
            let own = own.upgrade();
            if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                run(own);
            }
        };
        if let Some(tree) = self.tree.widget::<Tree>() {
            let with = with.clone();
            tree.on_select(move |_| with(&|own| own.show(own.selected())));
        }
        if let Some(sheet) = self.sheet.widget::<TextArea>() {
            let with = with.clone();
            sheet.on_change(move |lines| with(&|own| own.apply_sheet(lines)));
        }
        let ticks = with.clone();
        element.on(EventKind::Tick, move |_| ticks(&Self::follow));
        let gone = with.clone();
        element.on(EventKind::Removed, move |_| {
            gone(&|own| {
                if let Some(tree) = own.tree.widget::<Tree>() {
                    tree.set_root(None);
                }
            });
        });
        element.on(EventKind::Added, move |_| with(&Self::load));

        let own = element.downgrade();
        let floats = move || {
            let own = own.upgrade();
            let own = own.as_ref().and_then(UIElement::widget::<Self>);
            own.is_some_and(Self::is_floating)
        };
        let can_move = floats.clone();
        WindowDragHelper::set_drag_move(&self.title_bar, element, move |_| can_move(), |_| {});
        let limits = BorderResize {
            border: RESIZE_BORDER,
            min_size: LEAST_SIZE,
            max_size: Vec2::INFINITY,
            handles: ResizeHandle::ALL.to_vec(),
        };
        WindowDragHelper::set_border_resize(
            element,
            element,
            limits,
            move |_| floats(),
            |_, _| true,
            |_| {},
        );
    }
}

/// The stylesheet an element was given in here.
fn debug_sheet(element: &UIElement) -> Option<Stylesheet> {
    let sheets = element.local_stylesheets().into_iter();
    let mut own = sheets.filter(|sheet| sheet.name() == SHEET_NAME);
    own.next()
}

impl Widget for UiDebugger {
    fn element_name(&self) -> &str {
        "ui-debugger"
    }

    fn init(&self, element: &UIElement) {
        self.own.replace(element.downgrade());
        self.set_floating(true);
        self.build_title();
        self.build_tabs();
        let hierarchy = self.kit.element(ScrollerView::new(&self.kit));
        hierarchy.layout().width(FULL).height(FULL);
        if let Some(view) = hierarchy.widget::<ScrollerView>() {
            view.container.add_child(&self.tree);
        }
        let split = self
            .kit
            .element(SplitView::new(&self.kit, Axis::Horizontal));
        split.layout().width(FULL).flex(Some(1.0));
        split
            .style()
            .set_background(Texture::parse("sdf(#dd2c2c34, 4 4 0 0)").unwrap_or_default());
        if let Some(view) = split.widget::<SplitView>() {
            view.set_first(&hierarchy).set_second(&self.tabs);
            view.set_percentage(35.0);
        }
        element.add_child(&self.title_bar);
        element.add_child(&split);
        self.listen(element);
        self.load();
    }
}

/// `renderHostOverlay` and `renderUISpacing` — an element, pointed out in the UI it is in.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    /// `getLocalToWorldPose` — what the boxes are transformed by. The rest is not.
    pub pose: Mat4,
    /// Margin, border, padding and content.
    pub boxes: [DrawItem; 4],
    /// Where the pointer is, in focus mode, and what the element is.
    pub marks: Vec<DrawItem>,
}

impl Overlay {
    fn new(ui: &ModularUI, element: &UIElement, has_cross: bool) -> Self {
        let fill = |area, color| DrawItem::Fill { area, color };
        let mut marks = Vec::new();
        if has_cross {
            let (at, screen) = (ui.pointer(), ui.screen());
            let across = Area::new(
                Vec2::new(0.0, at.y - 1.0),
                Vec2::new(screen.width as f32, 1.0),
            );
            let down = Area::new(
                Vec2::new(at.x - 1.0, 0.0),
                Vec2::new(1.0, screen.height as f32),
            );
            marks.extend([across, down].map(|area| fill(area, CROSS_COLOR)));
            marks.push(DrawItem::Text {
                text: format!("pos({}, {})", at.x as i32, at.y as i32),
                position: Vec2::new(at.x, (at.y - INFO_LINE).max(0.0)),
                size: FONT_SIZE,
                color: POSITION_COLOR,
                has_shadow: true,
            });
        }
        let lines = debug_info(element).into_iter().zip(INFO_COLORS);
        marks.extend(
            lines
                .enumerate()
                .map(|(row, (text, color))| DrawItem::Text {
                    text,
                    position: Vec2::new(0.0, row as f32 * INFO_LINE),
                    size: FONT_SIZE,
                    color,
                    has_shadow: true,
                }),
        );
        Self {
            pose: element.local_to_world(),
            boxes: Self::boxes_of(element),
            marks,
        }
    }

    /// Margin, border, padding and content.
    fn boxes_of(element: &UIElement) -> [DrawItem; 4] {
        let layout = element.computed_layout();
        let own = Area::new(element.position(), element.size());
        let grown = |area: Area, by: taffy::Rect<f32>, sign: f32| Area {
            min: area.min - Vec2::new(by.left, by.top) * sign,
            max: area.max + Vec2::new(by.right, by.bottom) * sign,
        };
        let padding = grown(own, layout.border, -1.0);
        let fill = |area, color| DrawItem::Fill { area, color };
        [
            fill(grown(own, layout.margin, 1.0), MARGIN_COLOR),
            fill(own, BORDER_COLOR),
            fill(padding, PADDING_COLOR),
            fill(grown(padding, layout.padding, -1.0), CONTENT_COLOR),
        ]
    }

    /// `renderUISpacing` — only the boxes of an element.
    pub fn spacing(element: &UIElement) -> Self {
        Self {
            pose: element.local_to_world(),
            boxes: Self::boxes_of(element),
            marks: Vec::new(),
        }
    }

    /// Draws it where the pose of `context` has the root of the UI.
    pub fn paint(&self, context: &mut GuiContext<'_>) {
        context.pose_stack().push();
        context.pose_stack().mul(self.pose);
        paint(context, &self.boxes, &mut |_, _| {});
        context.pose_stack().pop();
        paint(context, &self.marks, &mut |_, _| {});
    }
}

/// `UIElement.getDebugInfo`.
pub fn debug_info(element: &UIElement) -> [String; 2] {
    let (at, size, id) = (element.position(), element.size(), element.id());
    let id = if id.is_empty() { "empty" } else { &*id };
    [
        format!(
            "[type: {}, pos: ({:.1} {:.1}), size: ({:.1}, {:.1}), children: {}]",
            element.element_name(),
            at.x,
            at.y,
            size.x,
            size.y,
            element.children().len(),
        ),
        format!("[id: {id}, class: \"{}\"]", element.classes().join(" ")),
    ]
}

/// `UIDebuggerWindowState` — where the window of the debugger was last, for a host that has windows. It
/// is opened and closed all the time, and one that is somewhere else each time has to be put back each
/// time.
///
/// Whether it was maximised is not in here: restoring that takes the keyboard on Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DebuggerWindowState {
    /// `x`. `None` is `UNPLACED`: the platform decides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    /// `y`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
    /// `width`.
    pub width: i32,
    /// `height`.
    pub height: i32,
    /// `alwaysOnTop`.
    pub always_on_top: bool,
}

impl Default for DebuggerWindowState {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            width: 720,
            height: 520,
            always_on_top: false,
        }
    }
}

impl DebuggerWindowState {
    /// `CASCADE_STEP` — so that a second one is not exactly on the first.
    const CASCADE_STEP: i32 = 28;
    /// `MIN_WIDTH` and `MIN_HEIGHT`. A window of one pixel is worse than one at the wrong place.
    const LEAST: (i32, i32) = (200, 150);

    /// `read` — what was saved, no smaller than it can be used. What makes no sense is the default: a
    /// file that is broken must not cost the debugger.
    pub fn load(saved: &Value) -> Self {
        let state = Self::deserialize(saved).unwrap_or_default();
        Self {
            width: state.width.max(Self::LEAST.0),
            height: state.height.max(Self::LEAST.1),
            ..state
        }
    }

    /// `xOffsetBy` and `yOffsetBy` — where the next one goes when there are `others` open.
    pub fn cascaded(self, others: usize) -> Self {
        let others = i32::try_from(others).unwrap_or(i32::MAX);
        let offset = Self::CASCADE_STEP.saturating_mul(others);
        let moved = |at: Option<i32>| at.map(|at| at.saturating_add(offset));
        Self {
            x: moved(self.x),
            y: moved(self.y),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde_json::json;

    use super::super::fixture::{kit, middle};
    use super::*;
    use crate::gui::ui::rendering::fixture::{TestHost, drawn, outline};
    use crate::gui::ui::widget::UI;
    use crate::math::Size;

    fn ui(root: &UIElement, width: i32, height: i32) -> ModularUI {
        let ui = ModularUI::new(UI::new(root.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(width, height));
        ui
    }

    /// `root` with a `box` of 50 by 20 at 10, 5 in it, that has a margin, a padding and a `leaf`.
    fn target(kit: &Toolkit) -> (ModularUI, UIElement, UIElement) {
        let root = kit.element(Plain);
        root.layout().width(100.0).height(100.0);
        let inner = kit.element(Plain);
        inner.set_id("box").add_class("wide");
        inner.layout().width(50.0).height(20.0).flex_shrink(0.0);
        inner
            .layout()
            .margin_left(10.0)
            .margin_top(5.0)
            .padding_all(3.0);
        let leaf = kit.element(Plain);
        leaf.layout().width(4.0).height(4.0);
        inner.add_child(&leaf);
        root.add_child(&inner);
        (ui(&root, 100, 100), inner, leaf)
    }

    /// The panel, filling a window of its own.
    fn debugger(kit: &Toolkit, target: Option<&ModularUI>) -> (ModularUI, UIElement) {
        let element = kit.element(UiDebugger::new(kit, target));
        element.widget::<UiDebugger>().unwrap().set_floating(false);
        let holder = kit.element(Plain);
        holder.layout().width(400.0).height(300.0);
        holder.add_child(&element);
        let ui = ui(&holder, 400, 300);
        ui.tick();
        ui.settle();
        (ui, element)
    }

    fn names(own: &UiDebugger) -> Vec<String> {
        let rows = own.tree.widget::<Tree>().unwrap().rows();
        rows.iter().map(|(node, _)| node.name()).collect()
    }

    fn text(label: &UIElement) -> String {
        let text = label.widget::<TextElement>().unwrap().value();
        text.0.iter().map(|run| run.content.as_str()).collect()
    }

    #[test]
    fn with_nothing_to_look_at_it_says_so() {
        let kit = kit();
        let (ui, element) = debugger(&kit, None);
        let own = element.widget::<UiDebugger>().unwrap();
        assert!(names(own).is_empty() && !own.is_target_there());
        assert!(own.selected().is_none() && own.overlay().is_none());
        assert_eq!(text(&own.size), "- X -");
        assert_eq!(text(&own.boxes[0].sides[0]), "-");
        own.set_focus_mode(true);
        assert!(own.pick(), "the press is still not for the UI");
        own.apply_sheet(&["a".to_owned()]);
        assert!(!own.select(&kit.element(Plain)));
        ui.tick();
        assert!(ui.settle());
        // Nor is there anything in a UI that is a root alone.
        let root = kit.element(Plain);
        own.set_target(Some(&super::tests::ui(&root, 10, 10)));
        assert_eq!(names(own), ["element"]);
        assert!(own.select(&root) && own.selected() == Some(root));
    }

    #[test]
    fn the_tree_leads_to_what_there_is_to_know() {
        let kit = kit();
        let (target, inner, leaf) = target(&kit);
        let (_ui, element) = debugger(&kit, Some(&target));
        let own = element.widget::<UiDebugger>().unwrap();
        assert_eq!(names(own), ["element"], "nothing is unfolded");
        assert!(own.select(&leaf));
        assert_eq!(names(own), ["element", "element #box", "element"]);
        assert!(own.select(&inner));
        assert_eq!(text(&own.size), "50.0 X 20.0");
        let sides = |panel: usize| [0, 1, 2, 3].map(|side| text(&own.boxes[panel].sides[side]));
        assert_eq!(sides(0), ["5.0", "0.0", "0.0", "10.0"]);
        assert_eq!(sides(2), ["3.0"; 4]);

        let lines = own.lines.borrow().clone();
        let lines: Vec<_> = lines.iter().map(|(_, line)| text(line)).collect();
        assert!(lines.contains(&"width: 50px".to_owned()), "{lines:?}");
        let inspector = own.inspector.widget::<Inspector>().unwrap();
        assert!(inspector.inspected().is_some());
        // What changes there changes here.
        inner.layout().width(60.0);
        target.settle();
        own.follow();
        assert_eq!(text(&own.size), "60.0 X 20.0");
    }

    #[test]
    fn a_stylesheet_is_tried_on_one_element() {
        let kit = kit();
        let (target, inner, leaf) = target(&kit);
        let (_ui, element) = debugger(&kit, Some(&target));
        let own = element.widget::<UiDebugger>().unwrap();
        own.select(&inner);
        let write = |lss: &str| {
            let sheet = own.sheet.widget::<TextArea>().unwrap();
            sheet.set_value(vec![lss.to_owned()], true);
            target.settle();
        };
        write("element { opacity: 0.5; }");
        assert_eq!(leaf.style().opacity(), 0.5);
        write("element { opacity: 0.25; }");
        assert_eq!(leaf.style().opacity(), 0.25);
        assert_eq!(
            inner.local_stylesheets().len(),
            1,
            "in place of the one before"
        );
        // It is still there for whoever comes back to it.
        own.select(&leaf);
        let lines = || own.sheet.widget::<TextArea>().unwrap().raw_lines();
        assert_eq!(lines(), [""]);
        assert!(leaf.local_stylesheets().is_empty());
        own.select(&inner);
        assert_eq!(lines(), ["element { opacity: 0.25; }"]);
    }

    #[test]
    fn what_is_under_the_pointer_is_pointed_out_and_picked() {
        let kit = kit();
        let (target, inner, leaf) = target(&kit);
        let (_ui, element) = debugger(&kit, Some(&target));
        let own = element.widget::<UiDebugger>().unwrap();
        target.mouse_moved(Vec2::new(40.0, 15.0));
        assert!(
            !own.pick() && own.selected().is_none(),
            "it is not asked to"
        );
        assert!(own.overlay().is_none());
        assert_eq!(own.shortcut(KEY_FOCUS), Some(Shortcut::Done));
        let overlay = own.overlay().unwrap();
        let fill = |x: f32, y: f32, width: f32, height: f32, color| DrawItem::Fill {
            area: Area::new(Vec2::new(x, y), Vec2::new(width, height)),
            color,
        };
        assert_eq!(
            overlay.boxes,
            [
                fill(0.0, 0.0, 60.0, 25.0, MARGIN_COLOR),
                fill(10.0, 5.0, 50.0, 20.0, BORDER_COLOR),
                fill(10.0, 5.0, 50.0, 20.0, PADDING_COLOR),
                fill(13.0, 8.0, 44.0, 14.0, CONTENT_COLOR),
            ]
        );
        assert_eq!(overlay.marks[0], fill(0.0, 14.0, 100.0, 1.0, CROSS_COLOR));
        assert_eq!(
            super::super::fixture::texts(&overlay.marks)[0],
            "pos(40, 15)"
        );
        assert_eq!(
            debug_info(&inner),
            [
                "[type: element, pos: (10.0 5.0), size: (50.0, 20.0), children: 1]",
                "[id: box, class: \"wide __hovered__\"]"
            ]
        );
        let list = drawn(&TestHost::default(), Default::default(), |context| {
            overlay.paint(context);
        });
        let steps = outline(&list);
        assert_eq!(steps[0], "fill");
        assert!(steps.contains(&"text pos(40, 15)".to_owned()), "{steps:?}");
        assert!(own.pick());
        assert_eq!(own.selected(), Some(inner));
        assert_ne!(own.selected(), Some(leaf));

        assert_eq!(own.shortcut(KEY_CLOSE), Some(Shortcut::Close));
        assert_eq!(own.shortcut(KEY_SHAPES), Some(Shortcut::Done));
        assert!(!own.are_shapes_shown());
        assert_eq!(own.shortcut(0), None);
    }

    #[test]
    fn a_row_under_the_pointer_points_its_element_out() {
        let kit = kit();
        let (target, ..) = target(&kit);
        let (ui, element) = debugger(&kit, Some(&target));
        let own = element.widget::<UiDebugger>().unwrap();
        let rows = own.tree.widget::<Tree>().unwrap().rows();
        ui.mouse_moved(middle(&rows[0].1));
        assert_eq!(own.pointed_out().as_ref(), Some(target.root()));
        assert_eq!(own.overlay().unwrap().marks.len(), 2, "and no cross");
        own.set_shapes_shown(false);
        assert!(own.pointed_out().is_none());
    }

    #[test]
    fn it_can_lie_over_what_it_inspects_and_leaves_nothing_behind() {
        let kit = kit();
        let (target, inner, _) = target(&kit);
        let element = kit.element(UiDebugger::new(&kit, Some(&target)));
        target.root().add_child(&element);
        target.tick();
        target.settle();
        let own = element.widget::<UiDebugger>().unwrap();
        assert_eq!(element.size(), FLOATING_SIZE);
        own.select(&inner);
        assert!(!own.select(&own.title_bar), "itself it does not show");
        assert_eq!(names(own), ["element", "element #box"]);
        own.set_focus_mode(true);
        target.mouse_moved(own.title_bar.position() + Vec2::ONE);
        assert!(own.pointed_out().is_none());

        let root = target.root().downgrade();
        element.remove_self();
        assert!(own.tree.widget::<Tree>().unwrap().root().is_none());
        drop((target, inner));
        assert!(root.upgrade().is_none());
        assert!(!own.is_target_there());
    }

    #[test]
    fn it_is_moved_and_resized_while_it_floats() {
        let kit = kit();
        let element = kit.element(UiDebugger::new(&kit, None));
        let root = kit.element(Plain);
        root.layout().width(500.0).height(500.0);
        root.add_child(&element);
        let ui = ui(&root, 500, 500);
        let drag = |from: (f32, f32), to: (f32, f32)| {
            ui.mouse_moved(from.into());
            ui.mouse_pressed(from.into(), 0);
            ui.mouse_moved(to.into());
            ui.mouse_released(to.into(), 0, Instant::now());
            ui.settle();
        };
        drag((50.0, 10.0), (80.0, 30.0));
        assert_eq!(element.position(), Vec2::new(30.0, 20.0));
        drag((228.0, 218.0), (278.0, 238.0));
        assert_eq!(element.size(), Vec2::new(250.0, 220.0));
        element.widget::<UiDebugger>().unwrap().set_floating(false);
        ui.settle();
        assert_eq!(element.position().x, 0.0);
        drag((50.0, 10.0), (80.0, 30.0));
        assert_eq!(element.position().x, 0.0);
    }

    #[test]
    fn where_the_window_was_is_kept_as_long_as_it_makes_sense() {
        let state = DebuggerWindowState {
            x: Some(10),
            always_on_top: true,
            ..DebuggerWindowState::default()
        };
        let saved = serde_json::to_value(state).unwrap();
        assert!(saved.get("y").is_none(), "the platform decides");
        assert_eq!(DebuggerWindowState::load(&saved), state);
        let next = state.cascaded(2);
        assert_eq!((next.x, next.y), (Some(66), None));
        assert_eq!(state.cascaded(usize::MAX).x, Some(i32::MAX));
        let small = DebuggerWindowState::load(&json!({ "width": 1, "height": -5 }));
        assert_eq!((small.width, small.height), (200, 150));
        for nonsense in [json!(null), json!("window"), json!({ "width": "wide" })] {
            assert_eq!(
                DebuggerWindowState::load(&nonsense),
                DebuggerWindowState::default()
            );
        }
    }
}
