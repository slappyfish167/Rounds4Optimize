//! Cheap streaming checksum for sim state (desync detection, replay tests).

/// FNV-1a style 64-bit hasher over raw bits. Floats are hashed by bit
/// pattern, so any divergence (even in the last ULP) changes the result.
#[derive(Clone, Copy, Debug)]
pub struct Checksum(u64);

impl Default for Checksum {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Checksum {
    const PRIME: u64 = 0x0000_0100_0000_01B3;

    #[inline]
    pub fn u32(&mut self, v: u32) {
        // Mix 4 bytes at a time: much faster than byte-wise FNV, still good enough.
        self.0 = (self.0 ^ v as u64).wrapping_mul(Self::PRIME);
        self.0 ^= self.0 >> 29;
    }

    #[inline]
    pub fn u64(&mut self, v: u64) {
        self.u32(v as u32);
        self.u32((v >> 32) as u32);
    }

    #[inline]
    pub fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }

    pub fn f32s(&mut self, vs: &[f32]) {
        for &v in vs {
            self.f32(v);
        }
    }

    pub fn u32s(&mut self, vs: &[u32]) {
        for &v in vs {
            self.u32(v);
        }
    }

    pub fn finish(self) -> u64 {
        self.0
    }
}
