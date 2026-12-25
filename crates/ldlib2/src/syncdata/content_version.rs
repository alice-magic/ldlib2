//! `IContentVersion` and `IContentChangeAware`.
//!
//! A value that counts its own changes lets the sync compare one number instead of serialising the
//! whole value. Java documents the contract precisely and it is worth keeping verbatim in spirit:
//! [`ContentVersion::content_version`] must return a different number after any change to what the
//! value saves or syncs, and the same number while nothing changed — including changes others make
//! to objects the value hands out. A value that cannot notice those should not implement this.

use std::rc::Rc;

/// `IContentVersion`.
pub trait ContentVersion {
    /// A number that changes whenever what this value saves or syncs changes.
    fn content_version(&self) -> i64;
}

/// `IContentChangeAware` — a callback fired when the contents change.
pub trait ContentChangeAware {
    /// `setOnContentsChanged`.
    fn set_on_contents_changed(&mut self, listener: Rc<dyn Fn()>);

    /// `getOnContentsChanged`.
    fn on_contents_changed(&self) -> Option<&Rc<dyn Fn()>>;
}

/// The default implementation, for a type that has nowhere to keep the callback but a field.
#[derive(Default)]
pub struct ContentsChangedCallback {
    listener: Option<Rc<dyn Fn()>>,
}

impl ContentsChangedCallback {
    /// Fire the callback, if one is set.
    pub fn fire(&self) {
        if let Some(listener) = &self.listener {
            listener();
        }
    }
}

impl ContentChangeAware for ContentsChangedCallback {
    fn set_on_contents_changed(&mut self, listener: Rc<dyn Fn()>) {
        self.listener = Some(listener);
    }

    fn on_contents_changed(&self) -> Option<&Rc<dyn Fn()>> {
        self.listener.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn callback_fires_when_set() {
        let hits = Rc::new(RefCell::new(0));
        let mut cb = ContentsChangedCallback::default();
        cb.set_on_contents_changed(Rc::new({
            let hits = Rc::clone(&hits);
            move || *hits.borrow_mut() += 1
        }));
        cb.fire();
        cb.fire();
        assert_eq!(*hits.borrow(), 2);
        assert!(cb.on_contents_changed().is_some());
    }

    #[test]
    fn no_callback_is_silent() {
        ContentsChangedCallback::default().fire();
    }
}