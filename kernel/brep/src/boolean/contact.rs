//! Where a curve meets a surface or another curve: closed forms for lines and circles, damped Gauss-Newton otherwise.
use kcore::dmath::Det;
use super::*;

/// where a line meets a plane, cylinder or sphere in closed form: the root nearest `t0` of the quadratic in the line
/// parameter (a touching line has a double root, -B / 2A, which a Newton solve finds only to the square root of its
/// tolerance). None for other curves or surfaces, a line parallel to the plane or along the cylinder, or no meeting.
pub(super) fn line_surface(c: &dyn Crv, s: &dyn Surf, t0: f64) -> Option<(f64, f64)> {
    let crate::nurbs::Form::Line { o, d } = c.form()? else { return None };
    // a t^2 + b t + cc = rho^2 - r^2 along the line (rho: distance from the centre or axis); at the closest approach
    // rho - r within the tolerance is a touch
    let roots = |a: f64, b: f64, cc: f64, r: f64| -> Option<Vec<f64>> {
        if a <= 1e-24 * dot(d, d) { return None; }
        let tm = -b / (2.0 * a);
        let gap = cc - b * b / (4.0 * a);
        let off = gap / (r + (r * r + gap).max(0.0).sqrt()).max(1e-300);
        if off.abs() <= 1e-9 * r.max(1.0) { return Some(vec![tm]); }
        if off > 0.0 { return Some(vec![]); }
        let h = (-gap / a).sqrt();
        Some(vec![tm - h, tm + h])
    };
    let (ts, dist): (Vec<f64>, Box<dyn Fn(V) -> f64>) = match s.analytic()? {
        Analytic::Plane { o: q, n } => { let nd = dot(n, d); if nd.abs() <= 1e-12 * norm(d) { return None; } (vec![dot(n, sub(q, o)) / nd], Box::new(move |p: V| dot(n, sub(p, q)).abs())) }
        Analytic::Cylinder { o: q, axis, r } => {
            let (w, ax) = (sub(o, q), unit(axis));
            let (dp, wp) = (sub(d, mulv(ax, dot(d, ax))), sub(w, mulv(ax, dot(w, ax))));
            (roots(dot(dp, dp), 2.0 * dot(wp, dp), dot(wp, wp) - r * r, r)?, Box::new(move |p: V| { let v = sub(p, q); (norm(sub(v, mulv(ax, dot(v, ax)))) - r).abs() }))
        }
        Analytic::Sphere { c: q, r } => { let w = sub(o, q); (roots(dot(d, d), 2.0 * dot(w, d), dot(w, w) - r * r, r)?, Box::new(move |p: V| (norm(sub(p, q)) - r).abs())) }
        _ => return None,
    };
    let t = ts.into_iter().min_by(|x, y| (x - t0).abs().total_cmp(&(y - t0).abs()))?;
    Some((t, dist(c.point(t))))
}

/// where a circle meets a plane in closed form: the line where the two planes meet, against the circle (a touching
/// line gives the foot of the perpendicular from the centre). The parameter nearest `t0`; None for other pairs, a
/// circle parallel to the plane, or no meeting.
pub(super) fn circle_plane(c: &dyn Crv, s: &dyn Surf, t0: f64) -> Option<(f64, f64)> {
    let crate::nurbs::Form::Conic { c: o, x, y, a, b } = c.form()? else { return None };
    if (a - b).abs() > 1e-12 * a || dot(x, y).abs() > 1e-12 { return None; }
    let Analytic::Plane { o: q, n } = s.analytic()? else { return None };
    // in the circle's frame: n.(o + u x + v y - q) = 0 is the line nx u + ny v = h
    let (nx, ny, h) = (dot(n, x), dot(n, y), dot(n, sub(q, o)));
    let l = nx.dhypot(ny);
    if l <= 1e-12 { return None; }
    let dist = h / l; // signed distance of the line from the centre
    let foot = [nx * dist / l, ny * dist / l];
    let off = dist.abs() - a;
    let pts: Vec<[f64; 2]> = if off.abs() <= 1e-9 * a.max(1.0) { vec![foot] } else if off > 0.0 { return None } else {
        let k = (a * a - dist * dist).sqrt();
        let along = [-ny / l, nx / l];
        vec![[foot[0] + along[0] * k, foot[1] + along[1] * k], [foot[0] - along[0] * k, foot[1] - along[1] * k]]
    };
    let ts = pts.iter().map(|p| p[1].datan2(p[0]));
    // the parameter of each point moved by whole periods next to t0
    let t = ts.map(|t| t + (2.0 * PI) * ((t0 - t) / (2.0 * PI)).round()).min_by(|u, v| (u - t0).abs().total_cmp(&(v - t0).abs()))?;
    Some((t, dot(n, sub(c.point(t), q)).abs()))
}

/// point where curve c meets surface s, from a guess (damped Gauss-Newton on c(t) - s(u, v)): (t, residual)
pub(super) fn curve_surface(c: &dyn Crv, s: &dyn Surf, t0: f64, p0: V) -> (f64, f64) {
    if let Some(r) = line_surface(c, s, t0).or_else(|| circle_plane(c, s, t0)) { return r; }
    let (t, res) = curve_surface_solve(c, s, t0, p0);
    (touch_refine(c, s, t, res).unwrap_or(t), res)
}

/// where a curve touches a surface (its tangent in the surface's tangent plane) the distance has a double root and the
/// solve above finds the point only to the square root of its residual; the touching point is the simple root of the
/// tangency condition c'(t) . n(c(t)) = 0 (secant steps), kept when it still lies on the surface
pub(super) fn touch_refine(c: &dyn Crv, s: &dyn Surf, t: f64, res: f64) -> Option<f64> {
    let g = |x: f64| { let (p, d, _) = c.ev(x); let [u, v] = s.uv_of(p); let e = s.ev(u, v); dot(unit(d), unit(cross(e.u, e.v))) };
    if g(t).abs() > 1e-3 { return None; } // a crossing: well conditioned already
    let h = 1e-5 * (1.0 + t.abs());
    let (mut a, mut b) = (t - h, t + h);
    let (mut ga, mut gb) = (g(a), g(b));
    for _ in 0..40 {
        if gb == ga { break; }
        let x = b - gb * (b - a) / (gb - ga);
        a = b; ga = gb; b = x; gb = g(b);
        if (b - a).abs() <= 4.0 * f64::EPSILON * (1.0 + b.abs()) { break; }
    }
    // a touching point a little away from the solve's answer, still on the surface within the solve's accuracy
    ((b - t).abs() <= 1e3 * h && dist(s, c.point(b)) <= res.max(ACC)).then_some(b)
}

pub(super) fn curve_surface_solve(c: &dyn Crv, s: &dyn Surf, t0: f64, p0: V) -> (f64, f64) {
    let uv = s.uv_of(p0);
    let mut x = [t0, uv[0], uv[1]];
    let res = |x: &[f64; 3]| sub(c.ev(x[0]).0, s.ev(x[1], x[2]).p);
    let mut r = res(&x);
    let mut lam = 1e-12;
    for _ in 0..80 {
        let f = dot(r, r);
        if f < 1e-30 { break; }
        let (d1, e) = (c.ev(x[0]).1, s.ev(x[1], x[2]));
        let j = [d1, mulv(e.u, -1.0), mulv(e.v, -1.0)];
        let mut a = [[0.0; 3]; 3];
        for p in 0..3 { for q in 0..3 { a[p][q] = dot(j[p], j[q]); } }
        let g = [0, 1, 2].map(|p| -dot(j[p], r));
        let tr = (a[0][0] + a[1][1] + a[2][2]).max(1e-300);
        let mut ok = false;
        for _ in 0..12 {
            let mut ad = a;
            for (k, row) in ad.iter_mut().enumerate() { row[k] += lam * tr; }
            if let Some(dx) = solve_n(ad, g) {
                let xn = [x[0] + dx[0], x[1] + dx[1], x[2] + dx[2]];
                let rn = res(&xn);
                if dot(rn, rn) < f { x = xn; r = rn; lam = (lam * 0.1).max(1e-15); ok = true; break; }
            }
            lam *= 10.0;
        }
        if !ok { break; }
    }
    (x[0], norm(r))
}

/// point where curves a and b meet, from guesses (damped Gauss-Newton on a(s) - b(t)): (s, t, residual)
pub(super) fn curve_curve(a: &dyn Crv, b: &dyn Crv, s0: f64, t0: f64) -> (f64, f64, f64) {
    let mut x = [s0, t0];
    let res = |x: &[f64; 2]| sub(a.ev(x[0]).0, b.ev(x[1]).0);
    let mut r = res(&x);
    let mut lam = 1e-12;
    for _ in 0..80 {
        let f = dot(r, r);
        if f < 1e-30 { break; }
        let j = [a.ev(x[0]).1, mulv(b.ev(x[1]).1, -1.0)];
        let n = [[dot(j[0], j[0]), dot(j[0], j[1])], [dot(j[1], j[0]), dot(j[1], j[1])]];
        let g = [-dot(j[0], r), -dot(j[1], r)];
        let tr = (n[0][0] + n[1][1]).max(1e-300);
        let mut ok = false;
        for _ in 0..12 {
            let m = [[n[0][0] + lam * tr, n[0][1]], [n[1][0], n[1][1] + lam * tr]];
            let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
            if det.abs() > 1e-300 {
                let dx = [(g[0] * m[1][1] - m[0][1] * g[1]) / det, (m[0][0] * g[1] - g[0] * m[1][0]) / det];
                let xn = [x[0] + dx[0], x[1] + dx[1]];
                let rn = res(&xn);
                if dot(rn, rn) < f { x = xn; r = rn; lam = (lam * 0.1).max(1e-15); ok = true; break; }
            }
            lam *= 10.0;
        }
        if !ok { break; }
    }
    // touching curves: the solve above is ill-conditioned along the common tangent (error ~ the square root of the
    // residual); for a line or circle touching a circle in its plane the touching point has a closed form
    if let Some(p) = touch_point(a, b, a.point(x[0]))
        && let (Some(s), Some(t)) = (a.param_of(p), b.param_of(p)) {
            let rn = sub(a.point(s), b.point(t));
            if dot(rn, rn) <= dot(r, r).max(1e-24) { return (s, t, norm(rn)); }
        }
    (x[0], x[1], norm(r))
}

/// the point where a line or circle touches a circle in the same plane, near `p` (None for any other pair, or curves
/// that cross there)
pub(super) fn touch_point(a: &dyn Crv, b: &dyn Crv, p: V) -> Option<V> {
    use crate::nurbs::Form;
    let circle = |f: Form| match f { Form::Conic { c, x, y, a, b } if (a - b).abs() <= 1e-12 * a && dot(x, y).abs() < 1e-12 => Some((c, unit(cross(x, y)), a)), _ => None };
    let (fa, fb) = (a.form()?, b.form()?);
    let (fa, fb) = if circle(fa).is_none() { (fb, fa) } else { (fa, fb) };
    let (c, n, r) = circle(fa)?;
    let q = match fb {
        // a line in the circle's plane: the foot of the perpendicular from the centre
        Form::Line { o, d } => {
            if dot(d, n).abs() > 1e-9 * norm(d) || dot(sub(o, c), n).abs() > 1e-9 * r { return None; }
            let u = unit(d);
            addv(o, mulv(u, dot(sub(c, o), u)))
        }
        // two coplanar circles: on the line of centres, at distance r from c
        f => {
            let (c2, n2, _) = circle(f)?;
            if norm(cross(n, n2)) > 1e-9 || dot(sub(c2, c), n).abs() > 1e-9 * r { return None; }
            let u = unit(sub(c2, c));
            let (q1, q2) = (addv(c, mulv(u, r)), sub(c, mulv(u, r)));
            if norm(sub(q1, p)) < norm(sub(q2, p)) { q1 } else { q2 }
        }
    };
    // touching: the point is on the circle (both curves pass through it with one tangent) and near the solve's answer
    ((norm(sub(q, c)) - r).abs() <= 1e-9 * r && norm(sub(q, p)) <= 1e-4 * r.max(1.0)).then_some(q)
}
