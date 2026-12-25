//! `gui.sync.SyncValue` — a value that is the same on both sides of a UI.
//!
//! # Its type
//!
//! It stays generic. The other choice is a value that is a [`serde_json::Value`] for everybody, as that is what
//! goes over the wire. Then every listener would have to decode it, and would have to decide what to do when that
//! fails, after the value was changed already. With a `T` that is decided once and first: what is no `T` is
//! [refused](SyncError::Unreadable), the value stays as it was, and no listener hears of it.
//!
//! What that costs is what a manager can do. It has values of all types in one list, so to it they are
//! `Synced`, and it can neither look at one nor give it back as what it is. Nothing in Java does.
//!
//! A listener loses nothing but the instance. In Java a list or a map is read into the one that is there, and a
//! listener is handed the very one it was handed the last time; the Java warns not to compare the two. Here each is
//! a value of its own, so comparing works.
//!
//! # Which way it goes
//!
//! Java has three fields for that, each with a setter: `acceptSync`, `toSync` and `syncStrategy`. A value is sent
//! by one side and accepted by the other if whoever sets six fields on two sides gets them right. Here there are
//! the two strategies that they are derived from, one for each direction, and
//! [`set_strategies`](SyncValue::set_strategies) takes both and which side this is:
//!
//! | | on the client | on the server |
//! |---|---|---|
//! | [`is_to_sync`](SyncValue::is_to_sync) | `c2s` | `s2c` |
//! | [`accepts_sync`](SyncValue::accepts_sync) | `s2c` | `c2s` |
//!
//! So whether one side sends and whether the other accepts is the same question about the same strategy. The two
//! can only differ when the two sides were given different strategies.
//!
//! # Deviations
//!
//! - It is marked as sent before the listeners for [after sending](SyncValue::after_send) run, so one of them may
//!   [mark it](SyncValue::mark_as_changed) to be sent again. Java clears that mark right after them.
//! - A provider may have [nothing to say](SyncValue::set_provider), and then the value stays. Java sends a null.

use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};
use std::ptr::addr_eq;
use std::rc::{Rc, Weak};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::from_value;

use super::binding::SyncStrategy;
use super::manager::SyncError;
use crate::syncdata::{Reader, Subscription, SyncValueHolder, Writer};

/// `Type` — what can go over the wire. Everything that serde can write and read is.
pub trait SyncData: Clone + Serialize + DeserializeOwned + 'static {}

impl<T: Clone + Serialize + DeserializeOwned + 'static> SyncData for T {}

/// `Consumer<T>`, as a listener.
type Hook<T> = Rc<dyn Fn(&T)>;

/// `List<Consumer<T>>` — the first of them is called first.
pub(crate) struct Hooks<T>(Rc<RefCell<Vec<Hook<T>>>>);

impl<T> Default for Hooks<T> {
    fn default() -> Self {
        Self(Rc::default())
    }
}

impl<T> Clone for Hooks<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T: 'static> Hooks<T> {
    /// Unsubscribing removes it, and dropping the subscription does not.
    pub fn add(&self, hook: impl Fn(&T) + 'static) -> Subscription {
        let hook: Hook<T> = Rc::new(hook);
        let added = Rc::as_ptr(&hook);
        self.0.borrow_mut().push(hook);
        let hooks = Rc::downgrade(&self.0);
        Subscription::new(move || {
            let Some(hooks) = hooks.upgrade() else {
                return;
            };
            let is_it = |hook: &Hook<T>| addr_eq(Rc::as_ptr(hook), added);
            let at = hooks.borrow().iter().position(is_it);
            // Dropped after the borrow, for what it holds may do anything when it goes.
            let _removed = at.map(|at| hooks.borrow_mut().remove(at));
        })
    }

    /// Calls those there are now. One may add and remove others.
    pub fn call(&self, value: &T) {
        let hooks = self.0.borrow().clone();
        hooks.iter().for_each(|hook| hook(value));
    }

    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }
}

/// Something that is equal to itself and to nothing else, as an object is in Java that does not override `equals`.
/// It is what an [`IdentityMap`](crate::utils::identity::IdentityMap) asks for.
pub(crate) struct ById<T: ?Sized>(pub Rc<T>);

impl<T: ?Sized> Clone for ById<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T: ?Sized> PartialEq for ById<T> {
    fn eq(&self, other: &Self) -> bool {
        addr_eq(Rc::as_ptr(&self.0), Rc::as_ptr(&other.0))
    }
}

impl<T: ?Sized> Eq for ById<T> {}

impl<T: ?Sized> Hash for ById<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Rc::as_ptr(&self.0).cast::<()>().hash(state);
    }
}

/// `SyncValue<?>` — what a [`UISyncManager`](super::UISyncManager) does with one, whatever is in it.
pub(crate) trait Synced {
    /// `managedKey.getName()`.
    fn name(&self) -> &str;

    /// `isToSync`.
    fn is_to_sync(&self) -> bool;

    /// `update` — asks the provider, and looks whether that is something else.
    fn update(&self);

    /// `hasChanged`. Never while it is not [to be sent](Self::is_to_sync).
    fn has_changed(&self) -> bool;

    /// `clearChanged`.
    fn clear_changed(&self);

    /// `writeSyncData` and `clearChanged`, with the listeners on this side before and after.
    fn write(&self) -> Vec<u8>;

    /// `readSyncData` — takes what [`write`](Self::write) wrote on the other side, and tells the listeners.
    fn read(&self, payload: &[u8]) -> Result<(), SyncError>;
}

type Provider<T> = Rc<dyn Fn() -> Option<T>>;

struct State<T> {
    holder: SyncValueHolder<T>,
    provider: RefCell<Option<Provider<T>>>,
    /// `syncStrategy`, and `toSync` when it is not [`SyncStrategy::None`].
    outgoing: Cell<SyncStrategy>,
    /// `acceptSync`, likewise.
    incoming: Cell<SyncStrategy>,
    before_send: Hooks<T>,
    after_send: Hooks<T>,
    received: Hooks<T>,
}

impl<T: SyncData> State<T> {
    fn tell(&self, hooks: &Hooks<T>) {
        if !hooks.is_empty() {
            hooks.call(&self.holder.get());
        }
    }
}

impl<T: SyncData> Synced for State<T> {
    fn name(&self) -> &str {
        self.holder.name()
    }

    fn is_to_sync(&self) -> bool {
        self.outgoing.get().does_sync()
    }

    fn update(&self) {
        if !self.is_to_sync() {
            return;
        }
        let provider = self.provider.borrow().clone();
        if let Some(value) = provider.and_then(|provide| provide()) {
            self.holder.set(value);
        }
        self.holder.reference().update();
    }

    fn has_changed(&self) -> bool {
        let is_always = self.outgoing.get() == SyncStrategy::Always;
        self.is_to_sync() && (is_always || self.holder.reference().is_sync_dirty())
    }

    fn clear_changed(&self) {
        self.holder.reference().clear_sync_dirty();
    }

    fn write(&self) -> Vec<u8> {
        self.tell(&self.before_send);
        let mut writer = Writer::new();
        self.holder.reference().read_sync_to_stream(&mut writer);
        self.clear_changed();
        self.tell(&self.after_send);
        writer.into_bytes()
    }

    fn read(&self, payload: &[u8]) -> Result<(), SyncError> {
        if !self.incoming.get().does_sync() {
            return Err(SyncError::Refused(self.name().to_owned()));
        }
        let mut reader = Reader::new(payload);
        let value = reader.read_value();
        // Not through the ref. That is lenient, as a save has to be, and has the text `_NULL_` for a null.
        let value = from_value(value).ok().filter(|_| !reader.has_failed());
        let unreadable = || SyncError::Unreadable(self.name().to_owned());
        self.holder.set(value.ok_or_else(unreadable)?);
        self.tell(&self.received);
        Ok(())
    }
}

/// `SyncValue<T>`. A clone is the same value.
pub struct SyncValue<T>(Rc<State<T>>);

/// A [`SyncValue`] that may be gone, for its own listeners and provider to hold. One that holds the value itself
/// keeps it for good, as the value holds the listener.
pub struct WeakSyncValue<T>(Weak<State<T>>);

impl<T> WeakSyncValue<T> {
    /// The value, if something still holds it.
    pub fn upgrade(&self) -> Option<SyncValue<T>> {
        self.0.upgrade().map(SyncValue)
    }
}

impl<T> Clone for SyncValue<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T: SyncData> SyncValue<T> {
    /// `new SyncValue(name, type, value)`, which goes both ways when it changes. Being `value` is no change.
    pub fn new(name: impl Into<String>, value: T) -> Self {
        Self(Rc::new(State {
            holder: SyncValueHolder::new(name, value),
            provider: RefCell::default(),
            outgoing: Cell::default(),
            incoming: Cell::default(),
            before_send: Hooks::default(),
            after_send: Hooks::default(),
            received: Hooks::default(),
        }))
    }

    /// A handle that does not keep the value alive.
    pub fn downgrade(&self) -> WeakSyncValue<T> {
        WeakSyncValue(Rc::downgrade(&self.0))
    }

    /// As one of many, for a manager.
    pub(crate) fn erased(&self) -> ById<dyn Synced> {
        ById(Rc::clone(&self.0) as Rc<dyn Synced>)
    }

    /// `managedKey.getName()`.
    pub fn name(&self) -> &str {
        self.0.name()
    }

    /// `getValue`.
    pub fn get(&self) -> T {
        self.0.holder.get()
    }

    /// `setValue`. It is sent with the next tick, if there is no [provider](Self::set_provider) to say otherwise.
    pub fn set(&self, value: T) {
        self.0.holder.set(value);
    }

    /// `setValueProvider` — is asked for the value before it is sent. With `None` it stays what it is.
    pub fn set_provider(&self, provider: impl Fn() -> Option<T> + 'static) {
        let _last = self.0.provider.replace(Some(Rc::new(provider)));
    }

    /// `setAcceptSync`, `setToSync` and `setSyncStrategy`. See [the module](self).
    pub fn set_strategies(&self, is_remote: bool, c2s: SyncStrategy, s2c: SyncStrategy) {
        let (outgoing, incoming) = if is_remote { (c2s, s2c) } else { (s2c, c2s) };
        self.0.outgoing.set(outgoing);
        self.0.incoming.set(incoming);
    }

    /// `getSyncStrategy` — of what this side sends.
    pub fn strategy(&self) -> SyncStrategy {
        self.0.outgoing.get()
    }

    /// `isToSync` — whether this side sends it.
    pub fn is_to_sync(&self) -> bool {
        self.0.is_to_sync()
    }

    /// `isAcceptSync` — whether this side takes it from the other.
    pub fn accepts_sync(&self) -> bool {
        self.0.incoming.get().does_sync()
    }

    /// `markAsChanged` — has it sent with the next tick, whether it changed or not.
    pub fn mark_as_changed(&self) {
        if self.is_to_sync() {
            self.0.holder.reference().mark_as_dirty();
        }
    }

    /// `addListener` — on the side that receives, when the value is there.
    pub fn on_receive(&self, listener: impl Fn(&T) + 'static) -> Subscription {
        self.0.received.add(listener)
    }

    /// `addPreSyncListener` — on the side that sends, right before it is written. What is [set](Self::set) here is
    /// what is sent, by way of a [weak handle](Self::downgrade).
    ///
    /// Java forbids it to change the tree, for the values are being iterated over. Here it may. What it adds goes
    /// with the next tick, and what it removes stays behind unless it was written already.
    pub fn before_send(&self, listener: impl Fn(&T) + 'static) -> Subscription {
        self.0.before_send.add(listener)
    }

    /// `addPostSyncListener` — on the side that sends, right after it was written. It may do the same.
    pub fn after_send(&self, listener: impl Fn(&T) + 'static) -> Subscription {
        self.0.after_send.add(listener)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn payload(value: &serde_json::Value) -> Vec<u8> {
        let mut writer = Writer::new();
        writer.write_value(value);
        writer.into_bytes()
    }

    #[test]
    fn it_is_sent_when_it_changed_and_not_before() {
        let value = SyncValue::new("n", 1);
        let state = &value.0;
        state.update();
        assert!(!state.has_changed(), "being there is no change");
        value.set(1);
        state.update();
        assert!(!state.has_changed());
        value.set(2);
        assert!(!state.has_changed(), "nobody looked yet");
        state.update();
        assert!(state.has_changed());
        assert_eq!(state.write(), payload(&json!(2)));
        assert!(!state.has_changed());

        value.mark_as_changed();
        assert!(state.has_changed());
        value.set_strategies(false, SyncStrategy::Always, SyncStrategy::None);
        assert!(
            !state.has_changed(),
            "marked, but not for this side to send"
        );
        value.set_strategies(false, SyncStrategy::None, SyncStrategy::Always);
        state.clear_changed();
        assert!(state.has_changed(), "always is always");
    }

    #[test]
    fn a_provider_is_asked_only_by_the_side_that_sends() {
        let value = SyncValue::new("n", 1);
        let given = Rc::new(Cell::new(None));
        let asked = Rc::new(Cell::new(0));
        let (give, count) = (Rc::clone(&given), Rc::clone(&asked));
        value.set_provider(move || {
            count.set(count.get() + 1);
            give.get()
        });
        value.0.update();
        assert_eq!((value.get(), value.0.has_changed()), (1, false));
        given.set(Some(7));
        value.0.update();
        assert_eq!((value.get(), value.0.has_changed()), (7, true));

        value.set_strategies(true, SyncStrategy::None, SyncStrategy::ChangedPeriodic);
        value.0.update();
        assert_eq!(asked.get(), 2);
    }

    #[test]
    fn what_cannot_be_read_changes_nothing_and_tells_nobody() {
        let value = SyncValue::new("n", 1);
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&heard);
        value.on_receive(move |n| log.borrow_mut().push(*n));
        let unreadable = Err(SyncError::Unreadable("n".to_owned()));
        for wrong in [payload(&json!("two")), payload(&json!(null)), vec![]] {
            assert_eq!(value.0.read(&wrong), unreadable);
        }
        value.set_strategies(true, SyncStrategy::Always, SyncStrategy::None);
        let refused = Err(SyncError::Refused("n".to_owned()));
        assert_eq!(value.0.read(&payload(&json!(2))), refused);
        assert_eq!((value.get(), heard.borrow().len()), (1, 0));

        value.set_strategies(true, SyncStrategy::None, SyncStrategy::Always);
        assert_eq!(value.0.read(&payload(&json!(2))), Ok(()));
        assert_eq!((value.get(), heard.borrow().as_slice()), (2, &[2][..]));
    }

    #[test]
    fn it_is_read_as_a_whole_and_as_what_it_is() {
        let list = SyncValue::new("list", vec![1, 2]);
        assert!(list.0.read(&payload(&json!([3, "four"]))).is_err());
        assert_eq!(list.get(), [1, 2]);
        assert_eq!(list.0.read(&payload(&json!([3]))), Ok(()));
        assert_eq!(list.get(), [3]);

        // What somebody types is text, whatever it says.
        let text = SyncValue::new("text", String::new());
        assert_eq!(text.0.read(&payload(&json!("_NULL_"))), Ok(()));
        assert_eq!(text.get(), "_NULL_");
        let maybe = SyncValue::new("maybe", Some(1));
        assert_eq!(maybe.0.read(&payload(&json!(null))), Ok(()));
        assert_eq!(maybe.get(), None);
    }

    #[test]
    fn a_listener_may_unsubscribe_itself_and_change_what_is_sent() {
        let value = SyncValue::new("n", 1);
        let own = Rc::new(RefCell::new(Subscription::noop()));
        let calls = Rc::new(Cell::new(0));
        let (cancel, count) = (Rc::clone(&own), Rc::clone(&calls));
        own.replace(value.before_send(move |_| {
            count.set(count.get() + 1);
            cancel.borrow_mut().unsubscribe();
        }));
        let same = value.downgrade();
        value.before_send(move |n| same.upgrade().unwrap().set(n + 1));
        let again = value.downgrade();
        value.after_send(move |n| {
            if *n < 3 {
                again.upgrade().unwrap().mark_as_changed();
            }
        });
        assert_eq!(value.0.write(), payload(&json!(2)));
        assert!(value.0.has_changed(), "marked after it was sent");
        assert_eq!(value.0.write(), payload(&json!(3)));
        assert_eq!((calls.get(), value.0.has_changed()), (1, false));
        let weak = value.downgrade();
        drop(value);
        assert!(weak.upgrade().is_none(), "nothing it holds holds it");
    }
}
