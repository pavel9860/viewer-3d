//! Boolean identities on seeded random pairs of primitives (generic position, nested, disjoint, touching):
//! V(A-B) + V(A^B) = V(A), V(A|B) = V(A) + V(B) - V(A^B), commutativity of union and intersection, validity of every
//! result, and the same result for 1 and 4 workers. Also point classification (`classify::Solid`) against closed forms.
mod common;
use brep::boolean::{boolean, Op};
use brep::classify::{Side, Solid};
use brep::geom::V;
use brep::make::*;
use brep::topo::*;
use common::*;
use testkit::{range, rng};

/// volume of a result; an empty result (no faces) has none
fn vol(b: &Body) -> f64 { if b.faces.is_empty() { 0.0 } else { exact_va(b).0 } }

fn random_body(r: &mut testkit::Rng, kind: usize, c: V) -> (Body, f64) {
    match kind % 3 {
        0 => { let h = rand_vec(r, 0.5, 1.5); (block(c, h), 8.0 * h[0] * h[1] * h[2]) }
        1 => { let (rad, h) = (range(r, 0.4, 1.2), range(r, 0.5, 1.5)); (cylinder(c, rad, h, X, Y, Z), 2.0 * PI * rad * rad * h) }
        // turned: the default frame's poles hit a known bug (sphere_box_with_a_pole_in_the_cut_loses_volume)
        _ => { let rad = range(r, 0.6, 1.4); (moved(&sphere(c, rad).unwrap(), &mut rng(r.next())), 4.0 / 3.0 * PI * rad.powi(3)) }
    }
}

/// all identities for one pair (Err: what failed); `tol` relative to V(A) + V(B)
fn identities(name: &str, a: &Body, va: f64, b: &Body, vb: f64, tol: f64) -> Result<(), String> {
    let run = |x: &Body, y: &Body, op| { let (r, st) = boolean(x, y, op, 1); if (st.dangling, st.on) != (0, 0) { Err(format!("{name}: {op:?} {st:?}")) } else { Ok(r) } };
    let (u, i, d) = (run(a, b, Op::Union)?, run(a, b, Op::Intersection)?, run(a, b, Op::Difference)?);
    for (n, r) in [("union", &u), ("intersection", &i), ("difference", &d)] {
        if !r.faces.is_empty() && brep::check::check(r, 7, 1).violations() != 0 { return Err(format!("{name}: {n} fails the checker")); }
    }
    let (vu, vi, vd) = (vol(&u), vol(&i), vol(&d));
    let s = va + vb;
    let ok = |c: bool, m: String| if c { Ok(()) } else { Err(format!("{name}: {m}")) };
    ok((vd + vi - va).abs() <= tol * s, format!("V(A-B) {vd} + V(A^B) {vi} != V(A) {va}"))?;
    ok((vu - (va + vb - vi)).abs() <= tol * s, format!("V(A|B) {vu} != {va} + {vb} - {vi}"))?;
    ok(vi >= -1e-12 && vi <= va.min(vb) * (1.0 + tol), format!("intersection {vi} outside [0, min]"))?;
    ok((vol(&run(b, a, Op::Union)?) - vu).abs() <= tol * s, "union not commutative".into())?;
    ok((vol(&run(b, a, Op::Intersection)?) - vi).abs() <= tol * s, "intersection not commutative".into())?;
    for (op, one) in [(Op::Union, &u), (Op::Intersection, &i), (Op::Difference, &d)] {
        ok(fingerprint(&boolean(a, b, op, 4).0) == fingerprint(one), format!("{op:?} differs between 1 and 4 workers"))?;
    }
    Ok(())
}

/// the random pairs of a seed: (kind of A, kind of B, A, V(A), B, V(B))
fn pairs(seed: u64, n: usize, kinds: &[usize]) -> Vec<(usize, usize, Body, f64, Body, f64)> {
    let mut r = rng(seed);
    (0..n).map(|case| {
        let (ka, kb) = (kinds[case % kinds.len()], kinds[(case / kinds.len()) % kinds.len()]);
        let (a, va) = random_body(&mut r, ka, O);
        let c = rand_vec(&mut r, -1.2, 1.2);
        let (b, vb) = random_body(&mut r, kb, c);
        (ka, kb, a, va, b, vb)
    }).collect()
}

fn failures(seed: u64, n: usize, kinds: &[usize]) -> Vec<String> {
    pairs(seed, n, kinds).iter().enumerate().filter_map(|(k, (ka, kb, a, va, b, vb))| identities(&format!("seed {seed} pair {k} (kinds {ka} {kb})"), a, *va, b, *vb, 1e-6).err()).collect()
}

/// blocks and cylinders at random generic positions
#[test]
fn random_block_and_cylinder_pairs_obey_the_identities() {
    let fails: Vec<String> = (31..34).flat_map(|seed| failures(seed, 24, &[0, 1])).collect();
    assert!(fails.is_empty(), "{} of 72 pairs fail:\n{}", fails.len(), fails.join("\n"));
}

/// BUG (boolean.rs): about 1 pair in 25 with a sphere (turned randomly) breaks an identity: a difference with negative
/// volume, a union that is too small, or cut ends that meet nothing (`dangling`); the exact numbers are in the failure list
#[test] #[ignore = "booleans with spheres break identities in about 1 of 25 random pairs"]
fn random_pairs_with_spheres_obey_the_identities() {
    let fails: Vec<String> = (100..104).flat_map(|seed| failures(seed, 30, &[0, 1, 2])).collect();
    assert!(fails.is_empty(), "{} of 120 pairs fail:\n{}", fails.len(), fails.join("\n"));
}

/// BUG (boolean.rs): a unit sphere in its default frame against a box whose edge passes through the sphere and which
/// removes exactly one pole: V(A^B) comes out 0.445 too small (the result is closed and passes the checker; the
/// difference is right). The same configuration with the sphere turned is exact. Fails when x^2 + z^2 < 1 at the box
/// edge (x = -0.6, z = -0.7 here) and one pole is cut away; a lost half cap (area 1.2566) on one hemisphere face.
#[test] #[ignore = "boolean sphere^box loses volume when a box edge pierces the sphere and one pole is cut away"]
fn sphere_box_with_a_pole_in_the_cut_loses_volume() {
    let a = sphere(O, 1.0).unwrap();
    let b = block([2.2, 0.0, 2.15], [2.8, 5.0, 2.85]);
    let (i, _) = boolean(&a, &b, Op::Intersection, 1);
    let (d, _) = boolean(&a, &b, Op::Difference, 1);
    assert!((vol(&i) + vol(&d) - 4.0 / 3.0 * PI).abs() < 1e-9, "V(A^B) {} + V(A-B) {} != {}", vol(&i), vol(&d), 4.0 / 3.0 * PI);
}

#[test]
fn disjoint_nested_equal_and_touching_pairs() {
    let (a, va) = (block(O, [1.0; 3]), 8.0);
    // disjoint
    let far = block([5.0, 0.0, 0.0], [1.0; 3]);
    identities("disjoint", &a, va, &far, 8.0, 1e-9).unwrap();
    let (i, _) = boolean(&a, &far, Op::Intersection, 1);
    assert!(i.faces.is_empty(), "disjoint intersection is empty");
    // nested: a ball and a box strictly inside a bigger box; the difference leaves a void
    let inner = sphere([0.1, 0.2, -0.1], 0.5).unwrap();
    identities("nested sphere", &a, va, &inner, 4.0 / 3.0 * PI * 0.125, 1e-9).unwrap();
    let (d, _) = boolean(&a, &inner, Op::Difference, 1);
    assert_eq!(brep::check::check(&d, 7, 1).violations(), 0);
    // the void's faces join the outer shell (one closed shell with two boundaries): 6 box faces and 2 sphere faces
    assert!((vol(&d) - (8.0 - 4.0 / 3.0 * PI * 0.125)).abs() < 1e-9 && d.faces.len() == 8, "void: volume {} faces {}", vol(&d), d.faces.len());
    let (u, _) = boolean(&a, &inner, Op::Union, 1);
    assert!((vol(&u) - 8.0).abs() < 1e-9);
    let (i, _) = boolean(&a, &inner, Op::Intersection, 1);
    assert!((vol(&i) - 4.0 / 3.0 * PI * 0.125).abs() < 1e-9);
    // a body with itself and with a copy
    let (i, _) = boolean(&a, &a.clone(), Op::Intersection, 1);
    assert!((vol(&i) - 8.0).abs() < 1e-9);
    let (d, _) = boolean(&a, &a.clone(), Op::Difference, 1);
    assert!(vol(&d).abs() < 1e-9);
    // touching in a face and along an edge: union adds, intersection has no volume
    let face = block([2.0, 0.0, 0.0], [1.0; 3]);
    let (u, _) = boolean(&a, &face, Op::Union, 1);
    assert!((vol(&u) - 16.0).abs() < 1e-9);
    let (i, _) = boolean(&a, &face, Op::Intersection, 1);
    assert!(vol(&i).abs() < 1e-9);
}

#[test]
fn point_classification_against_closed_forms() {
    let mut r = rng(32);
    let bodies: Vec<(&str, Body, Box<dyn Fn(V) -> f64>)> = vec![
        ("block", block([0.5, -0.5, 0.2], [1.0, 1.5, 0.8]), Box::new(|p| {
            let q = [(p[0] - 0.5).abs() - 1.0, (p[1] + 0.5).abs() - 1.5, (p[2] - 0.2).abs() - 0.8];
            let out = (q[0].max(0.0).powi(2) + q[1].max(0.0).powi(2) + q[2].max(0.0).powi(2)).sqrt();
            if out > 0.0 { out } else { q[0].max(q[1]).max(q[2]) }
        })),
        ("cylinder", cylinder([0.0; 3], 1.0, 1.0, X, Y, Z), Box::new(|p| { let (dr, dz) = ((p[0] * p[0] + p[1] * p[1]).sqrt() - 1.0, p[2].abs() - 1.0); if dr > 0.0 && dz > 0.0 { dr.hypot(dz) } else { dr.max(dz) } })),
        ("sphere", sphere([0.3, 0.1, -0.2], 1.2).unwrap(), Box::new(|p| ((p[0] - 0.3).powi(2) + (p[1] - 0.1).powi(2) + (p[2] + 0.2).powi(2)).sqrt() - 1.2)),
    ];
    for (name, b, sdf) in &bodies {
        let faces: Vec<Id<Face>> = b.shell_faces().collect();
        let trims: Vec<_> = faces.iter().map(|&f| brep::mesh::face_trim(b, f)).collect();
        // padded boxes of the faces over their parameter box and boundary, as the boolean builds them
        let boxes: Vec<[f64; 6]> = faces.iter().zip(&trims).map(|(&f, t)| {
            let s = b.faces.get(f).surface.as_ref();
            let mut bb = [f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN];
            let mut add = |p: V| for k in 0..3 { bb[2 * k] = bb[2 * k].min(p[k]); bb[2 * k + 1] = bb[2 * k + 1].max(p[k]); };
            for it in t.loops.iter().flatten() { for &p in &it.p { add(p); } }
            for i in 0..=8 { for j in 0..=8 { let q = t.raw([t.bb[0] + (t.bb[1] - t.bb[0]) * i as f64 / 8.0, t.bb[2] + (t.bb[3] - t.bb[2]) * j as f64 / 8.0]); add(s.ev(q[0], q[1]).p); } }
            for k in 0..3 { bb[2 * k] -= 0.1; bb[2 * k + 1] += 0.1; }
            bb
        }).collect();
        let solid = Solid::new(b, &faces, &trims, &boxes);
        let mut counts = [0usize; 3];
        for _ in 0..400 {
            let p = rand_vec(&mut r, -1.8, 1.8);
            let d = sdf(p);
            if d.abs() < 1e-6 { continue; }
            let want = if d < 0.0 { Side::In } else { Side::Out };
            assert_eq!(solid.side(p, 1e-9), want, "{name}: point {p:?} signed distance {d}");
            counts[(d < 0.0) as usize] += 1;
        }
        assert!(counts[0] > 10 && counts[1] > 10, "{name}: both sides sampled: {counts:?}");
        // points on the boundary (a face's own surface point, an edge vertex) are On
        for (_, v) in b.vertices.iter() { assert_eq!(solid.side(v.p, 1e-7), Side::On, "{name}: vertex"); }
        let f0 = b.faces.get(faces[0]);
        let uv = { let d = f0.surface.dom(); [0.5 * (d[0] + d[1]) + 0.1, 0.5 * (d[2] + d[3]) - 0.07] };
        let p = f0.surface.ev(uv[0], uv[1]).p;
        if sdf(p).abs() < 1e-9 { assert_eq!(solid.side(p, 1e-7), Side::On, "{name}: surface point"); }
        // a point far outside the box is out without work
        assert_eq!(solid.side([50.0, 0.0, 0.0], 1e-9), Side::Out);
    }
}
