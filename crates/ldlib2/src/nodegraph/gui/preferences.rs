//! `GraphViewPreferences` — how a canvas was last set up, for each kind of graph.
//!
//! It is neither in the graph's file, for looking at a graph would change it, nor one setting for all,
//! for what suits a state machine does not suit a dense material.
//!
//! Java keeps the store in two static fields. Here it is a value that whoever opens canvases has, and
//! the path is theirs to choose: Java's is `config/ldlib2/graph_view.json`. Kinds of graphs go by
//! [`Graph::name`](crate::nodegraph::Graph::name), which is the class name Java has for a key.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::{fs, io};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::wire::WireRouteStyle;

/// `GraphViewPreferences.Entry`. What is as it is by default is not written, so a file has only what
/// somebody chose, and another default reaches everyone else.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// `snapToGrid` — whether what is moved or made goes on the grid.
    #[serde(skip_serializing_if = "is_true")]
    pub snap_to_grid: bool,
    /// `gridSnapSize`.
    #[serde(rename = "grid_size", skip_serializing_if = "is_default_size")]
    pub grid_snap_size: f32,
    /// `snapToElements` — whether what is moved lines up with others. That goes before the grid.
    #[serde(skip_serializing_if = "is_true")]
    pub snap_to_elements: bool,
    /// `wireStyle`. One that is not known is the default, and the rest of the file is still read.
    #[serde(
        deserialize_with = "known_style",
        skip_serializing_if = "is_default_style"
    )]
    pub wire_style: WireRouteStyle,
}

/// `DEFAULTS`.
impl Default for Preferences {
    fn default() -> Self {
        Self {
            snap_to_grid: true,
            grid_snap_size: 16.0,
            snap_to_elements: true,
            wire_style: WireRouteStyle::Default,
        }
    }
}

impl Preferences {
    /// The size of the grid to snap to, if there is one.
    pub fn grid(&self) -> Option<f32> {
        let is_grid = self.snap_to_grid && self.grid_snap_size > 0.0;
        is_grid.then_some(self.grid_snap_size)
    }
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_default_size(size: &f32) -> bool {
    *size == Preferences::default().grid_snap_size
}

fn is_default_style(style: &WireRouteStyle) -> bool {
    *style == WireRouteStyle::Default
}

fn known_style<'de, D: Deserializer<'de>>(from: D) -> Result<WireRouteStyle, D::Error> {
    let name = Value::deserialize(from)?;
    Ok(serde_json::from_value(name).unwrap_or_default())
}

/// `GraphViewPreferences` — the file.
#[derive(Clone, Debug)]
pub struct PreferenceStore {
    path: PathBuf,
    entries: BTreeMap<String, Preferences>,
}

impl PreferenceStore {
    /// `setFile` — reads the file at `path`. One that is missing or makes no sense is empty: nobody
    /// should fail to open a graph over it.
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let text = fs::read_to_string(&path).unwrap_or_default();
        let saved: BTreeMap<String, Value> = serde_json::from_str(&text).unwrap_or_default();
        let readable = |(kind, saved)| Some((kind, serde_json::from_value(saved).ok()?));
        Self {
            path,
            entries: saved.into_iter().filter_map(readable).collect(),
        }
    }

    /// `get`.
    pub fn get(&self, kind: &str) -> Preferences {
        self.entries.get(kind).copied().unwrap_or_default()
    }

    /// `put` — writes it right away, if it is anything new.
    pub fn put(&mut self, kind: &str, preferences: Preferences) -> io::Result<()> {
        if self.entries.get(kind) == Some(&preferences) {
            return Ok(());
        }
        self.entries.insert(kind.into(), preferences);
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(&self.path, serde_json::to_string(&self.entries)?)
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    /// A file in a folder that is not there yet, and is gone afterwards.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("ldlib2-{}", Uuid::new_v4())))
        }

        fn store(&self) -> PreferenceStore {
            PreferenceStore::open(self.0.join("nested/graph_view.json"))
        }

        fn write(&self, text: &str) {
            fs::create_dir_all(self.0.join("nested")).unwrap();
            fs::write(self.0.join("nested/graph_view.json"), text).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn styled(wire_style: WireRouteStyle) -> Preferences {
        Preferences {
            wire_style,
            ..Preferences::default()
        }
    }

    #[test]
    fn each_kind_of_graph_has_its_own_and_keeps_it() {
        let scratch = Scratch::new();
        assert_eq!(scratch.store().get("Flow"), Preferences::default());
        for style in WireRouteStyle::ALL {
            scratch.store().put("Flow", styled(style)).unwrap();
            assert_eq!(scratch.store().get("Flow"), styled(style));
        }
        let mine = Preferences {
            snap_to_grid: false,
            grid_snap_size: 24.0,
            ..styled(WireRouteStyle::Curved)
        };
        scratch.store().put("Material", mine).unwrap();
        let read = scratch.store();
        assert_eq!(read.get("Material"), mine);
        assert_eq!(
            read.get("Flow"),
            styled(WireRouteStyle::Straight),
            "still there"
        );
        assert_eq!(
            (read.get("Material").grid(), read.get("Flow").grid()),
            (None, Some(16.0))
        );
    }

    #[test]
    fn only_what_was_chosen_is_written_and_only_when_it_is_new() {
        let scratch = Scratch::new();
        let mut store = scratch.store();
        store
            .put("Flow", styled(WireRouteStyle::Octilinear))
            .unwrap();
        let file = scratch.0.join("nested/graph_view.json");
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(text, r#"{"Flow":{"wire_style":"OCTILINEAR"}}"#);
        fs::remove_file(&file).unwrap();
        store
            .put("Flow", styled(WireRouteStyle::Octilinear))
            .unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn a_file_from_another_version_is_read_as_far_as_it_goes() {
        let scratch = Scratch::new();
        scratch.write(
            r#"{"Flow": {"grid_size": 24.0, "wire_style": "FROM_THE_FUTURE", "new": 1},
                "Broken": {"grid_size": "wide"}, "Old": {"snap_to_grid": false}}"#,
        );
        let store = scratch.store();
        assert_eq!(store.get("Flow").wire_style, WireRouteStyle::Default);
        assert_eq!(store.get("Flow").grid_snap_size, 24.0);
        assert_eq!(store.get("Broken"), Preferences::default());
        assert!(!store.get("Old").snap_to_grid && store.get("Old").snap_to_elements);
        scratch.write("this is not json {{{");
        assert_eq!(scratch.store().get("Flow"), Preferences::default());
    }
}
