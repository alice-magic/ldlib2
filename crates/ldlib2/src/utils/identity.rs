//! `utils.IdentityMap` — hands out small numbers for values, so a packet can name one.
//!
//! Despite the name it is not `java.util.IdentityHashMap`. Two values are the same when they are
//! equal, which is `T`'s own `Eq` and `Hash` here. `UISyncManager` gets identity out of it because
//! `SyncValue` does not override `equals`; a Rust caller that wants that keys by a wrapper that
//! compares pointers.
//!
//! # Deviations
//!
//! - An unknown value has no id, `None`, where the Java returns `-1`.
//! - No lock and no `AtomicInteger`. Adding takes `&mut self`, so the compiler rules the race out.
//! - [`IdentityMap::values`] goes in id order. The Java's order is whatever the hash map gives.
//! - `getIdToSyncValue` and `getSyncValueToID` hand out the two maps, and with them a way to put the
//!   two out of step. Nothing in the Java uses either, so they are gone.

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;

/// `IdentityMap<T>`.
#[derive(Clone, Debug)]
pub struct IdentityMap<T> {
    next_id: u32,
    id_to_value: BTreeMap<u32, T>,
    value_to_id: HashMap<T, u32>,
}

impl<T> Default for IdentityMap<T> {
    fn default() -> Self {
        Self {
            next_id: 0,
            id_to_value: BTreeMap::new(),
            value_to_id: HashMap::new(),
        }
    }
}

impl<T: Clone + Eq + Hash> IdentityMap<T> {
    /// `new IdentityMap()`.
    pub fn new() -> Self {
        Self::default()
    }

    /// `add` — the value's id, a new one if it has none yet. Ids count up from zero, and one that
    /// was removed is not handed out again until [`clear`](Self::clear).
    pub fn add(&mut self, value: T) -> u32 {
        if let Some(id) = self.id(&value) {
            return id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.id_to_value.insert(id, value.clone());
        self.value_to_id.insert(value, id);
        id
    }

    /// `remove`. False when the value was not there.
    pub fn remove(&mut self, value: &T) -> bool {
        match self.value_to_id.remove(value) {
            Some(id) => self.id_to_value.remove(&id).is_some(),
            None => false,
        }
    }

    /// `clear` — also starts the ids over from zero.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// `getID`.
    pub fn id(&self, value: &T) -> Option<u32> {
        self.value_to_id.get(value).copied()
    }

    /// `getValue`.
    pub fn value(&self, id: u32) -> Option<&T> {
        self.id_to_value.get(&id)
    }

    /// `contains`.
    pub fn contains(&self, value: &T) -> bool {
        self.value_to_id.contains_key(value)
    }

    /// `containsId`.
    pub fn contains_id(&self, id: u32) -> bool {
        self.id_to_value.contains_key(&id)
    }

    /// `size`.
    pub fn len(&self) -> usize {
        self.id_to_value.len()
    }

    /// `isEmpty`.
    pub fn is_empty(&self) -> bool {
        self.id_to_value.is_empty()
    }

    /// `values`, in id order.
    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.id_to_value.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_map_knows_nothing() {
        let mut map = IdentityMap::<&str>::new();
        assert!(map.is_empty());
        assert_eq!(map.id(&"a"), None);
        assert_eq!(map.value(0), None);
        assert!(!map.contains(&"a") && !map.contains_id(0));
        assert!(!map.remove(&"a"));
    }

    #[test]
    fn ids_count_up_and_an_equal_value_keeps_its_own() {
        let mut map = IdentityMap::new();
        assert_eq!(map.add("a".to_owned()), 0);
        assert_eq!(map.add("b".to_owned()), 1);
        assert_eq!(map.add("a".to_owned()), 0);
        assert_eq!(map.len(), 2);
        assert_eq!(map.id(&"b".to_owned()), Some(1));
        assert_eq!(map.value(1).map(String::as_str), Some("b"));
    }

    #[test]
    fn a_removed_id_is_not_reused() {
        let mut map = IdentityMap::new();
        for value in ["a", "b", "c"] {
            map.add(value);
        }
        assert!(map.remove(&"b"));
        assert!(!map.contains(&"b") && !map.contains_id(1));
        assert_eq!(map.len(), 2);

        // Adding it back makes it a new entry, at the end.
        assert_eq!(map.add("b"), 3);
        assert_eq!(map.values().copied().collect::<Vec<_>>(), ["a", "c", "b"]);
    }

    #[test]
    fn clearing_starts_the_ids_over() {
        let mut map = IdentityMap::new();
        map.add("a");
        map.add("b");
        map.clear();
        assert!(map.is_empty());
        assert_eq!(map.value(0), None);
        assert_eq!(map.add("b"), 0);
    }
}
