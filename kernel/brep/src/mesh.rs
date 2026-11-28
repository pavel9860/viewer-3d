//! Exact-surface integrals (enclosed volume, area) over faces triangulated in parameter space.
use crate::geom::*;
use crate::topo::*;
use crate::trim::{area, Trim, P2};


/// relative accuracy of the exact integrals (per face)
const REL: f64 = 1e-8;

/// integrand over the parameter plane, from the surface point and derivatives
type Integrand = fn(&D2) -> f64;
/// volume element: (1/3) p . (Su x Sv) (divergence theorem)
fn dvol(d: &D2) -> f64 { dot(d.p, cross(d.u, d.v)) / 3.0 }
/// area element: |Su x Sv|
fn darea(d: &D2) -> f64 { norm(cross(d.u, d.v)) }

/// degree-5 Dunavant rule for ∫∫ g over a UV triangle (signed by its UV orientation)
fn rule(s: &dyn Surf, g: Integrand, a: P2, b: P2, c: P2) -> f64 {
    const R: [(f64, f64, f64); 7] = [
        (1.0 / 3.0, 1.0 / 3.0, 0.225),
        (0.059715871789770, 0.470142064105115, 0.132394152788506), (0.470142064105115, 0.059715871789770, 0.132394152788506), (0.470142064105115, 0.470142064105115, 0.132394152788506),
        (0.797426985353087, 0.101286507323456, 0.125939180544827), (0.101286507323456, 0.797426985353087, 0.125939180544827), (0.101286507323456, 0.101286507323456, 0.125939180544827),
    ];
    let jac = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0;
    R.iter().map(|&(l1, l2, w)| {
        let l3 = 1.0 - l1 - l2;
        let d = s.ev(l1 * a[0] + l2 * b[0] + l3 * c[0], l1 * a[1] + l2 * b[1] + l3 * c[1]);
        w * g(&d)
    }).sum::<f64>() * jac
}
/// a quadrature cell: its triangle, the integral as the sum of its 4 children's rules, and the error estimate
/// (that sum against the cell's own rule)
struct Cell { t: [P2; 3], value: f64, err: f64 }
impl PartialEq for Cell { fn eq(&self, o: &Self) -> bool { self.err == o.err } }
impl Eq for Cell {}
impl PartialOrd for Cell { fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(o)) } }
impl Ord for Cell { fn cmp(&self, o: &Self) -> std::cmp::Ordering { self.err.total_cmp(&o.err) } }

/// the 4 children of a triangle (corners and edge midpoints)
fn split(t: [P2; 3]) -> [[P2; 3]; 4] {
    let m = |p: P2, q: P2| [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
    let [a, b, c] = t;
    let (ab, bc, ca) = (m(a, b), m(b, c), m(c, a));
    [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]
}

fn cell(s: &dyn Surf, g: Integrand, t: [P2; 3], whole: f64) -> Cell {
    let value: f64 = split(t).iter().map(|k| rule(s, g, k[0], k[1], k[2])).sum();
    Cell { t, value, err: (value - whole).abs() }
}

/// global adaptive quadrature over the triangles of one face (as QUADPACK's qag in two dimensions): the cell with
/// the largest error estimate is split until the face's total estimate is within `REL` of its magnitude, or the
/// split budget runs out. The budget bounds the work where the integrand is not smooth (a singular point, a
/// trimmed corner), where a per-cell local test never passes
fn integrate(s: &dyn Surf, g: Integrand, tris: &[[P2; 3]]) -> f64 {
    const SPLITS: usize = 1024;
    let mut heap: std::collections::BinaryHeap<Cell> = tris.iter().map(|&t| cell(s, g, t, rule(s, g, t[0], t[1], t[2]))).collect();
    let mag = heap.iter().map(|c| c.value.abs()).sum::<f64>();
    let mut err: f64 = heap.iter().map(|c| c.err).sum();
    for _ in 0..SPLITS {
        if err <= REL * mag { break; }
        let Some(worst) = heap.pop() else { break };
        err -= worst.err;
        for k in split(worst.t) {
            let c = cell(s, g, k, rule(s, g, k[0], k[1], k[2]));
            err += c.err;
            heap.push(c);
        }
    }
    heap.iter().map(|c| c.value).sum()
}

pub fn face_trim(b: &Body, f: Id<Face>) -> Trim {
    let fc = b.faces.get(f);
    Trim::new(b, fc.surface.as_ref(), fc.sense, &b.face_loops(f))
}

/// volume enclosed by a face set (divergence theorem); also reports faces whose triangulation lost area
pub fn volume(b: &Body, faces: &[Id<Face>]) -> (f64, usize) { integral(b, faces, dvol, false) }

/// area of a face set; also reports faces whose triangulation lost area
pub fn area_of(b: &Body, faces: &[Id<Face>]) -> (f64, usize) { integral(b, faces, darea, true) }

/// ∫∫ g over the faces' trimmed parameter regions; `unsigned`: each face's integral taken positive (the UV
/// orientation of a reversed face is mirrored)
fn integral(b: &Body, faces: &[Id<Face>], g: Integrand, unsigned: bool) -> (f64, usize) {
    let mut bad = 0;
    let v = faces.iter().map(|&f| {
        let t = face_trim(b, f);
        let s = b.faces.get(f).surface.as_ref();
        let polys = t.polygons();
        let (outer, holes): (Vec<&Vec<P2>>, Vec<&Vec<P2>>) = polys.iter().partition(|p| area(p) > 0.0);
        let mut sum = 0.0;
        for o in outer {
            let hs: Vec<Vec<P2>> = holes.iter().filter(|h| crate::trim::in_poly(h[0], o)).map(|h| h.to_vec()).collect();
            let rings: Vec<Vec<P2>> = std::iter::once(o.to_vec()).chain(hs.iter().cloned()).collect();
            let (pts, tris) = crate::tri::triangulate(&rings);
            let want = area(o) + hs.iter().map(|h| area(h)).sum::<f64>();
            let got: f64 = tris.iter().map(|t| area(&[pts[t[0]], pts[t[1]], pts[t[2]]])).sum();
            if (got - want).abs() > 1e-9 * want.abs().max(1e-12) {
                bad += 1;
                if let Ok(d) = std::env::var("BREP_DUMP") { let _ = std::fs::write(format!("{d}/face{}.txt", b.faces.get(f).origin.src), std::iter::once(o).chain(hs.iter()).map(|r| r.iter().map(|q| format!("{} {}", q[0], q[1])).collect::<Vec<_>>().join(";")).collect::<Vec<_>>().join("\n")); }
                if crate::debug("mesh") { eprintln!("triangulation lost area: face src {} outer {} pts, {} holes, area {want:.3e} got {got:.3e}", b.faces.get(f).origin.src, o.len(), hs.len()); }
            }
            let cells: Vec<[P2; 3]> = tris.iter().map(|tr| [t.raw(pts[tr[0]]), t.raw(pts[tr[1]]), t.raw(pts[tr[2]])]).collect();
            sum += integrate(s, g, &cells);
        }
        if unsigned { sum.abs() } else { sum }
    }).sum();
    (v, bad)
}
