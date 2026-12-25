//! `networking.rpc` — functions that the other side can call, by a name.
//!
//! Java finds static methods with `@RPCPacket` on them, wherever they are, and sends a call as a packet of the
//! mod. Here a function is added to an [`RpcPackets`], as an [`RpcMethod`](crate::syncdata::rpc::RpcMethod) is to
//! its type. Those are methods of one object, and belong to it. These belong to nobody, so there is one table of
//! them, on both sides with the same names.
//!
//! What goes over the wire is bytes, and sending them is the host's: `rpcToServer`, `rpcToPlayer`,
//! `rpcToAllPlayers` and `rpcToTracking` are [`RpcPackets::call`] and four ways to send what it gives.
//!
//! # The other packets
//!
//! Are a number of bytes with an address each, and both are there:
//!
//! | Packet | What makes and takes its bytes |
//! |---|---|
//! | `PacketRPCPacket` | here |
//! | `PacketRPCBlockEntity` | [`RpcManagedHolder`](crate::syncdata::RpcManagedHolder), with the position it is at |
//! | `SPacketAutoSyncBlockEntity`, `SPacketAutoSyncBlockEntities` | [`block_entity`](crate::syncdata::block_entity), the second being many of the first |
//! | `PacketModularUISync`, `PacketUIRPCEvent`, `PacketUIRPCEventReturn` | [`gui::sync`](crate::gui::sync). They are the three kinds of [`UiPacket`], and it is here |
//!
//! # Deviations
//!
//! - A call of a name nobody has is an error where it is sent and where it is received. Java logs a warning and
//!   sends an empty one.
//! - What was not read to its end is refused.
//!
//! The packets of a UI have no address, as in Java: they are for the menu that the player has open. If that is
//! another by the time one arrives, it is read as if it were for that one. What does not [fit](crate::gui::sync::manager)
//! is refused, but a click fits any element that listens for clicks. A host that minds sends the number of the menu
//! along, and drops what is for the last.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::Value;

use crate::gui::sync::{SyncError, UISyncManagerHolder};
use crate::syncdata::rpc::{RpcError, RpcSender};
use crate::syncdata::wire::{Reader, Writer};

/// `RPCPacketHandler`.
struct Handler {
    /// How many arguments it takes, without the sender.
    arguments: usize,
    run: Run,
}

type Run = Box<dyn Fn(RpcSender, &[Value])>;

/// `RPCPacketDistributor`.
#[derive(Default)]
pub struct RpcPackets(BTreeMap<String, Handler>);

impl fmt::Debug for RpcPackets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl RpcPackets {
    /// `registerPacket` — a function of so many arguments. False when the name is taken, for which Java throws.
    pub fn register(
        &mut self,
        name: &str,
        arguments: usize,
        run: impl Fn(RpcSender, &[Value]) + 'static,
    ) -> bool {
        let is_new = !self.0.contains_key(name);
        if is_new {
            let run = Box::new(run);
            self.0.insert(name.to_owned(), Handler { arguments, run });
        }
        is_new
    }

    fn handler(&self, name: &str, given: usize) -> Result<&Handler, RpcError> {
        let unknown = || RpcError::UnknownMethod(name.to_owned());
        let handler = self.0.get(name).ok_or_else(unknown)?;
        let expected = handler.arguments;
        (expected == given)
            .then_some(handler)
            .ok_or(RpcError::ArgumentCount { expected })
    }

    /// `PacketRPCPacket.of` — the bytes of a call, for the host to send.
    ///
    /// # Errors
    ///
    /// When there is no such function, or it takes another number of arguments.
    pub fn call(&self, name: &str, arguments: &[Value]) -> Result<Vec<u8>, RpcError> {
        self.handler(name, arguments.len())?;
        let mut writer = Writer::new();
        writer.write_str(name);
        writer.write_value(&Value::Array(arguments.to_vec()));
        Ok(writer.into_bytes())
    }

    /// `PacketRPCPacket.execute` — runs a call that was received. The arguments are as they came: a function has to
    /// look at each, for they may be from somebody who means harm.
    ///
    /// # Errors
    ///
    /// When it cannot be read, or there is no function for it.
    pub fn receive(&self, sender: RpcSender, bytes: &[u8]) -> Result<(), RpcError> {
        let mut reader = Reader::new(bytes);
        let (name, arguments) = (reader.read_str(), reader.read_value());
        let is_whole = !reader.has_failed() && reader.remaining() == 0;
        let Some(arguments) = arguments.as_array().filter(|_| is_whole) else {
            return Err(RpcError::Malformed);
        };
        let handler = self.handler(&name, arguments.len())?;
        (handler.run)(sender, arguments);
        Ok(())
    }
}

/// `PacketModularUISync`, `PacketUIRPCEvent` and `PacketUIRPCEventReturn` — what the two sides of a UI tell each
/// other, for the host to send to the other side. All of them go both ways.
///
/// In Java these are three classes of the same 70 lines, for each has to be a payload of its own. The host makes
/// one of [`id`](Self::id) and [`bytes`](Self::bytes), and [`new`](Self::new) of those where it arrives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiPacket {
    /// `PacketModularUISync` — values that changed.
    Sync(Vec<u8>),
    /// `PacketUIRPCEvent` — an event to run.
    RpcEvent(Vec<u8>),
    /// `PacketUIRPCEventReturn` — what one returned.
    RpcReturn(Vec<u8>),
}

impl UiPacket {
    /// `PacketModularUISync.ID`.
    pub const SYNC: &'static str = "ldlib2:modular_ui_sync";
    /// `PacketUIRPCEvent.ID`.
    pub const RPC_EVENT: &'static str = "ldlib2:ui_rpc_event";
    /// `PacketUIRPCEventReturn.ID`.
    pub const RPC_RETURN: &'static str = "ldlib2:ui_rpc_event_return";

    /// `decode`. `None` when the id is of none of these.
    pub fn new(id: &str, bytes: Vec<u8>) -> Option<Self> {
        match id {
            Self::SYNC => Some(Self::Sync(bytes)),
            Self::RPC_EVENT => Some(Self::RpcEvent(bytes)),
            Self::RPC_RETURN => Some(Self::RpcReturn(bytes)),
            _ => None,
        }
    }

    /// `type`.
    pub fn id(&self) -> &'static str {
        match self {
            Self::Sync(_) => Self::SYNC,
            Self::RpcEvent(_) => Self::RPC_EVENT,
            Self::RpcReturn(_) => Self::RPC_RETURN,
        }
    }

    /// `write` — what is in it.
    pub fn bytes(&self) -> &[u8] {
        let (Self::Sync(bytes) | Self::RpcEvent(bytes) | Self::RpcReturn(bytes)) = self;
        bytes
    }

    /// `execute` — gives it to `menu`, the UI that the player has open. Returns what of it could not be used.
    /// Without a UI there is nobody it is for, and that is no error: a menu can close while a packet is under way.
    #[must_use = "Java logs these"]
    pub fn execute(&self, menu: &(impl UISyncManagerHolder + ?Sized)) -> Vec<SyncError> {
        let Some(manager) = menu.sync_manager() else {
            return Vec::new();
        };
        let result = match self {
            Self::Sync(bytes) => return manager.handle_sync_packet(bytes),
            Self::RpcEvent(bytes) => manager.handle_event(bytes),
            Self::RpcReturn(bytes) => manager.handle_return(bytes),
        };
        result.err().into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use serde_json::json;
    use uuid::Uuid;

    use super::*;
    use crate::core;
    use crate::gui::sync::{RpcEvent, SyncValue, UISyncManager};

    struct Menu(Option<UISyncManager>);

    impl UISyncManagerHolder for Menu {
        fn sync_manager(&self) -> Option<UISyncManager> {
            self.0.clone()
        }
    }

    #[test]
    fn a_packet_of_a_ui_is_its_id_and_its_bytes() {
        let bytes = vec![1, 2, 3];
        for path in ["modular_ui_sync", "ui_rpc_event", "ui_rpc_event_return"] {
            let packet = UiPacket::new(&core::id(path), bytes.clone()).unwrap();
            assert_eq!((packet.id(), packet.bytes()), (&*core::id(path), &*bytes));
        }
        assert_eq!(UiPacket::new("ldlib2:something", bytes), None);
    }

    #[test]
    fn each_packet_of_a_ui_does_what_it_is_for() {
        // What is sent here arrives here, for this is about where a packet goes and not between whom.
        let manager = UISyncManager::new();
        let sent = Rc::new(RefCell::new(Vec::new()));
        let wire = Rc::clone(&sent);
        manager.connect(move |packet| wire.borrow_mut().push(packet));
        let value = SyncValue::new("n", 1);
        let double = RpcEvent::new(|n: i32| 2 * n);
        manager
            .register_sync_value(&value)
            .register_rpc_event(&double);
        let answer = Rc::new(Cell::new(0));
        let given = Rc::clone(&answer);
        value.set(5);
        assert!(manager.tick());
        assert!(manager.request(&double, 21, move |n| given.set(n)));
        value.set(0);

        let menu = Menu(Some(manager));
        let mut ids = Vec::new();
        while !sent.borrow().is_empty() {
            let packet = sent.borrow_mut().remove(0);
            assert_eq!(packet.execute(&Menu(None)), []);
            assert_eq!(packet.execute(&menu), []);
            ids.push(packet.id());
        }
        assert_eq!(
            ids,
            [UiPacket::SYNC, UiPacket::RPC_EVENT, UiPacket::RPC_RETURN]
        );
        assert_eq!((value.get(), answer.get()), (5, 42));

        let broken = UiPacket::RpcReturn(Vec::new());
        assert_eq!(broken.execute(&menu), [SyncError::Malformed]);
    }

    #[test]
    fn a_call_arrives_with_its_arguments_and_who_sent_it() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let mut packets = RpcPackets::default();
        let log = Rc::clone(&heard);
        let greet = move |sender: RpcSender, arguments: &[Value]| {
            log.borrow_mut().push((sender, arguments.to_vec()));
        };
        assert!(packets.register("greet", 2, greet));
        assert!(!packets.register("greet", 0, |_, _| {}));
        let bytes = packets
            .call("greet", &[json!("hello"), json!([1, 2.5])])
            .unwrap();
        let player = Uuid::from_u128(7);
        for sender in [RpcSender::Server, RpcSender::Client { player }] {
            assert_eq!(packets.receive(sender, &bytes), Ok(()));
        }
        let heard = heard.borrow();
        assert_eq!(heard.len(), 2);
        assert_eq!(heard[1].0.player(), Some(player));
        assert_eq!(heard[0].1, [json!("hello"), json!([1, 2.5])]);
    }

    #[test]
    fn a_call_that_is_not_one_runs_nothing() {
        let mut packets = RpcPackets::default();
        assert!(packets.register("one", 1, |_, _| panic!("it is not called")));
        let expected = 1;
        assert_eq!(
            packets.call("one", &[]),
            Err(RpcError::ArgumentCount { expected })
        );
        let unknown = RpcError::UnknownMethod("two".to_owned());
        assert_eq!(packets.call("two", &[]), Err(unknown.clone()));

        let mut other = RpcPackets::default();
        other.register("two", 0, |_, _| {});
        other.register("one", 2, |_, _| {});
        let two = other.call("two", &[]).unwrap();
        assert_eq!(packets.receive(RpcSender::Server, &two), Err(unknown));
        let many = other.call("one", &[json!(1), json!(2)]).unwrap();
        let error = packets.receive(RpcSender::Server, &many);
        assert_eq!(error, Err(RpcError::ArgumentCount { expected }));
        let good = packets.call("one", &[json!(1)]).unwrap();
        for length in 0..good.len() {
            let error = packets.receive(RpcSender::Server, &good[..length]);
            assert_eq!(error, Err(RpcError::Malformed), "{length}");
        }
        let long = [good, vec![0]].concat();
        assert_eq!(
            packets.receive(RpcSender::Server, &long),
            Err(RpcError::Malformed)
        );
    }
}
