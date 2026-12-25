//! `com.lowdragmc.lowdraglib2.syncdata.IPersistedSerializable` — the save side.
//!
//! Java reaches this through Mojang's `INBTSerializable<CompoundTag>` plus `DynamicOps<T>` codecs,
//! one per type. This crate keeps one value representation, [`serde_json::Value`], so there is one
//! trait instead of a codec per type, and [`PersistedSerializable::save_to`] writes straight into
//! the compound the holder is already building.
//!
//! The `@Persisted` fields themselves are declared on [`field::ManagedKey`]
//! ([`crate::syncdata::field::ManagedKey`]); this trait is for a holder that wants to serialise
//! something the key machinery does not see.

use serde_json::{Map, Value};

/// Write and read a holder's own slice of its save data.
pub trait PersistedSerializable {
    /// Add this holder's data to `out`, under whatever keys it likes.
    fn save_to(&self, out: &mut Map<String, Value>);

    /// Read back what [`save_to`](PersistedSerializable::save_to) wrote. Missing keys keep their
    /// current value, so a save from an older version loads cleanly.
    fn load_from(&mut self, data: &Map<String, Value>);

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Default)]
    struct Config {
        speed: f64,
        label: String,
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
        }
    }

    #[test]
    fn round_trips_through_a_value() {
        let config = Config {
            speed: 1.5,
            label: "fast".into(),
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
        };
        config.load_value(&json!([1, 2, 3]));
        assert_eq!(config.speed, 1.0);
    }
}