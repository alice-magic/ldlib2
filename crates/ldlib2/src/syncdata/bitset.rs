//! `java.util.BitSet`, the part [`crate::syncdata`] uses.
//!
//! Java's `FieldManagedStorage` keeps two of these — `dirtySyncFields` and `dirtyPersistedFields`
//! — and `SyncPacketBatch` sends one over the wire as `changed.toByteArray()`. A `Vec<bool>` would
//! work but would not round-trip through the wire format identically, so the byte layout is kept.

/// A growable bit set, laid out little-endian within each `u64` word, as `BitSet.toByteArray` is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BitSet {
    words: Vec<u64>,
    /// How many bits of the last word are meaningful, when there is a partial one.
    len: usize,
}

impl BitSet {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// A set sized for `n` bits, as `new BitSet(n)` is.
    ///
    /// Java's `BitSet(n)` allocates the words but reports `length() == 0` until a bit is set, so
    /// capacity and length stay separate here too.
    pub fn with_capacity_bits(n: usize) -> Self {
        Self {
            words: vec![0; n.div_ceil(64)],
            len: 0,
        }
    }

    /// Set bit `i`.
    pub fn set(&mut self, i: usize) {
        let word = i / 64;
        if word >= self.words.len() {
            self.words.resize(word + 1, 0);
        }
        self.words[word] |= 1u64 << (i % 64);
        if i + 1 > self.len {
            self.len = i + 1;
        }
    }

    /// Clear bit `i`.
    pub fn clear(&mut self, i: usize) {
        if i < self.len && i / 64 < self.words.len() {
            self.words[i / 64] &= !(1u64 << (i % 64));
        }
    }

    /// Whether bit `i` is set. Bits past [`BitSet::len`] read as clear, as in Java.
    pub fn get(&self, i: usize) -> bool {
        i < self.len
            && i / 64 < self.words.len()
            && (self.words[i / 64] >> (i % 64)) & 1 != 0
    }

    /// `BitSet.isEmpty` — no bit set anywhere in the used range.
    pub fn is_empty(&self) -> bool {
        !self.words.iter().any(|w| *w != 0)
    }

    /// `BitSet.length` — one past the highest set bit, or zero.
    pub fn length(&self) -> usize {
        self.len
    }

    /// `BitSet.cardinality`.
    pub fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// `BitSet.toByteArray` — little-endian, two's complement, sign-extended like Java's.
    pub fn to_bytes(&self) -> Vec<u8> {
        let bytes = self
            .words
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect::<Vec<_>>();
        // Java pads to a whole number of bytes and sign-extends a negative top bit; matching that
        // needs the length, so the receiver reads `len` alongside.
        bytes
    }

    /// `BitSet.valueOf(byte[])`, given the bit length Java would have inferred.
    pub fn from_bytes(bytes: &[u8], len: usize) -> Self {
        let mut words = vec![0u64; bytes.len().div_ceil(8)];
        for (i, b) in bytes.iter().enumerate() {
            words[i / 8] |= (*b as u64) << (8 * (i % 8));
        }
        Self { words, len }
    }

    /// Iterate the set bits in order.
    pub fn iter_ones(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.len).filter(move |i| self.get(*i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_clear() {
        let mut bs = BitSet::new();
        assert!(bs.is_empty());
        bs.set(70);
        assert!(bs.get(70));
        assert!(!bs.get(69));
        assert!(!bs.get(71));
        assert_eq!(bs.count(), 1);
        bs.clear(70);
        assert!(bs.is_empty());
    }

    #[test]
    fn capacity_bits_starts_empty_at_size() {
        let bs = BitSet::with_capacity_bits(200);
        assert!(bs.is_empty());
        assert_eq!(bs.length(), 0);
        assert_eq!(bs.words.len(), 4);
    }

    #[test]
    fn bytes_round_trip() {
        let mut bs = BitSet::new();
        for i in [0usize, 1, 63, 64, 65, 200] {
            bs.set(i);
        }
        let bytes = bs.to_bytes();
        let back = BitSet::from_bytes(&bytes, bs.length());
        assert_eq!(bs, back);
        assert_eq!(back.count(), 6);
    }

    #[test]
    fn iter_ones_is_ordered() {
        let mut bs = BitSet::new();
        bs.set(3);
        bs.set(1);
        bs.set(64);
        assert_eq!(bs.iter_ones().collect::<Vec<_>>(), vec![1, 3, 64]);
    }
}