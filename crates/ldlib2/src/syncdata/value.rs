//! A field as a [`Value`] — the encoding half of a Mojang `Codec`, for the one format this crate has.
//!
//! [`serde_json::to_value`] would do, but for one thing. JSON has no infinity, so serde writes one as
//! null, and nothing reads a null back as a number. A position saved at infinity then does not load,
//! nor does whatever it is the position of. NBT, which the Java writes, has infinities.
//!
//! It takes no bug to get one. `1e39` in a file is a fine number, and too large for the `f32` it is
//! loaded into.
//!
//! So [`encode`] writes a number that stands for it, [`f64::MAX`] with its sign. That is infinite
//! again as an `f32`, and as an `f64` it is still larger than anything it is compared to. Being a
//! number it needs no decoder of its own: reading is [`serde_json::from_value`], as ever.
//!
//! **Deviation.** No number stands for NaN, which NBT has as well. It is still null, so that whoever
//! reads it back finds out that it did not come back, rather than getting some other number. No file can
//! have one in it to begin with.

use serde::ser::{
    Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};
use serde_json::Value;

/// `Codec.encodeStart` — `value` as a [`Value`], infinities included.
///
/// Null when serde cannot write it, which is up to the type and not to what is in it, save for a map
/// that is empty: one whose keys are lists or structs cannot be. It has to be given as a list of pairs.
pub fn encode<T: Serialize + ?Sized>(value: &T) -> Value {
    let encoded = value.serialize(Finite(serde_json::value::Serializer));
    encoded.unwrap_or(Value::Null)
}

/// A serializer that is given no infinity, however deep in a value it is.
struct Finite<S>(S);

/// A part of a value, on its way into a [`Finite`].
struct Part<'a, T: ?Sized>(&'a T);

impl<T: Serialize + ?Sized> Serialize for Part<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(Finite(serializer))
    }
}

/// Methods that have no number in them.
macro_rules! pass_on {
    ($($method:ident($($arg:ident: $type:ty),*) -> $result:ty;)*) => {
        $(fn $method(self, $($arg: $type),*) -> Result<$result, S::Error> {
            self.0.$method($($arg),*)
        })*
    };
}

/// Methods that begin something with parts.
macro_rules! begin {
    ($($method:ident($($arg:ident: $type:ty),*) -> $result:ident;)*) => {
        $(fn $method(self, $($arg: $type),*) -> Result<Self::$result, S::Error> {
            self.0.$method($($arg),*).map(Finite)
        })*
    };
}

impl<S: Serializer> Serializer for Finite<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = Finite<S::SerializeSeq>;
    type SerializeTuple = Finite<S::SerializeTuple>;
    type SerializeTupleStruct = Finite<S::SerializeTupleStruct>;
    type SerializeTupleVariant = Finite<S::SerializeTupleVariant>;
    type SerializeMap = Finite<S::SerializeMap>;
    type SerializeStruct = Finite<S::SerializeStruct>;
    type SerializeStructVariant = Finite<S::SerializeStructVariant>;

    fn serialize_f32(self, v: f32) -> Result<S::Ok, S::Error> {
        if v.is_infinite() {
            self.serialize_f64(v.into())
        } else {
            self.0.serialize_f32(v)
        }
    }

    fn serialize_f64(self, v: f64) -> Result<S::Ok, S::Error> {
        // A NaN stays one.
        self.0.serialize_f64(v.clamp(f64::MIN, f64::MAX))
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<S::Ok, S::Error> {
        self.0.serialize_some(&Part(value))
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<S::Ok, S::Error> {
        self.0.serialize_newtype_struct(name, &Part(value))
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<S::Ok, S::Error> {
        self.0
            .serialize_newtype_variant(name, index, variant, &Part(value))
    }

    fn is_human_readable(&self) -> bool {
        self.0.is_human_readable()
    }

    pass_on! {
        serialize_bool(v: bool) -> S::Ok;
        serialize_i8(v: i8) -> S::Ok;
        serialize_i16(v: i16) -> S::Ok;
        serialize_i32(v: i32) -> S::Ok;
        serialize_i64(v: i64) -> S::Ok;
        serialize_i128(v: i128) -> S::Ok;
        serialize_u8(v: u8) -> S::Ok;
        serialize_u16(v: u16) -> S::Ok;
        serialize_u32(v: u32) -> S::Ok;
        serialize_u64(v: u64) -> S::Ok;
        serialize_u128(v: u128) -> S::Ok;
        serialize_char(v: char) -> S::Ok;
        serialize_str(v: &str) -> S::Ok;
        serialize_bytes(v: &[u8]) -> S::Ok;
        serialize_none() -> S::Ok;
        serialize_unit() -> S::Ok;
        serialize_unit_struct(name: &'static str) -> S::Ok;
        serialize_unit_variant(name: &'static str, index: u32, variant: &'static str) -> S::Ok;
    }

    begin! {
        serialize_seq(len: Option<usize>) -> SerializeSeq;
        serialize_tuple(len: usize) -> SerializeTuple;
        serialize_tuple_struct(name: &'static str, len: usize) -> SerializeTupleStruct;
        serialize_tuple_variant(
            name: &'static str, index: u32, variant: &'static str, len: usize
        ) -> SerializeTupleVariant;
        serialize_map(len: Option<usize>) -> SerializeMap;
        serialize_struct(name: &'static str, len: usize) -> SerializeStruct;
        serialize_struct_variant(
            name: &'static str, index: u32, variant: &'static str, len: usize
        ) -> SerializeStructVariant;
    }
}

/// What has parts: the parts go through a [`Finite`] of their own, and names as they are.
macro_rules! parts {
    ($($trait:ident::$method:ident($($name:ident: $type:ty)?);)*) => {
        $(impl<S: $trait> $trait for Finite<S> {
            type Ok = S::Ok;
            type Error = S::Error;

            fn $method<T: Serialize + ?Sized>(
                &mut self,
                $($name: $type,)?
                value: &T,
            ) -> Result<(), S::Error> {
                self.0.$method($($name,)? &Part(value))
            }

            fn end(self) -> Result<S::Ok, S::Error> {
                self.0.end()
            }
        })*
    };
}

parts! {
    SerializeSeq::serialize_element();
    SerializeTuple::serialize_element();
    SerializeTupleStruct::serialize_field();
    SerializeTupleVariant::serialize_field();
    SerializeStruct::serialize_field(key: &'static str);
    SerializeStructVariant::serialize_field(key: &'static str);
}

impl<S: SerializeMap> SerializeMap for Finite<S> {
    type Ok = S::Ok;
    type Error = S::Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), S::Error> {
        self.0.serialize_key(key)
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), S::Error> {
        self.0.serialize_value(&Part(value))
    }

    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec2;
    use serde::{Deserialize, Serialize};
    use serde_json::{from_str, from_value, json, to_string, to_value};
    use std::collections::BTreeMap;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    enum Shape {
        Empty,
        Circle(f32),
        Line(f32, f64),
        Box { from: Vec2, to: Vec2 },
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Meters(f32);

    /// A number in every kind of place there is for one.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Everything {
        id: u64,
        name: String,
        position: Vec2,
        limit: Option<f32>,
        width: Meters,
        shapes: Vec<Shape>,
        by_name: BTreeMap<String, f32>,
        pair: (f32, bool),
        #[serde(flatten)]
        rest: Rest,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Rest {
        reach: f32,
    }

    fn everything(number: f32) -> Everything {
        Everything {
            id: u64::MAX,
            name: "all".into(),
            position: Vec2::new(number, 1.5),
            limit: Some(number),
            width: Meters(number),
            shapes: vec![
                Shape::Empty,
                Shape::Circle(number),
                Shape::Line(number, 2.0),
                Shape::Box {
                    from: Vec2::ZERO,
                    to: Vec2::splat(number),
                },
            ],
            by_name: BTreeMap::from([("a".into(), number)]),
            pair: (number, true),
            rest: Rest { reach: number },
        }
    }

    #[test]
    fn what_is_finite_is_written_as_serde_would() {
        for number in [0.0, -0.1, f32::MAX, f32::MIN_POSITIVE] {
            let value = everything(number);
            assert_eq!(encode(&value), to_value(&value).unwrap());
        }
        assert_eq!(encode(&None::<f32>), Value::Null);
    }

    #[test]
    fn an_infinity_comes_back_from_wherever_it_was() {
        for number in [f32::INFINITY, f32::NEG_INFINITY] {
            let value = everything(number);
            let text = to_string(&encode(&value)).unwrap();
            let read: Value = from_str(&text).unwrap();
            assert_eq!(from_value::<Everything>(read).unwrap(), value, "{number}");
        }
        assert_eq!(encode(&f64::INFINITY), json!(f64::MAX));
        assert_eq!(encode(&f64::NEG_INFINITY), json!(f64::MIN));
    }

    #[test]
    fn a_nan_is_null_and_not_some_other_number() {
        assert_eq!(encode(&f32::NAN), Value::Null);
        assert_eq!(encode(&vec![f64::NAN, 1.0]), json!([null, 1.0]));
    }

    #[test]
    fn what_serde_cannot_write_is_null() {
        let keyed_by_list = BTreeMap::from([(vec![1], 2)]);
        assert_eq!(encode(&keyed_by_list), Value::Null);
    }
}
