//! `gui.sync.bindings.impl` — a binding with what makes it, and three values that say when they change.
//!
//! # What the builder lost
//!
//! `DataBindingBuilder` is 16 KB, and half of that are fifteen types with three methods each: `intVal`,
//! `intValS2C`, `intValC2S`, `bool`, and so on. They name the class that Java needs to find a codec. The compiler
//! knows it, so there are [`new`](DataBindingBuilder::new), [`s2c`](DataBindingBuilder::s2c) and
//! [`c2s`](DataBindingBuilder::c2s), for every type. `syncType` and `resolveType` went the same way, and with them
//! the exception for a type that cannot be found out.
//!
//! `build()` asks which thread it is on to know the side. [`build`](DataBindingBuilder::build) is told.
//!
//! # The value before the first
//!
//! In Java that is null unless `initialValue` was called, and then anything at all is a change. So a side that has
//! not had a snapshot sends all it has with the first tick. That stays, by [marking
//! it](SyncValue::mark_as_changed). But a `T` has no null, so there has to be some value from the start: it is what
//! the getter says. `resolveType` asks that on both sides too, when no type was given.
//!
//! # What was dropped
//!
//! - `TrackData`. A value with listeners is what [`Bound`] is, and that is a [`DataProvider`] here. `setValue` is
//!   [`Bound::replace`] and then [`Bound::notify`], and `setValueSilent` is without the second. Kotlin's `getValue`,
//!   `setValue` and `map` are for its delegates, and there are none.
//! - `IPausable`. Only a [`ScrollDataSource`] was one.
//! - `map` of the two sources. It is a closure around a closure, and an iterator's `map`.
//! - The two sources of an `IBinding`, one for each side, of which only that of its own is ever read. There is one.
//!
//! # Deviations
//!
//! - A `frequency` of zero is one. Java divides by it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::binding::{DataProvider, DataSource, SyncStrategy};
use super::value::{Hooks, SyncData, SyncValue};
use crate::gui::ui::elements::Bound;
use crate::gui::ui::widget::{UIElement, WeakUIElement};
use crate::syncdata::Subscription;

/// `SimpleBinding<T>` — a [`SyncValue`], and where its value is on this side.
pub struct SimpleBinding<T> {
    is_remote: bool,
    c2s: SyncStrategy,
    s2c: SyncStrategy,
    value: SyncValue<T>,
    /// `remoteDataSource` on the client, `serverDataSource` on the server.
    source: Rc<RefCell<DataSource<T>>>,
    /// The element that is the source, if [`bind`](super::bind) made it that.
    widget: RefCell<WeakUIElement>,
}

impl<T: SyncData> SimpleBinding<T> {
    /// `new SimpleBinding(isRemote, name, type, initialValue, c2sStrategy, s2cStrategy)`, without a source.
    pub fn new(
        is_remote: bool,
        name: impl Into<String>,
        initial: T,
        c2s: SyncStrategy,
        s2c: SyncStrategy,
    ) -> Self {
        let value = SyncValue::new(name, initial);
        value.set_strategies(is_remote, c2s, s2c);
        let source = Rc::new(RefCell::new(DataSource::default()));
        // Not borrowed while it is asked, for it may be told to be another.
        let (read, write) = (Rc::clone(&source), Rc::clone(&source));
        value.set_provider(move || {
            let source = read.borrow().clone();
            source.get()
        });
        value.on_receive(move |value: &T| {
            let source = write.borrow().clone();
            source.set(value.clone());
        });
        Self {
            is_remote,
            c2s,
            s2c,
            value,
            source,
            widget: RefCell::default(),
        }
    }

    /// `isRemote`.
    pub fn is_remote(&self) -> bool {
        self.is_remote
    }

    /// `c2sStrategy`.
    pub fn c2s_strategy(&self) -> SyncStrategy {
        self.c2s
    }

    /// `s2cStrategy`.
    pub fn s2c_strategy(&self) -> SyncStrategy {
        self.s2c
    }

    /// `getSyncValue`. Its listeners are `registerListener` and the two like it.
    pub fn sync_value(&self) -> &SyncValue<T> {
        &self.value
    }

    /// `getRemoteDataSource` on the client, `getServerDataSource` on the server.
    pub fn source(&self) -> DataSource<T> {
        self.source.borrow().clone()
    }

    /// `setRemoteDataSource` on the client, `setServerDataSource` on the server.
    pub fn set_source(&self, source: DataSource<T>) {
        self.widget.take();
        let _last = self.source.replace(source);
    }

    /// Makes `element` the source, on a client that has none.
    pub(super) fn bind_to(&self, element: &UIElement, source: impl FnOnce() -> DataSource<T>) {
        if self.is_remote && self.source.borrow().is_empty() {
            self.set_source(source());
            self.widget.replace(element.downgrade());
        }
    }

    /// Leaves it without one, if `element` is it.
    pub(super) fn unbind_from(&self, element: &UIElement) {
        let widget = self.widget.borrow().upgrade();
        if widget.as_ref() == Some(element) {
            self.set_source(DataSource::default());
        }
    }
}

type Hook<T> = Box<dyn Fn(&T)>;

/// `DataBindingBuilder<T>` — a value that is somewhere on the server, and what is done with it on each side.
///
/// The same code builds it on both. The getter and the setter are the server's. On the client the value is in the
/// widget that is [bound](super::bind) to it, or where [`remote_getter`](Self::remote_getter) and
/// [`remote_setter`](Self::remote_setter) say.
pub struct DataBindingBuilder<T> {
    name: String,
    c2s: SyncStrategy,
    s2c: SyncStrategy,
    server: DataSource<T>,
    remote: DataSource<T>,
    initial: Box<dyn FnOnce() -> T>,
    has_initial: bool,
    on_sync_received: Vec<Hook<T>>,
    on_remote_sync_received: Vec<Hook<T>>,
    on_server_sync_received: Vec<Hook<T>>,
    on_before_sync: Vec<Hook<T>>,
    on_after_sync: Vec<Hook<T>>,
}

impl<T: SyncData> DataBindingBuilder<T> {
    /// `create(getter, setter)`, and `intVal`, `bool`, `string`, `itemStack` and all others of two arguments. It
    /// goes both ways when it changes.
    pub fn new(getter: impl Fn() -> T + 'static, setter: impl Fn(T) + 'static) -> Self {
        let getter = Rc::new(getter);
        let first = Rc::clone(&getter);
        let server = DataSource::new(move || getter(), setter);
        Self::starting_with(server, move || first())
    }

    /// `intValS2C` and its likes — only the server sends it, whenever it changed.
    pub fn s2c(getter: impl Fn() -> T + 'static) -> Self {
        Self::new(getter, |_| {}).c2s_strategy(SyncStrategy::None)
    }

    /// `intValC2S` and its likes — only the client sends it, whenever it changed. The value is `initial` until then,
    /// for there is no getter to ask.
    pub fn c2s(initial: T, setter: impl Fn(T) + 'static) -> Self {
        let server = DataSource {
            get: None,
            set: Some(Rc::new(setter)),
        };
        Self::starting_with(server, move || initial).s2c_strategy(SyncStrategy::None)
    }

    fn starting_with(server: DataSource<T>, initial: impl FnOnce() -> T + 'static) -> Self {
        Self {
            name: "unknown".to_owned(),
            c2s: SyncStrategy::default(),
            s2c: SyncStrategy::default(),
            server,
            remote: DataSource::default(),
            initial: Box::new(initial),
            has_initial: false,
            on_sync_received: Vec::new(),
            on_remote_sync_received: Vec::new(),
            on_server_sync_received: Vec::new(),
            on_before_sync: Vec::new(),
            on_after_sync: Vec::new(),
        }
    }

    /// `name` — has to be the same on both sides, and may be that of others.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// `c2sStrategy`.
    pub fn c2s_strategy(mut self, strategy: SyncStrategy) -> Self {
        self.c2s = strategy;
        self
    }

    /// `s2cStrategy`.
    pub fn s2c_strategy(mut self, strategy: SyncStrategy) -> Self {
        self.s2c = strategy;
        self
    }

    /// `remoteGetter` — where the client has the value from, and not from a widget.
    pub fn remote_getter(mut self, getter: impl Fn() -> T + 'static) -> Self {
        self.remote.get = Some(Rc::new(move || Some(getter())));
        self
    }

    /// `remoteSetter` — what the client does with a value that arrives, and not show it in a widget.
    pub fn remote_setter(mut self, setter: impl Fn(T) + 'static) -> Self {
        self.remote.set = Some(Rc::new(setter));
        self
    }

    /// `initialValue` — what both sides know it to be. It is not sent until it is something else.
    pub fn initial_value(mut self, value: T) -> Self {
        self.initial = Box::new(move || value);
        self.has_initial = true;
        self
    }

    /// `onSyncReceived` — when a value arrived, on whichever side, and is where it belongs. As with all of these, a
    /// second one is called after the first and does not replace it.
    pub fn on_sync_received(mut self, hook: impl Fn(&T) + 'static) -> Self {
        self.on_sync_received.push(Box::new(hook));
        self
    }

    /// `onRemoteSyncReceived` — the same, on the client only.
    pub fn on_remote_sync_received(mut self, hook: impl Fn(&T) + 'static) -> Self {
        self.on_remote_sync_received.push(Box::new(hook));
        self
    }

    /// `onServerSyncReceived` — the same, on the server only.
    pub fn on_server_sync_received(mut self, hook: impl Fn(&T) + 'static) -> Self {
        self.on_server_sync_received.push(Box::new(hook));
        self
    }

    /// `onBeforeSync` — see [`SyncValue::before_send`].
    pub fn on_before_sync(mut self, hook: impl Fn(&T) + 'static) -> Self {
        self.on_before_sync.push(Box::new(hook));
        self
    }

    /// `onAfterSync` — see [`SyncValue::after_send`].
    pub fn on_after_sync(mut self, hook: impl Fn(&T) + 'static) -> Self {
        self.on_after_sync.push(Box::new(hook));
        self
    }

    /// `build(isRemote)` — for the client, or for the server.
    pub fn build(self, is_remote: bool) -> SimpleBinding<T> {
        let initial = (self.initial)();
        let binding = SimpleBinding::new(is_remote, self.name, initial, self.c2s, self.s2c);
        let (source, hooks) = if is_remote {
            (self.remote, self.on_remote_sync_received)
        } else {
            (self.server, self.on_server_sync_received)
        };
        binding.set_source(source);
        let value = binding.sync_value();
        for hook in hooks.into_iter().chain(self.on_sync_received) {
            value.on_receive(hook);
        }
        for hook in self.on_before_sync {
            value.before_send(hook);
        }
        for hook in self.on_after_sync {
            value.after_send(hook);
        }
        if !self.has_initial {
            value.mark_as_changed();
        }
        binding
    }
}

/// What the two sources have in common: they look every so many ticks, and tell of what is not what it was.
struct Watch<T> {
    hooks: Hooks<T>,
    last: RefCell<Option<T>>,
    /// How many ticks there were.
    ticks: Cell<u64>,
    frequency: u32,
}

impl<T: Clone + PartialEq + 'static> Watch<T> {
    fn new(last: Option<T>, frequency: u32) -> Self {
        Self {
            hooks: Hooks::default(),
            last: RefCell::new(last),
            ticks: Cell::new(0),
            frequency,
        }
    }

    /// How often it has looked, counting this time, if it is to look now.
    fn turn(&self) -> Option<u64> {
        let ticks = self.ticks.get() + 1;
        self.ticks.set(ticks);
        let frequency = u64::from(self.frequency.max(1));
        ticks.is_multiple_of(frequency).then(|| ticks / frequency)
    }

    /// `checkUpdate`.
    fn check(&self, value: Option<T>) {
        let is_new = *self.last.borrow() != value;
        if is_new {
            let _last = self.last.replace(value.clone());
            if let Some(value) = &value {
                self.hooks.call(value);
            }
        }
    }
}

/// `SupplierDataSource<T>` — asks a closure, with every tick.
pub struct SupplierDataSource<T> {
    supplier: Box<dyn Fn() -> T>,
    watch: Watch<T>,
}

impl<T: Clone + PartialEq + 'static> SupplierDataSource<T> {
    /// `of(supplier)`. What it says now is no change.
    pub fn new(supplier: impl Fn() -> T + 'static) -> Self {
        let watch = Watch::new(Some(supplier()), 1);
        Self {
            supplier: Box::new(supplier),
            watch,
        }
    }

    /// `frequency` — asks only every so many ticks.
    pub fn with_frequency(mut self, ticks: u32) -> Self {
        self.watch.frequency = ticks;
        self
    }
}

impl<T: Clone + PartialEq + 'static> DataProvider<T> for SupplierDataSource<T> {
    fn on_change(&self, listener: Rc<dyn Fn(&T)>) -> Subscription {
        self.watch.hooks.add(move |value| listener(value))
    }

    fn value(&self) -> Option<T> {
        Some((self.supplier)())
    }

    fn tick(&self) {
        if self.watch.turn().is_some() {
            self.watch.check(self.value());
        }
    }
}

/// `ScrollDataSource<T>` — one of a list after the other, a second each.
pub struct ScrollDataSource<T> {
    data: Vec<T>,
    current: Cell<usize>,
    is_paused: Cell<bool>,
    watch: Watch<T>,
}

impl<T: Clone + PartialEq + 'static> ScrollDataSource<T> {
    /// `of(data)`, beginning with the first.
    pub fn new(data: Vec<T>) -> Self {
        Self {
            data,
            current: Cell::new(0),
            is_paused: Cell::new(false),
            watch: Watch::new(None, 20),
        }
    }

    /// `frequency` — how many ticks each is there.
    pub fn with_frequency(mut self, ticks: u32) -> Self {
        self.watch.frequency = ticks;
        self
    }

    /// `getData`.
    pub fn data(&self) -> &[T] {
        &self.data
    }

    /// `pause` and `resume`.
    pub fn set_paused(&self, is_paused: bool) {
        self.is_paused.set(is_paused);
    }

    /// `isPaused`.
    pub fn is_paused(&self) -> bool {
        self.is_paused.get()
    }
}

impl<T: Clone + PartialEq + 'static> DataProvider<T> for ScrollDataSource<T> {
    fn on_change(&self, listener: Rc<dyn Fn(&T)>) -> Subscription {
        self.watch.hooks.add(move |value| listener(value))
    }

    fn value(&self) -> Option<T> {
        self.data.get(self.current.get()).cloned()
    }

    fn tick(&self) {
        if self.is_paused() || self.data.is_empty() {
            return;
        }
        if let Some(turn) = self.watch.turn() {
            self.current.set((turn % self.data.len() as u64) as usize);
            self.watch.check(self.value());
        }
    }
}

/// `TrackData<T>` — tells of a change when it is [notified](Bound::notify).
impl<T: Clone + PartialEq + 'static> DataProvider<T> for Bound<T> {
    fn on_change(&self, listener: Rc<dyn Fn(&T)>) -> Subscription {
        Bound::on_change(self, move |value| listener(value))
    }

    fn value(&self) -> Option<T> {
        Some(self.get())
    }
}

#[cfg(test)]
mod tests;
