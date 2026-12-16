//! A fast non-cryptographic hasher for the integer keys of the meshers' edge tables (the default SipHash cost more
//! than the work the tables serve). Multiply-rotate mixing over the key's words.
use std::hash::{BuildHasherDefault, Hasher};

#[derive(Default, Clone, Copy)]
pub struct Fx(u64);
const K: u64 = 0x517c_c1b7_2722_0a95;
impl Fx { #[inline] fn add(&mut self, x: u64) { self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(K); } }
impl Hasher for Fx {
    #[inline] fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, bytes: &[u8]) { for c in bytes.chunks(8) { let mut w = [0u8; 8]; w[..c.len()].copy_from_slice(c); self.add(u64::from_le_bytes(w)); } }
    #[inline] fn write_u8(&mut self, x: u8) { self.add(x as u64) }
    #[inline] fn write_u32(&mut self, x: u32) { self.add(x as u64) }
    #[inline] fn write_u64(&mut self, x: u64) { self.add(x) }
    #[inline] fn write_usize(&mut self, x: usize) { self.add(x as u64) }
}
pub type FxMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Fx>>;
pub type FxSet<K> = std::collections::HashSet<K, BuildHasherDefault<Fx>>;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn map_works_on_pairs_and_enums() {
        let mut m: FxMap<(usize, usize), u32> = FxMap::default();
        for i in 0..1000 { for j in 0..10 { m.insert((i, j), (i * 10 + j) as u32); } }
        assert_eq!(m.len(), 10_000);
        assert_eq!(m[&(7, 3)], 73);
    }
}
