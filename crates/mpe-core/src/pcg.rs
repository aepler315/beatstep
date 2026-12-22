//! PCG32 XSH-RR 64/32 (O'Neill 2014), seeded exactly like `pcg32_srandom_r` (spec 04 sec 4).

const MULT: u64 = 6_364_136_223_846_793_005;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pcg32 {
    state: u64,
    inc: u64,
}

impl Pcg32 {
    pub fn new(initstate: u64, initseq: u64) -> Self {
        let mut r = Pcg32 {
            state: 0,
            inc: (initseq << 1) | 1,
        };
        r.next_u32();
        r.state = r.state.wrapping_add(initstate);
        r.next_u32();
        r
    }

    /// Seed from a `derive_seed` pair.
    pub fn from_seed(seed: (u64, u64)) -> Self {
        Self::new(seed.0, seed.1)
    }

    pub fn next_u32(&mut self) -> u32 {
        let old = self.state;
        self.state = old.wrapping_mul(MULT).wrapping_add(self.inc);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }

    /// Uniform integer in `[0, bound)`, `bound >= 1`. Rejection with threshold `(2^32 − bound) mod bound`.
    pub fn below(&mut self, bound: u32) -> u32 {
        assert!(bound >= 1, "below: bound must be >= 1");
        let threshold = bound.wrapping_neg() % bound;
        loop {
            let r = self.next_u32();
            if r >= threshold {
                return r % bound;
            }
        }
    }

    /// Index chosen with probability `w_i / Σw`. Panics if the weights sum to zero or exceed `u32::MAX`.
    pub fn weighted(&mut self, weights: &[u32]) -> usize {
        let total: u64 = weights.iter().map(|&w| w as u64).sum();
        assert!(
            total >= 1 && total <= u32::MAX as u64,
            "weighted: sum must be in 1..=u32::MAX"
        );
        let r = self.below(total as u32) as u64;
        let mut acc = 0u64;
        for (i, &w) in weights.iter().enumerate() {
            acc += w as u64;
            if r < acc {
                return i;
            }
        }
        unreachable!()
    }

    /// Fisher–Yates from the end, in place.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below((i + 1) as u32) as usize;
            items.swap(i, j);
        }
    }

    /// Uniform integer in the inclusive range `[lo, hi]`.
    pub fn range_i64(&mut self, lo: i64, hi: i64) -> i64 {
        assert!(lo <= hi);
        let span = (hi - lo) as u64 + 1;
        assert!(span <= u32::MAX as u64, "range too wide for below()");
        lo + self.below(span as u32) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn det01_first_six() {
        let mut r = Pcg32::new(42, 54);
        let got: Vec<u32> = (0..6).map(|_| r.next_u32()).collect();
        assert_eq!(
            got,
            [2707161783, 2068313097, 3122475824, 2211639955, 3215226955, 3421331566]
        );
    }
}
