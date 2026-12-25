//! The part of `gui.ui.UIElement` that is about the other side: `addSyncValue`, `addRPCEvent`, messages, server
//! listeners and `serverTick`.
//!
//! What an element has is registered with the [`UISyncManager`] of the UI it is in, and with that of the next one
//! when it moves. Both happen as the tree is walked, from an element to what is in it, so two trees that are the
//! same register the same in the same order. That is what the [numbers](super::manager) on the wire rest on.
//!
//! # What was dropped
//!
//! - `sendEvent` of an element. It is [`RpcEmitter::send`], which every event comes with.
//! - `getServerEventListeners`, `getCaptureServerEvent` and `getBaubleServerEvent`. The first is for a test without a
//!   client, which here is a client and a server in one test. The others are for the dispatcher.
//! - The type of the event, which `UIEvent.STREAM_CODEC` begins with. There is an [`RpcEvent`] for each, so the
//!   server knows it.
//!
//! # Deviations
//!
//! - An event for server listeners stays when the last of them is gone. Java removes it, on the side where that
//!   happens. The other then sends to a number that nobody has.
//! - [`send_message`](UIElement::send_message) of an element that listens for no messages does nothing. Java makes
//!   the event for them there and then, on this side only, and from then on the numbers of all events that are
//!   added on both sides are one apart. The Java warns of it. Where nobody listens on the one side nobody does on
//!   the other, for that is the same code.
//! - A server listener cannot stop the event. By the time it runs the client is done with it.
//! - The target of such an event is the element that listens. Java sends none, so there it is null: whoever wants to
//!   know which of several was clicked listens to each.

use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use glam::Vec2;
use serde::{Deserialize, Serialize};

use super::manager::UISyncManager;
use super::rpc::{RpcBody, RpcEmitter, RpcEvent};
use super::value::{ById, Hooks, SyncData, SyncValue, Synced};
use crate::gui::ui::widget::{EventKind, Modifiers, UIElement, UIEvent};
use crate::syncdata::Subscription;
use crate::utils::data::CompoundTag;

/// `messageRPC` and `messageHandlers`.
struct Messages {
    event: RpcEvent<(String, CompoundTag)>,
    handlers: Rc<RefCell<BTreeMap<String, Hooks<CompoundTag>>>>,
}

/// One of `serverCaptureEventListeners` and `serverBaubleEventListeners`.
#[derive(Clone)]
struct ServerListeners {
    kind: EventKind,
    is_capture: bool,
    event: RpcEvent<SentEvent>,
    listeners: Hooks<UIEvent>,
}

/// What an element has that is synced.
#[derive(Default)]
pub(crate) struct ElementSync {
    values: RefCell<Vec<ById<dyn Synced>>>,
    events: RefCell<Vec<ById<RpcBody>>>,
    messages: OnceCell<Messages>,
    server: RefCell<Vec<ServerListeners>>,
}

impl ElementSync {
    /// The element is in the UI of `manager` now.
    pub fn enter(&self, manager: &UISyncManager) {
        let values = self.values.borrow().clone();
        values
            .into_iter()
            .for_each(|value| manager.add_value(value));
        let events = self.events.borrow().clone();
        events
            .into_iter()
            .for_each(|event| manager.add_event(event));
    }

    /// It is not any longer.
    pub fn leave(&self, manager: &UISyncManager) {
        let values = self.values.borrow().clone();
        values.iter().for_each(|value| manager.remove_value(value));
        let events = self.events.borrow().clone();
        events.iter().for_each(|event| manager.remove_event(event));
    }
}

/// `UIEvent.STREAM_CODEC` — what a server hears of an event.
#[derive(Clone, Serialize, Deserialize)]
struct SentEvent {
    position: Vec2,
    delta: Vec2,
    button: i32,
    /// Shift, control and alt.
    modifiers: [bool; 3],
    key_code: i32,
    scan_code: i32,
    character: Option<char>,
    command: Option<String>,
}

impl SentEvent {
    fn new(event: &UIEvent) -> Self {
        let Modifiers { shift, ctrl, alt } = event.modifiers;
        Self {
            position: event.position,
            delta: event.delta,
            button: event.button,
            modifiers: [shift, ctrl, alt],
            key_code: event.key_code,
            scan_code: event.scan_code,
            character: event.character,
            command: event.command.clone(),
        }
    }

    /// As it happened to `element`, on the server.
    fn arrive(self, kind: EventKind, element: &UIElement) -> UIEvent {
        let [shift, ctrl, alt] = self.modifiers;
        let mut event = UIEvent::new(kind, element);
        event.position = self.position;
        event.delta = self.delta;
        event.button = self.button;
        event.modifiers = Modifiers { shift, ctrl, alt };
        event.key_code = self.key_code;
        event.scan_code = self.scan_code;
        event.character = self.character;
        event.command = self.command;
        event
    }
}

/// `sendServer` — whether a server hears of these. It does of what a user does, save for dragging. What a client
/// does by itself it keeps to itself, and a server ticks its own elements.
fn is_for_server(kind: EventKind) -> bool {
    match kind {
        EventKind::MouseDown
        | EventKind::MouseUp
        | EventKind::Click
        | EventKind::DoubleClick
        | EventKind::MouseMove
        | EventKind::MouseEnter
        | EventKind::MouseLeave
        | EventKind::MouseWheel
        | EventKind::Focus
        | EventKind::Blur
        | EventKind::KeyDown
        | EventKind::KeyUp
        | EventKind::CharTyped
        | EventKind::ExecuteCommand
        | EventKind::FileDrop => true,
        EventKind::DragEnter
        | EventKind::DragLeave
        | EventKind::DragUpdate
        | EventKind::DragSourceUpdate
        | EventKind::DragPerform
        | EventKind::DragEnd
        | EventKind::FocusIn
        | EventKind::FocusOut
        | EventKind::HoverTooltips
        | EventKind::ValidateCommand
        | EventKind::LayoutChanged
        | EventKind::StyleChanged
        | EventKind::Added
        | EventKind::Removed
        | EventKind::UiChanged
        | EventKind::Tick => false,
    }
}

impl UIElement {
    // ---- values and events ----

    /// `addSyncValue`. Nothing, when it is there already.
    pub fn add_sync_value<T: SyncData>(&self, value: &SyncValue<T>) -> &Self {
        let value = value.erased();
        if !self.sync().values.borrow().contains(&value) {
            self.sync().values.borrow_mut().push(value.clone());
            if let Some(ui) = self.ui() {
                ui.sync_manager().add_value(value);
            }
        }
        self
    }

    /// `removeSyncValue`.
    pub fn remove_sync_value<T: SyncData>(&self, value: &SyncValue<T>) -> &Self {
        let value = value.erased();
        self.sync()
            .values
            .borrow_mut()
            .retain(|other| *other != value);
        if let Some(ui) = self.ui() {
            ui.sync_manager().remove_value(&value);
        }
        self
    }

    /// `addRPCEvent` — and what sends it.
    pub fn add_rpc_event<A: SyncData, R: SyncData>(
        &self,
        event: &RpcEvent<A, R>,
    ) -> RpcEmitter<A, R> {
        let erased = event.erased();
        if !self.sync().events.borrow().contains(&erased) {
            self.sync().events.borrow_mut().push(erased.clone());
            if let Some(ui) = self.ui() {
                ui.sync_manager().add_event(erased);
            }
        }
        RpcEmitter::new(event, self)
    }

    /// `removeRPCEvent`.
    pub fn remove_rpc_event<A: SyncData, R: SyncData>(&self, event: &RpcEvent<A, R>) -> &Self {
        let event = event.erased();
        self.sync()
            .events
            .borrow_mut()
            .retain(|other| *other != event);
        if let Some(ui) = self.ui() {
            ui.sync_manager().remove_event(&event);
        }
        self
    }

    // ---- messages ----

    /// `onMessage` — calls `handler` with what the other side [sends](Self::send_message) to this element by that
    /// name. Unsubscribing is `offMessage`. Both sides have to call this for the element, though one of them may have
    /// nothing to do in the handler.
    pub fn on_message(&self, name: &str, handler: impl Fn(&CompoundTag) + 'static) -> Subscription {
        let messages = self.sync().messages.get_or_init(|| {
            let handlers = Rc::new(RefCell::new(BTreeMap::<String, Hooks<CompoundTag>>::new()));
            let known = Rc::clone(&handlers);
            let event = RpcEvent::new(move |(name, data): (String, CompoundTag)| {
                let hooks = known.borrow().get(&name).cloned();
                if let Some(hooks) = hooks {
                    hooks.call(&data);
                }
            });
            self.add_rpc_event(&event);
            Messages { event, handlers }
        });
        let mut handlers = messages.handlers.borrow_mut();
        handlers.entry(name.to_owned()).or_default().add(handler)
    }

    /// `sendMessage` — to this element on the other side. False when it was not sent.
    pub fn send_message(&self, name: &str, data: CompoundTag) -> bool {
        let (Some(messages), Some(ui)) = (self.sync().messages.get(), self.ui()) else {
            return false;
        };
        let message = (name.to_owned(), data);
        ui.sync_manager().send_event(&messages.event, message)
    }

    // ---- server listeners ----

    /// `addServerEventListener` — called on the server when the event reaches this element on the client.
    /// `setOnServerClick` is this for [`EventKind::MouseDown`]. A [`EventKind::Tick`] is the server's own.
    ///
    /// Both sides have to call it. A client only takes note that there is one.
    pub fn on_server(
        &self,
        kind: EventKind,
        listener: impl Fn(&UIEvent) + 'static,
    ) -> Subscription {
        self.server_listeners_or_new(kind, false).add(listener)
    }

    /// `addServerEventListener(type, listener, true)` — for events on their way down.
    pub fn on_server_capture(
        &self,
        kind: EventKind,
        listener: impl Fn(&UIEvent) + 'static,
    ) -> Subscription {
        self.server_listeners_or_new(kind, true).add(listener)
    }

    fn server_listeners(&self, kind: EventKind, is_capture: bool) -> Option<ServerListeners> {
        let server = self.sync().server.borrow();
        let is_it = |other: &&ServerListeners| (other.kind, other.is_capture) == (kind, is_capture);
        server.iter().find(is_it).cloned()
    }

    fn server_listeners_or_new(&self, kind: EventKind, is_capture: bool) -> Hooks<UIEvent> {
        if let Some(known) = self.server_listeners(kind, is_capture) {
            return known.listeners;
        }
        let listeners = Hooks::<UIEvent>::default();
        let (element, told) = (self.downgrade(), listeners.clone());
        let event = RpcEvent::new(move |sent: SentEvent| {
            if let Some(element) = element.upgrade() {
                told.call(&sent.arrive(kind, &element));
            }
        });
        self.add_rpc_event(&event);
        self.sync().server.borrow_mut().push(ServerListeners {
            kind,
            is_capture,
            event,
            listeners: listeners.clone(),
        });
        listeners
    }

    /// Lets the server know of `event`, which has reached this element, if it asked to.
    pub(crate) fn tell_server(&self, event: &UIEvent, is_capture: bool) {
        if !is_for_server(event.kind) {
            return;
        }
        if let Some(known) = self.server_listeners(event.kind, is_capture)
            && let Some(ui) = self.ui()
        {
            let sent = SentEvent::new(event);
            ui.sync_manager().send_event(&known.event, sent);
        }
    }

    /// `serverTick` — what is in it first.
    pub(crate) fn tick_server(&self) {
        for child in self.children() {
            if child.is_active() && child.is_displayed() {
                child.tick_server();
            }
        }
        for is_capture in [true, false] {
            if let Some(known) = self.server_listeners(EventKind::Tick, is_capture) {
                known.listeners.call(&UIEvent::new(EventKind::Tick, self));
            }
        }
    }
}

#[cfg(test)]
mod tests;
