//! `utils.LDLibExtraCodecs` and `utils.ByteBufUtil` — the serialisation rules serde does not already
//! have.
//!
//! A Mojang `Codec<T>` is `T`'s own `Serialize` and `Deserialize` here, so most of the Java's
//! constants are nothing at all. What this module holds is the handful whose *format* or *leniency*
//! differs from what serde does by itself.
//!
//! # Where each constant went
//!
//! | Java | Rust |
//! |---|---|
//! | `TAG` | [`serde_json::Value`] |
//! | `UUID` | [`uuid::Uuid`], which serde writes as the same hyphenated string |
//! | `NUMBER` | [`crate::utils::Number`] |
//! | `VECTOR2F` `VECTOR2I` `VECTOR3I` `VECTOR2D` `VECTOR3D` `VECTOR4D` | `glam`'s own types, which serde writes as the same fixed-size list |
//! | `CHAR` | [`char_code`] |
//! | `compat` | [`compat`] |
//! | `enumCodec` | [`enum_or`] |
//! | `createStringNull` | [`Value::Null`]; it exists because NBT has no null, and JSON does |
//! | `isEmptyOrStringNull` | [`is_empty_or_string_null`] |
//!
//! # What was dropped
//!
//! - `ITEM_STACK` and `RECIPE_HOLDER_ID` look things up in a running game.
//! - `ERROR_DECODER` and `errorDecoder()` have no caller in the Java tree.
//! - All of `ByteBufUtil`. `writeCustomData` and `readCustomData` exist to release a Netty buffer in
//!   a `finally`. [`Writer`](crate::syncdata::Writer) owns its bytes, so writing is `Writer::new` and
//!   then `into_bytes`, and reading is `Reader::new(&bytes)`. There is nothing to release.
//!
//! **Deviation.** An integer vector refuses `1.5`. The Java truncates it to `1`.

use serde::de::value::{Error as NameError, StringDeserializer};
use serde::de::{DeserializeOwned, IntoDeserializer};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// `LDLibExtraCodecs.NULL_STRING` — how the Java writes a null into NBT. Kept because data the Java
/// wrote has it, and whatever turns a [`Value`] back into NBT will need it.
pub const NULL_STRING: &str = "_NULL_";

/// `isEmptyOrStringNull` — whether a payload stands for null, either as JSON's own or as
/// [`NULL_STRING`].
///
/// The Java means to test the payload against `ops.empty()` but compares `ops` itself, which is
/// never equal, so only the string is ever recognised there. Here both are.
pub fn is_empty_or_string_null(payload: &Value) -> bool {
    payload.is_null() || payload.as_str() == Some(NULL_STRING)
}

/// One version of a format, for [`compat`].
pub type Decoder<T> = fn(&Value) -> serde_json::Result<T>;

/// `compat(latest, outdated...)` — decode with the latest format, then with each older one in turn.
///
/// Only decoding needs this. The Java always encodes with the latest, which is `T`'s own
/// `Serialize`. When nothing fits, the error is the latest format's.
pub fn compat<T>(
    value: &Value,
    latest: Decoder<T>,
    outdated: &[Decoder<T>],
) -> serde_json::Result<T> {
    latest(value).or_else(|error| {
        outdated
            .iter()
            .find_map(|decode| decode(value).ok())
            .ok_or(error)
    })
}

/// `enumCodec(clazz, fallback)` — an enum by name, where a name it does not know is `fallback`.
///
/// Something that is not a string at all is still an error, as in Java. The deserializer can be a
/// `&Value`, or the one a `#[serde(deserialize_with)]` function is given.
pub fn enum_or<'de, D, T>(deserializer: D, fallback: T) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let name: StringDeserializer<NameError> =
        String::deserialize(deserializer)?.into_deserializer();
    Ok(T::deserialize(name).unwrap_or(fallback))
}

/// `LDLibExtraCodecs.CHAR` — a character as its number, for `#[serde(with = "char_code")]`. Serde by
/// itself writes a one-character string.
///
/// **Deviation.** Java's `char` is 16 bits: a larger number wraps, and half of a surrogate pair is a
/// value like any other. A Rust `char` is a whole code point, so a number that is not one is an
/// error.
pub mod char_code {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    /// `CHAR.write`.
    pub fn serialize<S: Serializer>(value: &char, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(u32::from(*value))
    }

    /// `CHAR.read`.
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<char, D::Error> {
        let code = u32::deserialize(deserializer)?;
        char::from_u32(code)
            .ok_or_else(|| D::Error::custom(format_args!("{code} is not a character")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{DVec2, DVec3, DVec4, IVec2, IVec3, Vec2};
    use serde::Serialize;
    use serde_json::json;

    #[test]
    fn both_spellings_of_null_are_null() {
        assert!(is_empty_or_string_null(&Value::Null));
        assert!(is_empty_or_string_null(&json!("_NULL_")));
        for value in [
            json!(""),
            json!("null"),
            json!("_null_"),
            json!(0),
            json!({}),
            json!([]),
        ] {
            assert!(!is_empty_or_string_null(&value), "{value} is a value");
        }
    }

    #[derive(Debug, PartialEq, Deserialize)]
    struct Path {
        kind: String,
        name: String,
    }

    fn v2(value: &Value) -> serde_json::Result<Path> {
        Path::deserialize(value)
    }

    fn v1(value: &Value) -> serde_json::Result<Path> {
        let (kind, name) = Deserialize::deserialize(value)?;
        Ok(Path { kind, name })
    }

    fn v0(value: &Value) -> serde_json::Result<Path> {
        Ok(Path {
            kind: "file".to_owned(),
            name: String::deserialize(value)?,
        })
    }

    #[test]
    fn older_formats_are_tried_in_order() {
        let expected = Path {
            kind: "file".to_owned(),
            name: "a".to_owned(),
        };
        for value in [
            json!({ "kind": "file", "name": "a" }),
            json!(["file", "a"]),
            json!("a"),
        ] {
            assert_eq!(compat(&value, v2, &[v1, v0]).unwrap(), expected);
        }
        // The first that fits wins, even when a later one would too.
        assert_eq!(compat(&json!(1), |_| Ok(1), &[|_| Ok(2)]).unwrap(), 1);
        assert_eq!(
            compat(
                &json!(1),
                |v| u8::deserialize(&json!([v])),
                &[|_| Ok(2), |_| Ok(3)]
            )
            .unwrap(),
            2
        );
    }

    #[test]
    fn when_no_format_fits_the_latest_one_explains() {
        let latest = v2(&json!(5)).unwrap_err().to_string();
        assert_eq!(
            compat(&json!(5), v2, &[v1, v0]).unwrap_err().to_string(),
            latest
        );
        assert_eq!(compat(&json!(5), v2, &[]).unwrap_err().to_string(), latest);
    }

    #[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
    enum Ease {
        Linear,
        #[serde(rename = "QUAD_IN")]
        QuadIn,
    }

    #[test]
    fn an_unknown_enum_name_falls_back() {
        assert_eq!(
            enum_or(&json!("QUAD_IN"), Ease::Linear).unwrap(),
            Ease::QuadIn
        );
        assert_eq!(
            enum_or(&json!("Linear"), Ease::QuadIn).unwrap(),
            Ease::Linear
        );
        for unknown in ["", "linear", "QuadIn"] {
            assert_eq!(
                enum_or(&json!(unknown), Ease::QuadIn).unwrap(),
                Ease::QuadIn
            );
        }
        // Not a name at all is an error, not a fallback.
        assert!(enum_or(&json!(1), Ease::Linear).is_err());
        assert!(enum_or(&Value::Null, Ease::Linear).is_err());
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Key {
        #[serde(with = "char_code")]
        key: char,
    }

    #[test]
    fn a_character_is_written_as_its_number() {
        for (key, code) in [('A', 65), ('\0', 0), ('\u{ffff}', 0xffff), ('🦀', 0x1f980)] {
            let json = json!({ "key": code });
            assert_eq!(serde_json::to_value(Key { key }).unwrap(), json);
            assert_eq!(serde_json::from_value::<Key>(json).unwrap(), Key { key });
        }
        // Half a surrogate pair, past the last code point, negative, and serde's own spelling.
        for bad in [json!(0xd800), json!(0x110000), json!(-1), json!("A")] {
            assert!(serde_json::from_value::<Key>(json!({ "key": bad })).is_err());
        }
    }

    /// The table above says these need no codec of their own. This is what makes that true.
    #[test]
    fn vectors_are_fixed_size_lists_already() {
        fn check<T>(vector: T, list: Value)
        where
            T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
        {
            assert_eq!(serde_json::to_value(&vector).unwrap(), list);
            assert_eq!(serde_json::from_value::<T>(list.clone()).unwrap(), vector);

            let items = list.as_array().unwrap();
            let long: Vec<Value> = items.iter().chain(&items[..1]).cloned().collect();
            for wrong in [json!(items[1..]), json!(long), json!([])] {
                assert!(serde_json::from_value::<T>(wrong).is_err());
            }
        }
        check(IVec2::new(1, -2), json!([1, -2]));
        check(IVec3::new(1, -2, 3), json!([1, -2, 3]));
        check(Vec2::new(0.5, -2.0), json!([0.5, -2.0]));
        check(DVec2::new(0.1, -2.0), json!([0.1, -2.0]));
        check(DVec3::new(0.1, -2.0, 3.0), json!([0.1, -2.0, 3.0]));
        check(
            DVec4::new(0.1, -2.0, 3.0, 4.0),
            json!([0.1, -2.0, 3.0, 4.0]),
        );

        assert!(serde_json::from_value::<IVec2>(json!([1.5, 2])).is_err());
    }

    #[test]
    fn a_uuid_is_its_hyphenated_string_already() {
        let text = json!("067e6162-3b6f-4ae2-a171-2470b63dff00");
        let id: uuid::Uuid = serde_json::from_value(text.clone()).unwrap();
        assert_eq!(serde_json::to_value(id).unwrap(), text);
    }
}
