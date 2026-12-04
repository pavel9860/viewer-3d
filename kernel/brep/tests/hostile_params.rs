//! Degenerate, empty and non-finite parameters of the public operations: each must return a result or an error,
//! never panic or hang (the document language validates its own arguments, but the library is also called directly).
use brep::make::*;
use brep::tess::{tessellate, Opts};
use brep::topo::*;

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];
const BAD: [f64; 5] = [0.0, -1.0, f64::NAN, f64::INFINITY, 1e4];

fn mesh_all(b: &Body) { let f: Vec<_> = b.faces.ids().collect(); let _ = tessellate(b, &f, &Opts { chord: 1.0, ..Default::default() }, 2); }

#[test]
fn primitives_with_bad_sizes() {
    for &v in &BAD {
        for b in [block([0.0; 3], [v, 1.0, 1.0]), block([v, 0.0, 0.0], [1.0; 3]), cylinder([0.0; 3], v, 1.0, X, Y, Z), cylinder([0.0; 3], 1.0, v, X, Y, Z)] { mesh_all(&b); }
        let _ = sphere([0.0; 3], v);
        let _ = torus([0.0; 3], v, 1.0, X, Y, Z);
        let _ = torus([0.0; 3], 2.0, v, X, Y, Z);
        let _ = cone([0.0; 3], v, 1.0, 1.0, X, Y, Z);
        let _ = cone([0.0; 3], 1.0, v, v, X, Y, Z);
    }
    let _ = cylinder([0.0; 3], 1.0, 1.0, [0.0; 3], [0.0; 3], [0.0; 3]);
}

#[test]
fn transforms_with_bad_axes() {
    let b = block([0.0; 3], [1.0; 3]);
    for &v in &BAD {
        let _ = brep::xform::translate(&b, [v, 0.0, 0.0]);
        let _ = brep::xform::rotate(&b, [0.0; 3], [0.0; 3], v);
        let _ = brep::xform::rotate(&b, [0.0; 3], [v, 0.0, 0.0], 1.0);
    }
}

#[test]
fn blends_with_bad_radii_and_no_edges() {
    let b = block([0.0; 3], [1.0; 3]);
    let edges: Vec<_> = b.edges.ids().collect();
    for &v in &BAD { let _ = brep::blend::fillet(&b, &edges, v); let _ = brep::blend::chamfer(&b, &edges, v); }
    let _ = brep::blend::fillet(&b, &[], 0.1);
    let _ = brep::blend::fillet(&Body::default(), &[], 0.1);
}

#[test]
fn triangulation_of_degenerate_rings() {
    let nan = f64::NAN;
    for rings in [
        vec![], vec![vec![]], vec![vec![[0.0, 0.0]]], vec![vec![[0.0, 0.0], [1.0, 0.0]]], vec![vec![[0.0, 0.0]; 5]],
        vec![vec![[0.0, 0.0], [nan, 0.0], [1.0, 1.0]]], vec![vec![[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [3.0, 0.0]]],
        vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]], vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]],
        vec![vec![[0.0, 0.0], [f64::INFINITY, 0.0], [1.0, 1.0]]],
    ] { let _ = brep::tri::triangulate(&rings); }
}

#[test]
fn empty_and_degenerate_bodies() {
    let e = Body::default();
    mesh_all(&e);
    let _ = brep::check::check(&e, 5, 2);
    let _ = brep::mesh::volume(&e, &[]);
    let mut s = Body::default();
    let _ = brep::sew::sew(&mut s, 1e-6);
    let _ = brep::simplify::levels(&[], &[], &[], &[0.1], 2);
    let _ = brep::simplify::levels(&[[0.0; 3]; 3], &[[0, 1, 2]], &[0], &[f64::NAN, 0.0], 2);
}
