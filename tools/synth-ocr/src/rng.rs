//! A small, self-contained PRNG so that a stored seed reproduces the same
//! sample forever. Using `rand` would tie reproducibility to that crate's
//! distribution code, which changes between major versions.

/// SplitMix64 step; used to derive per-sample seeds and to seed xoshiro.
pub fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// FNV-1a, used to mix the bucket name into the sample seed.
pub fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

/// Seed for sample `index` of `bucket` under `master` seed.
pub fn sample_seed(master: u64, bucket: &str, index: u32) -> u64 {
    let mut s = master ^ fnv1a(bucket).rotate_left(17) ^ (u64::from(index) << 1);
    splitmix64(&mut s)
}

/// xoshiro256** generator.
#[derive(Clone, Debug)]
pub struct Rng {
    s: [u64; 4],
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        let mut st = seed;
        let s = [
            splitmix64(&mut st),
            splitmix64(&mut st),
            splitmix64(&mut st),
            splitmix64(&mut st),
        ];
        Rng { s }
    }

    pub fn next_u64(&mut self) -> u64 {
        let result = self.s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        result
    }

    /// Uniform in [0, 1).
    pub fn f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u64 << 24) as f32)
    }

    /// Uniform in [lo, hi).
    pub fn range_f32(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }

    /// Uniform integer in [lo, hi] (inclusive).
    pub fn range_i32(&mut self, lo: i32, hi: i32) -> i32 {
        assert!(hi >= lo);
        let span = (hi - lo) as u64 + 1;
        lo + (self.next_u64() % span) as i32
    }

    pub fn range_usize(&mut self, lo: usize, hi: usize) -> usize {
        assert!(hi >= lo);
        let span = (hi - lo) as u64 + 1;
        lo + (self.next_u64() % span) as usize
    }

    pub fn chance(&mut self, p: f32) -> bool {
        self.f32() < p
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.range_usize(0, items.len() - 1)]
    }

    /// Pick by weight.
    pub fn weighted<'a, T>(&mut self, items: &'a [(T, f32)]) -> &'a T {
        let total: f32 = items.iter().map(|(_, w)| *w).sum();
        let mut x = self.f32() * total;
        for (item, w) in items {
            if x < *w {
                return item;
            }
            x -= *w;
        }
        &items[items.len() - 1].0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..1000 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    #[test]
    fn seeds_differ_per_bucket_and_index() {
        let a = sample_seed(1, "ja-clean", 0);
        let b = sample_seed(1, "ja-clean", 1);
        let c = sample_seed(1, "en-clean", 0);
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_eq!(a, sample_seed(1, "ja-clean", 0));
    }

    #[test]
    fn ranges_hold() {
        let mut r = Rng::new(7);
        for _ in 0..10_000 {
            let v = r.range_i32(-3, 5);
            assert!((-3..=5).contains(&v));
            let f = r.range_f32(2.0, 3.0);
            assert!((2.0..3.0).contains(&f));
        }
    }
}
