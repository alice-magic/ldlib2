//! `utils.Scope` — put something in place for the length of a block, and take it back after.
//!
//! The Java is an interface: `AutoCloseable` without the checked exception, so that
//! `try (var scope = …)` needs no `catch`. Rust has neither the exception nor the `try`, and `Drop`
//! is the interface. What its callers do with it does need a type, though. `ModularUI.scopedActive`,
//! `KeyState.scoped` and `SurfaceStack.push` each return a lambda that restores what was there
//! before, and [`Scope`] is that lambda run on drop.
//!
//! A type that owns what it restores, like `GlContextScope`, implements `Drop` itself.

/// `Scope` — runs its closure once, when dropped. That includes an early return and a panic, as the
/// Java's closes on a return and an exception. `close()` is `drop(scope)`.
///
/// Bind it to a name: `let _scope = …`. A plain `let _ = …` drops it on the spot.
#[must_use = "a scope closes as soon as it is dropped"]
pub struct Scope<'a> {
    close: Option<Box<dyn FnOnce() + 'a>>,
}

impl<'a> Scope<'a> {
    /// A scope that runs `close` at its end.
    pub fn new(close: impl FnOnce() + 'a) -> Self {
        Self {
            close: Some(Box::new(close)),
        }
    }
}

impl Drop for Scope<'_> {
    fn drop(&mut self) {
        if let Some(close) = self.close.take() {
            close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// The shape every Java caller has: install, and hand back what restores the previous value.
    fn install(active: &Cell<i32>, value: i32) -> Scope<'_> {
        let previous = active.replace(value);
        Scope::new(move || active.set(previous))
    }

    #[test]
    fn nested_scopes_restore_in_reverse() {
        let active = Cell::new(0);
        {
            let _outer = install(&active, 1);
            {
                let _inner = install(&active, 2);
                assert_eq!(active.get(), 2);
            }
            assert_eq!(active.get(), 1);
        }
        assert_eq!(active.get(), 0);
    }

    #[test]
    fn closing_early_happens_once() {
        let closed = Cell::new(0);
        {
            let scope = Scope::new(|| closed.set(closed.get() + 1));
            assert_eq!(closed.get(), 0);
            drop(scope);
            assert_eq!(closed.get(), 1);
        }
        assert_eq!(closed.get(), 1);
    }

    #[test]
    fn a_panic_still_closes() {
        let active = Cell::new(0);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _scope = install(&active, 1);
            // Unwinds like a panic, without the panic hook printing into the test output.
            std::panic::resume_unwind(Box::new(()));
        }));
        assert!(result.is_err());
        assert_eq!(active.get(), 0);
    }
}
