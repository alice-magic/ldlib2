//! `TextElement`, `Label` and `LocalizedNumberText` — text to read, and numbers as the user writes them.
//!
//! `Label` is a `TextElement` of another name and height, that can be bound. Both are [`TextElement`]
//! here, and both can.
//!
//! # `Component`
//!
//! Is [`Text`]: runs, each a text or a translation key with a style. Its other kinds, key binds and
//! scores and the like, have nothing to do in an element. The file form is Minecraft's.
//!
//! # `Font`
//!
//! Is [`Game::text_width`](super::Game::text_width). With that and nothing else there is wrapping,
//! alignment, rolling, adaptive sizes, and the way between a point and a column, for which [`Toolkit`]
//! has methods here. Without it every text is 0 wide and in one line, or one for each line break. Java
//! does none of this on a server.
//!
//! # Deviations
//!
//! - `adaptive-width` is as wide as the widest line. Java takes the first.
//! - The lines of a text in XML are lines. Java puts them together without a break.
//! - Text is not wrapped before it has a width. Java wraps it at 0 until then, and an adaptive height
//!   goes there and back.

use std::cell::RefCell;

use glam::Vec2;
use serde_json::{Map, Value, json};

use super::super::style::engine::StyleOrigin;
use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::Length;
use super::super::widget::{EventKind, StyleGroup, UIElement, Widget, XmlLoader};
use super::keywords::{Horizontal, TextWrap, Vertical};
use super::{Bindable, Bound, Own, ReadStyle, Toolkit, method, row, watch};
use crate::configurator::core::{ConfiguratorGroup, Editor};
use crate::utils::color::ColorUtils;
use crate::utils::data::CompoundTag;
use crate::utils::text::{Localization, TextUtilities};
use crate::utils::xml::{Element, TextLine, TextStyle};

// ---- text ----

/// A part of a [`Text`] that looks the same all through.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    /// What it says, or the key of it.
    pub content: String,
    /// `Component.translatable`, and not `Component.literal`.
    pub is_key: bool,
    /// `getStyle`.
    pub style: TextStyle,
}

/// `Component` — text as an element shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text(pub Vec<Run>);

impl From<&str> for Text {
    /// `setText(String)`, which takes it for a key. One without a translation is its own.
    fn from(key: &str) -> Self {
        Self::plain(key, true)
    }
}

impl From<TextLine> for Text {
    fn from(runs: TextLine) -> Self {
        let run = |(content, style)| Run {
            content,
            is_key: false,
            style,
        };
        Self(runs.into_iter().map(run).collect())
    }
}

/// The styles that are on, off or not said, with their names in a file.
type Switches<'a> = [(&'static str, &'a mut Option<bool>); 5];

fn switches(style: &mut TextStyle) -> Switches<'_> {
    [
        ("bold", &mut style.bold),
        ("italic", &mut style.italic),
        ("underlined", &mut style.underlined),
        ("strikethrough", &mut style.strikethrough),
        ("obfuscated", &mut style.obfuscated),
    ]
}

impl Text {
    /// `Component.literal(text)`.
    pub fn literal(text: impl Into<String>) -> Self {
        Self::plain(text, false)
    }

    fn plain(content: impl Into<String>, is_key: bool) -> Self {
        Self(vec![Run {
            content: content.into(),
            is_key,
            style: TextStyle::default(),
        }])
    }

    /// `withColor`.
    pub fn colored(mut self, color: i32) -> Self {
        for run in &mut self.0 {
            run.style.color = Some(color);
        }
        self
    }

    /// The runs as they are read, and [`TextUtilities.withFont`](TextUtilities): in `font` where they
    /// have none of their own.
    pub fn resolve(&self, lang: &Localization, font: &str) -> TextLine {
        let runs = self.0.iter().map(|run| {
            let text = if run.is_key {
                lang.format(&run.content, &[])
            } else {
                run.content.clone()
            };
            let mut style = run.style.clone();
            style.font.get_or_insert_with(|| font.to_owned());
            (text, style)
        });
        runs.collect()
    }

    /// `ComponentSerialization.CODEC.encodeStart`.
    pub fn to_json(&self) -> Value {
        if let [run] = &self.0[..] {
            return run.to_json();
        }
        // The first of a list would lend the others its style.
        let runs: Vec<_> = self.0.iter().map(Run::to_json).collect();
        json!({ "text": "", "extra": runs })
    }

    /// `ComponentSerialization.CODEC.parse`. Nothing for what is not a text.
    pub fn from_json(saved: &Value) -> Self {
        let mut runs = Vec::new();
        Run::read(saved, &TextStyle::default(), &mut runs);
        Self(runs)
    }
}

impl Run {
    fn to_json(&self) -> Value {
        let mut saved = Map::new();
        let name = if self.is_key { "translate" } else { "text" };
        saved.insert(name.to_owned(), json!(self.content));
        let mut style = self.style.clone();
        for (name, value) in switches(&mut style) {
            if let Some(is_on) = value {
                saved.insert(name.to_owned(), json!(is_on));
            }
        }
        if let Some(color) = style.color {
            // Minecraft knows no alpha.
            let is_opaque = ColorUtils::alpha_i(color) == 255;
            let color = if is_opaque {
                format!("#{:06x}", color & 0xff_ffff)
            } else {
                format!("#{color:08x}")
            };
            saved.insert("color".to_owned(), json!(color));
        }
        let events = [
            ("font", style.font.map(Value::from)),
            (
                "hoverEvent",
                style
                    .hover_info
                    .map(|text| json!({ "action": "show_text", "contents": text })),
            ),
            (
                "clickEvent",
                style
                    .click_url
                    .map(|url| json!({ "action": "open_url", "value": url })),
            ),
        ];
        for (name, value) in events {
            saved.extend(value.map(|value| (name.to_owned(), value)));
        }
        Value::Object(saved)
    }

    /// Reads a component into its runs. What is in it has its style, but for what it says itself.
    fn read(saved: &Value, around: &TextStyle, runs: &mut Vec<Self>) {
        let text = |value: Option<&Value>| Some(value?.as_str()?.to_owned());
        let mut push = |content: String, is_key, style: &TextStyle| {
            if !content.is_empty() {
                let style = style.clone();
                runs.push(Self {
                    content,
                    is_key,
                    style,
                });
            }
        };
        match saved {
            Value::String(content) => push(content.clone(), false, around),
            Value::Array(parts) => {
                let mut style = around.clone();
                for (index, part) in parts.iter().enumerate() {
                    if index == 0 && part.is_object() {
                        style = Self::style_in(part, around);
                    }
                    Self::read(part, &style, runs);
                }
            }
            Value::Object(_) => {
                let style = Self::style_in(saved, around);
                match text(saved.get("translate")) {
                    Some(key) => push(key, true, &style),
                    None => push(text(saved.get("text")).unwrap_or_default(), false, &style),
                }
                for part in saved
                    .get("extra")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    Self::read(part, &style, runs);
                }
            }
            _ => {}
        }
    }

    fn style_in(saved: &Value, around: &TextStyle) -> TextStyle {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let mut style = around.clone();
        for (name, value) in switches(&mut style) {
            *value = saved.get(name).and_then(Value::as_bool).or(*value);
        }
        let color = saved["color"].as_str().filter(|color| color.is_ascii());
        style.color = color.and_then(ColorUtils::parse_color).or(style.color);
        style.font = text(&saved["font"]).or(style.font);
        style.hover_info = text(&saved["hoverEvent"]["contents"]).or(style.hover_info);
        style.click_url = text(&saved["clickEvent"]["value"]).or(style.click_url);
        style
    }
}

// ---- measuring ----

impl Toolkit {
    /// `stringWidth(line)`, at the font's own size.
    pub fn line_width(&self, line: &[(String, TextStyle)]) -> f32 {
        let widths = line
            .iter()
            .map(|(text, style)| self.game.text_width(text, style));
        widths.sum()
    }

    /// `stringWidth(truncateStyled(line, column))` — how far in the start of a column is.
    pub fn width_to(&self, line: &[(String, TextStyle)], column: usize) -> f32 {
        let runs = TextUtilities::truncate_styled(line, column);
        let widths = runs
            .iter()
            .map(|(text, style)| self.game.text_width(text, style));
        widths.sum()
    }

    /// The other way round: the column that starts nearest to `x`. This is what the `substrByWidth` of
    /// `getCursorUnderMouse` is for.
    pub fn column_at(&self, line: &[(String, TextStyle)], x: f32) -> usize {
        let (mut column, mut left) = (0, 0.0);
        for (text, style) in line {
            for c in text.chars() {
                let width = self.char_width(c, style);
                if x <= left + width / 2.0 {
                    return column;
                }
                left += width;
                column += 1;
            }
        }
        column
    }

    fn char_width(&self, c: char, style: &TextStyle) -> f32 {
        self.game.text_width(c.encode_utf8(&mut [0; 4]), style)
    }

    /// `Font.split` — breaks a text at its line breaks, and where a line would be wider than `max_width`:
    /// at the last space, which goes, or else before the character that is too much. A line has one
    /// character at least.
    pub fn split(&self, text: &[(String, TextStyle)], max_width: f32) -> Vec<TextLine> {
        let chars: Vec<_> = text
            .iter()
            .flat_map(|(text, style)| text.chars().map(move |c| (c, style)))
            .collect();
        let join = |chars: &[(char, &TextStyle)]| {
            let runs = chars.chunk_by(|(_, a), (_, b)| std::ptr::eq(*a, *b));
            let run = |run: &[(char, &TextStyle)]| {
                (run.iter().map(|(c, _)| c).collect(), run[0].1.clone())
            };
            runs.map(run).collect::<TextLine>()
        };
        let mut lines = Vec::new();
        let (mut start, mut at, mut width, mut space) = (0, 0, 0.0, None);
        while let Some((c, style)) = chars.get(at) {
            if *c == ' ' {
                space = Some(at);
            }
            let end = if *c == '\n' {
                Some(at)
            } else {
                width += self.char_width(*c, style);
                (width > max_width && at > start).then(|| space.unwrap_or(at))
            };
            at += 1;
            if let Some(end) = end {
                lines.push(join(&chars[start..end]));
                // The character it broke at is gone, unless it is one to read.
                start = end + usize::from(matches!(chars[end].0, ' ' | '\n'));
                (at, width, space) = (start, 0.0, None);
            }
        }
        if start < chars.len() || matches!(chars.last(), Some(('\n', _))) {
            lines.push(join(&chars[start..]));
        }
        lines
    }
}

// ---- the element ----

/// A line of a [`TextElement`], as it is on the screen. It is as high as `font-size`.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnLine {
    /// What it says.
    pub text: TextLine,
    /// Where it starts, in the space the element is laid out in.
    pub position: Vec2,
}

/// `TextElement` and `Label`.
pub struct TextElement {
    kit: Toolkit,
    own: Own,
    is_label: bool,
    text: Bound<Text>,
    /// `formattedLines`, and how wide each is as drawn.
    lines: RefCell<Vec<(TextLine, f32)>>,
}

impl TextElement {
    /// `new TextElement()`.
    pub fn new(kit: &Toolkit) -> Self {
        Self {
            kit: kit.clone(),
            own: Own::default(),
            is_label: false,
            text: Bound::default(),
            lines: RefCell::default(),
        }
    }

    /// `new Label()`.
    pub fn label(kit: &Toolkit) -> Self {
        Self {
            is_label: true,
            text: Bound::new("Label".into()),
            ..Self::new(kit)
        }
    }

    fn initial(&self) -> Text {
        if self.is_label {
            "Label".into()
        } else {
            Text::default()
        }
    }

    /// `setText`. A `&str` is a translation key; for one that is not, there is [`Text::literal`].
    pub fn set_text(&self, text: impl Into<Text>) -> &Self {
        self.set_value(text.into(), true);
        self
    }

    /// `recompute` — wraps the text again. It does that by itself for every change but one of the
    /// language.
    pub fn recompute(&self) {
        let Some(own) = self.own.get() else {
            return;
        };
        let (is_adaptive, font_size) = (own.flag(P::ADAPTIVE_WIDTH), own.float(P::FONT_SIZE));
        let does_wrap = matches!(own.keyword(P::TEXT_WRAP), TextWrap::Wrap | TextWrap::Hide);
        let room = own.content_size().x;
        let max_width = if does_wrap && !is_adaptive && room > 0.0 {
            room
        } else {
            f32::MAX
        };
        let text = self.text.get();
        let text = text.resolve(&self.kit.game.localization(), &own.text(P::FONT));
        let lines = TextUtilities::compute_formatted_lines(
            self.kit.game.line_height(),
            font_size,
            max_width,
            |width| self.kit.split(&text, width as f32),
            |line| self.kit.line_width(line),
        );
        // On top of the padding. What the text takes is rounded differently in each sum, and would never
        // settle if it were in the difference.
        let padding = own.size() - own.content_size();
        let layout = own.layout().at(StyleOrigin::Important);
        if is_adaptive {
            let widest = lines.iter().map(|(_, width)| *width).fold(0.0, f32::max);
            layout.width(widest + padding.x);
        } else {
            layout.unset(P::WIDTH);
        }
        if own.flag(P::ADAPTIVE_HEIGHT) {
            let spacing = own.float(P::LINE_SPACING);
            let height = lines.len() as f32 * (font_size + spacing) - spacing;
            layout.height(height.max(0.0) + padding.y);
        } else {
            layout.unset(P::HEIGHT);
        }
        self.lines.replace(lines);
    }

    /// `drawBackgroundAdditional`, but for the drawing: the lines and where they go, at a time in
    /// milliseconds that only a text that rolls looks at. Their colour, unless a run has its own, and
    /// their shadow are properties.
    pub fn drawn(&self, millis: u64) -> Vec<DrawnLine> {
        let Some(own) = self.own.get() else {
            return Vec::new();
        };
        let (start, room) = (own.content_position(), own.content_size());
        let spacing = own.float(P::LINE_SPACING);
        let step = own.float(P::FONT_SIZE) + spacing;
        let wrap: TextWrap = own.keyword(P::TEXT_WRAP);
        let lines = self.lines.borrow();
        let shown = if wrap == TextWrap::Hide {
            1
        } else {
            lines.len()
        };
        let lines = &lines[..shown.min(lines.len())];
        let free = room.y - (lines.len() as f32 * step - spacing);
        let top = match own.keyword(P::VERTICAL_ALIGN) {
            Vertical::Top => 0.0,
            Vertical::Center => free / 2.0,
            Vertical::Bottom => free,
        };
        let rolls =
            wrap == TextWrap::Roll || wrap == TextWrap::HoverRoll && own.is_self_or_child_hovered();
        let left = |width: f32| {
            let free = room.x - width;
            if rolls && free < 0.0 {
                let way = room.x + width + 10.0;
                let speed = own.float(P::ROLL_SPEED);
                let gone = if speed > 0.0 {
                    speed * (millis % 1_000_000) as f32 / 10.0 % way
                } else {
                    way / 2.0
                };
                return room.x - gone;
            }
            match own.keyword(P::HORIZONTAL_ALIGN) {
                Horizontal::Left => 0.0,
                Horizontal::Center => free.max(0.0) / 2.0,
                Horizontal::Right => free,
            }
        };
        let place = |(index, (text, width)): (usize, &(TextLine, f32))| DrawnLine {
            text: text.clone(),
            position: start + Vec2::new(left(*width), top + index as f32 * step),
        };
        lines.iter().enumerate().map(place).collect()
    }
}

impl Bindable for TextElement {
    type Value = Text;

    fn bound(&self) -> &Bound<Text> {
        &self.text
    }

    fn set_value(&self, text: Text, notify: bool) {
        if self.text.replace(text) {
            self.recompute();
            if notify {
                self.text.notify();
            }
        }
    }
}

const TEXT_STYLE: &[StyleGroup] = &[(
    "TextStyle",
    &[
        P::ADAPTIVE_HEIGHT,
        P::ADAPTIVE_WIDTH,
        P::VERTICAL_ALIGN,
        P::HORIZONTAL_ALIGN,
        P::TEXT_WRAP,
        P::ROLL_SPEED,
        P::FONT,
        P::FONT_SIZE,
        P::TEXT_COLOR,
        P::TEXT_SHADOW,
        P::LINE_SPACING,
    ],
)];

impl Widget for TextElement {
    fn element_name(&self) -> &str {
        if self.is_label { "label" } else { "text" }
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        if self.is_label {
            element.layout().height(9.0);
        }
        element.on(
            EventKind::LayoutChanged,
            method(element, |own: &Self, _| own.recompute()),
        );
        const WATCHED: &[super::PropertyId] = &[
            P::ADAPTIVE_WIDTH,
            P::ADAPTIVE_HEIGHT,
            P::TEXT_WRAP,
            P::FONT_SIZE,
            P::FONT,
            P::LINE_SPACING,
        ];
        watch(element, WATCHED, Self::recompute);
        self.recompute();
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        TEXT_STYLE
    }

    /// The text as a key. Editing one of several runs makes it one.
    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        let words = |text: Text| {
            text.0
                .into_iter()
                .map(|run| run.content)
                .collect::<String>()
        };
        father.add(row::<Self, String>(
            element,
            ("value", Editor::Text),
            words(self.initial()),
            move |own| words(own.value()),
            |own, text| own.set_value(text.as_str().into(), true),
        ));
    }

    fn save(&self) -> CompoundTag {
        let mut saved = CompoundTag::new();
        if self.value() != self.initial() {
            saved.insert("text".to_owned(), self.value().to_json());
        }
        saved
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        let text = saved.get("text").map(Text::from_json);
        self.set_value(text.unwrap_or_else(|| self.initial()), false);
    }

    fn load_xml(&self, _: &UIElement, xml: &Element) {
        let lines = xml.text_lines(&TextStyle::default(), &self.kit.game.localization());
        if !lines.is_empty() {
            let line_break = [("\n".to_owned(), TextStyle::default())];
            let runs: TextLine = lines.join(&line_break[..]);
            self.set_value(runs.into(), true);
        }
    }

    /// `not able to add children for text`.
    fn load_xml_child(&self, _: &UIElement, _: &Element, _: &XmlLoader<'_>) -> bool {
        true
    }
}

impl Toolkit {
    /// `UIElementProvider.text(textMapper)` for one candidate — a line that rolls while it is under the
    /// pointer.
    pub fn text_row(&self, text: impl Into<Text>) -> UIElement {
        let label = self.element(TextElement::label(self));
        let style = label.style();
        style.set(P::TEXT_WRAP, TextWrap::HoverRoll);
        style.set(P::VERTICAL_ALIGN, Vertical::Center);
        style.set_overflow_visible(false);
        if let Some(widget) = label.widget::<TextElement>() {
            widget.set_text(text);
        }
        label
    }

    /// The text part of a button or a tab: in the middle, as high as there is room and as wide as the
    /// text.
    pub(super) fn caption(&self, text: TextElement, class: &str) -> UIElement {
        let caption = self.element(text);
        caption.add_class(class);
        caption.layout().height(Length::Percent(100.0));
        let style = caption.style();
        style.set(P::HORIZONTAL_ALIGN, Horizontal::Center);
        style.set(P::VERTICAL_ALIGN, Vertical::Center);
        style.set(P::ADAPTIVE_WIDTH, true);
        caption
    }
}

// ---- numbers ----

/// `LocalizedNumberText` — numbers with a point in them, or with what the user has for one, which is in
/// here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalizedNumberText(pub char);

impl LocalizedNumberText {
    /// `parseFloat` and `parseDouble`. `None` where they throw, and for what is not finite.
    ///
    /// Thousands apart are refused: `1.234,5` is no number, and `1,234` one with three decimals to who
    /// writes it so.
    pub fn parse(self, text: &str) -> Option<f64> {
        let text = text.trim();
        let localized = || text.replacen(self.0, ".", 1).parse().ok();
        let number = text.parse().ok().or_else(localized);
        // `inf` and `nan` are numbers to Rust.
        number.filter(|number: &f64| number.is_finite())
    }

    /// `normalizeFloat` and `normalizeDouble` — the text with a point in it, as it is if it has one.
    pub fn normalize(self, text: &str) -> Option<String> {
        self.parse(text)?;
        Some(if text.parse::<f64>().is_ok() {
            text.to_owned()
        } else {
            text.trim().replacen(self.0, ".", 1)
        })
    }

    /// `isFloatingPointCharacter`.
    pub fn is_floating_point_character(self, c: char) -> bool {
        c == self.0 || matches!(c, '.' | '-' | '+') || c.is_ascii_digit()
    }

    /// `numberInstance.format` — with that many decimals at most, and none that are zero.
    pub fn format(self, number: f64, digits: usize) -> String {
        let text = format!("{number:.digits$}");
        let text = match text.split_once('.') {
            Some((whole, decimals)) => {
                let decimals = decimals.trim_end_matches('0');
                let separator = if decimals.is_empty() { "" } else { "." };
                format!("{whole}{separator}{decimals}")
            }
            None => text,
        };
        let text = if text == "-0" { "0".to_owned() } else { text };
        text.replace('.', self.0.encode_utf8(&mut [0; 4]))
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Bench, TestGame, of};
    use super::*;
    use crate::gui::ui::widget::fixture::restyle;
    use std::rc::Rc;

    fn words(lines: &[TextLine]) -> Vec<String> {
        let join = |line: &TextLine| line.iter().map(|(text, _)| text.as_str()).collect();
        lines.iter().map(join).collect()
    }

    fn plain(text: &str) -> TextLine {
        vec![(text.to_owned(), TextStyle::default())]
    }

    #[test]
    fn a_text_breaks_at_spaces_and_line_breaks() {
        let bench = Bench::new();
        let split = |text: &str, width: f32| words(&bench.tools.split(&plain(text), width));
        assert_eq!(split("one two three", 48.0), ["one two", "three"]);
        assert_eq!(split("one two three", 41.0), ["one", "two", "three"]);
        assert_eq!(split("abcdefgh", 18.0), ["abc", "def", "gh"], "no space");
        assert_eq!(split("ab\n\ncd\n", f32::MAX), ["ab", "", "cd", ""]);
        assert_eq!(split("ab cd", 12.0), ["ab", "cd"], "the space is too much");
        assert_eq!(split("abc", 0.0), ["a", "b", "c"], "one at least");
        assert_eq!(split("", 10.0), [""; 0]);
        assert_eq!(split("ab ", 12.0), ["ab"]);

        // A bold run is wider, and stays bold over a break.
        let bold = TextStyle {
            bold: Some(true),
            ..TextStyle::default()
        };
        let text = [
            ("ab".to_owned(), TextStyle::default()),
            ("cd".into(), bold.clone()),
        ];
        let lines = bench.tools.split(&text, 19.0);
        assert_eq!(words(&lines), ["abc", "d"]);
        assert_eq!(lines[1], [("d".to_owned(), bold)]);
    }

    #[test]
    fn a_column_is_found_by_its_nearer_edge() {
        let bench = Bench::new();
        let line = plain("สวัสดี");
        let columns = [-5.0, 3.0, 3.1, 9.0, 33.0, 34.0, 900.0];
        let columns = columns.map(|x| bench.tools.column_at(&line, x));
        assert_eq!(columns, [0, 0, 1, 1, 5, 6, 6]);
        assert_eq!(bench.tools.width_to(&line, 2), 12.0);
        assert_eq!(bench.tools.width_to(&line, 99), 36.0);
        assert_eq!(bench.tools.column_at(&[], 5.0), 0);
        let nobody = Toolkit::new(&bench.tools.properties, ());
        assert_eq!(
            (nobody.line_width(&line), nobody.column_at(&line, 0.0)),
            (0.0, 0)
        );
    }

    #[test]
    fn a_text_is_as_large_as_it_says_or_as_its_element() {
        let bench = Bench::new();
        let element = bench.tools.element(TextElement::new(&bench.tools));
        restyle(
            &element,
            "padding-all: 2; width: 52; text-wrap: wrap; adaptive-height: true",
        );
        of::<TextElement>(&element).set_text(Text::literal("one two three"));
        let ui = bench.show(&element);
        // 48 are left, which is eight characters.
        assert_eq!(element.size(), Vec2::new(52.0, 4.0 + 9.0 + 1.0 + 9.0));
        let drawn = of::<TextElement>(&element).drawn(0);
        let at: Vec<_> = drawn.iter().map(|line| line.position).collect();
        assert_eq!(at, [Vec2::new(2.0, 2.0), Vec2::new(2.0, 12.0)]);

        restyle(&element, "adaptive-width: true");
        assert!(ui.settle());
        assert_eq!(element.size(), Vec2::new(13.0 * 6.0 + 4.0, 13.0));
        of::<TextElement>(&element).set_text(Text::literal("one\nthree"));
        ui.settle();
        assert_eq!(element.size(), Vec2::new(34.0, 23.0), "the widest line");
        restyle(
            &element,
            "adaptive-width: false; adaptive-height: false; font-size: 18",
        );
        ui.settle();
        assert_eq!(element.size().x, 52.0, "its own width again");
        of::<TextElement>(&element).set_text(Text::default());
        restyle(&element, "adaptive-height: true");
        ui.settle();
        assert_eq!(element.size().y, 4.0);
        assert_eq!(of::<TextElement>(&element).drawn(0), []);
    }

    #[test]
    fn lines_are_aligned_and_roll_when_they_do_not_fit() {
        let bench = Bench::new();
        let element = bench.tools.element(TextElement::label(&bench.tools));
        restyle(
            &element,
            "width: 60; height: 30; vertical-align: center; horizontal-align: right",
        );
        let label = of::<TextElement>(&element);
        let ui = bench.show(&element);
        let place = |millis| {
            ui.settle();
            label.drawn(millis)[0].position
        };
        assert_eq!(place(0), Vec2::new(30.0, 10.5));
        restyle(&element, "vertical-align: bottom; horizontal-align: center");
        assert_eq!(place(0), Vec2::new(15.0, 21.0));

        label.set_text(Text::literal("fifteen letters"));
        assert_eq!(place(0).x, 0.0, "too wide for the middle");
        restyle(&element, "text-wrap: hover-roll");
        assert_eq!(place(500).x, 0.0);
        ui.mouse_moved(Vec2::new(5.0, 5.0));
        assert_eq!(place(500).x, 60.0 - 50.0);
        assert_eq!(place(1700).x, 60.0 - 10.0, "and around again");
        restyle(&element, "roll-speed: 0");
        assert_eq!(place(1700).x, 60.0 - 80.0);

        restyle(&element, "text-wrap: hide");
        ui.settle();
        assert_eq!(label.drawn(0).len(), 1);
        assert_eq!(label.drawn(0)[0].text[0].0, "fifteen");
    }

    #[test]
    fn a_key_is_translated_and_a_literal_is_not() {
        let mut lang = Localization::default();
        lang.append([("hi".to_owned(), "Hello".to_owned())]);
        let game = TestGame {
            lang: Rc::new(lang),
            ..TestGame::default()
        };
        let bench = Bench::with(game);
        let shown = |xml: &str| {
            let element = bench.load(xml);
            let _ui = bench.show(&element);
            let lines = of::<TextElement>(&element).drawn(0);
            words(&lines.into_iter().map(|line| line.text).collect::<Vec<_>>())
        };
        assert_eq!(shown("<label/>"), ["Label"]);
        assert_eq!(shown("<text/>"), [""; 0]);
        assert_eq!(shown("<text>hi</text>"), ["hi"]);
        assert_eq!(
            shown(r#"<label>a <lang key="hi"/><br/><style bold="true">b</style><button/></label>"#),
            ["a Hello", "b"]
        );
        let row = bench.tools.text_row("hi");
        let _ui = bench.show(&row);
        assert_eq!(of::<TextElement>(&row).drawn(0)[0].text[0].0, "Hello");
    }

    #[test]
    fn a_text_is_saved_as_minecraft_does() {
        let styled = Text(vec![
            Run {
                content: "a".into(),
                is_key: true,
                style: TextStyle {
                    color: Some(0xff12_3456_u32 as i32),
                    bold: Some(false),
                    font: Some("a:b".into()),
                    hover_info: Some("tip".into()),
                    click_url: Some("@#x".into()),
                    ..TextStyle::default()
                },
            },
            Run {
                content: "b".into(),
                ..Run::default()
            },
        ]);
        let saved = styled.to_json();
        assert_eq!(saved["extra"][0]["translate"], "a");
        assert_eq!(saved["extra"][0]["color"], "#123456");
        assert_eq!(Text::from_json(&saved), styled);
        assert_eq!(Text::from_json(&json!("x")), Text::literal("x"));
        assert_eq!(Text::from_json(&json!(5)), Text::default());
        let see_through = Text::literal("x").colored(0x1234_5678);
        assert_eq!(Text::from_json(&see_through.to_json()), see_through);

        // In a list, the first lends the others its style.
        let list = Text::from_json(&json!([{ "text": "a", "bold": true }, "b"]));
        assert_eq!(list.0.len(), 2);
        assert_eq!(list.0[1].style.bold, Some(true));

        let bench = Bench::new();
        let label = bench.tools.element(TextElement::label(&bench.tools));
        assert_eq!(label.save().get("text"), None, "as it is anyway");
        of::<TextElement>(&label).set_text(styled.clone());
        assert_eq!(of::<TextElement>(&bench.copy(&label)).value(), styled);
        label.load(&CompoundTag::new(), &bench.kit.elements);
        assert_eq!(of::<TextElement>(&label).value(), "Label".into());
    }

    #[test]
    fn numbers_are_read_with_a_point_or_the_users_own_sign() {
        let (point, comma) = (LocalizedNumberText('.'), LocalizedNumberText(','));
        assert_eq!((point.parse("1.5"), point.parse("1,5")), (Some(1.5), None));
        assert_eq!(
            (comma.parse("1.5"), comma.parse(" -1,5 ")),
            (Some(1.5), Some(-1.5))
        );
        for bad in ["", "-", "1.234,5", "1,2,3", "inf", "NaN", "1e999", "x"] {
            assert_eq!(comma.parse(bad), None, "{bad:?}");
        }
        assert_eq!(comma.normalize("1,50").as_deref(), Some("1.50"));
        assert_eq!(comma.normalize("1.50").as_deref(), Some("1.50"));
        assert_eq!(comma.normalize("x"), None);
        assert!(comma.is_floating_point_character(',') && !point.is_floating_point_character(','));

        assert_eq!(point.format(1.0, 4), "1");
        assert_eq!(point.format(0.1_f32.into(), 4), "0.1");
        assert_eq!(point.format(-1.234_56, 4), "-1.2346");
        assert_eq!(comma.format(1200.5, 4), "1200,5");
        assert_eq!(
            (point.format(-0.000_01, 4), point.format(100.0, 0)),
            ("0".into(), "100".into())
        );
    }
}
