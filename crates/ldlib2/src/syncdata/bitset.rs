//! `java.util.BitSet`, the part [`crate::syncdata`] uses.
//!
//! A sync says which fields it carries as `changed.toByteArray()`, so the byte layout is Java's:
//! little-endian, and only as long as the highest bit needs.

/// A growable set of bits. Two are equal when the same bits are set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BitSet {
    /// Never ends in a zero, so there is nothing to keep in step with it: the length is worked out.
    words: Vec<u64>,
}

impl BitSet {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set bit `i`.
    pub fn set(&mut self, i: usize) {
        let word = i / 64;
        if word >= self.words.len() {
            self.words.resize(word + 1, 0);
        }
        self.words[word] |= 1u64 << (i % 64);
    }

    /// Clear bit `i`.
    pub fn clear(&mut self, i: usize) {
        if let Some(word) = self.words.get_mut(i / 64) {
            *word &= !(1u64 << (i % 64));
        }
        self.trim();
    }

    fn trim(&mut self) {
        while self.words.last() == Some(&0) {
            self.words.pop();
        }
    }

    /// Whether bit `i` is set. Bits past [`BitSet::length`] are clear, as in Java.
    pub fn get(&self, i: usize) -> bool {
        let word = self.words.get(i / 64);
        word.is_some_and(|word| (word >> (i % 64)) & 1 != 0)
    }

    /// `BitSet.isEmpty` — whether no bit is set.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// `BitSet.length` — one past the highest bit that is set, or zero.
    pub fn length(&self) -> usize {
        self.words.last().map_or(0, |last| {
            self.words.len() * 64 - last.leading_zeros() as usize
        })
    }

    /// `BitSet.cardinality`.
    pub fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// `BitSet.toByteArray`.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes: Vec<_> = self.words.iter().flat_map(|w| w.to_le_bytes()).collect();
        bytes.truncate(self.length().div_ceil(8));
        bytes
    }

    /// `BitSet.valueOf(byte[])`.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut set = Self {
            words: vec![0; bytes.len().div_ceil(8)],
        };
        for (i, byte) in bytes.iter().enumerate() {
            set.words[i / 8] |= u64::from(*byte) << (8 * (i % 8));
        }
        set.trim();
        set
    }

    /// Iterate the set bits in order.
    pub fn iter_ones(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.length()).filter(move |i| self.get(*i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(bits: &[usize]) -> BitSet {
        let mut set = BitSet::new();
        bits.iter().for_each(|i| set.set(*i));
        set
    }

    #[test]
    fn set_get_clear() {
        let mut bs = BitSet::new();
        assert!(bs.is_empty());
        bs.set(70);
        assert!(bs.get(70));
        assert!(!bs.get(69) && !bs.get(71) && !bs.get(1000));
        assert_eq!(bs.count(), 1);
        bs.clear(1000);
        bs.clear(70);
        assert!(bs.is_empty());
    }

    #[test]
    fn clearing_the_highest_bit_makes_it_shorter() {
        let mut bs = of(&[3, 70]);
        assert_eq!(bs.length(), 71);
        bs.clear(70);
        assert_eq!(bs.length(), 4);
        assert_eq!(bs, of(&[3]), "it does not matter how it got there");
        bs.clear(3);
        assert_eq!(bs.length(), 0);
    }

    #[test]
    fn bytes_are_javas_and_round_trip() {
        assert_eq!(BitSet::new().to_bytes(), [0u8; 0]);
        assert_eq!(of(&[0, 9]).to_bytes(), [1, 2], "no more than are needed");
        for bits in [vec![], vec![7], vec![0, 1, 63, 64, 65, 200]] {
            let set = of(&bits);
            assert_eq!(BitSet::from_bytes(&set.to_bytes()), set);
        }
        assert_eq!(BitSet::from_bytes(&[4, 0, 0]), of(&[2]));
    }

    #[test]
    fn iter_ones_is_ordered() {
        assert_eq!(of(&[3, 1, 64]).iter_ones().collect::<Vec<_>>(), [1, 3, 64]);
    }
}
