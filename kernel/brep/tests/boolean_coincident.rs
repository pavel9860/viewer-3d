//! Booleans of bodies whose faces coincide (lie on the same surface): stacked cylinders, box on box, a notch sharing
//! a face, a peg flush with a plate, solids touching along an edge, identical spheres. Each result: checker clean,
//! tessellation closed, volume against the closed form, and the same body at 1 and 4 workers.
mod make_util;
use brep::boolean::{boolean, Op, Stats};
use brep::make::{block, cylinder, sphere};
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
/// checker, closed mesh (`nonmanifold` edges used more than twice), volume against the closed form (relative `tol`)
fn check(name: &str, run: &dyn Fn(usize) -> (Body, Stats), want: f64, tol: f64, nonmanifold: usize) -> Body {
    let (b, st) = run(1);
    let faces: Vec<Id<Face>> = b.shell_faces().collect();
    let rep = brep::check::check(&b, 9, 1);
    let (v, lost) = brep::mesh::volume(&b, &faces);
    let (m, ts) = brep::tess::tessellate(&b, &faces, &brep::tess::Opts { chord: 1e-2, ..Default::default() }, 1);
    let open = brep::tess::open_edges(&m);
    eprintln!("{name}: {} faces, violations {}, volume {v:.9} vs {want:.9} (rel {:.1e}), lost {lost}, open {open:?}, {st:?}", faces.len(), rep.violations(), (v - want).abs() / want);
    assert_eq!(rep.violations(), 0, "{name}: checker {rep:?}");
    assert_eq!((lost, open, ts.empty), (0, (0, nonmanifold), 0), "{name}: mesh");
    assert_eq!((st.dangling, st.on), (0, 0), "{name}: {st:?}");
    assert!((v - want).abs() <= tol * want, "{name}: volume {v} vs {want}");
    assert_eq!(fingerprint(&b), fingerprint(&run(4).0), "{name}: result differs between 1 and 4 workers");
    b
}
const CURVED: f64 = 1e-6;
const PLANAR: f64 = 1e-9;
fn cyl(c: [f64; 3], r: f64, h: f64) -> Body { cylinder(c, r, h, X, Y, Z) }
fn op<'a>(a: &'a Body, b: &'a Body, o: Op) -> impl Fn(usize) -> (Body, Stats) + 'a { move |w| boolean(a, b, o, w) }

/// r 10 over z in [0, 30] and r 6 over [30, 50], touching in the plane z = 30
#[test] fn stacked_coaxial_cylinders_union() {
    check("stacked cyls", &op(&cyl([0.0, 0.0, 15.0], 10.0, 15.0), &cyl([0.0, 0.0, 40.0], 6.0, 10.0), Op::Union), PI * (100.0 * 30.0 + 36.0 * 20.0), CURVED, 0);
}
/// equal radii: the two lateral faces lie on one cylinder (seams at different angles for the rotated frame)
#[test] fn stacked_equal_cylinders_union() {
    let (a, b) = (cyl([0.0, 0.0, 15.0], 10.0, 15.0), cyl([0.0, 0.0, 40.0], 10.0, 10.0));
    check("equal cyls", &op(&a, &b, Op::Union), PI * 100.0 * 50.0, CURVED, 0);
    let b = cylinder([0.0, 0.0, 40.0], 10.0, 10.0, [0.6, 0.8, 0.0], [-0.8, 0.6, 0.0], Z);
    check("equal cyls, rotated seam", &op(&a, &b, Op::Union), PI * 100.0 * 50.0, CURVED, 0);
}
/// the same stack in the other order (the larger cylinder is the tool)
#[test] fn stacked_cylinders_both_orders() {
    let (a, b) = (cyl([0.0, 0.0, 15.0], 10.0, 15.0), cyl([0.0, 0.0, 40.0], 6.0, 10.0));
    check("small on big", &op(&b, &a, Op::Union), PI * (100.0 * 30.0 + 36.0 * 20.0), CURVED, 0);
}
#[test] fn box_on_box_union() {
    let (a, b) = (block(O, [2.0, 2.0, 1.0]), block([1.0, 0.0, 2.0], [2.0, 1.0, 1.0]));
    check("box on box", &op(&a, &b, Op::Union), 32.0 + 16.0, PLANAR, 0);
}
/// the tool's top face lies in the plane of the top of the base: a notch from the top
#[test] fn box_minus_box_sharing_a_face() {
    let (a, b) = (block(O, [2.0, 2.0, 2.0]), block([0.0, 0.0, 1.5], [1.0, 1.0, 0.5]));
    check("notch", &op(&a, &b, Op::Difference), 64.0 - 4.0, PLANAR, 0);
}
/// a notch in a corner: the tool shares two faces with the base
#[test] fn box_minus_box_sharing_two_faces() {
    let (a, b) = (block(O, [2.0, 2.0, 2.0]), block([1.0, 0.0, 1.0], [1.0, 1.0, 1.0]));
    check("corner notch", &op(&a, &b, Op::Difference), 64.0 - 8.0, PLANAR, 0);
}
#[test] fn box_intersection_sharing_a_face() {
    let (a, b) = (block(O, [1.0, 1.0, 1.0]), block([0.5, 0.5, 0.5], [1.0, 0.5, 0.5]));
    check("box ^ box", &op(&a, &b, Op::Intersection), 1.5, PLANAR, 0);
}
/// a blind hole from the bottom of the plate: the tool's end face lies in the plate's bottom plane
#[test] fn plate_minus_flush_cylinder() {
    let (a, b) = (block(O, [5.0, 5.0, 1.0]), cyl([0.0, 0.0, -0.35], 2.0, 0.65));
    check("plate - peg", &op(&a, &b, Op::Difference), 200.0 - PI * 4.0 * 1.3, CURVED, 0);
}
/// a peg flush with the plate bottom, standing out of its top
#[test] fn plate_union_flush_peg() {
    let (a, b) = (block(O, [5.0, 5.0, 1.0]), cyl([0.0, 0.0, 0.75], 2.0, 1.75));
    check("plate + peg", &op(&a, &b, Op::Union), 200.0 + PI * 4.0 * 1.5, CURVED, 0);
}
/// a boss inside the plate with its top in the plate's top plane, and one that also sticks out of the bottom
#[test] fn plate_union_coplanar_boss() {
    let a = block(O, [5.0, 5.0, 1.0]);
    check("flush boss", &op(&a, &cyl([0.0, 0.0, 0.5], 1.5, 0.5), Op::Union), 200.0, CURVED, 0);
    check("boss through bottom", &op(&a, &cyl([0.0, 0.0, -0.5], 1.5, 1.5), Op::Union), 200.0 + PI * 2.25, CURVED, 0);
}
/// the boxes meet in one edge only: the result is one solid with a non-manifold edge (four faces)
#[test] fn boxes_touching_along_an_edge() {
    let (a, b) = (block([0.5; 3], [0.5; 3]), block([1.5, 1.5, 0.5], [0.5; 3]));
    check("edge touch", &op(&a, &b, Op::Union), 2.0, PLANAR, 1);
}
/// the same sphere twice is that sphere
#[test] fn identical_spheres() {
    let (a, b) = (sphere(O, 1.0).unwrap(), sphere(O, 1.0).unwrap());
    check("sphere U sphere", &op(&a, &b, Op::Union), 4.0 / 3.0 * PI, CURVED, 0);
    check("sphere ^ sphere", &op(&a, &b, Op::Intersection), 4.0 / 3.0 * PI, CURVED, 0);
}
