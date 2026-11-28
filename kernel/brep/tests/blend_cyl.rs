//! Blends of plane/cylinder circle edges (torus and cone blends): holes, bosses, rims.
//! cargo test --release -j2 -p brep --test blend_cyl
mod blend_util;
use blend_util::*;
use brep::blend::*;
use brep::boolean::*;
use brep::geom::*;
use brep::make::*;
use brep::topo::*;

fn assert_valid_loose(name: &str, b: &Body, chord: f64) -> f64 { assert_valid_with(name, b, chord, false) }
fn close(got: f64, want: f64, rel: f64, what: &str) { assert!((got - want).abs() <= rel * want.abs(), "{what}: got {got:.12} want {want:.12}"); }

/// volume of the solid of revolution of a profile region of area `a` with centroid radius `rc`
fn rev(a: f64, rc: f64) -> f64 { 2.0 * PI * a * rc }
/// fillet of a circle edge of radius R: material wedge of 90 degrees whose material lies at larger radius (hole) or
/// larger radius with the free side below (boss root, concave: material is added): both remove / add the region
/// between the corner and the arc, whose first moment about the axis is R r^2 + r^3/2 - pi r^2 (R + r) / 4 + r^3/3
fn fillet_outside(big: f64, r: f64) -> f64 { 2.0 * PI * (big * r * r + r * r * r / 2.0 - PI * r * r * (big + r) / 4.0 + r * r * r / 3.0) }
/// the same for a rim of a solid of radius R (material at smaller radius, corner outwards)
fn fillet_rim(big: f64, r: f64) -> f64 { 2.0 * PI * (big * r * r - r * r * r / 2.0 - PI * r * r * (big - r) / 4.0 - r * r * r / 3.0) }
fn chamfer_outside(big: f64, d: f64) -> f64 { rev(d * d / 2.0, big + d / 3.0) }
fn chamfer_rim(big: f64, d: f64) -> f64 { rev(d * d / 2.0, big - d / 3.0) }

const R: f64 = 0.3;
fn plate_with_holes(holes: &[[f64; 2]]) -> Body {
    let mut b = block([0.0; 3], [2.0, 2.0, 0.5]);
    for h in holes { b = boolean(&b, &cylinder([h[0], h[1], 0.0], R, 1.0, X, Y, Z), Op::Difference, 1).0; }
    b
}
/// circle edges of the faces whose plane has normal +-z at height z
fn circles_at(b: &Body, z: f64) -> Vec<Id<Edge>> {
    let mut v = vec![];
    for f in b.shell_faces() {
        if let Some(Analytic::Plane { o, n }) = b.faces.get(f).surface.analytic() {
            if n[2].abs() > 0.9 && (o[2] - z).abs() < 1e-9 { for l in b.face_loops(f).iter().skip(1) { v.extend(l.iter().map(|c| c.0)); } }
        }
    }
    v
}
fn plate_volume(holes: usize) -> f64 { 4.0 * 4.0 * 1.0 - holes as f64 * PI * R * R * 1.0 }

#[test] fn fillet_and_chamfer_of_hole_edges_top_and_bottom() {
    let b = plate_with_holes(&[[-1.0, -0.5], [0.7, 0.9]]);
    assert_eq!(circles_at(&b, 0.5).len(), 2);
    let (top, bottom) = (circles_at(&b, 0.5), circles_at(&b, -0.5));
    let all = [top.clone(), bottom.clone()].concat();
    let r = 0.12;
    close(assert_valid_loose("fillet top", &fillet(&b, &top, r).unwrap(), 3e-3), plate_volume(2) - 2.0 * fillet_outside(R, r), 2e-6, "fillet top edges");
    close(assert_valid_loose("fillet top and bottom", &fillet(&b, &all, r).unwrap(), 3e-3), plate_volume(2) - 4.0 * fillet_outside(R, r), 2e-6, "fillet both edges");
    let d = 0.15;
    close(assert_valid_loose("chamfer top", &chamfer(&b, &top, d).unwrap(), 3e-3), plate_volume(2) - 2.0 * chamfer_outside(R, d), 2e-6, "chamfer top edges");
    close(assert_valid_loose("chamfer top and bottom", &chamfer(&b, &all, d).unwrap(), 3e-3), plate_volume(2) - 4.0 * chamfer_outside(R, d), 2e-6, "chamfer both edges");
}
#[test] fn rim_of_a_cylinder_and_root_of_a_boss() {
    let c = cylinder([0.0; 3], 1.0, 0.5, X, Y, Z);
    let (r, d) = (0.2, 0.25);
    let rims: Vec<_> = c.edges.ids().filter(|&e| c.edges.get(e).v[0] == c.edges.get(e).v[1]).collect();
    assert_eq!(rims.len(), 2);
    let v0 = PI;
    close(assert_valid_loose("rim fillets", &fillet(&c, &rims, r).unwrap(), 1e-3), v0 - 2.0 * fillet_rim(1.0, r), 2e-6, "rim fillets");
    close(assert_valid_loose("rim chamfers", &chamfer(&c, &rims, d).unwrap(), 1e-3), v0 - 2.0 * chamfer_rim(1.0, d), 2e-6, "rim chamfers");
    // boss on a plate: concave root circle, convex top rim
    let plate = block([0.0; 3], [2.0, 2.0, 0.5]);
    let boss = boolean(&plate, &cylinder([0.0, 0.0, 0.5], 0.6, 0.4, X, Y, Z), Op::Union, 1).0;
    let (root, rim) = (circles_at(&boss, 0.5), boss.edges.ids().filter(|&e| { let ed = boss.edges.get(e); ed.v[0] == ed.v[1] && boss.vertices.get(ed.v[0]).p[2] > 0.8 }).collect::<Vec<_>>());
    assert_eq!((root.len(), rim.len()), (1, 1));
    let vb = 16.0 + PI * 0.36 * 0.4;
    close(assert_valid_loose("root fillet", &fillet(&boss, &root, r).unwrap(), 1e-3), vb + fillet_outside(0.6, r), 2e-6, "concave root fillet");
    close(assert_valid_loose("root chamfer", &chamfer(&boss, &root, d).unwrap(), 1e-3), vb + chamfer_outside(0.6, d), 2e-6, "concave root chamfer");
    // together they must leave some of the wall: 0.4 high, so 0.2 + 0.2 is the largest (consumed exactly)
    assert!(matches!(fillet(&boss, &[root.clone(), rim.clone()].concat(), r), Err(BlendError::TooLarge { max }) if (max - 0.2).abs() < 1e-6));
    let (r, d) = (0.15, 0.18);
    let both = [root.clone(), rim.clone()].concat();
    close(assert_valid_loose("root and rim fillets", &fillet(&boss, &both, r).unwrap(), 1e-3), vb + fillet_outside(0.6, r) - fillet_rim(0.6, r), 2e-6, "root and rim fillets");
    close(assert_valid_loose("root and rim chamfers", &chamfer(&boss, &both, d).unwrap(), 1e-3), vb + chamfer_outside(0.6, d) - chamfer_rim(0.6, d), 2e-6, "root and rim chamfers");
}
#[test] fn circle_edge_errors() {
    let b = plate_with_holes(&[[0.0, 0.0]]);
    let top = circles_at(&b, 0.5);
    // too large: the hole's fillet would leave the plate's thickness (1.0): the cylinder face is only 1 high
    let Err(BlendError::TooLarge { max }) = fillet(&b, &top, 2.0) else { panic!("expected TooLarge") };
    assert!((max - 1.0).abs() < 1e-6, "max {max}");
    // two holes 1.0 apart: the fillets' rims on the top face (radius 0.3 + r) meet at r = 0.2
    let two = plate_with_holes(&[[-0.5, 0.0], [0.5, 0.0]]);
    let Err(BlendError::TooLarge { max }) = fillet(&two, &circles_at(&two, 0.5), 0.3) else { panic!("expected TooLarge") };
    assert!((max - 0.2).abs() < 2e-3, "max {max}");
    assert_valid_loose("two holes at 0.19", &fillet(&two, &circles_at(&two, 0.5), 0.19).unwrap(), 2e-3);
    let c = cylinder([0.0; 3], 1.0, 0.5, X, Y, Z);
    let rims: Vec<_> = c.edges.ids().filter(|&e| c.edges.get(e).v[0] == c.edges.get(e).v[1]).collect();
    // a rim fillet cannot be wider than the cylinder's radius
    assert!(matches!(fillet(&c, &rims, 1.5), Err(BlendError::TooLarge { .. })));
}
