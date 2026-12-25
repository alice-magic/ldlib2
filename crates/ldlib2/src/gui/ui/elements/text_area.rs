//! `TextArea` and `CodeEditor` — lines to type in, and the same with colours.
//!
//! A `CodeEditor` is a `TextArea` that draws and measures its lines in pieces, and that takes tab, enter
//! and Ctrl and slash in its own way. That is [`Code`] here, which a [`TextArea`] has or has not.
//!
//! As with a [`TextField`](super::text_field::TextField), all but the pointer and the scrolling holds
//! without a font. Lines do not wrap, neither here nor in Java: they scroll.
//!
//! # Deviations
//!
//! - The line under the pointer is the one that is drawn there. Java is off by two pixels.
//! - Enter in a code editor is one step to undo, with the spaces that go before the new line.
//! - A code editor colours what is in it. Java colours the value, which is not that while there is an
//!   error.
//! - Setting the lines it has already tells nobody.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use serde_json::{Value, json};
use taffy::FlexDirection;

use super::super::style::engine::StyleOrigin;
use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, StyleValue, Texture};
use super::super::widget::{Drag, EventKind, StyleGroup, UIElement, UIEvent, Widget, XmlLoader};
use super::code::{Language, StyleManager};
use super::edit::{Cursor, EditState, Outcome, is_typeable, keys};
use super::keywords::{Axis, ScrollerMode};
use super::range::RangeBar;
use super::scroll::{fit_scroller, limit_step, part_seen};
use super::skin::{self, texture};
use super::text::{DrawnLine, Text};
use super::text_field::Area;
use super::{Bindable, Bound, Own, ReadStyle, Toolkit, method, row, watch};
use crate::configurator::core::{ConfiguratorGroup, Editor};
use crate::utils::data::CompoundTag;
use crate::utils::xml::{Element, TextLine};

/// What a `CodeEditor` has on top.
pub struct Code {
    language: Cell<&'static Language>,
    styles: RefCell<StyleManager>,
}

/// `CMT`.
const COMMENT: &str = "//";
/// What tab types.
const INDENT: &str = "  ";
/// `LDLibFonts.JETBRAINS_MONO_BOLD`.
const CODE_FONT: &str = "ldlib2:jetbrains_mono_bold";

/// `CursorDragStart`.
struct SelectionDrag;

/// `drawContentView`, but for the drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct AreaView {
    /// The lines that can be seen, or the placeholder.
    pub lines: Vec<DrawnLine>,
    /// The colour of the runs without one.
    pub color: i32,
    /// `textShadow`.
    pub has_shadow: bool,
    /// The caret, while it is focused.
    pub caret: Option<Area>,
    /// What is selected, a box for each line of it, while it is focused.
    pub selection: Vec<Area>,
}

type LinesCheck = Rc<dyn Fn(&[String]) -> bool>;
type CharCheck = Rc<dyn Fn(char) -> bool>;

/// `TextArea` and `CodeEditor`. Its value is the last lines that were right, and [`Self::raw_lines`] what
/// is in it. There is always one.
pub struct TextArea {
    kit: Toolkit,
    own: Own,
    code: Option<Code>,
    /// `contentView` — the box the text is in.
    pub content: UIElement,
    /// `horizontalScroller`, a [`RangeBar`].
    pub horizontal: UIElement,
    /// `verticalScroller`, a [`RangeBar`].
    pub vertical: UIElement,
    edit: RefCell<EditState>,
    lines: Bound<Vec<String>>,
    is_error: Cell<bool>,
    text_validator: RefCell<Option<LinesCheck>>,
    char_validator: RefCell<Option<CharCheck>>,
    /// `scrollX` and `scrollY`.
    scroll: Cell<Vec2>,
}

const TEXT_AREA_STYLE: &[StyleGroup] = &[(
    "TextAreaStyle",
    &[
        P::SCROLLER_VIEW_MARGIN,
        P::FONT,
        P::FONT_SIZE,
        P::TEXT_COLOR,
        P::ERROR_COLOR,
        P::CURSOR_COLOR,
        P::TEXT_SHADOW,
        P::PLACEHOLDER,
        P::SCROLLER_VERTICAL_DISPLAY,
        P::SCROLLER_HORIZONTAL_DISPLAY,
        P::SCROLLER_VIEW_MODE,
        P::LINE_SPACING,
        P::FOCUS_OVERLAY,
    ],
)];

impl TextArea {
    /// `new TextArea()`.
    pub fn new(kit: &Toolkit) -> Self {
        let content = kit.part("__text-area_content-view__");
        let layout = content.layout();
        layout.padding_all(3.0).flex(Some(1.0));
        layout.height(Length::Percent(100.0));
        content.style().set_background(texture(skin::RECT_RD_SOLID));
        content.style().set_overflow_visible(false);
        let scroller = |axis, class: &str| {
            let scroller = kit.element(RangeBar::scroller(kit, axis));
            scroller.add_class(class);
            scroller
        };
        Self {
            kit: kit.clone(),
            own: Own::default(),
            code: None,
            content,
            horizontal: scroller(Axis::Horizontal, "__text-area_horizontal-scroller__"),
            vertical: scroller(Axis::Vertical, "__text-area_vertical-scroller__"),
            edit: RefCell::new(EditState::new(true)),
            lines: Bound::new(vec![String::new()]),
            is_error: Cell::new(false),
            text_validator: RefCell::default(),
            char_validator: RefCell::default(),
            scroll: Cell::default(),
        }
    }

    /// `new CodeEditor()`, for JavaScript.
    pub fn code_editor(kit: &Toolkit) -> Self {
        Self {
            code: Some(Code {
                language: Cell::new(Language::JAVASCRIPT),
                styles: RefCell::default(),
            }),
            ..Self::new(kit)
        }
    }

    /// `setLanguage`. Nothing but a code editor has one.
    pub fn set_language(&self, language: &'static Language) -> &Self {
        if let Some(code) = &self.code {
            code.language.set(language);
            self.reveal_caret();
        }
        self
    }

    /// `getLanguage`.
    pub fn language(&self) -> Option<&'static Language> {
        Some(self.code.as_ref()?.language.get())
    }

    /// `setStyleManager`.
    pub fn set_styles(&self, styles: StyleManager) -> &Self {
        if let Some(code) = &self.code {
            code.styles.replace(styles);
            self.reveal_caret();
        }
        self
    }

    /// `setTextValidator` — which texts are right. One that is not stays, in another colour, and is not
    /// the value.
    pub fn set_text_validator(&self, is_right: impl Fn(&[String]) -> bool + 'static) -> &Self {
        self.text_validator.replace(Some(Rc::new(is_right)));
        self
    }

    /// `setCharValidator` — which characters can be typed. Any can be pasted.
    pub fn set_char_validator(&self, is_right: impl Fn(char) -> bool + 'static) -> &Self {
        self.char_validator.replace(Some(Rc::new(is_right)));
        self
    }

    // ---- what is in it ----

    /// `lines` — what is in it, right or not.
    pub fn raw_lines(&self) -> Vec<String> {
        self.edit.borrow().lines().to_vec()
    }

    /// `isError`.
    pub fn is_error(&self) -> bool {
        self.is_error.get()
    }

    /// `cursorPos`.
    pub fn caret(&self) -> Cursor {
        self.edit.borrow().caret()
    }

    /// `selMin` and `selMax`. `None` when nothing is selected.
    pub fn selection(&self) -> Option<(Cursor, Cursor)> {
        self.edit.borrow().selection()
    }

    /// `setSelection`, and `setCursor`, for the caret goes to `to`.
    pub fn select(&self, from: Cursor, to: Cursor) -> &Self {
        self.edit.borrow_mut().select(from, to);
        self.reveal_caret();
        self
    }

    /// `insertText` — in place of what is selected, as if it were pasted.
    pub fn insert(&self, text: &str) -> &Self {
        self.edit.borrow_mut().insert(text);
        self.on_edited();
        self
    }

    /// `isEditable` — whether the user is typing into it.
    pub fn is_editable(&self) -> bool {
        let can_type = |own: UIElement| {
            own.is_active_in_hierarchy()
                && own.is_visible()
                && own.is_focused()
                && own.is_displayed()
        };
        self.own.get().is_some_and(can_type)
    }

    /// `onRawLinesUpdated`.
    fn on_edited(&self) {
        self.reveal_caret();
        let lines = self.raw_lines();
        let validator = self.text_validator.borrow().clone();
        let is_right = validator.is_none_or(|validator| validator(&lines));
        self.is_error.set(!is_right);
        if is_right && self.lines.replace(lines) {
            self.lines.notify();
        }
    }

    fn after(&self, outcome: Outcome) {
        match outcome {
            Outcome::Ignored => {}
            Outcome::Kept => self.reveal_caret(),
            Outcome::Edited => self.on_edited(),
        }
    }

    // ---- where things are ----

    /// `styledLineComponent` — a line as it is drawn, whose widths are what counts.
    fn styled(&self, line: usize) -> TextLine {
        let edit = self.edit.borrow();
        let line = edit.line(line);
        let text = match &self.code {
            Some(code) => {
                let styles = code.styles.borrow();
                styles.highlight(code.language.get(), line).into()
            }
            None => Text::literal(line),
        };
        let font = self.own.get().map(|own| own.text(P::FONT));
        text.resolve(&Default::default(), &font.unwrap_or_default())
    }

    fn style(&self, id: super::PropertyId) -> f32 {
        self.own.get().map_or(0.0, |own| own.float(id))
    }

    /// `scale`.
    fn scale(&self) -> f32 {
        self.style(P::FONT_SIZE) / self.kit.game.line_height()
    }

    /// `lineHeight` — from one line to the next. Never 0, for it is divided by.
    fn line_height(&self) -> f32 {
        (self.style(P::FONT_SIZE) + self.style(P::LINE_SPACING)).max(f32::MIN_POSITIVE)
    }

    /// `getMaxWidth` and `getMaxHeight` — how much room the text takes, with the caret at its end.
    fn extent(&self) -> Vec2 {
        let count = self.edit.borrow().lines().len();
        let widths = (0..count).map(|line| self.kit.line_width(&self.styled(line)));
        let widest = widths.fold(0.0, f32::max) * self.scale();
        let spacing = self.style(P::LINE_SPACING);
        Vec2::new(widest + 1.0, count as f32 * self.line_height() - spacing)
    }

    /// How much of it is out of the box.
    fn hidden(&self) -> Vec2 {
        (self.extent() - self.content.content_size()).max(Vec2::ZERO)
    }

    /// `getScrollX` and `getScrollY`.
    pub fn scroll(&self) -> Vec2 {
        self.scroll.get()
    }

    /// `getCursorUnderMouse` — the place nearest to a point of the UI.
    pub fn cursor_at(&self, point: Vec2) -> Cursor {
        let at = self.content.to_local(point) - self.content.content_position() + self.scroll.get();
        let count = self.edit.borrow().lines().len();
        // Above the first line the cast stops at 0.
        let line = ((at.y / self.line_height()) as usize).min(count - 1);
        let column = self.kit.column_at(&self.styled(line), at.x / self.scale());
        Cursor::new(line, column)
    }

    /// `ensureCursorVisible` — scrolls as little as it takes to see the caret.
    fn reveal_caret(&self) {
        let window = self.content.content_size();
        if window.cmple(Vec2::ZERO).any() {
            return;
        }
        let caret = self.caret();
        let x = self.kit.width_to(&self.styled(caret.line), caret.column) * self.scale();
        let top = caret.line as f32 * self.line_height();
        let bottom = top + self.style(P::FONT_SIZE);
        let mut scroll = self.scroll.get();
        if x < scroll.x || x + 1.0 > scroll.x + window.x {
            // To the right edge, so that some of what is before it is seen.
            scroll.x = x + 1.0 - window.x;
        }
        if bottom > scroll.y + window.y {
            scroll.y = bottom - window.y;
        } else if top < scroll.y {
            scroll.y = top;
        }
        self.scroll.set(scroll.min(self.hidden()).max(Vec2::ZERO));
        self.fit_scrollers();
    }

    fn scroller(&self, axis: Axis) -> &UIElement {
        match axis {
            Axis::Horizontal => &self.horizontal,
            Axis::Vertical => &self.vertical,
        }
    }

    /// `updateScrollers`.
    fn fit_scrollers(&self) {
        let Some(own) = self.own.get() else {
            return;
        };
        let (window, whole) = (self.content.content_size(), self.extent());
        let (hidden, mode) = (
            self.hidden(),
            own.keyword::<ScrollerMode>(P::SCROLLER_VIEW_MODE),
        );
        let fit = |axis: Axis, display| {
            let (scroller, hidden) = (self.scroller(axis), axis.of(hidden));
            if let Some(bar) = scroller.widget::<RangeBar>() {
                let scrolled = axis.of(self.scroll.get());
                bar.set_normalized(if hidden > 0.0 { scrolled / hidden } else { 0.0 }, false);
            }
            let seen = part_seen(axis.of(window), axis.of(whole));
            fit_scroller(scroller, seen, own.keyword(display), mode.scrolls(axis))
        };
        fit(Axis::Horizontal, P::SCROLLER_HORIZONTAL_DISPLAY);
        let has_corner = fit(Axis::Vertical, P::SCROLLER_VERTICAL_DISPLAY);
        let margin = if has_corner {
            own.float(P::SCROLLER_VIEW_MARGIN)
        } else {
            0.0
        };
        let layout = self.horizontal.layout();
        layout.at(StyleOrigin::Important).margin_right(margin);
    }

    /// `drawContentView`. `None` before it is an element.
    pub fn view(&self) -> Option<AreaView> {
        let own = self.own.get()?;
        let (window, scroll) = (self.content.content_size(), self.scroll.get());
        let (step, height) = (self.line_height(), own.float(P::FONT_SIZE));
        let origin = self.content.content_position() - scroll;
        let count = self.edit.borrow().lines().len();
        let first = (scroll.y / step) as usize;
        let seen = first..count.min(((scroll.y + window.y) / step).ceil() as usize);
        let is_empty = count == 1 && self.edit.borrow().line(0).is_empty();
        let place = |line: usize| origin + Vec2::Y * (line as f32 * step);
        let lines = if is_empty {
            let placeholder: Text = own.text(P::PLACEHOLDER).as_str().into();
            let lang = self.kit.game.localization();
            vec![DrawnLine {
                text: placeholder.resolve(&lang, &own.text(P::FONT)),
                position: place(0),
            }]
        } else {
            let line = |line| DrawnLine {
                text: self.styled(line),
                position: place(line),
            };
            seen.clone().map(line).collect()
        };

        let x = |line, column| self.kit.width_to(&self.styled(line), column) * self.scale();
        let is_focused = own.is_focused();
        let caret = self.caret();
        let caret = is_focused.then(|| {
            let at = place(caret.line) + Vec2::X * x(caret.line, caret.column);
            (at, Vec2::new(1.0, height))
        });
        let mut selection = Vec::new();
        if let Some((from, to)) = self.selection().filter(|_| is_focused) {
            for line in (from.line..=to.line).filter(|line| seen.contains(line)) {
                let start = if line == from.line {
                    x(line, from.column)
                } else {
                    0.0
                };
                // One that goes on in the next line goes to the edge, for the line break is in it.
                let end = if line == to.line {
                    x(line, to.column)
                } else {
                    scroll.x + window.x
                };
                if end > start {
                    let at = place(line) + Vec2::X * start;
                    selection.push((at, Vec2::new(end - start, height)));
                }
            }
        }
        Some(AreaView {
            lines,
            color: if is_empty {
                skin::PLACEHOLDER_COLOR
            } else if self.is_error.get() {
                own.int(P::ERROR_COLOR)
            } else {
                own.int(P::TEXT_COLOR)
            },
            has_shadow: !is_empty && own.flag(P::TEXT_SHADOW),
            caret,
            selection,
        })
    }

    /// `drawBackgroundOverlay` — what to draw over [`Self::content`] while it is hovered, or this
    /// focused.
    pub fn overlay(&self) -> Texture {
        let is_lit = |own: &UIElement| self.content.is_self_or_child_hovered() || own.is_focused();
        let own = self.own.get().filter(is_lit);
        own.map_or(Texture::default(), |own| own.texture(P::FOCUS_OVERLAY))
    }

    // ---- events ----

    fn on_mouse_down(&self, event: &mut UIEvent) {
        if event.button != 0 {
            return;
        }
        let at = self.cursor_at(event.position);
        self.edit.borrow_mut().place(at, event.modifiers.shift);
        self.reveal_caret();
        self.content
            .start_drag(Drag::new(SelectionDrag, Texture::default()));
        event.stop_propagation();
        if let Some(own) = self.own.get() {
            own.focus();
        }
    }

    fn on_double_click(&self, event: &mut UIEvent) {
        if event.button == 0 {
            let at = self.cursor_at(event.position);
            self.edit.borrow_mut().select_word(at);
            self.reveal_caret();
        }
    }

    fn on_drag(&self, event: &mut UIEvent) {
        let drag = event.drag.as_ref().and_then(Drag::object::<SelectionDrag>);
        if drag.is_some() {
            let at = self.cursor_at(event.position);
            self.edit.borrow_mut().place(at, true);
            self.reveal_caret();
        }
    }

    fn on_wheel(&self, event: &mut UIEvent) {
        let Some(own) = self.own.get() else {
            return;
        };
        let mut delta = event.delta;
        let mode: ScrollerMode = own.keyword(P::SCROLLER_VIEW_MODE);
        if mode == ScrollerMode::Horizontal && delta.x == 0.0 {
            delta.x = delta.y;
        }
        for axis in Axis::BOTH {
            let bar = self.scroller(axis).widget::<RangeBar>();
            if let Some(bar) = bar.filter(|_| mode.scrolls(axis)) {
                bar.scroll_by_wheel(axis.of(delta));
            }
        }
        event.stop_propagation();
    }

    /// `onVerticalScroll` and `onHorizontalScroll`.
    fn on_scroll(&self) {
        let scrolled = Axis::BOTH.map(|axis| {
            let bar = self.scroller(axis).widget::<RangeBar>();
            bar.map_or(0.0, RangeBar::normalized)
        });
        self.scroll.set(self.hidden() * Vec2::from_array(scrolled));
    }

    fn on_key_down(&self, event: &mut UIEvent) {
        if self.owns_key(event) {
            event.stop_propagation();
        }
        let is_editable = self.is_editable();
        if is_editable && self.type_code(event) {
            return;
        }
        let page = (self.content.content_size().y / self.line_height()) as usize;
        let mut edit = self.edit.borrow_mut();
        let outcome = edit.press(event.key_code, event.modifiers, is_editable, page);
        drop(edit);
        self.after(outcome);
    }

    /// `CodeEditor.onKeyDown` — true for a key that is only a code editor's.
    fn type_code(&self, event: &UIEvent) -> bool {
        if self.code.is_none() {
            return false;
        }
        match event.key_code {
            keys::TAB => {
                self.insert(INDENT);
            }
            keys::ENTER => {
                // As far in as the line it is in, or as the caret is.
                let line_break = {
                    let edit = self.edit.borrow();
                    let from = edit.selection().map_or(edit.caret(), |(from, _)| from);
                    let line = edit.line(from.line).chars().take(from.column);
                    let spaces = line.take_while(|c| *c == ' ').count();
                    format!("\n{}", " ".repeat(spaces))
                };
                self.insert(&line_break);
            }
            keys::SLASH if event.modifiers.ctrl => {
                self.edit.borrow_mut().toggle_prefix(COMMENT);
                self.on_edited();
            }
            _ => return false,
        }
        true
    }

    fn on_char_typed(&self, event: &mut UIEvent) {
        let validator = self.char_validator.borrow().clone();
        let can_type =
            |c: &char| is_typeable(*c) && validator.is_none_or(|validator| validator(*c));
        let typed = event.character.filter(can_type);
        if let Some(c) = typed.filter(|_| self.is_editable()) {
            self.insert(c.encode_utf8(&mut [0; 4]));
        }
    }

    fn on_command(&self, event: &mut UIEvent) {
        let Some(command) = event.command.clone() else {
            return;
        };
        let is_editable = self.is_editable();
        let game = Rc::clone(&self.kit.game);
        let outcome = self.edit.borrow_mut().run(&command, is_editable, &*game);
        if outcome != Outcome::Ignored {
            event.stop_propagation();
        }
        self.after(outcome);
    }
}

impl Bindable for TextArea {
    type Value = Vec<String>;

    fn bound(&self) -> &Bound<Vec<String>> {
        &self.lines
    }

    /// `setLines`. The caret is at the start, and that is what is seen.
    fn set_value(&self, lines: Vec<String>, notify: bool) {
        let lines = lines.iter().flat_map(|line| line.split('\n'));
        let mut lines: Vec<_> = lines.map(str::to_owned).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        self.edit.borrow_mut().set_lines(lines.clone());
        self.is_error.set(false);
        self.scroll.set(Vec2::ZERO);
        self.reveal_caret();
        if self.lines.replace(lines) && notify {
            self.lines.notify();
        }
    }
}

impl Widget for TextArea {
    fn element_name(&self) -> &str {
        if self.code.is_some() {
            "code-editor"
        } else {
            "text-area"
        }
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().height(60.0);
        element.set_focusable(true);
        let style = element.style();
        style.set(P::FOCUS_OVERLAY, texture(skin::RECT_RD_T_SOLID));
        if self.code.is_some() {
            style.set(P::FONT, StyleValue::Identifier(CODE_FONT.to_owned()));
        }
        let upper = self.kit.element(super::Plain);
        let layout = upper.layout();
        layout.flex_direction(FlexDirection::Row);
        layout.width(Length::Percent(100.0)).flex(Some(1.0));
        upper.add_child(&self.content);
        upper.add_child(&self.vertical);
        element.add_child(&upper);
        element.add_child(&self.horizontal);

        let on = |source: &UIElement, kind, run: fn(&Self, &mut UIEvent)| {
            source.on(kind, method(element, run));
        };
        on(element, EventKind::CharTyped, Self::on_char_typed);
        on(element, EventKind::KeyDown, Self::on_key_down);
        on(element, EventKind::ValidateCommand, |own, event| {
            let takes = event.command.as_deref().is_some_and(EditState::takes);
            if takes && own.is_editable() {
                event.stop_propagation();
            }
        });
        on(element, EventKind::ExecuteCommand, Self::on_command);
        on(element, EventKind::Blur, |own, _| {
            own.edit.borrow_mut().deselect();
        });
        on(&self.content, EventKind::MouseDown, Self::on_mouse_down);
        on(&self.content, EventKind::DoubleClick, Self::on_double_click);
        on(&self.content, EventKind::DragSourceUpdate, Self::on_drag);
        on(&self.content, EventKind::MouseWheel, Self::on_wheel);
        on(&self.content, EventKind::LayoutChanged, |own, _| {
            own.reveal_caret()
        });
        const WATCHED: &[super::PropertyId] = &[
            P::SCROLLER_VIEW_MARGIN,
            P::FONT_SIZE,
            P::FONT,
            P::LINE_SPACING,
            P::SCROLLER_VIEW_MODE,
            P::SCROLLER_HORIZONTAL_DISPLAY,
            P::SCROLLER_VERTICAL_DISPLAY,
        ];
        watch(element, WATCHED, Self::reveal_caret);

        for axis in Axis::BOTH {
            let Some(bar) = self.scroller(axis).widget::<RangeBar>() else {
                continue;
            };
            let scrolled = element.downgrade();
            bar.on_change(move |_| {
                let own = scrolled.upgrade();
                if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    own.on_scroll();
                }
            });
            let limited = element.downgrade();
            bar.set_step_limit(move |step| {
                let own = limited.upgrade();
                let own = own.as_ref().and_then(UIElement::widget::<Self>);
                own.map_or(step, |own| {
                    let pixels = (own.style(P::FONT_SIZE), own.line_height());
                    limit_step(step, pixels, axis.of(own.hidden()))
                })
            });
        }
    }

    /// The keys it reacts to, and those about to type into it. Of the chords only those that move or
    /// delete by a word are among them, and in a code editor the one for a comment.
    fn owns_key(&self, event: &UIEvent) -> bool {
        use keys::*;
        let key = event.key_code;
        let is_own = match key {
            LEFT | RIGHT | BACKSPACE | DELETE => true,
            SLASH if event.modifiers.ctrl => self.code.is_some(),
            _ if event.modifiers.ctrl => false,
            ENTER | UP | DOWN | HOME | END | PAGE_UP | PAGE_DOWN => true,
            TAB => self.code.is_some(),
            _ => is_text(key),
        };
        is_own && !event.modifiers.alt && self.is_editable()
    }

    fn is_text_input(&self) -> bool {
        self.is_editable()
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        TEXT_AREA_STYLE
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        father.add(row::<Self, Vec<String>>(
            element,
            ("value", Editor::TextArea),
            Vec::new(),
            Self::value,
            |own, lines| own.set_value(lines, true),
        ));
    }

    fn save(&self) -> CompoundTag {
        let mut saved = CompoundTag::new();
        let lines = self.value();
        if lines != [""] {
            saved.insert("value".to_owned(), json!(lines));
        }
        saved
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        let lines = saved.get("value").and_then(Value::as_array);
        let text = |line: &Value| line.as_str().unwrap_or_default().to_owned();
        let lines = lines.map(|lines| lines.iter().map(text).collect());
        self.set_value(lines.unwrap_or_default(), true);
    }

    /// The text in it, of which `<br/>` ends a line.
    fn load_xml(&self, _: &UIElement, xml: &Element) {
        let text = xml.content(true, &self.kit.game.localization());
        if !text.is_empty() {
            self.set_value(vec![text], true);
        }
    }

    /// `not able to add children for text`.
    fn load_xml_child(&self, _: &UIElement, _: &Element, _: &XmlLoader<'_>) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Bench, CTRL, NONE, SHIFT, drag, of, wheel};
    use super::*;
    use crate::gui::ui::widget::ModularUI;
    use crate::gui::ui::widget::fixture::restyle;
    use std::time::Instant;

    /// An area of 66 by 45 with the focus and without scroll bars: ten characters, and four lines.
    fn focused(bench: &Bench, name: &str, lines: &[&str]) -> (UIElement, ModularUI) {
        let element = bench.load(&format!(
            r#"<{name} style="width: 67; height: 45; scroller-vertical-display: never;
                 scroller-horizontal-display: never"/>"#
        ));
        let lines = lines.iter().map(|line| (*line).to_owned()).collect();
        of::<TextArea>(&element).set_value(lines, false);
        let ui = bench.show(&element);
        element.focus();
        (element, ui)
    }

    fn type_in(ui: &ModularUI, text: &str) {
        for c in text.chars() {
            if c == '\n' {
                ui.key_pressed(keys::ENTER, 0, NONE);
            } else {
                ui.char_typed(c);
            }
        }
    }

    fn at(line: usize, column: usize) -> Cursor {
        Cursor::new(line, column)
    }

    #[test]
    fn lines_are_typed_and_told_about() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, "text-area", &[]);
        let area = of::<TextArea>(&element);
        let heard = Rc::new(Cell::new(0));
        let counted = Rc::clone(&heard);
        area.on_change(move |_| counted.set(counted.get() + 1));
        assert_eq!(area.value(), [""], "there is always one");
        let view = area.view().unwrap();
        assert_eq!(view.lines[0].text[0].0, "text_field.empty");
        assert_eq!(view.color, skin::PLACEHOLDER_COLOR);

        type_in(&ui, "ab\nc");
        assert_eq!(
            (area.value(), area.caret()),
            (vec!["ab".into(), "c".into()], at(1, 1))
        );
        assert_eq!(heard.get(), 4);
        ui.key_pressed(keys::HOME, 0, NONE);
        ui.key_pressed(keys::BACKSPACE, 0, NONE);
        assert_eq!((area.value(), area.caret()), (vec!["abc".into()], at(0, 2)));
        ui.key_pressed(i32::from(b'Z'), 0, CTRL);
        assert_eq!((area.value().len(), area.caret()), (2, at(1, 0)));

        area.set_text_validator(|lines| lines.len() < 3);
        area.set_char_validator(|c| c != 'x');
        type_in(&ui, "x\n");
        assert_eq!(
            (area.raw_lines().len(), area.value().len(), area.is_error()),
            (3, 2, true)
        );
        assert_eq!(area.view().unwrap().color, element.int(P::ERROR_COLOR));
        assert_eq!(bench.copy(&element).save()["value"], json!(["ab", "c"]));
    }

    #[test]
    fn a_selection_over_a_line_break_has_a_box_for_each_line() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, "text-area", &["abcd", "", "efgh"]);
        let area = of::<TextArea>(&element);
        // The text is at 3, 3, with a line every 10.
        drag(&ui, (3.0 + 12.0, 8.0), (3.0 + 6.0, 28.0));
        assert_eq!(area.selection(), Some((at(0, 2), at(2, 1))));
        let view = area.view().unwrap();
        assert_eq!(
            view.selection,
            [
                (Vec2::new(15.0, 3.0), Vec2::new(49.0, 9.0)),
                (Vec2::new(3.0, 13.0), Vec2::new(61.0, 9.0)),
                (Vec2::new(3.0, 23.0), Vec2::new(6.0, 9.0)),
            ]
        );
        assert_eq!(
            view.caret,
            Some((Vec2::new(9.0, 23.0), Vec2::new(1.0, 9.0)))
        );
        ui.key_pressed(i32::from(b'C'), 0, CTRL);
        assert_eq!(*bench.game.clipboard.borrow(), "cd\n\ne");
        type_in(&ui, "X");
        assert_eq!(
            (area.value(), area.caret()),
            (vec!["abXfgh".into()], at(0, 3))
        );

        ui.key_pressed(i32::from(b'A'), 0, CTRL);
        element.blur();
        assert_eq!(area.selection(), None);
        let view = area.view().unwrap();
        assert_eq!((view.selection.len(), view.caret), (0, None));
    }

    #[test]
    fn the_pointer_finds_lines_and_words() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, "text-area", &["one two", "three"]);
        let area = of::<TextArea>(&element);
        element.blur();
        let mut now = Instant::now();
        // Far enough apart to be no double click.
        let mut click = |x: f32, y: f32| {
            now += std::time::Duration::from_secs(1);
            ui.mouse_pressed(Vec2::new(x, y), 0);
            ui.mouse_released(Vec2::new(x, y), 0, now);
        };
        click(3.0 + 6.0, 12.9);
        assert_eq!((area.caret(), element.is_focused()), (at(0, 1), true));
        click(3.0 + 6.0, 13.1);
        assert_eq!(area.caret(), at(1, 1));
        click(60.0, 44.0);
        assert_eq!(area.caret(), at(1, 5), "past the last line is in it");
        ui.set_modifiers(SHIFT);
        click(3.0, 1.0);
        assert_eq!(area.selection(), Some((at(0, 0), at(1, 5))));
        ui.set_modifiers(NONE);

        let (place, now) = (
            Vec2::new(3.0 + 31.0, 8.0),
            now + std::time::Duration::from_secs(1),
        );
        for _ in 0..2 {
            ui.mouse_pressed(place, 0);
            ui.mouse_released(place, 0, now);
        }
        assert_eq!(area.selection(), Some((at(0, 4), at(0, 7))));
        assert_eq!(area.overlay(), texture(skin::RECT_RD_T_SOLID));
    }

    #[test]
    fn it_scrolls_to_the_caret_and_by_the_wheel() {
        let bench = Bench::new();
        let lines = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        let (element, ui) = focused(&bench, "text-area", &lines);
        let area = of::<TextArea>(&element);
        assert_eq!(area.scroll(), Vec2::ZERO);
        // Four lines take 39, which is what there is.
        ui.key_pressed(keys::PAGE_DOWN, 0, NONE);
        assert_eq!((area.caret(), area.scroll().y), (at(3, 0), 0.0));
        ui.key_pressed(keys::DOWN, 0, NONE);
        assert_eq!((area.caret(), area.scroll().y), (at(4, 0), 10.0));
        assert_eq!(area.view().unwrap().lines[0].text[0].0, "1");
        ui.key_pressed(keys::END, 0, CTRL);
        assert_eq!((area.caret(), area.scroll().y), (at(9, 1), 60.0));
        for _ in 0..3 {
            wheel(&ui, 20.0, 20.0, (0.0, 1.0));
        }
        assert!(
            (area.scroll().y - 33.0).abs() < 0.01,
            "9 at least, and 10 at most"
        );
        assert_eq!(area.caret(), at(9, 1));
        assert_eq!(area.cursor_at(Vec2::new(3.0, 5.0)), at(3, 0));
        for _ in 0..30 {
            wheel(&ui, 20.0, 20.0, (0.0, 1.0));
        }
        assert_eq!(area.scroll().y, 0.0);

        type_in(&ui, "abcdefghijk");
        // Twelve characters and the caret are 73, of which 61 fit.
        assert_eq!(area.scroll(), Vec2::new(12.0, 60.0));
        ui.key_pressed(keys::HOME, 0, NONE);
        assert_eq!(area.scroll().x, 0.0);
        wheel(&ui, 20.0, 20.0, (-1.0, 0.0));
        assert!(area.scroll().x > 0.0);
        restyle(&element, "scroller-view-mode: vertical");
        ui.settle();
        let before = area.scroll();
        wheel(&ui, 20.0, 20.0, (-1.0, 0.0));
        assert_eq!(area.scroll(), before);
    }

    #[test]
    fn scroll_bars_come_with_the_text() {
        let bench = Bench::new();
        let element =
            bench.load(r#"<text-area style="width: 100; height: 50">a<br/>b</text-area>"#);
        let area = of::<TextArea>(&element);
        let ui = bench.show(&element);
        assert!(ui.settle());
        assert_eq!(area.value(), ["a", "b"]);
        let shown = || (area.horizontal.is_displayed(), area.vertical.is_displayed());
        assert_eq!(shown(), (false, false));
        assert_eq!(area.content.size(), Vec2::new(100.0, 50.0));
        area.set_value(vec!["x".repeat(40); 40], true);
        assert!(ui.settle());
        assert_eq!(shown(), (true, true));
        assert_eq!(area.content.size(), Vec2::new(95.0, 45.0));
        let bar = of::<RangeBar>(&area.vertical);
        bar.set_normalized(1.0, true);
        assert_eq!(area.scroll().y, 399.0 - 39.0);
        area.set_value(Vec::new(), true);
        assert!(ui.settle());
        assert_eq!((shown(), area.scroll()), ((false, false), Vec2::ZERO));
    }

    #[test]
    fn keys_belong_to_an_area_that_is_typed_in() {
        let bench = Bench::new();
        for (name, code) in [("text-area", false), ("code-editor", true)] {
            let (element, _ui) = focused(&bench, name, &[]);
            let owns = |key_code, modifiers| {
                let mut event = UIEvent::new(EventKind::KeyDown, &element);
                (event.key_code, event.modifiers) = (key_code, modifiers);
                element.as_widget().owns_key(&event)
            };
            for key in [
                keys::ENTER,
                keys::UP,
                keys::SPACE,
                keys::LEFT,
                keys::PAGE_UP,
            ] {
                assert!(owns(key, NONE), "{key}");
            }
            assert!(owns(keys::LEFT, CTRL) && !owns(keys::UP, CTRL) && !owns(65, CTRL));
            assert_eq!(
                (owns(keys::TAB, NONE), owns(keys::SLASH, CTRL)),
                (code, code)
            );
            assert!(!owns(256, NONE));
            element.blur();
            assert!(!owns(keys::ENTER, NONE));
        }
    }

    #[test]
    fn a_code_editor_indents_and_comments() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, "code-editor", &["  let a;"]);
        let area = of::<TextArea>(&element);
        ui.key_pressed(keys::END, 0, NONE);
        type_in(&ui, "\nb");
        assert_eq!(area.value(), ["  let a;", "  b"]);
        ui.key_pressed(keys::TAB, 0, NONE);
        assert_eq!(
            (area.value()[1].as_str(), area.caret()),
            ("  b  ", at(1, 5))
        );
        ui.key_pressed(i32::from(b'Z'), 0, CTRL);
        ui.key_pressed(i32::from(b'Z'), 0, CTRL);
        ui.key_pressed(i32::from(b'Z'), 0, CTRL);
        assert_eq!(area.value(), ["  let a;"], "enter is one step");

        type_in(&ui, "\nb");
        ui.key_pressed(keys::UP, 0, SHIFT);
        ui.key_pressed(keys::SLASH, 0, CTRL);
        assert_eq!(area.value(), ["//  let a;", "//  b"]);
        assert_eq!(area.selection(), Some((at(0, 5), at(1, 5))));
        ui.key_pressed(keys::SLASH, 0, CTRL);
        assert_eq!(area.value(), ["  let a;", "  b"]);
        area.select(at(0, 1), at(0, 1));
        type_in(&ui, "\n");
        assert_eq!(
            area.value(),
            [" ", "  let a;", "  b"],
            "no further than the caret was"
        );

        let (plain, ui) = focused(&bench, "text-area", &["  a"]);
        ui.key_pressed(keys::TAB, 0, NONE);
        ui.key_pressed(keys::SLASH, 0, CTRL);
        assert_eq!(of::<TextArea>(&plain).value(), ["  a"]);
        assert_eq!(of::<TextArea>(&plain).language(), None);
    }

    #[test]
    fn code_is_drawn_in_pieces() {
        let bench = Bench::new();
        let (element, _ui) = focused(&bench, "code-editor", &["let x"]);
        let area = of::<TextArea>(&element);
        let runs = || area.view().unwrap().lines[0].text.clone();
        let words: Vec<_> = runs().iter().map(|(text, _)| text.clone()).collect();
        assert_eq!(words, ["let", " ", "x"]);
        assert_eq!(runs()[0].1.font.as_deref(), Some(CODE_FONT));
        assert_ne!(runs()[0].1.color, runs()[2].1.color);
        assert_eq!(area.language(), Some(Language::JAVASCRIPT));
        area.set_language(Language::LSS);
        assert_eq!(runs()[0].1.color, runs()[2].1.color, "no keyword there");

        // A style that makes it wider moves the caret along.
        let mut styles = StyleManager::default();
        let mut bold = styles.get("Identifier").clone();
        bold.bold = Some(true);
        styles.set("Identifier", bold);
        area.set_styles(styles).select(at(0, 3), at(0, 3));
        assert_eq!(area.view().unwrap().caret.unwrap().0.x, 3.0 + 21.0);
        assert_eq!(area.cursor_at(Vec2::new(3.0 + 20.0, 5.0)), at(0, 3));
    }
}
