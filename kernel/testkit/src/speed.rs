//! Load-aware speed budgets.
//!
//! A budget is a ratio: CPU time of the measured operation over CPU time of a fixed calibration workload that is
//! run next to it (interleaved, same thread, same cache and clock state). Both are thread CPU times (waiting for a
//! busy machine is not counted) and each is the minimum over repetitions, so a loaded machine slows the two alike
//! and the ratio stays. A run whose ratio is over the budget is repeated while the machine looks busy; when it
//! stays over, it fails if the load average is normal and is reported as SKIP if the machine is overloaded.
//!
//! Budget = `base` (the ratio measured on a quiet machine, written next to the test) times `MARGIN`.

/// the one margin over the measured ratio; large enough for the noise of a min-of-N ratio, below 3 so that an
/// operation made three times slower fails (checked in tests/speed.rs)
pub const MARGIN: f64 = 2.0;

#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// repetitions per attempt (each: calibration, operation, calibration)
    pub reps: usize,
    /// attempts before giving up; each adds `reps` more repetitions to the minima
    pub attempts: usize,
    /// load average (1 min) per core above which an over-budget result is a SKIP; `None` never skips
    pub skip_load: Option<f64>,
}
impl Default for Config { fn default() -> Self { Config { reps: 5, attempts: 4, skip_load: Some(1.5) } } }

#[derive(Debug, PartialEq)]
pub enum Outcome { Pass { ratio: f64 }, Fail { ratio: f64 }, Skip(String) }

/// CPU time of the calling thread in seconds (nanosecond clock on Linux; wall clock elsewhere)
#[cfg(target_os = "linux")]
pub fn thread_cpu() -> f64 {
    #[repr(C)] struct Ts { sec: i64, nsec: i64 }
    unsafe extern "C" { fn clock_gettime(clk: i32, ts: *mut Ts) -> i32; }
    const CLOCK_THREAD_CPUTIME_ID: i32 = 3;
    let mut t = Ts { sec: 0, nsec: 0 };
    // SAFETY: plain libc call writing one timespec
    assert_eq!(unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut t) }, 0);
    t.sec as f64 + t.nsec as f64 * 1e-9
}
#[cfg(not(target_os = "linux"))]
pub fn thread_cpu() -> f64 { static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new(); T0.get_or_init(Instant::now).elapsed().as_secs_f64() }

/// 1-minute load average and the number of cores, when the platform tells
pub fn load() -> Option<(f64, usize)> {
    let s = std::fs::read_to_string("/proc/loadavg").ok()?;
    Some((s.split_whitespace().next()?.parse().ok()?, std::thread::available_parallelism().ok()?.get()))
}

/// the fixed calibration workload (~2 ms): float math, allocation and scattered memory access, the mix the kernel's
/// operations are made of; its result is returned so it cannot be optimised away
pub fn calibration() -> u64 {
    let mut x = 0.5f64;
    let mut acc = 0.0;
    for i in 0..200_000 { x = (x * 1.000_001 + 0.37).sqrt() + (i as f64).sin() * 1e-3; acc += x; }
    let mut v: Vec<u32> = (0..60_000u32).map(|i| i.wrapping_mul(2_654_435_761)).collect();
    v.sort_unstable();
    let mut h = 0u64;
    for i in 0..60_000usize { h = h.wrapping_mul(31).wrapping_add(v[(i * 7919) % v.len()] as u64); }
    std::hint::black_box(acc.to_bits() ^ h)
}

fn cpu_of(f: impl FnOnce()) -> f64 { let t = thread_cpu(); f(); thread_cpu() - t }

/// minima of (operation, calibration) CPU seconds over `reps` interleaved repetitions
fn minima(op: &mut dyn FnMut(), reps: usize, best: &mut (f64, f64)) {
    for _ in 0..reps {
        let c0 = cpu_of(|| { std::hint::black_box(calibration()); });
        let o = cpu_of(&mut *op);
        let c1 = cpu_of(|| { std::hint::black_box(calibration()); });
        best.0 = best.0.min(o);
        best.1 = best.1.min(c0).min(c1);
    }
}

/// ratio of the operation to the calibration, min over `reps` repetitions
pub fn ratio(mut op: impl FnMut(), reps: usize) -> f64 {
    op(); // warm up caches, lazy statics
    let mut best = (f64::MAX, f64::MAX);
    minima(&mut op, reps, &mut best);
    best.0 / best.1
}

/// the skip decision: a result over budget on a machine whose load per core exceeds `limit`
pub fn overloaded(load: Option<(f64, usize)>, limit: Option<f64>) -> Option<String> {
    let ((l, n), lim) = (load?, limit?);
    (l / n as f64 > lim).then(|| format!("load average {l:.2} on {n} cores exceeds {lim} per core"))
}

/// measures `op` against the budget `base * MARGIN`
pub fn check_with(cfg: Config, base: f64, mut op: impl FnMut()) -> Outcome {
    op();
    let mut best = (f64::MAX, f64::MAX);
    let mut r = f64::MAX;
    for _ in 0..cfg.attempts.max(1) {
        minima(&mut op, cfg.reps, &mut best);
        r = best.0 / best.1;
        if r <= base * MARGIN { return Outcome::Pass { ratio: r }; }
        // over budget: more repetitions (the minima only fall) while the machine may be busy
    }
    match overloaded(load(), cfg.skip_load) { Some(why) => Outcome::Skip(why), None => Outcome::Fail { ratio: r } }
}

/// asserts the budget `base * MARGIN` for `op`; prints the ratio (set SPEED_REPORT=1 to see it for passes too) and
/// the reason when skipped; SPEED_BASE=1 only measures and prints the ratio to take as `base`; SPEED_FAULT=k makes the
/// operation k times slower
pub fn assert_speed(name: &str, base: f64, mut op: impl FnMut()) {
    // SPEED_FAULT=k runs the operation k times per measurement: the budget must then fail (proves it bites)
    let k: usize = std::env::var("SPEED_FAULT").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let op = move || for _ in 0..k { op(); };
    if std::env::var_os("SPEED_BASE").is_some() { eprintln!("speed {name}: ratio {:.3}", ratio(op, 9)); return; }
    match check_with(Config::default(), base, op) {
        Outcome::Pass { ratio } => if std::env::var_os("SPEED_REPORT").is_some() { eprintln!("speed {name}: ratio {ratio:.3} (budget {:.3})", base * MARGIN) },
        Outcome::Skip(why) => eprintln!("SKIP speed {name}: over budget while {why}"),
        Outcome::Fail { ratio } => panic!("speed {name}: ratio {ratio:.3} over budget {:.3} (base {base} x margin {MARGIN}) with a normal load average", base * MARGIN),
    }
}
