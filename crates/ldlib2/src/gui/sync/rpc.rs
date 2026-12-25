//! `gui.sync.rpc` — a function of a UI that one side has the other call.
//!
//! # How the parameters are declared
//!
//! By the closure. Java is given a class for each parameter, and `RPCEventBuilder` has twenty-six methods called
//! `simple`, one for each number of them from none to twelve, with and without something returned. All it does with
//! a class is find what encodes it, and pair it with an element of an `Object[]`. serde encodes a tuple, up to
//! sixteen of them, so the parameters are *one* type and there is one constructor:
//!
//! ```
//! # use ldlib2::gui::sync::RpcEvent;
//! let nothing = RpcEvent::new(|()| println!("called"));
//! let one = RpcEvent::new(|name: String| println!("{name}"));
//! let several = RpcEvent::new(|(slot, name): (i32, String)| println!("{slot} {name}"));
//! let answers = RpcEvent::new(|(a, b): (i32, i32)| a + b);
//! assert!(answers.has_return() && !several.has_return());
//! ```
//!
//! `checkArgs` went with that. A call with too few arguments, or one of another type, does not compile. One that
//! comes from the other side is not a tuple of that length, and is not run.
//!
//! # Whether it returns something
//!
//! Is whether the closure does. In Java that is a `returnHolder` which may be null, next to an executor that
//! returns an `Object` either way, so the two can disagree. Here it is `R`, and `()` is nothing.
//!
//! # What was dropped
//!
//! - `RPCEventBuilder`, with `arg`, `args`, `returnType` and their initial values. Java needs a value for the type
//!   of an argument that has not been set yet, and nothing here is ever unset.
//! - `RPCEventBuilder.dsl.kt`. `rpcEvent` and `rpcEventR` fill in the classes, which the compiler does.
//! - The holders. An event has one for each argument and changes it with each call, so an executor that sends its
//!   own event overwrites the arguments it was called with.
//!
//! An event has no direction, here or in Java: it is on both sides, and either may call it on the other. So a
//! server runs what a client asks for, whoever it was written for. An executor has to look at its arguments, for
//! they may be from somebody who means harm. If it panics, that is for the host to catch, as it is NeoForge that
//! catches what one throws.

use std::any::TypeId;
use std::marker::PhantomData;
use std::rc::Rc;

use serde_json::{Value, from_value};

use super::value::{ById, SyncData};
use crate::gui::ui::widget::{UIElement, WeakUIElement};
use crate::syncdata::encode;

/// An [`RpcEvent`], whatever it takes.
pub(crate) struct RpcBody {
    /// `hasReturn`.
    pub has_return: bool,
    /// `readParametersFromBuffer`, `executor` and `writeReturnValueToBuffer`. `None` when it was not run, for these
    /// are not its arguments.
    pub run: Box<dyn Fn(Value) -> Option<Value>>,
}

/// `RPCEvent` — a function that takes an `A`, and returns an `R` or nothing. A clone is the same event.
///
/// Both sides have to add theirs to the same element, in the same order as all others.
pub struct RpcEvent<A, R = ()> {
    body: Rc<RpcBody>,
    types: PhantomData<fn(A) -> R>,
}

impl<A, R> Clone for RpcEvent<A, R> {
    fn clone(&self) -> Self {
        Self {
            body: Rc::clone(&self.body),
            types: PhantomData,
        }
    }
}

impl<A: SyncData, R: SyncData> RpcEvent<A, R> {
    /// `RPCEventBuilder.simple(…)` — `executor` runs on the side that is called.
    pub fn new(executor: impl Fn(A) -> R + 'static) -> Self {
        let run = move |args| from_value(args).ok().map(|args| encode(&executor(args)));
        Self {
            body: Rc::new(RpcBody {
                has_return: TypeId::of::<R>() != TypeId::of::<()>(),
                run: Box::new(run),
            }),
            types: PhantomData,
        }
    }

    /// `hasReturn`.
    pub fn has_return(&self) -> bool {
        self.body.has_return
    }

    /// As one of many, for a manager.
    pub(crate) fn erased(&self) -> ById<RpcBody> {
        ById(Rc::clone(&self.body))
    }
}

/// `RPCEmitter` — an event and the element it was added to, which knows the UI to send it from.
pub struct RpcEmitter<A, R = ()> {
    event: RpcEvent<A, R>,
    element: WeakUIElement,
}

impl<A, R> Clone for RpcEmitter<A, R> {
    fn clone(&self) -> Self {
        Self {
            event: self.event.clone(),
            element: self.element.clone(),
        }
    }
}

impl<A: SyncData, R: SyncData> RpcEmitter<A, R> {
    pub(super) fn new(event: &RpcEvent<A, R>, element: &UIElement) -> Self {
        Self {
            event: event.clone(),
            element: element.downgrade(),
        }
    }

    /// `event`.
    pub fn event(&self) -> &RpcEvent<A, R> {
        &self.event
    }

    /// `send(args)`. False when it was not sent: the element is in no UI, or that UI is not
    /// [connected](super::UISyncManager::connect). Java says true to the latter.
    pub fn send(&self, args: A) -> bool {
        let ui = self.element.upgrade().and_then(|element| element.ui());
        ui.is_some_and(|ui| ui.sync_manager().send_event(&self.event, args))
    }

    /// `send(callback, args)` — also calls `callback` with what the other side returns. See
    /// [`UISyncManager::request`](super::UISyncManager::request) for when it does not.
    pub fn request(&self, args: A, callback: impl FnOnce(R) + 'static) -> bool {
        let ui = self.element.upgrade().and_then(|element| element.ui());
        ui.is_some_and(|ui| ui.sync_manager().request(&self.event, args, callback))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn it_runs_with_its_own_arguments_and_no_others() {
        let add = RpcEvent::new(|(a, b): (i32, Option<i32>)| a + b.unwrap_or(100));
        let run = |args| (add.body.run)(args);
        assert_eq!(run(json!([1, 2])), Some(json!(3)));
        assert_eq!(run(json!([1, null])), Some(json!(101)));
        for wrong in [json!([1]), json!([1, 2, 3]), json!(["1", 2]), json!(null)] {
            assert_eq!(run(wrong.clone()), None, "{wrong}");
        }
        assert!(add.has_return());

        let none = RpcEvent::new(|()| {});
        assert_eq!((none.body.run)(json!(null)), Some(json!(null)));
        assert_eq!((none.body.run)(json!([1])), None);
        assert!(!none.has_return());

        // As many as the longest `simple` takes, and then some.
        type Many = (u8, u8, u8, u8, u8, u8, u8, u8, u8, u8, u8, u8, u8, u8);
        let last = RpcEvent::new(|many: Many| many.13);
        let many = (0..14).collect::<Value>();
        assert_eq!((last.body.run)(many), Some(json!(13)));
    }
}
