//! `utils.TagBuilder` and `utils.TagUtils` — building, addressing and diffing save data.
//!
//! A `CompoundTag` is a [`Map<String, Value>`] here and a `ListTag` is a `Vec<Value>`, because
//! [`serde_json::Value`] is the crate's one value representation.
//!
//! # What collapsed
//!
//! `TagBuilder.Compound` has fifteen `add` overloads, one per tag type. `impl Into<Value>` is all of
//! them. What is left of the class is the one thing `json!` cannot do: skip an absent value instead
//! of writing it, which `ShaderTexture` and `UITemplateElement` both rely on. A `UUID` goes in as
//! its string, which is how the rest of the crate already writes one.
//!
//! `TagBuilder.List` is gone. A `Vec<Value>` already has `push`, `extend` and `collect`, and the
//! `addCompound(key, builder -> …)` callbacks are an ordinary nested expression.
//!
//! `getTagExtended(tag, key, create)` is gone too: its only effect was to leave empty parents behind
//! while reading, and nothing calls it with `true`. The default-value overload is `unwrap_or`.
//!
//! # Deviations
//!
//! - A boolean stays a boolean. NBT has none, so the Java stores a byte.
//! - A JSON list may mix types, where `ListTag` throws on the second one.
//! - JSON has no typed arrays, so `byte[]`, `int[]` and `long[]` are lists. [`TagUtils::get_differences`]
//!   therefore compares them element by element, where the Java reports an `IntArrayTag` whole.
//! - JSON cannot hold a NaN or an infinity. `Value::from` turns one into null, so
//!   [`TagBuilder::add`] skips it.

use serde_json::{Map, Value, json};

/// `TagBuilder.Compound` — a compound built by chaining.
#[derive(Clone, Debug, Default)]
pub struct TagBuilder {
    tag: Map<String, Value>,
}

impl TagBuilder {
    /// `TagBuilder.compound()`.
    pub fn compound() -> Self {
        Self::default()
    }

    /// `TagBuilder.compound(initial)` — keep adding to a compound that already has entries.
    pub fn compound_from(initial: Map<String, Value>) -> Self {
        Self { tag: initial }
    }

    /// `Compound.add` — every overload. A `None` is skipped rather than written, so the key stays
    /// absent, and an entry already under that key is left as it was.
    pub fn add(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        let value = value.into();
        if !value.is_null() {
            self.tag.insert(key.into(), value);
        }
        self
    }

    /// `Compound.remove`.
    pub fn remove(mut self, key: &str) -> Self {
        self.tag.remove(key);
        self
    }

    /// `Compound.build`.
    pub fn build(self) -> Map<String, Value> {
        self.tag
    }
}

/// `TagUtils`.
pub struct TagUtils;

impl TagUtils {
    /// `getOrCreateTag` — the compound under `key`, made if the key is absent.
    ///
    /// `None` when the key holds something else. The Java returns a fresh compound that is not
    /// attached to anything, so whatever the caller writes into it is silently lost.
    pub fn get_or_create_tag<'a>(
        tag: &'a mut Map<String, Value>,
        key: &str,
    ) -> Option<&'a mut Map<String, Value>> {
        tag.entry(key)
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
    }

    /// `getTagExtended` — read through a dotted path such as `"kk.bb.cc"`.
    pub fn get_tag_extended<'a>(tag: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
        let (parents, last) = split_path(key)?;
        let mut current = tag;
        for parent in parents {
            current = current.get(parent)?.as_object()?;
        }
        current.get(last)
    }

    /// `setTagExtended` — write through a dotted path, making the compounds along the way.
    ///
    /// False, with `tag` untouched, when a parent on the path is not a compound or the path is
    /// nothing but dots. The Java loses the value in the first case and throws in the second.
    pub fn set_tag_extended(tag: &mut Map<String, Value>, key: &str, value: Value) -> bool {
        let Some((parents, last)) = split_path(key) else {
            return false;
        };
        let mut current = tag;
        for parent in parents {
            let Some(next) = Self::get_or_create_tag(current, parent) else {
                return false;
            };
            current = next;
        }
        current.insert(last.to_owned(), value);
        true
    }

    /// `removeDuplicates` — `target` without the entries `reference` already has, or `None` when
    /// nothing is left.
    ///
    /// Only compounds are looked into; a list that differs anywhere is kept whole. An entry only
    /// `reference` has is not reported, so an empty `target` is `None` against any compound.
    pub fn remove_duplicates(target: Value, reference: &Value) -> Option<Value> {
        if target == *reference {
            return None;
        }
        match (target, reference) {
            (Value::Object(target), Value::Object(reference)) => {
                let kept: Map<String, Value> = target
                    .into_iter()
                    .filter_map(|(key, value)| {
                        let clean = match reference.get(&key) {
                            Some(duplicate) => Self::remove_duplicates(value, duplicate)?,
                            None => value,
                        };
                        Some((key, clean))
                    })
                    .collect();
                (!kept.is_empty()).then_some(Value::Object(kept))
            }
            (target, _) => Some(target),
        }
    }

    /// `getDifferences` — what `a` has that `b` does not, or `None` when there is nothing.
    ///
    /// A changed value is written as `{a: …, b: …}` and one `b` lacks as `{a: …, b: "missing"}`. An
    /// entry only `b` has is not reported, so `None` does not mean the two are equal.
    pub fn get_differences(
        a: &Map<String, Value>,
        b: &Map<String, Value>,
    ) -> Option<Map<String, Value>> {
        let result: Map<String, Value> = a
            .iter()
            .filter_map(|(key, value)| {
                let difference = match b.get(key) {
                    Some(other) => Self::value_difference(value, other)?,
                    None => json!({ "a": value, "b": "missing" }),
                };
                Some((key.clone(), difference))
            })
            .collect();
        (!result.is_empty()).then_some(result)
    }

    /// Two lists of one length are compared by position. A pair of compounds always leaves an entry,
    /// empty when they match, but an equal pair of anything else leaves none — so positions in the
    /// result only line up for a list of compounds. That is the Java's behaviour, kept.
    fn value_difference(a: &Value, b: &Value) -> Option<Value> {
        if a == b {
            return None;
        }
        match (a, b) {
            (Value::Object(a), Value::Object(b)) => Self::get_differences(a, b).map(Value::Object),
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => Some(
                a.iter()
                    .zip(b)
                    .filter_map(|pair| match pair {
                        (Value::Object(a), Value::Object(b)) => Some(Value::Object(
                            Self::get_differences(a, b).unwrap_or_default(),
                        )),
                        (a, b) => (a != b).then(|| a.clone()),
                    })
                    .collect(),
            ),
            _ => Some(json!({ "a": a, "b": b })),
        }
    }
}

/// `key.split("\\.")`, as the parents and the last key. Java drops trailing empty strings and keeps
/// the others, so `"a.b."` is `a`, `b` while `".a"` starts at a key named `""`. Nothing but dots
/// splits to an empty array, which is the `None`.
fn split_path(key: &str) -> Option<(Vec<&str>, &str)> {
    let trimmed = key.trim_end_matches('.');
    if trimmed.is_empty() && !key.is_empty() {
        return None;
    }
    let mut keys: Vec<&str> = trimmed.split('.').collect();
    let last = keys.pop()?;
    Some((keys, last))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            other => panic!("not a compound: {other}"),
        }
    }

    #[test]
    fn the_builder_takes_every_type_the_overloads_did() {
        let built = TagBuilder::compound()
            .add("string", "s")
            .add("int", 1)
            .add("byte", 2i8)
            .add("long", i64::MAX)
            .add("float", 0.5f32)
            .add("bool", false)
            .add("ints", vec![1, 2])
            .add("nested", TagBuilder::compound().add("x", 0).build())
            .build();
        assert_eq!(
            Value::Object(built),
            json!({
                "string": "s", "int": 1, "byte": 2, "long": i64::MAX, "float": 0.5, "bool": false,
                "ints": [1, 2], "nested": { "x": 0 },
            })
        );
        assert!(TagBuilder::compound().build().is_empty());
    }

    #[test]
    fn an_absent_value_is_skipped_but_a_falsy_one_is_not() {
        let built = TagBuilder::compound_from(map(json!({ "path": "old", "gone": 1 })))
            .add("path", None::<String>)
            .add("missing", None::<i32>)
            .add("nan", f64::NAN)
            .add("present", Some(7))
            .add("empty", "")
            .remove("gone")
            .remove("never there")
            .build();
        assert_eq!(
            Value::Object(built),
            json!({ "path": "old", "present": 7, "empty": "" })
        );
    }

    /// The example in the Java's own doc comment.
    #[test]
    fn a_dotted_path_makes_its_parents() {
        let mut tag = map(json!({ "kk": {} }));
        assert!(TagUtils::set_tag_extended(
            &mut tag,
            "kk.bb.cc",
            json!("value")
        ));
        assert_eq!(
            Value::Object(tag.clone()),
            json!({ "kk": { "bb": { "cc": "value" } } })
        );
        assert_eq!(
            TagUtils::get_tag_extended(&tag, "kk.bb.cc"),
            Some(&json!("value"))
        );
        assert_eq!(TagUtils::get_tag_extended(&tag, "kk.zz.cc"), None);
        assert_eq!(TagUtils::get_tag_extended(&tag, "kk.bb.cc.dd"), None);
        assert_eq!(TagUtils::get_tag_extended(&Map::new(), "kk"), None);
    }

    #[test]
    fn a_path_through_a_plain_value_is_refused_and_changes_nothing() {
        let mut tag = map(json!({ "a": { "b": 1 }, "n": 1 }));
        assert!(TagUtils::get_or_create_tag(&mut tag, "n").is_none());
        assert!(!TagUtils::set_tag_extended(&mut tag, "a.b.c", json!(2)));
        assert_eq!(Value::Object(tag), json!({ "a": { "b": 1 }, "n": 1 }));
    }

    #[test]
    fn paths_split_the_way_java_splits_them() {
        assert_eq!(split_path("a"), Some((vec![], "a")));
        assert_eq!(split_path(""), Some((vec![], "")));
        assert_eq!(split_path("a.b.."), Some((vec!["a"], "b")));
        assert_eq!(split_path(".a"), Some((vec![""], "a")));
        assert_eq!(split_path("a..b"), Some((vec!["a", ""], "b")));
        assert_eq!(split_path("."), None);

        let mut tag = Map::new();
        assert!(!TagUtils::set_tag_extended(&mut tag, "..", json!(1)));
        assert_eq!(TagUtils::get_tag_extended(&tag, ".."), None);
        assert!(tag.is_empty());
    }

    #[test]
    fn duplicates_are_removed_at_every_depth() {
        let target =
            json!({ "same": 1, "changed": 2, "deep": { "same": 1, "own": 3 }, "twin": { "x": 1 } });
        let reference = json!({ "same": 1, "changed": 9, "deep": { "same": 1 }, "twin": { "x": 1 }, "extra": 0 });
        assert_eq!(
            TagUtils::remove_duplicates(target, &reference),
            Some(json!({ "changed": 2, "deep": { "own": 3 } }))
        );
    }

    #[test]
    fn duplicate_removal_edges() {
        assert_eq!(TagUtils::remove_duplicates(json!({}), &json!({})), None);
        assert_eq!(
            TagUtils::remove_duplicates(json!({}), &json!({ "a": 1 })),
            None
        );
        assert_eq!(TagUtils::remove_duplicates(json!(5), &json!(5)), None);
        assert_eq!(
            TagUtils::remove_duplicates(json!(5), &json!({})),
            Some(json!(5))
        );
        // A list is not looked into, so its equal first item survives.
        assert_eq!(
            TagUtils::remove_duplicates(json!([1, 2]), &json!([1, 3])),
            Some(json!([1, 2]))
        );
        // An empty compound is not equal to a number, and is kept.
        assert_eq!(
            TagUtils::remove_duplicates(json!({}), &json!(5)),
            Some(json!({}))
        );
    }

    #[test]
    fn differences_name_both_sides() {
        let a = map(json!({ "same": 1, "changed": 1, "only_a": 2, "deep": { "x": 1, "y": 1 } }));
        let b = map(json!({ "same": 1, "changed": 5, "only_b": 3, "deep": { "x": 1, "y": 2 } }));
        assert_eq!(
            TagUtils::get_differences(&a, &b).map(Value::Object),
            Some(json!({
                "changed": { "a": 1, "b": 5 },
                "only_a": { "a": 2, "b": "missing" },
                "deep": { "y": { "a": 1, "b": 2 } },
            }))
        );
    }

    #[test]
    fn differences_ignore_what_only_the_second_side_has() {
        let (a, b) = (
            map(json!({ "deep": {} })),
            map(json!({ "deep": { "x": 1 }, "y": 2 })),
        );
        assert_ne!(a, b);
        assert_eq!(TagUtils::get_differences(&a, &b), None);
        assert_eq!(TagUtils::get_differences(&a, &a), None);
        assert_eq!(TagUtils::get_differences(&Map::new(), &b), None);
    }

    #[test]
    fn list_differences_go_by_position() {
        let diff = |a: Value, b: Value| {
            TagUtils::get_differences(&map(json!({ "l": a })), &map(json!({ "l": b })))
                .map(Value::Object)
        };
        // Compounds keep their place, with an empty one where they match.
        assert_eq!(
            diff(
                json!([{ "x": 1 }, { "x": 2 }]),
                json!([{ "x": 1 }, { "x": 3 }])
            ),
            Some(json!({ "l": [{}, { "x": { "a": 2, "b": 3 } }] }))
        );
        // Plain values do not: only the changed one from the first side is there.
        assert_eq!(
            diff(json!([1, 2, 3]), json!([1, 9, 3])),
            Some(json!({ "l": [2] }))
        );
        // A different length is reported whole.
        assert_eq!(
            diff(json!([1]), json!([1, 2])),
            Some(json!({ "l": { "a": [1], "b": [1, 2] } }))
        );
    }
}
