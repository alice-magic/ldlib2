//! `gui.ui.layout` — from the layout properties to the solver, to the inspector, and out of Java's
//! save files.
//!
//! The solver is [`taffy`], as in Java, where it is a translation of the same crate. That leaves
//! little of the package, most of which stood between the style engine and the solver:
//!
//! | Java | Rust |
//! |---|---|
//! | `LayoutProperties` | the first entries of the table in [`properties`](super::style::properties) |
//! | `LayoutProperties.init()`, `TaffyLayoutStyle` | [`LayoutStyle::to_taffy`], which reads the properties when one of them changed, where Java has a listener and a setter for each |
//! | `LPARectData`, `LPRectData`, `LPSizeData` | the same: which of `margin-left`, `margin-horizontal`, `margin-all` and `margin` counts |
//! | `ModularUI.taffyTree` | a `LayoutTree`, private to the UI |
//! | `LayoutConfigParser` | [`build_configurator`] |
//! | `TaffyCodecs`, `YogaCodecs` | [`read_codec`] |
//!
//! # One table for two codecs
//!
//! What this crate saves is LSS text: `"50%"`, `"[start] 1fr auto"`. [`StyleValue::to_json`] writes it
//! and [`ValueKind::read`] reads it, and nothing here needs another way to write. What `TaffyCodecs`
//! is still good for is the files Java wrote, which spell a value out: `{"type": "PERCENT", "value":
//! 0.5}`. So [`read_codec`] is its table with LSS text on the right-hand side. The checks on that text
//! are then the only ones there are, among them the one that keeps a grid small enough for taffy.
//!
//! `YogaCodecs` collapses into it. Java kept that class, deprecated, only as the second choice when
//! `TaffyCodecs` could not read a file, from before it changed solvers. The two shapes cannot be
//! confused: Yoga's lengths have a `unit` where Taffy's have a `type`.
//!
//! # Deviations
//!
//! - A Yoga percentage in a margin, padding, gap or inset is a percentage. `LPA_STYLE_LENGTH_COMPAT_CODEC`
//!   makes `50%` a length of half a pixel.
//! - `flex-basis: content` is `auto`, which means the same while the element has no size of its own.
//!   taffy 0.9 does not have it.
//! - A grid area without a cell in it is left out. All that Java saved are: its codec writes the first
//!   row for all four lines. They cannot be recovered, and have to be written again.
//! - The icons for alignments, which turn with the flex direction, are textures and not here.
//!   `alignItemsNameMapper` and `alignContentNameMapper` are the keywords' own names.
//! - The inspector takes `min-content` and its likes for a margin, padding, gap or inset, and the
//!   solver ignores them there. Java's does not offer them.

use serde_json::{Map, Value};
use taffy::{
    AvailableSpace, GridTemplateArea, Layout, NodeId, Size, TaffyTree, TraversePartialTree,
};

use super::style::engine::LayoutStyle;
use super::style::properties::{PropertyId, PropertyRegistry as P};
use super::style::values::{MAX_GRID_LINES, StyleValue, ValueKind};
use super::widget::style_row;
use crate::configurator::core::{Configurator, ConfiguratorGroup, ConfiguratorKind};

// ---- the solver ----

/// Whether a property is one of `LayoutProperties`, which come first in the registry.
pub(super) fn is_layout_property(id: PropertyId) -> bool {
    id <= P::GRID_COLUMN
}

/// `ModularUI.taffyTree` — a node for every element of a UI, in the same order.
///
/// taffy panics on a node it does not have. The UI takes an element's node away when it removes it, so
/// none is left to ask about, and that is why this is not public.
pub(super) struct LayoutTree(TaffyTree);

impl Default for LayoutTree {
    /// Without rounding, as in Java: an element that is half a pixel in stays there.
    fn default() -> Self {
        let mut tree = TaffyTree::new();
        tree.disable_rounding();
        Self(tree)
    }
}

impl LayoutTree {
    /// `newLeaf` and `insertChildAtIndex`. Past the end is at the end.
    pub(super) fn insert(
        &mut self,
        style: &LayoutStyle,
        parent: Option<(NodeId, usize)>,
    ) -> Option<NodeId> {
        let node = self.0.new_leaf(style.to_taffy()).ok()?;
        if let Some((parent, index)) = parent {
            let index = index.min(self.0.child_count(parent));
            self.0.insert_child_at_index(parent, index, node).ok()?;
        }
        Some(node)
    }

    /// `remove`. What is in the node stays, and belongs to nothing.
    pub(super) fn remove(&mut self, node: NodeId) {
        // taffy would lay out the parent as if the child were still there.
        if let Some(parent) = self.0.parent(node) {
            self.mark_dirty(parent);
        }
        // None of these can fail in taffy 0.9: a bad node panics, and the header says why none is.
        let _ = self.0.remove(node);
    }

    /// The setters of `TaffyLayoutStyle`. The same style again changes nothing.
    pub(super) fn restyle(&mut self, node: NodeId, style: &LayoutStyle) {
        let style = style.to_taffy();
        if self.0.style(node).is_ok_and(|old| *old != style) {
            let _ = self.0.set_style(node, style);
        }
    }

    /// `setChildren`, with the children there are in another order.
    pub(super) fn reorder(&mut self, node: NodeId, children: &[NodeId]) {
        let _ = self.0.set_children(node, children);
    }

    /// `markDirty`, for a change of the space around the root.
    pub(super) fn mark_dirty(&mut self, node: NodeId) {
        let _ = self.0.mark_dirty(node);
    }

    /// `isDirty`.
    pub(super) fn is_dirty(&self, root: NodeId) -> bool {
        self.0.dirty(root).unwrap_or(false)
    }

    /// `computeLayout`.
    pub(super) fn compute(&mut self, root: NodeId, available: Size<AvailableSpace>) {
        let _ = self.0.compute_layout(root, available);
    }

    /// `getLayout`.
    pub(super) fn layout(&self, node: NodeId) -> Layout {
        self.0.layout(node).copied().unwrap_or_default()
    }
}

// ---- the inspector ----

/// A line of `LayoutConfigParser`.
enum Row {
    Property(PropertyId),
    Group(&'static str, &'static [Row]),
}

use Row::{Group, Property};

const ROWS: &[Row] = &[
    Property(P::DISPLAY),
    Property(P::LAYOUT_DIRECTION),
    Group(
        "property.flex.group",
        &[
            Property(P::FLEX),
            Property(P::FLEX_BASIS),
            Property(P::FLEX_GROW),
            Property(P::FLEX_SHRINK),
            Property(P::FLEX_DIRECTION),
            Property(P::FLEX_WRAP),
        ],
    ),
    Group(
        "property.grid.group",
        &[
            Property(P::GRID_TEMPLATE_ROWS),
            Property(P::GRID_TEMPLATE_COLUMNS),
            Property(P::GRID_TEMPLATE_AREAS),
            Property(P::GRID_AUTO_ROWS),
            Property(P::GRID_AUTO_COLUMNS),
            Property(P::GRID_AUTO_FLOW),
            Property(P::GRID_ROW),
            Property(P::GRID_COLUMN),
        ],
    ),
    Group(
        "property.position.group",
        &[
            Property(P::POSITION),
            Property(P::LEFT),
            Property(P::RIGHT),
            Property(P::TOP),
            Property(P::BOTTOM),
        ],
    ),
    Group(
        "property.spacing.group",
        &[
            // Here as well as in their groups, for these are the ones that are used.
            Property(P::MARGIN_ALL),
            Property(P::PADDING_ALL),
            Property(P::GAP_ALL),
            Group(
                "property.spacing.margin.group",
                &[
                    Property(P::MARGIN_LEFT),
                    Property(P::MARGIN_RIGHT),
                    Property(P::MARGIN_TOP),
                    Property(P::MARGIN_BOTTOM),
                    Property(P::MARGIN_VERTICAL),
                    Property(P::MARGIN_HORIZONTAL),
                    Property(P::MARGIN_ALL),
                ],
            ),
            Group(
                "property.spacing.padding.group",
                &[
                    Property(P::PADDING_LEFT),
                    Property(P::PADDING_RIGHT),
                    Property(P::PADDING_TOP),
                    Property(P::PADDING_BOTTOM),
                    Property(P::PADDING_VERTICAL),
                    Property(P::PADDING_HORIZONTAL),
                    Property(P::PADDING_ALL),
                ],
            ),
            Group(
                "property.spacing.gap.group",
                &[
                    Property(P::GAP_ROW),
                    Property(P::GAP_COLUMN),
                    Property(P::GAP_ALL),
                ],
            ),
        ],
    ),
    Group(
        "property.size.group",
        &[
            Property(P::WIDTH),
            Property(P::HEIGHT),
            Group(
                "property.size.min.group",
                &[Property(P::MIN_WIDTH), Property(P::MIN_HEIGHT)],
            ),
            Group(
                "property.size.max.group",
                &[Property(P::MAX_WIDTH), Property(P::MAX_HEIGHT)],
            ),
            Property(P::ASPECT_RATE),
            Property(P::OVERFLOW),
        ],
    ),
    Group(
        "property.align.group",
        &[
            Property(P::ALIGN_ITEMS),
            Property(P::ALIGN_SELF),
            Property(P::ALIGN_CONTENT),
            Property(P::JUSTIFY_CONTENT),
            Property(P::JUSTIFY_ITEMS),
            Property(P::JUSTIFY_SELF),
        ],
    ),
];

/// `LayoutConfigParser.buildConfigurator` — the layout properties, in groups.
pub fn build_configurator(style: &LayoutStyle, father: &mut ConfiguratorGroup) {
    fn add(rows: &[Row], style: &LayoutStyle, father: &mut ConfiguratorGroup) {
        for row in rows {
            match row {
                Property(id) => father.configurators.extend(style_row(style, *id)),
                Group(name, rows) => {
                    let mut group = ConfiguratorGroup::default();
                    add(rows, style, &mut group);
                    father.add(Configurator::new(*name, ConfiguratorKind::Group(group)));
                }
            }
        }
    }
    add(ROWS, style, father);
}

// ---- Java's files ----

/// The inline styles Java saved, as [`Style::load_json`](super::style::engine::Style::load_json)
/// takes them. What that can read already is left as it is.
pub fn from_java(registry: &P, saved: &Map<String, Value>) -> Map<String, Value> {
    let convert = |(name, value): (&String, &Value)| {
        let property = registry.by_name(name).and_then(|id| registry.get(id));
        let read = property
            .filter(|property| property.narrow(value).is_none())
            .and_then(|property| read_codec(property.kind(), value));
        let value = read.map_or_else(|| value.clone(), |value| value.to_json());
        (name.clone(), value)
    };
    saved.iter().map(convert).collect()
}

/// `TaffyCodecs` and `YogaCodecs` — a layout value as Java saved it. `None` when it is malformed, or
/// `kind` is not about layout.
///
/// Numbers alone in a [`ValueKind::OptionalFloat`], and the names of a [`ValueKind::Keyword`], are
/// the same in both, and [`ValueKind::read`] takes them.
pub fn read_codec(kind: ValueKind, saved: &Value) -> Option<StyleValue> {
    let text = match kind {
        ValueKind::Length => length(saved)?,
        ValueKind::LengthSize | ValueKind::DefiniteSize => lengths(saved, &["width", "height"])?,
        ValueKind::LengthRect => lengths(saved, &["top", "right", "bottom", "left"])?,
        ValueKind::GridLine => {
            let (start, end) = (saved.get("start")?, saved.get("end")?);
            format!("{} / {}", placement(start)?, placement(end)?)
        }
        ValueKind::GridTemplate => template(saved)?,
        ValueKind::GridAuto => tracks(saved.get("values")?)?,
        ValueKind::GridAreas => return areas(saved).map(StyleValue::GridAreas),
        _ => return None,
    };
    kind.read(&Value::String(text))
}

fn tag<'a>(saved: &'a Value, name: &str) -> Option<&'a str> {
    saved.get(name)?.as_str()
}

/// `LP_CODEC`, `LPA_CODEC`, `DIMENSION_CODEC`, `STYLE_LENGTH_CODEC` and `STYLE_SIZE_LENGTH_CODEC`.
/// Taffy has a half for `50%`, and Yoga fifty.
fn length(saved: &Value) -> Option<String> {
    if let Some(keyword) = saved.as_str() {
        let is_unset = keyword == "undefined";
        return Some(if is_unset { "auto" } else { keyword }.to_owned());
    }
    let value = saved
        .get("value")
        .map_or(Some(0.0), Value::as_f64)
        // Through the text of an `f32`, or a third is 33.33333432674408%.
        .map(|value| value as f32)?;
    let (unit, percent) = match tag(saved, "unit") {
        Some(unit) => (unit, value),
        None => (tag(saved, "type")?, value * 100.0),
    };
    Some(match unit {
        "LENGTH" | "POINT" => format!("{value}px"),
        "PERCENT" => format!("{percent}%"),
        "MIN_CONTENT" => "min-content".to_owned(),
        "MAX_CONTENT" => "max-content".to_owned(),
        "FIT_CONTENT" => "fit-content".to_owned(),
        "STRETCH" => "stretch".to_owned(),
        // `AUTO`, `UNDEFINED`, `CONTENT`, and `CALC`, which Java reads as this too.
        _ => "auto".to_owned(),
    })
}

/// `LP_SIZE_CODEC`, `DIMENSION_SIZE_CODEC` and `LPA_RECT_CODEC`.
fn lengths(saved: &Value, names: &[&str]) -> Option<String> {
    let lengths: Option<Vec<_>> = names.iter().map(|name| length(saved.get(name)?)).collect();
    Some(lengths?.join(" "))
}

/// `GRID_PLACEMENT_CODEC`.
fn placement(saved: &Value) -> Option<String> {
    let number = |name| saved.get(name).and_then(Value::as_i64).unwrap_or(0);
    Some(match tag(saved, "type")? {
        "LINE" => number("value").to_string(),
        "NAMED_LINE" => format!("{} {}", tag(saved, "lineName")?, number("nthIndex")),
        "SPAN" => format!("span {}", number("value")),
        "NAMED_SPAN" => format!("span {} {}", tag(saved, "lineName")?, number("value")),
        _ => "auto".to_owned(),
    })
}

/// `TRACK_SIZING_FUNCTION_CODEC`.
fn track(saved: &Value) -> Option<String> {
    Some(match tag(saved, "type").unwrap_or_default() {
        "FIXED" => length(saved.get("value")?)?,
        "FIT_CONTENT" => format!("fit-content({})", length(saved.get("limit")?)?),
        "FLEX" => format!("{}fr", saved.get("fr")?.as_f64()? as f32),
        "MINMAX" => {
            let (min, max) = (saved.get("min")?, saved.get("max")?);
            format!("minmax({}, {})", track(min)?, track(max)?)
        }
        "MIN_CONTENT" => "min-content".to_owned(),
        "MAX_CONTENT" => "max-content".to_owned(),
        _ => "auto".to_owned(),
    })
}

fn tracks(saved: &Value) -> Option<String> {
    let tracks: Option<Vec<_>> = saved.as_array()?.iter().map(track).collect();
    Some(tracks?.join(" "))
}

/// `GRID_TEMPLATE_CODEC`, `GRID_TEMPLATE_COMPONENT_CODEC`, `GRID_REPETITION_CODEC` and
/// `NAMED_GRID_LINE_CODEC`. The fourth list, `simples`, is in `repeats` as well.
fn template(saved: &Value) -> Option<String> {
    let component = |saved: &Value| {
        let Some(repeat) = saved.get("repeat") else {
            return track(saved.get("single")?);
        };
        let count = match tag(repeat, "type")? {
            "AUTO_FILL" => "auto-fill".to_owned(),
            "AUTO_FIT" => "auto-fit".to_owned(),
            _ => repeat.get("count")?.as_u64()?.to_string(),
        };
        Some(format!(
            "repeat({count}, {})",
            tracks(repeat.get("tracks")?)?
        ))
    };
    let components = saved.get("repeats")?.as_array()?;
    let names = saved.get("names")?.as_array()?;
    let mut parts = Vec::new();
    for at in 0..=components.len() {
        // A name has the number of components before it.
        let here = names
            .iter()
            .filter(|name| name.get("index").and_then(Value::as_u64) == Some(at as u64));
        for name in here {
            parts.push(format!("[{}]", tag(name, "name")?));
        }
        if let Some(saved) = components.get(at) {
            parts.push(component(saved)?);
        }
    }
    Some(parts.join(" "))
}

/// `GRID_TEMPLATE_AREAS_CODEC`.
fn areas(saved: &Value) -> Option<Vec<GridTemplateArea<String>>> {
    let area = |saved: &Value| {
        let line = |name| {
            let line = u16::try_from(saved.get(name)?.as_u64()?).ok()?;
            (1..=MAX_GRID_LINES).contains(&line).then_some(line)
        };
        let area = GridTemplateArea {
            name: tag(saved, "name")?.to_owned(),
            row_start: line("rowStart")?,
            row_end: line("rowEnd")?,
            column_start: line("columnStart")?,
            column_end: line("columnEnd")?,
        };
        let has_cells = area.row_start < area.row_end && area.column_start < area.column_end;
        has_cells.then_some(area)
    };
    Some(saved.as_array()?.iter().filter_map(area).collect())
}

#[cfg(test)]
mod tests {
    use super::super::widget::fixture::{Kit, boxes, restyle};
    use super::*;
    use crate::gui::ui::style::values::Length;
    use serde_json::json;
    use std::collections::BTreeSet;

    /// What a saved value is as LSS, or null when it cannot be read.
    fn read(kind: ValueKind, saved: Value) -> Value {
        read_codec(kind, &saved).map_or(Value::Null, |value| value.to_json())
    }

    #[test]
    fn lengths_are_read_as_java_saved_them() {
        for (saved, expected) in [
            (json!({"type": "LENGTH", "value": 12.5}), json!("12.5px")),
            (json!({"type": "PERCENT", "value": 0.5}), json!("50%")),
            (json!({"type": "PERCENT", "value": 0.333}), json!("33.3%")),
            (json!({"type": "LENGTH"}), json!("0px")),
            (json!({"type": "AUTO", "value": 3}), json!("auto")),
            (json!({"type": "MIN_CONTENT"}), json!("min-content")),
            (json!({"type": "MAX_CONTENT"}), json!("max-content")),
            (json!({"type": "FIT_CONTENT"}), json!("fit-content")),
            (json!({"type": "STRETCH"}), json!("stretch")),
            (json!({"type": "CONTENT"}), json!("auto")),
            (json!({"type": "CALC", "value": 1}), json!("auto")),
            // Before that, from Yoga.
            (json!("auto"), json!("auto")),
            (json!("undefined"), json!("auto")),
            (json!("max-content"), json!("max-content")),
            (json!({"unit": "POINT", "value": 7}), json!("7px")),
            (json!({"unit": "PERCENT", "value": 50}), json!("50%")),
            (json!({"unit": "UNDEFINED", "value": 0}), json!("auto")),
            // And from nobody.
            (json!({"value": 7}), json!(null)),
            (json!({"type": "LENGTH", "value": "x"}), json!(null)),
            (json!({"type": "LENGTH", "value": 1e300}), json!(null)),
            (json!([]), json!(null)),
        ] {
            assert_eq!(read(ValueKind::Length, saved.clone()), expected, "{saved}");
        }
    }

    #[test]
    fn composites_are_read_as_java_saved_them() {
        let px = |value: i32| json!({"type": "LENGTH", "value": value});
        let sides =
            json!({"left": px(1), "right": px(2), "top": px(3), "bottom": {"type": "AUTO"}});
        assert_eq!(
            read(ValueKind::LengthRect, sides),
            json!("3px 2px auto 1px")
        );
        assert_eq!(
            read(ValueKind::LengthRect, json!({"left": px(1)})),
            json!(null)
        );
        let size = json!({"width": px(4), "height": {"type": "PERCENT", "value": 0.25}});
        assert_eq!(
            read(ValueKind::DefiniteSize, size.clone()),
            json!("4px 25%")
        );
        assert_eq!(read(ValueKind::LengthSize, size), json!("4px 25%"));
        let auto = json!({"width": px(4), "height": {"type": "AUTO"}});
        assert_eq!(read(ValueKind::DefiniteSize, auto.clone()), json!(null));
        assert_eq!(read(ValueKind::LengthSize, auto), json!("4px auto"));
        assert_eq!(
            read(ValueKind::Color, px(1)),
            json!(null),
            "not about layout"
        );
    }

    #[test]
    fn grids_are_read_as_java_saved_them() {
        let auto = json!({"type": "AUTO", "value": 0, "nthIndex": 0});
        let line = |start: Value| read(ValueKind::GridLine, json!({"start": start, "end": auto}));
        for (start, expected) in [
            (auto.clone(), json!("auto")),
            (json!({"type": "LINE", "value": -2}), json!("-2")),
            (json!({"type": "SPAN", "value": 3}), json!("span 3")),
            (
                json!({"type": "NAMED_LINE", "lineName": "main", "nthIndex": 2}),
                json!("main 2"),
            ),
            (
                json!({"type": "NAMED_LINE", "lineName": "main", "nthIndex": 0}),
                json!("main"),
            ),
            (
                json!({"type": "NAMED_SPAN", "lineName": "main", "value": 2}),
                json!("span main 2"),
            ),
            (json!({"type": "NAMED_LINE"}), json!(null)),
            (json!({"type": "SPAN", "value": 99_999_999}), json!(null)),
        ] {
            assert_eq!(line(start.clone()), expected, "{start}");
        }

        let fixed = json!({"type": "FIXED", "value": {"type": "LENGTH", "value": 40}});
        let flex = json!({"type": "FLEX", "fr": 1.5});
        let fit = json!({"type": "FIT_CONTENT", "limit": {"type": "PERCENT", "value": 0.5}});
        let minmax = json!({"type": "MINMAX", "min": {"type": "MIN_CONTENT"}, "max": flex});
        let tracks = json!([fixed, flex, fit, minmax, {"type": "MAX_CONTENT"}, {"type": "AUTO"}]);
        assert_eq!(
            read(ValueKind::GridAuto, json!({"values": tracks})),
            json!("40px 1.5fr fit-content(50%) minmax(min-content, 1.5fr) max-content auto")
        );
        assert_eq!(read(ValueKind::GridAuto, json!({"values": []})), json!(""));

        let single = json!({"type": "SINGLE", "single": fixed});
        let repeat = |kind: &str, count: u64| {
            let repeat = json!({"type": kind, "count": count, "tracks": [fixed, flex]});
            json!({"type": "REPEAT", "repeat": repeat})
        };
        let template = |repeats: Value, names: Value| {
            let saved = json!({"simples": [fixed], "repeats": repeats, "names": names});
            read(ValueKind::GridTemplate, saved)
        };
        let names = json!([
            {"name": "start", "index": 0},
            {"name": "main", "index": 1},
            {"name": "end", "index": 2},
        ]);
        assert_eq!(
            template(json!([single, repeat("COUNT", 2)]), names),
            json!("[start] 40px [main] repeat(2, 40px 1.5fr) [end]")
        );
        assert_eq!(
            template(json!([repeat("AUTO_FILL", 0)]), json!([])),
            json!("repeat(auto-fill, 40px 1.5fr)")
        );
        assert_eq!(template(json!([]), json!([])), json!(""));
        assert_eq!(
            template(json!([repeat("COUNT", 60_000)]), json!([])),
            json!(null)
        );
    }

    #[test]
    fn areas_without_cells_are_left_out() {
        let area = |name: &str, [top, bottom, left, right]: [i64; 4]| {
            json!({
                "name": name,
                "rowStart": top,
                "rowEnd": bottom,
                "columnStart": left,
                "columnEnd": right,
            })
        };
        let saved = json!([
            area("head", [1, 2, 1, 3]),
            // What Java writes for `head`: its first row four times.
            area("java", [1, 1, 1, 1]),
            area("zero", [0, 1, 1, 2]),
            area("far", [1, 2, 1, 70_000]),
            area("side", [2, 3, 1, 2]),
        ]);
        let expected = json!("\"head head\" \"side .\"");
        assert_eq!(read(ValueKind::GridAreas, saved), expected);
        assert_eq!(read(ValueKind::GridAreas, json!({})), json!(null));
    }

    #[test]
    fn an_element_java_saved_is_laid_out() {
        let kit = Kit::new();
        let px = |value: f32| json!({"type": "LENGTH", "value": value});
        let fixed =
            |value: f32| json!({"type": "SINGLE", "single": {"type": "FIXED", "value": px(value)}});
        let root = kit.elements.decode(&json!({
            "type": "element",
            "data": {
                "id": "root",
                "inline": {
                    "display": "GRID",
                    "width": px(100.0),
                    "height": {"unit": "PERCENT", "value": 50},
                    "padding": {"left": px(5.0), "right": px(5.0), "top": px(2.0), "bottom": px(0.0)},
                    "gap": {"width": px(4.0), "height": px(1.0)},
                    "grid-template-columns": {
                        "simples": [], "repeats": [fixed(30.0), fixed(20.0)], "names": [],
                    },
                    "opacity": 0.5,
                },
                "children": [
                    {"index": 0, "type": "element", "data": {"id": "a", "inline": {"height": px(8.0)}}},
                    {"index": 1, "type": "element", "data": {"id": "b", "inline": {"flex-grow": "undefined"}}},
                ],
            },
        }));
        let ui = kit.run(&root, 100, 80, "");
        assert_eq!(
            boxes(&ui.elements()),
            ["root: 0 20 100 40", "a: 5 22 30 8", "b: 39 22 20 8"]
        );
        assert_eq!(root.style().opacity(), 0.5);
        // Saved again it is in this crate's own form, which needs no table.
        assert_eq!(root.save()["inline"]["height"], json!("50%"));
        let again = kit.elements.copy(&root);
        assert_eq!(again.encode(), root.encode());
    }

    /// `StretchInIntrinsicLayoutTest` — a label without a width of its own, in a container that is as
    /// large as its content, keeps the one it was stretched to when the container is laid out again.
    #[test]
    fn a_stretched_label_keeps_its_width_when_its_container_is_laid_out_again() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let container = kit.child(&root, "container", "min-width: 100");
        let selector = kit.child(&container, "", "height: 14");
        let display = kit.child(
            &selector,
            "",
            "flex-direction: row; width: 100%; height: 100%",
        );
        let preview = kit.child(&display, "preview", "flex: 1; height: 100%");
        let label = kit.child(&preview, "label", "height: 9");
        let ui = kit.run(&root, 300, 200, "");
        assert_eq!(label.size().x, 100.0);
        restyle(&container, "padding-top: 1");
        ui.settle();
        assert_eq!((preview.size().x, label.size().x), (100.0, 100.0));
    }

    #[test]
    fn every_layout_property_is_in_the_inspector() {
        let kit = Kit::new();
        let element = kit.element("", "");
        let mut father = ConfiguratorGroup::default();
        build_configurator(&element.layout(), &mut father);
        let names = father.configurators.iter().map(|row| row.name.as_str());
        assert_eq!(
            names.collect::<Vec<_>>(),
            [
                "property.display",
                "property.layout-direction",
                "property.flex.group",
                "property.grid.group",
                "property.position.group",
                "property.spacing.group",
                "property.size.group",
                "property.align.group",
            ]
        );

        fn collect(group: &ConfiguratorGroup, found: &mut BTreeSet<String>) {
            for row in &group.configurators {
                match row.as_group() {
                    Some(group) => collect(group, found),
                    None => {
                        found.insert(row.name.clone());
                    }
                }
            }
        }
        let mut found = BTreeSet::new();
        collect(&father, &mut found);
        let layout = element.layout();
        let missing = layout.properties().filter(|(id, property)| {
            assert!(is_layout_property(*id));
            !found.contains(&property.config_name())
        });
        let missing: Vec<_> = missing.map(|(_, property)| property.name()).collect();
        assert_eq!(missing, ["margin", "padding", "gap"], "their sides are");
        assert!(!is_layout_property(P::BACKGROUND));
    }

    #[test]
    fn a_row_offers_what_the_property_allows() {
        let kit = Kit::new();
        let element = kit.element("", "");
        let layout = element.layout();
        let edit = |id, value: Value| {
            let row = style_row(&layout, id).unwrap();
            row.as_value().unwrap().edit(value).is_some()
        };
        assert!(edit(P::ALIGN_ITEMS, json!("center")));
        assert!(!edit(P::ALIGN_ITEMS, json!("baseline")), "not offered");
        assert!(edit(P::FLEX_GROW, json!(2)));
        assert!(edit(P::GRID_ROW, json!("1 / span 2")));
        assert!(!edit(P::GRID_ROW, json!("0")));
        assert!(edit(P::MARGIN_ALL, json!("5")));
        let inline = element.save()["inline"].clone();
        assert_eq!(
            inline,
            json!({
                "align-items": "center",
                "flex-grow": 2.0,
                "grid-row": "1 / span 2",
                "margin-all": "5px",
            })
        );
        assert_eq!(layout.own(P::MARGIN_ALL), Some(Length::Px(5.0).into()));
    }
}
