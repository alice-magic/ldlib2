//! `gui.sync.UISyncManager` — everything of a UI that is synced, and what is sent about it.
//!
//! # How a value is named
//!
//! By a number, which counts how many were registered before it. That is Java's `syncValues.getID(syncValue)`, and
//! the same [`IdentityMap`]. What is equal to itself alone is a handle here: an `Rc` stays where it is, so
//! `ById` compares where that is.
//!
//! The number is the same on both sides because both register in the same order: they build the same tree, and an
//! element registers its own when it enters the UI. Nothing checks that in Java. A tree that is one element longer
//! on one side has every value after that written into its neighbour, which goes unnoticed as long as the types fit.
//! So here the name goes along, and [has to be the one](SyncError::Misnamed) that is registered under that number.
//! That is as good as the names are. A [builder](super::DataBindingBuilder::name) calls everything `unknown` until it
//! is told otherwise, as in Java, and two of those cannot be told apart. An event has no name at all, and only that
//! its arguments are of the right type.
//!
//! # Why the two sides cannot drift
//!
//! `writeInitialData` says in Java what happens otherwise. A value that the receiver refuses throws before it has
//! read its payload, that is caught, and the next entry is read from the middle of this one. All that is behind
//! it is lost. The Java avoids it by never sending what would be refused, which has to be right everywhere, and
//! says nothing for what is unknown or cannot be read.
//!
//! There are two things to show, and neither rests on the other.
//!
//! **An entry ends where it ends, whoever reads it.** A pack is
//!
//! ```text
//! count, then for each: number, name, blocks of a length and that many bytes
//! ```
//!
//! A payload is one block, unless it is larger than a `BLOCK`. Then it is as many as it takes, for a
//! [`Reader`] refuses to read very much at once, and one large value should not cost the others. The last is the
//! one that is not full.
//!
//! and `read_pack` takes all of it apart before the first entry is applied. It is not a method, and is given the
//! bytes and nothing else. So where an entry begins cannot depend on which values there are here, on whether one of
//! them refuses, or on what a listener does: none of them has been asked yet.
//!
//! **What is sent is what is accepted.** One side sends a value if [`is_to_sync`](super::SyncValue::is_to_sync) and
//! the other accepts it if [`accepts_sync`](super::SyncValue::accepts_sync), and [`value`](super::value) has both
//! derived from one strategy. Both filters of the Java are here. The [snapshot](UISyncManager::write_initial_data)
//! takes what is to be sent, and a [tick](UISyncManager::tick) what of that has changed: `has_changed` is false
//! whenever `is_to_sync` is. So a tick never has a value in it that the snapshot had not, and right after the
//! snapshot it has none at all but for those that are [always](super::SyncStrategy::Always) sent.
//!
//! # Slots
//!
//! The slots of a [menu](crate::gui::holder) are numbered here as well, for the same reason: `ItemSlot` adds its own
//! at the moment it enters the UI or is bound, which is when it does so to the other side. Nothing is sent about them.
//! What is in one is the game's to say, by that number.
//!
//! # What waits for an answer
//!
//! `returnCallbacks` has a callback for every [`request`](UISyncManager::request), and Java takes one out when the
//! answer comes, and only then. Each that never comes is a leak, with all that the callback holds. Here a callback
//! is there until the first of these:
//!
//! - its answer comes. It is called if that can be read, and is gone in any case;
//! - its event is unregistered, as it is when the element leaves the UI. Java drops the answer then too, for there
//!   is no event left to read it with;
//! - [`RETURN_TICKS`] have passed;
//! - the manager is disconnected, or dropped.
//!
//! In all but the first it is dropped and not called, so a callback that has to know can tell by what it holds.
//!
//! # Deviations
//!
//! - There is no player. `connect` is given what sends a packet, and not being connected is having no player.
//! - `handEvent` and `handEventReturn` are [`handle_event`](UISyncManager::handle_event) and
//!   [`handle_return`](UISyncManager::handle_return).
//! - An answer does not say which event it is of. The callback knows what it asked for, and nothing the other
//!   side writes can have it read as something else.
//! - A value that is received is told to the other side once more, with the next tick, if it goes both ways. Java
//!   does that too. It is how a client learns that the server made something else of what it sent.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt;
use std::mem;
use std::rc::Rc;

use serde_json::{Value, from_value};

use super::rpc::{RpcBody, RpcEvent};
use super::value::{ById, SyncData, SyncValue, Synced};
use crate::r#async::contained;
use crate::gui::slot::ItemHandlerSlot;
use crate::gui::ui::widget::UIElement;
use crate::networking::UiPacket;
use crate::syncdata::{Reader, Writer, encode};
use crate::utils::identity::IdentityMap;

/// How long an answer may take, in ticks: half a minute, after which the game has given up on a connection that
/// says nothing. The other side answers as soon as it has read the call, so this is all about the way there and back.
pub const RETURN_TICKS: u64 = 600;

/// How many bytes of a payload are read at once.
const BLOCK: usize = 1 << 16;

/// What Java writes into the log when a packet arrives that is not what it should be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncError {
    /// No value is registered under this number.
    UnknownValue(u64),
    /// Another value is registered under this number, so the two sides did not build the same UI.
    Misnamed {
        /// What it is called here.
        expected: String,
        /// What it is called there.
        found: String,
    },
    /// The value of this name does not accept any. `IllegalAccessException` in Java.
    Refused(String),
    /// What came for the value of this name is not of its type.
    Unreadable(String),
    /// A listener of the value of this name panicked.
    Panicked(String),
    /// The packet ends before it should, or after. What came before that was applied.
    Malformed,
    /// No event is registered under this number.
    UnknownEvent(u64),
    /// The arguments are not those of the event with this number.
    UnreadableArguments(u64),
    /// Nobody waits for the answer to this request, or not any longer.
    UnknownRequest(u64),
    /// The answer to this request is not of the type that its event returns.
    UnreadableReturn(u64),
    /// An event came for a UI that is not [connected](UISyncManager::connect).
    NotConnected,
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownValue(id) => write!(f, "no sync value {id}"),
            Self::Misnamed { expected, found } => {
                write!(f, "sync data for {found:?} where {expected:?} is")
            }
            Self::Refused(name) => write!(f, "{name:?} does not accept sync"),
            Self::Unreadable(name) => write!(f, "the sync data for {name:?} cannot be read"),
            Self::Panicked(name) => write!(f, "a listener of {name:?} panicked"),
            Self::Malformed => write!(f, "the packet cannot be read"),
            Self::UnknownEvent(id) => write!(f, "no UI RPC event {id}"),
            Self::UnreadableArguments(id) => write!(f, "wrong arguments for UI RPC event {id}"),
            Self::UnknownRequest(id) => write!(f, "nobody waits for an answer to {id}"),
            Self::UnreadableReturn(id) => write!(f, "the answer to {id} cannot be read"),
            Self::NotConnected => write!(f, "the UI is not connected"),
        }
    }
}

impl std::error::Error for SyncError {}

/// One value in a pack.
struct Entry {
    id: u64,
    name: String,
    payload: Vec<u8>,
}

/// A payload, in blocks.
fn write_blocks(writer: &mut Writer, payload: &[u8]) {
    let (blocks, last) = payload.as_chunks::<BLOCK>();
    blocks.iter().for_each(|block| writer.write_bytes(block));
    writer.write_bytes(last);
}

/// What [`write_blocks`] wrote. At the end of the packet a block is empty, so it ends there at the latest.
fn read_blocks(reader: &mut Reader<'_>) -> Vec<u8> {
    let mut payload = Vec::new();
    loop {
        let block = reader.read_bytes();
        payload.extend_from_slice(&block);
        if block.len() != BLOCK {
            return payload;
        }
    }
}

/// The reading half of `handlePack`: every entry that is all there. False when there should have been more.
fn read_pack(reader: &mut Reader<'_>) -> (Vec<Entry>, bool) {
    let mut entries = Vec::new();
    // An entry is three bytes at least, so whatever this says there are no more than fit into the packet.
    for _ in 0..reader.read_var_int() {
        let entry = Entry {
            id: reader.read_var_int(),
            name: reader.read_str(),
            payload: read_blocks(reader),
        };
        if reader.has_failed() {
            break;
        }
        entries.push(entry);
    }
    (entries, !reader.has_failed())
}

/// A pack without a value in it, for whoever has to write one and has no manager.
pub(super) fn write_empty_pack(writer: &mut Writer) {
    writer.write_var_int(0);
}

/// Moves past a pack.
pub(super) fn skip_pack(reader: &mut Reader<'_>) {
    read_pack(reader);
}

/// One of the `returnCallbacks`.
struct Pending {
    /// The number of the event.
    event: u32,
    /// The tick it was sent in.
    sent_at: u64,
    answer: Answer,
}

/// False when it cannot read what it is given.
type Answer = Box<dyn FnOnce(Value) -> bool>;

type Send = Rc<dyn Fn(UiPacket)>;

/// A slot, and the element that shows it.
pub(crate) type MenuSlot = (Rc<ItemHandlerSlot>, UIElement);

#[derive(Default)]
struct State {
    values: RefCell<IdentityMap<ById<dyn Synced>>>,
    events: RefCell<IdentityMap<ById<RpcBody>>>,
    send: RefCell<Option<Send>>,
    /// By the number of the request.
    pending: RefCell<BTreeMap<u64, Pending>>,
    /// `eventID`.
    next_request: Cell<u64>,
    ticks: Cell<u64>,
    /// `AbstractContainerMenu.slots` and `ldlib2$itemSlotMap`. None is ever taken out.
    slots: RefCell<Vec<MenuSlot>>,
}

/// `UISyncManager`. A clone is the same manager.
///
/// Every [`ModularUI`](crate::gui::ui::widget::ModularUI) has one. One by itself does as well, for a UI that is made
/// of something else.
#[derive(Clone, Default)]
pub struct UISyncManager(Rc<State>);

impl UISyncManager {
    /// `new UISyncManager(modularUI)`, for a UI without a player.
    pub fn new() -> Self {
        Self::default()
    }

    // ---- the other side ----

    /// `modularUI.player` and `PacketDistributor` — from now on `send` is called with each packet for the other
    /// side: the server if this is a client, and the player who has the UI open if this is the server. It is kept until
    /// [`disconnect`](Self::disconnect), so it should not hold the UI.
    pub fn connect(&self, send: impl Fn(UiPacket) + 'static) {
        self.disconnect();
        self.0.send.replace(Some(Rc::new(send)));
    }

    /// Sends nothing any more, and forgets who waits for an answer.
    pub fn disconnect(&self) {
        let _last = self.0.send.take();
        self.forget(|_| true);
    }

    /// `modularUI.player != null`.
    pub fn is_connected(&self) -> bool {
        self.0.send.borrow().is_some()
    }

    /// False when there is nobody to send it to.
    fn send(&self, packet: UiPacket) -> bool {
        let send = self.0.send.borrow().clone();
        send.map(|send| send(packet)).is_some()
    }

    // ---- values ----

    /// `registerSyncValue`. One that is registered already keeps its number. An element
    /// [does this](crate::gui::ui::widget::UIElement::add_sync_value) for its own.
    pub fn register_sync_value<T: SyncData>(&self, value: &SyncValue<T>) -> &Self {
        self.add_value(value.erased());
        self
    }

    pub(super) fn add_value(&self, value: ById<dyn Synced>) {
        self.0.values.borrow_mut().add(value);
    }

    /// `unregisterSyncValue`. Its number is not used again.
    pub fn unregister_sync_value<T: SyncData>(&self, value: &SyncValue<T>) -> &Self {
        self.remove_value(&value.erased());
        self
    }

    pub(super) fn remove_value(&self, value: &ById<dyn Synced>) {
        self.0.values.borrow_mut().remove(value);
    }

    /// `update` for every value, and those for which `is_wanted` is true after it.
    fn updated(&self, is_wanted: impl Fn(&dyn Synced) -> bool) -> Vec<ById<dyn Synced>> {
        // A copy, for what a provider does may add and remove others.
        let mut values: Vec<_> = self.0.values.borrow().values().cloned().collect();
        values.retain(|value| {
            value.0.update();
            is_wanted(&*value.0)
        });
        values
    }

    /// `tick` — sends every value that changed since it was sent last, in one packet. False when there is none.
    pub fn tick(&self) -> bool {
        let now = self.0.ticks.get() + 1;
        self.0.ticks.set(now);
        self.forget(|pending| now - pending.sent_at > RETURN_TICKS);
        if !self.is_connected() {
            return false;
        }
        let changed = self.updated(|value| value.has_changed());
        if changed.is_empty() {
            return false;
        }
        let mut writer = Writer::new();
        self.write_pack(&mut writer, &changed);
        self.send(UiPacket::Sync(writer.into_bytes()))
    }

    /// `writeInitialData` — the opening snapshot: every value that this side sends, changed or not.
    pub fn write_initial_data(&self, writer: &mut Writer) {
        self.write_pack(writer, &self.updated(|value| value.is_to_sync()));
    }

    /// `readInitialData`. What this side has then is not news to the other, so none of it is sent with the next
    /// tick. Returns what of it could not be used.
    #[must_use = "Java logs these"]
    pub fn read_initial_data(&self, reader: &mut Reader<'_>) -> Vec<SyncError> {
        let errors = self.handle_pack(reader);
        for value in self.updated(|value| value.has_changed()) {
            value.0.clear_changed();
        }
        errors
    }

    /// `handleSyncPacket`. Returns what of it could not be used.
    #[must_use = "Java logs these"]
    pub fn handle_sync_packet(&self, bytes: &[u8]) -> Vec<SyncError> {
        let mut reader = Reader::new(bytes);
        let mut errors = self.handle_pack(&mut reader);
        if !reader.has_failed() && reader.remaining() > 0 {
            errors.push(SyncError::Malformed);
        }
        errors
    }

    /// `writePack`.
    fn write_pack(&self, writer: &mut Writer, values: &[ById<dyn Synced>]) {
        let mut entries = Vec::new();
        for value in values {
            // A listener of one before it may have removed it.
            let id = self.0.values.borrow().id(value);
            if let Some(id) = id {
                entries.push((id, value.0.name(), value.0.write()));
            }
        }
        writer.write_var_int(entries.len() as u64);
        for (id, name, payload) in entries {
            writer.write_var_int(id.into());
            writer.write_str(name);
            write_blocks(writer, &payload);
        }
    }

    /// `handlePack`. An entry that cannot be used is passed over.
    fn handle_pack(&self, reader: &mut Reader<'_>) -> Vec<SyncError> {
        let (entries, is_whole) = read_pack(reader);
        let results = entries.iter().map(|entry| self.apply(entry));
        let broken = (!is_whole).then_some(Err(SyncError::Malformed));
        results.chain(broken).filter_map(Result::err).collect()
    }

    fn apply(&self, entry: &Entry) -> Result<(), SyncError> {
        let value = u32::try_from(entry.id)
            .ok()
            .and_then(|id| self.0.values.borrow().value(id).cloned())
            .ok_or(SyncError::UnknownValue(entry.id))?;
        let name = value.0.name();
        if name != entry.name {
            return Err(SyncError::Misnamed {
                expected: name.to_owned(),
                found: entry.name.clone(),
            });
        }
        // `catch (Exception)`, which is around the listeners too.
        let mut result = Err(SyncError::Panicked(name.to_owned()));
        contained(|| result = value.0.read(&entry.payload));
        result
    }

    // ---- slots ----

    /// `addSlot` — it gets the next number, unless it has one.
    pub(crate) fn add_slot(&self, slot: Rc<ItemHandlerSlot>, element: &UIElement) {
        let mut slots = self.0.slots.borrow_mut();
        if !slots.iter().any(|(own, _)| Rc::ptr_eq(own, &slot)) {
            slots.push((slot, element.clone()));
        }
    }

    /// By their numbers.
    pub(crate) fn slots(&self) -> Vec<MenuSlot> {
        self.0.slots.borrow().clone()
    }

    /// The UI is gone. An element that is in here may hold this.
    pub(crate) fn forget_slots(&self) {
        drop(self.0.slots.take());
    }

    // ---- events ----

    /// `registerRPCEvent`. An element
    /// [does this](crate::gui::ui::widget::UIElement::add_rpc_event) for its own.
    pub fn register_rpc_event<A: SyncData, R: SyncData>(&self, event: &RpcEvent<A, R>) -> &Self {
        self.add_event(event.erased());
        self
    }

    pub(super) fn add_event(&self, event: ById<RpcBody>) {
        self.0.events.borrow_mut().add(event);
    }

    /// `unregisterRPCEvent`. Nobody waits for an answer of it any longer.
    pub fn unregister_rpc_event<A: SyncData, R: SyncData>(&self, event: &RpcEvent<A, R>) -> &Self {
        self.remove_event(&event.erased());
        self
    }

    pub(super) fn remove_event(&self, event: &ById<RpcBody>) {
        let id = self.0.events.borrow().id(event);
        self.0.events.borrow_mut().remove(event);
        self.forget(|pending| Some(pending.event) == id);
    }

    /// `sendEvent(event, args)` — has the other side call it. False when it was not sent: the event is not
    /// registered, or the manager not connected.
    pub fn send_event<A: SyncData, R: SyncData>(&self, event: &RpcEvent<A, R>, args: A) -> bool {
        self.call(&event.erased(), &encode(&args), None)
    }

    /// `sendEvent(event, responseCallback, args)` — also calls `callback` with what it returns there, once. See
    /// [the module](self) for how long that may take. It is never called for an event that returns nothing.
    pub fn request<A: SyncData, R: SyncData>(
        &self,
        event: &RpcEvent<A, R>,
        args: A,
        callback: impl FnOnce(R) + 'static,
    ) -> bool {
        let answer = move |value| from_value(value).map(callback).is_ok();
        let answer = event.has_return().then(|| Box::new(answer) as Answer);
        self.call(&event.erased(), &encode(&args), answer)
    }

    fn call(&self, event: &ById<RpcBody>, args: &Value, answer: Option<Answer>) -> bool {
        let id = self.0.events.borrow().id(event);
        let Some(id) = id.filter(|_| self.is_connected()) else {
            return false;
        };
        let mut writer = Writer::new();
        writer.write_var_int(id.into());
        writer.write_bool(answer.is_some());
        if let Some(answer) = answer {
            let request = self.0.next_request.get();
            self.0.next_request.set(request + 1);
            writer.write_var_int(request);
            let pending = Pending {
                event: id,
                sent_at: self.0.ticks.get(),
                answer,
            };
            self.0.pending.borrow_mut().insert(request, pending);
        }
        writer.write_value(args);
        self.send(UiPacket::RpcEvent(writer.into_bytes()))
    }

    /// `handEvent` — runs an event that the other side sent, and sends back what it returns if that was asked for.
    ///
    /// # Errors
    ///
    /// When it was not run.
    pub fn handle_event(&self, bytes: &[u8]) -> Result<(), SyncError> {
        if !self.is_connected() {
            return Err(SyncError::NotConnected);
        }
        let mut reader = Reader::new(bytes);
        let id = reader.read_var_int();
        let request = reader.read_bool().then(|| reader.read_var_int());
        let args = reader.read_value();
        if reader.has_failed() || reader.remaining() > 0 {
            return Err(SyncError::Malformed);
        }
        let event = u32::try_from(id)
            .ok()
            .and_then(|id| self.0.events.borrow().value(id).cloned())
            .ok_or(SyncError::UnknownEvent(id))?;
        let returned = (event.0.run)(args).ok_or(SyncError::UnreadableArguments(id))?;
        if let Some(request) = request.filter(|_| event.0.has_return) {
            let mut writer = Writer::new();
            writer.write_var_int(request);
            writer.write_value(&returned);
            self.send(UiPacket::RpcReturn(writer.into_bytes()));
        }
        Ok(())
    }

    /// `handEventReturn` — calls the callback that waits for this.
    ///
    /// # Errors
    ///
    /// When it was not called.
    pub fn handle_return(&self, bytes: &[u8]) -> Result<(), SyncError> {
        let mut reader = Reader::new(bytes);
        let request = reader.read_var_int();
        let returned = reader.read_value();
        if reader.has_failed() || reader.remaining() > 0 {
            return Err(SyncError::Malformed);
        }
        let pending = self.0.pending.borrow_mut().remove(&request);
        let pending = pending.ok_or(SyncError::UnknownRequest(request))?;
        let is_read = (pending.answer)(returned);
        is_read
            .then_some(())
            .ok_or(SyncError::UnreadableReturn(request))
    }

    /// `getReturnCallbacks().size()` — how many wait for an answer.
    pub fn pending_returns(&self) -> usize {
        self.0.pending.borrow().len()
    }

    fn forget(&self, is_gone: impl Fn(&Pending) -> bool) {
        let all = mem::take(&mut *self.0.pending.borrow_mut());
        let (gone, kept) = all
            .into_iter()
            .partition::<BTreeMap<_, _>, _>(|(_, pending)| is_gone(pending));
        self.0.pending.replace(kept);
        // Only now, for what a callback holds may do anything when it goes.
        drop(gone);
    }
}

#[cfg(test)]
mod tests;
