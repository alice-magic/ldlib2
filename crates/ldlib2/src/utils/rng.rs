//! The library's random source — `LDLib2.RANDOM` in Java.
//!
//! A SplitMix64 rather than `rand::rngs::StdRng`: the Java original seeds `new Random()` from the
//! clock, so nothing downstream depends on a particular sequence, and a self-contained generator
//! keeps the crate dependency-free *and* makes every test that draws a colour reproducible.

/// SplitMix64 — 64 bits of state, one multiply and three xors per draw.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Default for Rng {
    fn default() -> Self {
        Self::from_seed(0x9E37_79B9_7F4A_7C15)
    }
}

impl Rng {
    pub fn from_seed(seed: u64) -> Self {
        Self { state: seed }
    }

    /// The next 64 bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// An integer in `0..=bound_exclusive`, free of the modulo bias `next_u64() % n` would carry.
    pub fn next_usize_below(&mut self, bound: usize) -> usize {
        debug_assert!(bound > 0);
        let threshold = usize::MAX - (usize::MAX % bound);
        loop {
            let value = self.next_u64() as usize;
            if value < threshold {
                return value % bound;
            }
        }
    }

    /// `java.util.Random.nextInt(bound)` — the inclusive-of-zero, exclusive-of-bound draw.
    pub fn next_i32_below(&mut self, bound: i32) -> i32 {
        if bound <= 0 {
            return 0;
        }
        self.next_usize_below(bound as usize) as i32
    }

    /// A float in `0..1`, the way `nextGaussian`'s callers expect one.
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / ((1u64 << 24) as f32)
    }

    /// `java.util.Random.nextGaussian` — Box-Muller, discarding the second variate as Java does.
    pub fn next_gaussian(&mut self) -> f32 {
        let u1 = self.next_f32().max(f32::EPSILON);
        let u2 = self.next_f32();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seeded_generator_repeats() {
        let mut first = Rng::from_seed(12345);
        let a: Vec<u64> = (0..8).map(|_| first.next_u64()).collect();
        let mut second = Rng::from_seed(12345);
        let b: Vec<u64> = (0..8).map(|_| second.next_u64()).collect();
        assert_eq!(a, b);
    }

    #[test]
    fn bounded_draws_stay_in_range() {
        let mut rng = Rng::from_seed(7);
        for _ in 0..1000 {
            let value = rng.next_i32_below(5);
            assert!((0..5).contains(&value));
        }
        assert_eq!(rng.next_i32_below(0), 0);
    }

    #[test]
    fn floats_stay_under_one() {
        let mut rng = Rng::from_seed(99);
        for _ in 0..1000 {
            let value = rng.next_f32();
            assert!((0.0..1.0).contains(&value));
        }
    }
}