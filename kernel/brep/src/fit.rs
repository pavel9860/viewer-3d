//! What a writer cannot state exactly is fitted by a C1 cubic spline (Hermite data from the source's own first
//! derivatives, intervals bisected where the measured gap exceeds the tolerance) and the gap is reported; a loss
//! list names every such case.
use crate::convert::{hermite_cps, hermite_knots};
use crate::geom::*;
use crate::nurbs::{BspC, BspS, Crv};
use std::collections::BTreeMap;

/// a fitted spline and the largest distance to the source over the samples (the same parameter in both)
pub struct Fit<T> { pub s: T, pub dev: f64 }

/// the approximations a writer made: what, how many, the largest deviation (model units; 0 where none is measured)
#[derive(Default, Debug, Clone)]
pub struct Losses(pub BTreeMap<&'static str, (usize, f64)>);
impl Losses {
    pub fn add(&mut self, what: &'static str, dev: f64) { let e = self.0.entry(what).or_default(); e.0 += 1; e.1 = e.1.max(dev); }
    pub fn is_empty(&self) -> bool { self.0.is_empty() }
    pub fn max_dev(&self, what: &str) -> f64 { self.0.get(what).map_or(0.0, |e| e.1) }
}
impl std::fmt::Display for Losses {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for (k, (n, d)) in &self.0 { write!(f, "{k}: {n} (largest deviation {d:.3e}); ")?; }
        Ok(())
    }
}

/// the most nodes per direction
const MAX_NODES: usize = 600;
/// interior sample positions per interval
const AT: [f64; 4] = [0.125, 0.375, 0.625, 0.875];

/// cubic C1 spline through `c` on [t0, t1], within `tol` at the samples when the node limit allows
pub fn fit_curve(c: &dyn Crv, t0: f64, t1: f64, tol: f64) -> Fit<BspC> {
    let mut nodes: Vec<f64> = (0..=4).map(|k| t0 + (t1 - t0) * k as f64 / 4.0).collect();
    loop {
        let ev: Vec<(V, V)> = nodes.iter().map(|&t| { let e = c.ev(t); (e.0, e.1) }).collect();
        let s = BspC { p: 3, k: hermite_knots(&nodes), cp: hermite_cps(&nodes, &ev.iter().map(|e| e.0).collect::<Vec<_>>(), &ev.iter().map(|e| e.1).collect::<Vec<_>>()).iter().map(|q| [q[0], q[1], q[2], 1.0]).collect() };
        let err: Vec<f64> = nodes.windows(2).map(|w| AT.iter().map(|&f| { let t = w[0] + f * (w[1] - w[0]); norm(sub(s.point(t), c.point(t))) }).fold(0.0, f64::max)).collect();
        let bad: Vec<usize> = (0..err.len()).filter(|&i| err[i] > tol).collect();
        if bad.is_empty() || nodes.len() + bad.len() > MAX_NODES { return Fit { s, dev: err.into_iter().fold(0.0, f64::max) }; }
        for &i in bad.iter().rev() { nodes.insert(i + 1, 0.5 * (nodes[i] + nodes[i + 1])); }
    }
}

/// bicubic C1 spline over the window [u0, u1, v0, v1] of `s` (Hermite data with the twist from `ev`)
pub fn fit_surface(s: &dyn Surf, win: [f64; 4], tol: f64) -> Fit<BspS> {
    let lin = |a: f64, b: f64| (0..=4).map(|k| a + (b - a) * k as f64 / 4.0).collect::<Vec<f64>>();
    let (mut us, mut vs) = (lin(win[0], win[1]), lin(win[2], win[3]));
    loop {
        let sp = build(s, &us, &vs);
        // per cell: its largest gap; both intervals of a bad cell are split
        let mut err = vec![vec![0.0f64; vs.len() - 1]; us.len() - 1];
        for i in 0..us.len() - 1 { for j in 0..vs.len() - 1 {
            for &fu in &AT { for &fv in &AT {
                let (u, v) = (us[i] + fu * (us[i + 1] - us[i]), vs[j] + fv * (vs[j + 1] - vs[j]));
                err[i][j] = err[i][j].max(norm(sub(sp.point(u, v), s.point(u, v))));
            } }
        } }
        let bu: Vec<usize> = (0..err.len()).filter(|&i| err[i].iter().any(|&e| e > tol)).collect();
        let bv: Vec<usize> = (0..vs.len() - 1).filter(|&j| err.iter().any(|r| r[j] > tol)).collect();
        if (bu.is_empty() && bv.is_empty()) || us.len() + bu.len() > MAX_NODES || vs.len() + bv.len() > MAX_NODES {
            return Fit { s: sp, dev: err.iter().flatten().copied().fold(0.0, f64::max) };
        }
        for &i in bu.iter().rev() { us.insert(i + 1, 0.5 * (us[i] + us[i + 1])); }
        for &j in bv.iter().rev() { vs.insert(j + 1, 0.5 * (vs[j] + vs[j + 1])); }
    }
}

fn build(s: &dyn Surf, us: &[f64], vs: &[f64]) -> BspS {
    let d: Vec<Vec<D2>> = us.iter().map(|&u| vs.iter().map(|&v| s.ev(u, v)).collect()).collect();
    let col = |f: &dyn Fn(&D2) -> V, i: usize| -> Vec<V> { d[i].iter().map(f).collect() };
    // along v for every u node: the curves P(i, .) and Pu(i, .), then along u for every control index
    let cv: Vec<(Vec<V>, Vec<V>)> = (0..us.len()).map(|i| (hermite_cps(vs, &col(&|e| e.p, i), &col(&|e| e.v, i)), hermite_cps(vs, &col(&|e| e.u, i), &col(&|e| e.uv, i)))).collect();
    let nv = cv[0].0.len();
    let rows: Vec<Vec<V>> = (0..nv).map(|j| hermite_cps(us, &cv.iter().map(|c| c.0[j]).collect::<Vec<_>>(), &cv.iter().map(|c| c.1[j]).collect::<Vec<_>>())).collect();
    let cp = (0..rows[0].len()).map(|i| (0..nv).map(|j| { let q = rows[j][i]; [q[0], q[1], q[2], 1.0] }).collect()).collect();
    BspS { pu: 3, pv: 3, ku: hermite_knots(us), kv: hermite_knots(vs), cp }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::CrvKind;
    struct Wave;
    impl Surf for Wave {
        fn ev(&self, u: f64, v: f64) -> D2 {
            D2 { p: [u, v, (2.0 * u).sin() * v.cos()], u: [1.0, 0.0, 2.0 * (2.0 * u).cos() * v.cos()], v: [0.0, 1.0, -(2.0 * u).sin() * v.sin()],
                 uu: [0.0; 3], uv: [0.0, 0.0, -2.0 * (2.0 * u).cos() * v.sin()], vv: [0.0; 3] }
        }
        fn dom(&self) -> [f64; 4] { [0.0, 3.0, 0.0, 2.0] }
        fn uv_of(&self, p: V) -> [f64; 2] { [p[0], p[1]] }
        fn kind(&self) -> SurfKind<'_> { SurfKind::Opaque }
    }
    struct Helix;
    impl Crv for Helix {
        fn ev(&self, t: f64) -> (V, V, V) { ([t.cos(), t.sin(), 0.3 * t], [-t.sin(), t.cos(), 0.3], [-t.cos(), -t.sin(), 0.0]) }
        fn range(&self) -> (f64, f64) { (0.0, 9.0) }
        fn kind(&self) -> CrvKind<'_> { CrvKind::Opaque }
    }
    #[test]
    fn fits_meet_the_tolerance_at_the_samples_and_report_the_gap() {
        let f = fit_surface(&Wave, [0.0, 3.0, 0.0, 2.0], 1e-6);
        assert!(f.dev <= 1e-6, "{}", f.dev);
        // independent points, not those the fit measured
        let worst = (0..37).flat_map(|i| (0..29).map(move |j| (0.0813 + i as f64 * 0.0809, 0.0371 + j as f64 * 0.0683))).map(|(u, v)| norm(sub(f.s.point(u, v), Wave.point(u, v)))).fold(0.0, f64::max);
        assert!(worst < 5e-6, "{worst}");
        let c = fit_curve(&Helix, 0.0, 9.0, 1e-7);
        assert!(c.dev <= 1e-7);
        let worst = (0..500).map(|k| 0.01 + 0.018 * k as f64).map(|t| norm(sub(c.s.point(t), Helix.point(t)))).fold(0.0, f64::max);
        assert!(worst < 5e-7, "{worst}");
        // a tolerance the node limit cannot reach is reported, not hidden
        assert!(fit_curve(&Helix, 0.0, 9.0, 1e-30).dev > 1e-30);
    }
}
