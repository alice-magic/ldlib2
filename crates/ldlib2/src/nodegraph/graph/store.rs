//! The elements of one kind, by uid and in the order they were made.
//!
//! Java has a list for each kind and one map over them all, and leaves a null in the list where
//! something was deleted, so every loop in the model skips nulls. The nulls keep indices stable for
//! metadata that was never written.

use std::collections::HashMap;

use uuid::Uuid;

#[derive(Clone, Debug)]
pub(super) struct Store<T> {
    order: Vec<Uuid>,
    items: HashMap<Uuid, T>,
}

impl<T> Default for Store<T> {
    fn default() -> Self {
        Self {
            order: Vec::new(),
            items: HashMap::new(),
        }
    }
}

impl<T> Store<T> {
    /// Add at the end, or replace in place.
    pub(super) fn insert(&mut self, uid: Uuid, item: T) {
        if self.items.insert(uid, item).is_none() {
            self.order.push(uid);
        }
    }

    pub(super) fn remove(&mut self, uid: Uuid) -> Option<T> {
        let item = self.items.remove(&uid)?;
        self.order.retain(|other| *other != uid);
        Some(item)
    }

    pub(super) fn get(&self, uid: Uuid) -> Option<&T> {
        self.items.get(&uid)
    }

    pub(super) fn get_mut(&mut self, uid: Uuid) -> Option<&mut T> {
        self.items.get_mut(&uid)
    }

    pub(super) fn contains(&self, uid: Uuid) -> bool {
        self.items.contains_key(&uid)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &T> {
        self.order.iter().filter_map(|uid| self.items.get(uid))
    }

    pub(super) fn uids(&self) -> &[Uuid] {
        &self.order
    }

    /// The order itself, to rearrange. Nothing may be added to it or taken out.
    pub(super) fn uids_mut(&mut self) -> &mut [Uuid] {
        &mut self.order
    }
}
