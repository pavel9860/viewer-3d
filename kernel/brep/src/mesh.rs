//! Exact-surface integrals (enclosed volume, area) over faces triangulated in parameter space.
use kcore::dmath::Det;
use crate::geom::*;
use crate::topo::*;
use crate::trim::{Trim, P2};


/// relative accuracy of the exact integrals (per face)
const REL: f64 = 1e-13;

/// integrand over the parameter plane, from the surface point and derivatives
type Integrand<'a> = &'a (dyn Fn(&D2) -> f64 + Sync);
/// area element: |Su x Sv|
fn darea(d: &D2) -> f64 { norm(cross(d.u, d.v)) }

/// 10-point Gauss-Legendre nodes and weights on [-1, 1] (positive half)
const GL: [(f64, f64); 5] = [
    (0.1488743389816312, 0.2955242247147529), (0.4333953941292472, 0.2692667193099963), (0.6794095682990244, 0.219_086_362_515_982),
    (0.8650633666889845, 0.1494513491505806), (0.9739065285171717, 0.0666713443086881),
];
fn gauss(f: &dyn Fn(f64) -> f64, a: f64, b: f64) -> f64 {
    let (m, h) = (0.5 * (a + b), 0.5 * (b - a));
    h * GL.iter().map(|&(x, w)| w * (f(m - h * x) + f(m + h * x))).sum::<f64>()
}
/// Gauss rules a face may spend (outer and inner integrals together): bounds the work where the integrand is not
/// smooth; a face that runs out is reported
const BUDGET: usize = 20_000;
/// adaptive Gauss-Legendre: an interval is halved while its halves' sum differs from its own rule by more than `tol`
/// (absolute, shared out over the halves), to depth 18 or until the face's budget `left` is spent
fn adapt(f: &dyn Fn(f64) -> f64, a: f64, b: f64, whole: f64, tol: f64, depth: u32, left: &std::cell::Cell<usize>) -> f64 {
    let m = 0.5 * (a + b);
    let (l, r) = (gauss(f, a, m), gauss(f, m, b));
    left.set(left.get().saturating_sub(2));
    if (l + r - whole).abs() <= tol { return l + r; }
    if depth >= 18 || left.get() == 0 { left.set(0); return l + r; }
    adapt(f, a, m, l, 0.5 * tol, depth + 1, left) + adapt(f, m, b, r, 0.5 * tol, depth + 1, left)
}
/// ∫_a^b f to `rel` of the larger of |result| and `floor`
fn quad(f: &dyn Fn(f64) -> f64, a: f64, b: f64, rel: f64, floor: f64, left: &std::cell::Cell<usize>) -> f64 {
    if a == b { return 0.0; }
    let w = gauss(f, a, b);
    adapt(f, a, b, w, rel * w.abs().max(floor), 0, left)
}

/// tolerances of a face's edges
fn l_edges(b: &Body, f: Id<Face>) -> impl Iterator<Item = f64> + '_ { b.face_loops(f).into_iter().flatten().map(move |(e, _)| b.edges.get(e).tol) }

/// a face's trim for the boundary integrals: its samples are only seeds (the UV path is the exact curve mapped next
/// to them), so they are spaced to 1e-4 of the face's size; the trim's default absolute sag (1e-5 model units) gave
/// thousands of samples per edge on a part in millimetres
fn integral_trim(b: &Body, f: Id<Face>) -> Trim {
    let loops = b.face_loops(f);
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for &(e, _) in loops.iter().flatten() {
        for v in b.edges.get(e).v { let p = b.vertices.get(v).p; for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
    }
    let size = (0..3).map(|k| (hi[k] - lo[k]).max(0.0)).fold(0.0f64, |a, x| a.dhypot(x));
    let fc = b.faces.get(f);
    let sag = if size > 0.0 { 1e-4 * size } else { crate::trim::SAG };
    Trim::with_edge_sag(b, fc.surface.as_ref(), fc.sense, &loops, &|_| sag)
}

pub fn face_trim(b: &Body, f: Id<Face>) -> Trim {
    let fc = b.faces.get(f);
    Trim::new(b, fc.surface.as_ref(), fc.sense, &b.face_loops(f))
}

/// volume enclosed by a closed face set (divergence theorem, (1/3) ∮ (p - c) . n dA); also reports faces whose
/// boundary could not be integrated. Any c gives the same volume for a closed set; c is the mean of the faces'
/// boundary points, so the faces' terms do not cancel: from a far origin each face's term is large and their small
/// sum would carry each face's relative error times that size
pub fn volume(b: &Body, faces: &[Id<Face>]) -> (f64, usize) {
    let trims = trims_of(b, faces);
    let (mut c, mut n) = ([0.0; 3], 0.0);
    for t in &trims {
        for it in t.loops.iter().flatten() { for p in &it.p { c = addv(c, *p); n += 1.0; } }
    }
    let c = if n > 0.0 { mulv(c, 1.0 / n) } else { c };
    integral(b, faces, trims, &|d: &D2| dot(sub(d.p, c), cross(d.u, d.v)) / 3.0, false)
}

/// area of a face set; also reports faces whose boundary could not be integrated
pub fn area_of(b: &Body, faces: &[Id<Face>]) -> (f64, usize) { integral(b, faces, trims_of(b, faces), &darea, true) }

/// the faces' trims, built in parallel
fn trims_of(b: &Body, faces: &[Id<Face>]) -> Vec<Trim> { crate::par::map(faces.len(), crate::par::WORKERS, |i| integral_trim(b, faces[i])) }

/// ∫∫ g over each face's trimmed parameter region, by Green's theorem along its exact boundary: ∫∫ g du dv =
/// ∮ G dv, G(u, v) = ∫_{u*}^{u} g(s, v) ds, in the trim's normalized UV (u mirrored on reversed faces, g's sign with
/// it). The boundary is each edge's own curve, mapped to UV next to the trim's samples (continuous across seams),
/// with dv/dt from the surface's derivatives; pole lines (one vertex, two UV points) are straight UV segments.
/// Both integrals are adaptive Gauss-Legendre, so smooth faces converge to ~1e-13 with a few hundred evaluations,
/// against a 2D quadrature over the region. `unsigned`: each face's integral taken positive
fn integral(b: &Body, faces: &[Id<Face>], trims: Vec<Trim>, g: Integrand, unsigned: bool) -> (f64, usize) {
    // faces are independent; the per-face results are added in face order, so the bits do not depend on the workers
    let per = crate::par::map(faces.len(), crate::par::WORKERS, |i| {
        let (f, t) = (faces[i], &trims[i]);
        let mut bad = 0;
        let s = b.faces.get(f).surface.as_ref();
        if t.loops.is_empty() { return (0.0, 1); }
        let left = std::cell::Cell::new(BUDGET);
        let gq = |q: P2| { let r = t.raw(q); t.sg * g(&s.ev(r[0], r[1])) };
        // the floor for relative accuracy, from the face's geometry (not from g, which may vanish on the whole face:
        // a plane through the volume's reference point): its UV box times the largest area element at the samples,
        // times its 3D extent
        let uref = 0.5 * (t.bb[0] + t.bb[1]);
        let area_uv = ((t.bb[1] - t.bb[0]) * (t.bb[3] - t.bb[2])).abs().max(1e-300);
        let jmax = t.loops.iter().flatten().flat_map(|it| it.uv.iter()).map(|&q| { let r = t.raw(q); darea(&s.ev(r[0], r[1])) }).fold(0.0, f64::max);
        let pts: Vec<V> = t.loops.iter().flatten().flat_map(|it| it.p.iter().copied()).collect();
        let ext = (0..3).map(|k| { let (lo, hi) = pts.iter().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p[k]), h.max(p[k]))); (hi - lo).max(0.0) }).fold(0.0f64, |a, x| a.dhypot(x));
        let floor = (jmax * area_uv * ext).max(1e-300);
        // the accuracy the face's data supports: its edges lie on its surface only within the B-rep tolerances
        // (STEP faces: edge curves a few 1e-6 off), so the boundary integrand carries that much noise; integrating
        // below it only spends the budget
        let gtol = l_edges(b, f).fold(b.faces.get(f).tol, f64::max);
        let rel = REL.max(gtol / ext.max(1e-300));
        // G(q) = ∫_{u*}^{q0} g(s, q1) ds
        // a fixed rule (10-point Gauss between u* and q0, scaling with q0, exact to degree 19): G must be a smooth
        // function of q for the outer adaptive integral to converge; an adaptive inner rule changes its subdivision as
        // q moves, and its result jumps by its tolerance
        let big = |q: P2| gauss(&|x: f64| gq([x, q[1]]), uref, q[0]);
        // ∮ G dv along a straight UV segment
        let line = |a: P2, c: P2| if a[1] == c[1] { 0.0 } else { (c[1] - a[1]) * quad(&|l: f64| big([a[0] + l * (c[0] - a[0]), a[1] + l * (c[1] - a[1])]), 0.0, 1.0, rel, floor / (c[1] - a[1]).abs(), &left) };
        let mut sum = 0.0;
        let mut open = false;
        for l in &t.loops {
            for (i, it) in l.iter().enumerate() {
                let next = &l[(i + 1) % l.len()];
                let ed = b.edges.get(it.e);
                sum += match &ed.curve {
                    Some(crv) if it.t.len() >= 2 => {
                        // UV of the curve at parameter x: next to the trim's sample nearest in parameter
                        // the sample nearest in parameter (the parameters run monotonically along the edge use)
                        let up = it.t[it.t.len() - 1] >= it.t[0];
                        let near = |x: f64| {
                            let k = it.t.partition_point(|&s| if up { s < x } else { s > x });
                            let k = if k == 0 { 0 } else if k >= it.t.len() { it.t.len() - 1 } else if (it.t[k] - x).abs() < (it.t[k - 1] - x).abs() { k } else { k - 1 };
                            it.uv[k]
                        };
                        // the UV path integrated: the curve's points mapped next to the trim's samples
                        let path = |x: f64| { let n0 = near(x); t.unwrap(Some(n0), t.uv_near(s, crv.point(x), Some(n0))) };
                        let (t0, t1) = (it.t[0], it.t[it.t.len() - 1]);
                        let h = 1e-6 * (t1 - t0).abs().max(1e-300);
                        // dv/dt: from the curve's tangent through the surface's Jacobian ([Su Sv] (du, dv) = C' in least
                        // squares: the tangent's part in the tangent plane, the derivative of the projected path to first
                        // order) where the Jacobian is well conditioned and the tangent lies nearly in the tangent plane
                        // (edges off their surface by the tolerance tilt it by far less than 1e-2); else from the path
                        // itself (near a singular point, or on a face smaller than the tolerance, where the edge's
                        // off-surface components blow up through the Jacobian)
                        // the Jacobian route needs a tangent continuous along the curve: a polyline's chord directions
                        // are not the derivative of its projected path
                        let smooth = crv.smooth();
                        let dvdt = |x: f64| {
                            let (p, d, _) = crv.ev(x);
                            let n0 = near(x);
                            let q = t.unwrap(Some(n0), t.uv_near(s, p, Some(n0)));
                            let r = t.raw(q);
                            let e = s.ev(r[0], r[1]);
                            let (a11, a12, a22) = (dot(e.u, e.u), dot(e.u, e.v), dot(e.v, e.v));
                            let (b1, b2) = (dot(e.u, d), dot(e.v, d));
                            let det = a11 * a22 - a12 * a12;
                            let (du, dv) = if det > 0.0 { ((a22 * b1 - a12 * b2) / det, (a11 * b2 - a12 * b1) / det) } else { (0.0, 0.0) };
                            let off = norm(sub(d, addv(mulv(e.u, du), mulv(e.v, dv))));
                            let dv = if smooth && det > 1e-8 * a11 * a22 && off <= 1e-2 * norm(d) { dv } else { (path(x + h)[1] - path(x - h)[1]) / (2.0 * h) };
                            big(q) * dv
                        };
                        // a curve whose tangent jumps (a polyline) is integrated piece by piece between its breakpoints:
                        // across a kink the adaptive rule would subdivide down to its floor and run out of budget
                        let pieces = if smooth { vec![t0, t1] } else { crv.breaks(t0, t1).unwrap_or_else(|| vec![t0, t1]) };
                        pieces.windows(2).map(|w| quad(&dvdt, w[0], w[1], rel, floor, &left)).sum::<f64>()
                    }
                    // no curve (a degenerate edge): its samples as straight UV segments
                    _ => it.uv.windows(2).map(|w| line(w[0], w[1])).sum(),
                };
                // to the next edge's start: a jump of whole periods is the seam (one point of the surface, no
                // boundary); any other jump is a pole line (one point, two parameter values), a straight UV segment
                let (e, f0) = (it.uv[it.uv.len() - 1], next.uv[0]);
                let seam = (0..2).all(|k| {
                    let d = f0[k] - e[k];
                    if t.per[k] > 0.0 { (d / t.per[k] - (d / t.per[k]).round()).abs() <= 1e-9 } else { d.abs() <= 1e-12 * (1.0 + e[k].abs()) }
                });
                if !seam {
                    // a pole line joins two parameter points of one surface point; between different points the loop
                    // is open (bad input): the face is not integrated
                    let (re, rf) = (t.raw(e), t.raw(f0));
                    if norm(sub(s.ev(re[0], re[1]).p, s.ev(rf[0], rf[1]).p)) > 1e3 * gtol.max(1e-12 * ext) { open = true; break; }
                    sum += line(e, f0);
                }
            }
        }
        if open { return (0.0, 1); }
        if left.get() == 0 { bad += 1; }
        (if unsigned { sum.abs() } else { sum }, bad)
    });
    (per.iter().map(|r| r.0).sum(), per.iter().map(|r| r.1).sum())
}
