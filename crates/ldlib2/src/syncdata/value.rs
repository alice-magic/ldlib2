//! A field as a [`Value`], and back — a Mojang `Codec`, for the one format this crate has.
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
//! number it needs nothing special to be read. What [`decode`] adds to [`serde_json::from_value`] is that a
//! list outlives what is wrong with one thing in it.
//!
//! **Deviation.** No number stands for NaN, which NBT has as well. It is still null, so that whoever
//! reads it back finds out that it did not come back, rather than getting some other number. No file can
//! have one in it to begin with.

use serde::de::{DeserializeOwned, Deserializer, Error, Visitor};
use serde::forward_to_deserialize_any;
use serde::ser::{
    Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};
use serde_json::{Map, Value, json};
use std::cell::Cell;

/// `Codec.encodeStart` — `value` as a [`Value`], infinities included.
///
/// Null when serde cannot write it, which is up to the type and not to what is in it, save for a map
/// that is empty: one whose keys are lists or structs cannot be. It has to be given as a list of pairs.
pub fn encode<T: Serialize + ?Sized>(value: &T) -> Value {
    let encoded = value.serialize(Finite(serde_json::value::Serializer));
    encoded.unwrap_or(Value::Null)
}

/// `writeField` — a `T` of what was saved, and whether that is all of it. `None` when nothing is.
///
/// `CollectionAccessor` and `MapAccessor` read their parts one by one, each into a holder of its own, so
/// that "one that fails to parse stays null". Serde reads all or nothing. So when it fails, what is in a
/// list or a map is tried by itself, and a part that cannot be read is null. One that cannot be null
/// either is left out, and those after it in a list move up: a list whose places matter is one of
/// [`Option`]s, as Java's always are.
///
/// Anything else is one value and read as a whole, whatever is in it.
pub fn decode<T: DeserializeOwned>(saved: &Value) -> Option<(T, bool)> {
    if let Ok(value) = T::deserialize(saved) {
        return Some((value, true));
    }
    if saved.is_object() && !is_map::<T>() {
        return None;
    }
    let rest = salvage(saved, &|value| T::deserialize(value).is_ok())?;
    Some((T::deserialize(rest).ok()?, false))
}

/// What is left of a list or a map without the parts that cannot be read. `None` when it is neither to
/// whoever reads it, as a vector is not: then nothing in it is looked at, however much that is.
fn salvage(saved: &Value, can_read: &dyn Fn(&Value) -> bool) -> Option<Value> {
    if can_read(saved) {
        return Some(saved.clone());
    }
    let part = |own: &Value, alone: &dyn Fn(&Value) -> Value| {
        let can_read = |own: &Value| can_read(&alone(own));
        let left = match own {
            // An object in here is a value of its own, or a map that nothing tells from one.
            Value::Object(_) => can_read(own).then(|| own.clone()),
            _ => salvage(own, &can_read),
        };
        left.or_else(|| can_read(&Value::Null).then_some(Value::Null))
    };
    let rest = match saved {
        // Each as the only one there is.
        Value::Array(parts) if can_read(&json!([])) => {
            let left = parts.iter().map(|own| part(own, &|own| json!([own])));
            left.flatten().collect()
        }
        // One of a fixed length: each as the only one that is not null.
        Value::Array(parts) if can_read(&json!(vec![Value::Null; parts.len()])) => {
            let read = |(i, own): (usize, &Value)| {
                part(own, &|own| {
                    let mut list = vec![Value::Null; parts.len()];
                    list[i] = own.clone();
                    Value::Array(list)
                })
            };
            parts.iter().enumerate().filter_map(read).collect()
        }
        Value::Object(parts) => {
            let read = |(key, own): (&String, &Value)| {
                let left = part(own, &|own| json!({ key.as_str(): own }))?;
                Some((key.clone(), left))
            };
            Value::Object(parts.iter().filter_map(read).collect::<Map<_, _>>())
        }
        _ => return None,
    };
    can_read(&rest).then_some(rest)
}

/// Whether a `T` is a map. Both a map and a struct are saved as an object, and half a struct is none. One
/// with something flattened into it asks serde for a map, and is taken for one.
fn is_map<T: DeserializeOwned>() -> bool {
    let asks_for_map = Cell::new(false);
    let _ = T::deserialize(Probe(&asks_for_map));
    asks_for_map.get()
}

/// Has nothing to read, and notes whether it is asked for a map.
struct Probe<'a>(&'a Cell<bool>);

impl<'de> Deserializer<'de> for Probe<'_> {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
        Err(Error::custom("nothing to read"))
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.0.set(true);
        self.deserialize_any(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf unit
        unit_struct seq tuple tuple_struct struct enum identifier ignored_any
    }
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

    /// What is read of `saved`, which is not all of it.
    fn part_of<T: DeserializeOwned>(saved: Value) -> Option<T> {
        let (value, is_whole) = decode(&saved)?;
        assert!(!is_whole, "{saved}");
        Some(value)
    }

    #[test]
    fn a_part_that_cannot_be_read_costs_only_itself() {
        let broken = json!([1, "x", 3]);
        let read = part_of::<Vec<Option<i32>>>(broken.clone());
        assert_eq!(read, Some(vec![Some(1), None, Some(3)]));
        assert_eq!(part_of::<Vec<i32>>(broken.clone()), Some(vec![1, 3]));
        let nested = part_of::<Vec<Vec<Option<i32>>>>(json!([[1], &broken, 5]));
        let expected = vec![vec![Some(1)], vec![Some(1), None, Some(3)]];
        assert_eq!(nested, Some(expected), "as far in as there are lists");

        type Named = BTreeMap<String, Option<i32>>;
        let named = part_of::<Named>(json!({"a": 1, "b": "x"}));
        let expected = Named::from([("a".into(), Some(1)), ("b".into(), None)]);
        assert_eq!(named, Some(expected.clone()));
        let maybe = part_of::<Option<Named>>(json!({"a": 1, "b": "x"}));
        assert_eq!(maybe, Some(Some(expected)));
        let slots = part_of::<[Option<i32>; 3]>(broken);
        assert_eq!(slots, Some([Some(1), None, Some(3)]));
        let pairs = part_of::<Vec<(Vec2, i32)>>(json!([[[1.0, 2.0], 3], [[1.0], 4]]));
        assert_eq!(pairs, Some(vec![(Vec2::new(1.0, 2.0), 3)]));
    }

    #[test]
    fn what_is_one_value_is_read_as_a_whole_or_not_at_all() {
        #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        struct Loose {
            a: i32,
            b: i32,
        }
        let half = json!({"a": 1, "b": "x"});
        assert_eq!(decode::<Loose>(&half), None, "though each has a default");
        assert_eq!(decode::<Option<Loose>>(&half), None);
        assert_eq!(decode::<Vec2>(&json!([1.0, "x"])), None);
        assert_eq!(decode::<(i32, i32)>(&json!([1, "x"])), None);
        assert_eq!(decode::<i32>(&json!("x")), None);
        assert_eq!(decode::<Vec<i32>>(&json!("x")), None);
        assert_eq!(
            part_of::<Vec<Loose>>(json!([half, {"b": 2}])),
            Some(vec![Loose { a: 0, b: 2 }])
        );
        assert_eq!(
            decode::<Loose>(&json!({"a": 1})),
            Some((Loose { a: 1, b: 0 }, true))
        );
    }

    /// Everything in there tried by itself, with what is around it, would take minutes.
    #[test]
    fn what_is_nested_deeper_than_the_type_is_not_looked_at() {
        let mut deep = json!(vec!["x"; 20_000]);
        for _ in 0..200 {
            deep = json!([deep]);
        }
        assert_eq!(part_of::<Vec<i32>>(deep), Some(vec![]));
    }

    #[test]
    fn what_serde_cannot_write_is_null() {
        let keyed_by_list = BTreeMap::from([(vec![1], 2)]);
        assert_eq!(encode(&keyed_by_list), Value::Null);
    }
}
