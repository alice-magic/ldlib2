//! `gui.ui.style` — selectors, stylesheets, the cascade, and the engine that runs them.
//!
//! A [`Stylesheet`] is a list of [`StyleRule`]s. The [`StyleEngine`] finds the ones whose
//! [`HierarchicalStyleMatcher`] matches an element and puts what they declare into the element's
//! [`StyleBag`] as [`StyleSlot`]s. Of the slots of one property the bag takes the best by origin, then
//! specificity, then source order.
//!
//! # What replaced what
//!
//! | Java | Rust | Why |
//! |---|---|---|
//! | `UIElement` | [`StyleElement`] | all of it that is used here. The [widget tree](crate::gui::ui::widget) is one, and a test makes a smaller one |
//! | `StyleSelector` and `SelectorType` | [`StyleSelector`] with a [`SelectorType`] that has the name in it | no `Either` to unwrap |
//! | `StyleValue<T>`, computed on demand | [`Declaration`], computed when parsed | |
//! | `StyleChangeListener<T>`, one list per property | a [`StyleChangeListener`] on the bag, which is one element's | a property is not global here |
//! | `IValueInterpolator<T>` | [`Eases`](crate::math::Eases) for the timing, [`StyleValue::interpolate`] for the value | |
//! | `LOGGER.warn` | [`Stylesheet::warnings`] | |
//! | `StylesheetManager.INSTANCE` | a [`StylesheetManager`] to hold | |
//! | `Style`, `BasicStyle`, `LayoutStyle` | [`Style`] and two wrappers with typed names | |
//! | `TaffyLayoutStyle` and the setters of `LayoutProperties.init()` | [`LayoutStyle::to_taffy`] | |
//!
//! # Kept as it is
//!
//! Sheets are written against what the Java does, so the matcher does the same where CSS would not:
//!
//! - Specificity is one sum: 1 for an element, 10 for a class or state, 100 for an id, and 1000 for a
//!   `:not()`, whatever is inside it.
//! - After one `>`, every later combinator is a child combinator too: `a > b c` is `a > b > c`.
//! - A state needs something in front of it. `:not(:disabled)` is about an element *named* `disabled`,
//!   and so is always true. The shipped sheets have it in `.__configurator_line__:hovered:not(:disabled)`.
//!   For the same reason a state goes before a `:not()`: `a:not(b):focus` matches nothing.
//! - What the selector grammar does not know is skipped, so `a + b` is `a b`.
//! - A rule that is equal to an earlier one of its sheet is not there. In `.x { width: 1 } .y { width: 2 }
//!   .x { width: 1 }` it is `.y` that wins.
//! - `width: ;` sets the empty text, which for a length is `auto`. `width:;` sets nothing.
//! - A malformed value still takes part in the cascade. Where it wins, the property is as if never
//!   set, and does not fall back to the next rule.
//!
//! # Deviations
//!
//! - `Stylesheet` had its rules indexed by element, class and id. That only saved time, and the first
//!   thing a matcher does is the same comparison, so there is no index.
//! - A sheet is added once. Of one added twice, Java's `removeStylesheet` took the rules off every
//!   element and left the second copy to come back with the next reload.
//! - `gap-row` works. `LPSizeData` read `gap-column` for both axes.
//! - A comment opened inside a line comment, or the other way round, belongs to the outer one.
//! - `clearAllStylesheets` also dropped the local sheets until something else reloaded the element.
//!   [`StyleEngine::clear_stylesheets`] leaves them.
//! - A change without a transition ends one still running, which in Java went on to its old target.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::{self, Display};
use std::hash::Hash;
use std::iter::successors;
use std::ops::{Deref, RangeInclusive};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Map, Value};
use taffy::{
    AlignContent, AlignItems, Dimension, FlexDirection, FlexWrap, GridAutoFlow, GridPlacement,
    GridTemplateArea, LengthPercentage, LengthPercentageAuto, Line, Rect as Edges, Size,
    TrackSizingFunction,
};

use super::animation::{
    ANIMATION_SPECIFICITY, Transition, TransitionAnimation, triggers_transition,
};
use super::properties::{Property, PropertyId, PropertyRegistry};
use super::values::{
    GridTemplate, LayoutDirection, Length, StyleKeyword, StyleValue, Texture, Transform2D,
};
use crate::utils::animation::AnimationEngine;

/// `ValueParser` — LSS text to JSON, for the property to narrow.
pub type ValueParser = fn(&str) -> Option<Value>;

// ---- elements ----

/// `UIElement`, as far as styling goes. An implementation is a handle: a clone is the same element.
pub trait StyleElement: Clone + Eq + Hash + 'static {
    /// `getElementName` — what an element selector matches, `text-field`.
    fn element_name(&self) -> Rc<str>;

    /// `getId`. Empty when it has none.
    fn id(&self) -> Rc<str>;

    /// `hasClass`. States are classes: `:hover` looks for `__hovered__`.
    fn has_class(&self, class: &str) -> bool;

    /// `isInternalUI` — whether it is part of another widget rather than put there by a user.
    fn is_internal_ui(&self) -> bool {
        false
    }

    /// `getParent`.
    fn parent(&self) -> Option<Self>;

    /// `getSafeChildren`.
    fn children(&self) -> Vec<Self>;

    /// `getStyleBag`.
    fn style_bag(&self) -> StyleBag;

    /// `getLocalStylesheets` — sheets for this element and everything in it.
    fn local_stylesheets(&self) -> Vec<Stylesheet> {
        Vec::new()
    }
}

// ---- selectors ----

/// `SelectorScope` — whose elements a selector is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectorScope {
    /// Any.
    #[default]
    All,
    /// `:host`, those a user put there.
    Host,
    /// `:internal`, the parts of other widgets.
    Internal,
}

/// `SelectorType`, with the identity it goes by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectorType {
    /// `:not(…)`.
    Not(HierarchicalStyleMatcher),
    /// `.name`, and `:name`, which is `.__name__`.
    Class(String),
    /// `#name`.
    Id(String),
    /// `name`.
    Element(String),
    /// `*`.
    Universal,
}

/// `StyleSelector` — one condition on one element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleSelector {
    /// What it looks at.
    pub kind: SelectorType,
    /// Whose elements it is about.
    pub scope: SelectorScope,
}

impl StyleSelector {
    /// `parsePureSelector`.
    fn new(text: &str, scope: SelectorScope) -> Self {
        let kind = match (text.strip_prefix('.'), text.strip_prefix('#')) {
            (Some(class), _) => SelectorType::Class(class.to_owned()),
            (_, Some(id)) => SelectorType::Id(id.to_owned()),
            _ if text == "*" => SelectorType::Universal,
            _ => SelectorType::Element(text.to_owned()),
        };
        Self { kind, scope }
    }

    /// What follows the colon, if this can be written as a state.
    fn state(&self) -> Option<&str> {
        let (SelectorType::Class(class), SelectorScope::All) = (&self.kind, self.scope) else {
            return None;
        };
        let state = class.strip_prefix("__")?.strip_suffix("__")?;
        match state {
            "hovered" => Some("hover"),
            "" | "hover" | "host" | "internal" => None,
            state => Some(state),
        }
    }

    /// `matches`.
    pub fn matches<E: StyleElement>(&self, element: &E) -> bool {
        let is_in_scope = match self.scope {
            SelectorScope::All => true,
            SelectorScope::Host => !element.is_internal_ui(),
            SelectorScope::Internal => element.is_internal_ui(),
        };
        is_in_scope
            && match &self.kind {
                SelectorType::Not(matcher) => !matcher.matches(element),
                SelectorType::Class(class) => element.has_class(class),
                SelectorType::Id(id) => **id == *element.id(),
                SelectorType::Element(name) => **name == *element.element_name(),
                SelectorType::Universal => true,
            }
    }

    /// `weight`.
    pub fn weight(&self) -> i32 {
        match self.kind {
            SelectorType::Not(_) => 1000,
            SelectorType::Id(_) => 100,
            SelectorType::Class(_) => 10,
            SelectorType::Element(_) => 1,
            SelectorType::Universal => 0,
        }
    }
}

impl Display for StyleSelector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            SelectorType::Not(matcher) => write!(f, ":not({matcher})")?,
            SelectorType::Class(class) => write!(f, ".{class}")?,
            SelectorType::Id(id) => write!(f, "#{id}")?,
            SelectorType::Element(name) => f.write_str(name)?,
            SelectorType::Universal => f.write_str("*")?,
        }
        f.write_str(match self.scope {
            SelectorScope::All => "",
            SelectorScope::Host => ":host",
            SelectorScope::Internal => ":internal",
        })
    }
}

/// `StyleMatcher` — conditions on the same element, all of which must hold: `button.big:hover`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StyleMatcher(pub Vec<StyleSelector>);

impl StyleMatcher {
    /// `matches`.
    pub fn matches<E: StyleElement>(&self, element: &E) -> bool {
        self.0.iter().all(|selector| selector.matches(element))
    }

    /// `weight`.
    pub fn weight(&self) -> i32 {
        self.0.iter().map(StyleSelector::weight).sum()
    }
}

impl Display for StyleMatcher {
    /// `.__focus__` is written `:focus`, but only where it would be read as that again.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut may_be_state = false;
        for selector in &self.0 {
            match selector.state().filter(|_| may_be_state) {
                Some(state) => write!(f, ":{state}")?,
                None => selector.fmt(f)?,
            }
            may_be_state = !matches!(selector.kind, SelectorType::Not(_));
        }
        Ok(())
    }
}

/// `HierarchicalStyleMatcher.SelectorGroup` — one step of a selector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectorGroup {
    /// What the element at this step must be.
    pub matcher: StyleMatcher,
    /// Whether its parent must match the step before, rather than any ancestor.
    pub is_child_combinator: bool,
}

/// `HierarchicalStyleMatcher` — a whole selector: `dialog > .title label:hover`.
///
/// Its last step is matched against the element and the ones before against its ancestors, trying
/// each ancestor a descendant step could mean until the rest matches too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HierarchicalStyleMatcher {
    groups: Vec<SelectorGroup>,
}

/// A piece of a selector.
enum Token<'a> {
    /// What is in `:not(…)`.
    Not(&'a str),
    /// A name with its states, `button:hover`.
    Simple(&'a str),
    /// `>`.
    Child,
    Space,
}

/// The token `text` starts with and its length, or `None` if it starts with something unknown.
fn next_token(text: &str) -> Option<(Token<'_>, usize)> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let run = |from: usize, is_in: &dyn Fn(char) -> bool| {
        text[from..]
            .find(|c| !is_in(c))
            .map_or(text.len(), |end| from + end)
    };
    if let Some((inner, _)) = text
        .strip_prefix(":not(")
        .and_then(|rest| rest.split_once(')'))
    {
        return Some((Token::Not(inner), ":not()".len() + inner.len()));
    }
    if text.starts_with('>') {
        return Some((Token::Child, 1));
    }
    if text.starts_with(char::is_whitespace) {
        return Some((Token::Space, run(0, &char::is_whitespace)));
    }
    let mut end = match text.strip_prefix(['.', '#']) {
        Some(_) => run(1, &is_name),
        None => run(0, &|c| is_name(c) || c == '*'),
    };
    if end <= usize::from(text.starts_with(['.', '#'])) {
        return None;
    }
    while text[end..].starts_with(':') && !text[end..].starts_with(":not(") {
        let state = run(end + 1, &is_name);
        if state == end + 1 {
            break;
        }
        end = state;
    }
    Some((Token::Simple(&text[..end]), end))
}

impl HierarchicalStyleMatcher {
    /// `parse`. `None`, where Java throws, for nothing at all, for a selector that starts or ends
    /// with `>`, and for two of them in a row.
    pub fn parse(text: &str) -> Option<Self> {
        let mut groups = Vec::new();
        let mut current = Vec::new();
        // Never cleared again: see the module documentation.
        let mut is_child_combinator = false;
        let mut expects_selector = true;
        let mut rest = text.trim();
        while !rest.is_empty() {
            let Some((token, length)) = next_token(rest) else {
                let mut skipped = rest.chars();
                skipped.next();
                rest = skipped.as_str();
                continue;
            };
            rest = &rest[length..];
            match token {
                Token::Not(inner) => {
                    let kind = SelectorType::Not(Self::parse(inner)?);
                    current.push(StyleSelector {
                        kind,
                        scope: SelectorScope::All,
                    });
                    expects_selector = false;
                }
                Token::Simple(selector) => {
                    Self::parse_simple(selector, &mut current);
                    expects_selector = false;
                }
                Token::Child | Token::Space => {
                    if !current.is_empty() {
                        let matcher = StyleMatcher(std::mem::take(&mut current));
                        groups.push(SelectorGroup {
                            matcher,
                            is_child_combinator,
                        });
                    }
                    if matches!(token, Token::Child) {
                        if expects_selector {
                            return None;
                        }
                        is_child_combinator = true;
                        expects_selector = true;
                    }
                }
            }
        }
        if current.is_empty() {
            return None;
        }
        groups.push(SelectorGroup {
            matcher: StyleMatcher(current),
            is_child_combinator,
        });
        Some(Self { groups })
    }

    /// `parseSelectorWithPseudo` — `button:host:hover` is `button:host` and `.__hovered__`.
    fn parse_simple(text: &str, out: &mut Vec<StyleSelector>) {
        let mut parts = text.split(':');
        let base = parts.next().unwrap_or_default();
        let mut scope = SelectorScope::All;
        let mut states = Vec::new();
        for part in parts {
            match part {
                "host" => scope = SelectorScope::Host,
                "internal" => scope = SelectorScope::Internal,
                // The name CSS has for it.
                "hover" => states.push("hovered"),
                state => states.push(state),
            }
        }
        out.push(StyleSelector::new(base, scope));
        out.extend(states.into_iter().map(|state| StyleSelector {
            kind: SelectorType::Class(format!("__{state}__")),
            scope: SelectorScope::All,
        }));
    }

    /// `getSelectorGroups`, from the outermost ancestor to the element itself.
    pub fn groups(&self) -> &[SelectorGroup] {
        &self.groups
    }

    /// `matches`.
    pub fn matches<E: StyleElement>(&self, element: &E) -> bool {
        Self::matches_groups(&self.groups, element)
    }

    /// `matchesRecursively`.
    fn matches_groups<E: StyleElement>(groups: &[SelectorGroup], element: &E) -> bool {
        let Some((group, outer)) = groups.split_last() else {
            return true;
        };
        if !group.matcher.matches(element) {
            return false;
        }
        if outer.is_empty() {
            return true;
        }
        let mut ancestors = successors(element.parent(), E::parent);
        if group.is_child_combinator {
            ancestors
                .next()
                .is_some_and(|parent| Self::matches_groups(outer, &parent))
        } else {
            ancestors.any(|ancestor| Self::matches_groups(outer, &ancestor))
        }
    }

    /// `getSpecificity`.
    pub fn specificity(&self) -> i32 {
        self.groups.iter().map(|group| group.matcher.weight()).sum()
    }
}

impl Display for HierarchicalStyleMatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, group) in self.groups.iter().enumerate() {
            f.write_str(match (at, group.is_child_combinator) {
                (0, _) => "",
                (_, true) => " > ",
                (_, false) => " ",
            })?;
            group.matcher.fmt(f)?;
        }
        Ok(())
    }
}

// ---- stylesheets ----

/// `StyleOrigin` — the layer of the cascade a value is on. The later ones win, whatever the
/// specificity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StyleOrigin {
    /// `DEFAULT` — what the component sets itself.
    Default,
    /// `STYLESHEET` — rules of `.lss` files.
    Stylesheet,
    /// `USER` — rules of the user's own preferences, such as an editor's font. Unlike in CSS these are
    /// above the theme.
    User,
    /// `INLINE` — values set from code.
    Inline,
    /// `ANIMATION` — values of a running [`StyleAnimation`](super::animation::StyleAnimation).
    Animation,
    /// `IMPORTANT`.
    Important,
}

/// `StyleValue<T>` in a rule — one `name: value` of a stylesheet. Equal when the text is.
#[derive(Clone, Debug)]
pub struct Declaration {
    /// What is set.
    pub property: PropertyId,
    /// `rawValue` — as written.
    pub raw: String,
    /// `compute()`. `None` when it is malformed.
    pub value: Option<StyleValue>,
}

impl PartialEq for Declaration {
    fn eq(&self, other: &Self) -> bool {
        self.property == other.property && self.raw == other.raw
    }
}

/// `StyleRule` — a selector and what it sets. Equal to another whatever their source orders.
#[derive(Clone, Debug)]
pub struct StyleRule {
    /// `matcher`.
    pub matcher: HierarchicalStyleMatcher,
    /// `properties`, each once.
    pub declarations: Rc<Vec<Declaration>>,
    /// `sourceOrder` — counts up over all rules of all sheets, so that the later wins a tie.
    pub source_order: u32,
}

impl StyleRule {
    /// `new StyleRule(matcher, properties)`.
    pub fn new(matcher: HierarchicalStyleMatcher, declarations: Rc<Vec<Declaration>>) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        Self {
            matcher,
            declarations,
            source_order: NEXT.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// `getProperty`.
    pub fn declaration(&self, property: PropertyId) -> Option<&Declaration> {
        self.declarations
            .iter()
            .find(|declaration| declaration.property == property)
    }
}

impl PartialEq for StyleRule {
    fn eq(&self, other: &Self) -> bool {
        self.matcher == other.matcher && self.declarations == other.declarations
    }
}

/// What a stylesheet says that could not be used, which Java logs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LssWarning {
    /// "Invalid selector". The rule is left out.
    Selector(String),
    /// "Unknown style property". The declaration is left out.
    Property(String),
    /// "Failed to parse style value". The declaration stays, without a value.
    Value {
        /// The property it is for.
        property: String,
        /// The text.
        raw: String,
    },
}

struct SheetState {
    name: RefCell<String>,
    raw: Option<String>,
    origin: StyleOrigin,
    rules: RefCell<Vec<Rc<StyleRule>>>,
    warnings: RefCell<Vec<LssWarning>>,
}

/// `Stylesheet` — a list of rules. A clone is the same sheet, and equality is being the same one, so
/// a sheet reloaded in place is reloaded for everyone who has it.
#[derive(Clone)]
pub struct Stylesheet(Rc<SheetState>);

impl PartialEq for Stylesheet {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for Stylesheet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Stylesheet({}, {} rules)",
            self.name(),
            self.0.rules.borrow().len()
        )
    }
}

impl Default for Stylesheet {
    /// `Stylesheet.EMPTY`, or rather a new one, which may be added to.
    fn default() -> Self {
        Self::build(StyleOrigin::Stylesheet, None, Vec::new(), Vec::new())
    }
}

impl Stylesheet {
    fn build(
        origin: StyleOrigin,
        raw: Option<String>,
        rules: Vec<Rc<StyleRule>>,
        warnings: Vec<LssWarning>,
    ) -> Self {
        let name = RefCell::new("unknown".to_owned());
        Self(Rc::new(SheetState {
            name,
            raw,
            origin,
            rules: RefCell::new(rules),
            warnings: RefCell::new(warnings),
        }))
    }

    /// `new Stylesheet(rules, origin)`. `None`, where Java throws, for an origin that is neither
    /// [`StyleOrigin::Stylesheet`] nor [`StyleOrigin::User`].
    pub fn new(rules: Vec<Rc<StyleRule>>, origin: StyleOrigin) -> Option<Self> {
        let is_for_sheets = matches!(origin, StyleOrigin::Stylesheet | StyleOrigin::User);
        is_for_sheets.then(|| Self::build(origin, None, rules, Vec::new()))
    }

    /// `parse`. There is always a sheet: what is wrong in it is in its [`warnings`](Self::warnings).
    pub fn parse(registry: &PropertyRegistry, raw: &str) -> Self {
        let (mut rules, mut warnings) = (Vec::new(), Vec::new());
        let text = strip_comments(raw);
        let mut rest = text.as_str();
        while let Some((selectors, after)) = rest.split_once('{') {
            if selectors.is_empty() {
                rest = after;
                continue;
            }
            let Some((block, after)) = after.split_once('}') else {
                break;
            };
            rest = after;
            let declarations = Rc::new(parse_declarations(registry, block, &mut warnings));
            for selector in selectors.split(',').map(str::trim) {
                match HierarchicalStyleMatcher::parse(selector) {
                    Some(matcher) => {
                        let rule = StyleRule::new(matcher, Rc::clone(&declarations));
                        rules.push(Rc::new(rule));
                    }
                    None => warnings.push(LssWarning::Selector(selector.to_owned())),
                }
            }
        }
        Self::build(
            StyleOrigin::Stylesheet,
            Some(raw.trim().to_owned()),
            rules,
            warnings,
        )
    }

    /// `getName`.
    pub fn name(&self) -> String {
        self.0.name.borrow().clone()
    }

    /// `setName`.
    pub fn set_name(&self, name: impl Into<String>) {
        self.0.name.replace(name.into());
    }

    /// `getRawLss`, for a sheet that was parsed. A reload gives a sheet other rules and leaves this, as
    /// it does in Java.
    pub fn raw_lss(&self) -> Option<&str> {
        self.0.raw.as_deref()
    }

    /// `getOrigin` — the layer its rules are applied at.
    pub fn origin(&self) -> StyleOrigin {
        self.0.origin
    }

    /// What of its text, and of the sheets merged into it, could not be used.
    pub fn warnings(&self) -> Vec<LssWarning> {
        self.0.warnings.borrow().clone()
    }

    /// `rules`.
    pub fn rules(&self) -> Vec<Rc<StyleRule>> {
        self.0.rules.borrow().clone()
    }

    /// `addRule`.
    pub fn add_rule(&self, rule: Rc<StyleRule>) {
        self.0.rules.borrow_mut().push(rule);
    }

    /// `removeRule` — the first equal one. False when there is none.
    pub fn remove_rule(&self, rule: &StyleRule) -> bool {
        let mut rules = self.0.rules.borrow_mut();
        let at = rules.iter().position(|other| **other == *rule);
        at.map(|at| rules.remove(at)).is_some()
    }

    /// `clear`.
    pub fn clear(&self) {
        self.0.rules.borrow_mut().clear();
        self.0.warnings.borrow_mut().clear();
    }

    /// `merge` — adds the rules of `other` after its own.
    pub fn merge(&self, other: &Stylesheet) {
        let (rules, warnings) = (other.rules(), other.warnings());
        self.0.rules.borrow_mut().extend(rules);
        self.0.warnings.borrow_mut().extend(warnings);
    }

    /// `calculateValues` — the rules that match `element`, each once however often it is there.
    pub fn matching<E: StyleElement>(&self, element: &E) -> Vec<Rc<StyleRule>> {
        let mut found: Vec<Rc<StyleRule>> = Vec::new();
        for rule in self.rules() {
            if rule.matcher.matches(element) && !found.contains(&rule) {
                found.push(rule);
            }
        }
        found
    }
}

/// `parseStyleValues` — the declarations of one block. The last of two for the same property counts.
pub fn parse_declarations(
    registry: &PropertyRegistry,
    block: &str,
    warnings: &mut Vec<LssWarning>,
) -> Vec<Declaration> {
    let mut found: BTreeMap<PropertyId, Declaration> = BTreeMap::new();
    for (name, raw) in block.split(';').filter_map(split_declaration) {
        let Some(id) = registry.by_name(name) else {
            warnings.push(LssWarning::Property(name.to_owned()));
            continue;
        };
        let value = registry.get(id).and_then(|property| property.parse(raw));
        if value.is_none() {
            warnings.push(LssWarning::Value {
                property: name.to_owned(),
                raw: raw.to_owned(),
            });
        }
        found.insert(
            id,
            Declaration {
                property: id,
                raw: raw.to_owned(),
                value,
            },
        );
    }
    found.into_values().collect()
}

/// `Stylesheet.DECL` — the first word before a colon that has something after it, if only a space, and
/// all of that.
fn split_declaration(text: &str) -> Option<(&str, &str)> {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    text.match_indices(':').find_map(|(at, _)| {
        let name = text[..at].trim_end().rsplit(|c| !is_word(c)).next()?;
        let raw = &text[at + 1..];
        (!name.is_empty() && !raw.is_empty()).then_some((name, raw.trim()))
    })
}

fn strip_comments(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('/') {
        let (before, comment) = rest.split_at(at);
        kept.push_str(before);
        let block = comment
            .strip_prefix("/*")
            .and_then(|inner| inner.find("*/"));
        rest = if comment.starts_with("//") {
            &comment[comment.find('\n').unwrap_or(comment.len())..]
        } else if let Some(length) = block {
            &comment[length + "/**/".len()..]
        } else {
            // One never closed costs the rule it is in, and not the rest of the sheet.
            kept.push('/');
            &comment[1..]
        };
    }
    kept + rest
}

/// `StylesheetManager` — the sheets of the game's resources and those that code ships.
///
/// Locations are `namespace:path`. One that ends in `.lss` is that file. One that does not is every
/// file of that path merged, whatever its namespace: `ldlib2:lss/mc` has `moda:lss/mc.lss` in it.
#[derive(Default)]
pub struct StylesheetManager {
    builtin: BTreeMap<String, Stylesheet>,
    pack: BTreeMap<String, Stylesheet>,
    merged: BTreeMap<String, Stylesheet>,
    /// `activeEngines`, by the flag each checks before it calculates.
    engines: Vec<Weak<Cell<bool>>>,
}

impl StylesheetManager {
    /// The names behind `GDP`, `GDP_MERGED` and the other constants: see [`Self::theme`].
    ///
    /// The last six are one design in six palettes, four dark (`dusk` blue-grey, `carbon` graphite,
    /// `mint` green, `plum` violet) and two light (`paper` cool, `latte` warm). They share every
    /// selector, so a component styled in one is styled in all of them.
    pub const THEMES: [&str; 10] = [
        "gdp", "ore", "mc", "modern", "dusk", "carbon", "mint", "plum", "paper", "latte",
    ];

    /// `GDP_MERGED` and its likes, `ldlib2:lss/gdp`. With `.lss` after it, `GDP`.
    pub fn theme(name: &str) -> String {
        format!("ldlib2:lss/{name}")
    }

    /// `registerBuiltinStylesheet` — a sheet shipped by code, which one in a pack at the same location
    /// replaces, and which comes first when merged.
    pub fn register_builtin(&mut self, location: impl Into<String>, sheet: Stylesheet) {
        self.builtin.insert(location.into(), sheet);
        self.rebuild_merged();
    }

    /// `unregisterBuiltinStylesheet`. False when there was none.
    pub fn unregister_builtin(&mut self, location: &str) -> bool {
        let was_there = self.builtin.remove(location).is_some();
        self.rebuild_merged();
        was_there
    }

    /// `getAllBuiltinStylesheets`.
    pub fn builtins(&self) -> impl Iterator<Item = &str> {
        self.builtin.keys().map(String::as_str)
    }

    /// `getAllPackStylesheets`.
    pub fn packs(&self) -> impl Iterator<Item = &str> {
        self.pack.keys().map(String::as_str)
    }

    /// `getStylesheet`. `getStylesheetSafe` is this and `unwrap_or_default`.
    pub fn get(&self, location: &str) -> Option<Stylesheet> {
        if !location.ends_with(".lss") {
            return self.merged(&format!("{}.lss", path_of(location)));
        }
        self.pack
            .get(location)
            .or_else(|| self.builtin.get(location))
            .cloned()
    }

    /// `getMergedStylesheets` — by path alone, `lss/mc.lss`.
    pub fn merged(&self, path: &str) -> Option<Stylesheet> {
        self.merged.get(path).cloned()
    }

    /// `registerEngine` — so that [`Self::reload`] reaches it. An engine that is gone is forgotten.
    pub fn register_engine<E: StyleElement>(&mut self, engine: &StyleEngine<E>) {
        self.unregister_engine(engine);
        self.engines.push(Rc::downgrade(&engine.0.is_reload_due));
    }

    /// `unregisterEngine`.
    pub fn unregister_engine<E: StyleElement>(&mut self, engine: &StyleEngine<E>) {
        let flag = Rc::as_ptr(&engine.0.is_reload_due);
        self.engines
            .retain(|other| other.strong_count() > 0 && other.as_ptr() != flag);
    }

    /// `onResourceManagerReload` — takes the `.lss` files there now are, as location and text. A sheet
    /// that was there before keeps its identity and gets the new rules and
    /// [`warnings`](Stylesheet::warnings). One whose file is gone is forgotten here, and stays as it was
    /// for whoever has it.
    pub fn reload(
        &mut self,
        registry: &PropertyRegistry,
        files: impl IntoIterator<Item = (String, String)>,
    ) {
        let files = files.into_iter().filter(|(location, _)| {
            let path = path_of(location);
            path.starts_with("lss/") && path.ends_with(".lss")
        });
        let fresh = files.map(|(location, text)| {
            let sheet = Stylesheet::parse(registry, &text);
            sheet.set_name(path_of(&location));
            (location, sheet)
        });
        replace_in_place(&mut self.pack, fresh.collect());
        self.rebuild_merged();
        self.engines
            .retain(|engine| engine.upgrade().inspect(|flag| flag.set(true)).is_some());
    }

    /// `rebuildMergedStylesheets`.
    fn rebuild_merged(&mut self) {
        let mut fresh: BTreeMap<String, Stylesheet> = BTreeMap::new();
        for (location, sheet) in self.builtin.iter().chain(&self.pack) {
            let path = path_of(location);
            let merged = fresh.entry(path.to_owned()).or_default();
            merged.set_name(path);
            merged.merge(sheet);
        }
        replace_in_place(&mut self.merged, fresh);
    }
}

fn path_of(location: &str) -> &str {
    location.split_once(':').map_or(location, |(_, path)| path)
}

/// Makes `sheets` have the keys and rules of `fresh`, keeping the sheets it already has.
fn replace_in_place(
    sheets: &mut BTreeMap<String, Stylesheet>,
    fresh: BTreeMap<String, Stylesheet>,
) {
    sheets.retain(|key, _| fresh.contains_key(key));
    for (key, sheet) in fresh {
        match sheets.get(&key) {
            Some(existing) => {
                existing.clear();
                existing.merge(&sheet);
            }
            None => {
                sheets.insert(key, sheet);
            }
        }
    }
}

// ---- the cascade ----

/// `StyleSlot<T>` — one candidate for the value of a property.
#[derive(Clone, Debug, PartialEq)]
pub struct StyleSlot {
    /// Its layer.
    pub origin: StyleOrigin,
    /// The specificity of its rule, and 0 for a value set from code.
    pub specificity: i32,
    /// The place of its rule.
    pub source_order: u32,
    /// `None` for one that did not parse.
    pub value: Option<StyleValue>,
}

impl StyleSlot {
    /// What `Style.set` puts in a bag.
    pub fn new(origin: StyleOrigin, value: impl Into<StyleValue>) -> Self {
        Self {
            origin,
            specificity: 0,
            source_order: 0,
            value: Some(value.into()),
        }
    }

    /// What `compareTo` compares, in order. Equal ones replace each other, as `typeEquals` has it.
    pub fn precedence(&self) -> (StyleOrigin, i32, u32) {
        (self.origin, self.specificity, self.source_order)
    }
}

/// What a [`StyleBag`] has to tell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StyleChange<'a> {
    /// `UIElement.onStyleChanged` — there are other candidates, to be computed next time.
    Candidates,
    /// `StyleChangeListener.onComputedChange` — a property has another value.
    Computed {
        /// Which one.
        property: PropertyId,
        /// What it had. `None` when nothing set it.
        old: Option<&'a StyleValue>,
        /// What it has now.
        new: Option<&'a StyleValue>,
    },
}

/// `StyleChangeListener<T>` — called after every change of the bag it is on. It may change the bag
/// again. The element is not an argument, and should be captured weakly, for it owns the bag. So does
/// the [`StyleEngine`] while the element is registered: a listener that holds on to one keeps both until
/// the element is unregistered.
pub type StyleChangeListener = Rc<dyn Fn(StyleChange<'_>)>;

/// What an attached bag gets from its engine.
struct Host {
    queue: Weak<RefCell<Vec<StyleBag>>>,
    animations: AnimationEngine,
}

struct BagState {
    registry: Rc<PropertyRegistry>,
    /// What animations of this bag name as their owner. The bag itself would be a cycle.
    identity: Rc<()>,
    candidates: RefCell<BTreeMap<PropertyId, Vec<StyleSlot>>>,
    /// By [`PropertyId::index`], for every element reads several of these on every frame.
    computed: RefCell<Vec<Option<StyleSlot>>>,
    /// `dirtyProps`.
    stale: RefCell<BTreeSet<PropertyId>>,
    is_dirty: Cell<bool>,
    /// `lastStyleEpoch > -1`. The first values are not transitioned to.
    was_computed: Cell<bool>,
    /// `inlineSourceOrder`.
    default_order: Cell<u32>,
    transitions: RefCell<BTreeMap<PropertyId, TransitionAnimation>>,
    listeners: RefCell<Vec<StyleChangeListener>>,
    host: RefCell<Option<Host>>,
}

/// `StyleBag` — every candidate for every property of one element, and the values that won.
///
/// A clone is the same bag. Nothing in it is borrowed while a listener runs.
#[derive(Clone)]
pub struct StyleBag(Rc<BagState>);

/// A [`StyleBag`] that may be gone.
pub(super) struct WeakStyleBag(Weak<BagState>);

impl WeakStyleBag {
    pub(super) fn upgrade(&self) -> Option<StyleBag> {
        self.0.upgrade().map(StyleBag)
    }
}

impl PartialEq for StyleBag {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl StyleBag {
    /// `new StyleBag(element)`.
    pub fn new(registry: &Rc<PropertyRegistry>) -> Self {
        Self(Rc::new(BagState {
            registry: Rc::clone(registry),
            identity: Rc::default(),
            candidates: RefCell::default(),
            computed: RefCell::default(),
            stale: RefCell::default(),
            is_dirty: Cell::new(true),
            was_computed: Cell::new(false),
            default_order: Cell::new(0),
            transitions: RefCell::default(),
            listeners: RefCell::default(),
            host: RefCell::default(),
        }))
    }

    pub(super) fn downgrade(&self) -> WeakStyleBag {
        WeakStyleBag(Rc::downgrade(&self.0))
    }

    /// The properties this can hold.
    pub fn registry(&self) -> &Rc<PropertyRegistry> {
        &self.0.registry
    }

    /// `property.addListener`, for this element and every property.
    pub fn add_listener(&self, listener: impl Fn(StyleChange<'_>) + 'static) {
        self.0.listeners.borrow_mut().push(Rc::new(listener));
    }

    fn notify(&self, change: StyleChange<'_>) {
        let listeners = self.0.listeners.borrow().clone();
        listeners.iter().for_each(|listener| listener(change));
    }

    /// `owner()` of the animations on this bag, for [`Self::owns`] to recognise.
    pub(super) fn owner(&self) -> Rc<dyn Any> {
        self.0.identity.clone()
    }

    /// Whether an animation is one of this bag's, for [`AnimationEngine::hand_over`].
    pub fn owns(&self, owner: &Rc<dyn Any>) -> bool {
        std::ptr::addr_eq(Rc::as_ptr(owner), Rc::as_ptr(&self.0.identity))
    }

    // ---- candidates ----

    /// Runs `edit` over the candidates of one property. It says whether it changed any.
    fn edit(&self, id: PropertyId, edit: impl FnOnce(&mut Vec<StyleSlot>) -> bool) -> bool {
        let mut candidates = self.0.candidates.borrow_mut();
        let slots = candidates.entry(id).or_default();
        let has_changed = edit(slots);
        if slots.is_empty() {
            candidates.remove(&id);
        }
        if has_changed {
            self.0.stale.borrow_mut().insert(id);
        }
        has_changed
    }

    /// `markDirty` and `element.onStyleChanged()`.
    fn announce(&self) {
        if !self.0.is_dirty.replace(true) {
            let queue = self
                .0
                .host
                .borrow()
                .as_ref()
                .and_then(|host| host.queue.upgrade());
            if let Some(queue) = queue {
                queue.borrow_mut().push(self.clone());
            }
        }
        self.notify(StyleChange::Candidates);
    }

    fn insert(slots: &mut Vec<StyleSlot>, slot: StyleSlot) -> bool {
        match slots
            .iter_mut()
            .find(|other| other.precedence() == slot.precedence())
        {
            Some(existing) if *existing == slot => return false,
            Some(existing) => *existing = slot,
            None => slots.push(slot),
        }
        true
    }

    /// `replaceOrPutCandidate`. False when the value is of the wrong kind for the property.
    pub fn put(&self, id: PropertyId, slot: StyleSlot) -> bool {
        let Some(property) = self.0.registry.get(id) else {
            return false;
        };
        if slot
            .value
            .as_ref()
            .is_some_and(|value| !property.kind().accepts(value))
        {
            return false;
        }
        if self.edit(id, |slots| Self::insert(slots, slot)) {
            self.announce();
        }
        true
    }

    /// `putCandidates` — everything a rule declares, at the layer of its sheet.
    pub fn put_rule(&self, rule: &StyleRule, origin: StyleOrigin) {
        if self.insert_rule(rule, origin) {
            self.announce();
        }
    }

    fn insert_rule(&self, rule: &StyleRule, origin: StyleOrigin) -> bool {
        let mut has_changed = false;
        for declaration in rule.declarations.iter() {
            let slot = StyleSlot {
                origin,
                specificity: rule.matcher.specificity(),
                source_order: rule.source_order,
                value: declaration.value.clone(),
            };
            has_changed |= self.edit(declaration.property, |slots| Self::insert(slots, slot));
        }
        has_changed
    }

    /// Takes the candidates of one property that `matches` away, without telling anyone.
    fn discard(&self, id: PropertyId, matches: &dyn Fn(&StyleSlot) -> bool) -> bool {
        // Asked with nothing borrowed, for it may look at the bag itself.
        let slots = self.candidates(id);
        let gone = slots.iter().filter(|slot| matches(slot));
        let gone: Vec<_> = gone.map(StyleSlot::precedence).collect();
        !gone.is_empty()
            && self.edit(id, |slots| {
                slots.retain(|slot| !gone.contains(&slot.precedence()));
                true
            })
    }

    fn discard_all(&self, matches: &dyn Fn(&StyleSlot) -> bool) -> bool {
        let ids: Vec<_> = self.0.candidates.borrow().keys().copied().collect();
        let mut has_changed = false;
        for id in ids {
            has_changed |= self.discard(id, matches);
        }
        has_changed
    }

    /// `removeCandidates(property, predicate)`. False when none matched.
    pub fn remove(&self, id: PropertyId, matches: impl Fn(&StyleSlot) -> bool) -> bool {
        let has_changed = self.discard(id, &matches);
        if has_changed {
            self.announce();
        }
        has_changed
    }

    /// `removeCandidates(predicate)`, of every property. `clearCandidates` is this with `|_| true`.
    pub fn remove_all(&self, matches: impl Fn(&StyleSlot) -> bool) -> bool {
        let has_changed = self.discard_all(&matches);
        if has_changed {
            self.announce();
        }
        has_changed
    }

    /// `removeStyleRules` and then `addStyleRules`. In one, so that a listener that restyles the element
    /// finds the new rules in place, and does not have them put over its own.
    fn swap_rules(&self, old: &AppliedRules, new: &AppliedRules) {
        let mut has_changed = self.discard_all(&|slot| {
            old.iter().any(|(sheet, rules)| {
                let is_from = |rule: &Rc<StyleRule>| rule.source_order == slot.source_order;
                sheet.origin() == slot.origin && rules.iter().any(is_from)
            })
        });
        for (sheet, rules) in new {
            for rule in rules {
                has_changed |= self.insert_rule(rule, sheet.origin());
            }
        }
        if has_changed {
            self.announce();
        }
    }

    /// `moveInlineAsDefault` — makes what was set from code so far the component's own defaults, above
    /// the ones it had.
    pub fn move_inline_as_default(&self) {
        let source_order = self.0.default_order.get() + 1;
        self.0.default_order.set(source_order);
        let ids: Vec<_> = self.0.candidates.borrow().keys().copied().collect();
        let mut has_changed = false;
        for id in ids {
            has_changed |= self.edit(id, |slots| {
                let is_inline = |slot: &&StyleSlot| slot.origin == StyleOrigin::Inline;
                let Some(inline) = best(slots.iter().filter(is_inline)).cloned() else {
                    return false;
                };
                slots.retain(|slot| slot.origin != StyleOrigin::Inline);
                let origin = StyleOrigin::Default;
                slots.push(StyleSlot {
                    origin,
                    specificity: 0,
                    source_order,
                    ..inline
                });
                true
            });
        }
        if has_changed {
            self.announce();
        }
    }

    /// `candidates.get(property)`.
    pub fn candidates(&self, id: PropertyId) -> Vec<StyleSlot> {
        self.0
            .candidates
            .borrow()
            .get(&id)
            .cloned()
            .unwrap_or_default()
    }

    /// `computeCandidateSlot` — the candidate that wins as of now.
    pub fn winner(&self, id: PropertyId) -> Option<StyleSlot> {
        best(self.0.candidates.borrow().get(&id)?).cloned()
    }

    // ---- values ----

    /// `getComputed` — the value the engine arrived at last, or is on its way from while a transition
    /// runs. `None` when nothing sets the property.
    pub fn computed(&self, id: PropertyId) -> Option<StyleValue> {
        if let Some(running) = self.0.transitions.borrow().get(&id) {
            return Some(running.current().clone());
        }
        self.0
            .computed
            .borrow()
            .get(id.index())?
            .as_ref()?
            .value
            .clone()
    }

    /// `Style.getValueSave` — [`Self::computed`], or else the initial value. `None` only for an id of
    /// some other registry.
    pub fn get(&self, id: PropertyId) -> Option<StyleValue> {
        self.computed(id)
            .or_else(|| Some(self.0.registry.get(id)?.initial().clone()))
    }

    /// `Style.getValueImmediate` — what [`Self::get`] will be once the engine has run.
    pub fn get_immediate(&self, id: PropertyId) -> Option<StyleValue> {
        self.winner(id)
            .and_then(|slot| slot.value)
            .or_else(|| self.get(id))
    }

    /// `isDirty` — whether there is something to compute.
    pub fn is_dirty(&self) -> bool {
        self.0.is_dirty.get()
    }

    /// Whether a transition is under way for `id`.
    pub fn is_transitioning(&self, id: PropertyId) -> bool {
        self.0.transitions.borrow().contains_key(&id)
    }

    fn set_computed(&self, id: PropertyId, slot: Option<StyleSlot>) -> Option<StyleSlot> {
        let mut computed = self.0.computed.borrow_mut();
        if computed.len() <= id.index() {
            computed.resize(id.index() + 1, None);
        }
        std::mem::replace(&mut computed[id.index()], slot)
    }

    /// `compute` — settles every property whose candidates changed, and starts transitions.
    pub(super) fn compute(&self) {
        if !self.is_dirty() {
            return;
        }
        let changed = self.0.stale.take().into_iter().map(|id| {
            let new = self.winner(id);
            (id, self.set_computed(id, new.clone()), new)
        });
        let changed: Vec<_> = changed.collect();
        self.0.is_dirty.set(false);
        let may_transition = self.0.was_computed.replace(true);
        let transition = match self.get(PropertyRegistry::TRANSITION) {
            Some(StyleValue::Transition(transition)) => transition,
            _ => Transition::default(),
        };

        for (id, old_slot, new_slot) in changed {
            let Some(property) = self.0.registry.get(id) else {
                continue;
            };
            let old = old_slot.as_ref().and_then(|slot| slot.value.as_ref());
            let new = new_slot.as_ref().and_then(|slot| slot.value.as_ref());
            if old == new {
                continue;
            }
            // From wherever it is, if it was still moving.
            let running = self.0.transitions.borrow_mut().remove(&id);
            let running = running.map(TransitionAnimation::stop);
            let old = running.as_ref().or(old);

            let timing = transition.get(property.name()).filter(|_| {
                may_transition
                    && triggers_transition(property, old_slot.as_ref(), new_slot.as_ref())
            });
            let animations = self
                .0
                .host
                .borrow()
                .as_ref()
                .map(|host| host.animations.clone());
            let (Some(timing), Some(animations)) = (timing, animations) else {
                self.notify(StyleChange::Computed {
                    property: id,
                    old,
                    new,
                });
                continue;
            };
            let from = old.unwrap_or(property.initial()).clone();
            let to = new.unwrap_or(property.initial()).clone();
            let started = TransitionAnimation::play(self, &animations, id, timing, from, to);
            self.0.transitions.borrow_mut().insert(id, started);
        }
    }

    // ---- animations ----

    /// `onTransitionUpdate`.
    pub(super) fn on_transition_update(&self, id: PropertyId, value: StyleValue) {
        let mut transitions = self.0.transitions.borrow_mut();
        let Some(running) = transitions.get_mut(&id) else {
            return;
        };
        let old = running.advance(value.clone());
        drop(transitions);
        if old != value {
            self.notify(StyleChange::Computed {
                property: id,
                old: Some(&old),
                new: Some(&value),
            });
        }
    }

    /// `onTransitionFinished`.
    pub(super) fn on_transition_finished(&self, id: PropertyId) {
        self.0.transitions.borrow_mut().remove(&id);
    }

    /// `onAnimationUpdate` — a frame of a [`StyleAnimation`](super::animation::StyleAnimation), which
    /// takes effect at once and not when the engine next computes.
    pub(super) fn on_animation_update(
        &self,
        origin: StyleOrigin,
        id: PropertyId,
        value: StyleValue,
    ) {
        let slot = StyleSlot {
            specificity: ANIMATION_SPECIFICITY,
            ..StyleSlot::new(origin, value)
        };
        let is_new = {
            let mut candidates = self.0.candidates.borrow_mut();
            Self::insert(candidates.entry(id).or_default(), slot)
        };
        if !is_new {
            return;
        }
        let new = self.winner(id);
        let old = self
            .set_computed(id, new.clone())
            .and_then(|slot| slot.value);
        let new = new.and_then(|slot| slot.value);
        if old != new {
            let (old, new) = (old.as_ref(), new.as_ref());
            self.notify(StyleChange::Computed {
                property: id,
                old,
                new,
            });
        }
    }

    /// `replaceAnimationFinal` — takes the last frame's slot away and leaves `slot` for good.
    pub(super) fn on_animation_finished(
        &self,
        origin: StyleOrigin,
        id: PropertyId,
        slot: StyleSlot,
    ) {
        self.edit(id, |slots| {
            slots.retain(|slot| slot.precedence() != (origin, ANIMATION_SPECIFICITY, 0));
            Self::insert(slots, slot);
            true
        });
        self.announce();
    }
}

/// The slot that takes precedence.
fn best<'a>(slots: impl IntoIterator<Item = &'a StyleSlot>) -> Option<&'a StyleSlot> {
    slots.into_iter().max_by_key(|slot| slot.precedence())
}

// ---- the engine ----

/// Which rules of which sheets an element has, `elementStyleRules`.
type AppliedRules = Vec<(Stylesheet, Vec<Rc<StyleRule>>)>;

struct EngineState<E> {
    animations: AnimationEngine,
    global_sheets: RefCell<Vec<Stylesheet>>,
    elements: RefCell<HashMap<E, AppliedRules>>,
    /// `dirtyElements` — to be matched again.
    dirty_elements: RefCell<HashSet<E>>,
    /// Bags to be computed again.
    queue: Rc<RefCell<Vec<StyleBag>>>,
    /// Set by a [`StylesheetManager`] this is registered with.
    is_reload_due: Rc<Cell<bool>>,
}

/// `StyleEngine` — keeps the bags of a UI's elements up to date with its sheets.
///
/// A clone is another handle on the same engine. Nothing in it is borrowed while a listener runs, so
/// one may add a class or a sheet.
pub struct StyleEngine<E: StyleElement>(Rc<EngineState<E>>);

impl<E: StyleElement> Clone for StyleEngine<E> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<E: StyleElement> StyleEngine<E> {
    /// `new StyleEngine(modularUI)`. Transitions play on `animations`, the UI's engine. To follow
    /// reloads, see [`StylesheetManager::register_engine`].
    pub fn new(animations: AnimationEngine) -> Self {
        Self(Rc::new(EngineState {
            animations,
            global_sheets: RefCell::default(),
            elements: RefCell::default(),
            dirty_elements: RefCell::default(),
            queue: Rc::default(),
            is_reload_due: Rc::default(),
        }))
    }

    /// `globalSheets`.
    pub fn stylesheets(&self) -> Vec<Stylesheet> {
        self.0.global_sheets.borrow().clone()
    }

    /// `addStylesheet`, unless it is there.
    pub fn add_stylesheet(&self, sheet: Stylesheet) {
        if self.0.global_sheets.borrow().contains(&sheet) {
            return;
        }
        self.0.global_sheets.borrow_mut().push(sheet);
        self.refresh_all();
    }

    /// `removeStylesheet`. False when it was not there.
    pub fn remove_stylesheet(&self, sheet: &Stylesheet) -> bool {
        let mut sheets = self.0.global_sheets.borrow_mut();
        let Some(at) = sheets.iter().position(|other| other == sheet) else {
            return false;
        };
        sheets.remove(at);
        drop(sheets);
        self.refresh_all();
        true
    }

    /// `clearAllStylesheets`.
    pub fn clear_stylesheets(&self) {
        self.0.global_sheets.borrow_mut().clear();
        self.refresh_all();
    }

    /// `onElementRegister` — call it when an element enters the UI, after its parent.
    pub fn on_element_register(&self, element: &E) {
        let bag = element.style_bag();
        bag.0.host.replace(Some(Host {
            queue: Rc::downgrade(&self.0.queue),
            animations: self.0.animations.clone(),
        }));
        self.0.queue.borrow_mut().push(bag);
        self.0
            .elements
            .borrow_mut()
            .entry(element.clone())
            .or_default();
        self.refresh(element);
    }

    /// `onElementUnregister`. The element keeps what was set from code.
    pub fn on_element_unregister(&self, element: &E) {
        if self.0.elements.borrow_mut().remove(element).is_none() {
            return;
        }
        let bag = element.style_bag();
        bag.0.host.take();
        self.0.queue.borrow_mut().retain(|other| *other != bag);
        self.0.dirty_elements.borrow_mut().remove(element);
        bag.remove_all(|slot| matches!(slot.origin, StyleOrigin::Stylesheet | StyleOrigin::User));
    }

    /// `addLocalStylesheet` and `removeLocalStylesheet` — call it once the
    /// [`local_stylesheets`](StyleElement::local_stylesheets) of `owner` have changed.
    pub fn on_local_stylesheets_changed(&self, owner: &E) {
        self.refresh(owner);
        for child in owner.children() {
            self.on_local_stylesheets_changed(&child);
        }
    }

    /// `scheduleReloadElementStyles` — call it when the classes or the id of `element` changed. What is
    /// inside it may match differently too.
    pub fn schedule_reload(&self, element: &E) {
        if !self.0.dirty_elements.borrow_mut().insert(element.clone()) {
            return;
        }
        for child in element.children() {
            self.schedule_reload(&child);
        }
    }

    /// `scheduleFullReload`.
    pub fn schedule_full_reload(&self) {
        self.0.is_reload_due.set(true);
    }

    /// `requireCalculate`.
    pub fn requires_calculation(&self) -> bool {
        self.0.is_reload_due.get()
            || !self.0.queue.borrow().is_empty()
            || !self.0.dirty_elements.borrow().is_empty()
    }

    /// `calculateStyle` — matches what has to be matched again, and computes what changed. A listener
    /// may leave more to do, so go on while [`Self::requires_calculation`].
    pub fn calculate_style(&self) {
        let dirty = self.0.dirty_elements.take();
        if self.0.is_reload_due.take() {
            self.refresh_all();
        } else {
            dirty.iter().for_each(|element| self.refresh(element));
        }
        let bags = self.0.queue.take();
        bags.iter().for_each(StyleBag::compute);
    }

    /// `ModularUI.select` — the elements a selector matches, in no particular order.
    pub fn select(&self, selector: &str) -> Vec<E> {
        let Some(matcher) = HierarchicalStyleMatcher::parse(selector) else {
            return Vec::new();
        };
        let elements: Vec<E> = self.0.elements.borrow().keys().cloned().collect();
        elements
            .into_iter()
            .filter(|element| matcher.matches(element))
            .collect()
    }

    fn refresh_all(&self) {
        let elements: Vec<E> = self.0.elements.borrow().keys().cloned().collect();
        elements.iter().for_each(|element| self.refresh(element));
    }

    /// The rules for `element` from the global sheets and the local ones of all it is in.
    fn matching(&self, element: &E) -> AppliedRules {
        let mut sheets = self.stylesheets();
        for owner in successors(Some(element.clone()), E::parent) {
            sheets.extend(owner.local_stylesheets());
        }
        let mut applied = AppliedRules::new();
        for sheet in sheets {
            let rules = sheet.matching(element);
            if !rules.is_empty() && applied.iter().all(|(other, _)| *other != sheet) {
                applied.push((sheet, rules));
            }
        }
        applied
    }

    /// `updateElementStyle`.
    fn refresh(&self, element: &E) {
        let Some(old) = self.0.elements.borrow().get(element).cloned() else {
            return;
        };
        let new = self.matching(element);
        // Compared per sheet, since a sheet's origin decides the layer its rules are applied at.
        if old == new {
            return;
        }
        self.0
            .elements
            .borrow_mut()
            .insert(element.clone(), new.clone());
        element.style_bag().swap_rules(&old, &new);
    }
}

// ---- styles ----

/// `gui.ui.Style` — sets and reads the properties of one element from code.
#[derive(Clone)]
pub struct Style {
    bag: StyleBag,
    origin: StyleOrigin,
    /// `getProperties` — which ones are saved. `None` is all of them.
    properties: Option<RangeInclusive<PropertyId>>,
}

impl Style {
    /// `new Style(holder)`, setting inline values of any property.
    pub fn new(bag: StyleBag) -> Self {
        Self {
            bag,
            origin: StyleOrigin::Inline,
            properties: None,
        }
    }

    /// `Style.pipeline` — the same style, setting values at another layer: what a component does for
    /// its [`StyleOrigin::Default`]s.
    pub fn at(&self, origin: StyleOrigin) -> Self {
        Self {
            origin,
            ..self.clone()
        }
    }

    /// `styleBag`.
    pub fn bag(&self) -> &StyleBag {
        &self.bag
    }

    /// `set`. False when the value is of the wrong kind for the property.
    pub fn set(&self, id: PropertyId, value: impl Into<StyleValue>) -> bool {
        self.bag.put(id, StyleSlot::new(self.origin, value))
    }

    /// `set(property, null)`. False when it was not set at this layer.
    pub fn unset(&self, id: PropertyId) -> bool {
        self.bag
            .remove(id, |slot| slot.precedence() == (self.origin, 0, 0))
    }

    /// `UIElement.lss` — sets a property by its name and LSS text. False when either is not known.
    pub fn lss(&self, name: &str, raw: &str) -> bool {
        let registry = Rc::clone(self.bag.registry());
        let id = registry.by_name(name);
        let value = id.and_then(|id| registry.get(id)?.parse(raw));
        id.zip(value).is_some_and(|(id, value)| self.set(id, value))
    }

    /// `getValue(property, origin)` — the value at this layer alone.
    pub fn own(&self, id: PropertyId) -> Option<StyleValue> {
        let slots = self.bag.candidates(id);
        let own = slots
            .iter()
            .filter(|slot| slot.origin == self.origin && slot.value.is_some());
        best(own)?.value.clone()
    }

    /// `getProperties` — the properties this style is about.
    pub fn properties(&self) -> impl Iterator<Item = (PropertyId, &Property)> {
        let all = self.bag.registry().all();
        all.filter(|(id, _)| {
            self.properties
                .as_ref()
                .is_none_or(|range| range.contains(id))
        })
    }

    /// `serializeNBT` — which of its properties are set at this layer, by name.
    pub fn to_json(&self) -> Map<String, Value> {
        let own = self.properties().filter_map(|(id, property)| {
            Some((property.name().to_owned(), self.own(id)?.to_json()))
        });
        own.collect()
    }

    /// `deserializeNBT` — puts its properties at this layer back as saved, and leaves all others. What
    /// does not parse is left out. With another style's [`to_json`](Self::to_json) this is `copyFrom`.
    pub fn load_json(&self, saved: &Map<String, Value>) {
        for (id, property) in self.properties() {
            self.bag.remove(id, |slot| slot.origin == self.origin);
            if let Some(value) = saved
                .get(property.name())
                .and_then(|value| property.narrow(value))
            {
                self.set(id, value);
            }
        }
    }
}

/// `BasicStyle` — how an element looks. The [`Style`] in it does the rest.
#[derive(Clone)]
pub struct BasicStyle(Style);

impl Deref for BasicStyle {
    type Target = Style;

    fn deref(&self) -> &Style {
        &self.0
    }
}

macro_rules! basic_properties {
    ($($(#[$doc:meta])* $get:ident, $set:ident: $variant:ident($ty:ty) = $id:ident;)*) => {
        $(
            $(#[$doc])*
            pub fn $get(&self) -> $ty {
                match self.bag.get(PropertyRegistry::$id) {
                    Some(StyleValue::$variant(value)) => value,
                    _ => Default::default(),
                }
            }

            #[doc = concat!("Sets [`Self::", stringify!($get), "`].")]
            pub fn $set(&self, value: $ty) -> &Self {
                self.0.set(PropertyRegistry::$id, StyleValue::$variant(value));
                self
            }
        )*
    };
}

impl BasicStyle {
    /// `new BasicStyle(holder)`, setting inline values.
    pub fn new(bag: StyleBag) -> Self {
        let properties = PropertyRegistry::BACKGROUND..=PropertyRegistry::COLOR;
        Self(Style {
            properties: Some(properties),
            ..Style::new(bag)
        })
    }

    /// [`Style::at`].
    pub fn at(&self, origin: StyleOrigin) -> Self {
        Self(self.0.at(origin))
    }

    basic_properties! {
        /// `backgroundTexture`.
        background, set_background: Texture(Texture) = BACKGROUND;
        /// `overlayTexture`.
        overlay, set_overlay: Texture(Texture) = OVERLAY;
        /// `tooltips`.
        tooltips, set_tooltips: Tooltips(Vec<String>) = TOOLTIPS;
        /// `zIndex`.
        z_index, set_z_index: Int(i32) = Z_INDEX;
        /// `opacity`.
        opacity, set_opacity: Float(f32) = OPACITY;
        /// `overflowClip` — the mask what sticks out is cut by.
        overflow_clip, set_overflow_clip: Texture(Texture) = OVERFLOW_CLIP;
        /// `transform2D`.
        transform, set_transform: Transform(Transform2D) = TRANSFORM_2D;
        /// `transition`.
        transition, set_transition: Transition(Transition) = TRANSITION;
        /// `color` — ARGB, multiplied with the background and the overlay. White changes nothing.
        color, set_color: Color(i32) = COLOR;
    }

    /// `appendTooltips`. After what is set as of now, not what was last computed, which before the
    /// engine has run would be nothing.
    pub fn append_tooltips(&self, more: impl IntoIterator<Item = String>) -> &Self {
        let mut tooltips = match self.bag.get_immediate(PropertyRegistry::TOOLTIPS) {
            Some(StyleValue::Tooltips(tooltips)) => tooltips,
            _ => Vec::new(),
        };
        tooltips.extend(more);
        self.set_tooltips(tooltips)
    }

    /// `overflowVisible`.
    pub fn is_overflow_visible(&self) -> bool {
        self.bag.get(PropertyRegistry::OVERFLOW) == Some(StyleValue::Keyword("visible"))
    }

    /// `overflowVisible(boolean)`.
    pub fn set_overflow_visible(&self, is_visible: bool) -> &Self {
        let keyword = if is_visible { "visible" } else { "hidden" };
        self.0
            .set(PropertyRegistry::OVERFLOW, StyleValue::Keyword(keyword));
        self
    }
}

/// `LayoutStyle` — where an element goes and how large it is.
///
/// Java has up to nine setters per property, for a number, a percentage, each keyword and a Yoga type.
/// Here there is one, which takes anything that is a [`Length`]: `width(10.0)`,
/// `width(Length::Percent(50.0))`, `width(Length::FitContent)`.
#[derive(Clone)]
pub struct LayoutStyle(Style);

impl Deref for LayoutStyle {
    type Target = Style;

    fn deref(&self) -> &Style {
        &self.0
    }
}

macro_rules! layout_setters {
    ($($set:ident: $ty:ty = $id:ident;)*) => {
        $(
            #[doc = concat!("Sets [`PropertyRegistry::", stringify!($id), "`].")]
            pub fn $set(&self, value: impl Into<$ty>) -> &Self {
                let value: $ty = value.into();
                self.0.set(PropertyRegistry::$id, value);
                self
            }
        )*
    };
}

/// Four sides, two axes and all of them, for one of margin and padding.
struct EdgeProperties {
    sides: Edges<PropertyId>,
    vertical: PropertyId,
    horizontal: PropertyId,
    all: PropertyId,
    shorthand: PropertyId,
}

impl LayoutStyle {
    /// `new LayoutStyle(holder)`, setting inline values.
    pub fn new(bag: StyleBag) -> Self {
        let properties = PropertyRegistry::DISPLAY..=PropertyRegistry::GRID_COLUMN;
        Self(Style {
            properties: Some(properties),
            ..Style::new(bag)
        })
    }

    /// [`Style::at`].
    pub fn at(&self, origin: StyleOrigin) -> Self {
        Self(self.0.at(origin))
    }

    layout_setters! {
        display: taffy::Display = DISPLAY;
        direction: LayoutDirection = LAYOUT_DIRECTION;
        flex: Option<f32> = FLEX;
        flex_basis: Length = FLEX_BASIS;
        flex_grow: Option<f32> = FLEX_GROW;
        flex_shrink: Option<f32> = FLEX_SHRINK;
        flex_direction: FlexDirection = FLEX_DIRECTION;
        flex_wrap: FlexWrap = FLEX_WRAP;
        position_type: taffy::Position = POSITION;
        left: Length = LEFT;
        top: Length = TOP;
        right: Length = RIGHT;
        bottom: Length = BOTTOM;
        margin_left: Length = MARGIN_LEFT;
        margin_top: Length = MARGIN_TOP;
        margin_right: Length = MARGIN_RIGHT;
        margin_bottom: Length = MARGIN_BOTTOM;
        margin_vertical: Length = MARGIN_VERTICAL;
        margin_horizontal: Length = MARGIN_HORIZONTAL;
        margin_all: Length = MARGIN_ALL;
        margin: Edges<Length> = MARGIN;
        padding_left: Length = PADDING_LEFT;
        padding_top: Length = PADDING_TOP;
        padding_right: Length = PADDING_RIGHT;
        padding_bottom: Length = PADDING_BOTTOM;
        padding_vertical: Length = PADDING_VERTICAL;
        padding_horizontal: Length = PADDING_HORIZONTAL;
        padding_all: Length = PADDING_ALL;
        padding: Edges<Length> = PADDING;
        gap_row: Length = GAP_ROW;
        gap_column: Length = GAP_COLUMN;
        gap_all: Length = GAP_ALL;
        gap: Size<Length> = GAP;
        width: Length = WIDTH;
        height: Length = HEIGHT;
        min_width: Length = MIN_WIDTH;
        min_height: Length = MIN_HEIGHT;
        max_width: Length = MAX_WIDTH;
        max_height: Length = MAX_HEIGHT;
        aspect_ratio: Option<f32> = ASPECT_RATE;
        align_items: Option<AlignItems> = ALIGN_ITEMS;
        align_self: Option<AlignItems> = ALIGN_SELF;
        align_content: Option<AlignContent> = ALIGN_CONTENT;
        justify_items: Option<AlignItems> = JUSTIFY_ITEMS;
        justify_self: Option<AlignItems> = JUSTIFY_SELF;
        justify_content: Option<AlignContent> = JUSTIFY_CONTENT;
        grid_template_rows: GridTemplate = GRID_TEMPLATE_ROWS;
        grid_template_columns: GridTemplate = GRID_TEMPLATE_COLUMNS;
        grid_template_areas: Vec<GridTemplateArea<String>> = GRID_TEMPLATE_AREAS;
        grid_auto_rows: Vec<TrackSizingFunction> = GRID_AUTO_ROWS;
        grid_auto_columns: Vec<TrackSizingFunction> = GRID_AUTO_COLUMNS;
        grid_auto_flow: GridAutoFlow = GRID_AUTO_FLOW;
        grid_row: Line<GridPlacement> = GRID_ROW;
        grid_column: Line<GridPlacement> = GRID_COLUMN;
    }

    fn length(&self, id: PropertyId) -> Option<Length> {
        match self.bag.computed(id)? {
            StyleValue::Length(length) => Some(length),
            _ => None,
        }
    }

    fn number(&self, id: PropertyId) -> Option<f32> {
        match self.bag.computed(id)? {
            StyleValue::OptionalFloat(number) => number,
            _ => None,
        }
    }

    fn keyword<T: StyleKeyword>(&self, id: PropertyId) -> Option<T> {
        match self.bag.computed(id)? {
            StyleValue::Keyword(keyword) => T::from_keyword(keyword),
            _ => None,
        }
    }

    /// `LPARectData.onChanged` — each side from itself, its axis, all sides or the shorthand, whichever
    /// is the first not `auto`.
    fn edges(&self, ids: &EdgeProperties) -> Edges<Length> {
        let whole = match self.bag.computed(ids.shorthand) {
            Some(StyleValue::LengthRect(whole)) => whole,
            _ => Edges {
                left: Length::ZERO,
                right: Length::ZERO,
                top: Length::ZERO,
                bottom: Length::ZERO,
            },
        };
        let side = |own, axis, rest| {
            let set = [own, axis, ids.all]
                .into_iter()
                .filter_map(|id| self.length(id));
            set.into_iter()
                .find(|length| *length != Length::Auto)
                .unwrap_or(rest)
        };
        Edges {
            left: side(ids.sides.left, ids.horizontal, whole.left),
            right: side(ids.sides.right, ids.horizontal, whole.right),
            top: side(ids.sides.top, ids.vertical, whole.top),
            bottom: side(ids.sides.bottom, ids.vertical, whole.bottom),
        }
    }

    /// `LPSizeData.onChanged`.
    fn gaps(&self) -> Size<LengthPercentage> {
        let whole = match self.bag.computed(PropertyRegistry::GAP) {
            Some(StyleValue::LengthSize(whole)) => whole,
            _ => Size {
                width: Length::ZERO,
                height: Length::ZERO,
            },
        };
        let axis = |own, rest: Length| {
            let set = [own, PropertyRegistry::GAP_ALL]
                .into_iter()
                .filter_map(|id| self.length(id));
            let length = set
                .into_iter()
                .find(|length| *length != Length::Auto)
                .unwrap_or(rest);
            length
                .to_definite()
                .unwrap_or(LengthPercentage::length(0.0))
        };
        Size {
            width: axis(PropertyRegistry::GAP_COLUMN, whole.width),
            height: axis(PropertyRegistry::GAP_ROW, whole.height),
        }
    }

    /// `TaffyLayoutStyle` — what was computed, as the solver wants it.
    ///
    /// A size of `min-content`, `max-content`, `fit-content` or `stretch` is `auto` here, and as a
    /// margin, padding or gap it is nothing, because taffy 0.9 has no such lengths. It has no layout
    /// direction either. `overflow` is not passed on, as it is not in Java.
    pub fn to_taffy(&self) -> taffy::Style {
        use PropertyRegistry as P;
        fn assign<T>(field: &mut T, value: Option<T>) {
            if let Some(value) = value {
                *field = value;
            }
        }
        let size = |width, height, unset: Dimension| {
            let one = |id| {
                let length = self.length(id);
                length.map_or(unset, |length| {
                    length.to_dimension().unwrap_or(Dimension::auto())
                })
            };
            Size {
                width: one(width),
                height: one(height),
            }
        };
        let inset = |id| {
            let inset = self.length(id).and_then(Length::to_inset);
            inset.unwrap_or(LengthPercentageAuto::auto())
        };
        let margin = self.edges(&EdgeProperties {
            sides: Edges {
                left: P::MARGIN_LEFT,
                right: P::MARGIN_RIGHT,
                top: P::MARGIN_TOP,
                bottom: P::MARGIN_BOTTOM,
            },
            vertical: P::MARGIN_VERTICAL,
            horizontal: P::MARGIN_HORIZONTAL,
            all: P::MARGIN_ALL,
            shorthand: P::MARGIN,
        });
        let padding = self.edges(&EdgeProperties {
            sides: Edges {
                left: P::PADDING_LEFT,
                right: P::PADDING_RIGHT,
                top: P::PADDING_TOP,
                bottom: P::PADDING_BOTTOM,
            },
            vertical: P::PADDING_VERTICAL,
            horizontal: P::PADDING_HORIZONTAL,
            all: P::PADDING_ALL,
            shorthand: P::PADDING,
        });
        let margin_side =
            |side: Length| side.to_inset().unwrap_or(LengthPercentageAuto::length(0.0));
        let padding_side =
            |side: Length| side.to_definite().unwrap_or(LengthPercentage::length(0.0));

        // `DEFAULT_TAFFY_STYLE`, and then what was set.
        let mut style = taffy::Style {
            flex_direction: FlexDirection::Column,
            align_content: Some(AlignContent::FlexStart),
            size: size(P::WIDTH, P::HEIGHT, Dimension::auto()),
            min_size: size(P::MIN_WIDTH, P::MIN_HEIGHT, Dimension::length(0.0)),
            max_size: size(P::MAX_WIDTH, P::MAX_HEIGHT, Dimension::auto()),
            inset: Edges {
                left: inset(P::LEFT),
                right: inset(P::RIGHT),
                top: inset(P::TOP),
                bottom: inset(P::BOTTOM),
            },
            margin: Edges {
                left: margin_side(margin.left),
                right: margin_side(margin.right),
                top: margin_side(margin.top),
                bottom: margin_side(margin.bottom),
            },
            padding: Edges {
                left: padding_side(padding.left),
                right: padding_side(padding.right),
                top: padding_side(padding.top),
                bottom: padding_side(padding.bottom),
            },
            gap: self.gaps(),
            aspect_ratio: self.number(P::ASPECT_RATE),
            ..Default::default()
        };
        assign(&mut style.display, self.keyword(P::DISPLAY));
        assign(&mut style.position, self.keyword(P::POSITION));
        assign(&mut style.flex_direction, self.keyword(P::FLEX_DIRECTION));
        assign(&mut style.flex_wrap, self.keyword(P::FLEX_WRAP));
        assign(&mut style.align_items, self.keyword(P::ALIGN_ITEMS));
        assign(&mut style.align_self, self.keyword(P::ALIGN_SELF));
        assign(&mut style.align_content, self.keyword(P::ALIGN_CONTENT));
        assign(&mut style.justify_items, self.keyword(P::JUSTIFY_ITEMS));
        assign(&mut style.justify_self, self.keyword(P::JUSTIFY_SELF));
        assign(&mut style.justify_content, self.keyword(P::JUSTIFY_CONTENT));
        assign(&mut style.grid_auto_flow, self.keyword(P::GRID_AUTO_FLOW));

        // `getEffectiveFlexGrow` and its likes: `flex` stands for all three.
        (style.flex_grow, style.flex_shrink, style.flex_basis) = match self.number(P::FLEX) {
            Some(flex) if flex < 0.0 => (0.0, -flex, Dimension::length(0.0)),
            Some(flex) => (flex, 1.0, Dimension::length(0.0)),
            None => (
                self.number(P::FLEX_GROW).unwrap_or(0.0),
                self.number(P::FLEX_SHRINK).unwrap_or(0.0),
                self.length(P::FLEX_BASIS)
                    .and_then(Length::to_dimension)
                    .unwrap_or(Dimension::auto()),
            ),
        };

        if let Some(StyleValue::GridTemplate(rows)) = self.bag.computed(P::GRID_TEMPLATE_ROWS) {
            (style.grid_template_rows, style.grid_template_row_names) =
                (rows.components, rows.line_names);
        }
        if let Some(StyleValue::GridTemplate(columns)) = self.bag.computed(P::GRID_TEMPLATE_COLUMNS)
        {
            style.grid_template_columns = columns.components;
            style.grid_template_column_names = columns.line_names;
        }
        if let Some(StyleValue::GridAreas(areas)) = self.bag.computed(P::GRID_TEMPLATE_AREAS) {
            style.grid_template_areas = areas;
        }
        if let Some(StyleValue::GridAuto(rows)) = self.bag.computed(P::GRID_AUTO_ROWS) {
            style.grid_auto_rows = rows;
        }
        if let Some(StyleValue::GridAuto(columns)) = self.bag.computed(P::GRID_AUTO_COLUMNS) {
            style.grid_auto_columns = columns;
        }
        if let Some(StyleValue::GridLine(row)) = self.bag.computed(P::GRID_ROW) {
            style.grid_row = row;
        }
        if let Some(StyleValue::GridLine(column)) = self.bag.computed(P::GRID_COLUMN) {
            style.grid_column = column;
        }
        style
    }
}

/// A widget tree with nothing but what styling looks at, and an engine for it.
#[cfg(test)]
pub(super) mod fixture {
    use super::*;
    use std::hash::Hasher;
    use std::time::{Duration, Instant};

    pub struct WidgetState {
        name: Rc<str>,
        id: Rc<str>,
        classes: RefCell<BTreeSet<String>>,
        is_internal: bool,
        parent: Weak<WidgetState>,
        children: RefCell<Vec<Widget>>,
        sheets: RefCell<Vec<Stylesheet>>,
        bag: StyleBag,
    }

    #[derive(Clone)]
    pub struct Widget(Rc<WidgetState>);

    impl PartialEq for Widget {
        fn eq(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.0, &other.0)
        }
    }

    impl Eq for Widget {}

    impl Hash for Widget {
        fn hash<H: Hasher>(&self, state: &mut H) {
            Rc::as_ptr(&self.0).hash(state);
        }
    }

    impl StyleElement for Widget {
        fn element_name(&self) -> Rc<str> {
            Rc::clone(&self.0.name)
        }

        fn id(&self) -> Rc<str> {
            Rc::clone(&self.0.id)
        }

        fn has_class(&self, class: &str) -> bool {
            self.0.classes.borrow().contains(class)
        }

        fn is_internal_ui(&self) -> bool {
            self.0.is_internal
        }

        fn parent(&self) -> Option<Self> {
            self.0.parent.upgrade().map(Self)
        }

        fn children(&self) -> Vec<Self> {
            self.0.children.borrow().clone()
        }

        fn style_bag(&self) -> StyleBag {
            self.0.bag.clone()
        }

        fn local_stylesheets(&self) -> Vec<Stylesheet> {
            self.0.sheets.borrow().clone()
        }
    }

    impl Widget {
        pub fn bag(&self) -> &StyleBag {
            &self.0.bag
        }

        pub fn style(&self) -> Style {
            Style::new(self.0.bag.clone())
        }

        pub fn local_sheets(&self) -> &RefCell<Vec<Stylesheet>> {
            &self.0.sheets
        }

        /// What was computed for a property, as JSON. Null when nothing sets it.
        pub fn computed(&self, name: &str) -> Value {
            let id = self.0.bag.registry().by_name(name).expect("a property");
            self.0
                .bag
                .computed(id)
                .map_or(Value::Null, |value| value.to_json())
        }

        #[track_caller]
        pub fn expect(&self, expected: &[(&str, Value)]) {
            for (name, value) in expected {
                assert_eq!(self.computed(name), *value, "{name} of {}", self.0.name);
            }
        }
    }

    pub struct Ui {
        pub registry: Rc<PropertyRegistry>,
        pub animations: AnimationEngine,
        pub engine: StyleEngine<Widget>,
        start: Instant,
    }

    impl Ui {
        pub fn new() -> Self {
            let start = Instant::now();
            let animations = AnimationEngine::new(start);
            Self {
                registry: Rc::new(PropertyRegistry::with_builtins()),
                engine: StyleEngine::new(animations.clone()),
                animations,
                start,
            }
        }

        /// Adds `name#id.class.class`, with a `!` in front for an internal one.
        pub fn add(&self, parent: Option<&Widget>, spec: &str) -> Widget {
            let (is_internal, spec) = match spec.strip_prefix('!') {
                Some(spec) => (true, spec),
                None => (false, spec),
            };
            let mut parts = spec.split('.');
            let name = parts.next().unwrap_or_default();
            let (name, id) = name.split_once('#').unwrap_or((name, ""));
            let widget = Widget(Rc::new(WidgetState {
                name: name.into(),
                id: id.into(),
                classes: RefCell::new(parts.map(str::to_owned).collect()),
                is_internal,
                parent: parent.map_or(Weak::new(), |parent| Rc::downgrade(&parent.0)),
                children: RefCell::default(),
                sheets: RefCell::default(),
                bag: StyleBag::new(&self.registry),
            }));
            if let Some(parent) = parent {
                parent.0.children.borrow_mut().push(widget.clone());
            }
            self.engine.on_element_register(&widget);
            widget
        }

        /// Adds each inside the one before. All of them have to be kept, for a parent is held weakly.
        pub fn chain(&self, specs: &str) -> Vec<Widget> {
            let mut chain: Vec<Widget> = Vec::new();
            for spec in specs.split_whitespace() {
                chain.push(self.add(chain.last(), spec));
            }
            chain
        }

        pub fn sheet(&self, lss: &str) -> Stylesheet {
            Stylesheet::parse(&self.registry, lss)
        }

        pub fn add_sheet(&self, lss: &str) -> Stylesheet {
            let sheet = self.sheet(lss);
            self.engine.add_stylesheet(sheet.clone());
            self.settle();
            sheet
        }

        /// The loop of `ModularUI`.
        pub fn settle(&self) {
            while self.engine.requires_calculation() {
                self.engine.calculate_style();
            }
        }

        pub fn set_class(&self, widget: &Widget, class: &str, is_on: bool) {
            let mut classes = widget.0.classes.borrow_mut();
            if is_on {
                classes.insert(class.to_owned());
            } else {
                classes.remove(class);
            }
            drop(classes);
            self.engine.schedule_reload(widget);
        }

        /// `seconds` into the test.
        pub fn at(&self, seconds: f32) -> Instant {
            self.start + Duration::from_secs_f32(seconds)
        }

        /// Draws the frame `at` seconds in.
        pub fn frame(&self, at: f32) {
            self.animations.update_frame(self.at(at));
            self.settle();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{Ui, Widget};
    use super::*;
    use serde_json::json;
    use taffy::{AvailableSpace, TaffyTree};

    const P_WIDTH: PropertyId = PropertyRegistry::WIDTH;

    fn matcher(selector: &str) -> HierarchicalStyleMatcher {
        HierarchicalStyleMatcher::parse(selector).unwrap_or_else(|| panic!("{selector} is invalid"))
    }

    /// After the shipped `mc.lss`.
    const THEME: &str = "
        // panel
        .panel_bg {
          background: built-in(ui-mc:RECT);
          padding-all: 5;
          gap-all: 4;
        }

        /* Every button, then those in a panel,
           then the wide ones right in it. */
        button:host { height: 16; padding-all: 3; }
        .panel_bg button { height: 20; }
        .panel_bg > button.wide { width: 50%; height: 24; }

        label, .caption { text-color: #eeeeee; font-size: 9; }
        button label { text-color: #dddddd; }
        button.__disabled__ label { text-color: #666; text-shadow: false; }
        #title { font-size: 12; }
        .panel_bg label#title:hover { font-size: 14; }
        slider { height: 99; }
    ";

    // ---- selectors ----

    #[test]
    fn a_selector_is_matched_up_the_ancestors() {
        // Each path from the outermost in. The selector is about the last one.
        for (selector, path, does_match) in [
            ("label", "label", true),
            ("label", "Label", false),
            ("*", "anything", true),
            (".a.b", "x.a.b.c", true),
            (".a.b", "x.a", false),
            ("x#id.a", "x#id.a", true),
            ("#id", "x", false),
            // Descendants, at any distance.
            ("a b", "a b", true),
            ("a b", "a x x b", true),
            ("a b", "b a", false),
            ("a b", "b", false),
            ("a b", "a b x", false),
            // Children.
            ("a > b", "a b", true),
            ("a>b", "a b", true),
            ("a > b", "a x b", false),
            ("a > b > c", "a b c", true),
            ("a > b", "a b b", false),
            ("r .x b", "r c.x c.x b", true),
            ("r .x b", "c.x r b", false),
            ("r a.x > b", "r y a.x b", true),
            ("r a.x > b", "r a.x y b", false),
            // Scopes and states.
            ("a:host", "a", true),
            ("a:host", "!a", false),
            ("a:internal", "!a", true),
            ("a:hover", "a.__hovered__", true),
            ("a:hovered", "a.__hovered__", true),
            ("a:my-state:focus", "a.__my-state__.__focus__", true),
            ("a:my-state:focus", "a.__focus__", false),
            ("a:host b", "!a b", false),
            // Negation, of a whole selector.
            ("a:not(.b)", "a", true),
            ("a:not(.b)", "a.b", false),
            ("tab:host:not(tab:selected) label", "tab label", true),
            (
                "tab:host:not(tab:selected) label",
                "tab.__selected__ label",
                false,
            ),
            ("a:not(x a)", "x a", false),
            ("a:not(x a)", "y a", true),
        ] {
            let ui = Ui::new();
            let path_widgets = ui.chain(path);
            let widget = path_widgets.last().unwrap();
            assert_eq!(
                matcher(selector).matches(widget),
                does_match,
                "{selector} on {path}"
            );
        }
    }

    #[test]
    fn what_java_does_differently_from_css_is_kept() {
        let ui = Ui::new();
        let deep = ui.chain("a b x c");
        // In CSS the `c` may be anywhere in the `b`.
        assert_eq!(matcher("a > b c").to_string(), "a > b > c");
        assert!(!matcher("a > b c").matches(&deep[3]));
        assert!(matcher("a > b > x > c").matches(&deep[3]));

        // From `carbon.lss`: not an element named "disabled", which a disabled line is not either.
        let line = ui.add(None, "line.__disabled__");
        assert!(matcher("line:not(:disabled)").matches(&line));
        assert!(!matcher("line:not(*:disabled)").matches(&line));

        let focused = ui.add(None, "a.__focus__");
        assert!(matcher("a:focus:not(b)").matches(&focused));
        assert!(!matcher("a:not(b):focus").matches(&focused));

        assert_eq!(matcher("a + b").to_string(), "a b");
    }

    #[test]
    fn specificity_is_a_sum() {
        for (selector, expected) in [
            ("*", 0),
            ("a", 1),
            ("a b > c", 3),
            (".a", 10),
            ("a:hover", 11),
            ("a:host", 1),
            ("#a", 100),
            ("a:not(*)", 1001),
            (".panel_bg label#title:hover", 121),
        ] {
            assert_eq!(matcher(selector).specificity(), expected, "{selector}");
        }
    }

    #[test]
    fn selectors_print_as_they_are_read() {
        for text in [
            "a",
            "*",
            ".a.b",
            "a:host:hover",
            "#a > .b",
            "a:focus:not(b c)",
            "x a:internal",
            "a:host .__text__",
            "a.__host__",
            "a:not(b).__x__",
        ] {
            assert_eq!(matcher(text).to_string(), text);
        }
        assert_eq!(matcher("button.__hovered__").to_string(), "button:hover");
    }

    #[test]
    fn broken_selectors_are_none() {
        for text in [
            "", "  ", ">", "> a", "a >", "a > > b", "a:not()", "a:not(>)", "é", "{",
        ] {
            assert_eq!(HierarchicalStyleMatcher::parse(text), None, "{text}");
        }
    }

    // ---- the cascade ----

    #[test]
    fn at_each_depth_the_right_rules_win() {
        let ui = Ui::new();
        let panel = ui.add(None, "group.panel_bg");
        let direct = ui.add(Some(&panel), "button.wide");
        let text = ui.add(Some(&direct), "label");
        let row = ui.add(Some(&panel), "group");
        let nested = ui.add(Some(&row), "button.wide.__disabled__");
        let title = ui.add(Some(&nested), "label#title.__hovered__");
        let part = ui.add(Some(&panel), "!button");
        let loose = ui.add(None, "button.wide");
        assert_eq!(ui.add_sheet(THEME).warnings(), []);

        panel.expect(&[
            ("background", json!("built-in(ui-mc:RECT)")),
            ("padding-all", json!("5px")),
            ("gap-all", json!("4px")),
            ("height", Value::Null),
        ]);
        row.expect(&[("background", Value::Null), ("padding-all", Value::Null)]);
        // 21 beats 11 beats 1.
        direct.expect(&[
            ("height", json!("24px")),
            ("width", json!("50%")),
            ("padding-all", json!("3px")),
        ]);
        // In the panel, but not right in it.
        nested.expect(&[("height", json!("20px")), ("width", Value::Null)]);
        // Not in one at all.
        loose.expect(&[("height", json!("16px")), ("width", Value::Null)]);
        // Not the host's, so the first rule is not about it.
        part.expect(&[("height", json!("20px")), ("padding-all", Value::Null)]);
        text.expect(&[
            ("text-color", json!(0xffdd_dddd_u32 as i32)),
            ("font-size", json!(9.0)),
            ("text-shadow", Value::Null),
        ]);
        title.expect(&[
            ("text-color", json!(0xff66_6666_u32 as i32)),
            ("text-shadow", json!(false)),
            ("font-size", json!(14.0)),
        ]);
    }

    #[test]
    fn of_equal_rules_the_later_wins() {
        let ui = Ui::new();
        let widget = ui.add(None, "a.x.y");
        ui.add_sheet(".x { width: 1; height: 1; } .y { width: 2; } .x { opacity: 0.5; }");
        widget.expect(&[
            ("width", json!("2px")),
            ("height", json!("1px")),
            ("opacity", json!(0.5)),
        ]);

        // Later is later parsed, not later added.
        let (first, second) = (ui.sheet(".x { width: 3; }"), ui.sheet(".y { width: 4; }"));
        ui.engine.add_stylesheet(second);
        ui.engine.add_stylesheet(first);
        ui.settle();
        widget.expect(&[("width", json!("4px"))]);
    }

    #[test]
    fn a_rule_said_again_counts_where_it_was_said_first() {
        let ui = Ui::new();
        let widget = ui.add(None, "a.x.y");
        ui.add_sheet(".x { width: 1; } .y { width: 2; } .x { width: 1; }");
        widget.expect(&[("width", json!("2px"))]);
        // With anything else in it, it is another rule.
        ui.add_sheet(".x { width: 3; } .y { width: 4; } .x { width: 3; height: 3; }");
        widget.expect(&[("width", json!("3px"))]);
    }

    #[test]
    fn a_blank_value_is_a_value_and_no_value_is_not() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        ui.add_sheet("a { width: 4; height: 4; } a { width: ; height:; }");
        widget.expect(&[("width", json!("auto")), ("height", json!("4px"))]);
    }

    #[test]
    fn a_later_rule_does_not_beat_a_more_specific_one() {
        let ui = Ui::new();
        let widget = ui.add(None, "a#one.x");
        ui.add_sheet("#one { width: 1; } a.x { width: 2; } a { width: 3; }");
        widget.expect(&[("width", json!("1px"))]);
    }

    #[test]
    fn a_malformed_value_hides_what_is_under_it() {
        let ui = Ui::new();
        let widget = ui.add(None, "a.x");
        let sheet = ui.add_sheet("a { opacity: 0.5; width: 5; } .x { opacity: half; }");
        let raw = "half".to_owned();
        assert_eq!(
            sheet.warnings(),
            [LssWarning::Value {
                property: "opacity".to_owned(),
                raw
            }]
        );
        // Neither the 0.5 of the rule below nor an error, but as if there were no rule.
        widget.expect(&[("opacity", Value::Null), ("width", json!("5px"))]);
        assert_eq!(
            widget.bag().get(PropertyRegistry::OPACITY),
            Some(StyleValue::Float(1.0))
        );
    }

    // ---- parsing ----

    #[test]
    fn a_sheet_may_be_empty() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        for lss in [
            "",
            "  \n",
            "// a { width: 1; }",
            "/* a { width: 1; } */",
            "a",
            "a {",
            "{}",
            "}",
        ] {
            let sheet = ui.add_sheet(lss);
            assert_eq!(
                (sheet.rules().len(), sheet.warnings().len()),
                (0, 0),
                "{lss}"
            );
        }
        // A rule with nothing in it, and one about nobody.
        assert_eq!(ui.add_sheet("a {} b { width: 1; }").rules().len(), 2);
        widget.expect(&[("width", Value::Null)]);
        assert_eq!(widget.bag().get(P_WIDTH), Some(Length::Auto.into()));
        assert!(widget.bag().candidates(P_WIDTH).is_empty());
    }

    #[test]
    fn what_cannot_be_used_is_said_and_the_rest_works() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let sheet = ui.add_sheet(
            "a, > b, .c { wdith: 1; height: 2 } /* never closed b { width: 3 }
             a { width: 1; width: 4; ; : 5; margin: ; opacity 1; gap-all : 6 }",
        );
        assert_eq!(
            sheet.warnings(),
            [
                LssWarning::Property("wdith".to_owned()),
                LssWarning::Selector("> b".to_owned()),
            ]
        );
        // The last block has the last word, and needs no semicolon at its end.
        widget.expect(&[
            ("width", json!("4px")),
            ("height", json!("2px")),
            ("gap-all", json!("6px")),
            ("margin", json!("auto")),
        ]);
        assert!(sheet.raw_lss().is_some_and(|raw| raw.starts_with("a, > b")));
    }

    #[test]
    fn a_missing_semicolon_takes_the_next_line_along() {
        let ui = Ui::new();
        let sheet = ui.sheet("a { width: 1\n height: 2; opacity: 1 }");
        let rules = sheet.rules();
        let width = rules[0].declaration(P_WIDTH).unwrap();
        assert_eq!((width.raw.as_str(), &width.value), ("1\n height: 2", &None));
        assert!(rules[0].declaration(PropertyRegistry::HEIGHT).is_none());
    }

    #[test]
    fn sheets_are_edited_in_place() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let sheet = ui.add_sheet("a { width: 1; }");
        // Equal to another by what it says.
        assert!(sheet.remove_rule(&ui.sheet("a { width: 1; }").rules()[0]));
        assert!(!sheet.remove_rule(&ui.sheet("a { width: 1px; }").rules()[0]));
        sheet.merge(&ui.sheet("a { width: 2; }"));
        ui.engine.schedule_full_reload();
        ui.settle();
        widget.expect(&[("width", json!("2px"))]);
    }

    // ---- the user layer, after `StyleUserLayerTest` ----

    fn user_sheet(ui: &Ui, lss: &str) -> Stylesheet {
        Stylesheet::new(ui.sheet(lss).rules(), StyleOrigin::User).expect("a user sheet")
    }

    #[test]
    fn a_user_sheet_beats_any_theme_rule_but_not_inline() {
        let ui = Ui::new();
        let root = ui.add(None, "root");
        let themed = ui.add(Some(&root), "a#themed.x");
        let inline = ui.add(Some(&root), "a");
        assert!(inline.style().lss("font", "illageralt"));
        ui.add_sheet("#themed.x:not(a b):not(b) { font: alt; }");
        let user = user_sheet(&ui, "* { font: uniform; }");
        ui.engine.add_stylesheet(user.clone());
        ui.settle();
        themed.expect(&[("font", json!("minecraft:uniform"))]);
        inline.expect(&[("font", json!("minecraft:illageralt"))]);
        root.expect(&[("font", json!("minecraft:uniform"))]);

        assert!(ui.engine.remove_stylesheet(&user));
        assert!(!ui.engine.remove_stylesheet(&user));
        ui.settle();
        themed.expect(&[("font", json!("minecraft:alt"))]);
        root.expect(&[("font", Value::Null)]);
    }

    #[test]
    fn a_local_sheet_stays_in_its_subtree() {
        let ui = Ui::new();
        let root = ui.add(None, "root");
        let owner = ui.add(Some(&root), "owner");
        let inside = ui.add(Some(&owner), "a.x");
        let outside = ui.add(Some(&root), "a.x");
        ui.add_sheet(".x:not(b):not(c) { font: alt; }");

        owner
            .local_sheets()
            .borrow_mut()
            .push(user_sheet(&ui, "* { font: uniform; }"));
        ui.engine.on_local_stylesheets_changed(&owner);
        let added = ui.add(Some(&owner), "a.x");
        ui.settle();
        for widget in [&owner, &inside, &added] {
            widget.expect(&[("font", json!("minecraft:uniform"))]);
        }
        outside.expect(&[("font", json!("minecraft:alt"))]);

        owner.local_sheets().borrow_mut().clear();
        ui.engine.on_local_stylesheets_changed(&owner);
        ui.settle();
        inside.expect(&[("font", json!("minecraft:alt"))]);
        added.expect(&[("font", json!("minecraft:alt"))]);
        owner.expect(&[("font", Value::Null)]);
    }

    #[test]
    fn sheets_only_apply_at_two_layers() {
        use StyleOrigin::{Animation, Default, Important, Inline};
        for origin in [Default, Inline, Animation, Important] {
            assert!(Stylesheet::new(Vec::new(), origin).is_none(), "{origin:?}");
        }
        assert_eq!(Ui::new().sheet("a {}").origin(), StyleOrigin::Stylesheet);
    }

    // ---- the engine ----

    #[test]
    fn a_class_restyles_the_element_and_what_is_in_it() {
        let ui = Ui::new();
        let button = ui.add(None, "button");
        let label = ui.add(Some(&button), "label");
        ui.add_sheet(
            "button:hover { width: 9; } button:hover label { width: 8; } label { width: 1; }",
        );
        label.expect(&[("width", json!("1px"))]);

        ui.set_class(&button, "__hovered__", true);
        // Not before the engine has run.
        button.expect(&[("width", Value::Null)]);
        assert!(ui.engine.requires_calculation());
        ui.settle();
        button.expect(&[("width", json!("9px"))]);
        label.expect(&[("width", json!("8px"))]);
        assert_eq!(ui.engine.select("button:hover > label").len(), 1);

        ui.set_class(&button, "__hovered__", false);
        ui.settle();
        button.expect(&[("width", Value::Null)]);
        label.expect(&[("width", json!("1px"))]);
        assert!(ui.engine.select("button:hover > label").is_empty());
        assert!(ui.engine.select(">").is_empty());
    }

    #[test]
    fn an_element_that_leaves_loses_its_rules_and_keeps_its_own_values() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        ui.add_sheet("a { width: 1; height: 1; }");
        widget
            .style()
            .set(PropertyRegistry::HEIGHT, Length::Px(2.0));
        ui.engine.on_element_unregister(&widget);
        ui.engine.on_element_unregister(&widget);
        assert!(widget.bag().candidates(P_WIDTH).is_empty());
        assert_eq!(widget.bag().candidates(PropertyRegistry::HEIGHT).len(), 1);
        ui.set_class(&widget, "x", true);
        ui.settle();
        assert!(ui.engine.select("a").is_empty());

        ui.engine.on_element_register(&widget);
        ui.settle();
        widget.expect(&[("width", json!("1px")), ("height", json!("2px"))]);
        ui.engine.clear_stylesheets();
        ui.settle();
        widget.expect(&[("width", Value::Null), ("height", json!("2px"))]);
    }

    /// Every computed change of `widget`, as `name: old -> new`.
    fn log_changes(widget: &Widget) -> Rc<RefCell<Vec<String>>> {
        let log = Rc::new(RefCell::new(Vec::new()));
        let (entries, registry) = (Rc::clone(&log), Rc::clone(widget.bag().registry()));
        widget.bag().add_listener(move |change| {
            if let StyleChange::Computed { property, old, new } = change {
                let name = registry.get(property).unwrap().name();
                let text =
                    |value: Option<&StyleValue>| value.map_or(Value::Null, StyleValue::to_json);
                entries
                    .borrow_mut()
                    .push(format!("{name}: {} -> {}", text(old), text(new)));
            }
        });
        log
    }

    #[test]
    fn listeners_hear_of_values_that_changed_and_no_others() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let log = log_changes(&widget);
        ui.add_sheet("a { z-index: 1; opacity: 0.5; }");
        assert_eq!(log.take(), ["z-index: null -> 1", "opacity: null -> 0.5"]);
        // Another rule wins with the same value.
        ui.add_sheet("a:not(b) { opacity: 0.50; z-index: 2; }");
        assert_eq!(log.take(), ["z-index: 1 -> 2"]);
        ui.engine.clear_stylesheets();
        ui.settle();
        assert_eq!(log.take(), ["z-index: 2 -> null", "opacity: 0.5 -> null"]);
    }

    #[test]
    fn a_listener_may_change_the_style_it_hears_of() {
        let ui = Rc::new(Ui::new());
        let widget = ui.add(None, "a");
        let (weak, target) = (Rc::downgrade(&ui), widget.clone());
        widget.bag().add_listener(move |change| {
            let is_width = matches!(
                change,
                StyleChange::Computed {
                    property: P_WIDTH,
                    ..
                }
            );
            if let (true, Some(ui)) = (is_width, weak.upgrade()) {
                target
                    .style()
                    .set(PropertyRegistry::HEIGHT, Length::Px(7.0));
                ui.set_class(&target, "sized", true);
            }
        });
        ui.add_sheet("a { width: 1; } .sized { z-index: 3; }");
        widget.expect(&[("height", json!("7px")), ("z-index", json!(3))]);
    }

    #[test]
    fn a_listener_may_take_a_sheet_away_while_another_is_added() {
        let ui = Rc::new(Ui::new());
        let widget = ui.add(None, "a");
        let doomed = ui.add_sheet("a { height: 2; }");
        let weak = Rc::downgrade(&ui);
        widget.bag().add_listener(move |change| {
            if let (StyleChange::Candidates, Some(ui)) = (change, weak.upgrade()) {
                ui.engine.remove_stylesheet(&doomed);
            }
        });
        ui.add_sheet("a { width: 1; }");
        widget.expect(&[("width", json!("1px")), ("height", Value::Null)]);
    }

    #[test]
    fn a_predicate_may_look_at_the_bag() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let (bag, style, id) = (widget.bag(), widget.style(), PropertyRegistry::Z_INDEX);
        style.set(id, 1);
        style.at(StyleOrigin::Default).set(id, 2);
        assert!(bag.remove(id, |slot| bag.winner(id).as_ref() == Some(slot)));
        assert!(bag.remove_all(|slot| bag.candidates(id).contains(slot)));
        assert!(bag.candidates(id).is_empty());
    }

    #[test]
    fn a_sheet_added_twice_is_there_once() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let sheet = ui.add_sheet("a { width: 1; }");
        ui.engine.add_stylesheet(sheet.clone());
        assert!(ui.engine.remove_stylesheet(&sheet));
        ui.settle();
        widget.expect(&[("width", Value::Null)]);
    }

    #[test]
    fn candidates_are_announced_before_they_are_computed() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        ui.settle();
        let count = Rc::new(Cell::new(0));
        let counter = Rc::clone(&count);
        widget.bag().add_listener(move |change| {
            counter.set(counter.get() + u32::from(change == StyleChange::Candidates));
        });
        let style = widget.style();
        assert!(style.set(PropertyRegistry::Z_INDEX, 1));
        assert!(style.set(PropertyRegistry::Z_INDEX, 1));
        assert_eq!(count.get(), 1);
        assert!(widget.bag().is_dirty());
        assert_eq!(
            widget.bag().get(PropertyRegistry::Z_INDEX),
            Some(StyleValue::Int(0))
        );
        assert_eq!(
            widget.bag().get_immediate(PropertyRegistry::Z_INDEX),
            Some(StyleValue::Int(1))
        );
    }

    // ---- styles ----

    #[test]
    fn layers_win_in_order() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let id = PropertyRegistry::Z_INDEX;
        ui.add_sheet("a { z-index: 2; }");
        ui.engine
            .add_stylesheet(user_sheet(&ui, "a { z-index: 3; }"));
        let style = widget.style();
        for (origin, value) in [
            (StyleOrigin::Important, 6),
            (StyleOrigin::Inline, 4),
            (StyleOrigin::Default, 1),
        ] {
            assert!(style.at(origin).set(id, value));
        }
        for expected in [6, 4, 3, 2, 1] {
            ui.settle();
            widget.expect(&[("z-index", json!(expected))]);
            let origin = widget.bag().winner(id).unwrap().origin;
            assert!(widget.bag().remove(id, |slot| slot.origin == origin));
        }
        assert!(!style.unset(id));
        assert!(!widget.bag().remove_all(|_| true));
    }

    #[test]
    fn taking_a_rule_away_leaves_what_was_set_from_code() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        // The very first rule there is has the source order of an inline value.
        let first = StyleRule {
            source_order: 0,
            ..(*ui.sheet("a { z-index: 1; }").rules()[0]).clone()
        };
        let sheet = Stylesheet::default();
        sheet.add_rule(Rc::new(first));
        ui.engine.add_stylesheet(sheet);
        widget.style().set(PropertyRegistry::Z_INDEX, 2);
        ui.engine.clear_stylesheets();
        ui.settle();
        widget.expect(&[("z-index", json!(2))]);
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_refused() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let style = widget.style();
        assert!(!style.set(PropertyRegistry::OPACITY, 1));
        assert!(!style.set(PropertyRegistry::DISPLAY, StyleValue::Keyword("row")));
        assert!(!style.lss("opacity", "half"));
        assert!(!style.lss("glow", "1"));
        // Which would be a change every time, for it does not equal itself.
        assert!(!style.set(PropertyRegistry::OPACITY, f32::NAN));
        assert!(!style.set(PropertyRegistry::WIDTH, Length::Px(f32::NAN)));
        assert!(
            widget
                .bag()
                .candidates(PropertyRegistry::OPACITY)
                .is_empty()
        );
    }

    #[test]
    fn inline_values_can_become_the_defaults() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let style = widget.style();
        style
            .at(StyleOrigin::Default)
            .set(PropertyRegistry::Z_INDEX, 1);
        style.set(PropertyRegistry::Z_INDEX, 2);
        widget.bag().move_inline_as_default();
        assert_eq!(style.own(PropertyRegistry::Z_INDEX), None);
        ui.settle();
        widget.expect(&[("z-index", json!(2))]);
        // Now under a sheet, and a second time above the first.
        style.set(PropertyRegistry::Z_INDEX, 3);
        widget.bag().move_inline_as_default();
        ui.settle();
        widget.expect(&[("z-index", json!(3))]);
        let slots = widget.bag().candidates(PropertyRegistry::Z_INDEX);
        let orders: Vec<_> = slots.iter().map(|slot| slot.source_order).collect();
        assert_eq!(orders, [0, 1, 2]);
        ui.add_sheet("a { z-index: 9; }");
        widget.expect(&[("z-index", json!(9))]);
    }

    #[test]
    fn inline_values_are_saved_and_loaded() {
        let ui = Ui::new();
        let (from, to) = (ui.add(None, "a"), ui.add(None, "a"));
        let layout = LayoutStyle::new(from.bag().clone());
        layout
            .width(10.0)
            .align_items(Some(AlignItems::FlexEnd))
            .flex(None);
        from.style()
            .at(StyleOrigin::Default)
            .set(PropertyRegistry::HEIGHT, Length::Px(1.0));
        let saved = from.style().to_json();
        assert_eq!(
            Value::Object(saved.clone()),
            json!({
                "width": "10px", "align-items": "flex-end", "flex": null,
            })
        );

        to.style().set(PropertyRegistry::Z_INDEX, 1);
        let mut edited = saved.clone();
        edited.insert("glow".to_owned(), json!(1));
        edited.insert("opacity".to_owned(), json!("half"));
        to.style().load_json(&edited);
        assert_eq!(to.style().to_json(), saved);
    }

    #[test]
    fn a_style_saves_and_loads_its_own_properties() {
        let ui = Ui::new();
        let bag = StyleBag::new(&ui.registry);
        let (basic, layout) = (BasicStyle::new(bag.clone()), LayoutStyle::new(bag));
        basic.set_opacity(0.5).set_color(1);
        layout.display(taffy::Display::Grid).width(1.0);
        layout.at(StyleOrigin::Default).height(3.0);
        let saved = json!({"color": 1, "opacity": 0.5});
        assert_eq!(Value::Object(basic.to_json()), saved);

        let mut other = Map::new();
        other.insert("width".to_owned(), json!("2px"));
        other.insert("opacity".to_owned(), json!(1.0));
        layout.load_json(&other);
        assert_eq!(Value::Object(basic.to_json()), saved);
        assert_eq!(Value::Object(layout.to_json()), json!({"width": "2px"}));
        assert_eq!(layout.at(StyleOrigin::Default).to_json().len(), 1);
        // The two between them, as Java lists them.
        assert_eq!(
            (layout.properties().count(), basic.properties().count()),
            (55, 9)
        );
    }

    #[test]
    fn a_basic_style_has_types_and_initial_values() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let style = BasicStyle::new(widget.bag().clone());
        assert_eq!(
            (style.opacity(), style.color(), style.z_index()),
            (1.0, -1, 0)
        );
        assert_eq!(style.transform(), Transform2D::IDENTITY);
        assert!(style.is_overflow_visible());
        style
            .set_opacity(0.25)
            .set_overflow_visible(false)
            .set_tooltips(vec!["a".to_owned()]);
        // Before the engine has run, which is what Java's comment there is about.
        style.append_tooltips(["b".to_owned()]);
        ui.settle();
        assert_eq!(
            (style.opacity(), style.tooltips()),
            (0.25, vec!["a".to_owned(), "b".to_owned()])
        );
        assert!(!style.is_overflow_visible());
    }

    fn taffy_style(lss: &str) -> taffy::Style {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let sheet = ui.add_sheet(&format!("a {{ {lss} }}"));
        assert_eq!(sheet.warnings(), [], "{lss}");
        LayoutStyle::new(widget.bag().clone()).to_taffy()
    }

    #[test]
    fn a_layout_starts_from_the_defaults_of_java() {
        assert_eq!(
            taffy_style(""),
            taffy::Style {
                flex_direction: FlexDirection::Column,
                flex_shrink: 0.0,
                min_size: Size {
                    width: Dimension::length(0.0),
                    height: Dimension::length(0.0)
                },
                align_content: Some(AlignContent::FlexStart),
                ..Default::default()
            }
        );
    }

    #[test]
    fn the_nearest_edge_that_is_set_counts() {
        let style = taffy_style(
            "margin: 1 2 3 4; margin-horizontal: 50%; margin-left: 6; padding-all: 7;
             padding-top: 8; padding-left: stretch; gap-all: 1; gap-row: 9;",
        );
        assert_eq!(
            style.margin,
            Edges {
                left: LengthPercentageAuto::length(6.0),
                right: LengthPercentageAuto::percent(0.5),
                top: LengthPercentageAuto::length(1.0),
                bottom: LengthPercentageAuto::length(3.0),
            }
        );
        assert_eq!(
            style.padding,
            Edges {
                left: LengthPercentage::length(0.0),
                right: LengthPercentage::length(7.0),
                top: LengthPercentage::length(8.0),
                bottom: LengthPercentage::length(7.0),
            }
        );
        // Rows are apart vertically.
        let gap = Size {
            width: LengthPercentage::length(1.0),
            height: LengthPercentage::length(9.0),
        };
        assert_eq!(style.gap, gap);
    }

    #[test]
    fn flex_stands_for_three_properties() {
        let flex = |lss| {
            let style = taffy_style(lss);
            (style.flex_grow, style.flex_shrink, style.flex_basis)
        };
        let zero = Dimension::length(0.0);
        assert_eq!(flex("flex: 2; flex-grow: 9;"), (2.0, 1.0, zero));
        assert_eq!(flex("flex: -3;"), (0.0, 3.0, zero));
        let basis = Dimension::length(5.0);
        assert_eq!(
            flex("flex: undefined; flex-grow: 1; flex-basis: 5;"),
            (1.0, 0.0, basis)
        );
    }

    #[test]
    fn taffy_lays_a_styled_grid_out() {
        let grid = taffy_style(
            r#"display: grid; width: 100; height: 60; grid-template-columns: [side] 20 repeat(2, 1fr) [end];
               grid-template-rows: 50% 1fr; grid-template-areas: "nav head head" "nav main main"; gap: 0"#,
        );
        let mut tree: TaffyTree<()> = TaffyTree::new();
        let placed = [
            "grid-column: main / main; grid-row: main",
            "grid-column: 2 / end; grid-row: 1",
        ];
        let children = placed.map(|lss| tree.new_leaf(taffy_style(lss)).unwrap());
        let root = tree.new_with_children(grid, &children).unwrap();
        let unbounded = AvailableSpace::MaxContent;
        let space = Size {
            width: unbounded,
            height: unbounded,
        };
        tree.compute_layout(root, space).unwrap();
        let bounds = children.map(|child| {
            let layout = tree.layout(child).unwrap();
            (
                layout.location.x,
                layout.location.y,
                layout.size.width,
                layout.size.height,
            )
        });
        assert_eq!(bounds, [(20.0, 30.0, 80.0, 30.0), (20.0, 0.0, 80.0, 30.0)]);
    }

    #[test]
    fn a_line_named_only_in_a_repeat_can_be_found() {
        let grid = "display: grid; width: 100; grid-template-columns: 30 repeat(2, [c] 10)";
        let mut tree: TaffyTree<()> = TaffyTree::new();
        let child = tree.new_leaf(taffy_style("grid-column: c 2")).unwrap();
        let root = tree.new_with_children(taffy_style(grid), &[child]).unwrap();
        let unbounded = AvailableSpace::MaxContent;
        let space = Size {
            width: unbounded,
            height: unbounded,
        };
        tree.compute_layout(root, space).unwrap();
        assert_eq!(tree.layout(child).unwrap().location.x, 40.0);
    }

    // ---- the manager ----

    #[test]
    fn a_location_is_a_file_or_all_files_of_that_name() {
        let ui = Ui::new();
        let mut manager = StylesheetManager::default();
        let location = format!("{}.lss", StylesheetManager::theme("mc"));
        manager.register_builtin(location.clone(), ui.sheet("a { width: 1; }"));
        let builtin = manager.get(&location).unwrap();
        manager.reload(
            &ui.registry,
            [
                ("moda:lss/mc.lss".to_owned(), "b {} c {}".to_owned()),
                ("moda:lss/mc.txt".to_owned(), "d {}".to_owned()),
                ("moda:other/mc.lss".to_owned(), "d {}".to_owned()),
            ],
        );
        assert_eq!(manager.packs().collect::<Vec<_>>(), ["moda:lss/mc.lss"]);
        assert_eq!(
            manager.builtins().collect::<Vec<_>>(),
            ["ldlib2:lss/mc.lss"]
        );

        assert_eq!(manager.get(&location), Some(builtin));
        assert_eq!(manager.get("moda:lss/mc.lss").unwrap().name(), "lss/mc.lss");
        // Merged the built-in one first, and whichever the namespace.
        let merged = manager.get("whoever:lss/mc").unwrap();
        let selectors: Vec<_> = merged
            .rules()
            .iter()
            .map(|rule| rule.matcher.to_string())
            .collect();
        assert_eq!(selectors, ["a", "b", "c"]);
        assert_eq!(manager.merged("lss/mc.lss"), Some(merged));
        assert_eq!(manager.get("ldlib2:lss/ore"), None);

        assert!(manager.unregister_builtin(&location) && !manager.unregister_builtin(&location));
        assert_eq!(manager.get(&location), None);
    }

    #[test]
    fn a_reload_reaches_the_elements_through_the_sheet_they_have() {
        let ui = Ui::new();
        let mut manager = StylesheetManager::default();
        let file = |lss: &str| [("ldlib2:lss/mc.lss".to_owned(), lss.to_owned())];
        manager.reload(&ui.registry, file("a { width: 1; }"));
        let widget = ui.add(None, "a");
        ui.engine
            .add_stylesheet(manager.get("ldlib2:lss/mc").unwrap());
        ui.settle();
        manager.register_engine(&ui.engine);
        manager.register_engine(&StyleEngine::<Widget>::new(ui.animations.clone()));

        manager.reload(&ui.registry, file("a { width: 2; }"));
        assert_eq!(manager.engines.len(), 1);
        ui.settle();
        widget.expect(&[("width", json!("2px"))]);
        // The same text again leaves the rule there is, and that rule can still be taken away.
        manager.reload(&ui.registry, file("a { width: 2; }"));
        ui.settle();
        assert_eq!(widget.bag().candidates(P_WIDTH).len(), 1);
        ui.engine.clear_stylesheets();
        ui.settle();
        widget.expect(&[("width", Value::Null)]);

        // What is wrong with the new text is said, by the sheet and by the merged one.
        manager.reload(&ui.registry, file("a { wdith: 2; }"));
        let expected = [LssWarning::Property("wdith".to_owned())];
        for location in ["ldlib2:lss/mc.lss", "ldlib2:lss/mc"] {
            assert_eq!(manager.get(location).unwrap().warnings(), expected);
        }
        manager.reload(&ui.registry, file("a { width: 2; }"));
        assert_eq!(manager.get("ldlib2:lss/mc").unwrap().warnings(), []);
        manager.reload(&ui.registry, []);
        manager.unregister_engine(&ui.engine);
        assert!(manager.engines.is_empty());
    }
}
