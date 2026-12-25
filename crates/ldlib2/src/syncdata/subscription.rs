//! `ISubscription` — a handle that undoes a registration.
//!
//! Java's is a `@FunctionalInterface` with an `andThen` default. Rust gets the same from an owned
//! closure; [`Subscription::and_then`] composes two into one, as `Composite` does there.

/// Undo a registration. Unsubscribing twice is a no-op, as in Java.
pub struct Subscription {
    cancel: Option<Box<dyn FnMut()>>,
}

impl Subscription {
    /// A subscription that runs `cancel` when unsubscribed.
    pub fn new(cancel: impl FnMut() + 'static) -> Self {
        Self {
            cancel: Some(Box::new(cancel)),
        }
    }

    /// A subscription with nothing to undo.
    pub fn noop() -> Self {
        Self { cancel: None }
    }

    /// Run the cancellation, at most once.
    pub fn unsubscribe(&mut self) {
        if let Some(mut cancel) = self.cancel.take() {
            cancel();
        }
    }

    /// `ISubscription.andThen` — both cancel, in order.
    pub fn and_then(self, other: Subscription) -> Subscription {
        let mut a = Some(self);
        let mut b = Some(other);
        Subscription::new(move || {
            if let Some(mut s) = a.take() {
                s.unsubscribe();
            }
            if let Some(mut s) = b.take() {
                s.unsubscribe();
            }
        })
    }

    /// Whether this still has something to undo.
    pub fn is_active(&self) -> bool {
        self.cancel.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn unsubscribe_runs_once() {
        let calls = Rc::new(RefCell::new(0));
        let mut s = Subscription::new({
            let calls = Rc::clone(&calls);
            move || *calls.borrow_mut() += 1
        });
        s.unsubscribe();
        s.unsubscribe();
        assert_eq!(*calls.borrow(), 1);
        assert!(!s.is_active());
    }

    #[test]
    fn and_then_cancels_both_in_order() {
        let order = Rc::new(RefCell::new(Vec::new()));
        let a = Subscription::new({
            let order = Rc::clone(&order);
            move || order.borrow_mut().push('a')
        });
        let b = Subscription::new({
            let order = Rc::clone(&order);
            move || order.borrow_mut().push('b')
        });
        a.and_then(b).unsubscribe();
        assert_eq!(*order.borrow(), vec!['a', 'b']);
    }
}