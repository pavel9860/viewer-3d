//! Shared checks for the `blend_*` suites: validator, watertight tessellation, volume.
#![allow(dead_code)]
use brep::geom::*;
use brep::tess::{mesh_volume, open_edges, tessellate, Opts};
use brep::topo::*;

pub const PI: f64 = std::f64::consts::PI;
pub const X: V = [1.0, 0.0, 0.0];
pub const Y: V = [0.0, 1.0, 0.0];
pub const Z: V = [0.0, 0.0, 1.0];

/// the edges whose two end points are both on the given side of a plane test
pub fn edges_where(b: &Body, f: impl Fn(V, V) -> bool) -> Vec<Id<Edge>> {
    b.edges.iter().filter(|(_, e)| f(b.vertices.get(e.v[0]).p, b.vertices.get(e.v[1]).p)).map(|(i, _)| i).collect()
}

#[derive(Debug)]
pub struct Row { pub violations: usize, pub open: (usize, usize), pub volume: f64, pub exact: f64, pub lost: usize, pub empty: usize, pub coarse: usize }

/// validates the body, tessellates it at `chord` (all faces, 1 thread) and returns the mesh volume
pub fn verify(name: &str, b: &Body, chord: f64) -> Row {
    let r = brep::check::check(b, 9, 1);
    let faces: Vec<Id<Face>> = b.shell_faces().collect();
    let (m, st) = tessellate(b, &faces, &Opts { chord, ..Default::default() }, 1);
    let t = std::time::Instant::now();
    let (exact, lost) = brep::mesh::volume(b, &faces);
    let row = Row { violations: r.violations(), open: open_edges(&m), volume: mesh_volume(&m), exact, lost, empty: st.empty, coarse: st.coarse };
    eprintln!("{name}: {} faces, check {r:?}\n  exact volume {exact:.12} (lost {lost}, {:?}) mesh volume {:.9} open {:?} tris {} empty {} coarse {}", faces.len(), t.elapsed(), row.volume, row.open, m.tri.len(), st.empty, st.coarse);
    row
}

/// the body is valid and watertight and its mesh meets the chord; returns the exact volume
pub fn assert_valid(name: &str, b: &Body, chord: f64) -> f64 { assert_valid_with(name, b, chord, true) }
/// as `assert_valid`; `fine = false` accepts faces the mesher reports as not converged to the chord (the mesh
/// is still closed and its volume is compared with the exact one)
pub fn assert_valid_with(name: &str, b: &Body, chord: f64, fine: bool) -> f64 {
    let mut r = verify(name, b, chord);
    if !fine { r.coarse = 0; }
    assert_eq!(r.violations, 0, "{name}: check violations");
    assert_eq!(r.open, (0, 0), "{name}: open or non-manifold mesh edges");
    assert_eq!((r.empty, r.coarse, r.lost), (0, 0, 0), "{name}: faces without triangles, too coarse, or losing area");
    assert!((r.volume - r.exact).abs() <= 1e-3 * r.exact.abs(), "{name}: mesh volume {} far from exact {}", r.volume, r.exact);
    r.exact
}
