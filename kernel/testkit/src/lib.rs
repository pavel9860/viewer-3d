//! Test support shared by the kernel crates (dev-dependency only, std plus the kernel's own `kcore`).
pub mod speed;

pub use kcore::Rng;

/// the seeded generator every property test uses, so a failure reproduces from the printed seed
pub fn rng(seed: u64) -> Rng { Rng(seed ^ 0xD1B5_4A32_D192_ED03) }

/// uniform in [lo, hi)
pub fn range(r: &mut Rng, lo: f64, hi: f64) -> f64 { lo + (r.f() * 0.5 + 0.5) * (hi - lo) }

/// uniform integer in [0, n)
pub fn below(r: &mut Rng, n: usize) -> usize { (r.next() % n.max(1) as u64) as usize }
