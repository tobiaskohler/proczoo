//! xorshift32: a tiny PRNG that is trivially identical in Rust and TypeScript.

/// 32-bit xorshift generator (Marsaglia). Never returns 0 from a non-zero seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rng(u32);

impl Rng {
    /// Seeds the generator; a zero seed is replaced, as xorshift cannot leave 0.
    pub fn new(seed: u32) -> Self {
        Rng(if seed == 0 { 0x9E37_79B9 } else { seed })
    }

    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    /// Uniform-ish integer in `lo..=hi` (modulo bias is irrelevant here).
    pub fn range(&mut self, lo: u32, hi: u32) -> u32 {
        if hi <= lo {
            lo
        } else {
            lo + self.next_u32() % (hi - lo + 1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fixture shared with the TypeScript implementation.
    #[test]
    fn reference_sequence() {
        let mut r = Rng::new(1);
        let seq: Vec<u32> = (0..4).map(|_| r.next_u32()).collect();
        assert_eq!(seq, [270_369, 67_634_689, 2_647_435_461, 307_599_695]);
    }
}
