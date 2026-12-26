//! `syncdata` — a value to bytes and back, and what of that is the wire format.

mod harness;

use std::hint::black_box;

use ldlib2::syncdata::{Reader, Writer, decode, encode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    id: u32,
    name: String,
    weight: f32,
    is_enabled: bool,
}

fn entries(count: u32) -> Vec<Entry> {
    let entry = |id| Entry {
        id,
        name: format!("mymod:entry_{id}"),
        weight: id as f32 * 0.37,
        is_enabled: id % 2 == 0,
    };
    (0..count).map(entry).collect()
}

fn write(value: &Value) -> Vec<u8> {
    let mut writer = Writer::new();
    writer.write_value(value);
    writer.into_bytes()
}

fn main() {
    harness::header("syncdata, per list of entries with four fields");
    let mut sizes = Vec::new();
    for count in [10, 100, 1000] {
        let list = entries(count);
        let value = encode(&list);
        let bytes = write(&value);
        let text = serde_json::to_vec(&value).expect("a value is JSON");
        let read = decode::<Vec<Entry>>(&Reader::new(&bytes).read_value());
        assert_eq!(read, Some((list.clone(), true)), "what is written is what is read");

        harness::case(&format!("{count} entries are written to bytes"), 1, || write(&encode(black_box(&list))));
        harness::case(&format!("{count} entries are read from bytes"), 1, || {
            decode::<Vec<Entry>>(&Reader::new(black_box(&bytes)).read_value())
        });
        if count == 1000 {
            harness::case("The wire format alone writes those 1000", 1, || write(black_box(&value)));
            harness::case("The wire format alone reads those 1000", 1, || Reader::new(black_box(&bytes)).read_value());
            harness::case("JSON text of those 1000 is written", 1, || {
                serde_json::to_vec(black_box(&value))
            });
            harness::case("JSON text of those 1000 is read", 1, || {
                serde_json::from_slice::<Value>(black_box(&text))
            });
        }
        sizes.push(format!("{count} entries: {} bytes, and {} as JSON text", bytes.len(), text.len()));
    }
    println!("\n{}", sizes.join("\n"));
}
