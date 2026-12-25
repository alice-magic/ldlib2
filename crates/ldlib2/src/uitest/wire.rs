//! `uitest.mp`, `ServerContext`, `MPServerRunner` and `MPClientSession` — several sides, and what goes
//! between them.
//!
//! In Java a dedicated server and any number of clients are a process each. A scenario is cut into segments,
//! each process does those that are its own and waits at a barrier for the others', and a hub passes on over
//! TCP who is where. That is what it takes to have games on several machines do one thing after the other.
//!
//! Here the sides are in one [`TestContext`], and one thing after the other is what statements are.
//! [`TestContext::as_role`] does something as one of them, with a UI and a mouse of its own, and all the
//! others go on living, for every frame and every tick is everybody's. So a segment is a call, a barrier is
//! the end of a line, and of the package this is left:
//!
//! | Java | Here |
//! |---|---|
//! | `server(..)`, `client(role, ..)` | [`TestContext::as_role`] |
//! | `allClients(..)` | the same in a `for` |
//! | `serverWaitUntil`, `serverSettle` | [`TestContext::wait_until`], [`TestContext::wait_ticks`] |
//! | `sync`, `syncAll` | [`TestContext::wait_for_sync`], which looks at both sides |
//! | `fetch`, `fetchOn` | a `let` |
//! | `ServerContext` | whatever the scenario has for a server |
//! | the network | a [`Port`] at either end |
//!
//! The hub with its messages, roles and probes, the orchestrator that starts the processes, and what each
//! does when another dies are gone with the processes.
//!
//! What must not be lost is that the sides are apart. A message is a [`Value`], so what cannot be sent cannot
//! be passed by mistake, and it is never there at once. A client that looks at what it changed a moment ago
//! sees the old value, as it does over a network.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use serde_json::Value;

use super::context::TestContext;

/// Messages on their way, each with the tick it arrives in.
type Line = Rc<RefCell<VecDeque<(u64, Value)>>>;

/// One end of a wire. A clone is the same end: a listener may have it.
#[derive(Clone)]
pub struct Port {
    ticks: Rc<Cell<u64>>,
    latency: u64,
    sent: Line,
    arriving: Line,
}

impl Port {
    /// Sends something to the other end.
    pub fn send(&self, message: Value) {
        let arrives = self.ticks.get().saturating_add(self.latency);
        self.sent.borrow_mut().push_back((arrives, message));
    }

    /// The next message that has arrived, in the order they were sent.
    pub fn receive(&self) -> Option<Value> {
        let mut arriving = self.arriving.borrow_mut();
        let (arrives, _) = arriving.front()?;
        if *arrives > self.ticks.get() {
            return None;
        }
        arriving.pop_front().map(|(_, message)| message)
    }
}

impl TestContext {
    /// A wire, and its two ends. A message takes so many ticks, and one at least.
    pub fn wire(&self, latency: u64) -> (Port, Port) {
        let (there, back) = (Line::default(), Line::default());
        let end = |sent: &Line, arriving: &Line| Port {
            ticks: Rc::clone(&self.ticks),
            latency: latency.max(1),
            sent: Rc::clone(sent),
            arriving: Rc::clone(arriving),
        };
        (end(&there, &back), end(&back, &there))
    }
}
