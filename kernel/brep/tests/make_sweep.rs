mod make_util;
use brep::make::{extrude, revolve, Profile, Ring, Seg};
use make_util::*;

fn prof(outer: Ring, holes: Vec<Ring>) -> Profile { Profile { o: [0.0; 3], x: X, y: Y, outer, holes } }
fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring { Ring::polygon(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]]) }
/// polygon area and perimeter-weighted lateral area of its prism along d (|t × d| per side)
fn prism(pts: &[[f64; 2]], d: [f64; 3]) -> (f64, f64) {
    let n = pts.len();
    let a: f64 = (0..n).map(|i| pts[i][0] * pts[(i + 1) % n][1] - pts[(i + 1) % n][0] * pts[i][1]).sum::<f64>().abs() / 2.0;
    let side: f64 = (0..n).map(|i| { let t = [pts[(i + 1) % n][0] - pts[i][0], pts[(i + 1) % n][1] - pts[i][1], 0.0]; brep::geom::norm(brep::geom::cross(t, d)) }).sum();
    (a, side)
}

#[test] fn box_prism() {
    let b = extrude(&prof(rect(0.0, 0.0, 2.0, 1.0), vec![]), [0.0, 0.0, 3.0]).unwrap();
    assert_eq!(b.faces.len(), 6);
    assert_ok("extruded rectangle", &b, 6.0, 2.0 * (2.0 + 1.0) * 3.0 + 4.0, 1e-2);
}
#[test] fn downwards_and_clockwise_input() {
    // clockwise input loop and a direction against the profile normal give the same solid
    let cw = Ring::polygon(&[[0.0, 0.0], [0.0, 1.0], [2.0, 1.0], [2.0, 0.0]]);
    let b = extrude(&prof(cw, vec![]), [0.0, 0.0, -3.0]).unwrap();
    assert_ok("extruded clockwise, downwards", &b, 6.0, 2.0 * (2.0 + 1.0) * 3.0 + 4.0, 1e-2);
}
#[test] fn l_shape_oblique() {
    let pts = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0], [1.0, 2.0], [0.0, 2.0]];
    let d = [0.5, -0.25, 1.5];
    let (a, side) = prism(&pts, d);
    let b = extrude(&prof(Ring::polygon(&pts), vec![]), d).unwrap();
    assert_ok("oblique L prism", &b, a * d[2], 2.0 * a + side, 1e-2);
}
#[test] fn plate_with_round_hole() {
    let r = 0.3;
    let b = extrude(&prof(rect(-1.0, -1.0, 1.0, 1.0), vec![Ring::circle([0.2, 0.1], r)]), [0.0, 0.0, 0.5]).unwrap();
    assert_tol("plate with hole", &b, (4.0 - PI * r * r) * 0.5, 2.0 * (4.0 - PI * r * r) + 8.0 * 0.5 + 2.0 * PI * r * 0.5, 1e-2, 1e-5);
}
#[test] fn cylinder_from_circle() {
    let (r, h) = (0.7, 1.3);
    let b = extrude(&prof(Ring::circle([0.0, 0.0], r), vec![]), [0.0, 0.0, h]).unwrap();
    assert_eq!(b.faces.len(), 3);
    assert_tol("extruded circle", &b, PI * r * r * h, 2.0 * PI * r * r + 2.0 * PI * r * h, 1e-2, 1e-5);
}
#[test] fn oblique_cylinder() {
    // elliptic cylinder: volume = base area * height along the normal; lateral area by quadrature
    let (r, d) = (0.6, [0.4, 0.0, 1.0]);
    let b = extrude(&prof(Ring::circle([0.0, 0.0], r), vec![]), d).unwrap();
    let n = 200000;
    let lat: f64 = (0..n).map(|k| { let a = 2.0 * PI * (k as f64 + 0.5) / n as f64; let t = [-a.sin(), a.cos(), 0.0]; brep::geom::norm(brep::geom::cross(t, d)) * r * 2.0 * PI / n as f64 }).sum();
    assert_tol("oblique cylinder", &b, PI * r * r * d[2], 2.0 * PI * r * r + lat, 1e-2, 1e-5);
}
#[test] fn stadium_with_arcs_in_a_tilted_frame() {
    // two lines and two half circles, in a tilted plane frame, extruded along its normal
    let (s, c) = 0.5f64.sin_cos();
    let (x, y) = ([c, s, 0.0], [-s, c, 0.0]);
    let z = brep::geom::cross(x, y);
    let (r, l) = (0.4, 1.0);
    let ring = Ring { start: [0.0, -r], segs: vec![
        Seg::Line { end: [l, -r] },
        Seg::Arc { end: [l, r], center: [l, 0.0], ccw: true },
        Seg::Line { end: [0.0, r] },
        Seg::Arc { end: [0.0, -r], center: [0.0, 0.0], ccw: true }] };
    let p = Profile { o: [0.1, 0.2, 0.3], x, y, outer: ring, holes: vec![] };
    let h = 0.8;
    let area = 2.0 * r * l + PI * r * r;
    let b = extrude(&p, brep::geom::mulv(z, h)).unwrap();
    assert_tol("stadium", &b, area * h, 2.0 * area + (2.0 * l + 2.0 * PI * r) * h, 1e-2, 1e-5);
    // the same loop clockwise (arcs flagged cw)
    let cw = Ring { start: [0.0, -r], segs: vec![
        Seg::Arc { end: [0.0, r], center: [0.0, 0.0], ccw: false },
        Seg::Line { end: [l, r] },
        Seg::Arc { end: [l, -r], center: [l, 0.0], ccw: false },
        Seg::Line { end: [0.0, -r] }] };
    let b = extrude(&Profile { outer: cw, ..p }, brep::geom::mulv(z, -h)).unwrap();
    assert_tol("stadium clockwise, downwards", &b, area * h, 2.0 * area + (2.0 * l + 2.0 * PI * r) * h, 1e-2, 1e-5);
}
#[test] fn extrude_rejects_invalid_input() {
    let ok = rect(0.0, 0.0, 1.0, 1.0);
    let d = [0.0, 0.0, 1.0];
    let bad: Vec<(&str, Profile, [f64; 3])> = vec![
        ("direction in the plane", prof(ok.clone(), vec![]), [1.0, 0.5, 0.0]),
        ("zero direction", prof(ok.clone(), vec![]), [0.0; 3]),
        ("nan direction", prof(ok.clone(), vec![]), [0.0, 0.0, f64::NAN]),
        ("open loop", prof(Ring { start: [0.0, 0.0], segs: vec![Seg::Line { end: [1.0, 0.0] }, Seg::Line { end: [1.0, 1.0] }, Seg::Line { end: [0.0, 1.0] }] }, vec![]), d),
        ("bow tie", prof(Ring::polygon(&[[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 1.0]]), vec![]), d),
        ("zero-length line", prof(Ring::polygon(&[[0.0, 0.0], [1.0, 0.0], [1.0, 0.0], [1.0, 1.0]]), vec![]), d),
        ("nan point", prof(Ring::polygon(&[[0.0, 0.0], [1.0, f64::NAN], [1.0, 1.0]]), vec![]), d),
        ("degenerate arc", prof(Ring { start: [1.0, 0.0], segs: vec![Seg::Arc { end: [0.0, 1.0], center: [0.0, 0.2], ccw: true }, Seg::Line { end: [1.0, 0.0] }] }, vec![]), d),
        ("hole outside", prof(ok.clone(), vec![rect(2.0, 2.0, 3.0, 3.0)]), d),
        ("hole crossing the outer loop", prof(ok.clone(), vec![rect(0.5, 0.5, 1.5, 1.5)]), d),
        ("holes overlapping", prof(rect(0.0, 0.0, 4.0, 4.0), vec![rect(1.0, 1.0, 2.0, 2.0), rect(1.5, 1.5, 3.0, 3.0)]), d),
        ("zero radius circle", prof(Ring::circle([0.0, 0.0], 0.0), vec![]), d),
        ("non-orthonormal frame", Profile { x: [2.0, 0.0, 0.0], ..prof(ok.clone(), vec![]) }, d),
    ];
    for (what, p, d) in bad { assert!(extrude(&p, d).is_err(), "{what} must be rejected"); }
}

// ---- revolution: profile in the x-z plane (frame x = X, y = Z, normal -Y), axis = the z axis ----
fn xz(outer: Ring) -> Profile { Profile { o: [0.0; 3], x: X, y: Z, outer, holes: vec![] } }
fn rev(outer: Ring, angle: f64) -> brep::topo::Body { revolve(&xz(outer), [0.0; 3], Z, angle).unwrap() }

#[test] fn tube_full_and_partial() {
    // rectangle [1, 2] x [0, 1]: inner and outer cylinder, two annular discs
    let (r0, r1, h) = (1.0, 2.0, 1.0);
    let full = rev(rect(r0, 0.0, r1, h), 2.0 * PI);
    assert_tol("tube", &full, PI * (r1 * r1 - r0 * r0) * h, 2.0 * PI * (r0 + r1) * h + 2.0 * PI * (r1 * r1 - r0 * r0), 1e-2, 1e-5);
    for a in [0.7, PI, 4.0 * PI / 3.0, 5.5] {
        let part = rev(rect(r0, 0.0, r1, h), a);
        assert_tol(&format!("tube sector {a}"), &part, 0.5 * a * (r1 * r1 - r0 * r0) * h, a * (r0 + r1) * h + a * (r1 * r1 - r0 * r0) + 2.0 * (r1 - r0) * h, 1e-2, 1e-5);
    }
}
#[test] fn cylinder_touching_the_axis() {
    let (r, h) = (0.8, 1.5);
    let b = rev(rect(0.0, 0.0, r, h), 2.0 * PI);
    assert_tol("revolved rectangle on the axis", &b, PI * r * r * h, 2.0 * PI * r * h + 2.0 * PI * r * r, 1e-2, 1e-5);
    let half = rev(rect(0.0, 0.0, r, h), PI);
    assert_tol("half cylinder", &half, 0.5 * PI * r * r * h, PI * r * h + PI * r * r + 2.0 * r * h, 1e-2, 1e-5);
}
#[test] fn sphere_from_semicircle() {
    let r = 0.5;
    let semi = Ring { start: [0.0, -r], segs: vec![Seg::Arc { end: [0.0, r], center: [0.0, 0.0], ccw: true }, Seg::Line { end: [0.0, -r] }] };
    let b = rev(semi.clone(), 2.0 * PI);
    assert_ok("revolved semicircle", &b, 4.0 / 3.0 * PI * r * r * r, 4.0 * PI * r * r, 1e-2);
    for a in [1.0, 4.0] {
        let w = rev(semi.clone(), a);
        assert_tol(&format!("sphere wedge {a}"), &w, a / (2.0 * PI) * 4.0 / 3.0 * PI * r * r * r, 2.0 * a * r * r + PI * r * r, 1e-2, 5e-5);
    }
}
#[test] fn cones_by_revolution() {
    // right triangle (0,0) (1,0) (0,2): cone with apex on the axis; trapezoid: frustum widening and narrowing
    let tri = Ring::polygon(&[[0.0, 0.0], [0.6, 0.0], [0.0, 1.2]]);
    assert_tol("revolved triangle", &rev(tri, 2.0 * PI), PI * 0.36 * 1.2 / 3.0, PI * 0.6 * (0.36f64 + 1.44).sqrt() + PI * 0.36, 1e-2, 1e-5);
    let tri_up = Ring::polygon(&[[0.0, 0.0], [0.6, 1.2], [0.0, 1.2]]);
    assert_tol("revolved triangle, apex down", &rev(tri_up, 2.0 * PI), PI * 0.36 * 1.2 / 3.0, PI * 0.6 * (0.36f64 + 1.44).sqrt() + PI * 0.36, 1e-2, 1e-5);
    let (ra, rb, h): (f64, f64, f64) = (0.4, 1.0, 0.9);
    let slant = (h * h + (rb - ra) * (rb - ra)).sqrt();
    let fr = |p: [[f64; 2]; 4]| Ring::polygon(&p);
    let (v, a) = (PI * h / 3.0 * (ra * ra + ra * rb + rb * rb), PI * (ra + rb) * slant + PI * (ra * ra + rb * rb));
    assert_tol("frustum widening", &rev(fr([[0.0, 0.0], [rb, 0.0], [ra, h], [0.0, h]]), 2.0 * PI), v, a, 1e-2, 1e-5);
    assert_tol("frustum narrowing", &rev(fr([[0.0, 0.0], [ra, 0.0], [rb, h], [0.0, h]]), 2.0 * PI), v, a, 1e-2, 1e-5);
}
#[test] fn torus_from_circle_and_arcs() {
    let (big, r) = (0.9, 0.3);
    let b = rev(Ring::circle([big, 0.2], r), 2.0 * PI);
    assert_tol("revolved circle", &b, 2.0 * PI * PI * big * r * r, 4.0 * PI * PI * big * r, 1e-2, 1e-5);
    // half disc beside the axis (centroid distances 4r/3π for the area, 2r/π for the arc)
    let half = Ring { start: [big, -r], segs: vec![Seg::Arc { end: [big, r], center: [big, 0.0], ccw: true }, Seg::Line { end: [big, -r] }] };
    assert_tol("revolved half disc", &rev(half, 2.0 * PI), 0.5 * PI * r * r * 2.0 * PI * (big + 4.0 * r / (3.0 * PI)), 2.0 * PI * (big + 2.0 * r / PI) * PI * r + 2.0 * PI * big * 2.0 * r, 1e-2, 1e-5);
}
#[test] fn profile_beside_or_below_the_axis_and_other_frames() {
    // mirror image (negative x) and a profile plane that is not x-z: the y-z plane, axis offset along y
    let r = 0.7;
    let b = rev(rect(-1.0, 0.0, -0.4, 1.0), 2.0 * PI);
    assert_tol("mirrored tube", &b, PI * (1.0 - 0.16), 2.0 * PI * 1.4 + 2.0 * PI * 0.84, 1e-2, 1e-5);
    let p = Profile { o: [0.5, 0.0, 0.0], x: Y, y: Z, outer: rect(0.2, -0.3, 0.2 + r, 0.4), holes: vec![] };
    let b = revolve(&p, [0.5, 0.0, 0.0], Z, 2.0 * PI).unwrap();
    // axis at y = 0 in the plane x = 0.5: radius 0.2 .. 0.9, height -0.3 .. 0.4
    assert_tol("tube about an axis of the profile plane", &b, PI * (0.81 - 0.04) * 0.7, 2.0 * PI * 1.1 * 0.7 + 2.0 * PI * 0.77, 1e-2, 1e-5);
}
#[test] fn revolve_rejects_invalid_input() {
    let p = |r: Ring| xz(r);
    let tube = rect(1.0, 0.0, 2.0, 1.0);
    let cases: Vec<(&str, Result<_, _>)> = vec![
        ("profile crosses the axis", revolve(&p(rect(-1.0, 0.0, 1.0, 1.0)), [0.0; 3], Z, 2.0 * PI)),
        ("axis out of the profile plane", revolve(&p(tube.clone()), [0.0; 3], Y, 2.0 * PI)),
        ("axis offset from the plane", revolve(&Profile { o: [0.0, 1.0, 0.0], ..p(tube.clone()) }, [0.0; 3], Z, 2.0 * PI)),
        ("profile on the axis", revolve(&p(Ring::polygon(&[[0.0, 0.0], [0.0, 1.0], [0.0, 2.0]])), [0.0; 3], Z, 2.0 * PI)),
        ("zero angle", revolve(&p(tube.clone()), [0.0; 3], Z, 0.0)),
        ("angle above a full turn", revolve(&p(tube.clone()), [0.0; 3], Z, 7.0)),
        ("nan angle", revolve(&p(tube.clone()), [0.0; 3], Z, f64::NAN)),
        ("zero axis", revolve(&p(tube.clone()), [0.0; 3], [0.0; 3], 1.0)),
        ("holes", revolve(&Profile { holes: vec![rect(1.2, 0.2, 1.4, 0.4)], ..p(tube.clone()) }, [0.0; 3], Z, 2.0 * PI)),
        ("self-intersecting", revolve(&p(Ring::polygon(&[[1.0, 0.0], [2.0, 1.0], [2.0, 0.0], [1.0, 1.0]])), [0.0; 3], Z, 2.0 * PI)),
        ("spindle torus", revolve(&p(Ring::circle([0.5, 0.0], 0.8)), [0.0; 3], Z, 2.0 * PI)),
    ];
    for (what, r) in cases { assert!(r.is_err(), "{what} must be rejected"); }
}
