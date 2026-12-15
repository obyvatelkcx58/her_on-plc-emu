//! A small random number generator: jitter needs no more, and a seed makes a run repeatable.

/// xorshift64*: quick, and good enough to spread delays.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// A generator that starts somewhere else every time.
    pub fn new() -> Rng {
        use std::hash::{BuildHasher, Hasher};
        Rng::seeded(
            std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish(),
        )
    }

    /// A generator that draws the same numbers for the same seed.
    pub fn seeded(seed: u64) -> Rng {
        // A state of 0 would stay 0.
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// The next 64 bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number from 0 up to 1, 1 not included.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1_u64 << 53) as f64
    }
}

impl Default for Rng {
    fn default() -> Rng {
        Rng::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreads_and_repeats() {
        let mut a = Rng::seeded(7);
        let mut b = Rng::seeded(7);
        let drawn: Vec<f64> = (0..1000).map(|_| a.unit()).collect();
        assert!(drawn.iter().all(|x| (0.0..1.0).contains(x)));
        let mean = drawn.iter().sum::<f64>() / 1000.0;
        assert!((0.4..0.6).contains(&mean), "mean {mean}");
        assert!((0..1000).all(|at| b.unit() == drawn[at]));
        assert_ne!(Rng::seeded(0).next_u64(), 0);
    }
}
