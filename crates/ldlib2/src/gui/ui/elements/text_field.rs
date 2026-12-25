//! `TextField` and `TagField` — a line to type in, and one for a piece of NBT.
//!
//! The typing is [`EditState`]'s. What is here is what is particular to a field: that it has a
//! [`FieldMode`], which says what may be typed and what is right, that a number can be dragged and
//! turned, and how far a text is scrolled that is wider than its field.
//!
//! # Without a font
//!
//! Everything but the pointer works. Without a [`Game::text_width`](super::Game::text_width) every
//! column is at 0, a press puts the caret at an end, and the text never scrolls. Java does as much on a
//! server.
//!
//! # `Mode`
//!
//! Ten constants, and a setter each that sets the validators, the tooltip and the wheel. Six are the
//! number types, and the configurator already has those with their ranges: [`NumberEditor`]. So there are
//! four, and one setter.
//!
//! # What was dropped
//!
//! - `setTextRegexValidator`, for there is no engine for it in this crate. The pattern of a file is kept,
//!   as [`TextField::pattern`], and whoever has one gives its answer to
//!   [`TextField::set_text_validator`].
//!
//! # Deviations
//!
//! - A validator is asked besides the mode. In Java it takes its place, and a number field with one
//!   takes numbers out of its range.
//! - `STRING` in a file is [`FieldMode::Any`], whatever the field was before. Java goes on refusing the
//!   characters an earlier mode refused.
//! - A [`TagField`] shows a tag as JSON, which is NBT but for the quotes around a name, and no tag is
//!   null. A string with a line break in it is shown, and is an error once the text is edited: NBT has
//!   no way to write one.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use serde_json::{Value, json};
use taffy::FlexDirection;

use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, Texture};
use super::super::widget::{Drag, EventKind, StyleGroup, UIElement, UIEvent, Widget};
use super::code::{Language, StyleManager};
use super::controls::Button;
use super::edit::{Cursor, EditState, Outcome, is_typeable, keys};
use super::skin::{self, texture};
use super::tag_editor::edit_tag;
use super::text::{LocalizedNumberText, Text};
use super::{Bindable, Bound, Own, ReadStyle, Toolkit, method, row, saved_text, watch};
use crate::configurator::core::{
    ConfigNumber, ConfiguratorGroup, Editor, NumberEditor, NumberType,
};
use crate::math::Range;
use crate::utils::data::CompoundTag;
use crate::utils::xml::{Element, Node, TextLine};

// ---- modes ----

/// `TextField.Mode` — what a field is for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum FieldMode {
    /// `STRING` — anything.
    #[default]
    Any,
    /// `COMPOUND_TAG`.
    Tag,
    /// `RESOURCE_LOCATION`.
    Id,
    /// `NUMBER_INT` and its like, between its limits.
    Number(NumberEditor),
}

/// The names `editorMode` has in a file.
const MODE_NAMES: [&str; 10] = [
    "INTERNAL",
    "STRING",
    "COMPOUND_TAG",
    "RESOURCE_LOCATION",
    "NUMBER_LONG",
    "NUMBER_INT",
    "NUMBER_FLOAT",
    "NUMBER_DOUBLE",
    "NUMBER_SHORT",
    "NUMBER_BYTE",
];
/// The mode a file does not say.
const INTERNAL: &str = MODE_NAMES[0];

impl FieldMode {
    /// `setNumbersOnlyInt(min, max)` and its five siblings.
    pub fn number(kind: NumberType, min: f64, max: f64) -> Self {
        let range = ConfigNumber::range(min, max);
        Self::Number(NumberEditor::new(kind, Some(&range)))
    }

    /// The mode of that name, a number between the ends of `range`. `None` for `INTERNAL`.
    fn named(name: &str, range: Range) -> Option<Self> {
        let number = |kind| {
            let (min, max) = (range.min().as_f64(), range.max().as_f64());
            Some(Self::number(kind, min, max))
        };
        match name {
            "STRING" => Some(Self::Any),
            "COMPOUND_TAG" => Some(Self::Tag),
            "RESOURCE_LOCATION" => Some(Self::Id),
            "NUMBER_LONG" => number(NumberType::Long),
            "NUMBER_INT" => number(NumberType::Integer),
            "NUMBER_FLOAT" => number(NumberType::Float),
            "NUMBER_DOUBLE" => number(NumberType::Double),
            "NUMBER_SHORT" => number(NumberType::Short),
            "NUMBER_BYTE" => number(NumberType::Byte),
            _ => None,
        }
    }

    /// `isNumber`.
    fn as_number(&self) -> Option<&NumberEditor> {
        match self {
            Self::Number(number) => Some(number),
            _ => None,
        }
    }
}

/// Whether numbers of that type have no point in them.
fn is_whole(kind: NumberType) -> bool {
    use NumberType::*;
    matches!(kind, Integer | Long | Short | Byte)
}

/// The number in a text, of that type. `None` when it has none, or one out of the type's range.
fn read_number(kind: NumberType, text: &str, sign: LocalizedNumberText) -> Option<Value> {
    if is_whole(kind) {
        let number: i64 = text.parse().ok()?;
        return Some(json!(number));
    }
    sign.parse(text).map(|number| json!(number))
}

/// `ResourceLocation.tryParse(text) != null`.
fn is_id(text: &str) -> bool {
    let (namespace, path) = text.split_once(':').unwrap_or(("", text));
    namespace.chars().all(|c| is_id_char(c) && c != '/') && path.chars().all(is_id_char)
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || "_-./".contains(c)
}

// ---- the field ----

/// What a press on a field drags, `NumberStart` and `CursorStart`.
enum FieldDrag {
    /// The number it started at.
    Number(f64),
    /// The selection.
    Selection,
}

/// A box of so many pixels, at a place in the space the element is laid out in.
pub type Area = (Vec2, Vec2);

/// `drawBackgroundAdditional`, but for the drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldView {
    /// The text as it is drawn, or the placeholder.
    pub text: TextLine,
    /// Where it starts, which may be outside of the element.
    pub position: Vec2,
    /// The colour of the runs without one.
    pub color: i32,
    /// `textShadow`.
    pub has_shadow: bool,
    /// The caret, for a field that is focused.
    pub caret: Option<Area>,
    /// What is selected, when anything is and the field is focused.
    pub selection: Option<Area>,
}

type TextCheck = Rc<dyn Fn(&str) -> bool>;
type CharCheck = Rc<dyn Fn(char) -> bool>;
type Formatter = Rc<dyn Fn(&str) -> TextLine>;

/// What a file says about a field, for an editor to go on with.
#[derive(Clone, Debug, PartialEq)]
struct FileMode {
    /// `editorMode`.
    name: &'static str,
    /// `editorRegexValidator`.
    pattern: String,
    /// `editorRange`.
    range: Range,
}

impl Default for FileMode {
    fn default() -> Self {
        Self {
            name: INTERNAL,
            pattern: String::new(),
            range: Range::of_f64(0.0, 100.0),
        }
    }
}

/// `TextField`. Its value is the last text that was right, and [`Self::raw_text`] what is in it.
pub struct TextField {
    kit: Toolkit,
    own: Own,
    edit: RefCell<EditState>,
    text: Bound<String>,
    is_error: Cell<bool>,
    mode: Cell<FieldMode>,
    text_validator: RefCell<Option<TextCheck>>,
    char_validator: RefCell<Option<CharCheck>>,
    formatter: RefCell<Option<Formatter>>,
    /// `wheelDur`, and how many decimals a number has.
    wheel: Cell<(f64, usize)>,
    offset: Cell<f32>,
    /// `revealCursorPending` — the focus comes before the press that caused it, and scrolling to the
    /// caret right then would move the text away from under the pointer.
    is_reveal_due: Cell<bool>,
    file: RefCell<FileMode>,
}

const TEXT_FIELD_STYLE: &[StyleGroup] = &[(
    "TextFieldStyle",
    &[
        P::FOCUS_OVERLAY,
        P::FONT,
        P::FONT_SIZE,
        P::TEXT_COLOR,
        P::ERROR_COLOR,
        P::CURSOR_COLOR,
        P::TEXT_SHADOW,
        P::PLACEHOLDER,
    ],
)];

impl TextField {
    /// `new TextField()`.
    pub fn new(kit: &Toolkit) -> Self {
        Self {
            kit: kit.clone(),
            own: Own::default(),
            edit: RefCell::new(EditState::new(false)),
            text: Bound::default(),
            is_error: Cell::new(false),
            mode: Cell::default(),
            text_validator: RefCell::default(),
            char_validator: RefCell::default(),
            formatter: RefCell::default(),
            wheel: Cell::new((0.0, 4)),
            offset: Cell::new(0.0),
            is_reveal_due: Cell::new(false),
            file: RefCell::default(),
        }
    }

    // ---- what it takes ----

    /// `getMode`.
    pub fn mode(&self) -> FieldMode {
        self.mode.get()
    }

    /// `setAnyString`, `setCompoundTagOnly`, `setResourceLocationOnly` and `setNumbersOnlyInt` and so on.
    /// The tooltip says which it is.
    pub fn set_mode(&self, mode: FieldMode) -> &Self {
        self.mode.set(mode);
        let lang = self.kit.game.localization();
        let tooltip = match &mode {
            FieldMode::Any => None,
            FieldMode::Tag => Some(lang.format("ldlib.gui.text_field.compound_tag", &[])),
            FieldMode::Id => Some(lang.format("ldlib.gui.text_field.resourcelocation", &[])),
            FieldMode::Number(number) => {
                let (least, most, _) = number.kind.limits();
                let (min, max) = (number.min, number.max);
                Some(match (min == least, max == most) {
                    (true, true) => lang.format("ldlib.gui.text_field.number.3", &[]),
                    (true, false) => lang.format("ldlib.gui.text_field.number.2", &[&max]),
                    (false, true) => lang.format("ldlib.gui.text_field.number.1", &[&min]),
                    (false, false) => lang.format("ldlib.gui.text_field.number.0", &[&min, &max]),
                })
            }
        };
        if let Some(own) = self.own.get() {
            own.style().set_tooltips(tooltip.into_iter().collect());
        }
        if let Some(number) = mode.as_number() {
            self.set_wheel(number.wheel, 4);
        }
        self
    }

    /// `setWheelDur` — how much a notch of the wheel adds to a number, ten times that with shift, and
    /// how many decimals it is written with.
    pub fn set_wheel(&self, step: f64, digits: usize) -> &Self {
        self.wheel.set((step, digits));
        self
    }

    /// `setTextValidator` — which texts are right. One that is not stays in the field, in another
    /// colour, and is not the value.
    pub fn set_text_validator(&self, is_right: impl Fn(&str) -> bool + 'static) -> &Self {
        self.text_validator.replace(Some(Rc::new(is_right)));
        self
    }

    /// `setCharValidator` — which characters can be typed. Any can be pasted.
    pub fn set_char_validator(&self, is_right: impl Fn(char) -> bool + 'static) -> &Self {
        self.char_validator.replace(Some(Rc::new(is_right)));
        self
    }

    /// `setFormatter` — how the text is drawn. It should say the same, for the caret goes by it.
    pub fn set_formatter(&self, format: impl Fn(&str) -> TextLine + 'static) -> &Self {
        self.formatter.replace(Some(Rc::new(format)));
        self.reveal_caret();
        self
    }

    /// `editorRegexValidator` — the pattern a file has for the text. Empty when it has none.
    pub fn pattern(&self) -> String {
        self.file.borrow().pattern.clone()
    }

    fn sign(&self) -> LocalizedNumberText {
        LocalizedNumberText(self.kit.game.decimal_separator())
    }

    fn is_right(&self, text: &str) -> bool {
        let fits = match self.mode.get() {
            FieldMode::Any => true,
            FieldMode::Tag => parse_tag(text).is_some_and(|tag| tag.is_object()),
            FieldMode::Id => is_id(text),
            FieldMode::Number(number) => read_number(number.kind, text, self.sign())
                .and_then(|value| number.accept(&value))
                .is_some(),
        };
        let validator = self.text_validator.borrow().clone();
        fits && validator.is_none_or(|validator| validator(text))
    }

    fn can_type(&self, c: char) -> bool {
        let fits = match self.mode.get() {
            FieldMode::Any | FieldMode::Tag => true,
            FieldMode::Id => c == ':' || is_id_char(c),
            FieldMode::Number(number) if is_whole(number.kind) => {
                c.is_ascii_digit() || matches!(c, '-' | '+')
            }
            FieldMode::Number(_) => self.sign().is_floating_point_character(c),
        };
        let validator = self.char_validator.borrow().clone();
        is_typeable(c) && fits && validator.is_none_or(|validator| validator(c))
    }

    // ---- what is in it ----

    /// `getRawText` — what is in the field, right or not.
    pub fn raw_text(&self) -> String {
        self.edit.borrow().line(0).to_owned()
    }

    /// `isError` — whether that is not right.
    pub fn is_error(&self) -> bool {
        self.is_error.get()
    }

    /// `getCursorPos` — how many characters are before the caret.
    pub fn caret(&self) -> usize {
        self.edit.borrow().caret().column
    }

    /// `getSelectionStart` and `getSelectionEnd`, the lesser first. `None` when nothing is selected.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let (from, to) = self.edit.borrow().selection()?;
        Some((from.column, to.column))
    }

    /// `setSelection`, and `setCursor`, for the caret goes to `to`.
    pub fn select(&self, from: usize, to: usize) -> &Self {
        let (from, to) = (Cursor::new(0, from), Cursor::new(0, to));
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

    /// `onRawTextUpdate`.
    fn on_edited(&self) {
        self.reveal_caret();
        let raw = self.raw_text();
        let is_right = self.is_right(&raw);
        self.is_error.set(!is_right);
        if is_right && self.text.replace(self.normalized(raw)) {
            self.text.notify();
        }
    }

    /// `normalizeRawTextValue` — with a point in it, for whoever reads the number.
    fn normalized(&self, raw: String) -> String {
        match self.mode.get() {
            FieldMode::Number(number) if !is_whole(number.kind) => {
                self.sign().normalize(&raw).unwrap_or(raw)
            }
            _ => raw,
        }
    }

    /// Takes the outcome of something done to the text.
    fn after(&self, outcome: Outcome) {
        match outcome {
            Outcome::Ignored => {}
            Outcome::Kept => self.reveal_caret(),
            Outcome::Edited => self.on_edited(),
        }
    }

    // ---- numbers ----

    /// `handleNumber` — writes a number, or adds it to the one that is there. False in a field that has
    /// none, or is not for any.
    fn write_number(&self, by: f64, is_added: bool) -> bool {
        let Some(NumberEditor { kind, .. }) = self.mode.get().as_number().copied() else {
            return false;
        };
        let (raw, digits) = (self.raw_text(), self.wheel.get().1);
        let now = read_number(kind, &raw, self.sign()).filter(|_| is_added);
        if now.is_none() && is_added {
            return false;
        }
        let text = if is_whole(kind) {
            let now = now.and_then(|now| now.as_i64()).unwrap_or(0);
            now.saturating_add(by as i64).to_string()
        } else {
            let now = now.and_then(|now| now.as_f64()).unwrap_or(0.0);
            self.sign().format(now + by, digits)
        };
        {
            let mut edit = self.edit.borrow_mut();
            edit.select_all();
            edit.insert(&text);
        }
        self.on_edited();
        true
    }

    // ---- the pointer ----

    /// `getStyledLine` — the text as it is drawn, whose widths are what counts.
    fn styled(&self) -> TextLine {
        let raw = self.raw_text();
        let formatter = self.formatter.borrow().clone();
        let text = match formatter {
            Some(format) => format(&raw).into(),
            None => Text::literal(raw),
        };
        let font = self.own.get().map(|own| own.text(P::FONT));
        text.resolve(&Default::default(), &font.unwrap_or_default())
    }

    /// How much larger than the font's own size it is drawn.
    fn scale(&self) -> f32 {
        let size = self.own.get().map_or(0.0, |own| own.float(P::FONT_SIZE));
        size / self.kit.game.line_height()
    }

    /// `getCursorUnderMouseX` — the column at `x` in the space the element is laid out in.
    fn column_at(&self, x: f32) -> usize {
        let start = self.own.get().map_or(0.0, |own| own.content_position().x);
        let x = (x - start + self.offset.get()) / self.scale();
        self.kit.column_at(&self.styled(), x)
    }

    /// `updateDisplayOffset` — scrolls the text so that the caret can be seen, and no further than it is
    /// long. A field without the focus shows its start.
    fn reveal_caret(&self) {
        self.is_reveal_due.set(false);
        let Some(own) = self.own.get().filter(UIElement::is_focused) else {
            self.offset.set(0.0);
            return;
        };
        /// Of the caret itself.
        const CARET: f32 = 1.0;
        let (line, scale) = (self.styled(), self.scale());
        let caret = self.kit.width_to(&line, self.caret()) * scale;
        let room = own.content_size().x - CARET;
        let mut offset = self.offset.get();
        if !(0.0..=room).contains(&(caret - offset)) {
            offset = caret - room;
        }
        let most = self.kit.line_width(&line) * scale - room;
        self.offset.set(offset.min(most).max(0.0));
    }

    /// `getDisplayOffset`.
    pub fn offset(&self) -> f32 {
        self.offset.get()
    }

    /// What to draw. `None` before it is an element.
    pub fn view(&self) -> Option<FieldView> {
        let own = self.own.get()?;
        if self.is_reveal_due.get() {
            self.reveal_caret();
        }
        let (scale, height) = (self.scale(), own.float(P::FONT_SIZE));
        let line = self.styled();
        let is_empty = self.raw_text().is_empty();
        let start = own.content_position();
        let top = (own.content_size().y - height) / 2.0;
        let position = start + Vec2::new(-self.offset.get(), top);
        let place = |column| self.kit.width_to(&line, column) * scale;
        let area = |from: f32, width| (position + Vec2::X * from, Vec2::new(width, height));
        let is_focused = own.is_focused();
        let caret = is_focused.then(|| area(place(self.caret()), 1.0));
        let selection = self.selection().filter(|_| is_focused);
        let selection = selection.map(|(from, to)| area(place(from), place(to) - place(from)));
        let text = if is_empty {
            let placeholder: Text = own.text(P::PLACEHOLDER).as_str().into();
            placeholder.resolve(&self.kit.game.localization(), &own.text(P::FONT))
        } else {
            line
        };
        Some(FieldView {
            text,
            position,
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

    /// `drawBackgroundOverlay` — what to draw over it while it is hovered or focused.
    pub fn overlay(&self) -> Texture {
        let own = self.own.get();
        let own = own.filter(|own| own.is_self_or_child_hovered() || own.is_focused());
        own.map_or(Texture::default(), |own| own.texture(P::FOCUS_OVERLAY))
    }

    // ---- events ----

    fn on_mouse_down(&self, event: &mut UIEvent) {
        if event.button != 0 {
            return;
        }
        let column = self.column_at(event.current.to_local(event.position).x);
        let at = Cursor::new(0, column);
        self.edit.borrow_mut().place(at, event.modifiers.shift);
        self.reveal_caret();
        let drag = if self.mode.get().as_number().is_some() {
            let number = self.sign().parse(&self.raw_text());
            FieldDrag::Number(number.unwrap_or(0.0))
        } else {
            FieldDrag::Selection
        };
        event
            .current
            .start_drag(Drag::new(drag, Texture::default()));
    }

    fn on_drag(&self, event: &mut UIEvent) {
        /// How many pixels are a step.
        const STEP: f32 = 4.0;
        match event.drag.as_ref().and_then(Drag::object::<FieldDrag>) {
            Some(FieldDrag::Number(start)) if event.current.is_active_in_hierarchy() => {
                let moved = event.position - event.drag_start;
                let steps = (event.current.to_local_distance(moved).x / STEP).trunc();
                self.write_number(start + self.wheel_step(event) * f64::from(steps), false);
            }
            Some(FieldDrag::Selection) => {
                let column = self.column_at(event.current.to_local(event.position).x);
                self.edit.borrow_mut().place(Cursor::new(0, column), true);
                self.reveal_caret();
            }
            _ => {}
        }
    }

    fn wheel_step(&self, event: &UIEvent) -> f64 {
        let step = self.wheel.get().0;
        if event.modifiers.shift {
            step * 10.0
        } else {
            step
        }
    }

    fn on_wheel(&self, event: &mut UIEvent) {
        let step = self.wheel_step(event);
        let step = if event.delta.y > 0.0 { step } else { -step };
        if self.is_editable() && self.write_number(step, true) {
            event.stop_propagation();
        }
    }

    fn on_key_down(&self, event: &mut UIEvent) {
        if self.owns_key(event) {
            event.stop_propagation();
        }
        let is_editable = self.is_editable();
        let mut edit = self.edit.borrow_mut();
        let outcome = edit.press(event.key_code, event.modifiers, is_editable, 1);
        drop(edit);
        self.after(outcome);
    }

    fn on_char_typed(&self, event: &mut UIEvent) {
        let typed = event.character.filter(|c| self.can_type(*c));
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

impl Bindable for TextField {
    type Value = String;

    fn bound(&self) -> &Bound<String> {
        &self.text
    }

    /// `setText`. A number is written as one, and what is none leaves the field empty. The caret is at
    /// the end.
    fn set_value(&self, text: String, notify: bool) {
        let raw = match self.mode.get() {
            FieldMode::Number(number) if !text.is_empty() => {
                let value = read_number(number.kind, &text, self.sign());
                value.map_or_else(String::new, |value| match value.as_i64() {
                    Some(whole) => whole.to_string(),
                    None => {
                        let number = value.as_f64().unwrap_or(0.0);
                        self.sign().format(number, self.wheel.get().1)
                    }
                })
            }
            _ => text.clone(),
        };
        self.is_error.set(false);
        {
            let mut edit = self.edit.borrow_mut();
            edit.set_lines(vec![raw]);
            edit.place(Cursor::new(0, usize::MAX), false);
        }
        self.reveal_caret();
        if self.text.replace(self.normalized(text)) && notify {
            self.text.notify();
        }
    }
}

impl Widget for TextField {
    fn element_name(&self) -> &str {
        "text-field"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().height(14.0).padding_all(2.0);
        let style = element.style();
        style.set_background(texture(skin::RECT_RD_SOLID));
        style.set_overflow_visible(false);
        style.set(P::FOCUS_OVERLAY, texture(skin::RECT_RD_T_SOLID));
        element.set_focusable(true);
        let on = |kind, run: fn(&Self, &mut UIEvent)| element.on(kind, method(element, run));
        on(EventKind::CharTyped, Self::on_char_typed);
        on(EventKind::KeyDown, Self::on_key_down);
        on(EventKind::MouseDown, Self::on_mouse_down);
        on(EventKind::DragSourceUpdate, Self::on_drag);
        on(EventKind::MouseWheel, Self::on_wheel);
        on(EventKind::Focus, |own, _| own.is_reveal_due.set(true));
        on(EventKind::Blur, |own, _| {
            own.edit.borrow_mut().deselect();
            own.reveal_caret();
        });
        on(EventKind::ValidateCommand, |own, event| {
            let takes = event.command.as_deref().is_some_and(EditState::takes);
            if takes && own.is_editable() {
                event.stop_propagation();
            }
        });
        on(EventKind::ExecuteCommand, Self::on_command);
        on(EventKind::LayoutChanged, |own, _| own.reveal_caret());
        watch(element, &[P::FONT_SIZE, P::FONT], Self::reveal_caret);
    }

    /// The keys it reacts to, and those about to type into it. Chords are not among them, for they come
    /// as commands, and neither are escape, tab and enter, which are for what the field is in.
    fn owns_key(&self, event: &UIEvent) -> bool {
        use keys::{BACKSPACE, DELETE, END, HOME, LEFT, RIGHT};
        let is_own = matches!(
            event.key_code,
            BACKSPACE | DELETE | LEFT | RIGHT | HOME | END
        );
        let is_chord = event.modifiers.ctrl || event.modifiers.alt;
        !is_chord && (is_own || keys::is_text(event.key_code)) && self.is_editable()
    }

    fn is_text_input(&self) -> bool {
        self.is_editable()
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        TEXT_FIELD_STYLE
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        let modes = Editor::Selector {
            candidates: MODE_NAMES.iter().map(|name| json!(name)).collect(),
            max_items: 5,
        };
        father.add(row::<Self, String>(
            element,
            ("EditorMode", modes),
            INTERNAL.to_owned(),
            |own| own.file.borrow().name.to_owned(),
            |own, name| {
                if let Some(name) = MODE_NAMES.iter().find(|own| **own == name) {
                    own.file.borrow_mut().name = name;
                    own.apply_file();
                }
            },
        ));
        let file = self.file.borrow().clone();
        if file.name == "STRING" {
            father.add(row::<Self, String>(
                element,
                ("EditorRegValidator", Editor::Text),
                String::new(),
                Self::pattern,
                |own, pattern| own.file.borrow_mut().pattern = pattern,
            ));
        }
        if file.name.starts_with("NUMBER") {
            type Ends = fn(&Range) -> f64;
            let ends: [(&str, Ends, Ends); 2] = [
                (
                    "min",
                    |range| range.min().as_f64(),
                    |range| range.max().as_f64(),
                ),
                (
                    "max",
                    |range| range.max().as_f64(),
                    |range| range.min().as_f64(),
                ),
            ];
            for (name, this, that) in ends {
                father.add(row::<Self, f64>(
                    element,
                    (
                        name,
                        Editor::Number(NumberEditor::new(NumberType::Double, None)),
                    ),
                    this(&FileMode::default().range),
                    move |own| this(&own.file.borrow().range),
                    move |own, end| {
                        let other = that(&own.file.borrow().range);
                        own.file.borrow_mut().range = Range::of_f64(end, other);
                        own.apply_file();
                    },
                ));
            }
        }
        father.add(row::<Self, String>(
            element,
            ("value", Editor::Text),
            String::new(),
            Self::raw_text,
            |own, text| own.set_value(text, true),
        ));
    }

    fn save(&self) -> CompoundTag {
        let mut saved = CompoundTag::new();
        let mut put = |name: &str, value: Value| saved.insert(name.to_owned(), value);
        if !self.raw_text().is_empty() {
            put("rawText", json!(self.raw_text()));
        }
        let file = self.file.borrow();
        if file.name != INTERNAL {
            put("editorMode", json!(file.name));
        }
        if file.name == "STRING" && !file.pattern.is_empty() {
            put("editorRegexValidator", json!(file.pattern));
        }
        if file.name.starts_with("NUMBER") {
            put("editorRange", json!(file.range));
        }
        saved
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        let initial = FileMode::default();
        let name = saved_text(saved, "editorMode");
        let range = saved.get("editorRange").cloned().unwrap_or_default();
        self.file.replace(FileMode {
            name: known_mode(name).unwrap_or(initial.name),
            pattern: saved_text(saved, "editorRegexValidator").to_owned(),
            range: serde_json::from_value(range).unwrap_or(initial.range),
        });
        self.apply_file();
        // Told about, as in Java: a `TagField` has its tag from that.
        self.set_value(saved_text(saved, "rawText").to_owned(), true);
    }

    /// `mode`, `regex-validator` and `value`.
    fn load_xml(&self, _: &UIElement, xml: &Element) {
        {
            let mut file = self.file.borrow_mut();
            file.name = xml
                .attribute("mode")
                .and_then(known_mode)
                .unwrap_or(file.name);
            if let Some(pattern) = xml.attribute("regex-validator") {
                pattern.clone_into(&mut file.pattern);
            }
        }
        self.apply_file();
        if let Some(value) = xml.attribute("value") {
            self.set_value(value.to_owned(), true);
        }
    }
}

fn known_mode(name: &str) -> Option<&'static str> {
    let is_it = |known: &&&str| known.eq_ignore_ascii_case(name);
    MODE_NAMES.iter().find(is_it).copied()
}

impl TextField {
    /// `afterDeserialize`.
    fn apply_file(&self) {
        let file = self.file.borrow().clone();
        if let Some(mode) = FieldMode::named(file.name, file.range) {
            self.set_mode(mode);
        }
    }
}

// ---- tags ----

/// `new TagParser(new StringReader(text)).readValue()`, with nothing after it. `None` when it is none.
///
/// Reading NBT is [`Element::compound_tag`]'s, which reads a compound. So the text goes into one, and as
/// one with a bracket too many could end that early, into a list in one as well. A tag is the same in
/// both, and nothing else is.
fn parse_tag(text: &str) -> Option<Value> {
    let read = |text: String| {
        let element = Element {
            children: vec![Node::Text(text)],
            ..Element::default()
        };
        element.compound_tag()?.remove("a")
    };
    let tag = read(format!("{{a:{text}}}"))?;
    let list = read(format!("{{a:[{text}]}}"))?;
    (list == Value::Array(vec![tag.clone()])).then_some(tag)
}

type TagCheck = Rc<dyn Fn(&Value) -> bool>;
type EditListener = Rc<dyn Fn(&UIElement)>;

/// `TagField`.
pub struct TagField {
    /// `textField`, a [`TextField`].
    pub field: UIElement,
    /// `editButton`, a [`Button`].
    pub button: UIElement,
    /// Null for `EndTag.INSTANCE`, which is no tag.
    tag: Bound<Value>,
    validator: Rc<RefCell<Option<TagCheck>>>,
    on_edit: RefCell<Option<EditListener>>,
}

impl TagField {
    /// `new TagField()`. Its button opens the tag in a window, with [`edit_tag`].
    pub fn new(kit: &Toolkit) -> Self {
        let field = kit.element(TextField::new(kit));
        field.add_class("__tag-field_text-field__");
        field.layout().flex(Some(1.0));
        let button = kit.element(Button::new(kit));
        button.add_class("__white_icon__");
        if let Some(widget) = button.widget::<Button>() {
            widget.show_text(false);
            widget.add_icon(texture(skin::EDIT_FILE), true);
        }
        let tools = kit.clone();
        let open: EditListener = Rc::new(move |own| {
            edit_tag(&tools, own);
        });
        Self {
            field,
            button,
            tag: Bound::default(),
            validator: Rc::default(),
            on_edit: RefCell::new(Some(open)),
        }
    }

    fn text(&self) -> Option<&TextField> {
        self.field.widget()
    }

    /// `setTagValidator` — which tags are right. Null is none at all. `setCompoundTagOnly` is
    /// `Value::is_object`, and `setListOnly` is `Value::is_array`.
    pub fn set_validator(&self, is_right: impl Fn(&Value) -> bool + 'static) -> &Self {
        self.validator.replace(Some(Rc::new(is_right)));
        self
    }

    /// Whether the validator lets `tag` through.
    pub(super) fn allows(&self, tag: &Value) -> bool {
        let validator = self.validator.borrow().clone();
        validator.is_none_or(|is_right| is_right(tag))
    }

    /// `openStructuredEditor` — what the button at its end does, given the element, in place of opening
    /// the tag in a window.
    pub fn on_edit(&self, listener: impl Fn(&UIElement) + 'static) -> &Self {
        self.on_edit.replace(Some(Rc::new(listener)));
        self
    }
}

impl Bindable for TagField {
    type Value = Value;

    fn bound(&self) -> &Bound<Value> {
        &self.tag
    }

    /// The text stays as the user wrote it when it says the same.
    fn set_value(&self, tag: Value, notify: bool) {
        if !self.tag.replace(tag.clone()) {
            return;
        }
        if let Some(field) = self.text()
            && parse_tag(&field.raw_text()).unwrap_or_default() != tag
        {
            let text = if tag.is_null() {
                String::new()
            } else {
                tag.to_string()
            };
            field.set_value(text, false);
        }
        if notify {
            self.tag.notify();
        }
    }
}

impl Widget for TagField {
    fn element_name(&self) -> &str {
        "tag-field"
    }

    fn init(&self, element: &UIElement) {
        let layout = element.layout();
        layout.flex_direction(FlexDirection::Row);
        layout.gap_all(2.0).width(Length::Percent(100.0));
        element.add_child(&self.field);
        element.add_child(&self.button);
        if let Some(field) = self.text() {
            let styles = StyleManager::default();
            field.set_formatter(move |text| styles.highlight(Language::TAG, text));
            let validator = Rc::clone(&self.validator);
            field.set_text_validator(move |text| {
                let tag = if text.is_empty() {
                    Some(Value::Null)
                } else {
                    parse_tag(text)
                };
                let validator = validator.borrow().clone();
                tag.is_some_and(|tag| validator.is_none_or(|is_right| is_right(&tag)))
            });
            let own = element.downgrade();
            field.on_change(move |text| {
                if let Some(own) = own.upgrade()
                    && let Some(own) = own.widget::<Self>()
                {
                    own.set_value(parse_tag(text).unwrap_or_default(), true);
                }
            });
        }
        if let Some(button) = self.button.widget::<Button>() {
            let own = element.downgrade();
            button.on_click(method(element, move |tag: &Self, _| {
                let listener = tag.on_edit.borrow().clone();
                if let (Some(listener), Some(own)) = (listener, own.upgrade()) {
                    listener(&own);
                }
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Bench, CTRL, NONE, SHIFT, TestGame, click, drag, of, wheel};
    use super::*;
    use crate::gui::ui::widget::ModularUI;
    use crate::gui::ui::widget::fixture::restyle;

    /// A field of 64 by 14 with the focus. That leaves 60 pixels, or ten characters.
    fn focused(bench: &Bench, attributes: &str) -> (UIElement, ModularUI) {
        let element = bench.load(&format!(r#"<text-field style="width: 64" {attributes}/>"#));
        let ui = bench.show(&element);
        element.focus();
        (element, ui)
    }

    fn type_in(ui: &ModularUI, text: &str) {
        for c in text.chars() {
            ui.char_typed(c);
        }
    }

    fn heard(field: &TextField) -> Rc<RefCell<Vec<String>>> {
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let log = Rc::clone(&heard);
        field.on_change(move |text| log.borrow_mut().push(text.clone()));
        heard
    }

    #[test]
    fn typing_goes_to_the_caret_and_over_the_selection() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, "");
        let field = of::<TextField>(&element);
        let heard = heard(field);
        type_in(&ui, "helo§\n");
        assert_eq!(
            (field.value(), field.caret(), field.selection()),
            ("helo".into(), 4, None)
        );
        ui.key_pressed(keys::LEFT, 0, NONE);
        type_in(&ui, "l");
        assert_eq!((field.raw_text(), field.caret()), ("hello".into(), 4));
        assert_eq!(heard.take(), ["h", "he", "hel", "helo", "hello"]);

        ui.key_pressed(keys::HOME, 0, SHIFT);
        assert_eq!((field.caret(), field.selection()), (0, Some((0, 4))));
        type_in(&ui, "J");
        assert_eq!(
            (field.value(), field.caret(), field.selection()),
            ("Jo".into(), 1, None)
        );
        for _ in 0..5 {
            ui.key_pressed(keys::RIGHT, 0, NONE);
        }
        assert_eq!(field.caret(), 2, "the end");
        for _ in 0..5 {
            ui.key_pressed(keys::BACKSPACE, 0, NONE);
        }
        assert_eq!((field.value(), field.caret()), (String::new(), 0));
        ui.key_pressed(keys::DELETE, 0, NONE);
        assert_eq!(field.value(), "", "nothing to take");
    }

    #[test]
    fn a_key_is_the_fields_while_it_can_be_typed_into() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, "");
        let outer: Rc<RefCell<Vec<i32>>> = Rc::default();
        let log = Rc::clone(&outer);
        element
            .parent()
            .unwrap()
            .on(EventKind::KeyDown, move |event| {
                log.borrow_mut().push(event.key_code)
            });
        let escape = 256;
        let press = |modifiers| {
            for key in [
                keys::SPACE,
                65,
                keys::LEFT,
                keys::DELETE,
                keys::ENTER,
                keys::TAB,
                escape,
            ] {
                ui.key_pressed(key, 0, modifiers);
            }
            outer.take()
        };
        assert_eq!(press(NONE), [keys::ENTER, keys::TAB, escape]);
        assert_eq!(press(CTRL).len(), 7);
        assert!(element.as_widget().is_text_input());
        element.set_active(false);
        assert_eq!(press(NONE).len(), 7);
        assert!(!element.as_widget().is_text_input());
        type_in(&ui, "x");
        assert_eq!(of::<TextField>(&element).value(), "");
    }

    #[test]
    fn the_pointer_places_the_caret_and_selects() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, r#"value="abcdef""#);
        let field = of::<TextField>(&element);
        // The text starts at 2, and a character is 6 wide.
        for (x, column) in [(2.0, 0), (4.9, 0), (5.1, 1), (14.0, 2), (60.0, 6)] {
            click(&ui, x, 7.0);
            assert_eq!((field.caret(), field.selection()), (column, None), "{x}");
        }
        drag(&ui, (14.0, 7.0), (32.0, 7.0));
        assert_eq!((field.caret(), field.selection()), (5, Some((2, 5))));
        let view = field.view().unwrap();
        assert_eq!(
            view.selection,
            Some((Vec2::new(14.0, 2.5), Vec2::new(18.0, 9.0)))
        );
        assert_eq!(
            view.caret,
            Some((Vec2::new(32.0, 2.5), Vec2::new(1.0, 9.0)))
        );
        drag(&ui, (14.0, 7.0), (-500.0, 7.0));
        assert_eq!(field.selection(), Some((0, 2)));
        ui.set_modifiers(SHIFT);
        click(&ui, 26.0, 7.0);
        assert_eq!(
            (field.caret(), field.selection()),
            (4, Some((2, 4))),
            "from where it was"
        );

        assert_eq!(field.overlay(), texture(skin::RECT_RD_T_SOLID));
        element.blur();
        ui.mouse_moved(Vec2::new(150.0, 90.0));
        assert_eq!(
            (field.selection(), field.overlay()),
            (None, Texture::default())
        );
        assert_eq!(field.view().unwrap().caret, None);
    }

    #[test]
    fn a_long_text_is_scrolled_to_the_caret() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, "");
        let field = of::<TextField>(&element);
        type_in(&ui, "abcdefghij");
        // 59 for the text, and one for the caret behind it.
        assert_eq!(field.offset(), 1.0);
        type_in(&ui, "klmno");
        assert_eq!(
            (field.offset(), field.view().unwrap().position.x),
            (31.0, 2.0 - 31.0)
        );
        for _ in 0..9 {
            ui.key_pressed(keys::LEFT, 0, NONE);
        }
        assert_eq!(field.offset(), 31.0, "it can still be seen");
        ui.key_pressed(keys::HOME, 0, NONE);
        assert_eq!(field.offset(), 0.0);
        ui.key_pressed(keys::END, 0, NONE);
        assert_eq!(field.offset(), 31.0);
        restyle(&element, "width: 88");
        ui.settle();
        assert_eq!(field.offset(), 7.0, "as far as it needs");
        element.blur();
        assert_eq!(field.offset(), 0.0);

        // A press is about the text as it was seen.
        click(&ui, 2.0 + 6.0, 7.0);
        assert_eq!(field.caret(), 1);
        restyle(&element, "font-size: 18; height: 30");
        ui.settle();
        click(&ui, 2.0 + 12.0 * 3.0, 7.0);
        assert_eq!(field.caret(), 3, "twice as large");
    }

    #[test]
    fn a_text_that_is_not_right_is_not_the_value() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, "");
        let field = of::<TextField>(&element);
        let heard = heard(field);
        field.set_text_validator(|text| !text.contains('!'));
        field.set_char_validator(|c| c != 'x');
        type_in(&ui, "ax!");
        assert_eq!(
            (field.raw_text(), field.value(), field.is_error()),
            ("a!".into(), "a".into(), true)
        );
        assert_eq!(field.view().unwrap().color, element.int(P::ERROR_COLOR));
        ui.key_pressed(keys::BACKSPACE, 0, NONE);
        assert_eq!(
            (field.is_error(), heard.take()),
            (false, vec!["a".to_owned()])
        );

        field.set_value(String::new(), false);
        let view = field.view().unwrap();
        assert_eq!(
            (view.text[0].0.as_str(), view.color),
            ("text_field.empty", skin::PLACEHOLDER_COLOR)
        );
        assert!(!view.has_shadow && heard.take().is_empty());
    }

    #[test]
    fn an_id_and_a_tag_are_checked() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, r#"mode="resource_location""#);
        let field = of::<TextField>(&element);
        type_in(&ui, "Mod: a/b_c");
        assert_eq!(
            (field.value(), field.is_error()),
            ("od:a/b_c".into(), false)
        );
        type_in(&ui, ":");
        assert!(field.is_error());
        assert_eq!(
            element.style().tooltips(),
            ["ldlib.gui.text_field.resourcelocation"]
        );

        field
            .set_mode(FieldMode::Tag)
            .set_value(String::new(), false);
        type_in(&ui, "{a:1b");
        assert!(field.is_error());
        type_in(&ui, "}");
        assert!(!field.is_error());
        field.set_mode(FieldMode::Any);
        type_in(&ui, " !");
        assert_eq!(field.value(), "{a:1b} !");
    }

    #[test]
    fn a_number_is_typed_turned_and_dragged() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, "");
        let field = of::<TextField>(&element);
        field.set_mode(FieldMode::number(NumberType::Integer, -5.0, 50.0));
        type_in(&ui, "4x2.");
        assert_eq!((field.value(), field.is_error()), ("42".into(), false));
        wheel(&ui, 10.0, 7.0, (0.0, 1.0));
        assert_eq!((field.value(), field.caret()), ("43".into(), 2));
        ui.set_modifiers(SHIFT);
        wheel(&ui, 10.0, 7.0, (0.0, 1.0));
        assert_eq!(
            (field.raw_text(), field.value()),
            ("53".into(), "43".into())
        );
        assert!(field.is_error(), "there are 50");
        wheel(&ui, 10.0, 7.0, (0.0, -1.0));
        assert_eq!(field.value(), "43");
        ui.set_modifiers(NONE);

        drag(&ui, (10.0, 7.0), (13.0, 7.0));
        assert_eq!(field.value(), "43", "not far enough");
        drag(&ui, (10.0, 7.0), (-31.0, 7.0));
        assert_eq!(field.value(), "33");
        ui.key_pressed(i32::from(b'Z'), 0, CTRL);
        assert_eq!(field.value(), "43");
        element.set_active(false);
        drag(&ui, (10.0, 7.0), (50.0, 7.0));
        assert_eq!(field.value(), "43");

        field.set_value("007".into(), false);
        assert_eq!(
            (field.raw_text(), field.value()),
            ("7".into(), "007".into())
        );
        field.set_value("seven".into(), false);
        assert_eq!(field.raw_text(), "");
        assert!(!field.write_number(1.0, true), "there is none");
    }

    #[test]
    fn a_number_with_a_comma_has_a_point_for_the_program() {
        let game = TestGame {
            comma: true,
            ..TestGame::default()
        };
        let bench = Bench::with(game);
        let (element, ui) = focused(&bench, "");
        let field = of::<TextField>(&element);
        field.set_mode(FieldMode::number(NumberType::Float, f64::MIN, f64::MAX));
        type_in(&ui, "1,5");
        assert_eq!(
            (field.raw_text(), field.value()),
            ("1,5".into(), "1.5".into())
        );
        wheel(&ui, 10.0, 7.0, (0.0, 1.0));
        assert_eq!(
            (field.raw_text(), field.value()),
            ("1,6".into(), "1.6".into())
        );
        field.set_value("0.123456".into(), false);
        assert_eq!(
            (field.raw_text(), field.value()),
            ("0,1235".into(), "0.123456".into())
        );
    }

    #[test]
    fn the_tooltip_says_what_is_allowed() {
        let bench = Bench::new();
        let element = bench.tools.element(TextField::new(&bench.tools));
        let field = of::<TextField>(&element);
        let _ui = bench.show(&element);
        let tooltip = |min, max| {
            field.set_mode(FieldMode::number(NumberType::Byte, min, max));
            _ui.settle();
            element.style().tooltips().join("")
        };
        let ends = [
            (-128.0, 127.0, 3),
            (-128.0, 5.0, 2),
            (5.0, 127.0, 1),
            (5.0, 6.0, 0),
        ];
        for (min, max, number) in ends {
            assert_eq!(
                tooltip(min, max),
                format!("ldlib.gui.text_field.number.{number}")
            );
        }
        field.set_mode(FieldMode::Any);
        _ui.settle();
        assert_eq!(element.style().tooltips(), [""; 0]);
    }

    #[test]
    fn chords_copy_cut_paste_and_undo() {
        let bench = Bench::new();
        let (element, ui) = focused(&bench, r#"value="one two""#);
        let field = of::<TextField>(&element);
        let chord = |key: u8| ui.key_pressed(key.into(), 0, CTRL);
        ui.key_pressed(keys::LEFT, 0, CTRL);
        assert_eq!(field.caret(), 4);
        ui.key_pressed(keys::BACKSPACE, 0, CTRL);
        assert_eq!(field.value(), "two");
        chord(b'A');
        assert_eq!(field.selection(), Some((0, 3)));
        chord(b'X');
        assert_eq!(
            (field.value(), bench.game.clipboard.borrow().as_str()),
            (String::new(), "two")
        );
        chord(b'V');
        chord(b'V');
        assert_eq!(field.value(), "twotwo");
        for expected in ["two", "", "two", "one two", "one two"] {
            chord(b'Z');
            assert_eq!(field.value(), expected);
        }
        chord(b'Y');
        assert_eq!(field.value(), "two");

        // Without a focus, nobody asks for them.
        element.blur();
        assert!(!ui.dispatch_command("copy"));
    }

    #[test]
    fn a_field_is_saved_with_what_it_takes() {
        let bench = Bench::new();
        let element = bench.load(r#"<text-field mode="number_int" value="42"/>"#);
        let saved = element.save();
        assert_eq!(
            (&saved["editorMode"], &saved["rawText"]),
            (&json!("NUMBER_INT"), &json!("42"))
        );
        let copy = bench.copy(&element);
        let field = of::<TextField>(&copy);
        assert_eq!(
            field.mode(),
            FieldMode::number(NumberType::Integer, 0.0, 100.0)
        );
        assert_eq!((field.value(), copy.save()), ("42".into(), saved));

        let element = bench.load(r#"<text-field mode="string" regex-validator="[a-z]+"/>"#);
        assert_eq!(of::<TextField>(&bench.copy(&element)).pattern(), "[a-z]+");
        let mut group = ConfiguratorGroup::default();
        element.as_widget().build_configurator(&element, &mut group);
        let names: Vec<_> = group
            .configurators
            .iter()
            .map(|row| row.name.as_str())
            .collect();
        assert_eq!(names, ["EditorMode", "EditorRegValidator", "value"]);
        let mode = group.configurators[0].as_value().unwrap();
        assert!(mode.edit(json!("NUMBER_BYTE")).is_some());
        let mut group = ConfiguratorGroup::default();
        element.as_widget().build_configurator(&element, &mut group);
        let max = group.configurators[2].as_value().unwrap();
        assert!(max.edit(json!(7.0)).is_some());
        let mode = of::<TextField>(&element).mode();
        assert_eq!(mode, FieldMode::number(NumberType::Byte, 0.0, 7.0));
    }

    #[test]
    fn a_tag_is_read_whole_or_not_at_all() {
        for (text, expected) in [
            ("{a: 1b, b: [x, 'y']}", json!({ "a": 1, "b": ["x", "y"] })),
            (" [1, 2] ", json!([1, 2])),
            ("5", json!(5)),
            ("\"a:b\"", json!("a:b")),
        ] {
            assert_eq!(parse_tag(text), Some(expected), "{text}");
        }
        for text in [
            "", " ", "1,2", "1,a:2", "1],a:[2", "1}{a:1", "{", "{a:1}}", "[1", "a:b",
        ] {
            assert_eq!(parse_tag(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_tag_field_has_the_tag_of_its_text() {
        let bench = Bench::new();
        let element = bench.load("<tag-field/>");
        let tag = of::<TagField>(&element);
        let field = of::<TextField>(&tag.field);
        let ui = bench.show(&element);
        tag.field.focus();
        type_in(&ui, "{a: 1");
        assert!(field.is_error() && tag.value().is_null());
        type_in(&ui, " }");
        assert_eq!((field.is_error(), tag.value()), (false, json!({ "a": 1 })));
        assert_eq!(field.raw_text(), "{a: 1 }", "as it was written");
        let colors = field.view().unwrap().text;
        assert!(colors.len() > 3 && colors[0].1.color.is_some());

        assert_eq!(
            of::<TagField>(&bench.copy(&element)).value(),
            json!({ "a": 1 })
        );

        tag.set_value(json!([true]), true);
        assert_eq!(field.raw_text(), "[true]");
        tag.set_validator(Value::is_object);
        type_in(&ui, " ");
        assert!(field.is_error(), "a list is not wanted");
        tag.set_value(Value::Null, true);
        assert_eq!(field.raw_text(), "");

        let edited = Rc::new(Cell::new(0));
        let counted = Rc::clone(&edited);
        tag.on_edit(move |own| {
            assert_eq!(&*own.element_name(), "tag-field");
            counted.set(counted.get() + 1);
        });
        let at = tag.button.position();
        click(&ui, at.x + 3.0, at.y + 3.0);
        assert_eq!(edited.get(), 1);
    }
}
