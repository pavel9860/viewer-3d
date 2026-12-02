//! The speed helper itself: stable under load, fails a 3x slower operation, skips only when overloaded.
use std::sync::atomic::{AtomicBool, Ordering};
use testkit::speed::*;

/// an operation of the kernel's kind (trigonometry, allocation, sorting) but not the calibration's own mix
fn work(n: usize) {
    let mut s = 0.0;
    for k in 0..n {
        let v: Vec<f64> = (0..4_000).map(|i| ((i * 7 + k) as f64).cos() * (i as f64 + 1.0).ln()).collect();
        let mut w = v.clone();
        w.sort_by(|a, b| a.total_cmp(b));
        s += w[w.len() / 2] + v.iter().sum::<f64>();
    }
    std::hint::black_box(s);
}
fn quiet() -> Config { Config { skip_load: None, ..Default::default() } }

/// 8 busy threads for the duration of the closure (a `stress -c 8` load)
fn under_load<T>(f: impl FnOnce() -> T) -> T {
    let stop = AtomicBool::new(false);
    let n = 8;
    std::thread::scope(|s| {
        for _ in 0..n { s.spawn(|| { let mut x = 0u64; while !stop.load(Ordering::Relaxed) { for i in 0..10_000u64 { x = x.wrapping_mul(6364136223846793005).wrapping_add(i); } std::hint::black_box(x); } }); }
        let r = f();
        stop.store(true, Ordering::Relaxed);
        r
    })
}

#[test]
fn passes_under_load_and_fails_three_times_slower() {
    let base = (0..3).map(|_| ratio(|| work(8), 9)).fold(f64::MAX, f64::min);
    eprintln!("base ratio {base:.3}, budget {:.3}", base * MARGIN);
    // the same operation while the machine is saturated: the ratio holds
    let loaded = under_load(|| check_with(quiet(), base, || work(8)));
    assert!(matches!(loaded, Outcome::Pass { .. }), "under load: {loaded:?} (base {base})");
    // an operation three times slower fails, quiet or loaded
    assert!(matches!(check_with(quiet(), base, || work(24)), Outcome::Fail { .. }));
    let slow = under_load(|| check_with(quiet(), base, || work(24)));
    eprintln!("under load: {loaded:?}; 3x slower under load: {slow:?}");
    assert!(matches!(slow, Outcome::Fail { .. }), "3x slower under load: {slow:?}");
    // 1.5x slower is inside the margin
    assert!(matches!(check_with(quiet(), base, || work(12)), Outcome::Pass { .. }));
}

#[test]
fn skip_only_when_overloaded() {
    assert_eq!(overloaded(Some((3.0, 12)), Some(1.5)), None);
    assert!(overloaded(Some((24.0, 12)), Some(1.5)).unwrap().contains("24.00"));
    assert_eq!(overloaded(None, Some(1.5)), None);
    assert_eq!(overloaded(Some((100.0, 1)), None), None);
    // over budget with the load check on and an impossible limit: Skip with the reason, not Fail
    let cfg = Config { skip_load: Some(0.0), reps: 3, attempts: 2 };
    if load().is_some() { assert!(matches!(check_with(cfg, 1e-9, || work(1)), Outcome::Skip(_))); }
}

#[test]
fn cpu_clock_ignores_waiting() {
    let t = thread_cpu();
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(thread_cpu() - t < 0.01);
    assert!(ratio(|| work(2), 3) > 0.0);
}
