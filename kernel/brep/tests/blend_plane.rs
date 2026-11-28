//! Blends of edges between planes: single edges at several angles, whole boxes, corners, errors.
//! cargo test --release -j2 -p brep --test blend_plane
mod blend_util;
use blend_util::*;
use brep::blend::*;
use brep::geom::*;
use brep::make::*;
use brep::topo::*;

fn box_fillet(a: f64, r: f64) -> f64 { let c = a - 2.0 * r; c * c * c + 6.0 * r * c * c + 3.0 * PI * r * r * c + 4.0 / 3.0 * PI * r * r * r }
fn box_chamfer(a: f64, d: f64) -> f64 { let c = a - 2.0 * d; c * c * c + 6.0 * d * c * c + 6.0 * d * d * c + 2.0 * d * d * d }
fn close(got: f64, want: f64, rel: f64, what: &str) { assert!((got - want).abs() <= rel * want.abs(), "{what}: got {got:.12} want {want:.12}"); }

/// the cube [-1, 1]^3 (side 2) and the edge from corner `a` to corner `b` (given as sign vectors)
fn cube_edge(b: &Body, p: V, q: V) -> Id<Edge> {
    edges_where(b, |u, v| (norm(sub(u, p)) < 1e-9 && norm(sub(v, q)) < 1e-9) || (norm(sub(u, q)) < 1e-9 && norm(sub(v, p)) < 1e-9))[0]
}
const O: V = [-1.0, -1.0, -1.0];

#[test] fn fillet_box_all_edges() {
    let b = block([0.0; 3], [1.0; 3]);
    let edges: Vec<_> = b.edges.ids().collect();
    let f = fillet(&b, &edges, 0.2).unwrap();
    assert_eq!(f.faces.len(), 6 + 12 + 8);
    let v = assert_valid("fillet_box", &f, 2e-4);
    close(v, box_fillet(2.0, 0.2), 2e-6, "volume");
    // the input is untouched
    assert_eq!(b.faces.len(), 6);
    assert_eq!(b.edges.len(), 12);
}
#[test] fn chamfer_box_all_edges_meet_in_a_point() {
    let b = block([0.0; 3], [1.0; 3]);
    let edges: Vec<_> = b.edges.ids().collect();
    let c = chamfer(&b, &edges, 0.2).unwrap();
    assert_eq!(c.faces.len(), 6 + 12);
    assert_eq!(c.vertices.len(), 24 + 8);
    let v = assert_valid("chamfer_box", &c, 1e-4);
    close(v, box_chamfer(2.0, 0.2), 2e-6, "volume");
}
#[test] fn provenance_of_new_faces_and_edges() {
    let b = block([0.0; 3], [1.0; 3]);
    let e = cube_edge(&b, O, [1.0, -1.0, -1.0]);
    let f = fillet(&b, &[e], 0.3).unwrap();
    let new: Vec<_> = f.faces.iter().filter(|(_, fc)| fc.origin.op == OP_FILLET).collect();
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].1.origin.src, e.0 + 1);
    assert!(f.edges.iter().filter(|(_, ed)| ed.origin.op == OP_FILLET).all(|(_, ed)| ed.origin.src == e.0 + 1));
    let c = chamfer(&b, &[e], 0.3).unwrap();
    assert_eq!(c.faces.iter().filter(|(_, fc)| fc.origin.op == OP_CHAMFER && fc.origin.src == e.0 + 1).count(), 1);
}
#[test] fn one_edge_and_two_edges_of_a_corner() {
    let b = block([0.0; 3], [1.0; 3]);
    let (r, d) = (0.4, 0.4);
    let (ex, ey, ez) = (cube_edge(&b, O, [1.0, -1.0, -1.0]), cube_edge(&b, O, [-1.0, 1.0, -1.0]), cube_edge(&b, O, [-1.0, -1.0, 1.0]));
    let a = r * r * (1.0 - PI / 4.0);
    // one edge: the prism of the fillet's cross-section leaves
    close(assert_valid("fillet one", &fillet(&b, &[ex], r).unwrap(), 2e-4), 8.0 - a * 2.0, 2e-6, "fillet one edge");
    close(assert_valid("chamfer one", &chamfer(&b, &[ex], d).unwrap(), 1e-4), 8.0 - d * d / 2.0 * 2.0, 2e-6, "chamfer one edge");
    // two edges at a vertex: the union of the two prisms leaves (mitered cylinders / planes)
    let both = r * r * r * (5.0 / 3.0 - PI / 2.0);
    close(assert_valid("fillet two", &fillet(&b, &[ex, ey], r).unwrap(), 2e-4), 8.0 - 2.0 * a * 2.0 + both, 2e-6, "fillet two edges");
    close(assert_valid("chamfer two", &chamfer(&b, &[ex, ey], d).unwrap(), 1e-4), 8.0 - 2.0 * d * d + d * d * d / 3.0, 2e-6, "chamfer two edges");
    // three edges at a vertex: along each edge beyond the corner cube the prism leaves; the corner cube [0, r]^3
    // keeps one octant of the ball (fillet) or the region above the three planes (chamfer: 1/4 of the cube)
    let v3 = assert_valid("fillet three", &fillet(&b, &[ex, ey, ez], r).unwrap(), 2e-4);
    close(v3, 8.0 - 3.0 * a * (2.0 - r) - r * r * r * (1.0 - PI / 6.0), 2e-6, "fillet three edges");
    let c3 = assert_valid("chamfer three", &chamfer(&b, &[ex, ey, ez], d).unwrap(), 1e-4);
    close(c3, 8.0 - 3.0 * d * d / 2.0 * (2.0 - d) - 0.75 * d * d * d, 2e-6, "chamfer three edges");
}
#[test] fn two_edges_of_a_corner_with_far_corner_too() {
    // opposite corners, two edges each: every vertex has 1, 2 or 3 blended ends
    let b = block([0.0; 3], [1.0; 3]);
    let edges: Vec<_> = b.edges.ids().filter(|e| e.0 % 2 == 0).collect();
    assert_valid("fillet half the edges", &fillet(&b, &edges, 0.3).unwrap(), 2e-4);
    assert_valid("chamfer half the edges", &chamfer(&b, &edges, 0.3).unwrap(), 1e-4);
}

/// polygon prism of height h along z
fn prism(pts: &[[f64; 2]], h: f64) -> Body {
    extrude(&Profile { o: [0.0; 3], x: X, y: Y, outer: Ring::polygon(pts), holes: vec![] }, [0.0, 0.0, h]).unwrap()
}
fn vertical_edge(b: &Body, p: [f64; 2]) -> Id<Edge> {
    edges_where(b, |u, v| (u[0] - p[0]).abs() < 1e-9 && (u[1] - p[1]).abs() < 1e-9 && (v[0] - p[0]).abs() < 1e-9 && (v[1] - p[1]).abs() < 1e-9)[0]
}
/// angle between the polygon's sides at vertex i (the turn) and whether the vertex is convex (counter-clockwise polygon)
fn turn(pts: &[[f64; 2]], i: usize) -> (f64, bool) {
    let n = pts.len();
    let (a, b, c) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
    let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
    let cr = u[0] * v[1] - u[1] * v[0];
    ((cr.abs()).atan2(u[0] * v[0] + u[1] * v[1]), cr > 0.0)
}
fn area(pts: &[[f64; 2]]) -> f64 { (0..pts.len()).map(|i| { let (p, q) = (pts[i], pts[(i + 1) % pts.len()]); p[0] * q[1] - p[1] * q[0] }).sum::<f64>() / 2.0 }

#[test] fn single_edges_at_many_angles_convex_and_concave() {
    let (h, r, d) = (1.5, 0.25, 0.3);
    let mut shapes: Vec<(String, Vec<[f64; 2]>, usize)> = vec![];
    // triangles with the angle alpha at the origin (convex), arrowheads with a reflex vertex (concave)
    for deg in [30.0f64, 60.0, 90.0, 120.0, 150.0] {
        let a = deg.to_radians();
        shapes.push((format!("convex {deg} deg"), vec![[0.0, 0.0], [5.0, 0.0], [5.0 * a.cos(), 5.0 * a.sin()]], 0));
    }
    for x0 in [1.0f64, 2.0, 3.5] { shapes.push((format!("concave tip at x={x0}"), vec![[0.0, 0.0], [5.0, -2.0], [x0, 0.0], [5.0, 2.0]], 2)); }
    for (name, pts, k) in shapes {
        let b = prism(&pts, h);
        let (th, convex) = turn(&pts, k);
        let (a0, e) = (area(&pts) * h, vertical_edge(&b, pts[k]));
        let sign = if convex { -1.0 } else { 1.0 };
        let dv_f = sign * h * r * r * ((th / 2.0).tan() - th / 2.0);
        let dv_c = sign * h * d * d * th.sin() / 2.0;
        close(assert_valid(&format!("fillet {name}"), &fillet(&b, &[e], r).unwrap(), 1e-4), a0 + dv_f, 2e-6, &format!("fillet {name}"));
        close(assert_valid(&format!("chamfer {name}"), &chamfer(&b, &[e], d).unwrap(), 1e-4), a0 + dv_c, 2e-6, &format!("chamfer {name}"));
    }
}
#[test] fn blends_ending_on_oblique_faces_have_elliptic_ends() {
    // a prism extruded along an oblique direction: its end faces are not normal to the long edges, so the fillet ends
    // in ellipses (cylinder cut by the end plane) and the chamfer in oblique lines
    let pts = [[0.0, 0.0], [5.0, 0.0], [4.0, 3.0], [0.0, 2.5]];
    let dir = [0.7, 0.4, 1.3];
    let b = extrude(&Profile { o: [0.0; 3], x: X, y: Y, outer: Ring::polygon(&pts), holes: vec![] }, dir).unwrap();
    let (r, d) = (0.3, 0.35);
    let base = area(&pts) * dir[2];
    for k in 0..4 {
        let n = |i: usize| { let (p, q) = (pts[i], pts[(i + 1) % 4]); let e = [q[0] - p[0], q[1] - p[1], 0.0]; let c = unit(cross(e, dir)); if c[0] * e[1] - c[1] * e[0] > 0.0 { c } else { mulv(c, -1.0) } };
        let (n0, n1) = (n((k + 3) % 4), n(k));
        let th = dot(n0, n1).clamp(-1.0, 1.0).acos();
        let at = |p: V, q: [f64; 2]| (p[0] - q[0]).abs() < 1e-9 && (p[1] - q[1]).abs() < 1e-9;
        let q = pts[k];
        let e = edges_where(&b, |u, v| (at(u, q) && at(v, [q[0] + dir[0], q[1] + dir[1]])) || (at(v, q) && at(u, [q[0] + dir[0], q[1] + dir[1]])))[0];
        let len = norm(dir);
        close(assert_valid(&format!("oblique fillet {k}"), &fillet(&b, &[e], r).unwrap(), 1e-4), base - r * r * ((th / 2.0).tan() - th / 2.0) * len, 2e-6, "oblique fillet");
        close(assert_valid(&format!("oblique chamfer {k}"), &chamfer(&b, &[e], d).unwrap(), 1e-4), base - d * d * th.sin() / 2.0 * len, 2e-6, "oblique chamfer");
    }
}
#[test] fn l_shaped_prism_with_concave_and_convex_edges() {
    // all vertical edges (convex and concave) and the top and bottom edges that do not touch the concave one;
    // a corner of convex and concave blended edges is outside the supported set (checked below)
    let pts = [[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [2.0, 2.0], [2.0, 4.0], [0.0, 4.0]];
    let b = prism(&pts, 1.0);
    let at = |p: V, q: [f64; 2]| (p[0] - q[0]).abs() < 1e-9 && (p[1] - q[1]).abs() < 1e-9;
    let some = edges_where(&b, |u, v| !(at(u, [2.0, 2.0]) ^ at(v, [2.0, 2.0])));
    assert_valid("fillet most", &fillet(&b, &some, 0.3).unwrap(), 1e-4);
    assert_valid("chamfer most", &chamfer(&b, &some, 0.3).unwrap(), 1e-4);
    let all: Vec<_> = b.edges.ids().collect();
    assert!(matches!(fillet(&b, &all, 0.2), Err(BlendError::Unsupported(m)) if m.contains("convex and concave")));
}
#[test] fn corner_of_oblique_faces_needs_a_setback_and_is_refused() {
    // a vertical and a top edge at a 60 degree corner: the two contact curves reach the third edge at different points
    let pts = [[0.0, 0.0], [5.0, 0.0], [2.5, 4.0]];
    let b = prism(&pts, 1.0);
    let v = vertical_edge(&b, [0.0, 0.0]);
    let top = edges_where(&b, |u, w| u[2] > 0.5 && w[2] > 0.5 && ((u[0] == 0.0 && u[1] == 0.0) || (w[0] == 0.0 && w[1] == 0.0)))[0];
    assert!(matches!(fillet(&b, &[v, top], 0.2), Err(BlendError::Unsupported(_))));
}

#[test] fn errors_are_reported_not_panicked() {
    let b = block([0.0; 3], [1.0; 3]);
    let e = cube_edge(&b, O, [1.0, -1.0, -1.0]);
    assert!(matches!(fillet(&b, &[e], 0.0), Err(BlendError::BadInput(_))));
    assert!(matches!(fillet(&b, &[e], f64::NAN), Err(BlendError::BadInput(_))));
    assert!(matches!(chamfer(&b, &[e], -1.0), Err(BlendError::BadInput(_))));
    assert!(matches!(fillet(&b, &[Id::new(999)], 0.1), Err(BlendError::BadInput(_))));
    // the whole box: contact lines of opposite edges meet at half the side
    let all: Vec<_> = b.edges.ids().collect();
    let Err(BlendError::TooLarge { max }) = fillet(&b, &all, 1.5) else { panic!("expected TooLarge") };
    assert!((max - 1.0).abs() < 1e-6, "max {max}");
    let Err(BlendError::TooLarge { max }) = chamfer(&b, &all, 1.2) else { panic!("expected TooLarge") };
    assert!((max - 1.0).abs() < 1e-6, "max {max}");
    // one edge: limited by the side faces; the result at the reported maximum (a little less) is valid
    let Err(BlendError::TooLarge { max }) = fillet(&b, &[e], 2.5) else { panic!("expected TooLarge") };
    assert!((max - 2.0).abs() < 1e-6, "max {max}");
    assert_valid("fillet at the maximum", &fillet(&b, &[e], max * (1.0 - 1e-6)).unwrap(), 2e-3);
    // a smooth edge: the seam of a cylinder; an edge in no face
    let c = cylinder([0.0; 3], 1.0, 1.0, X, Y, Z);
    let seam = c.edges.ids().find(|&i| c.edges.get(i).v[0] != c.edges.get(i).v[1]).unwrap();
    assert!(matches!(fillet(&c, &[seam], 0.1), Err(BlendError::NotTwoFaces(_))));
    assert!(fillet(&b, &[], 0.1).is_ok());
}

#[test] fn unsupported_pairs_and_smooth_edges_are_named_not_blended() {
    // a frustum: its base circle joins a plane and a cone
    let c = cone([0.0; 3], 1.0, 0.5, 1.0, X, Y, Z).unwrap();
    let circle = c.edges.ids().find(|&e| c.edges.get(e).v[0] == c.edges.get(e).v[1]).unwrap();
    let Err(BlendError::Unsupported(m)) = fillet(&c, &[circle], 0.1) else { panic!("expected Unsupported") };
    assert!(m.contains("plane") && m.contains("cone"), "{m}");
    // the meridians of a sphere join two faces of one smooth surface
    let s = sphere([0.0; 3], 1.0).unwrap();
    assert!(matches!(fillet(&s, &[Id::new(0)], 0.1), Err(BlendError::Tangent(_))));
    assert!(matches!(chamfer(&s, &[Id::new(0)], 0.1), Err(BlendError::Tangent(_))));
}
#[test] fn moved_bodies_and_repeated_calls() {
    use brep::xform::*;
    let b = rotate(&translate(&block([0.0; 3], [1.0; 3]), [3.0, -2.0, 1.0]).unwrap(), [0.5, 0.5, 0.5], [1.0, 2.0, 0.5], 0.7).unwrap();
    let edges: Vec<_> = b.edges.ids().collect();
    close(assert_valid("moved fillet", &fillet(&b, &edges, 0.2).unwrap(), 2e-4), box_fillet(2.0, 0.2), 2e-6, "moved fillet");
    close(assert_valid("moved chamfer", &chamfer(&b, &edges, 0.2).unwrap(), 1e-4), box_chamfer(2.0, 0.2), 2e-6, "moved chamfer");
    // deterministic: the same input gives the same entities in the same order
    let (x, y) = (fillet(&b, &edges, 0.2).unwrap(), fillet(&b, &edges, 0.2).unwrap());
    assert_eq!(x.stats(), y.stats());
    assert!(x.vertices.iter().zip(y.vertices.iter()).all(|((_, p), (_, q))| p.p == q.p));
    assert!(x.faces.iter().zip(y.faces.iter()).all(|((_, p), (_, q))| p.origin == q.origin && p.sense == q.sense));
}
