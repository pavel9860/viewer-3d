//! Property tests (seeded, the kernel's own PRNG) of the geometry layer: B-spline bases and curves (derivatives
//! against differences, knot multiplicity, rational circles), surface evaluation and uv_of round trips including
//! poles and seams, rigid motions, exact volume and area integrals against closed forms.
mod common;
use brep::geom::*;
use brep::make::*;
use brep::nurbs::*;
use brep::topo::Body;
use common::*;
use testkit::{below, range, rng};

/// clamped knot vector for n+1 poles of degree p with the given interior multiplicities (None: random 1..=p)
fn knots(r: &mut testkit::Rng, n: usize, p: usize, mult: Option<usize>) -> Vec<f64> {
    let mut k = vec![0.0; p + 1];
    let mut t = 0.0;
    while k.len() < n + 1 {
        t += range(r, 0.3, 1.0);
        let m = mult.unwrap_or(1 + below(r, p)).min(n + 1 - k.len());
        k.extend(std::iter::repeat(t).take(m));
    }
    t += range(r, 0.3, 1.0);
    k.extend(std::iter::repeat(t).take(p + 1));
    k
}
fn rand_curve(r: &mut testkit::Rng, p: usize, n: usize, rational: bool, mult: Option<usize>) -> BspC {
    let k = knots(r, n, p, mult);
    assert_eq!(k.len(), n + p + 2);
    let cp = (0..=n).map(|_| { let w = if rational { range(r, 0.4, 2.5) } else { 1.0 }; let q = rand_vec(r, -2.0, 2.0); [q[0] * w, q[1] * w, q[2] * w, w] }).collect();
    BspC { p, k, cp }
}
fn near(a: V, b: V, tol: f64) -> bool { norm(sub(a, b)) <= tol * (1.0 + norm(a)) }

#[test]
fn basis_functions_partition_unity_and_differentiate() {
    let mut r = rng(11);
    for _ in 0..300 {
        let p = 1 + below(&mut r, 5);
        let n = p + below(&mut r, 6);
        let k = knots(&mut r, n, p, None);
        let (lo, hi) = (k[p], k[n + 1]);
        let u = range(&mut r, lo, hi);
        let i = span(n, p, u, &k);
        assert!(k[i] <= u && u <= k[i + 1] && i >= p && i <= n);
        let d = ders(i, u, p, &k);
        let (s0, s1, s2): (f64, f64, f64) = (0..=p).fold((0.0, 0.0, 0.0), |a, j| (a.0 + d[0][j], a.1 + d[1][j], a.2 + d[2][j]));
        assert!((s0 - 1.0).abs() < 1e-12 && s1.abs() < 1e-9 && s2.abs() < 1e-7, "p {p}: sums {s0} {s1} {s2}");
        assert!((0..=p).all(|j| d[0][j] >= -1e-15), "negative basis");
        let b = basis(i, u, p, &k);
        assert!((0..=p).all(|j| b[j] == d[0][j]));
        // derivatives against central differences within one span
        let h = 1e-6 * (k[i + 1] - k[i]);
        if u - h > k[i] && u + h < k[i + 1] {
            let (a, c) = (ders(i, u - h, p, &k), ders(i, u + h, p, &k));
            for j in 0..=p {
                assert!((((c[0][j] - a[0][j]) / (2.0 * h)) - d[1][j]).abs() < 1e-5 * (1.0 + d[1][j].abs()), "d1 p {p}");
                if p >= 2 { assert!((((c[1][j] - a[1][j]) / (2.0 * h)) - d[2][j]).abs() < 1e-3 * (1.0 + d[2][j].abs()), "d2 p {p}"); }
            }
        }
    }
}

#[test]
fn bspline_curve_derivatives_match_differences_rational_or_not() {
    let mut r = rng(12);
    for case in 0..200 {
        let p = 2 + below(&mut r, 4);
        let n = p + 2 + below(&mut r, 5);
        let c = rand_curve(&mut r, p, n, case % 2 == 0, None);
        let (lo, hi) = c.range();
        for _ in 0..8 {
            let t = range(&mut r, lo, hi);
            let (q, d1, d2) = c.ev(t);
            assert_eq!(q, c.point(t).map(|x| x), "point() equals ev().0 (case {case})");
            let h = 1e-5;
            // stay inside one span when comparing (differences across a knot see the lower continuity)
            let ks: Vec<f64> = c.k.iter().copied().filter(|&x| (x - t).abs() < 2.0 * h).collect();
            if !ks.is_empty() || t - h < lo || t + h > hi { continue; }
            let (a, b) = (c.ev(t - h), c.ev(t + h));
            assert!(near(mulv(sub(b.0, a.0), 0.5 / h), d1, 1e-6), "d1 case {case}");
            assert!(near(mulv(sub(b.1, a.1), 0.5 / h), d2, 1e-4), "d2 case {case}");
        }
        // t_of finds the parameter of a point on the curve (the sampled closest point is the point itself)
        let t = range(&mut r, lo, hi);
        let q = c.point(t);
        let e = norm(sub(c.point(t_of(&c, q)), q));
        assert!(e < 1e-8, "t_of case {case}: p {} knots {:?} t {t} found {} err {e:.2e}", c.p, c.k, t_of(&c, q));
    }
}

/// a knot of multiplicity m in a degree-p spline gives C^(p-m): derivatives up to p-m agree across it, and the
/// next one jumps (generic poles)
#[test]
fn knot_multiplicity_sets_the_continuity() {
    let mut r = rng(13);
    for p in 2..=5usize {
        for m in 1..=p {
            let n = p + m + 2;
            let mut k = vec![0.0; p + 1];
            k.extend(std::iter::repeat(1.0).take(m));
            while k.len() < n + 1 { k.push(2.0 + k.len() as f64 * 0.01); }
            let top = *k.last().unwrap() + 1.0;
            k.extend(std::iter::repeat(top).take(p + 1));
            let cp = (0..=n).map(|_| { let q = rand_vec(&mut r, -2.0, 2.0); [q[0], q[1], q[2], 1.0] }).collect();
            let c = BspC { p, k, cp };
            let e = 1e-9;
            let (l, rr) = (c.ev(1.0 - e), c.ev(1.0 + e));
            // order 0 and 1 of ev are the point and first derivative; the continuity order is p - m
            let cont = p - m;
            if cont >= 0 { assert!(near(l.0, rr.0, 1e-7), "p {p} m {m}: point jumps"); }
            if cont >= 1 { assert!(near(l.1, rr.1, 1e-6), "p {p} m {m}: first derivative jumps"); } else { assert!(norm(sub(l.1, rr.1)) > 1e-3, "p {p} m {m}: first derivative should jump"); }
            if cont >= 2 { assert!(near(l.2, rr.2, 1e-4), "p {p} m {m}: second derivative jumps"); } else if p >= 2 && cont == 1 { assert!(norm(sub(l.2, rr.2)) > 1e-3, "p {p} m {m}: second derivative should jump"); }
            assert_eq!(c.smooth(), p >= 2 && m < p, "smooth() p {p} m {m}");
        }
    }
}

#[test]
fn rational_quadratic_arcs_are_exact_circles() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    // full circle of radius 2 about (1, -1, 3), four quarter arcs
    let (c, s) = ([1.0, -1.0, 3.0], 2.0);
    let pts = [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [-1.0, 1.0], [-1.0, 0.0], [-1.0, -1.0], [0.0, -1.0], [1.0, -1.0], [1.0, 0.0]];
    let cp = pts.iter().enumerate().map(|(i, q)| { let w = if i % 2 == 1 { w } else { 1.0 }; [(c[0] + s * q[0]) * w, (c[1] + s * q[1]) * w, c[2] * w, w] }).collect();
    let k = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
    let circle = BspC { p: 2, k, cp };
    let mut r = rng(14);
    for _ in 0..200 {
        let (q, d1, _) = circle.ev(range(&mut r, 0.0, 4.0));
        assert!((norm(sub(q, c)) - s).abs() < 1e-13 && (q[2] - c[2]).abs() < 1e-13);
        assert!(dot(sub(q, c), d1).abs() < 1e-10 * norm(d1) * s, "tangent perpendicular to the radius");
    }
    // t_of on a rational circle
    let q = [c[0] + s * 0.6, c[1] + s * 0.8, c[2]];
    assert!(norm(sub(circle.point(t_of(&circle, q)), q)) < 1e-9);
}

/// derivative check of a surface by central differences at (u, v)
fn check_derivs(s: &dyn Surf, u: f64, v: f64, h: f64, tol: f64, what: &str) {
    let d = s.ev(u, v);
    let (a, b, c, e) = (s.ev(u - h, v), s.ev(u + h, v), s.ev(u, v - h), s.ev(u, v + h));
    let sc = 1.0 + norm(d.u) + norm(d.v);
    assert!(norm(sub(mulv(sub(b.p, a.p), 0.5 / h), d.u)) < tol * sc, "{what}: Su at ({u}, {v})");
    assert!(norm(sub(mulv(sub(e.p, c.p), 0.5 / h), d.v)) < tol * sc, "{what}: Sv at ({u}, {v})");
    assert!(norm(sub(mulv(sub(b.u, a.u), 0.5 / h), d.uu)) < 1e3 * tol * sc, "{what}: Suu at ({u}, {v})");
    assert!(norm(sub(mulv(sub(e.u, c.u), 0.5 / h), d.uv)) < 1e3 * tol * sc, "{what}: Suv at ({u}, {v})");
    assert!(norm(sub(mulv(sub(e.v, c.v), 0.5 / h), d.vv)) < 1e3 * tol * sc, "{what}: Svv at ({u}, {v})");
    let f = s.ev1(u, v);
    assert!(near(f.p, d.p, 1e-14) && near(f.u, d.u, 1e-12) && near(f.v, d.v, 1e-12), "{what}: ev1 differs from ev");
    assert!(near(s.point(u, v), d.p, 1e-14), "{what}: point() differs from ev().p");
}

fn rand_patch(r: &mut testkit::Rng, pu: usize, pv: usize, rational: bool) -> BspS {
    let (nu, nv) = (pu + 2 + below(r, 3), pv + 2 + below(r, 3));
    let (ku, kv) = (knots(r, nu, pu, None), knots(r, nv, pv, None));
    let cp = (0..=nu).map(|i| (0..=nv).map(|j| {
        let w = if rational { range(r, 0.5, 2.0) } else { 1.0 };
        [(i as f64 + range(r, -0.3, 0.3)) * w, (j as f64 + range(r, -0.3, 0.3)) * w, range(r, -1.0, 1.0) * w, w]
    }).collect()).collect();
    BspS { pu, pv, ku, kv, cp }
}

#[test]
fn nurbs_surface_derivatives_and_uv_of() {
    let mut r = rng(15);
    for case in 0..60 {
        let (pu, pv) = (2 + below(&mut r, 3), 2 + below(&mut r, 3));
        let s = rand_patch(&mut r, pu, pv, case % 2 == 1);
        let d = s.dom();
        for _ in 0..6 {
            let (u, v) = (range(&mut r, d[0], d[1]), range(&mut r, d[2], d[3]));
            // away from knot lines, where differences see one polynomial piece
            let on_knot = |t: f64, k: &[f64]| k.iter().any(|&x| (x - t).abs() < 1e-3);
            if on_knot(u, &s.ku) || on_knot(v, &s.kv) { continue; }
            check_derivs(&s, u, v, 1e-5, 2e-6, &format!("patch {case}"));
            let p = s.point(u, v);
            let uv = s.uv_of(p);
            assert!(norm(sub(s.point(uv[0], uv[1]), p)) < 1e-8, "uv_of round trip, patch {case}");
        }
    }
}

/// surfaces of the five elementary kinds, bare and moved by a random rigid motion
fn elementary(r: &mut testkit::Rng) -> Vec<(&'static str, Box<dyn Surf>)> {
    let (rr, big) = (range(r, 0.5, 3.0), range(r, 4.0, 6.0));
    let base: Vec<(&'static str, Box<dyn Surf>)> = vec![
        ("plane", Box::new(Plane { o: rand_vec(r, -1.0, 1.0), a: [1.0, 0.2, 0.0], b: [0.0, 1.0, 0.3], ext: 5.0 })),
        ("cylinder", Box::new(Cyl { r: rr, h: 4.0, x: X, y: Y, z: Z })),
        ("sphere", Box::new(Sphere { r: rr })),
        ("torus", Box::new(Torus { big, r: rr })),
        ("cone", Box::new(Cone { t: range(r, 0.2, 2.0), v0: 0.0, v1: 4.0 })),
    ];
    base.into_iter().map(|(n, s)| { let (rt, t) = (rand_rot(r), rand_vec(r, -3.0, 3.0)); (n, Box::new(Moved { s, r: rt, t }) as Box<dyn Surf>) }).collect()
}

#[test]
fn elementary_surfaces_derivatives_and_round_trips() {
    let mut r = rng(16);
    for _ in 0..40 {
        for (name, s) in elementary(&mut r) {
            let d = s.dom();
            for _ in 0..10 {
                let (u, v) = (range(&mut r, d[0] + 0.05, d[1] - 0.05), range(&mut r, d[2] + 0.05, d[3] - 0.05));
                check_derivs(s.as_ref(), u, v, 1e-5, 3e-6, name);
                let p = s.point(u, v);
                let uv = s.uv_of(p);
                assert!(norm(sub(s.point(uv[0], uv[1]), p)) < 1e-11 * (1.0 + norm(p)), "{name}: uv_of({u}, {v}) -> {uv:?}");
                // away from poles the parameters themselves come back (mod the period)
                let per = s.periods();
                let back = |a: f64, b: f64, pd: f64| { let e = (a - b).abs(); if pd > 0.0 { e.min((e - pd).abs()) } else { e } };
                assert!(back(uv[0], u, per[0]) < 1e-8 && back(uv[1], v, per[1]) < 1e-8, "{name}: parameters ({u}, {v}) came back as {uv:?}");
                if let Some(q) = s.implicit(p) { assert!(q < 1e-11 * (1.0 + norm(p)), "{name}: implicit {q} on the surface"); }
            }
        }
    }
}

/// seams (u = 0 and u = 2 pi are one point) and poles (u free at the end of v)
#[test]
fn seams_and_poles_map_back_to_their_points() {
    let mut r = rng(17);
    for (name, s) in elementary(&mut r) {
        let d = s.dom();
        if !s.per_u() { continue; }
        for v in [d[2] + 0.3 * (d[3] - d[2]), d[2] + 0.8 * (d[3] - d[2])] {
            let (p0, p1) = (s.point(d[0], v), s.point(d[1], v));
            assert!(near(p0, p1, 1e-12), "{name}: seam closes");
            let uv = s.uv_of(p0);
            assert!(norm(sub(s.point(uv[0], uv[1]), p0)) < 1e-11, "{name}: seam point");
            assert!(uv[0] >= d[0] - 1e-12 && uv[0] <= d[1] + 1e-12, "{name}: u in range at the seam: {}", uv[0]);
        }
        for (end, is_pole) in s.poles().into_iter().enumerate() {
            if !is_pole { continue; }
            let v = d[2 + end];
            for u in [0.0, 1.0, 4.0] {
                let p = s.point(u, v);
                assert!(near(p, s.point(0.5, v), 1e-12), "{name}: all u meet at the pole");
                let uv = s.uv_of(p);
                assert!((uv[1] - v).abs() < 1e-9, "{name}: pole v {} vs {v}", uv[1]);
                assert!(norm(sub(s.point(uv[0], uv[1]), p)) < 1e-11, "{name}: pole point");
            }
        }
    }
}

#[test]
fn rigid_motions_preserve_volume_area_and_compose() {
    let mut r = rng(18);
    for _ in 0..20 {
        let b = block(rand_vec(&mut r, -1.0, 1.0), rand_vec(&mut r, 0.5, 2.0));
        let (v0, a0) = exact_va(&b);
        let m = moved(&b, &mut r);
        let (v1, a1) = exact_va(&m);
        assert!((v1 - v0).abs() < 1e-11 * v0 && (a1 - a0).abs() < 1e-11 * a0, "volume {v0} -> {v1}, area {a0} -> {a1}");
        // rotation then the inverse rotation restores every vertex
        let (o, axis, ang) = (rand_vec(&mut r, -1.0, 1.0), rand_vec(&mut r, 0.3, 1.0), range(&mut r, -3.0, 3.0));
        let back = brep::xform::rotate(&brep::xform::rotate(&b, o, axis, ang).unwrap(), o, axis, -ang).unwrap();
        for (i, v) in b.vertices.iter() { assert!(near(v.p, back.vertices.get(i).p, 1e-12)); }
        // translation composes: t1 then t2 = t1 + t2; moved surfaces still contain their vertices
        let (t1, t2) = (rand_vec(&mut r, -2.0, 2.0), rand_vec(&mut r, -2.0, 2.0));
        let two = brep::xform::translate(&brep::xform::translate(&b, t1).unwrap(), t2).unwrap();
        for (i, v) in b.vertices.iter() { assert!(near(addv(v.p, addv(t1, t2)), two.vertices.get(i).p, 1e-13)); }
        assert_eq!(brep::check::check(&m, 5, 1).violations(), 0);
    }
}

#[test]
fn exact_integrals_equal_the_closed_forms_for_random_primitives_in_random_frames() {
    let mut r = rng(19);
    let tol = 1e-11;
    for _ in 0..12 {
        let c = rand_vec(&mut r, -2.0, 2.0);
        let (h, rad) = (rand_vec(&mut r, 0.3, 2.0), range(&mut r, 0.3, 2.0));
        let cases: Vec<(&str, Body, f64, f64)> = vec![
            ("block", block(c, h), 8.0 * h[0] * h[1] * h[2], 8.0 * (h[0] * h[1] + h[1] * h[2] + h[0] * h[2])),
            ("cylinder", cylinder(c, rad, h[0], X, Y, Z), 2.0 * PI * rad * rad * h[0], 2.0 * PI * rad * (rad + 2.0 * h[0])),
            ("sphere", sphere(c, rad).unwrap(), 4.0 / 3.0 * PI * rad.powi(3), 4.0 * PI * rad * rad),
            ("cone", cone(c, rad, 0.3 * rad, h[1], X, Y, Z).unwrap(), PI * h[1] / 3.0 * rad * rad * (1.0 + 0.3 + 0.09),
                PI * (1.3 * rad) * (h[1] * h[1] + 0.49 * rad * rad).sqrt() + PI * rad * rad * 1.09),
            ("pointed cone", cone(c, rad, 0.0, h[1], X, Y, Z).unwrap(), PI * h[1] * rad * rad / 3.0, PI * rad * (h[1] * h[1] + rad * rad).sqrt() + PI * rad * rad),
            ("torus", torus(c, rad + 1.0, rad * 0.7, X, Y, Z).unwrap(), 2.0 * PI * PI * (rad + 1.0) * (0.7 * rad).powi(2), 4.0 * PI * PI * (rad + 1.0) * 0.7 * rad),
        ];
        for (name, b, v, a) in cases {
            for (tag, body) in [("axis aligned", b.clone()), ("moved", moved(&b, &mut r))] {
                let (ev, ea) = exact_va(&body);
                assert!((ev - v).abs() <= tol * v && (ea - a).abs() <= tol * a, "{name} {tag}: volume {ev} vs {v} (rel {:.1e}), area {ea} vs {a} (rel {:.1e})", (ev - v).abs() / v, (ea - a).abs() / a);
            }
        }
    }
}
