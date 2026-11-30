//! Shared checks for the `make_*` suites: validator, exact volume and area, tessellation.
#![allow(dead_code)]
use brep::geom::*;
use brep::tess::{mesh_volume, open_edges, tessellate, Opts};
use brep::topo::*;
use brep::trim::area;

pub const PI: f64 = std::f64::consts::PI;
pub const X: V = [1.0, 0.0, 0.0];
pub const Y: V = [0.0, 1.0, 0.0];
pub const Z: V = [0.0, 0.0, 1.0];

/// surface area: ∫∫ |Su × Sv| over every face's parameter-space triangulation (degree-5 rule, 3 levels of 4-fold splits)
pub fn surface_area(b: &Body) -> f64 {
    const R: [(f64, f64, f64); 7] = [
        (1.0 / 3.0, 1.0 / 3.0, 0.225),
        (0.059715871789770, 0.470142064105115, 0.132394152788506), (0.470142064105115, 0.059715871789770, 0.132394152788506), (0.470142064105115, 0.470142064105115, 0.132394152788506),
        (0.797426985353087, 0.101286507323456, 0.125939180544827), (0.101286507323456, 0.797426985353087, 0.125939180544827), (0.101286507323456, 0.101286507323456, 0.125939180544827)];
    fn tri(s: &dyn Surf, t: [[f64; 2]; 3], depth: u32) -> f64 {
        if depth > 0 {
            let m = |p: [f64; 2], q: [f64; 2]| [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
            let (ab, bc, ca) = (m(t[0], t[1]), m(t[1], t[2]), m(t[2], t[0]));
            return [[t[0], ab, ca], [ab, t[1], bc], [ca, bc, t[2]], [ab, bc, ca]].iter().map(|k| tri(s, *k, depth - 1)).sum();
        }
        let jac = ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[1][1] - t[0][1]) * (t[2][0] - t[0][0])).abs() / 2.0;
        R.iter().map(|&(l1, l2, w)| { let l3 = 1.0 - l1 - l2; let d = s.ev(l1 * t[0][0] + l2 * t[1][0] + l3 * t[2][0], l1 * t[0][1] + l2 * t[1][1] + l3 * t[2][1]); w * norm(cross(d.u, d.v)) }).sum::<f64>() * jac
    }
    b.faces.ids().map(|f| {
        let tr = brep::mesh::face_trim(b, f);
        let s = b.faces.get(f).surface.as_ref();
        let polys = tr.polygons();
        let (outer, holes): (Vec<_>, Vec<_>) = polys.iter().partition(|p| area(p) > 0.0);
        outer.iter().map(|o| {
            let hs: Vec<Vec<[f64; 2]>> = holes.iter().filter(|h| brep::trim::in_poly(h[0], o)).map(|h| h.to_vec()).collect();
            let rings: Vec<Vec<[f64; 2]>> = std::iter::once(o.to_vec()).chain(hs).collect();
            let (pts, ts) = brep::tri::triangulate(&rings);
            ts.iter().map(|t| tri(s, [tr.raw(pts[t[0]]), tr.raw(pts[t[1]]), tr.raw(pts[t[2]])], 3)).sum::<f64>()
        }).sum::<f64>()
    }).sum()
}

#[derive(Debug)]
pub struct Row { pub violations: usize, pub vol: f64, pub area: f64, pub open: (usize, usize), pub mesh_vol: f64, pub tris: usize, pub lost: usize, pub coarse: usize, pub empty: usize }

/// checks a body against its closed-form volume and area; tessellates at `chord`
pub fn verify(name: &str, b: &Body, vol: f64, area: f64, chord: f64) -> Row {
    let t0 = std::time::Instant::now();
    let r = brep::check::check(b, 9, 1);
    let faces: Vec<Id<Face>> = b.faces.ids().collect();
    let (v, lost) = brep::mesh::volume(b, &faces);
    let t1 = t0.elapsed();
    let a = surface_area(b);
    let t2 = t0.elapsed();
    let (m, st) = tessellate(b, &faces, &Opts { chord, ..Default::default() }, 1);
    eprintln!("  times: check+volume {t1:?}, area {:?}, tessellation {:?}", t2 - t1, t0.elapsed() - t2);
    let row = Row { violations: r.violations(), vol: v, area: a, open: open_edges(&m), mesh_vol: mesh_volume(&m), tris: m.tri.len(), lost, coarse: st.coarse, empty: st.empty };
    eprintln!("{name}: {r:?}\n  vol {v:.12} exact {vol:.12} rel {:.1e} | area {a:.12} exact {area:.12} rel {:.1e} | mesh vol rel {:.1e} (chord bound {:.1e}) open {:?} tris {} lost {lost} coarse {} empty {}",
        (v - vol).abs() / vol, (a - area).abs() / area, (row.mesh_vol - vol).abs() / vol, chord * area / vol, row.open, row.tris, st.coarse, st.empty);
    row
}
/// asserts every property the suites share
pub fn assert_ok(name: &str, b: &Body, vol: f64, area: f64, chord: f64) { assert_tol(name, b, vol, area, chord, 1e-9) }
/// as `assert_ok` with the relative tolerance of volume and area (the reference area here is a fixed-order quadrature over
/// the face triangulation, so its error depends on the triangulation's shape; the exact integrals are checked to 1e-11
/// at every scale in tess_scale_seam.rs)
pub fn assert_tol(name: &str, b: &Body, vol: f64, area: f64, chord: f64, tol: f64) {
    let r = verify(name, b, vol, area, chord);
    assert_eq!(r.violations, 0, "{name}: checker violations");
    assert_eq!(r.lost, 0, "{name}: faces that lost area in triangulation");
    assert!((r.vol - vol).abs() <= tol * vol, "{name}: volume {} vs {vol}", r.vol);
    assert!((r.area - area).abs() <= tol * area, "{name}: area {} vs {area}", r.area);
    assert_eq!((r.open, r.coarse, r.empty), ((0, 0), 0, 0), "{name}: mesh not closed / coarse / empty faces");
    // the mesh follows the surface within the chord: its volume differs from the exact one by at most area * chord
    assert!((r.mesh_vol - vol).abs() <= area * chord, "{name}: mesh volume {} vs {vol}", r.mesh_vol);
    assert!(r.tris < 12000, "{name}: {} triangles at chord {chord} (runaway refinement)", r.tris);
}
