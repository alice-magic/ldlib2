//! `com.lowdragmc.lowdraglib2.syncdata.IPersistedSerializable` — an object that can be saved.
//!
//! Java reaches this through Mojang's `INBTSerializable<CompoundTag>` plus `DynamicOps<T>` codecs,
//! one per type. This crate keeps one value representation, [`serde_json::Value`], so there is one
//! trait instead of a codec per type, and [`PersistedSerializable::save_to`] writes straight into
//! the compound the holder is already building. `writeToBuff` and `readFromBuff` are the same, through
//! [`Writer::write_value`] and [`Reader::read_value`].
//!
//! What Java's interface does on its own, saving the `@Persisted` fields and calling hooks around that,
//! is a [`PersistedParser`]. This trait is what one is [bound][`PersistedParser::bind`] into, and what an
//! object that is saved by hand implements.
//!
//! # Undo, and what is in the file
//!
//! [`to_value`](PersistedSerializable::to_value) is a whole state of an object, and
//! [`load_value`](PersistedSerializable::load_value) goes back to one. That is all undo takes, so
//! nothing in `syncdata` records anything. The order of the states is a
//! [`HistoryStack`]'s, which knows nothing of what they are; whoever edits the object records
//! [`to_value`](PersistedSerializable::to_value) after each step. The configurator's
//! [`RecordAction`](crate::configurator::core::RecordAction) is one such state with the object it is of,
//! and is handed to whoever has the stack.
//!
//! Neither of the two can say whether the object differs from its file. The stack does not know which of
//! its states was saved. The object cannot tell opening a file from an undo, both being a load. That is
//! what a [`SavePoint`] is for: it has the state that was saved, and undo goes [through
//! it](SavePoint::restore).
//!
//! [`HistoryStack`]: crate::utils::history::HistoryStack
//! [`PersistedParser`]: crate::utils::persisted_parser::PersistedParser
//! [`PersistedParser::bind`]: crate::utils::persisted_parser::PersistedParser::bind
//! [`Reader::read_value`]: crate::syncdata::Reader::read_value
//! [`Writer::write_value`]: crate::syncdata::Writer::write_value

use serde_json::{Map, Value};

/// Write and read a holder's own slice of its save data.
pub trait PersistedSerializable {
    /// Add this holder's data to `out`, under whatever keys it likes.
    fn save_to(&self, out: &mut Map<String, Value>);

    /// Read back what [`save_to`](PersistedSerializable::save_to) wrote. Missing keys keep their
    /// current value, so a save from an older version loads cleanly.
    ///
    /// An object that keeps a flag for having changed takes itself for unchanged after this.
    fn load_from(&mut self, data: &Map<String, Value>);

    /// Says that the object is not as it is in its file, though it was just loaded. Only an object that
    /// keeps a flag for that has anything to do here. [`SavePoint::restore`] calls it.
    fn mark_dirty(&mut self) {}

    /// [`save_to`](PersistedSerializable::save_to) into a fresh map.
    fn to_value(&self) -> Value {
        let mut out = Map::new();
        self.save_to(&mut out);
        Value::Object(out)
    }

    /// [`load_from`](PersistedSerializable::load_from) from a value, ignoring a non-object.
    fn load_value(&mut self, value: &Value) {
        if let Value::Object(map) = value {
            self.load_from(map);
        }
    }
}

/// What an object was like when it was last in its file. See [the module](self).
#[derive(Clone, Debug, PartialEq)]
pub struct SavePoint(Value);

impl SavePoint {
    /// `object` is in its file as it is now.
    pub fn new(object: &(impl PersistedSerializable + ?Sized)) -> Self {
        Self::at(object.to_value())
    }

    /// The file has `state` in it.
    pub fn at(state: Value) -> Self {
        Self(state)
    }

    /// Whether `state` is not what is in the file.
    pub fn is_dirty(&self, state: &Value) -> bool {
        *state != self.0
    }

    /// Loads `state` into `object` as undo does, and [says so](PersistedSerializable::mark_dirty) if it
    /// is not what is in the file. Returns whether it is not.
    pub fn restore(
        &self,
        object: &mut (impl PersistedSerializable + ?Sized),
        state: &Value,
    ) -> bool {
        object.load_value(state);
        let is_dirty = self.is_dirty(state);
        if is_dirty {
            object.mark_dirty();
        }
        is_dirty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::history::HistoryStack;
    use serde_json::json;

    #[derive(Default)]
    struct Config {
        speed: f64,
        label: String,
        is_dirty: bool,
    }

    impl PersistedSerializable for Config {
        fn save_to(&self, out: &mut Map<String, Value>) {
            out.insert("speed".into(), json!(self.speed));
            out.insert("label".into(), json!(self.label));
        }

        fn load_from(&mut self, data: &Map<String, Value>) {
            if let Some(v) = data.get("speed").and_then(|v| v.as_f64()) {
                self.speed = v;
            }
            if let Some(v) = data.get("label").and_then(|v| v.as_str()) {
                self.label = v.to_string();
            }
            self.is_dirty = false;
        }

        fn mark_dirty(&mut self) {
            self.is_dirty = true;
        }
    }

    #[test]
    fn round_trips_through_a_value() {
        let config = Config {
            speed: 1.5,
            label: "fast".into(),
            ..Config::default()
        };

        let saved = config.to_value();
        assert_eq!(saved["speed"], json!(1.5));

        let mut restored = Config::default();
        restored.load_value(&saved);
        assert_eq!(restored.speed, 1.5);
        assert_eq!(restored.label, "fast");
    }

    #[test]
    fn missing_keys_keep_the_current_value() {
        let mut config = Config {
            speed: 2.0,
            label: "keep".into(),
            ..Config::default()
        };
        config.load_value(&json!({ "speed": 9.0 }));

        assert_eq!(config.speed, 9.0, "the present key is applied");
        assert_eq!(config.label, "keep", "the absent key is left alone");
    }

    #[test]
    fn a_non_object_is_ignored() {
        let mut config = Config {
            speed: 1.0,
            label: "x".into(),
            ..Config::default()
        };
        config.load_value(&json!([1, 2, 3]));
        assert_eq!(config.speed, 1.0);
    }

    #[test]
    fn an_undo_is_dirty_unless_it_leads_to_what_was_saved() {
        let mut config = Config::default();
        let mut history = HistoryStack::new(10).unwrap();
        history.record(config.to_value());
        for speed in [1.0, 2.0] {
            config.speed = speed;
            history.record(config.to_value());
        }
        let saved = SavePoint::new(&config);
        assert!(!saved.is_dirty(&config.to_value()));

        let mut step = |step: fn(&mut HistoryStack<Value>) -> bool| {
            assert!(step(&mut history));
            let is_dirty = saved.restore(&mut config, history.current().unwrap());
            assert_eq!(is_dirty, config.is_dirty, "the object knows as well");
            (config.speed, is_dirty)
        };
        assert_eq!(step(HistoryStack::undo), (1.0, true));
        assert_eq!(step(HistoryStack::undo), (0.0, true));
        assert_eq!(step(HistoryStack::redo), (1.0, true));
        assert_eq!(step(HistoryStack::redo), (2.0, false));
    }
}
