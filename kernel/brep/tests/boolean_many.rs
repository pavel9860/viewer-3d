//! Booleans with exact cut edges and the multi-tool API: closed-form volumes, checker, closed mesh, and the same
//! body at 1 and 4 workers. Small sizes keep the volume integration fast.
mod make_util;
use brep::boolean::{boolean, boolean_many, Op, Stats};
use brep::make::{block, cylinder, sphere, torus};
use brep::topo::*;
use make_util::*;

const O: [f64; 3] = [0.0; 3];

/// everything about a result that decides equality of two runs
fn fingerprint(b: &Body) -> Vec<u64> {
    let mut h = vec![b.faces.len() as u64, b.edges.len() as u64, b.vertices.len() as u64];
    for (_, v) in b.vertices.iter() { h.extend(v.p.iter().map(|x| x.to_bits())); }
    for (_, e) in b.edges.iter() { h.extend([e.v[0].0 as u64, e.v[1].0 as u64, e.t[0].to_bits(), e.t[1].to_bits()]); }
    for (_, f) in b.faces.iter() { h.extend([f.sense as u64, f.origin.src as u64]); }
    h
}
/// checker, closed mesh, volume against the closed form (relative `tol`); the same body with 4 workers
fn check(name: &str, run: &dyn Fn(usize) -> (Body, Stats), want: f64, tol: f64) {
    let (b, st) = run(1);
    let faces: Vec<Id<Face>> = b.shell_faces().collect();
    let rep = brep::check::check(&b, 9, 1);
    let (v, lost) = brep::mesh::volume(&b, &faces);
    let (m, ts) = brep::tess::tessellate(&b, &faces, &brep::tess::Opts { chord: 1e-2, ..Default::default() }, 1);
    eprintln!("{name}: {} faces, violations {}, volume {v:.9} vs {want:.9} (rel {:.1e}), lost {lost}, open {:?}, {st:?}", faces.len(), rep.violations(), (v - want).abs() / want, brep::tess::open_edges(&m));
    assert_eq!(rep.violations(), 0, "{name}: checker {rep:?}");
    assert_eq!((lost, brep::tess::open_edges(&m), ts.empty), (0, (0, 0), 0), "{name}: mesh");
    assert_eq!((st.dangling, st.on), (0, 0), "{name}: {st:?}");
    assert!((v - want).abs() <= tol * want, "{name}: volume {v} vs {want}");
    assert_eq!(fingerprint(&b), fingerprint(&run(4).0), "{name}: result differs between 1 and 4 workers");
}
fn cyl(c: [f64; 3], r: f64, h: f64) -> Body { cylinder(c, r, h, X, Y, Z) }

#[test] fn box_minus_cylinder() { check("box - cyl", &|w| boolean(&block(O, [1.0; 3]), &cyl(O, 0.4, 1.5), Op::Difference, w), 8.0 - PI * 0.16 * 2.0, 1e-5) }
#[test] fn tee_union() {
    let (a, b) = (cylinder(O, 0.5, 2.0, Y, Z, X), cylinder(O, 0.5, 2.0, Z, X, Y));
    check("tee", &|w| boolean(&a, &b, Op::Union, w), 2.0 * PI * 0.25 * 4.0 - 16.0 / 3.0 * 0.125, 1e-5)
}
#[test] fn tee_intersection_is_the_steinmetz_solid() { check("steinmetz", &|w| boolean(&cylinder(O, 0.5, 2.0, Y, Z, X), &cylinder(O, 0.5, 2.0, Z, X, Y), Op::Intersection, w), 16.0 / 3.0 * 0.125, 1e-5) }
#[test] fn torus_minus_half_space_box() {
    let (big, r) = (1.0, 0.2);
    let (t, bx) = (torus(O, big, r, X, Y, Z).unwrap(), block([big, 0.0, 0.0], [big, 2.0 * big, 2.0 * big]));
    check("torus - box", &|w| boolean(&t, &bx, Op::Difference, w), PI * PI * big * r * r, 1e-5)
}
/// the lead's case: a sphere minus a cylinder through its centre along y
#[test] fn sphere_minus_cylinder_along_y() {
    let (s, c) = (sphere(O, 1.0).unwrap(), cylinder(O, 0.4, 2.0, Z, X, Y));
    // ball minus a bore of radius a: 4/3 π (R² - a²)^{3/2}
    check("sphere - cyl", &|w| boolean(&s, &c, Op::Difference, w), 4.0 / 3.0 * PI * (1.0f64 - 0.16).powf(1.5), 1e-5)
}
/// a plate with a grid of holes: one batch operation equals the fold, with the closed-form volume
#[test] fn plate_batch_equals_fold() {
    let n = 4;
    let plate = block(O, [5.0, 5.0, 0.25]);
    let tools: Vec<Body> = (0..n * n).map(|k| cyl([-5.0 + ((k / n) as f64 + 0.5) * 10.0 / n as f64, -5.0 + ((k % n) as f64 + 0.5) * 10.0 / n as f64, 0.0], 0.2, 0.5)).collect();
    let want = 100.0 * 0.5 - (n * n) as f64 * PI * 0.04 * 0.5;
    check("plate batch", &|w| boolean_many(&plate, &tools.iter().collect::<Vec<_>>(), Op::Difference, w), want, 1e-5);
    check("plate fold", &|w| (tools.iter().fold(plate.clone(), |a, t| boolean(&a, t, Op::Difference, w).0), Stats::default()), want, 1e-5);
}
/// tools that overlap each other: the union of the holes is cut once
#[test] fn batch_with_overlapping_tools() {
    let plate = block(O, [2.0, 2.0, 0.5]);
    let tools = [cyl([-0.3, 0.0, 0.0], 0.5, 1.0), cyl([0.3, 0.0, 0.0], 0.5, 1.0)];
    // two overlapping discs of radius 0.5, centres 0.6 apart: area 2 π r² - lens
    let (r, d): (f64, f64) = (0.5, 0.6);
    let lens = 2.0 * r * r * (d / (2.0 * r)).acos() - 0.5 * d * (4.0 * r * r - d * d).sqrt();
    let want = 16.0 - (2.0 * PI * r * r - lens) * 1.0;
    check("overlapping tools", &|w| boolean_many(&plate, &tools.iter().collect::<Vec<_>>(), Op::Difference, w), want, 1e-5);
}

/// A sequence of booleans reusing face data through a `FaceCache` gives bit-identical bodies to one without, and the
/// cache stays bounded (entries unused for a few operations are dropped).
#[test]
fn face_cache_reuse_is_exact_and_bounded() {
    use brep::boolean::boolean_with;
    use brep::face_cache::FaceCache;
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let tools: Vec<Body> = (0..9).map(|k| cylinder([-6.0 + 6.0 * (k % 3) as f64, -6.0 + 6.0 * (k / 3) as f64, 0.0], 1.0, 3.0, x, y, z)).collect();
    let plate = block([0.0; 3], [10.0, 10.0, 1.0]);
    let plain = tools.iter().fold(plate.clone(), |a, t| boolean(&a, t, Op::Difference, 1).0);
    let cache = FaceCache::default();
    let mut sizes = vec![];
    let cached = tools.iter().fold(plate, |a, t| { let r = boolean_with(&a, t, Op::Difference, 2, &cache).0; sizes.push(cache.len()); r });
    assert_eq!(fingerprint(&plain), fingerprint(&cached));
    // at most the input faces of the last few operations: plate faces, holes so far, tools
    for (k, n) in sizes.iter().enumerate() { assert!(*n <= 9 * (6 + 2 * k + 3), "step {k}: {n} entries"); }
}
