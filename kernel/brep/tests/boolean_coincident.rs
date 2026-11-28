//! Booleans of bodies whose faces coincide (lie on the same surface): stacked cylinders, box on box, a notch sharing
//! a face, a peg flush with a plate, solids touching along an edge, identical spheres; and a thin slab cut by a large
//! half-space at every offset (a short intersection line on a large face). Each result: checker clean,
//! tessellation closed, volume against the closed form, and the same body at 1 and 4 workers.
mod make_util;
use brep::boolean::{boolean, boolean_many, Op, Stats};
use brep::make::{block, cone, cylinder, sphere, torus};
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

/// the sphere again with its seam meridians turned: every face of one overlaps two faces of the other, and no face
/// pair has a transversal neighbour, so the cuts are the boundary edges alone
#[test] fn sphere_with_turned_seams() {
    let a = sphere(O, 1.0).unwrap();
    for deg in [90.0f64, 37.0] {
        let b = brep::xform::rotate(&a, O, Z, deg.to_radians()).unwrap();
        let r = check(&format!("sphere U sphere turned {deg}"), &op(&a, &b, Op::Union), 4.0 / 3.0 * PI, CURVED, 0);
        assert_eq!(r.shell_faces().count(), 4, "the two faces of the first, each cut by a meridian of the other");
    }
}
/// a body with itself: union and intersection are the body, the difference is empty
#[test] fn body_with_itself() {
    for (name, a, v) in [("box", block(O, [1.0, 2.0, 3.0]), 48.0), ("cylinder", cyl(O, 10.0, 2.0), 400.0 * PI)] {
        check(&format!("{name} U itself"), &op(&a, &a, Op::Union), v, CURVED, 0);
        check(&format!("{name} ^ itself"), &op(&a, &a, Op::Intersection), v, CURVED, 0);
        let (r, st) = boolean(&a, &a, Op::Difference, 1);
        assert_eq!((r.faces.len(), st.on, st.dangling), (0, 0, 0), "{name} - itself");
    }
}
/// equal cylinders overlapping in height: the lateral faces overlap, each end circle lies inside the other's face
#[test] fn overlapping_equal_cylinders() {
    let (a, b) = (cyl([0.0, 0.0, 15.0], 10.0, 15.0), cyl([0.0, 0.0, 30.0], 10.0, 20.0));
    check("equal cyls, union", &op(&a, &b, Op::Union), PI * 100.0 * 50.0, CURVED, 0);
    check("equal cyls, a - b", &op(&a, &b, Op::Difference), PI * 100.0 * 10.0, CURVED, 0);
    check("equal cyls, a ^ b", &op(&a, &b, Op::Intersection), PI * 100.0 * 20.0, CURVED, 0);
}
/// two boxes side by side with coplanar tops, bottoms and sides: the faces stay separate, sharing their edges
#[test] fn coplanar_neighbours() {
    let (a, b) = (block([1.0, 1.0, 0.5], [1.0, 1.0, 0.5]), block([3.0, 1.0, 0.5], [1.0, 1.0, 0.5]));
    check("L bar", &op(&a, &b, Op::Union), 8.0, PLANAR, 0);
}
/// a slot cut through a block with the tool's top flush with the block's top
#[test] fn slot_flush_with_the_top() {
    let (a, b) = (block(O, [2.0, 2.0, 2.0]), block([0.0, 0.0, 1.5], [3.0, 1.0, 0.5]));
    check("slot", &op(&a, &b, Op::Difference), 64.0 - 8.0, PLANAR, 0);
}
/// frusta of one cone stacked: the lateral faces lie on the same cone surface
#[test] fn stacked_frusta_of_one_cone() {
    let (a, b) = (cone(O, 4.0, 2.0, 2.0, X, Y, Z).unwrap(), cone([0.0, 0.0, 2.0], 2.0, 1.0, 1.0, X, Y, Z).unwrap());
    check("cone stack", &op(&a, &b, Op::Union), 21.0 * PI, CURVED, 0);
}
/// the same torus twice is that torus (compared with the volume of the torus itself: the closed form 6 pi^2 is
/// not met by the volume integral of a torus face, with or without a boolean)
#[test] fn identical_tori() {
    let (a, b) = (torus(O, 3.0, 1.0, X, Y, Z).unwrap(), torus(O, 3.0, 1.0, X, Y, Z).unwrap());
    let want = brep::mesh::volume(&a, &a.shell_faces().collect::<Vec<_>>()).0;
    check("torus U torus", &op(&a, &b, Op::Union), want, 1e-9, 0);
}

/// A 4 mm thin slab against a 200 mm half-space block, the slab moved along the thin direction in 1 mm steps: the
/// plane/plane cut lines are short against the block's face, and must be found at every placement (they were missed
/// when the line was clipped to the surfaces by sampling).
#[test] fn thin_slab_cut_by_a_large_half_space_at_every_offset() {
    let half = block([30.0, 20.0, -25.0], [100.0, 100.0, 50.0]);
    for y in 0..40 {
        let slab = block([21.0, y as f64 + 2.0, 21.0], [15.0, 2.0, 15.0]);
        check(&format!("slab at y {y}"), &op(&slab, &half, Op::Intersection), 30.0 * 4.0 * 19.0, PLANAR, 0);
    }
}

/// Faces that touch along a line (tangent contact): a pedestal with a round cap tangent to its sides, a bar with a
/// rounded end, a cylinder lying on a plate, a round-bottom groove, a cylinder fitting a groove exactly, two
/// cylinders touching, half cylinders cut by touching blocks. The contact line separates no material, and the points where edges touch the other surface
/// are exact (closed forms), so the results are exact and a solid minus itself is empty.
#[test] fn tangent_contact() {
    // centre, radius, half-height, axis index
    let cy = |c: [f64; 3], r: f64, h: f64, axis: usize| { let (x, y, z) = match axis { 0 => (Y, Z, X), 1 => (Z, X, Y), _ => (X, Y, Z) }; cylinder(c, r, h, x, y, z) };
    let pi = std::f64::consts::PI;
    let ped = block([0.0, 0.0, 21.0], [18.0, 20.0, 9.0]);
    let cap = cy([0.0, 0.0, 30.0], 18.0, 20.0, 1);
    let t1 = check("round cap tangent to the pedestal sides", &op(&ped, &cap, Op::Union), 25920.0 + pi * 324.0 * 20.0, PLANAR, 0);
    check("rounded bar end", &op(&block([10.0, 0.0, 0.0], [10.0, 5.0, 5.0]), &cy(O, 5.0, 5.0, 2), Op::Union), 2000.0 + pi * 125.0, PLANAR, 0);
    let plate = block([0.0, 0.0, 5.0], [20.0, 20.0, 5.0]);
    check("cylinder lying on a plate", &op(&plate, &cy([0.0, 0.0, 15.0], 5.0, 25.0, 1), Op::Difference), 16000.0, PLANAR, 0);
    // the cylinder splits the plate into two halves that touch along two lines: 2 non-manifold edges, by design
    check("cylinder fitting a groove", &op(&plate, &cy([0.0, 0.0, 5.0], 5.0, 25.0, 1), Op::Difference), 16000.0 - pi * 1000.0, PLANAR, 2);
    let two = |w| boolean_many(&block(O, [20.0, 10.0, 10.0]), &[&cy([-5.0, 0.0, 0.0], 5.0, 15.0, 2), &cy([5.0, 0.0, 0.0], 5.0, 15.0, 2)], Op::Difference, w);
    // the material between the two holes is pinched along their line of contact: 1 non-manifold edge, by design
    check("two cylinders touching", &two, 16000.0 - 2.0 * pi * 500.0, PLANAR, 1);
    // a half cylinder from a block touching its sides (and sharing its caps, or taller), and the bar end built from it
    let half = check("half cylinder by intersection", &op(&cy(O, 5.0, 5.0, 2), &block([-2.5, 0.0, 0.0], [2.5, 5.0, 5.0]), Op::Intersection), pi * 125.0, PLANAR, 0);
    check("half cylinder by difference", &op(&cy(O, 5.0, 5.0, 2), &block([2.5, 0.0, 0.0], [2.5, 5.0, 6.0]), Op::Difference), pi * 125.0, PLANAR, 0);
    check("bar end from the half cylinder", &op(&block([10.0, 0.0, 0.0], [10.0, 5.0, 5.0]), &half, Op::Union), 2000.0 + pi * 125.0, PLANAR, 0);
    let (empty, st) = boolean(&t1, &t1, Op::Difference, 1);
    assert_eq!((st.dangling, st.on, empty.shell_faces().count()), (0, 0, 0), "a solid minus itself: {st:?}");
}
