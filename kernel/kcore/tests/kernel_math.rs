//! kcore's own math and hashing: accuracy against the platform's functions, bit-exact repeatability, the work
//! functions that native and wasm builds must agree on.
use kcore::*;
use testkit::rng;

fn ulps(a: f64, b: f64) -> f64 { if a == b { 0.0 } else { (a - b).abs() / (b.abs().max(f64::MIN_POSITIVE) * f64::EPSILON) } }

#[test]
fn own_sqrt_is_within_an_ulp_of_the_hardware_root() {
    let mut r = rng(61);
    for _ in 0..20_000 {
        let x = (r.f() * 0.5 + 0.5) * 10f64.powi((r.next() % 30) as i32 - 15);
        assert!(ulps(own_sqrt(x), x.sqrt()) <= 1.0, "sqrt({x}): {} vs {}", own_sqrt(x), x.sqrt());
    }
    assert_eq!((own_sqrt(0.0), own_sqrt(-1.0), own_sqrt(f64::NAN)), (0.0, 0.0, 0.0));
    for k in 0..50 { let x = (k * k) as f64; assert_eq!(own_sqrt(x), (k as f64), "exact squares"); }
}

#[test]
fn own_sin_is_close_to_the_platform_sine() {
    let mut r = rng(62);
    let mut worst: f64 = 0.0;
    for _ in 0..50_000 { let x = r.f() * 1e4; worst = worst.max((own_sin(x) - x.sin()).abs()); }
    assert!(worst < 5e-16 * 4.0, "worst absolute difference {worst:e}");
    for k in -40..=40 { let x = k as f64 * std::f64::consts::FRAC_PI_2; assert!((own_sin(x) - x.sin()).abs() < 1e-14, "multiples of pi/2 at {k}"); }
    assert_eq!(own_sin(0.0), 0.0);
    assert!((own_sin(1e-8) - 1e-8).abs() < 1e-23);
}

#[test]
fn generator_is_uniform_and_reproducible() {
    let (mut a, mut b) = (Rng(5), Rng(5));
    let xs: Vec<f64> = (0..20_000).map(|_| a.f()).collect();
    assert!(xs.iter().zip((0..20_000).map(|_| b.f())).all(|(x, y)| *x == y));
    assert!(xs.iter().all(|&x| (-1.0..1.0).contains(&x)));
    let mean = xs.iter().sum::<f64>() / xs.len() as f64;
    assert!(mean.abs() < 0.03, "mean {mean}");
    let mut bins = [0usize; 10];
    for &x in &xs { bins[((x + 1.0) * 5.0) as usize] += 1; }
    assert!(bins.iter().all(|&c| (1700..2300).contains(&c)), "{bins:?}");
    assert_ne!(Rng(1).next(), Rng(2).next());
}

#[test]
fn hashes_see_every_byte_and_the_length() {
    let mut r = rng(63);
    let data: Vec<u8> = (0..1000).map(|_| r.next() as u8).collect();
    let h = hash_bytes(&data);
    assert_eq!(h, hash_bytes(&data.clone()));
    for n in [0usize, 1, 31, 32, 33, 64, 999] {
        // flipping any one byte, or dropping the last, changes the hash
        let mut d = data[..n.max(1)].to_vec();
        let base = hash_bytes(&d);
        let k = d.len() - 1;
        d[k] ^= 1;
        assert_ne!(hash_bytes(&d), base, "flip in {n}");
        assert_ne!(hash_bytes(&data[..n]), hash_bytes(&data[..n + 1]), "length {n}");
    }
    let mut z = vec![0u8; 100];
    let h0 = hash_bytes(&z);
    z.push(0);
    assert_ne!(h0, hash_bytes(&z), "trailing zero changes the hash");
    assert_ne!(hash_f64(&[0.0]), hash_f64(&[-0.0]), "bit patterns, not values");
    assert_ne!(hash_f64(&[1.0, 2.0]), hash_f64(&[2.0, 1.0]));
}

#[test]
fn work_functions_are_repeatable_and_independent_of_scratch_contents() {
    assert_eq!(patch_work(7, 40), patch_work(7, 40));
    assert_ne!(patch_work(7, 40), patch_work(8, 40));
    assert_eq!(orient_hash(3, 5000), orient_hash(3, 5000));
    assert_eq!(sin_hash(3, 5000), sin_hash(3, 5000));
    let mut x = vec![0.0; 1000];
    let mut y = vec![0.0; 1000];
    fill(&mut x, 9);
    fill(&mut y, 9);
    assert_eq!(x, y);
    assert_eq!(hash_f64(&[sum_seq(&x)]), hash_f64(&[sum_seq(&y)]));
    // a unit cube as 12 unindexed triangles
    let c = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]];
    let f: [[usize; 4]; 6] = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [0, 4, 7, 3]];
    let pos: Vec<f32> = f.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).flatten().flat_map(|i| c[i]).collect();
    let mut s1 = vec![0u64; mesh_scratch_len(pos.len() / 3)];
    let h = mesh_work(&pos, &mut s1);
    let mut s2 = vec![0xdead_beef_u64; mesh_scratch_len(pos.len() / 3)];
    assert_eq!(mesh_work(&pos, &mut s2), h, "scratch contents must not matter");
    assert_eq!(mesh_work(&pos, &mut s1), h, "reuse of the scratch");
    // a moved vertex changes the hash
    let mut p2 = pos.clone();
    p2[0] += 0.25;
    assert_ne!(mesh_work(&p2, &mut s1), h);
}
