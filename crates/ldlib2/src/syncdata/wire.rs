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
/// not throw, and a save file that ends early should cost the value, not the process.
#[derive(Debug)]
pub struct Reader<'a> {
    cursor: Cursor<&'a [u8]>,
}

/// The largest single length prefix honoured, so a corrupt varint costs an empty value instead of an
/// allocation nobody can fill.
const MAX_LEN: usize = 1 << 20;

impl<'a> Reader<'a> {
    /// Wrap a byte slice.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            cursor: Cursor::new(bytes),
        }
    }

    /// How many bytes are left unread.
    pub fn remaining(&self) -> usize {
        self.cursor.get_ref().len() - self.cursor.position() as usize
    }

    fn read_byte(&mut self) -> u8 {
        let mut b = [0u8; 1];
        match self.cursor.read_exact(&mut b) {
            Ok(()) => b[0],
            Err(_) => NULL,
        }
    }

    /// A length prefix, clamped to what is actually left in the buffer.
    fn read_len(&mut self) -> usize {
        (self.read_var_int() as usize).min(self.remaining()).min(MAX_LEN)
    }

    /// `readBoolean`.
    pub fn read_bool(&mut self) -> bool {
        matches!(self.read_byte(), TRUE)
    }

    /// `readVarInt`.
    pub fn read_var_int(&mut self) -> u64 {
        let mut result = 0u64;
        let mut shift = 0;
        loop {
            let byte = self.read_byte();
            result |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 || shift >= 63 {
                break;
            }
            shift += 7;
        }
        result
    }

    /// `readUtf`.
    pub fn read_str(&mut self) -> String {
        let len = self.read_len();
        let mut buf = vec![0u8; len];
        let _ = self.cursor.read_exact(&mut buf);
        String::from_utf8(buf).unwrap_or_default()
    }

    /// `readByteArray`.
    pub fn read_bytes(&mut self) -> Vec<u8> {
        let len = self.read_len();
        let mut buf = vec![0u8; len];
        let _ = self.cursor.read_exact(&mut buf);
        buf
    }

    /// Read a value written by [`Writer::write_value`].
    pub fn read_value(&mut self) -> Value {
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
                let mut b = [0u8; 8];
                let _ = self.cursor.read_exact(&mut b);
                Value::Number(
                    Number::from_f64(f64::from_le_bytes(b)).unwrap_or_else(|| Number::from(0)),
                )
            }
            STRING => Value::String(self.read_str()),
            ARRAY => {
                let len = self.read_len();
                Value::Array((0..len).map(|_| self.read_value()).collect())
            }
            OBJECT => {
                let len = self.read_len();
                let mut map = Map::with_capacity(len);
                for _ in 0..len {
                    let key = self.read_str();
                    let value = self.read_value();
                    map.insert(key, value);
                }
                Value::Object(map)
            }
            _ => Value::Null,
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
}