//! A hasher for the tables keyed by an engine pointer (`instance_stream`), faster than the
//! standard SipHash. The keys are addresses the game allocates, not input an attacker
//! chooses, so a multiply is sufficient. The high half of the product is folded into the low
//! half, so that the bucket index (low bits) and the control byte (high bits) both mix every
//! bit of an aligned pointer.

use core::hash::{BuildHasherDefault, Hasher};

#[derive(Default, Clone, Copy)]
pub struct PtrHasher(u64);

impl Hasher for PtrHasher {
    fn finish(&self) -> u64 {
        let h = self.0.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^ (h >> 29)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(8) ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }

    fn write_u32(&mut self, value: u32) {
        self.0 = (self.0.rotate_left(32) ^ value as u64).wrapping_mul(0x100_0000_01b3);
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(32) ^ value).wrapping_mul(0x100_0000_01b3);
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
}

pub type PtrBuild = BuildHasherDefault<PtrHasher>;
pub type HashMap<K, V> = std::collections::HashMap<K, V, PtrBuild>;
pub type HashSet<K> = std::collections::HashSet<K, PtrBuild>;

#[cfg(test)]
mod tests {
    use super::*;
    use core::hash::BuildHasher;

    /// The bits that hashbrown reads of a 32-bit build: the bucket comes from the low half
    /// (h1) and the control byte from its top 7 bits (h2, `(h as u32) >> 25`). A test of the
    /// top 7 bits of the whole 64-bit hash would pass on a hasher that leaves the half this
    /// plugin's tables are indexed by unmixed.
    #[test]
    fn aligned_pointers_spread_over_the_bits_a_32_bit_table_reads() {
        let build = PtrBuild::default();
        let mut low = std::collections::HashSet::new();
        let mut control = std::collections::HashSet::new();
        for i in 0..256usize {
            let h = build.hash_one(0x1000_0000usize + i * 16);
            low.insert(h & 0xFF);
            control.insert((h as u32) >> 25);
        }
        assert!(low.len() > 150, "low bits: {} of 256", low.len());
        assert!(control.len() > 100, "the control byte: {} of 128", control.len());
    }

    #[test]
    fn a_map_works() {
        let mut map: HashMap<usize, u32> = HashMap::default();
        for i in 0..1000usize {
            map.insert(i * 4, i as u32);
        }
        assert!((0..1000usize).all(|i| map.get(&(i * 4)) == Some(&(i as u32))));
    }
}
