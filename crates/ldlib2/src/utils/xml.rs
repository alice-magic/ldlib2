//! `utils.XmlUtils` — UI templates, and the game values written in them.
//!
//! The Java parses with the JDK's DOM and hands `org.w3c.dom.Element` to every UI element. Neither
//! exists here, so this module has a parser of its own and [`Element`] is what it makes.
//!
//! An [`Element`] is not a [`serde_json::Value`], although that is the crate's one value
//! representation. A template is a document: `Hello <br/> <lang key="x"/>!` is text and elements in an
//! order that matters, and JSON has no such thing. The *values* in a template, the NBT and the data
//! components, do become [`serde_json::Value`].
//!
//! # What the parser takes
//!
//! Elements, attributes, text, CDATA, comments, processing instructions, the five named entities and
//! numeric ones. Names are kept as written, so `xsi:type` is a name with a colon in it, as in the
//! Java. Anything else does not parse, and [`Element::parse`] is `None`, which is the Java's null.
//!
//! - **No DTD.** A `<!DOCTYPE` is refused. The JDK's defaults would read one, and with it any file or
//!   URL it names, out of whatever template somebody downloaded.
//! - The input is text. The caller decodes a file that is not UTF-8.
//! - A few errors that do not change the tree pass: `--` in a comment, `]]>` in text.
//! - Elements nest [`MAX_DEPTH`] deep at most, because running out of stack cannot be caught.
//!
//! # Where the methods went
//!
//! `XmlUtils` is static methods on somebody else's `Element`. This one is ours, so they are its own.
//! Each `getAsX(element, name, default)` is `element.get_as_x(name).unwrap_or(default)`: absent and
//! unreadable were always the same answer. `getAsInt` and `getAsLong` are both [`Element::get_as`], and
//! `getAsString` is [`Element::attribute`].
//!
//! `loadXml(ResourceLocation)` is [`AssetFiles::find`](super::assets::AssetFiles::find), a read, and
//! [`Element::parse`]. `setBlockState` is part of [`Element::block_info`], its only caller.
//!
//! The Java looks every id up in the game's registries. Here the id is kept as written, with
//! `minecraft:` filled in, and the caller looks it up. So an unknown item is not an empty stack until
//! the caller finds that out. An id that could not be one is `None`, where the Java throws.
//!
//! # Deviations
//!
//! - A comment or a processing instruction is not a node. In the DOM they are, and `getCompoundTag`
//!   pastes their text into the NBT.
//! - CDATA is text. The Java's `getContent` and `getComponents` skip it without a word.
//! - [`Element::text_lines`] gives runs, each with its whole style. The Java nests components, so in
//!   `<style bold="true">a</style>b` the `b` is appended to the `a` and comes out bold too.
//! - `<lang>` is translated while reading, not when drawn. Read the template again to change language.
//!   One with a placeholder reads `Format error: `, as it does in the Java's `getContent`.
//! - A list in NBT may mix types, as in [`tag`](super::tag), and the numbers in a typed array are not
//!   checked against its type. The Java reads such a tag as empty.
//! - Data components are strict JSON, as in [`files`](super::files). Gson takes comments and unquoted
//!   names, and throws on anything worse. Here that is no components.
//! - `getFluidStack` multiplies the amount by 1000 and divides it again, which overflows past two
//!   million. The amount is the amount.

use std::collections::BTreeMap;
use std::str::FromStr;

use glam::{IVec3, Vec2, Vec3};
use serde_json::{Map, Number, Value};

use super::assets::{is_namespace, is_namespace_byte};
use super::data::{BlockInfo, BlockPos, BlockState, CompoundTag, EntityInfo, ItemStack};
use super::rng::Rng;
use super::text::Localization;

/// How deep elements, and compounds and lists in NBT, may nest. It is NBT's own limit.
pub const MAX_DEPTH: usize = 512;

/// `org.w3c.dom.Node`, the two kinds that carry something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Element(Element),
    /// Never empty, and never next to another: text around a comment or a CDATA section is one node.
    Text(String),
}

/// `org.w3c.dom.Element`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Element {
    /// `getTagName()`.
    pub name: String,
    pub attributes: BTreeMap<String, String>,
    /// `getChildNodes()`, in order.
    pub children: Vec<Node>,
}

/// `XmlUtils.SizedIngredient`, before anything is looked up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SizedIngredient {
    Item(ItemStack),
    /// Any item with the tag `id`.
    Tag {
        id: String,
        count: i32,
    },
}

/// NeoForge's `FluidStack`, in the shape of its codec: an id, an amount in millibuckets, components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FluidStack {
    pub id: String,
    pub amount: i32,
    pub components: Map<String, Value>,
}

/// The parts of `net.minecraft.network.chat.Style` a `<style>` element can set. `None` is unset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextStyle {
    pub color: Option<i32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underlined: Option<bool>,
    pub strikethrough: Option<bool>,
    pub obfuscated: Option<bool>,
    pub font: Option<String>,
    /// Text shown on hover, translated.
    pub hover_info: Option<String>,
    /// What a click opens: `@!` and the `link` attribute, or `@#` and `url-link`, which wins.
    pub click_url: Option<String>,
}

/// One line of styled text, in the shape
/// [`TextUtilities::truncate_styled`](super::text::TextUtilities::truncate_styled) takes.
pub type TextLine = Vec<(String, TextStyle)>;

impl TextStyle {
    /// This style with what a `<style>` element says on top.
    fn with(&self, element: &Element, lang: &Localization) -> Self {
        let link = |name, prefix| Some(format!("{prefix}{}", element.attribute(name)?));
        let color = |_| element.get_as_color("color").unwrap_or(-1);
        Self {
            color: element.attribute("color").map(color).or(self.color),
            bold: element.get_as_boolean("bold").or(self.bold),
            italic: element.get_as_boolean("italic").or(self.italic),
            underlined: element.get_as_boolean("underlined").or(self.underlined),
            strikethrough: element
                .get_as_boolean("strikethrough")
                .or(self.strikethrough),
            obfuscated: element.get_as_boolean("obfuscated").or(self.obfuscated),
            font: element
                .attribute("font")
                .and_then(resource_id)
                .or_else(|| self.font.clone()),
            hover_info: element
                .attribute("hover-info")
                .map(|key| lang.format(key, &[]))
                .or_else(|| self.hover_info.clone()),
            click_url: link("url-link", "@#")
                .or_else(|| link("link", "@!"))
                .or_else(|| self.click_url.clone()),
        }
    }
}

impl Element {
    /// `loadXml` and `getDocumentElement` — the root element, or `None` when this is not XML.
    pub fn parse(xml: &str) -> Option<Self> {
        // XML has one line ending, whatever the file has.
        let xml = xml.replace("\r\n", "\n").replace('\r', "\n");
        if !xml.chars().all(is_xml_char) {
            return None;
        }
        let mut cursor = Cursor {
            rest: xml.strip_prefix('\u{feff}').unwrap_or(&xml),
        };
        cursor.skip_misc()?;
        let root = cursor.element(0)?;
        cursor.skip_misc()?;
        cursor.rest.is_empty().then_some(root)
    }

    /// `getAttribute`, `hasAttribute` and `getAsString`.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(String::as_str)
    }

    /// The child elements, without the text between them.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|child| match child {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    /// The first child element of that name.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|element| element.name == name)
    }

    /// `getTextContent` — all the text in here, at any depth, as written.
    pub fn text_content(&self) -> String {
        let text = |child: &Node| match child {
            Node::Text(text) => text.clone(),
            Node::Element(element) => element.text_content(),
        };
        self.children.iter().map(text).collect()
    }

    /// `getAsInt` and `getAsLong` — an attribute as anything that reads itself from text.
    pub fn get_as<T: FromStr>(&self, name: &str) -> Option<T> {
        self.attribute(name)?.parse().ok()
    }

    /// `getAsBoolean` — true for `true` in any case. Any other text is false, not `None`: the Java's
    /// default is only for an absent attribute.
    pub fn get_as_boolean(&self, name: &str) -> Option<bool> {
        Some(self.attribute(name)?.eq_ignore_ascii_case("true"))
    }

    /// `getAsFloat` — with the spaces around it and the `f` or `d` after it that Java allows, but not
    /// its `NaN` and `Infinity`.
    pub fn get_as_float(&self, name: &str) -> Option<f32> {
        float(self.attribute(name)?)
    }

    /// `getAsColor` — decimal, `0x` or `#` hexadecimal, or octal after a leading `0`.
    ///
    /// A colour without alpha is opaque, so `0xff0000` is `0xffff0000`. Zero stays zero, so black
    /// written as `0` or `#000000` is transparent, as in Java.
    pub fn get_as_color(&self, name: &str) -> Option<i32> {
        let argb = decode_long(self.attribute(name)?)? as u32;
        let is_missing_alpha = argb != 0 && argb >> 24 == 0;
        Some(
            (if is_missing_alpha {
                argb | 0xff00_0000
            } else {
                argb
            }) as i32,
        )
    }

    /// `getAsBlockPos` — three integers, one space apart.
    pub fn get_as_block_pos(&self, name: &str) -> Option<BlockPos> {
        self.numbers(name, |text| text.parse().ok())
            .map(IVec3::from_array)
    }

    /// `getAsVector3f` — three floats, one space apart.
    pub fn get_as_vec3(&self, name: &str) -> Option<Vec3> {
        self.numbers(name, float).map(Vec3::from_array)
    }

    /// `getAsVec2` — two floats, one space apart.
    pub fn get_as_vec2(&self, name: &str) -> Option<Vec2> {
        self.numbers(name, float).map(Vec2::from_array)
    }

    /// `N` numbers one space apart. More are ignored and fewer are `None`, as is a second space, which
    /// makes an empty number.
    fn numbers<const N: usize, T>(
        &self,
        name: &str,
        parse: impl Fn(&str) -> Option<T>,
    ) -> Option<[T; N]> {
        let numbers = self.attribute(name)?.split(' ').take(N).map(parse);
        numbers.collect::<Option<Vec<T>>>()?.try_into().ok()
    }

    /// `getAsEnum` — a constant by its name, in any case. The Java asks the class for its constants;
    /// here they are declared.
    pub fn get_as_enum<T: Copy>(&self, name: &str, constants: &[(&str, T)]) -> Option<T> {
        let text = self.attribute(name)?;
        let named = |(constant, _): &&(&str, T)| constant.eq_ignore_ascii_case(text);
        constants.iter().find(named).map(|(_, value)| *value)
    }

    /// `getCompoundTag` — the text in here as a compound in NBT's own notation, of which JSON is
    /// nearly a subset. `None` when it is not one; `unwrap_or_default()` is the Java's answer.
    ///
    /// `1b` and `1.5f` are plain numbers, and `true` stays a boolean, as [`tag`](super::tag) has it.
    pub fn compound_tag(&self) -> Option<CompoundTag> {
        let text = unwrap_lines(&self.text_content());
        let mut cursor = Cursor { rest: &text };
        cursor.skip_space();
        let tag = cursor.compound(0)?;
        cursor.skip_space();
        cursor.rest.is_empty().then_some(tag)
    }

    /// `getComponents(element)`, for the `<components>` in this element.
    fn data_components(&self) -> Map<String, Value> {
        self.child("components")
            .and_then(|child| serde_json::from_str(&unwrap_lines(&child.text_content())).ok())
            .unwrap_or_default()
    }

    /// `getIngredient` — an `item` with its `count` and `<components>`, or else a `tag` with a `count`.
    /// `None` is `Ingredient.EMPTY`: neither is there, the item is air, or there are none of it.
    pub fn ingredient(&self) -> Option<SizedIngredient> {
        let count = Some(self.get_as("count").unwrap_or(1)).filter(|count| *count > 0)?;
        let Some(item) = self.attribute("item") else {
            let id = resource_id(self.attribute("tag")?)?;
            return Some(SizedIngredient::Tag { id, count });
        };
        Some(SizedIngredient::Item(ItemStack {
            id: resource_id(item).filter(|id| id != "minecraft:air")?,
            count,
            components: self.data_components(),
        }))
    }

    /// `getItemStack` — the ingredient as one stack. `first_of_tag` is the first item with a tag, which
    /// only the game knows.
    pub fn item_stack(
        &self,
        first_of_tag: impl FnOnce(&str) -> Option<String>,
    ) -> Option<ItemStack> {
        match self.ingredient()? {
            SizedIngredient::Item(stack) => Some(stack),
            SizedIngredient::Tag { id, count } => Some(ItemStack::of(first_of_tag(&id)?, count)),
        }
    }

    /// `getFluidStack` — a `fluid` with its `amount` and `<components>`. `None` is `FluidStack.EMPTY`.
    pub fn fluid_stack(&self) -> Option<FluidStack> {
        Some(FluidStack {
            id: resource_id(self.attribute("fluid")?).filter(|id| id != "minecraft:empty")?,
            amount: Some(self.get_as("amount").unwrap_or(1)).filter(|amount| *amount > 0)?,
            components: self.data_components(),
        })
    }

    /// `getBlockInfo` — a `block` with its `<properties name="" value=""/>` and `<nbt>`. Without a
    /// block it is air, `BlockInfo.EMPTY`.
    ///
    /// The Java leaves out a property the block does not have. Only the caller can know that here.
    pub fn block_info(&self) -> BlockInfo {
        let block = self.attribute("block").and_then(resource_id);
        let Some(block) = block.filter(|id| id != "minecraft:air") else {
            return BlockInfo::default();
        };
        let properties = self
            .elements()
            .filter(|child| child.name == "properties")
            .filter_map(|child| Some((child.attribute("name")?, child.attribute("value")?)))
            .filter(|(name, value)| !name.is_empty() && !value.is_empty())
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        let nbt = self.elements().filter(|child| child.name == "nbt").last();
        BlockInfo {
            tag: nbt
                .and_then(Element::compound_tag)
                .filter(|tag| !tag.is_empty()),
            ..BlockInfo::of(BlockState {
                name: block,
                properties,
            })
        }
    }

    /// `getEntityInfo` — an entity by `type`, with its `<nbt>`. Without an `id` it gets a random one.
    pub fn entity_info(&self, rng: &mut Rng) -> EntityInfo {
        EntityInfo {
            id: self.get_as("id").unwrap_or_else(|| rng.next_u64() as i32),
            entity_type: self.attribute("type").and_then(resource_id),
            tag: self
                .child("nbt")
                .map(|nbt| nbt.compound_tag().unwrap_or_default()),
        }
    }

    /// `getContent` — the text directly in here, with `<lang key=""/>` translated and `<br/>` as a line
    /// break. Other elements are left out, with what is in them.
    ///
    /// Each piece of text loses one leading space, unless it follows a `<lang>`. `pretty` first turns
    /// every line break in the template, and the indentation around it, into one space.
    pub fn content(&self, pretty: bool, lang: &Localization) -> String {
        let mut content = String::new();
        let mut is_after_lang = false;
        for child in &self.children {
            match child {
                Node::Text(text) => {
                    let text = if pretty {
                        unwrap_lines(text)
                    } else {
                        text.clone()
                    };
                    let trimmed = text.strip_prefix(' ').filter(|_| !is_after_lang);
                    content.push_str(trimmed.unwrap_or(&text));
                }
                Node::Element(element) if element.name == "lang" => {
                    content.push_str(&element.translated(lang));
                }
                Node::Element(element) if element.name == "br" => content.push('\n'),
                Node::Element(_) => {}
            }
            is_after_lang = matches!(child, Node::Element(element) if element.name == "lang");
        }
        content
    }

    /// `getComponents(element, style)` — the text in here as styled lines.
    ///
    /// `<lang key=""/>` is translated, `<br/>` starts a line, and `<style>` styles what is in it. Other
    /// elements are left out. No text at all is no lines, but a `<br/>` at the end leaves an empty one.
    pub fn text_lines(&self, style: &TextStyle, lang: &Localization) -> Vec<TextLine> {
        let mut lines = Vec::new();
        let mut line: Option<TextLine> = None;
        for child in &self.children {
            let run = match child {
                Node::Text(text) => unwrap_lines(text),
                Node::Element(element) => match element.name.as_str() {
                    "lang" => element.translated(lang),
                    "br" => {
                        lines.push(line.take().unwrap_or_default());
                        line = Some(TextLine::new());
                        continue;
                    }
                    "style" => {
                        let nested = element.text_lines(&style.with(element, lang), lang);
                        for (index, runs) in nested.into_iter().enumerate() {
                            // The first goes on with the line it is in.
                            if index > 0 {
                                lines.extend(line.take());
                            }
                            line.get_or_insert_default().extend(runs);
                        }
                        continue;
                    }
                    _ => continue,
                },
            };
            line.get_or_insert_default().push((run, style.clone()));
        }
        lines.extend(line);
        lines
    }

    /// What a `<lang key=""/>` stands for.
    fn translated(&self, lang: &Localization) -> String {
        lang.format(self.attribute("key").unwrap_or_default(), &[])
    }

    fn push_text(&mut self, text: &str) {
        if let Some(Node::Text(last)) = self.children.last_mut() {
            last.push_str(text);
        } else if !text.is_empty() {
            self.children.push(Node::Text(text.to_owned()));
        }
    }
}

/// What is left to read, of a template or of the NBT in one.
struct Cursor<'a> {
    rest: &'a str,
}

impl<'a> Cursor<'a> {
    /// Step over `token`, or `None` when something else is next.
    fn eat(&mut self, token: &str) -> Option<()> {
        self.rest = self.rest.strip_prefix(token)?;
        Some(())
    }

    /// Step over everything up to and including `end`, and return what was before it.
    fn until(&mut self, end: &str) -> Option<&'a str> {
        let (before, after) = self.rest.split_once(end)?;
        self.rest = after;
        Some(before)
    }

    /// The longest run of characters that fit, which may be empty.
    fn run(&mut self, fits: impl Fn(char) -> bool) -> &'a str {
        let end = self.rest.find(|c| !fits(c)).unwrap_or(self.rest.len());
        let (run, after) = self.rest.split_at(end);
        self.rest = after;
        run
    }

    /// Whether there was any.
    fn skip_space(&mut self) -> bool {
        !self.run(char::is_whitespace).is_empty()
    }

    /// The quote that is next, if one is.
    fn quote(&self) -> Option<char> {
        let next = self.rest.chars().next()?;
        matches!(next, '"' | '\'').then_some(next)
    }

    // ----------------------------------------------------------------------------- XML

    /// What may stand around the root: space, comments, and instructions such as `<?xml …?>`.
    fn skip_misc(&mut self) -> Option<()> {
        loop {
            self.skip_space();
            if self.eat("<!--").is_some() {
                self.until("-->")?;
            } else if self.eat("<?").is_some() {
                self.until("?>")?;
            } else {
                return Some(());
            }
        }
    }

    /// Any character past ASCII is part of a name. `ก่อน` has a tone mark in it, which is no letter.
    fn name(&mut self) -> Option<String> {
        let is_ascii = |c: char| c.is_ascii_alphanumeric() || "_-.:".contains(c);
        let name = self.run(|c| is_ascii(c) || !c.is_ascii() && !c.is_whitespace());
        let is_start = |c: char| !c.is_ascii_digit() && !"-.".contains(c);
        name.starts_with(is_start).then(|| name.to_owned())
    }

    fn element(&mut self, depth: usize) -> Option<Element> {
        self.eat("<")?;
        let mut element = Element {
            name: self.name().filter(|_| depth < MAX_DEPTH)?,
            ..Element::default()
        };
        loop {
            let is_apart = self.skip_space();
            if self.eat("/>").is_some() {
                return Some(element);
            }
            if self.eat(">").is_some() {
                break;
            }
            let (name, value) = self.attribute().filter(|_| is_apart)?;
            if element.attributes.insert(name, value).is_some() {
                return None;
            }
        }
        loop {
            let text = self.run(|c| c != '<');
            element.push_text(&decode_entities(text)?);
            if self.eat("</").is_some() {
                let is_own = self.name()? == element.name;
                self.skip_space();
                self.eat(">")?;
                return is_own.then_some(element);
            } else if self.eat("<!--").is_some() {
                self.until("-->")?;
            } else if self.eat("<![CDATA[").is_some() {
                element.push_text(self.until("]]>")?);
            } else if self.eat("<?").is_some() {
                self.until("?>")?;
            } else {
                let child = self.element(depth + 1)?;
                element.children.push(Node::Element(child));
            }
        }
    }

    fn attribute(&mut self) -> Option<(String, String)> {
        let name = self.name()?;
        self.skip_space();
        self.eat("=")?;
        self.skip_space();
        let quote = self.quote()?;
        let value = self.rest[1..].split_once(quote);
        let (value, after) = value.filter(|(value, _)| !value.contains('<'))?;
        self.rest = after;
        // A line break in an attribute is a space. One written as `&#10;` is a line break.
        Some((name, decode_entities(&value.replace(['\n', '\t'], " "))?))
    }

    // ----------------------------------------------------------------------------- NBT

    /// `TagParser.readStruct`. One comma after the last entry is allowed, as there.
    fn compound(&mut self, depth: usize) -> Option<CompoundTag> {
        self.eat("{")?;
        let mut tag = CompoundTag::new();
        loop {
            self.skip_space();
            if self.eat("}").is_some() {
                return Some(tag);
            }
            let key = self.string().filter(|key| !key.is_empty())?;
            self.skip_space();
            self.eat(":")?;
            tag.insert(key, self.value(depth + 1)?);
            self.skip_space();
            if self.eat(",").is_none() {
                self.eat("}")?;
                return Some(tag);
            }
        }
    }

    /// `TagParser.readList` — a list, or a typed array such as `[I; 1, 2]`, whose items are integers. A
    /// boolean is one, being a byte in Java.
    fn list(&mut self, depth: usize) -> Option<Value> {
        self.eat("[")?;
        let is_array = ["B;", "I;", "L;"]
            .iter()
            .any(|kind| self.eat(kind).is_some());
        let mut items = Vec::new();
        loop {
            self.skip_space();
            if self.eat("]").is_some() {
                break;
            }
            items.push(self.value(depth + 1)?);
            self.skip_space();
            if self.eat(",").is_none() {
                self.eat("]")?;
                break;
            }
        }
        let is_integer = |item: &Value| item.is_i64() || item.is_boolean();
        (!is_array || items.iter().all(is_integer)).then_some(Value::Array(items))
    }

    /// `TagParser.readValue`.
    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth >= MAX_DEPTH {
            return None;
        }
        self.skip_space();
        if self.rest.starts_with('{') {
            return self.compound(depth).map(Value::Object);
        }
        if self.rest.starts_with('[') {
            return self.list(depth);
        }
        let is_quoted = self.quote().is_some();
        let text = self.string()?;
        if is_quoted {
            return Some(Value::String(text));
        }
        (!text.is_empty()).then(|| scalar(&text))
    }

    /// `StringReader.readString` — quoted either way, or a bare word, which may be empty. In quotes a
    /// backslash is only for the quote and itself.
    fn string(&mut self) -> Option<String> {
        let Some(quote) = self.quote() else {
            let word = self.run(|c| c.is_ascii_alphanumeric() || "_-.+".contains(c));
            return Some(word.to_owned());
        };
        let mut text = String::new();
        let mut chars = self.rest[1..].chars();
        loop {
            let next = match chars.next()? {
                '\\' => chars.next().filter(|c| *c == '\\' || *c == quote)?,
                c if c == quote => break,
                c => c,
            };
            text.push(next);
        }
        self.rest = chars.as_str();
        Some(text)
    }
}

/// `TagParser.type` — a bare word as the number its spelling says, or as itself. A number too large for
/// its type is a word, as in Java.
fn scalar(word: &str) -> Value {
    if word.eq_ignore_ascii_case("true") {
        return Value::Bool(true);
    }
    if word.eq_ignore_ascii_case("false") {
        return Value::Bool(false);
    }
    let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let number = match word[digits.len()..].to_ascii_lowercase().as_str() {
        "" => integer::<i32>(digits).or_else(|| real(digits).filter(|_| digits.contains('.'))),
        "b" => integer::<i8>(digits),
        "s" => integer::<i16>(digits),
        "l" => integer::<i64>(digits),
        "f" | "d" => real(digits),
        _ => None,
    };
    number.unwrap_or_else(|| Value::from(word))
}

/// A leading zero makes it a word: `007` is somebody's name.
fn integer<T: FromStr + Into<Value>>(digits: &str) -> Option<Value> {
    let unsigned = digits.strip_prefix(['+', '-']).unwrap_or(digits);
    if unsigned.len() > 1 && unsigned.starts_with('0') {
        return None;
    }
    digits.parse::<T>().ok().map(Into::into)
}

fn real(digits: &str) -> Option<Value> {
    Number::from_f64(decimal(digits)?).map(Value::Number)
}

/// Rust also reads `inf` and `nan`, which here are words.
fn decimal<T: FromStr>(text: &str) -> Option<T> {
    let is_plain = |byte: u8| byte.is_ascii_digit() || b".eE+-".contains(&byte);
    text.parse().ok().filter(|_| text.bytes().all(is_plain))
}

/// `Float.parseFloat`.
fn float(text: &str) -> Option<f32> {
    let text = text.trim();
    decimal(text.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(text))
}

/// `Long.decode`.
fn decode_long(text: &str) -> Option<i64> {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let hex = ["0x", "0X", "#"]
        .iter()
        .find_map(|prefix| unsigned.strip_prefix(prefix));
    let (digits, radix) = match (hex, unsigned.strip_prefix('0')) {
        (Some(hex), _) => (hex, 16),
        (None, Some(octal)) if !octal.is_empty() => (octal, 8),
        _ => (unsigned, 10),
    };
    // The sign goes in front of the prefix, not after it.
    if digits.starts_with(['+', '-']) {
        return None;
    }
    let value = i64::from_str_radix(digits, radix).ok()?;
    Some(if text.starts_with('-') { -value } else { value })
}

/// `ResourceLocation.parse(text).toString()`, or `None` where that throws.
fn resource_id(text: &str) -> Option<String> {
    let (namespace, path) = match text.split_once(':') {
        None => ("minecraft", text),
        Some(("", path)) => ("minecraft", path),
        Some(parts) => parts,
    };
    let is_path = path.bytes().all(|b| b == b'/' || is_namespace_byte(b));
    (is_namespace(namespace) && is_path && !path.is_empty()).then(|| format!("{namespace}:{path}"))
}

fn decode_entities(text: &str) -> Option<String> {
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((literal, after)) = rest.split_once('&') {
        let (entity, after) = after.split_once(';')?;
        decoded.push_str(literal);
        decoded.push(match entity {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => numeric_entity(entity)?,
        });
        rest = after;
    }
    decoded.push_str(rest);
    Some(decoded)
}

/// XML has no other control characters than these three, escaped or not.
fn is_xml_char(c: char) -> bool {
    c >= ' ' || matches!(c, '\t' | '\n' | '\r')
}

/// `#65` or `#x41`.
fn numeric_entity(entity: &str) -> Option<char> {
    let digits = entity.strip_prefix('#')?;
    let code = match digits.strip_prefix('x') {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => digits.parse(),
    };
    char::from_u32(code.ok()?).filter(|c| is_xml_char(*c))
}

/// `replaceAll("\\h*\\R+\\h*", " ")` — each run of line breaks, with the spaces on both sides, as one
/// space. A line with only spaces in it ends one run and starts another, so it leaves two.
fn unwrap_lines(text: &str) -> String {
    let is_break = |c: char| matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
    let is_blank = |c: char| c.is_whitespace() && !is_break(c);
    let mut unwrapped = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(is_break) {
        unwrapped.push_str(rest[..at].trim_end_matches(is_blank));
        unwrapped.push(' ');
        rest = rest[at..]
            .trim_start_matches(is_break)
            .trim_start_matches(is_blank);
    }
    unwrapped.push_str(rest);
    unwrapped
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(xml: &str) -> Element {
        Element::parse(xml).unwrap_or_else(|| panic!("not XML: {xml}"))
    }

    /// An element with one attribute, `v`.
    fn attribute(value: &str) -> Element {
        let mut element = Element::default();
        element.attributes.insert("v".into(), value.into());
        element
    }

    fn lang() -> Localization {
        let mut lang = Localization::default();
        lang.append([("greet".to_owned(), "Hello".to_owned())]);
        lang
    }

    fn compound(text: &str) -> Option<Value> {
        let mut element = Element::default();
        element.push_text(text);
        element.compound_tag().map(Value::Object)
    }

    #[test]
    fn a_template_becomes_a_tree_in_order() {
        let ui = parse(
            "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<!-- a <template> -->\r\n\
             <ldlib2-ui xmlns:xsi='http://x' >\r\n  <root class=\"a b\" id = 'it&apos;s'/>\r\n\
             <style><![CDATA[a > b { c: \"&amp;\" }]]></style></ldlib2-ui>\n<?end?><!-- z -->\n",
        );
        assert_eq!(ui.name, "ldlib2-ui");
        assert_eq!(ui.attribute("xmlns:xsi"), Some("http://x"));
        let names: Vec<_> = ui.elements().map(|child| child.name.as_str()).collect();
        assert_eq!(names, ["root", "style"]);
        let root = ui.child("root").unwrap();
        assert_eq!(root.attribute("class"), Some("a b"));
        assert_eq!(root.attribute("id"), Some("it's"));
        assert_eq!(root.attribute("missing"), None);
        assert_eq!(
            ui.child("style").unwrap().text_content(),
            "a > b { c: \"&amp;\" }"
        );
        assert_eq!(
            ui.children[0],
            Node::Text("\n  ".to_owned()),
            "one line ending"
        );
    }

    #[test]
    fn text_is_one_node_around_what_is_not_there() {
        let element =
            parse("<a>one <!-- <b/> -->&lt;two&#x41;&#66;<?x?><![CDATA[&lt;]]><b>in</b> out</a>");
        assert_eq!(element.children.len(), 3);
        assert_eq!(element.children[0], Node::Text("one <twoAB&lt;".to_owned()));
        assert_eq!(element.text_content(), "one <twoAB&lt;in out");
        assert!(parse("<a><![CDATA[]]></a>").children.is_empty());
        assert_eq!(parse("<ก่อน ชื่อ='ค'/>").attribute("ชื่อ"), Some("ค"));
        // A written line break is a space in an attribute, an escaped one is not.
        assert_eq!(parse("<a v='1\n2&#10;3'/>").attribute("v"), Some("1 2\n3"));
    }

    #[test]
    fn what_is_not_xml_is_none() {
        for bad in [
            "",
            "  ",
            "text",
            "<a>",
            "<a",
            "</a>",
            "<a></b>",
            "<a><b></a></b>",
            "<a/><b/>",
            "<a/>text",
            "<a b/>",
            "<a b=c/>",
            "<a b='c/>",
            "<a b='1' b='2'/>",
            "<a b='1'c='2'/>",
            "<a b='<'/>",
            "<a>&nbsp;</a>",
            "<a>&amp</a>",
            "<a>&#0;</a>",
            "<a>\0</a>",
            "<-a/>",
            "<a>&#xd800;</a>",
            "<a><!-- </a>",
            "<a><![CDATA[</a>",
            "< a/>",
            "<1/>",
            "<!DOCTYPE a><a/>",
            "<!DOCTYPE a [<!ENTITY x SYSTEM 'file:///etc/passwd'>]><a>&x;</a>",
        ] {
            assert_eq!(Element::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn nesting_is_bounded_instead_of_overflowing_the_stack() {
        let nest = |depth| format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth));
        assert!(Element::parse(&nest(MAX_DEPTH)).is_some());
        assert!(Element::parse(&nest(MAX_DEPTH + 1)).is_none());
        assert!(Element::parse(&nest(100_000)).is_none());

        let nest = |depth| format!("{{a:{}{}}}", "[".repeat(depth), "]".repeat(depth));
        assert!(compound(&nest(MAX_DEPTH - 1)).is_some());
        assert!(compound(&nest(MAX_DEPTH)).is_none());
        assert!(compound(&nest(100_000)).is_none());
    }

    #[test]
    fn numbers_read_as_java_reads_them() {
        let int = |text| attribute(text).get_as::<i32>("v");
        assert_eq!(
            (int("-5"), int("+5"), int("007")),
            (Some(-5), Some(5), Some(7))
        );
        assert_eq!((int(" 5"), int("5.0"), int("")), (None, None, None));
        assert_eq!(int("2147483648"), None);
        assert_eq!(attribute("2147483648").get_as::<i64>("v"), Some(1 << 31));
        assert_eq!(attribute("5").get_as::<i32>("w"), None);

        let float = |text| attribute(text).get_as_float("v");
        for text in ["1.5", " 1.5 ", "1.5f", "+1.5D", "15e-1"] {
            assert_eq!(float(text), Some(1.5), "{text:?}");
        }
        for text in ["", "f", "50%", "1.5ff", "inf", "NaN", "Infinity"] {
            assert_eq!(float(text), None, "{text:?}");
        }
    }

    #[test]
    fn any_text_but_true_is_false() {
        let boolean = |text| attribute(text).get_as_boolean("v");
        assert_eq!((boolean("true"), boolean("TRUE")), (Some(true), Some(true)));
        for text in ["false", "yes", "1", "", " true"] {
            assert_eq!(boolean(text), Some(false), "{text:?}");
        }
        assert_eq!(attribute("true").get_as_boolean("w"), None);
    }

    #[test]
    fn a_colour_without_alpha_is_opaque_but_zero_is_not() {
        let color = |text| attribute(text).get_as_color("v").map(|color| color as u32);
        for red in ["0xff0000", "0XFF0000", "#ff0000", "16711680", "077600000"] {
            assert_eq!(color(red), Some(0xffff_0000), "{red}");
        }
        assert_eq!(color("0x80ff0000"), Some(0x80ff_0000));
        assert_eq!(color("-1"), Some(0xffff_ffff));
        assert_eq!((color("0"), color("#000000")), (Some(0), Some(0)));
        for bad in [
            "",
            "red",
            "#",
            "0x",
            "#-1",
            "--1",
            "08",
            "0xfffffffffffffffff",
        ] {
            assert_eq!(color(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn vectors_are_numbers_one_space_apart() {
        let pos = |text| attribute(text).get_as_block_pos("v");
        assert_eq!(pos("1 -2 3"), Some(IVec3::new(1, -2, 3)));
        assert_eq!(
            pos("1 2 3 4"),
            Some(IVec3::new(1, 2, 3)),
            "the rest is ignored"
        );
        for bad in ["1 2", "1  2 3", " 1 2 3", "1 2 3.5", "", "a b c"] {
            assert_eq!(pos(bad), None, "{bad:?}");
        }
        let element = attribute("0.5 -2 3f");
        assert_eq!(element.get_as_vec3("v"), Some(Vec3::new(0.5, -2.0, 3.0)));
        assert_eq!(element.get_as_vec2("v"), Some(Vec2::new(0.5, -2.0)));
        assert_eq!(attribute("1").get_as_vec2("v"), None);
    }

    #[test]
    fn an_enum_is_found_by_name_in_any_case() {
        let modes = [("STRING", 1), ("NUMBER_INT", 2)];
        assert_eq!(attribute("number_int").get_as_enum("v", &modes), Some(2));
        assert_eq!(attribute("number").get_as_enum("v", &modes), None);
        assert_eq!(attribute("string").get_as_enum("w", &modes), None);
    }

    #[test]
    fn a_line_break_and_its_indentation_is_one_space() {
        assert_eq!(unwrap_lines("a  \n\n\t b"), "a b");
        assert_eq!(
            unwrap_lines("  a  b "),
            "  a  b ",
            "no line break, no change"
        );
        assert_eq!(unwrap_lines("\n  a\n"), " a ");
        // The Java's pattern takes the spaces after a break, so it cannot see past them to the next.
        assert_eq!(unwrap_lines("a\n  \n  b"), "a  b");
        assert_eq!(unwrap_lines(""), "");
    }

    #[test]
    fn nbt_is_read_in_its_own_notation() {
        let text = "{\n  BurnTime: 20s, \"Custom Name\": 'it\\'s', on: true, id: minecraft_stone,\n\
                    l: 5L, b: -1b, f: 1.5f, d: .5, e: 1e2d, list: [{a: 1}, {},], ints: [I; 1, 2],\n}";
        let expected = json!({
            "BurnTime": 20, "Custom Name": "it's", "on": true, "id": "minecraft_stone",
            "l": 5, "b": -1, "f": 1.5, "d": 0.5, "e": 100.0, "list": [{ "a": 1 }, {}], "ints": [1, 2],
        });
        assert_eq!(compound(text), Some(expected));
        assert_eq!(
            compound("{a: [B; true, 1b], b: [1, x]}"),
            Some(json!({ "a": [true, 1], "b": [1, "x"] }))
        );
        // JSON, but for its null and its other escapes.
        let json = r#"{"a": [1, -2.5, "x"], "b": {"c": false}}"#;
        assert_eq!(compound(json), Some(serde_json::from_str(json).unwrap()));
    }

    #[test]
    fn what_only_looks_like_a_number_is_a_word() {
        for word in [
            "007",
            "300b",
            "3000000000",
            "1e5",
            "1.2.3",
            "5x",
            "5bb",
            "inf",
            "nan",
            "-",
            "f",
            "1e999d",
        ] {
            assert_eq!(scalar(word), json!(word));
        }
        assert_eq!((scalar("-0"), scalar("+5")), (json!(0), json!(5)));
    }

    #[test]
    fn what_is_not_a_compound_is_none() {
        for bad in [
            "",
            "5",
            "[]",
            "{",
            "{a}",
            "{a:}",
            "{a:1",
            "{a:1}}",
            "{,}",
            "{a:1,,}",
            "{:1}",
            "{'':1}",
            "{a:'x}",
            "{a:'\\n'}",
            "{a:[1}",
            "{a:[I;x]}",
            "{a:[I;1.5]}",
            "{a:minecraft:stone}",
        ] {
            assert_eq!(compound(bad), None, "{bad:?}");
        }
        assert_eq!(compound(" {} "), Some(json!({})));
    }

    #[test]
    fn a_comment_in_nbt_is_not_part_of_it() {
        let nbt = parse("<nbt>{a: 1,<!-- the second --> b: \"x\n   y\"}</nbt>");
        assert_eq!(
            nbt.compound_tag().map(Value::Object),
            Some(json!({ "a": 1, "b": "x y" }))
        );
    }

    #[test]
    fn an_id_is_completed_or_refused() {
        assert_eq!(resource_id("stone").as_deref(), Some("minecraft:stone"));
        assert_eq!(resource_id(":stone").as_deref(), Some("minecraft:stone"));
        assert_eq!(resource_id("a:b/c.d").as_deref(), Some("a:b/c.d"));
        for bad in [
            "", ":", "a:", "::stone", "Stone", "a:b:c", "a b", "A:b", "a/b:c",
        ] {
            assert_eq!(resource_id(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn an_item_has_its_count_and_components() {
        let xml = "<item-slot item='bow' count='3'><components>\n {\"minecraft:damage\": 7}\n</components></item-slot>";
        let stack = parse(xml).item_stack(|_| None).unwrap();
        assert_eq!((stack.id.as_str(), stack.count), ("minecraft:bow", 3));
        assert_eq!(
            Value::Object(stack.components),
            json!({ "minecraft:damage": 7 })
        );

        let plain = parse("<a item='x:y' count='?'><components>{broken</components></a>");
        assert_eq!(plain.item_stack(|_| None), Some(ItemStack::of("x:y", 1)));
    }

    #[test]
    fn an_ingredient_is_an_item_before_it_is_a_tag() {
        let first = |tag: &str| (tag == "c:ores").then(|| "minecraft:iron_ore".to_owned());
        let tag = parse("<a tag='c:ores' count='2'/>");
        assert_eq!(
            tag.ingredient(),
            Some(SizedIngredient::Tag {
                id: "c:ores".to_owned(),
                count: 2
            })
        );
        assert_eq!(
            tag.item_stack(first),
            Some(ItemStack::of("minecraft:iron_ore", 2))
        );
        assert_eq!(parse("<a tag='c:none'/>").item_stack(first), None);
        assert_eq!(parse("<a tag='c:ores' count='0'/>").ingredient(), None);
        assert_eq!(parse("<a item='bow' count='-1'/>").ingredient(), None);
        // Air is empty, and does not fall through to the tag.
        for empty in [
            "<a/>",
            "<a item='air' tag='c:ores'/>",
            "<a item='Not An Id'/>",
        ] {
            assert_eq!(parse(empty).ingredient(), None, "{empty}");
        }
    }

    #[test]
    fn a_fluid_keeps_a_large_amount() {
        let fluid = parse("<a fluid='water' amount='3000000'/>").fluid_stack();
        let fluid = fluid.unwrap();
        assert_eq!(
            (fluid.id.as_str(), fluid.amount),
            ("minecraft:water", 3_000_000)
        );
        assert_eq!(parse("<a fluid='lava'/>").fluid_stack().unwrap().amount, 1);
        assert_eq!(parse("<a fluid='minecraft:empty'/>").fluid_stack(), None);
        assert_eq!(parse("<a amount='5'/>").fluid_stack(), None);
        assert_eq!(parse("<a fluid='water' amount='0'/>").fluid_stack(), None);
    }

    #[test]
    fn a_block_has_its_properties_and_nbt() {
        let info = parse(
            "<a block='furnace'><properties name='lit' value='true'/><properties name='facing'/>\
             <properties name='' value='x'/><nbt>{BurnTime: 20s}</nbt></a>",
        )
        .block_info();
        assert_eq!(info.block_state.name, "minecraft:furnace");
        let properties: Vec<_> = info.block_state.properties.into_iter().collect();
        assert_eq!(properties, [("lit".to_owned(), "true".to_owned())]);
        assert_eq!(info.tag.map(Value::Object), Some(json!({ "BurnTime": 20 })));

        assert_eq!(
            parse("<a block='stone'><nbt>{}</nbt></a>").block_info().tag,
            None
        );
        for air in ["<a/>", "<a block='air'><nbt>{a:1}</nbt></a>"] {
            let info = parse(air).block_info();
            assert_eq!(info.block_state, BlockState::default());
            assert_eq!(info.tag, None);
        }
    }

    #[test]
    fn an_entity_without_an_id_draws_one() {
        let known = parse("<a id='7' type='pig'><nbt>{Age: 1}</nbt></a>");
        let info = known.entity_info(&mut Rng::from_seed(1));
        assert_eq!(
            (info.id, info.entity_type.as_deref()),
            (7, Some("minecraft:pig"))
        );
        assert_eq!(info.tag.map(Value::Object), Some(json!({ "Age": 1 })));

        let mut rng = Rng::from_seed(1);
        let bare = parse("<a/>");
        let (first, second) = (bare.entity_info(&mut rng), bare.entity_info(&mut rng));
        assert_ne!(first.id, second.id);
        assert_eq!((first.entity_type, first.tag), (None, None));
        // Unreadable NBT is an empty compound, not the lack of one.
        let broken = parse("<a id='1'><nbt>oops</nbt></a>").entity_info(&mut rng);
        assert_eq!(broken.tag, Some(CompoundTag::new()));
    }

    #[test]
    fn content_drops_one_space_unless_a_translation_is_before_it() {
        let content = |xml: &str| parse(xml).content(true, &lang());
        assert_eq!(content("<a>\n  hi\n  there\n</a>"), "hi there ");
        assert_eq!(content("<a>one <br/> two</a>"), "one \ntwo");
        assert_eq!(
            content("<a> <lang key='greet'/> you<b>no</b> all</a>"),
            "Hello youall"
        );
        assert_eq!(content("<a><lang key='un.known'/><lang/></a>"), "un.known");
        assert_eq!(content("<a/>"), "");
        // As written, the line break is there and so is the space after it.
        assert_eq!(parse("<a> x\n y</a>").content(false, &lang()), "x\n y");
    }

    /// Each line as its texts, a bold one in stars.
    fn lines(xml: &str) -> Vec<String> {
        let show = |(text, style): &(String, TextStyle)| match style.bold {
            Some(true) => format!("*{text}*"),
            _ => text.clone(),
        };
        parse(xml)
            .text_lines(&TextStyle::default(), &lang())
            .iter()
            .map(|line| line.iter().map(show).collect())
            .collect()
    }

    #[test]
    fn styled_text_breaks_into_lines() {
        assert_eq!(lines("<a>x<lang key='greet'/><br/>y</a>"), ["xHello", "y"]);
        // The style goes on over its own line breaks, joining the lines around it, and ends with it.
        assert_eq!(
            lines("<a>x<style bold='true'>1<br/>2<br/>3</style>y</a>"),
            ["x*1*", "*2*", "*3*y"]
        );
        assert_eq!(lines("<a><style bold='true'>a</style>b</a>"), ["*a*b"]);
        assert_eq!(lines("<a/>"), Vec::<String>::new());
        assert_eq!(lines("<a><style/><b>no</b></a>"), Vec::<String>::new());
        assert_eq!(lines("<a><br/></a>"), ["", ""]);
    }

    #[test]
    fn a_nested_style_keeps_what_it_does_not_set() {
        let element = parse(
            "<a><style bold='true' color='#ff0000' font='uniform' link='x' hover-info='greet'>\
             <style bold='false' italic='true' color='oops' url-link='y' font='No Font'>t</style></style></a>",
        );
        let lines = element.text_lines(&TextStyle::default(), &lang());
        let expected = TextStyle {
            // A colour that does not read is white.
            color: Some(-1),
            bold: Some(false),
            italic: Some(true),
            font: Some("minecraft:uniform".to_owned()),
            hover_info: Some("Hello".to_owned()),
            click_url: Some("@#y".to_owned()),
            ..TextStyle::default()
        };
        assert_eq!(lines, [vec![("t".to_owned(), expected)]]);

        let element = parse(
            "<a><style url-link='old'><style link='x' underlined='true' strikethrough='true' \
             obfuscated='no'>t</style></style></a>",
        );
        let expected = TextStyle {
            underlined: Some(true),
            strikethrough: Some(true),
            obfuscated: Some(false),
            click_url: Some("@!x".to_owned()),
            ..TextStyle::default()
        };
        assert_eq!(
            element.text_lines(&TextStyle::default(), &lang()),
            [vec![("t".to_owned(), expected)]]
        );
    }
}
