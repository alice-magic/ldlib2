//! `com.lowdragmc.lowdraglib2.syncdata.rpc` — calling a holder's method from the other side.
//!
//! Java finds `@RPCMethod` methods by reflection, works out whether the first argument is the
//! sender, resolves an `IDirectAccessor` per parameter, and marshals arguments through
//! `RegistryFriendlyByteBuf`. Rust declares the method instead: [`RpcMethod`] carries its own
//! metadata and an invocation closure, and [`RpcMethodMeta::first_arg_sender`] is a flag rather
//! than something detected from a signature.
//!
//! Argument marshalling goes through [`wire`](crate::syncdata::wire), so `args2Bytes` and
//! `bytes2Args` are the same round trip the rest of the module uses.

use crate::syncdata::accessor::TypeDesc;
use crate::syncdata::wire::{Reader, Writer};
use serde_json::Value;
use std::rc::Rc;

/// One parameter of an RPC method.
#[derive(Debug, Clone)]
pub struct RpcArgMeta {
    /// The parameter's name, for diagnostics.
    pub name: String,
    /// Its declared shape.
    pub ty: TypeDesc,
}

/// `RPCMethodMeta` — what an RPC method needs to be found and called.
#[derive(Debug, Clone)]
pub struct RpcMethodMeta {
    /// The method's name, as `@RPCMethod("otherName")` would rename it.
    pub name: String,
    /// `isFirstArgSender` — whether argument zero is the sender rather than a real parameter.
    pub first_arg_sender: bool,
    /// The declared parameters, sender excluded.
    pub args: Vec<RpcArgMeta>,
}

impl RpcMethodMeta {
    /// Declare a method whose first argument is the sender.
    pub fn with_sender(name: impl Into<String>, args: Vec<RpcArgMeta>) -> Self {
        Self {
            name: name.into(),
            first_arg_sender: true,
            args,
        }
    }

    /// Declare a method taking only values.
    pub fn without_sender(name: impl Into<String>, args: Vec<RpcArgMeta>) -> Self {
        Self {
            name: name.into(),
            first_arg_sender: false,
            args,
        }
    }

    /// How many real parameters the method takes.
    pub fn arg_count(&self) -> usize {
        self.args.len()
    }

    /// `serializeArgs` — the arguments as bytes, ready for the wire.
    pub fn serialize_args(&self, args: &[Value]) -> Vec<u8> {
        let mut writer = Writer::new();
        for arg in args {
            writer.write_value(arg);
        }
        writer.into_bytes()
    }

    /// `bytes2Args` — read the arguments back.
    pub fn bytes_to_args(&self, bytes: &[u8]) -> Vec<Value> {
        let mut reader = Reader::new(bytes);
        let mut args = Vec::with_capacity(self.args.len());
        while reader.remaining() > 0 {
            args.push(reader.read_value());
        }
        args
    }
}

/// `IRPCSender` — the side that receives a call.
pub trait RpcSender {
    /// Deliver one call. `method` is the declared name; `args` excludes the sender when
    /// [`RpcMethodMeta::first_arg_sender`] is set.
    fn send_rpc(&self, method: &str, args: &[Value]);
}

/// What calling an [`RpcMethod`] does.
pub type InvokeFn = Rc<dyn Fn(&dyn RpcSender, &[Value])>;

/// An `@RPCMethod` method, declared rather than reflected.
pub struct RpcMethod {
    meta: RpcMethodMeta,
    invoke: InvokeFn,
}

impl RpcMethod {
    /// Declare a method. `invoke` receives the sender and the arguments, sender excluded.
    pub fn new(
        meta: RpcMethodMeta,
        invoke: impl Fn(&dyn RpcSender, &[Value]) + 'static,
    ) -> Self {
        Self {
            meta,
            invoke: Rc::new(invoke),
        }
    }

    /// The metadata.
    pub fn meta(&self) -> &RpcMethodMeta {
        &self.meta
    }

    /// `RPCMethodMeta.invoke`.
    pub fn call(&self, sender: &dyn RpcSender, args: &[Value]) {
        (self.invoke)(sender, args);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Recorder {
        seen: std::cell::RefCell<Vec<(String, Vec<Value>)>>,
    }

    impl RpcSender for Recorder {
        fn send_rpc(&self, method: &str, args: &[Value]) {
            self.seen.borrow_mut().push((method.to_string(), args.to_vec()));
        }
    }

    #[test]
    fn args_round_trip_through_bytes() {
        let meta = RpcMethodMeta::without_sender(
            "give",
            vec![
                RpcArgMeta {
                    name: "amount".into(),
                    ty: TypeDesc::Named("Int"),
                },
                RpcArgMeta {
                    name: "name".into(),
                    ty: TypeDesc::Named("String"),
                },
            ],
        );

        let args = vec![json!(5), json!("sword")];
        let bytes = meta.serialize_args(&args);
        assert_eq!(meta.bytes_to_args(&bytes), args);
        assert_eq!(meta.arg_count(), 2);
    }

    #[test]
    fn empty_args_round_trip() {
        let meta = RpcMethodMeta::without_sender("ping", vec![]);
        assert!(meta.serialize_args(&[]).is_empty());
        assert!(meta.bytes_to_args(&[]).is_empty());
    }

    #[test]
    fn sender_flag_is_recorded_not_detected() {
        let with = RpcMethodMeta::with_sender("touch", vec![]);
        let without = RpcMethodMeta::without_sender("tick", vec![]);
        assert!(with.first_arg_sender);
        assert!(!without.first_arg_sender);
    }

    #[test]
    fn invoke_reaches_the_sender() {
        let method = RpcMethod::new(
            RpcMethodMeta::with_sender("greet", vec![]),
            |sender, _args| sender.send_rpc("greet", &[]),
        );

        let recorder = Recorder {
            seen: std::cell::RefCell::new(Vec::new()),
        };
        method.call(&recorder, &[]);
        assert_eq!(recorder.seen.borrow()[0].0, "greet");
    }

    #[test]
    fn invoke_passes_arguments_through() {
        let method = RpcMethod::new(
            RpcMethodMeta::without_sender(
                "add",
                vec![RpcArgMeta {
                    name: "n".into(),
                    ty: TypeDesc::Named("Int"),
                }],
            ),
            |sender, args| sender.send_rpc("add", args),
        );

        let recorder = Recorder {
            seen: std::cell::RefCell::new(Vec::new()),
        };
        method.call(&recorder, &[json!(7)]);
        assert_eq!(recorder.seen.borrow()[0].1, vec![json!(7)]);
    }
}