//! `utils.consumer` — `Consumer4` to `Consumer16`. Nothing is ported, deliberately.
//!
//! `java.util.function` stops at two arguments, so Java needs an interface per arity to name a lambda
//! that takes more. Rust closures have an arity of their own:
//!
//! | Java | Rust |
//! |---|---|
//! | a `Consumer4<A, B, C, D>` parameter | `impl Fn(A, B, C, D)` |
//! | a `Consumer4<A, B, C, D>` field | `Box<dyn Fn(A, B, C, D)>`, or `Rc` to share it |
//! | `consumer.accept(a, b, c, d)` | `consumer(a, b, c, d)` |
//!
//! A table of thirteen type aliases would not earn its place either. `Consumer4<A, B, C, D>` is no
//! shorter than the type it would stand for, and an alias has to settle on one of `Fn` or `FnMut`,
//! `Box` or `Rc`, when that choice belongs to whoever stores the closure.
//!
//! The one Java caller, `RPCEventBuilder`, uses the arity to pair each argument with its class. An
//! [`RpcEvent`](crate::gui::sync::RpcEvent) takes one argument, which may be a tuple, so it never needs one.
