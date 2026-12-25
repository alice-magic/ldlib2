//! The imports of `getrandom` and `uuid`, as those two write them.

use std::mem::MaybeUninit;

use wasm_bindgen::host::stir;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
unsafe extern "C" {
    #[wasm_bindgen(js_namespace = ["globalThis", "crypto"], js_name = getRandomValues, catch)]
    fn get_random_values(buf: &mut [MaybeUninit<u8>]) -> Result<(), JsValue>;
    #[cfg(target_feature = "atomics")]
    fn get_random_values(buf: &js_sys::Uint8Array) -> Result<(), JsValue>;
    #[wasm_bindgen(js_namespace = Date, catch)]
    fn now() -> Result<f64, JsValue>;
}

fn random() -> Result<[u8; 20], JsValue> {
    let mut bytes = [MaybeUninit::new(0); 20];
    get_random_values(&mut bytes)?;
    // SAFETY: each was given a value where it was made.
    Ok(bytes.map(|byte| unsafe { byte.assume_init() }))
}

#[test]
fn nothing_is_random_before_the_clock_was_mixed_in() {
    assert!(random().is_err());
    stir(5);
    let (first, second) = (random().unwrap(), random().unwrap());
    assert_ne!(first, second);
    assert_ne!(first[..8], first[8..16]);
    assert_eq!(now().unwrap_throw(), 5.0);
}
