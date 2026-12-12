//! Test support shared by the kernel crates (dev-dependency only, std plus the kernel's own `kcore`).
pub mod speed;

pub use kcore::Rng;

/// the seeded generator every property test uses, so a failure reproduces from the printed seed
pub fn rng(seed: u64) -> Rng { Rng(seed ^ 0xD1B5_4A32_D192_ED03) }

/// uniform in [lo, hi)
pub fn range(r: &mut Rng, lo: f64, hi: f64) -> f64 { lo + (r.f() * 0.5 + 0.5) * (hi - lo) }

/// uniform integer in [0, n)
pub fn below(r: &mut Rng, n: usize) -> usize { (r.next() % n.max(1) as u64) as usize }

/// Paths of the real STEP files a test may read: the last tab-separated column of each line of the list named by
/// `BREP_STEP_LIST`, else of `kernel/data/catia_steps.tsv` (a local, git-ignored list). Empty when there is none:
/// tests that need real files then skip.
pub fn step_files() -> Vec<String> {
    let path = std::env::var("BREP_STEP_LIST").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../data/catia_steps.tsv").to_string());
    let Ok(list) = std::fs::read_to_string(path) else { return vec![] };
    list.lines().filter(|l| !l.is_empty()).filter_map(|l| l.rsplit('\t').next()).map(String::from).filter(|p| std::path::Path::new(p).exists()).collect()
}
