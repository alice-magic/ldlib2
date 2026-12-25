//! `elements.codeeditor`, but for the editor itself — what colours a line of code, and what folds away.
//!
//! | Java | Rust |
//! |---|---|
//! | `ILanguageDefinition`, `LanguageDefinition`, `Languages` | [`Language`], and its constants |
//! | `TokenType`, `DynamicTokenType`, `TokenTypes` | [`TokenType`], and the ones the languages list |
//! | `SyntaxParser`, `Token` | [`Language::tokens`], [`Token`] |
//! | `StyleManager` | [`StyleManager`] |
//! | `StyledText`, `StyledLine` | a [`TextLine`], from [`StyleManager::highlight`] |
//! | `FoldableRegion`, `FoldingManager` | the same |
//!
//! # Without regular expressions
//!
//! A token type is a pattern in Java, and a language joins those of its types with `|` and lets the
//! JDK search. This crate has no such engine, and the ones there are to add have no lookbehind but for
//! one. So a type is a function: how long the token is that starts at a place, if one does. Trying them
//! in order at every place is what the JDK does with that pattern.
//!
//! `DynamicTokenType` makes a pattern from a list of keywords. A function that knows the list is that.
//!
//! `shouldIncreaseIndentation` and the words that go with it are gone: nothing asks.
//!
//! # Folding
//!
//! Both classes are commented out in Java, and no editor uses them. They are geometry over lines, and
//! are here for one that will: [`FoldingManager::visible_lines`] is what it would draw.
//!
//! - A region can be in another. Java skips what is inside of one.
//! - A brace is matched with the one that closes it, also in `} else {`, where Java finds none.
//! - What is folded stays folded when the text changes, as long as its first line is where it was.

use std::collections::HashMap;

use crate::utils::xml::{TextLine, TextStyle};

// ---- tokens ----

/// `TokenType` — something a piece of code can be.
#[derive(Debug)]
pub struct TokenType {
    /// `name`, which a [`StyleManager`] goes by.
    pub name: &'static str,
    /// `pattern` — how many bytes from `at` on are one of these. `None` or 0 when none starts there.
    pub find: fn(line: &str, at: usize) -> Option<usize>,
}

/// `Token`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token<'a> {
    /// `text`.
    pub text: &'a str,
    /// The name of its `type`.
    pub kind: &'static str,
    /// `startIndex`, in bytes.
    pub start: usize,
}

/// `LanguageDefinition`.
#[derive(Debug)]
pub struct Language {
    /// `getName`.
    pub name: &'static str,
    /// `typesInOrder` — of two that fit at the same place, the first is it.
    pub types: &'static [TokenType],
}

impl PartialEq for Language {
    /// By name.
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Language {
    /// `SyntaxParser.parseLine` — the tokens of a line. What none of the types fits is left out, and as
    /// each line is on its own, so is a comment or a string over several.
    pub fn tokens<'a>(&self, line: &'a str) -> Vec<Token<'a>> {
        let mut tokens = Vec::new();
        let mut start = 0;
        while let Some(c) = line[start..].chars().next() {
            let found = self.types.iter().find_map(|kind| {
                let length = (kind.find)(line, start).filter(|length| *length > 0)?;
                Some((kind.name, line.get(start..start + length)?))
            });
            if let Some((kind, text)) = found {
                tokens.push(Token { text, kind, start });
            }
            start += found.map_or(c.len_utf8(), |(_, text)| text.len());
        }
        tokens
    }
}

// ---- finding them ----

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_name(c: char) -> bool {
    is_word(c) || c == '-'
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

/// How many bytes at the start of `text` are characters like that.
fn run(text: &str, is_it: impl Fn(char) -> bool) -> usize {
    text.find(|c| !is_it(c)).unwrap_or(text.len())
}

/// `\b`.
fn is_boundary(line: &str, at: usize) -> bool {
    let before = line[..at].chars().next_back().is_some_and(is_word);
    before != line[at..].chars().next().is_some_and(is_word)
}

/// A name after `prefix`: `[a-zA-Z_]` and then whatever `is_it`.
fn name_after(text: &str, prefix: &str, is_it: impl Fn(char) -> bool) -> Option<usize> {
    let name = text.strip_prefix(prefix)?;
    name.starts_with(is_name_start)
        .then(|| prefix.len() + run(name, is_it))
}

/// From `open` to the first `close` after it.
fn enclosed(text: &str, open: &str, close: &str) -> Option<usize> {
    let inner = text.strip_prefix(open)?;
    Some(open.len() + inner.find(close)? + close.len())
}

/// The word at a boundary.
fn word_at(line: &str, at: usize) -> Option<&str> {
    let word = &line[at..at + run(&line[at..], is_word)];
    (!word.is_empty() && is_boundary(line, at)).then_some(word)
}

fn identifier(line: &str, at: usize) -> Option<usize> {
    let word = word_at(line, at)?;
    word.starts_with(is_name_start).then_some(word.len())
}

fn number(line: &str, at: usize) -> Option<usize> {
    let word = word_at(line, at)?;
    word.bytes()
        .all(|b| b.is_ascii_digit())
        .then_some(word.len())
}

/// `"(\\.|[^"])*"`. A backslash can be on its own too, so that a string whose last quote is escaped ends
/// there after all.
fn string(line: &str, at: usize) -> Option<usize> {
    let inner = line[at..].strip_prefix('"')?;
    let (mut is_escaped, mut last_escaped) = (false, None);
    for (index, c) in inner.char_indices() {
        if c == '"' && !is_escaped {
            return Some(index + 2);
        }
        if c == '"' {
            last_escaped = Some(index + 2);
        }
        is_escaped = c == '\\' && !is_escaped;
    }
    last_escaped
}

fn comment(line: &str, at: usize) -> Option<usize> {
    let text = &line[at..];
    if text.starts_with("//") {
        return Some(text.len());
    }
    enclosed(text, "/*", "*/")
}

fn operator(line: &str, at: usize) -> Option<usize> {
    Some(run(&line[at..], |c| "+-*/=<>!&|".contains(c)))
}

fn whitespace(line: &str, at: usize) -> Option<usize> {
    Some(run(&line[at..], char::is_whitespace))
}

fn other(line: &str, at: usize) -> Option<usize> {
    line[at..].chars().next().map(char::len_utf8)
}

fn js_keyword(line: &str, at: usize) -> Option<usize> {
    const WORDS: &[&str] = &[
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "debugger",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "false",
        "finally",
        "for",
        "function",
        "if",
        "import",
        "in",
        "instanceof",
        "let",
        "new",
        "null",
        "return",
        "super",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "typeof",
        "var",
        "void",
        "while",
        "with",
        "yield",
    ];
    let word = word_at(line, at)?;
    WORDS.contains(&word).then_some(word.len())
}

/// The digits of `#fff` and its like, without the `#`: 3, 4, 6 or 8 of them, and then no other letter.
fn hex_color(text: &str) -> Option<usize> {
    let digits = run(text, |c| c.is_ascii_hexdigit());
    let ends = !text[digits..].starts_with(is_word);
    (ends && matches!(digits, 3 | 4 | 6 | 8)).then_some(digits)
}

fn css_id(line: &str, at: usize) -> Option<usize> {
    let name = line[at..].strip_prefix('#')?;
    if line[..at].ends_with(is_name) || hex_color(name).is_some() {
        return None;
    }
    let length = name_after(&line[at..], "#", is_name)?;
    // It ends with a letter, whatever dashes come after that.
    Some(line[at..at + length].trim_end_matches('-').len())
}

fn css_pseudo(line: &str, at: usize) -> Option<usize> {
    let text = &line[at..];
    let colons = run(text, |c| c == ':');
    let name = &text[colons..];
    let length = run(name, is_name);
    if colons == 0 || length == 0 || name.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let argument = enclosed(&name[length..], "(", ")").unwrap_or(0);
    Some(colons + length + argument)
}

fn css_property(line: &str, at: usize) -> Option<usize> {
    let length = run(&line[at..], |c| c.is_ascii_alphabetic() || c == '-');
    let is_one = is_boundary(line, at) && line[at + length..].trim_start().starts_with(':');
    is_one.then_some(length)
}

fn css_unit(line: &str, at: usize) -> Option<usize> {
    const UNITS: &[&str] = &[
        "px", "em", "rem", "%", "vh", "vw", "pt", "cm", "mm", "in", "pc", "ex", "ch", "vmin",
        "vmax", "deg", "rad", "turn", "s", "ms",
    ];
    let text = &line[at..];
    let is_digit = |c: char| c.is_ascii_digit();
    let mut digits = run(text, is_digit);
    if digits == 0 || !is_boundary(line, at) {
        return None;
    }
    if text[digits..].starts_with('.') {
        digits += 1 + run(&text[digits + 1..], is_digit);
    }
    let unit = text[digits..].strip_prefix('%').map_or_else(
        || &text[digits..digits + run(&text[digits..], is_word)],
        |rest| if rest.starts_with(is_word) { "" } else { "%" },
    );
    UNITS.contains(&unit).then_some(digits + unit.len())
}

fn css_color(line: &str, at: usize) -> Option<usize> {
    let text = &line[at..];
    if let Some(digits) = text.strip_prefix('#') {
        return Some(1 + hex_color(digits)?);
    }
    let open = ["rgb(", "rgba("]
        .into_iter()
        .find(|open| text.starts_with(open))?;
    let length = enclosed(text, open, ")")?;
    let parts: Vec<_> = text[open.len()..length - 1]
        .split(',')
        .map(str::trim)
        .collect();
    let amount = |part: &&str| part.strip_suffix('%').unwrap_or(part).to_owned();
    let is_channel = |part: &&str| {
        let digits = amount(part);
        matches!(digits.len(), 1..=3) && digits.bytes().all(|b| b.is_ascii_digit())
    };
    let is_alpha = |part: &&str| {
        let number = amount(part);
        let (whole, decimals) = number.split_once('.').unwrap_or(("", &number));
        let is_digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
        !decimals.is_empty() && is_digits(whole) && is_digits(decimals)
    };
    let is_one = match &parts[..] {
        [channels @ .., alpha] if channels.len() == 3 => {
            channels.iter().all(is_channel) && is_alpha(alpha)
        }
        channels => channels.len() == 3 && channels.iter().all(is_channel),
    };
    is_one.then_some(length)
}

fn xml_name(text: &str) -> usize {
    let is_start = text.starts_with(|c| is_name_start(c) || c == ':');
    if is_start {
        run(text, |c| is_name(c) || c == ':' || c == '.')
    } else {
        0
    }
}

fn xml_attribute(line: &str, at: usize) -> Option<usize> {
    let length = xml_name(&line[at..]);
    let is_one = line[at + length..].trim_start().starts_with('=');
    is_one.then_some(length)
}

fn xml_tag(line: &str, at: usize) -> Option<usize> {
    let name = line[at..].strip_prefix('<')?;
    let name = name.strip_prefix('/').unwrap_or(name);
    let length = xml_name(name);
    (length > 0).then(|| line[at..].len() - name.len() + length)
}

fn xml_entity(line: &str, at: usize) -> Option<usize> {
    let name = line[at..].strip_prefix('&')?;
    let length = run(name, |c| c.is_ascii_alphanumeric() || c == '#');
    (length > 0 && name[length..].starts_with(';')).then_some(length + 2)
}

/// A quoted name with a `:` after it.
fn tag_key(line: &str, at: usize) -> Option<usize> {
    let length = string(line, at)?;
    line[at + length..].starts_with(':').then_some(length)
}

fn tag_number(line: &str, at: usize) -> Option<usize> {
    let text = &line[at..];
    let digits = text.strip_prefix('-').unwrap_or(text);
    let is_one = digits.starts_with(|c: char| c.is_ascii_digit());
    let length = run(digits, |c| {
        c.is_ascii_digit() || matches!(c, '.' | 'f' | 'd')
    });
    is_one.then(|| text.len() - digits.len() + length)
}

macro_rules! types {
    ($($name:literal = $find:expr,)*) => {
        &[$(TokenType { name: $name, find: $find },)*]
    };
}

impl Language {
    /// `Languages.JAVASCRIPT`.
    pub const JAVASCRIPT: &'static Self = &Self {
        name: "JavaScript",
        types: types! {
            "Keyword" = js_keyword,
            "Identifier" = identifier,
            "String" = string,
            "Comment" = comment,
            "Number" = number,
            "Operator" = operator,
            "Whitespace" = whitespace,
            "Other" = other,
        },
    };

    /// `Languages.LSS`.
    pub const LSS: &'static Self = &Self {
        name: "LSS",
        types: types! {
            "CSSClassSelector" = |line, at| name_after(&line[at..], ".", is_name),
            "CSSIdSelector" = css_id,
            "CSSCombinator" = |line, at| line[at..].starts_with(['>', '+', '~']).then_some(1),
            "CSSPseudo" = css_pseudo,
            "CSSAttribute" = |line, at| enclosed(&line[at..], "[", "]"),
            "CSSProperty" = css_property,
            "String" = string,
            "Comment" = comment,
            "Number" = number,
            "CSSUnit" = css_unit,
            "CSSColor" = css_color,
            "CSSImportant" = |line, at| line[at..].starts_with("!important").then_some(10),
            "Identifier" = identifier,
            "Whitespace" = whitespace,
            "Other" = other,
        },
    };

    /// `Languages.XML`.
    pub const XML: &'static Self = &Self {
        name: "XML",
        types: types! {
            "XMLComment" = |line, at| enclosed(&line[at..], "<!--", "-->"),
            "XMLCData" = |line, at| enclosed(&line[at..], "<![CDATA[", "]]>"),
            "XMLAttributeValue" = |line, at| {
                enclosed(&line[at..], "\"", "\"").or_else(|| enclosed(&line[at..], "'", "'"))
            },
            "XMLAttributeName" = xml_attribute,
            "XMLEntityRef" = xml_entity,
            "XMLTagName" = xml_tag,
            "XMLTagEnd" = |line, at| {
                let ends = ["/>", ">"];
                ends.iter().find(|end| line[at..].starts_with(**end)).map(|end| end.len())
            },
            "Number" = number,
            "XMLEqual" = |line, at| line[at..].starts_with('=').then_some(1),
            "Operator" = operator,
            "Whitespace" = whitespace,
            "Other" = other,
        },
    };

    /// `TagField.formatNbt` — what is in a [`TagField`](super::text_field::TagField).
    pub const TAG: &'static Self = &Self {
        name: "NBT",
        types: types! {
            "TagBracket" = |line, at| line[at..].starts_with(['{', '}', '[', ']']).then_some(1),
            "TagSeparator" = |line, at| line[at..].starts_with([':', ',']).then_some(1),
            "TagKey" = tag_key,
            "TagString" = string,
            "TagNumber" = tag_number,
            "TagBoolean" = |line, at| {
                let word = word_at(line, at)?;
                matches!(word, "true" | "false").then_some(word.len())
            },
            "Identifier" = identifier,
            "Other" = other,
        },
    };
}

// ---- colours ----

/// `StyleManager` — how each type of token looks. A new one has the colours of `StyleManager.DEFAULT`,
/// and those of `TagField`.
#[derive(Clone, Debug)]
pub struct StyleManager {
    styles: HashMap<&'static str, TextStyle>,
    /// `defaultStyle`, for a type that has none.
    pub default: TextStyle,
}

fn colored(color: u32) -> TextStyle {
    TextStyle {
        color: Some((color | 0xff00_0000) as i32),
        ..TextStyle::default()
    }
}

impl Default for StyleManager {
    fn default() -> Self {
        const WHITE: u32 = 0xffffff;
        const GRAY: u32 = 0x666666;
        const GREEN: u32 = 0x33ff00;
        const CYAN: u32 = 0x337777;
        const ORANGE: u32 = 0xff8800;
        const YELLOW: u32 = 0xffff33;
        const MAGENTA: u32 = 0xaa44aa;
        let styles = [
            ("Keyword", ORANGE),
            ("Identifier", WHITE),
            ("String", GREEN),
            ("Comment", GRAY),
            ("Number", CYAN),
            ("Operator", WHITE),
            ("CSSClassSelector", YELLOW),
            ("CSSIdSelector", 0x00ffff),
            ("CSSProperty", ORANGE),
            ("CSSUnit", CYAN),
            ("CSSColor", MAGENTA),
            ("XMLComment", GRAY),
            ("XMLCData", GREEN),
            ("XMLAttributeValue", GREEN),
            ("XMLAttributeName", ORANGE),
            ("XMLEntityRef", MAGENTA),
            ("XMLTagName", YELLOW),
            ("XMLTagEnd", YELLOW),
            ("XMLEqual", WHITE),
            // `ChatFormatting`.
            ("TagBracket", 0x55ffff),
            ("TagSeparator", 0xaaaaaa),
            ("TagKey", 0xff55ff),
            ("TagString", 0x55ff55),
            ("TagNumber", 0xffaa00),
            ("TagBoolean", 0xff55ff),
        ];
        let styles = styles
            .into_iter()
            .map(|(name, color)| (name, colored(color)));
        Self {
            styles: styles.collect(),
            default: colored(WHITE),
        }
    }
}

impl StyleManager {
    /// `getStyleMap().put(type.name, style)`.
    pub fn set(&mut self, kind: &'static str, style: TextStyle) {
        self.styles.insert(kind, style);
    }

    /// `getStyleForTokenType`.
    pub fn get(&self, kind: &str) -> &TextStyle {
        self.styles.get(kind).unwrap_or(&self.default)
    }

    /// `applyStyles` — a line of code as it is drawn.
    pub fn highlight(&self, language: &Language, line: &str) -> TextLine {
        let tokens = language.tokens(line).into_iter();
        tokens
            .map(|token| (token.text.to_owned(), self.get(token.kind).clone()))
            .collect()
    }
}

// ---- folding ----

/// `FoldableRegion` — lines that fold into the first of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldableRegion {
    /// `getStartLine` — the one that stays.
    pub start: usize,
    /// `getEndLine` — the last that goes.
    pub end: usize,
    /// `isCollapsed`.
    pub is_collapsed: bool,
}

/// `FoldingManager` — which lines of a text can be folded, and which can be seen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FoldingManager {
    regions: Vec<FoldableRegion>,
}

impl FoldingManager {
    /// `getRegions`, by their first line.
    pub fn regions(&self) -> &[FoldableRegion] {
        &self.regions
    }

    /// `updateFoldingRegions` — finds the lines that end with a `{` and those where that is closed.
    /// Without anything between them they do not fold, and neither do they when it is never closed.
    pub fn update(&mut self, lines: &[String]) {
        let mut open: Vec<(usize, bool)> = Vec::new();
        let mut regions = Vec::new();
        for (line, text) in lines.iter().enumerate() {
            let text = text.trim_end();
            for (at, brace) in text.char_indices() {
                match brace {
                    '{' => open.push((line, at + 1 == text.len())),
                    '}' => {
                        if let Some((start, true)) = open.pop() {
                            regions.push(FoldableRegion {
                                start,
                                end: line,
                                is_collapsed: self.is_collapsed(start),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        regions.sort_by_key(|region| region.start);
        self.regions = regions;
    }

    fn is_collapsed(&self, start: usize) -> bool {
        let region = self.regions.iter().find(|region| region.start == start);
        region.is_some_and(|region| region.is_collapsed)
    }

    /// `toggleFold` — folds or unfolds what starts at a line. False when nothing does.
    pub fn toggle(&mut self, line: usize) -> bool {
        let region = self.regions.iter_mut().find(|region| region.start == line);
        if let Some(region) = region {
            region.is_collapsed = !region.is_collapsed;
            return true;
        }
        false
    }

    /// `isLineVisible`.
    pub fn is_line_visible(&self, line: usize) -> bool {
        let hides = |region: &FoldableRegion| {
            region.is_collapsed && (region.start + 1..=region.end).contains(&line)
        };
        !self.regions.iter().any(hides)
    }

    /// The lines that can be seen, of that many.
    pub fn visible_lines(&self, count: usize) -> Vec<usize> {
        (0..count)
            .filter(|line| self.is_line_visible(*line))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `kind text` for each token but the spaces.
    fn tokens(language: &Language, line: &str) -> Vec<String> {
        let tokens = language.tokens(line).into_iter();
        let shown = tokens.filter(|token| token.kind != "Whitespace" && token.text != " ");
        shown
            .map(|token| format!("{} {}", token.kind, token.text))
            .collect()
    }

    #[test]
    fn a_line_of_javascript() {
        assert_eq!(
            tokens(
                Language::JAVASCRIPT,
                r#"let letter = f("a\"b", 12) != x1; // é"#
            ),
            [
                "Keyword let",
                "Identifier letter",
                "Operator =",
                "Identifier f",
                "Other (",
                r#"String "a\"b""#,
                "Other ,",
                "Number 12",
                "Other )",
                "Operator !=",
                "Identifier x1",
                "Other ;",
                "Comment // é",
            ]
        );
    }

    #[test]
    fn tokens_make_up_the_line_again() {
        for language in [
            Language::JAVASCRIPT,
            Language::LSS,
            Language::XML,
            Language::TAG,
        ] {
            for line in [
                "",
                " ",
                "\"",
                "#",
                ".5.",
                "<",
                "&;",
                "สวัสดี 🦀 = '",
                "rgb(1,",
                "/* a */ b /* c",
                r#""a\"#,
                r#""a\""#,
                "--x:",
            ] {
                let tokens = language.tokens(line);
                let joined: String = tokens.iter().map(|token| token.text).collect();
                assert_eq!(joined, line, "{}", language.name);
                for token in tokens {
                    assert!(line[token.start..].starts_with(token.text));
                }
            }
        }
        assert_eq!(
            Language::JAVASCRIPT.tokens(r#""a\""#).len(),
            1,
            "it ends after all"
        );
    }

    #[test]
    fn a_line_of_lss() {
        let lss = |line| tokens(Language::LSS, line);
        assert_eq!(
            lss("button.wide > #main:hover {"),
            [
                "Identifier button",
                "CSSClassSelector .wide",
                "CSSCombinator >",
                "CSSIdSelector #main",
                "CSSPseudo :hover",
                "Other {",
            ]
        );
        assert_eq!(
            lss("width: 10px; color: #ff0000 !important"),
            [
                "CSSProperty width",
                "Other :",
                "CSSUnit 10px",
                "Other ;",
                "CSSProperty color",
                "Other :",
                "CSSColor #ff0000",
                "CSSImportant !important",
            ]
        );
        assert_eq!(
            lss("rgba(1, 2%, 255, .5)"),
            ["CSSColor rgba(1, 2%, 255, .5)"]
        );
        assert_eq!(lss("rgb(1, 2)")[0], "Identifier rgb");
        assert_eq!(lss("rgb(1, 2, 3333)")[0], "Identifier rgb");
        assert_eq!(lss("#fade-"), ["CSSColor #fade", "Other -"]);
        assert_eq!(lss("#fades"), ["CSSIdSelector #fades"]);
        assert_eq!(
            lss("a[b=c]:not(.x)")[1..],
            ["CSSAttribute [b=c]", "CSSPseudo :not(.x)"]
        );
        assert_eq!(lss("5pxx"), ["Other 5", "Other p", "Other x", "Other x"]);
    }

    #[test]
    fn a_line_of_xml() {
        assert_eq!(
            tokens(
                Language::XML,
                r#"<ui:a b-c = "1" d='2'/> &amp; </x><!-- y -->"#
            ),
            [
                "XMLTagName <ui:a",
                "XMLAttributeName b-c",
                "XMLEqual =",
                r#"XMLAttributeValue "1""#,
                "XMLAttributeName d",
                "XMLEqual =",
                "XMLAttributeValue '2'",
                "XMLTagEnd />",
                "XMLEntityRef &amp;",
                "XMLTagName </x",
                "XMLTagEnd >",
                "XMLComment <!-- y -->",
            ]
        );
    }

    #[test]
    fn a_tag_has_its_colours() {
        let line = StyleManager::default().highlight(Language::TAG, r#"{"a": ["b", -1.5f, true]}"#);
        let color = |text: &str| {
            let run = line.iter().find(|(run, _)| run == text);
            run.and_then(|(_, style)| style.color)
                .unwrap_or_else(|| panic!("no {text}"))
        };
        assert_eq!(color("\"a\"") as u32, 0xffff_55ff);
        assert_eq!(color("\"b\"") as u32, 0xff55_ff55);
        assert_eq!(color("-1.5f") as u32, 0xffff_aa00);
        assert_eq!(color("true"), color("\"a\""));

        let mut styles = StyleManager::default();
        styles.set("Keyword", TextStyle::default());
        assert_eq!(*styles.get("Keyword"), TextStyle::default());
        assert_eq!(*styles.get("nothing"), styles.default);
    }

    fn folding(text: &str) -> (FoldingManager, usize) {
        let lines: Vec<_> = text.split('\n').map(str::to_owned).collect();
        let mut folding = FoldingManager::default();
        folding.update(&lines);
        (folding, lines.len())
    }

    #[test]
    fn what_is_folded_is_not_seen() {
        let (mut folding, count) =
            folding("fn a() {\n  if b {\n    c\n  } else {\n    d\n  }\n}\ne");
        let spans: Vec<_> = folding
            .regions()
            .iter()
            .map(|region| (region.start, region.end))
            .collect();
        assert_eq!(spans, [(0, 6), (1, 3), (3, 5)]);
        assert_eq!(folding.visible_lines(count).len(), count);
        assert!(folding.toggle(1));
        assert_eq!(folding.visible_lines(count), [0, 1, 4, 5, 6, 7]);
        assert!(folding.toggle(0));
        assert_eq!(folding.visible_lines(count), [0, 7]);
        assert!(folding.toggle(0));
        assert_eq!(
            folding.visible_lines(count),
            [0, 1, 4, 5, 6, 7],
            "still folded inside"
        );
        assert!(!folding.toggle(2) && !folding.toggle(99));
    }

    #[test]
    fn the_last_line_folds_too() {
        let (mut folding, count) = folding("a\nb {\nc\n}");
        assert!(folding.toggle(1));
        assert_eq!(folding.visible_lines(count), [0, 1]);
        assert!(!folding.is_line_visible(3) && folding.is_line_visible(4));

        // Typing somewhere below leaves it folded, and what is not there any more is not.
        folding.update(&["a", "b {", "c", "}", "d"].map(str::to_owned));
        assert_eq!(folding.visible_lines(5), [0, 1, 4]);
        folding.update(&["a", "b"].map(str::to_owned));
        assert_eq!(
            (folding.regions().len(), folding.visible_lines(2).len()),
            (0, 2)
        );
    }

    #[test]
    fn what_does_not_match_does_not_fold() {
        for text in ["", "{", "}", "a {\nb", "}\n}", "{ }", "a { b\n}", "}{"] {
            let (folding, _) = folding(text);
            assert_eq!(folding.regions(), [], "{text:?}");
        }
        let (folding, _) = folding("{\n}");
        assert_eq!(folding.regions().len(), 1);
    }
}
