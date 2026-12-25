//! What `StructuredTagEditor` does to its tag — adding, renaming, converting and taking away entries, and
//! which of them are unfolded and picked out.
//!
//! In Java all of this is in the widget, and in the closures of its rows. Here a [`TagTree`] is a tag and
//! nothing else, and [`tag_editor`](super::tag_editor) shows its [`rows`](TagTree::rows).
//!
//! # `TagKind`
//!
//! A tag is a [`Value`], which has seven kinds where NBT has thirteen. `byte`, `short`, `int` and `long` are
//! [`TagKind::Integer`], `float` and `double` are [`TagKind::Decimal`], and the three arrays are lists, as
//! [`utils::tag`](crate::utils::tag) has it. That is why the twelve methods that set, insert and remove an
//! element of an array are gone. A boolean is one, and not a byte that happens to be 0 or 1. Null is no tag
//! at all, `EndTag`, which a file someone else wrote may have where an entry should be.
//!
//! # Deviations
//!
//! - A [`TagPath`] is a list of keys and indices. In Java it is text, `$.a[0]`, in which a key with a dot or
//!   a bracket in it leads somewhere else.
//! - What is unfolded and picked out stays with its entry when that is renamed, or one before it in a list
//!   is taken away. In Java it is whatever has that path afterwards.
//! - Adding to a list that is empty takes a kind. In one that is not it is that of the first element, as
//!   NBT has only lists of one kind.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

/// `TagKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagKind {
    /// `END` — nothing.
    End,
    /// `BOOLEAN`.
    Boolean,
    /// `BYTE`, `SHORT`, `INT` and `LONG`.
    Integer,
    /// `FLOAT` and `DOUBLE`.
    Decimal,
    /// `STRING`.
    String,
    /// `LIST`, and the three arrays.
    List,
    /// `COMPOUND`.
    Compound,
}

impl TagKind {
    /// `values()`.
    pub const ALL: [Self; 7] = [
        Self::End,
        Self::Boolean,
        Self::Integer,
        Self::Decimal,
        Self::String,
        Self::List,
        Self::Compound,
    ];

    /// `displayName`.
    pub fn name(self) -> &'static str {
        match self {
            Self::End => "End",
            Self::Boolean => "Boolean",
            Self::Integer => "Integer",
            Self::Decimal => "Decimal",
            Self::String => "String",
            Self::List => "List",
            Self::Compound => "Compound",
        }
    }

    /// `kindOf`.
    pub fn of(tag: &Value) -> Self {
        match tag {
            Value::Null => Self::End,
            Value::Bool(_) => Self::Boolean,
            Value::Number(number) if number.is_f64() => Self::Decimal,
            Value::Number(_) => Self::Integer,
            Value::String(_) => Self::String,
            Value::Array(_) => Self::List,
            Value::Object(_) => Self::Compound,
        }
    }

    /// `defaultTag`.
    pub fn default_tag(self) -> Value {
        match self {
            Self::End => Value::Null,
            Self::Boolean => json!(false),
            Self::Integer => json!(0),
            Self::Decimal => json!(0.0),
            Self::String => json!(""),
            Self::List => json!([]),
            Self::Compound => Value::Object(Map::new()),
        }
    }

    /// `convertTag` — `tag` if it is of this kind, or else a new one that is.
    fn convert(self, tag: &Value) -> Value {
        if Self::of(tag) == self {
            tag.clone()
        } else {
            self.default_tag()
        }
    }
}

/// One step into a tag.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PathStep {
    /// Of a compound.
    Key(String),
    /// Of a list.
    Index(usize),
}

/// Where in a tag an entry is. The tag itself has the empty one, `ROOT_PATH`. In the order of the rows.
pub type TagPath = Vec<PathStep>;

/// A row of the editor.
#[derive(Clone, Debug, PartialEq)]
pub struct TagRow {
    /// Where it is.
    pub path: TagPath,
    /// What it is.
    pub kind: TagKind,
    /// How many entries it has, if it can have any.
    pub count: Option<usize>,
    /// Whether they have rows.
    pub is_expanded: bool,
}

impl TagRow {
    /// `isExpandable`.
    pub fn is_expandable(&self) -> bool {
        self.count.is_some_and(|count| count > 0)
    }

    /// `tagSummary`.
    pub fn summary(&self) -> String {
        match (self.kind, self.count) {
            (TagKind::Compound, Some(count)) => format!("{count} entries"),
            (_, Some(count)) => format!("{count} elements"),
            _ => String::new(),
        }
    }
}

/// A tag while it is edited.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TagTree {
    value: Value,
    /// `expandedPaths`.
    expanded: BTreeSet<TagPath>,
    /// `selectedPaths`.
    selected: BTreeSet<TagPath>,
    /// `lastSelectedPath` — where a selection with shift starts.
    anchor: Option<TagPath>,
}

impl TagTree {
    /// `getValue`.
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// `setValue`. What was unfolded stays so where there still is something.
    pub fn set_value(&mut self, value: Value) {
        self.value = value;
        self.forget_missing();
    }

    /// `findPath`.
    pub fn get(&self, path: &[PathStep]) -> Option<&Value> {
        path.iter().try_fold(&self.value, |tag, step| match step {
            PathStep::Key(key) => tag.as_object()?.get(key),
            PathStep::Index(index) => tag.as_array()?.get(*index),
        })
    }

    fn get_mut(&mut self, path: &[PathStep]) -> Option<&mut Value> {
        path.iter()
            .try_fold(&mut self.value, |tag, step| match step {
                PathStep::Key(key) => tag.as_object_mut()?.get_mut(key),
                PathStep::Index(index) => tag.as_array_mut()?.get_mut(*index),
            })
    }

    /// `replacePath`. False when there is nothing at `path`.
    pub fn set(&mut self, path: &[PathStep], tag: Value) -> bool {
        let place = self.get_mut(path);
        let is_there = place.is_some();
        if let Some(place) = place {
            *place = tag;
        }
        is_there
    }

    // ---- rows ----

    /// `addRows` — the tag, and under everything that is unfolded what is in it.
    pub fn rows(&self) -> Vec<TagRow> {
        let mut rows = Vec::new();
        self.add_rows(&self.value, Vec::new(), &mut rows);
        rows
    }

    fn add_rows(&self, tag: &Value, path: TagPath, rows: &mut Vec<TagRow>) {
        let inner = |step| {
            let mut path = path.clone();
            path.push(step);
            path
        };
        let children: Vec<(TagPath, &Value)> = match tag {
            Value::Object(tag) => {
                let keys = tag.iter();
                keys.map(|(key, tag)| (inner(PathStep::Key(key.clone())), tag))
                    .collect()
            }
            Value::Array(tags) => {
                let tags = tags.iter().enumerate();
                tags.map(|(index, tag)| (inner(PathStep::Index(index)), tag))
                    .collect()
            }
            _ => Vec::new(),
        };
        let kind = TagKind::of(tag);
        let has_children = matches!(kind, TagKind::List | TagKind::Compound);
        let is_expanded = self.is_expanded(&path);
        rows.push(TagRow {
            path,
            kind,
            count: has_children.then_some(children.len()),
            is_expanded,
        });
        if is_expanded {
            for (path, tag) in children {
                self.add_rows(tag, path, rows);
            }
        }
    }

    /// `isExpanded`.
    pub fn is_expanded(&self, path: &[PathStep]) -> bool {
        self.expanded.contains(path)
    }

    /// `setExpanded`. One that is not there yet is unfolded once it is. False when it was so already.
    pub fn set_expanded(&mut self, path: &[PathStep], is_expanded: bool) -> bool {
        if is_expanded {
            self.expanded.insert(path.to_vec())
        } else {
            self.expanded.remove(path)
        }
    }

    // ---- selecting ----

    /// Whether the row there is picked out.
    pub fn is_selected(&self, path: &[PathStep]) -> bool {
        self.selected.contains(path)
    }

    /// `selectedPaths`, from top to bottom.
    pub fn selected(&self) -> impl Iterator<Item = &TagPath> {
        self.selected.iter()
    }

    /// `selectPath` — what a click does. With ctrl it adds a row or takes one away, and with shift it goes
    /// from the last one that was clicked to this.
    pub fn select(&mut self, path: &[PathStep], has_shift: bool, has_ctrl: bool) {
        if let Some(anchor) = self.anchor.clone().filter(|_| has_shift) {
            let (from, to) = (path.min(&anchor).to_vec(), path.max(&anchor).to_vec());
            let rows = self.rows().into_iter().map(|row| row.path);
            self.selected = rows.filter(|path| (&from..=&to).contains(&path)).collect();
            return;
        }
        let was_selected = has_ctrl && self.selected.remove(path);
        if !has_ctrl {
            self.selected.clear();
        }
        if !was_selected {
            self.selected.insert(path.to_vec());
        }
        self.anchor = Some(path.to_vec());
    }

    /// Whether a command for the row at `path` is for all that are picked out, of which it is one.
    pub fn is_one_of_several(&self, path: &[PathStep]) -> bool {
        self.selected.len() > 1 && self.is_selected(path)
    }

    // ---- edits ----

    /// `addCompoundChild` and `addListElement` — a new entry in the compound or at the end of the list at
    /// `path`, and where it is. It is picked out, and what it is in unfolded. In a compound it has a name
    /// that nothing there has, for the user to replace.
    pub fn add(&mut self, path: &[PathStep], kind: TagKind) -> Option<TagPath> {
        let step = match self.get_mut(path)? {
            Value::Object(tag) => {
                let base = format!("new_{}", kind.name().to_lowercase());
                let names = (1..).map(|index| format!("{base}_{index}"));
                let mut names = std::iter::once(base.clone()).chain(names);
                let name = names.find(|name| !tag.contains_key(name))?;
                tag.insert(name.clone(), kind.default_tag());
                PathStep::Key(name)
            }
            Value::Array(tags) => {
                let kind = tags.first().map_or(kind, TagKind::of);
                tags.push(kind.default_tag());
                PathStep::Index(tags.len() - 1)
            }
            _ => return None,
        };
        let mut added = path.to_vec();
        added.push(step);
        self.expanded.insert(path.to_vec());
        self.select(&added, false, false);
        Some(added)
    }

    /// `removePath`. False for the tag itself, and when there is nothing at `path`.
    pub fn remove(&mut self, path: &[PathStep]) -> bool {
        let Some((step, parent)) = path.split_last().filter(|_| self.get(path).is_some()) else {
            return false;
        };
        match (self.get_mut(parent), step) {
            (Some(Value::Object(tag)), PathStep::Key(key)) => {
                tag.remove(key);
            }
            (Some(Value::Array(tags)), PathStep::Index(index)) => {
                tags.remove(*index);
            }
            _ => return false,
        }
        let depth = parent.len();
        self.move_marks(|other| {
            if other.starts_with(path) {
                return None;
            }
            // Those after it in the list move up.
            let mut other = other.clone();
            if other.starts_with(parent)
                && let (Some(PathStep::Index(at)), PathStep::Index(gone)) =
                    (other.get_mut(depth), step)
                && *at > *gone
            {
                *at -= 1;
            }
            Some(other)
        });
        true
    }

    /// `deleteSelectedPaths` — all but the tag itself. False when there was nothing to take away.
    pub fn remove_selected(&mut self) -> bool {
        let mut has_removed = false;
        // The last first, so that those before it stay where they are.
        while let Some(path) = self.selected.pop_last() {
            has_removed |= self.remove(&path);
        }
        self.anchor = None;
        has_removed
    }

    /// `isRenameValid` — whether the entry at `path` can have that name.
    pub fn can_rename(&self, path: &[PathStep], name: &str) -> bool {
        let Some((PathStep::Key(key), parent)) = path.split_last() else {
            return false;
        };
        let siblings = self.get(parent).and_then(Value::as_object);
        let is_free = |tag: &Map<String, Value>| {
            tag.contains_key(key) && (key == name || !tag.contains_key(name))
        };
        !name.trim().is_empty() && siblings.is_some_and(is_free)
    }

    /// `renameCompoundKey` — gives the entry at `path` another name, and picks it out. Where it is now, or
    /// `None` when it cannot have that.
    pub fn rename(&mut self, path: &[PathStep], name: &str) -> Option<TagPath> {
        if !self.can_rename(path, name) {
            return None;
        }
        let (step, parent) = path.split_last()?;
        let PathStep::Key(key) = step else {
            return None;
        };
        let tag = self.get_mut(parent)?.as_object_mut()?;
        let value = tag.remove(key)?;
        tag.insert(name.to_owned(), value);
        let step = PathStep::Key(name.to_owned());
        let mut renamed = path.to_vec();
        renamed.splice(parent.len().., [step]);
        self.move_marks(|other| {
            let rest = other.strip_prefix(path);
            Some(rest.map_or_else(|| other.clone(), |rest| [&renamed, rest].concat()))
        });
        self.select(&renamed, false, false);
        Some(renamed)
    }

    /// `setType` — makes the tag at `path` one of that kind. What it was is gone, unless it is one already.
    /// An element of a list takes the others along: see [`Self::convert_elements`]. False when there is
    /// nothing at `path`.
    pub fn convert(&mut self, path: &[PathStep], kind: TagKind) -> bool {
        if let Some((PathStep::Index(_), parent)) = path.split_last()
            && self.get(path).is_some_and(|tag| TagKind::of(tag) != kind)
        {
            return self.convert_elements(parent, kind);
        }
        let Some(tag) = self.get_mut(path) else {
            return false;
        };
        *tag = kind.convert(tag);
        self.forget_missing();
        true
    }

    /// `convertSelectedPaths`.
    pub fn convert_selected(&mut self, kind: TagKind) -> bool {
        let selected: Vec<_> = self.selected.iter().rev().cloned().collect();
        let converted = selected.iter().filter(|path| self.convert(path, kind));
        converted.count() > 0
    }

    /// `changeListElementType` — makes every element of the list at `path` one of that kind. False when
    /// there is no list.
    pub fn convert_elements(&mut self, path: &[PathStep], kind: TagKind) -> bool {
        let Some(Value::Array(tags)) = self.get_mut(path) else {
            return false;
        };
        for tag in tags {
            *tag = kind.convert(tag);
        }
        self.forget_missing();
        true
    }

    // ---- marks ----

    /// Says where everything unfolded or picked out went.
    fn move_marks(&mut self, moved: impl Fn(&TagPath) -> Option<TagPath>) {
        self.expanded = self.expanded.iter().filter_map(&moved).collect();
        self.selected = self.selected.iter().filter_map(&moved).collect();
        self.anchor = self.anchor.as_ref().and_then(moved);
    }

    /// `selectedPaths.retainAll(visiblePaths)`.
    fn forget_missing(&mut self) {
        let selected = std::mem::take(&mut self.selected);
        let kept = selected.into_iter().filter(|path| self.get(path).is_some());
        self.selected = kept.collect();
        self.anchor
            .take_if(|anchor| !self.selected.contains(anchor));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(value: Value) -> TagTree {
        let mut tree = TagTree::default();
        tree.set_value(value);
        tree
    }

    /// `a/0/b` as a path.
    fn path(text: &str) -> TagPath {
        let steps = text.split('/').filter(|step| !step.is_empty());
        let step = |step: &str| match step.parse() {
            Ok(index) => PathStep::Index(index),
            Err(_) => PathStep::Key(step.to_owned()),
        };
        steps.map(step).collect()
    }

    fn text(path: &TagPath) -> String {
        let step = |step: &PathStep| match step {
            PathStep::Key(key) => key.clone(),
            PathStep::Index(index) => index.to_string(),
        };
        path.iter().map(step).collect::<Vec<_>>().join("/")
    }

    fn selected(tree: &TagTree) -> Vec<String> {
        tree.selected().map(text).collect()
    }

    #[test]
    fn rows_are_there_for_what_is_unfolded() {
        let mut tree = tree(json!({ "a": [1, 2.5], "b": {}, "gone": null, "s": "x", "t": true }));
        assert_eq!(tree.rows().len(), 1);
        tree.set_expanded(&[], true);
        tree.set_expanded(&path("a"), true);
        assert!(!tree.set_expanded(&path("a"), true), "it is already");
        tree.set_expanded(&path("b"), true);
        let rows: Vec<_> = tree
            .rows()
            .iter()
            .map(|row| format!("{} {:?} {}", text(&row.path), row.kind, row.summary()))
            .collect();
        assert_eq!(
            rows,
            [
                " Compound 5 entries",
                "a List 2 elements",
                "a/0 Integer ",
                "a/1 Decimal ",
                "b Compound 0 entries",
                "gone End ",
                "s String ",
                "t Boolean ",
            ]
        );
        assert!(!tree.rows()[4].is_expandable(), "nothing is in it");
    }

    #[test]
    fn entries_are_added_with_a_name_of_their_own() {
        let mut tree = tree(json!({ "new_integer": 5 }));
        assert_eq!(tree.add(&[], TagKind::Integer), Some(path("new_integer_1")));
        assert_eq!(tree.add(&[], TagKind::Integer), Some(path("new_integer_2")));
        assert_eq!(selected(&tree), ["new_integer_2"]);
        let list = tree.add(&[], TagKind::List).unwrap();
        assert_eq!(tree.add(&list, TagKind::String), Some(path("new_list/0")));
        let next = tree.add(&list, TagKind::Compound);
        assert_eq!(next, Some(path("new_list/1")), "of the kind it has");
        assert_eq!(
            *tree.value(),
            json!({
                "new_integer": 5, "new_integer_1": 0, "new_integer_2": 0, "new_list": ["", ""]
            })
        );
        assert!(tree.is_expanded(&[]) && tree.is_expanded(&list));
        assert_eq!(tree.add(&path("new_integer"), TagKind::Integer), None);
        assert_eq!(tree.add(&path("nowhere"), TagKind::Integer), None);
        assert_eq!(tree.add(&path("new_list/9"), TagKind::Integer), None);
    }

    #[test]
    fn an_entry_gets_another_name_that_is_free() {
        let mut tree = tree(json!({ "a": { "x": [1] }, "b": 2 }));
        tree.set_expanded(&path("a"), true);
        tree.set_expanded(&path("a/x"), true);
        for name in ["b", "", "  "] {
            assert!(!tree.can_rename(&path("a"), name), "{name:?}");
            assert_eq!(tree.rename(&path("a"), name), None);
        }
        assert_eq!(tree.rename(&path("a"), "a"), Some(path("a")), "its own");
        assert_eq!(tree.rename(&path("a"), "z.[1]"), Some(path("z.[1]")));
        assert_eq!(*tree.value(), json!({ "b": 2, "z.[1]": { "x": [1] } }));
        assert_eq!(selected(&tree), ["z.[1]"]);
        assert!(tree.is_expanded(&path("z.[1]/x")) && !tree.is_expanded(&path("a")));
        assert_eq!(tree.get(&path("z.[1]/x/0")), Some(&json!(1)));
        assert_eq!(tree.rename(&path("z.[1]/x/0"), "c"), None, "it has no name");
        assert_eq!(tree.rename(&path("gone"), "c"), None);
        assert_eq!(tree.rename(&[], "c"), None);
    }

    #[test]
    fn what_is_taken_away_leaves_the_others_as_they_were() {
        let mut tree = tree(json!({ "l": [[0], [1], [2], [3]], "k": 1 }));
        for index in 0..4 {
            tree.set_expanded(&path(&format!("l/{index}")), index != 2);
        }
        tree.select(&path("l/3"), false, false);
        assert!(tree.remove(&path("l/1")));
        assert_eq!(tree.value()["l"], json!([[0], [2], [3]]));
        let unfolded = [0, 1, 2].map(|index| tree.is_expanded(&path(&format!("l/{index}"))));
        assert_eq!(unfolded, [true, false, true]);
        assert_eq!(selected(&tree), ["l/2"]);
        for nowhere in ["", "l/3", "x", "k/0", "l/k"] {
            assert!(!tree.remove(&path(nowhere)), "{nowhere}");
        }
        assert!(tree.remove(&path("k")));
        assert_eq!(*tree.value(), json!({ "l": [[0], [2], [3]] }));
    }

    #[test]
    fn several_are_picked_out_and_taken_away() {
        let mut tree = tree(json!({ "a": 1, "b": [1, 2, 3], "c": 3, "d": 4 }));
        tree.set_expanded(&[], true);
        tree.set_expanded(&path("b"), true);
        tree.select(&path("a"), false, false);
        tree.select(&path("b/1"), true, false);
        assert_eq!(selected(&tree), ["a", "b", "b/0", "b/1"]);
        tree.select(&[], true, false);
        assert_eq!(
            selected(&tree),
            ["", "a"],
            "the other way, from the same one"
        );
        tree.select(&path("b/2"), false, false);
        tree.select(&path("b/0"), false, true);
        tree.select(&path("d"), false, true);
        tree.select(&path("c"), false, true);
        tree.select(&path("c"), false, true);
        assert_eq!(selected(&tree), ["b/0", "b/2", "d"]);
        assert!(tree.is_one_of_several(&path("d")) && !tree.is_one_of_several(&path("a")));
        assert!(tree.remove_selected());
        assert_eq!(*tree.value(), json!({ "a": 1, "b": [2], "c": 3 }));
        assert!(!tree.remove_selected(), "nothing is picked out");

        tree.select(&[], false, false);
        assert!(!tree.remove_selected(), "the tag itself stays");
        // One, and what it is in.
        tree.select(&path("b"), false, false);
        tree.select(&path("b/0"), false, true);
        assert!(tree.remove_selected());
        assert_eq!(*tree.value(), json!({ "a": 1, "c": 3 }));
    }

    #[test]
    fn a_tag_becomes_one_of_another_kind() {
        let mut tree = tree(json!({ "n": 5, "gone": null, "l": [1, 2] }));
        assert!(tree.convert(&path("n"), TagKind::Integer));
        assert_eq!(tree.value()["n"], json!(5), "it was one");
        assert!(tree.convert(&path("n"), TagKind::String));
        assert!(tree.convert(&path("gone"), TagKind::Compound));
        assert!(tree.convert(&path("l/1"), TagKind::Boolean));
        assert_eq!(
            *tree.value(),
            json!({ "n": "", "gone": {}, "l": [false, false] }),
            "a list is of one kind"
        );
        assert!(!tree.convert(&path("nowhere"), TagKind::String));
        assert!(!tree.convert_elements(&path("n"), TagKind::String));

        tree.select(&path("l/0"), false, false);
        tree.select(&path("n"), false, true);
        assert!(tree.convert_selected(TagKind::Decimal));
        assert_eq!(tree.value()["l"], json!([0.0, 0.0]));
        assert_eq!(tree.value()["n"], json!(0.0));
        assert!(tree.convert(&[], TagKind::List));
        assert_eq!((tree.value(), selected(&tree).len()), (&json!([]), 0));
        for kind in TagKind::ALL {
            assert_eq!(TagKind::of(&kind.default_tag()), kind);
        }
    }
}
