//! `com.lowdragmc.lowdraglib2.syncdata.rpc` — calling a holder's method from the other side.
//!
//! Java finds `@RPCMethod` methods by reflection, and an accessor for each parameter. Rust declares the
//! method instead: an [`RpcMethod`] is a name, the arguments it takes, and a closure. It is added to
//! the [`FieldHolder`](crate::syncdata::FieldHolder) of its type, next to the fields, as the methods
//! are in `ManagedFieldHolder`.
//!
//! - A Java method may ask for the sender by having it as its first parameter. The closure is always
//!   given it, so there is no `isFirstArgSender` to work out.
//! - An argument is a [`Value`] and is not checked against its [`TypeDesc`]. The closure has to decode
//!   it anyway, and only the closure can say what to do when that fails.
//! - `RPCPacketHandler`, which `RPCMethodMeta` implements for methods that belong to no object, is part
//!   of `networking`.
//!
//! [`RpcManagedHolder`](crate::syncdata::RpcManagedHolder) is what sends and receives calls.

use crate::syncdata::accessor::TypeDesc;
use crate::syncdata::wire::{Reader, Writer};
use serde_json::Value;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;
use uuid::Uuid;

/// `RPCSender` — which side a call came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RpcSender {
    /// `ofServer()`.
    Server,
    /// `ofClient(player)`.
    Client {
        /// `asPlayer`. The caller finds the player by it.
        player: Uuid,
    },
}

impl RpcSender {
    /// `isServer`.
    pub fn is_server(&self) -> bool {
        matches!(self, Self::Server)
    }

    /// `isRemote`.
    pub fn is_remote(&self) -> bool {
        !self.is_server()
    }

    /// `asPlayer` — the player who sent it, unless it was the server.
    pub fn player(&self) -> Option<Uuid> {
        match self {
            Self::Server => None,
            Self::Client { player } => Some(*player),
        }
    }
}

/// Why a call did not go through. Java throws where it is sent, and logs where it is received.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RpcError {
    /// There is no managed object with this index.
    UnknownObject(u64),
    /// The object has no method of this name.
    UnknownMethod(String),
    /// The call was damaged on the way.
    Malformed,
    /// Not as many arguments as the method takes.
    ArgumentCount {
        /// How many it takes.
        expected: usize,
    },
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownObject(index) => write!(f, "no managed object {index}"),
            Self::UnknownMethod(name) => write!(f, "no RPC method {name:?}"),
            Self::Malformed => write!(f, "the call cannot be read"),
            Self::ArgumentCount { expected } => write!(f, "expected {expected} arguments"),
        }
    }
}

impl std::error::Error for RpcError {}

/// One parameter of an RPC method.
#[derive(Debug, Clone)]
pub struct RpcArgMeta {
    /// The parameter's name, for diagnostics.
    pub name: String,
    /// Its declared shape.
    pub ty: TypeDesc,
}

/// `RPCMethodMeta` — what is known about a method without the object it belongs to.
#[derive(Debug, Clone)]
pub struct RpcMethodMeta {
    /// The name it is called by.
    pub name: String,
    /// The parameters, without the sender.
    pub args: Vec<RpcArgMeta>,
}

impl RpcMethodMeta {
    /// Declare a method.
    pub fn new(name: impl Into<String>, args: Vec<RpcArgMeta>) -> Self {
        Self {
            name: name.into(),
            args,
        }
    }

    /// `serializeArgs`.
    pub fn write_args(&self, writer: &mut Writer, args: &[Value]) -> Result<(), RpcError> {
        self.check_count(args.len())?;
        args.iter().for_each(|arg| writer.write_value(arg));
        Ok(())
    }

    /// The reading half of `invoke`. Reads the arguments the method takes and nothing after them.
    pub fn read_args(&self, reader: &mut Reader<'_>) -> Result<Vec<Value>, RpcError> {
        let mut args = Vec::new();
        while args.len() < self.args.len() && reader.remaining() > 0 {
            args.push(reader.read_value());
        }
        self.check_count(args.len())?;
        if reader.has_failed() {
            return Err(RpcError::Malformed);
        }
        Ok(args)
    }

    fn check_count(&self, count: usize) -> Result<(), RpcError> {
        let expected = self.args.len();
        let error = RpcError::ArgumentCount { expected };
        (count == expected).then_some(()).ok_or(error)
    }

    /// `args2Bytes`.
    pub fn args_to_bytes(&self, args: &[Value]) -> Result<Vec<u8>, RpcError> {
        let mut writer = Writer::new();
        self.write_args(&mut writer, args)?;
        Ok(writer.into_bytes())
    }

    /// `bytes2Args`.
    pub fn bytes_to_args(&self, bytes: &[u8]) -> Result<Vec<Value>, RpcError> {
        self.read_args(&mut Reader::new(bytes))
    }
}

/// What a method does to its holder.
type Invoke<H> = Rc<dyn Fn(&Rc<RefCell<H>>, &RpcSender, &[Value])>;

/// `@RPCMethod` — a method of every `H`.
pub struct RpcMethod<H> {
    meta: Rc<RpcMethodMeta>,
    invoke: Invoke<H>,
}

impl<H> Clone for RpcMethod<H> {
    fn clone(&self) -> Self {
        Self {
            meta: Rc::clone(&self.meta),
            invoke: Rc::clone(&self.invoke),
        }
    }
}

impl<H: 'static> RpcMethod<H> {
    /// Declare a method. `invoke` is given as many arguments as `meta` has.
    pub fn new(
        meta: RpcMethodMeta,
        invoke: impl Fn(&Rc<RefCell<H>>, &RpcSender, &[Value]) + 'static,
    ) -> Self {
        Self {
            meta: Rc::new(meta),
            invoke: Rc::new(invoke),
        }
    }

    /// Its name and parameters.
    pub fn meta(&self) -> &RpcMethodMeta {
        &self.meta
    }

    /// The method of one holder.
    pub fn bind(&self, holder: &Rc<RefCell<H>>) -> BoundRpc {
        let (invoke, holder) = (Rc::clone(&self.invoke), Rc::clone(holder));
        BoundRpc {
            meta: Rc::clone(&self.meta),
            call: Rc::new(move |sender, args| invoke(&holder, sender, args)),
        }
    }
}

/// What a method does to the holder it is bound to.
type Call = Rc<dyn Fn(&RpcSender, &[Value])>;

/// An [`RpcMethod`] and the object to call it on.
#[derive(Clone)]
pub struct BoundRpc {
    meta: Rc<RpcMethodMeta>,
    call: Call,
}

impl BoundRpc {
    /// Its name and parameters.
    pub fn meta(&self) -> &RpcMethodMeta {
        &self.meta
    }

    /// `RPCMethodMeta.invoke` — reads the arguments and calls it.
    pub fn invoke(&self, sender: &RpcSender, reader: &mut Reader<'_>) -> Result<(), RpcError> {
        let args = self.meta.read_args(reader)?;
        (self.call)(sender, &args);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(args: &[&'static str]) -> RpcMethodMeta {
        let arg = |name: &&'static str| RpcArgMeta {
            name: name.to_string(),
            ty: TypeDesc::Named("Int"),
        };
        RpcMethodMeta::new("test", args.iter().map(arg).collect())
    }

    #[test]
    fn args_round_trip_through_bytes() {
        let args = vec![json!(5), json!("sword")];
        let meta = meta(&["amount", "name"]);
        let bytes = meta.args_to_bytes(&args).unwrap();
        assert_eq!(meta.bytes_to_args(&bytes), Ok(args));
        assert_eq!(self::meta(&[]).args_to_bytes(&[]), Ok(vec![]));
        assert_eq!(self::meta(&[]).bytes_to_args(&[]), Ok(vec![]));
    }

    #[test]
    fn a_wrong_number_of_arguments_is_neither_sent_nor_called() {
        let two = meta(&["a", "b"]);
        let error = RpcError::ArgumentCount { expected: 2 };
        for args in [vec![], vec![json!(1)], vec![json!(1), json!(2), json!(3)]] {
            assert_eq!(two.args_to_bytes(&args), Err(error.clone()));
        }
        let one = meta(&["a"]).args_to_bytes(&[json!(1)]).unwrap();
        assert_eq!(two.bytes_to_args(&one), Err(error));

        // However much is sent, no more is read than is asked for.
        assert_eq!(
            meta(&["a"]).bytes_to_args(&[0; 1000]),
            Ok(vec![Value::Null])
        );
    }

    #[test]
    fn a_method_is_called_on_its_holder_and_told_who_called() {
        let method = RpcMethod::new(meta(&["n"]), |h: &Rc<RefCell<Vec<_>>>, sender, args| {
            h.borrow_mut().push((*sender, args[0].clone()));
        });
        let player = Uuid::from_u128(7);
        let client = RpcSender::Client { player };
        let holder = Rc::new(RefCell::new(Vec::new()));
        let bytes = method.meta().args_to_bytes(&[json!(3)]).unwrap();
        let bound = method.bind(&holder);
        bound.invoke(&client, &mut Reader::new(&bytes)).unwrap();
        assert!(bound.invoke(&client, &mut Reader::new(&[])).is_err());
        assert_eq!(*holder.borrow(), [(client, json!(3))]);

        assert_eq!((client.is_remote(), client.player()), (true, Some(player)));
        let server = RpcSender::Server;
        assert_eq!((server.is_remote(), server.player()), (false, None));
    }
}
