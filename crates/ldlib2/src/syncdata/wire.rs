//! The stream side of syncdata: [`Writer`] and [`Reader`].
//!
//! Java has two representations — a `DynamicOps<T>` codec for saves and the initial sync, and a
//! `RegistryFriendlyByteBuf` with a per-type `StreamCodec` for everything after it. Rust keeps one
//! value representation, [`serde_json::Value`], and this module gives it a compact binary form so
//! that [`crate::syncdata::holder::SyncPacketBatch`]'s `byte[]` is still a byte array rather than
//! JSON text.
//!
//! Numbers keep their width on purpose: an integer stays an integer, because a config file that
//! turns `5` into `5.0` is the exact bug [`crate::utils::Number`] exists to prevent. Signed and
//! unsigned integers get separate tags rather than one zig-zagged path, so a `u64` above
//! `i64::MAX` survives too.

use serde_json::{Map, Number, Value};
use std::io::{Cursor, Read};

/// Tag bytes. One per JSON shape, plus two for numbers so width and sign survive.
const NULL: u8 = 0;
const FALSE: u8 = 1;
const TRUE: u8 = 2;
const SIGNED: u8 = 3;
const UNSIGNED: u8 = 4;
const FLOAT: u8 = 5;
const STRING: u8 = 6;
const ARRAY: u8 = 7;
const OBJECT: u8 = 8;

/// Appends values to a byte buffer.
#[derive(Debug, Default)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    /// An empty writer.
    pub fn new() -> Self {
        Self::default()
    }

    /// The bytes written so far.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    /// Take the buffer, leaving an empty one behind.
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// `writeBoolean`.
    pub fn write_bool(&mut self, v: bool) {
        self.buf.push(if v { TRUE } else { FALSE });
    }

    /// `writeVarInt`, as Mojang's buffers do it.
    pub fn write_var_int(&mut self, mut v: u64) {
        loop {
            let byte = (v as u8) & 0x7f;
            v >>= 7;
            if v == 0 {
                self.buf.push(byte);
                break;
            }
            self.buf.push(byte | 0x80);
        }
    }

    /// `writeUtf`.
    pub fn write_str(&mut self, s: &str) {
        self.write_var_int(s.len() as u64);
        self.buf.extend_from_slice(s.as_bytes());
    }

    /// `writeByteArray`.
    pub fn write_bytes(&mut self, b: &[u8]) {
        self.write_var_int(b.len() as u64);
        self.buf.extend_from_slice(b);
    }

    /// Write any [`Value`], keeping integers integral and signed.
    pub fn write_value(&mut self, v: &Value) {
        match v {
            Value::Null => self.buf.push(NULL),
            Value::Bool(b) => self.write_bool(*b),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    self.buf.push(SIGNED);
                    // Zig-zag, so a negative number stays short under varint.
                    self.write_var_int(((i << 1) ^ (i >> 63)) as u64);
                } else if let Some(u) = n.as_u64() {
                    self.buf.push(UNSIGNED);
                    self.write_var_int(u);
                } else {
                    self.buf.push(FLOAT);
                    self.buf
                        .extend_from_slice(&n.as_f64().unwrap_or_default().to_le_bytes());
                }
            }
            Value::String(s) => {
                self.buf.push(STRING);
                self.write_str(s);
            }
            Value::Array(items) => {
                self.buf.push(ARRAY);
                self.write_var_int(items.len() as u64);
                for item in items {
                    self.write_value(item);
                }
            }
            Value::Object(map) => {
                self.buf.push(OBJECT);
                self.write_var_int(map.len() as u64);
                for (k, value) in map {
                    self.write_str(k);
                    self.write_value(value);
                }
            }
        }
    }
}

/// Reads what a [`Writer`] wrote.
///
/// A truncated or corrupt buffer reads as zeros and empties rather than panicking: this library does
/// not throw, and a save file that ends early should cost the value, not the process. Where Java does
/// throw, [`has_failed`](Self::has_failed) is true from there on. Whoever is about to do something with
/// what was read has to ask first, since a zero that was made up looks like any other.
#[derive(Debug)]
pub struct Reader<'a> {
    cursor: Cursor<&'a [u8]>,
    depth: u32,
    has_failed: bool,
}

/// The largest single length honoured, so a corrupt varint costs an empty value instead of an
/// allocation nobody can fill. What is longer has [failed](Reader::has_failed): only the beginning of it
/// is read, if that makes sense by itself, and the rest is passed over.
const MAX_LEN: usize = 1 << 20;

/// How deep [`Reader::read_value`] will nest. Two bytes open a list, so without a limit a packet of a
/// few hundred kilobytes is a stack overflow. What is nested deeper has [failed](Reader::has_failed). It
/// is null, and is passed over without nesting, so whatever comes after it is still read from the right
/// place.
const MAX_DEPTH: u32 = 256;

impl<'a> Reader<'a> {
    /// Wrap a byte slice.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            cursor: Cursor::new(bytes),
            depth: 0,
            has_failed: false,
        }
    }

    /// How many bytes are left unread.
    pub fn remaining(&self) -> usize {
        self.cursor.get_ref().len() - self.cursor.position() as usize
    }

    /// Whether something so far was not all there, or not what a [`Writer`] writes.
    pub fn has_failed(&self) -> bool {
        self.has_failed
    }

    /// Nobody can tell what the rest of it is.
    pub(super) fn fail(&mut self) {
        self.has_failed = true;
    }

    fn read_array<const N: usize>(&mut self) -> [u8; N] {
        let mut bytes = [0; N];
        self.has_failed |= self.cursor.read_exact(&mut bytes).is_err();
        bytes
    }

    fn read_byte(&mut self) -> u8 {
        let [byte] = self.read_array();
        byte
    }

    /// A length prefix, clamped to what is actually left in the buffer.
    fn read_len(&mut self) -> usize {
        let len = self.read_var_int();
        let left = self.remaining();
        self.has_failed |= len > left as u64;
        usize::try_from(len).map_or(left, |len| len.min(left))
    }

    /// The bytes behind a length prefix, and no more than [`MAX_LEN`] of them.
    fn read_block(&mut self) -> &'a [u8] {
        let len = self.read_len();
        let bytes: &'a [u8] = self.cursor.get_ref();
        let start = self.cursor.position() as usize;
        self.cursor.set_position((start + len) as u64);
        self.has_failed |= len > MAX_LEN;
        &bytes[start..start + len.min(MAX_LEN)]
    }

    /// `readBoolean`.
    pub fn read_bool(&mut self) -> bool {
        let byte = self.read_byte();
        self.has_failed |= !matches!(byte, FALSE | TRUE);
        byte == TRUE
    }

    /// `readVarInt`.
    pub fn read_var_int(&mut self) -> u64 {
        let mut result = 0u64;
        let mut shift = 0;
        loop {
            let byte = self.read_byte();
            result |= ((byte & 0x7f) as u64) << shift;
            if shift == 63 {
                // There is room for one more bit.
                self.has_failed |= byte > 1;
                break;
            }
            if byte & 0x80 == 0 {
                break;
            }
            shift += 7;
        }
        result
    }

    /// `readUtf`.
    pub fn read_str(&mut self) -> String {
        let text = String::from_utf8(self.read_block().to_vec());
        self.has_failed |= text.is_err();
        text.unwrap_or_default()
    }

    /// `readByteArray`.
    pub fn read_bytes(&mut self) -> Vec<u8> {
        self.read_block().to_vec()
    }

    /// Read a value written by [`Writer::write_value`].
    pub fn read_value(&mut self) -> Value {
        if self.depth >= MAX_DEPTH {
            self.fail();
            self.skip_value();
            return Value::Null;
        }
        self.depth += 1;
        let value = self.read_value_inner();
        self.depth -= 1;
        value
    }

    /// Moves past one value. What is still open is kept in a list and not on the stack.
    fn skip_value(&mut self) {
        // How many more entries each has, and whether they have names.
        let mut open = vec![(1, false)];
        while let Some((left, is_named)) = open.last_mut() {
            if *left == 0 || self.remaining() == 0 {
                open.pop();
                continue;
            }
            *left -= 1;
            if *is_named {
                self.read_block();
            }
            match self.read_byte() {
                SIGNED | UNSIGNED => {
                    self.read_var_int();
                }
                FLOAT => {
                    self.read_float();
                }
                STRING => {
                    self.read_block();
                }
                ARRAY => open.push((self.read_len(), false)),
                OBJECT => open.push((self.read_len(), true)),
                _ => {}
            }
        }
    }

    fn read_float(&mut self) -> f64 {
        f64::from_le_bytes(self.read_array())
    }

    /// Reads as many entries as a length prefix says, and no more than there are bytes for: neither the
    /// time nor the memory it takes is for the prefix to decide. Those past [`MAX_LEN`] are dropped.
    fn read_entries(&mut self, mut read: impl FnMut(&mut Self, bool)) {
        for i in 0..self.read_len() {
            let is_kept = i < MAX_LEN;
            if self.remaining() == 0 || !is_kept {
                self.fail();
            }
            if self.remaining() == 0 {
                break;
            }
            read(self, is_kept);
        }
    }

    fn read_value_inner(&mut self) -> Value {
        match self.read_byte() {
            NULL => Value::Null,
            FALSE => Value::Bool(false),
            TRUE => Value::Bool(true),
            SIGNED => {
                let raw = self.read_var_int();
                // Zig-zag decode: the low bit is the sign, the rest is the magnitude.
                let decoded = (raw >> 1) as i64 ^ -((raw & 1) as i64);
                Value::Number(Number::from(decoded))
            }
            UNSIGNED => Value::Number(Number::from(self.read_var_int())),
            FLOAT => {
                let number = Number::from_f64(self.read_float());
                self.has_failed |= number.is_none();
                Value::Number(number.unwrap_or_else(|| Number::from(0)))
            }
            STRING => Value::String(self.read_str()),
            ARRAY => {
                let mut items = Vec::new();
                self.read_entries(|reader, is_kept| {
                    if is_kept {
                        items.push(reader.read_value());
                    } else {
                        reader.skip_value();
                    }
                });
                Value::Array(items)
            }
            OBJECT => {
                let mut map = Map::new();
                self.read_entries(|reader, is_kept| {
                    let key = reader.read_str();
                    if is_kept {
                        map.insert(key, reader.read_value());
                    } else {
                        reader.skip_value();
                    }
                });
                Value::Object(map)
            }
            _ => {
                self.fail();
                Value::Null
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scalars_round_trip() {
        for value in [
            json!(null),
            json!(true),
            json!(false),
            json!(0),
            json!(5),
            json!(-7),
            json!("hi"),
            json!(1.5),
        ] {
            let mut w = Writer::new();
            w.write_value(&value);
            let mut r = Reader::new(w.as_bytes());
            assert_eq!(r.read_value(), value, "round trip of {value}");
            assert!(!r.has_failed() && r.remaining() == 0);
        }
    }

    #[test]
    fn containers_round_trip() {
        let value = json!({
            "a": [1, 2, 3],
            "b": {"c": "d"},
            "e": [],
        });
        let mut w = Writer::new();
        w.write_value(&value);
        let mut r = Reader::new(w.as_bytes());
        assert_eq!(r.read_value(), value);
    }

    #[test]
    fn var_int_matches_mojang() {
        let mut w = Writer::new();
        w.write_var_int(0);
        w.write_var_int(127);
        w.write_var_int(128);
        w.write_var_int(300);
        let mut r = Reader::new(w.as_bytes());
        assert_eq!(
            (
                r.read_var_int(),
                r.read_var_int(),
                r.read_var_int(),
                r.read_var_int()
            ),
            (0, 127, 128, 300)
        );
    }

    #[test]
    fn booleans_strings_and_bytes_round_trip() {
        let mut w = Writer::new();
        w.write_bool(true);
        w.write_bool(false);
        w.write_str("kittikorn");
        w.write_bytes(&[1, 2, 3]);
        let mut r = Reader::new(w.as_bytes());
        assert!(r.read_bool());
        assert!(!r.read_bool());
        assert_eq!(r.read_str(), "kittikorn");
        assert_eq!(r.read_bytes(), vec![1, 2, 3]);
    }

    #[test]
    fn remaining_counts_down() {
        let mut w = Writer::new();
        w.write_str("abcd");
        let r = Reader::new(w.as_bytes());
        assert_eq!(r.remaining(), 5);
    }

    #[test]
    fn a_truncated_buffer_reads_as_empties_not_panic() {
        // A length prefix far past the end of the buffer, which is what a corrupt varint looks like.
        let mut w = Writer::new();
        w.write_var_int(u64::from(u32::MAX));
        let bytes = w.as_bytes();
        let mut r = Reader::new(bytes);
        assert!(r.read_bytes().is_empty());

        let mut w = Writer::new();
        w.write_var_int(u64::from(u32::MAX));
        let mut r = Reader::new(w.as_bytes());
        assert_eq!(r.read_str(), "");

        // A length that fits reads all of it.
        let mut w = Writer::new();
        w.write_bytes(&[9, 8, 7]);
        let mut r = Reader::new(w.as_bytes());
        assert_eq!(r.read_bytes(), vec![9, 8, 7]);

        // A prefix asking for more than is left returns what is there, not zeros.
        let mut r = Reader::new(&[7, 1, 2]);
        assert_eq!(r.read_bytes(), vec![1, 2]);
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn nesting_past_the_depth_limit_stops_instead_of_overflowing() {
        // Twice the limit, one child per level, and no leaf at the bottom: the recursion has to stop
        // somewhere and still consume the whole buffer. An array, because an object would need a key
        // per entry and this buffer is hand-built.
        let mut w = Writer::new();
        for _ in 0..(MAX_DEPTH * 2) {
            w.buf.push(ARRAY);
            w.write_var_int(1);
        }
        let mut r = Reader::new(w.as_bytes());
        let value = r.read_value();
        assert!(value.is_array());
        assert_eq!(r.remaining(), 0);

        // As deep as a buffer can make it, on a stack that has room for the limit and not much else.
        for bottomless in [vec![ARRAY, 1], vec![OBJECT, 1, 0]] {
            let bytes = bottomless.repeat(200_000);
            let small = std::thread::Builder::new().stack_size(1 << 20);
            let reading = small.spawn(move || {
                let mut r = Reader::new(&bytes);
                r.read_value();
                r.remaining()
            });
            assert_eq!(reading.unwrap().join().unwrap(), 0);
        }

        // A shallow value is untouched by the limit.
        let value = json!([[[1, 2], [3]], {"a": true}]);
        let mut w = Writer::new();
        w.write_value(&value);
        let mut r = Reader::new(w.as_bytes());
        assert_eq!(r.read_value(), value);
    }

    #[test]
    fn what_comes_after_something_too_deep_is_still_read() {
        let leaf = json!({"n": -7, "f": 1.5, "s": "text", "l": [1, {"k": null}], "u": u64::MAX});
        let deep = (0..MAX_DEPTH + 40).fold(leaf, |inner, _| json!([inner, "beside"]));
        let mut w = Writer::new();
        w.write_value(&deep);
        w.write_value(&json!("next"));
        let mut r = Reader::new(w.as_bytes());
        let mut read = &r.read_value();
        let mut depth = 0;
        while let Some(items) = read.as_array() {
            assert_eq!(
                items[1],
                if depth < MAX_DEPTH - 1 {
                    json!("beside")
                } else {
                    json!(null)
                }
            );
            read = &items[0];
            depth += 1;
        }
        assert_eq!(
            (depth, read),
            (MAX_DEPTH, &Value::Null),
            "cut off at the limit"
        );
        assert_eq!(r.read_value(), json!("next"));
    }

    #[test]
    fn a_length_does_not_decide_how_much_is_read() {
        // Each list says it has a million entries. Believing all of them would take gigabytes.
        let mut w = Writer::new();
        for _ in 0..MAX_DEPTH {
            w.buf.push(ARRAY);
            w.write_var_int(MAX_LEN as u64);
        }
        w.buf.resize(w.buf.len() + MAX_LEN, NULL);
        let mut value = Reader::new(w.as_bytes()).read_value();
        let mut entries = 0;
        while let Some(items) = value.as_array_mut() {
            entries += items.len();
            value = items.swap_remove(0);
        }
        assert!(entries <= w.as_bytes().len(), "{entries}");
        let mut r = Reader::new(&[ARRAY, 9, TRUE]);
        assert_eq!((r.read_value(), r.has_failed()), (json!([true]), true));
    }

    #[test]
    fn a_reader_knows_when_it_makes_something_up() {
        let value = json!([1, -300, 2.5, "é", null, true, {"k": [u64::MAX, i64::MIN]}]);
        let mut w = Writer::new();
        w.write_value(&value);
        let bytes = w.as_bytes();
        let mut whole = Reader::new(bytes);
        assert_eq!((whole.read_value(), whole.has_failed()), (value, false));
        for len in 0..bytes.len() {
            let mut r = Reader::new(&bytes[..len]);
            r.read_value();
            assert!(r.has_failed(), "{len} bytes of it");
            r.read_value();
            assert!(r.has_failed(), "and it does not forget");
        }

        for wrong in [
            &[9][..],
            &[STRING, 1, 0xff],
            &[UNSIGNED, 255, 255, 255, 255, 255, 255, 255, 255, 255, 2],
            &[FLOAT, 0, 0, 0, 0, 0, 0, 0xf0, 0x7f],
        ] {
            let mut r = Reader::new(wrong);
            r.read_value();
            assert!(r.has_failed(), "{wrong:?}");
        }
        let mut r = Reader::new(&[7]);
        assert!(!r.read_bool() && r.has_failed());
    }

    #[test]
    fn what_is_too_long_is_cut_short_and_passed_over() {
        let long = "x".repeat(MAX_LEN + 5);
        let mut w = Writer::new();
        w.write_str(&long);
        w.write_bytes(long.as_bytes());
        w.write_value(&json!(vec![1; MAX_LEN + 5]));
        w.write_value(&json!("next"));
        let mut r = Reader::new(w.as_bytes());
        assert_eq!((r.read_str().len(), r.has_failed()), (MAX_LEN, true));
        assert_eq!(r.read_bytes().len(), MAX_LEN);
        assert_eq!(r.read_value().as_array().unwrap().len(), MAX_LEN);
        assert_eq!(r.read_value(), json!("next"));
    }
}
