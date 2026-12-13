//! Exact changes of representation that writers need: a conic's principal axes, a conic arc or a polyline as a
//! B-spline, the cubic spline of Hermite data.
use kcore::dmath::Det;
use crate::geom::*;
use crate::nurbs::{BspC, PolyC};
use std::f64::consts::FRAC_PI_2;

/// a conic by its principal axes: c + a cos t x + b sin t (z x x); a circle when a == b. The sense of rotation
/// (x towards z x x) is that of the conic it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axes { pub c: V, pub x: V, pub z: V, pub a: f64, pub b: f64 }
impl Axes { pub fn is_circle(&self) -> bool { self.a == self.b } }

/// principal axes of c + a cos t x + b sin t y (x, y unit, conjugate directions: not necessarily orthogonal), the
/// larger semi-axis first. An orthogonal pair keeps its directions; a circle keeps x.
pub fn conic_axes(c: V, x: V, y: V, a: f64, b: f64) -> Axes {
    let (pa, pb) = (mulv(x, a), mulv(y, b));
    let z = unit(cross(pa, pb));
    let (aa, bb, ab) = (dot(pa, pa), dot(pb, pb), dot(pa, pb));
    let orthogonal = ab.abs() <= 1e-12 * (aa * bb).sqrt();
    if orthogonal && (a - b).abs() <= 1e-12 * a.max(b) { return Axes { c, x, z, a, b: a }; }
    // an orthogonal pair keeps its axes (swapped when the second is longer); else t0 turns the parameter to the
    // axes: tan 2 t0 = 2 A.B / (|A|^2 - |B|^2)
    let (p, q) = if orthogonal { if aa >= bb { (pa, pb) } else { (pb, mulv(pa, -1.0)) } } else {
        let (s, k) = (0.5 * (2.0 * ab).datan2(aa - bb)).dsin_cos();
        (addv(mulv(pa, k), mulv(pb, s)), addv(mulv(pb, k), mulv(pa, -s)))
    };
    Axes { c, x: unit(p), z, a: norm(p), b: norm(q) }
}

/// homogeneous control points [w x, w y, w z, w] of the rational quadratic arc t in [t0, t1] (t1 > t0) of
/// c + A cos t + B sin t, in segments of at most a quarter turn; knots are the angle from t0 at the segment ends
pub fn conic_arc(c: V, a: V, b: V, t0: f64, t1: f64) -> BspC {
    let n = (((t1 - t0) / FRAC_PI_2 - 1e-9).ceil() as usize).max(1);
    let th = (t1 - t0) / n as f64;
    let w = (0.5 * th).dcos();
    let at = |t: f64, s: f64| { let q = addv(c, addv(mulv(a, t.dcos() * s), mulv(b, t.dsin() * s))); [q[0], q[1], q[2]] };
    let mut cp = vec![];
    let hom = |q: V, w: f64| [q[0] * w, q[1] * w, q[2] * w, w];
    cp.push(hom(at(t0, 1.0), 1.0));
    for i in 0..n {
        // the middle control point lies on the tangents' crossing, 1 / cos(th/2) out, with weight cos(th/2)
        cp.push(hom(at(t0 + th * (i as f64 + 0.5), 1.0 / w), w));
        cp.push(hom(at(t0 + th * (i + 1) as f64, 1.0), 1.0));
    }
    let mut k = vec![0.0; 3];
    for i in 1..n { k.extend([th * i as f64; 2]); }
    k.extend([th * n as f64; 3]);
    BspC { p: 2, k, cp }
}

/// the polyline as a degree-1 B-spline with its arc-length parameters as knots
/// the point of a homogeneous pole
pub fn euclid(q: &[f64; 4]) -> V { [q[0] / q[3], q[1] / q[3], q[2] / q[3]] }

pub fn polyline_spline(p: &PolyC) -> BspC {
    let mut k = vec![p.s[0]];
    k.extend(p.s.iter().copied());
    k.push(p.s[p.s.len() - 1]);
    BspC { p: 1, k, cp: p.p.iter().map(|q| [q[0], q[1], q[2], 1.0]).collect() }
}

/// control points of the cubic C1 spline with the given values and derivatives at the nodes (knots: end nodes four
/// times, interior ones twice): the Bezier points of each Hermite segment
pub fn hermite_cps(nodes: &[f64], p: &[V], d: &[V]) -> Vec<V> {
    let n = nodes.len();
    let mut q = vec![p[0]];
    for i in 0..n - 1 {
        let h = (nodes[i + 1] - nodes[i]) / 3.0;
        q.push(addv(p[i], mulv(d[i], h)));
        q.push(sub(p[i + 1], mulv(d[i + 1], h)));
    }
    q.push(p[n - 1]);
    q
}
/// knot vector of `hermite_cps`
pub fn hermite_knots(nodes: &[f64]) -> Vec<f64> {
    let n = nodes.len();
    let mut k = vec![nodes[0]; 4];
    for &x in &nodes[1..n - 1] { k.extend([x, x]); }
    k.extend([nodes[n - 1]; 4]);
    k
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::Crv;
    #[test]
    fn arc_and_axes_describe_the_same_conic() {
        // an ellipse by non-orthogonal conjugate diameters
        let (c, x, y, a, b) = ([1.0, 2.0, 3.0], unit([1.0, 0.2, 0.0]), unit([0.3, 1.0, 0.5]), 2.0, 1.2);
        let ax = conic_axes(c, x, y, a, b);
        assert!(ax.a >= ax.b && (norm(ax.x) - 1.0).abs() < 1e-14);
        let arc = conic_arc(c, mulv(x, a), mulv(y, b), 0.4, 5.5);
        let y2 = cross(ax.z, ax.x);
        for k in 0..=40 {
            let t = 0.4 + 5.1 * k as f64 / 40.0;
            let p = addv(c, addv(mulv(x, a * t.dcos()), mulv(y, b * t.dsin())));
            // on the principal-axes ellipse
            let q = sub(p, c);
            let e = (dot(q, ax.x) / ax.a).powi(2) + (dot(q, y2) / ax.b).powi(2) - 1.0;
            assert!(e.abs() < 1e-12, "{e}");
            assert!(dot(q, ax.z).abs() < 1e-12);
        }
        let (r0, r1) = arc.range();
        assert!((r1 - r0 - 5.1).abs() < 1e-12);
        for k in 0..=40 {
            let s = r0 + (r1 - r0) * k as f64 / 40.0;
            let (q, _, _) = arc.ev(s);
            let d = sub(q, c);
            let e = (dot(d, ax.x) / ax.a).powi(2) + (dot(d, y2) / ax.b).powi(2) - 1.0;
            assert!(e.abs() < 1e-12, "arc point {k}: {e}");
        }
        // a circle keeps its x, and the turn of an orthogonal pair is kept
        let circ = conic_axes([0.0; 3], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], 3.0, 3.0);
        assert!(circ.is_circle() && circ.x == [0.0, 1.0, 0.0] && circ.z == [0.0, 0.0, 1.0]);
        let ell = conic_axes([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0, 2.0);
        assert!(ell.a == 2.0 && ell.b == 1.0 && ell.x == [0.0, 1.0, 0.0] && ell.z == [0.0, 0.0, 1.0]);
    }
}
