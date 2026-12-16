//! STEP (ISO 10303-21) exact B-rep import: geometry builders and a `Body` with shared edges and vertices.
//!
//! Import runs in phases: parse (parallel, see `p21`), vertex ids (sequential: first use fixes the id), edges and
//! faces (parallel per entity, results assembled in entity-id order so ids and floats do not depend on threads).
use kcore::dmath::Det;
use brep::geom::*;
use brep::nurbs::*;
use crate::p21::*;
use brep::par::{self, map};
use crate::report::Report;
use crate::style::{self, Rgba};
use crate::tessellated::{self, TriSet};
use brep::topo::*;
use crate::units::UnitTable;
use std::borrow::Cow;
use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

/// `SURFACE_CURVE` chains deeper than this are cyclic or corrupt
const MAX_CURVE_DEPTH: u32 = 16;

// ------------------------------------------------------------------ model
/// STEP model access; points are mapped by (p * mm - off) * sc, with mm the millimetres per length unit of the point's
/// representation and sc = 1 / diag (the vertex box diagonal in millimetres)
pub struct M { pub e: Model, pub sc: f64, pub off: V, pub diag: f64, /** the vertex-box diagonal in body units (1 when normalized) */ pub unit: f64, pub u: UnitTable }
impl M {
    fn units_of(&self, id: u32) -> (f64, f64, f64) { if self.u.is_mixed() { self.u.at(self.e.slot(id)) } else { self.u.global } }
    /// millimetres per length unit of the representation that owns entity `id`
    pub fn mm(&self, id: u32) -> f64 { self.units_of(id).0 }
    /// radians per plane angle unit of the representation that owns entity `id`
    pub fn rad(&self, id: u32) -> f64 { self.units_of(id).1 }
    /// the uncertainty of the representation that owns entity `id`, in millimetres (`fallback` when it states none)
    pub fn tol_mm(&self, id: u32, fallback: f64) -> f64 { let t = self.units_of(id).2; if t > 0.0 { t } else { fallback } }
    /// a length of entity `id` as written in the file -> body units
    pub fn k(&self, id: u32) -> f64 { self.mm(id) * self.sc }
    /// entity `id` as (kind, first-part arguments)
    pub fn kind(&self, id: u32) -> R<Cow<'_, str>> { Ok(self.e.kind(self.e.ent(id)?)) }
    /// point in normalized model units (centred, scaled to unit diagonal)
    pub fn pt(&self, id: u32) -> R<V> {
        let c = self.e.args(id)?.list(1)?;
        let mm = self.mm(id);
        Ok([(c.num(0)? * mm - self.off[0]) * self.sc, (c.num(1)? * mm - self.off[1]) * self.sc, (c.num(2)? * mm - self.off[2]) * self.sc])
    }
    pub fn dir(&self, id: u32) -> R<V> { let c = self.e.args(id)?.list(1)?; Ok(unit([c.num(0)?, c.num(1)?, c.num(2)?])) }
    pub fn vertex(&self, id: u32) -> R<V> { self.pt(self.e.args(id)?.rf(1)?) }
    /// AXIS2_PLACEMENT_3D -> (origin, x, y, z)
    pub fn ax2(&self, id: u32) -> R<(V, V, V, V)> {
        let a = self.e.args(id)?;
        let o = self.pt(a.rf(1)?)?;
        let z = match a.opt_ref(2)? { Some(r) => self.dir(r)?, None => [0.0, 0.0, 1.0] };
        let xr = match a.opt_ref(3)? { Some(r) => self.dir(r)?, None if z[0].abs() < 0.9 => [1.0, 0.0, 0.0], None => [0.0, 1.0, 0.0] };
        let x = unit(sub(xr, mulv(z, dot(xr, z))));
        Ok((o, x, cross(z, x), z))
    }
}
/// knot vector from multiplicities and distinct knots; it must hold `need` = control points + degree + 1 knots, so a
/// corrupt multiplicity is refused before anything is allocated
pub fn expand(mults: Args, knots: Args, need: usize) -> R<Vec<f64>> {
    let bad = |msg: String| Err(Error { at: UNLOCATED, msg });
    let (ms, ks) = (mults.nums()?, knots.nums()?);
    if ms.len() != ks.len() { return bad(format!("{} knot multiplicities for {} knots", ms.len(), ks.len())); }
    let mut total = 0usize;
    for &m in &ms {
        if !(m >= 1.0 && m <= need as f64) { return bad(format!("knot multiplicity {m} is outside 1..{need}")); }
        total += m as usize;
    }
    if total != need { return bad(format!("{total} knots stated, {need} needed (control points + degree + 1)")); }
    Ok(ms.iter().zip(&ks).flat_map(|(&m, &v)| std::iter::repeat_n(v, m as usize)).collect())
}

pub fn curve(m: &M, id: u32) -> R<Option<Box<dyn Crv>>> { curve_at(m, id, 0, &[]) }

/// `curve` for a curve of unbounded extent (a parabola, a hyperbola): `hint` are points of the model on it, the arc runs
/// over their parameter range
pub fn curve_in(m: &M, id: u32, hint: &[V]) -> R<Option<Box<dyn Crv>>> { curve_at(m, id, 0, hint) }

/// the arc of the conic `c + x(t) X + y(t) Y` over the parameter range of the hint points as a rational quadratic Bezier
/// (exact for the parabola and for any hyperbola arc): `end` gives the point at t, `mid` the intersection of the tangents
/// at both ends and its weight
fn conic_arc(hint: &[V], t_of: impl Fn(V) -> f64, end: impl Fn(f64) -> V, mid: impl Fn(f64, f64) -> (V, f64)) -> Option<Box<dyn Crv>> {
    let ts: Vec<f64> = hint.iter().map(|&p| t_of(p)).filter(|t| t.is_finite()).collect();
    let (t0, t1) = (ts.iter().cloned().fold(f64::MAX, f64::min), ts.iter().cloned().fold(f64::MIN, f64::max));
    if ts.is_empty() || !(t1 > t0) { return None; }
    let (m, w) = mid(t0, t1);
    let cp: Vec<[f64; 4]> = [(end(t0), 1.0), (m, w), (end(t1), 1.0)].iter().map(|&(p, w)| [p[0] * w, p[1] * w, p[2] * w, w]).collect();
    Some(Box::new(BspC { p: 2, k: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], cp }))
}

/// a segment of a composite curve: the parent curve with the parameter range it covers, the one that its trimming states
/// (a trimmed curve, by its master representation) or else its whole range
fn segment(m: &M, id: u32, depth: u32, hint: &[V]) -> R<Option<(Box<dyn Crv>, f64, f64)>> {
    let a = m.e.args(id)?;
    if m.kind(id)? != "TRIMMED_CURVE" {
        let Some(c) = curve_at(m, id, depth + 1, hint)? else { return Ok(None) };
        let (r0, r1) = c.range();
        return Ok((r0.is_finite() && r1.is_finite()).then_some((c, r0, r1)));
    }
    let basis = a.rf(1)?;
    let Some(c) = curve_at(m, basis, depth + 1, hint)? else { return Ok(None) };
    let angular = matches!(m.kind(basis)?.as_ref(), "CIRCLE" | "ELLIPSE");
    // each trim is a point, a parameter value, or both
    let trim = |i: usize| -> R<(Option<f64>, Option<f64>)> {
        let l = a.list(i)?;
        let (mut by_point, mut by_value) = (None, None);
        for k in 0..l.len() {
            if let Ok(r) = l.rf(k) { by_point = Some(t_of(c.as_ref(), m.pt(r)?)); }
            else if let Ok((_, v)) = l.typed(k) { by_value = Some(v.num(0)? * if angular { m.rad(id) } else { 1.0 }); }
        }
        Ok((by_point, by_value))
    };
    let by_parameter = m.e.ty("PARAMETER").is_some_and(|p| a.is_enum(5, p));
    let pick = |(p, v): (Option<f64>, Option<f64>)| if by_parameter { v.or(p) } else { p.or(v) };
    let (Some(mut t0), Some(mut t1)) = (pick(trim(2)?), pick(trim(3)?)) else { return Ok(None) };
    if c.periodic() {
        // along the basis when the senses agree, else against it
        let per = 2.0 * PI;
        if a.is_enum(4, T) { while t1 <= t0 { t1 += per; } } else { while t1 >= t0 { t1 -= per; } }
    } else if a.is_enum(4, T) != (t1 >= t0) { std::mem::swap(&mut t0, &mut t1); }
    Ok(Some((c, t0, t1)))
}

fn curve_at(m: &M, id: u32, depth: u32, hint: &[V]) -> R<Option<Box<dyn Crv>>> {
    let e = m.e.ent(id)?;
    let a = m.e.args_of(e);
    Ok(match m.e.kind(e).as_ref() {
        "LINE" => { let va = m.e.args(a.rf(2)?)?; Some(Box::new(LineC { o: m.pt(a.rf(1)?)?, d: mulv(m.dir(va.rf(1)?)?, va.num(2)? * m.k(id)) })) }
        "CIRCLE" => { let (c, x, y, _) = m.ax2(a.rf(1)?)?; let r = a.num(2)? * m.k(id); Some(Box::new(ConicC { c, x, y, a: r, b: r })) }
        "ELLIPSE" => { let (c, x, y, _) = m.ax2(a.rf(1)?)?; Some(Box::new(ConicC { c, x, y, a: a.num(2)? * m.k(id), b: a.num(3)? * m.k(id) })) }
        // the 3D curve of a surface curve (its p-curves are not needed: faces carry their own surface)
        "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE" if depth < MAX_CURVE_DEPTH => curve_at(m, a.rf(1)?, depth + 1, hint)?,
        "POLYLINE" => { let pts = a.list(1)?.refs()?.into_iter().map(|p| m.pt(p)).collect::<R<Vec<_>>>()?; if pts.len() < 2 { return Ok(None); } Some(Box::new(PolyC::new(pts))) }
        // the basis curve; a trimmed curve against its basis runs the other way
        "TRIMMED_CURVE" if depth < MAX_CURVE_DEPTH => {
            let Some(c) = curve_at(m, a.rf(1)?, depth + 1, hint)? else { return Ok(None) };
            if a.is_enum(4, T) { Some(c) } else { Some(Box::new(RevC(c))) }
        }
        // Part 42: the parabola (F t^2, 2 F t) and the hyperbola (a cosh t, b sinh t) in the plane of their placement
        "PARABOLA" => {
            let (c, x, y, _) = m.ax2(a.rf(1)?)?;
            let f = a.num(2)? * m.k(id);
            if !(f > 0.0) { return Ok(None); }
            let at = |t: f64| addv(c, addv(mulv(x, f * t * t), mulv(y, 2.0 * f * t)));
            conic_arc(hint, |p| dot(sub(p, c), y) / (2.0 * f), at, |t0, t1| (addv(c, addv(mulv(x, f * t0 * t1), mulv(y, f * (t0 + t1)))), 1.0))
        }
        "HYPERBOLA" => {
            let (c, x, y, _) = m.ax2(a.rf(1)?)?;
            let (ha, hb) = (a.num(2)? * m.k(id), a.num(3)? * m.k(id));
            if !(ha > 0.0 && hb > 0.0) { return Ok(None); }
            let at = |t: f64| addv(c, addv(mulv(x, ha * t.dcosh()), mulv(y, hb * t.dsinh())));
            conic_arc(hint, |p| (dot(sub(p, c), y) / hb).dasinh(), at, |t0, t1| {
                let (mid, h) = (0.5 * (t0 + t1), 0.5 * (t1 - t0));
                (addv(c, addv(mulv(x, ha * mid.dcosh() / h.dcosh()), mulv(y, hb * mid.dsinh() / h.dcosh()))), h.dcosh())
            })
        }
        // the segments in order, each over the range it covers; the parameter of segment i runs over [i, i + 1]
        "COMPOSITE_CURVE" if depth < MAX_CURVE_DEPTH => {
            let mut parts = vec![];
            for sid in a.list(1)?.refs()? {
                let sa = m.e.args(sid)?;
                let Some((c, t0, t1)) = segment(m, sa.rf(2)?, depth, hint)? else { return Ok(None) };
                parts.push(if sa.is_enum(1, T) { (c, t0, t1) } else { (c, t1, t0) });
            }
            (!parts.is_empty()).then(|| Box::new(CompC { parts }) as Box<dyn Crv>)
        }
        n if is_knotting(n.strip_prefix("RATIONAL_").unwrap_or(n)) => bspline_curve(m, id, n.strip_prefix("RATIONAL_").unwrap_or(n))?,
        _ => None,
    })
}

/// knots of the B-spline forms that do not state them (ISO 10303-42, 4.4.x): `n` control points, degree `p`
fn derived_knots(form: &str, n: usize, p: usize) -> Option<Vec<f64>> {
    let rep = |v: f64, k: usize| std::iter::repeat_n(v, k);
    Some(match form {
        "UNIFORM_CURVE" | "UNIFORM_SURFACE" => (0..n + p + 1).map(|i| i as f64).collect(),
        "QUASI_UNIFORM_CURVE" | "QUASI_UNIFORM_SURFACE" => { let s = n.checked_sub(p)?; rep(0.0, p).chain((0..=s).map(|i| i as f64)).chain(rep(s as f64, p)).collect() }
        "BEZIER_CURVE" | "BEZIER_SURFACE" => {
            if p == 0 || n == 0 || !(n - 1).is_multiple_of(p) { return None; }
            let k = (n - 1) / p;
            rep(0.0, p + 1).chain((1..k).flat_map(|j| rep(j as f64, p))).chain(rep(k as f64, p + 1)).collect()
        }
        _ => return None,
    })
}

/// B-spline curve with explicit or derived knots; `name` is the knotting part's name
fn bspline_curve(m: &M, id: u32, name: &str) -> R<Option<Box<dyn Crv>>> {
    let a = m.e.args(id)?;
    let (deg, pts) = match m.e.part(id, "B_SPLINE_CURVE")? { Some(b) => (b.num(0)?, b.list(1)?), None => (a.num(1)?, a.list(2)?) };
    if deg as usize > MAXP { return Ok(None); } // degrees above MAXP are reported as unsupported
    let k = if name == "B_SPLINE_CURVE_WITH_KNOTS" {
        let (mults, knots) = match m.e.part(id, "B_SPLINE_CURVE_WITH_KNOTS")? { Some(kk) if m.e.part(id, "B_SPLINE_CURVE")?.is_some() => (kk.list(0)?, kk.list(1)?), _ => (a.list(6)?, a.list(7)?) };
        expand(mults, knots, pts.len() + deg as usize + 1)?
    } else {
        match derived_knots(name, pts.len(), deg as usize) { Some(k) => k, None => return Ok(None) }
    };
    let w = match m.e.part(id, "RATIONAL_B_SPLINE_CURVE")? { Some(r) => r.list(0)?.nums()?, None => vec![1.0; pts.len()] };
    if w.len() != pts.len() { return Err(Error { at: UNLOCATED, msg: format!("{} weights for {} control points", w.len(), pts.len()) }); }
    let cp = pts.refs()?.into_iter().zip(&w).map(|(p, w)| { let q = m.pt(p)?; Ok([q[0] * w, q[1] * w, q[2] * w, *w]) }).collect::<R<_>>()?;
    Ok(Some(Box::new(BspC { p: deg as usize, k, cp })))
}

/// face surface; `pts` (boundary samples) bound the infinite analytic surfaces
pub fn surface(m: &M, id: u32, pts: &[V]) -> R<Option<(Box<dyn Surf>, &'static str)>> {
    // margins scale with the model: 5% of its vertex-box diagonal, in the body's units
    let scale = m.unit;
    let margin = 0.05 * scale;
    let e = m.e.ent(id)?;
    let a = m.e.args_of(e);
    let range = |o: V, z: V| pts.iter().map(|p| dot(sub(*p, o), z)).fold((f64::MAX, f64::MIN), |(l, h), t| (l.min(t), h.max(t)));
    let unitz = |r: f64, h: f64| Box::new(Cyl { r, h, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] }) as Box<dyn Surf>;
    let placed = |s: Box<dyn Surf>, x: V, y: V, z: V, t: V| Box::new(Moved { s, r: frame(x, y, z), t }) as Box<dyn Surf>;
    Ok(Some(match m.e.kind(e).as_ref() {
        "PLANE" => {
            let (o, x, y, _) = m.ax2(a.rf(1)?)?;
            let ((ux, vx), (uy, vy)) = (range(o, x), range(o, y));
            let c = addv(o, addv(mulv(x, (ux + vx) / 2.0), mulv(y, (uy + vy) / 2.0)));
            (Box::new(Plane { o: c, a: x, b: y, ext: 0.5 * (vx - ux).max(vy - uy) + margin }), "plane")
        }
        "CYLINDRICAL_SURFACE" => {
            let (o, x, y, z) = m.ax2(a.rf(1)?)?;
            let (lo, hi) = range(o, z);
            (placed(unitz(a.num(2)? * m.k(id), (hi - lo) / 2.0 + margin), x, y, z, addv(o, mulv(z, (lo + hi) / 2.0))), "cylinder")
        }
        "CONICAL_SURFACE" => {
            let (o, x, y, z) = m.ax2(a.rf(1)?)?;
            let (r, t) = (a.num(2)? * m.k(id), (a.num(3)? * m.rad(id)).dtan());
            if t.abs() < 1e-12 { return Ok(None); }
            let apex = sub(o, mulv(z, r / t));
            let (lo, hi) = range(apex, z);
            // an end of the samples within rounding of the apex is at it (a boundary through the apex samples to -1e-17, say)
            let snap = |x: f64| if x.abs() <= 1e-9 * scale { 0.0 } else { x };
            let (lo, hi) = (snap(lo), snap(hi));
            // a range reaching the apex ends there exactly: the apex is a pole of the parametrization (`Cone::poles`)
            // a range on both sides of the apex covers both nappes (Part 42 lets the radius R + v tan go negative)
            let (v0, v1) = (if lo >= 0.0 { (lo - margin).max(0.0) } else { lo - margin }, if hi <= 0.0 { (hi + margin).min(0.0) } else { hi + margin });
            (placed(Box::new(Cone { t, v0, v1 }), x, y, z, apex), "cone")
        }
        "SPHERICAL_SURFACE" => { let (o, x, y, z) = m.ax2(a.rf(1)?)?; (placed(Box::new(Sphere { r: a.num(2)? * m.k(id) }), x, y, z, o), "sphere") }
        // the surface moved along its normal; the basis is bounded by the same samples
        "OFFSET_SURFACE" => {
            let Some((base, _)) = surface(m, a.rf(1)?, pts)? else { return Ok(None) };
            (Box::new(brep::geom::CgmOffset { base: Arc::from(base), d: a.num(2)? * m.k(id) }), "offset")
        }
        // the basis surface: the face's own loops bound it, the stated parameter window only repeats them. Trimmed with
        // one parameter direction reversed (senses differ), the normal would flip: not built, and reported
        "RECTANGULAR_TRIMMED_SURFACE" => {
            if a.is_enum(6, T) != a.is_enum(7, T) { return Ok(None); }
            return surface(m, a.rf(1)?, pts);
        }
        // minor radius above the major one (a spindle): the torus formula covers both parts, the loops select one
        "TOROIDAL_SURFACE" | "DEGENERATE_TOROIDAL_SURFACE" => { let (o, x, y, z) = m.ax2(a.rf(1)?)?; (placed(Box::new(Torus { big: a.num(2)? * m.k(id), r: a.num(3)? * m.k(id) }), x, y, z, o), "torus") }
        n if is_knotting(n.strip_prefix("RATIONAL_").unwrap_or(n)) => {
            let name = n.strip_prefix("RATIONAL_").unwrap_or(n);
            let (pu, pv, rows) = match m.e.part(id, "B_SPLINE_SURFACE")? { Some(b) => (b.num(0)?, b.num(1)?, b.list(2)?), None => (a.num(1)?, a.num(2)?, a.list(3)?) };
            if pu as usize > MAXP || pv as usize > MAXP { return Ok(None); }
            let (nu, nv) = (rows.len(), if rows.is_empty() { 0 } else { rows.list(0)?.len() });
            let (ku, kv) = if name == "B_SPLINE_SURFACE_WITH_KNOTS" {
                match m.e.part(id, "B_SPLINE_SURFACE_WITH_KNOTS")? { Some(kk) if m.e.part(id, "B_SPLINE_SURFACE")?.is_some() => (expand(kk.list(0)?, kk.list(2)?, nu + pu as usize + 1)?, expand(kk.list(1)?, kk.list(3)?, nv + pv as usize + 1)?), _ => (expand(a.list(8)?, a.list(10)?, nu + pu as usize + 1)?, expand(a.list(9)?, a.list(11)?, nv + pv as usize + 1)?) }
            } else {
                match (derived_knots(name, nu, pu as usize), derived_knots(name, nv, pv as usize)) { (Some(u), Some(v)) => (u, v), _ => return Ok(None) }
            };
            let w: Option<Vec<Vec<f64>>> = match m.e.part(id, "RATIONAL_B_SPLINE_SURFACE")? {
                Some(r) => { let g = r.list(0)?; Some((0..g.len()).map(|i| g.list(i)?.nums()).collect::<R<_>>()?) }
                None => None,
            };
            let mut cp = vec![];
            for i in 0..rows.len() {
                let row = rows.list(i)?;
                let mut out = vec![];
                for (j, p) in row.refs()?.into_iter().enumerate() {
                    let q = m.pt(p)?;
                    let ww = match &w { None => 1.0, Some(w) => *w.get(i).and_then(|r| r.get(j)).ok_or(Error { at: UNLOCATED, msg: "weight grid smaller than control grid".into() })? };
                    out.push([q[0] * ww, q[1] * ww, q[2] * ww, ww]);
                }
                cp.push(out);
            }
            (Box::new(BspS { pu: pu as usize, pv: pv as usize, ku, kv, cp }), "bspline")
        }
        "SURFACE_OF_LINEAR_EXTRUSION" => {
            let Some(c) = curve_in(m, a.rf(1)?, pts)? else { return Ok(None) };
            let va = m.e.args(a.rf(2)?)?;
            let d = mulv(m.dir(va.rf(1)?)?, va.num(2)? * m.k(id));
            let (o, l, du) = (c.ev(c.range().0).0, norm(d), unit(d));
            let (lo, hi) = range(o, du);
            // u: profile parameters of the boundary samples (projected along d), unless the profile is periodic
            let (u0, u1) = if c.periodic() { c.range() } else {
                let (tl, th) = pts.iter().map(|p| t_of(c.as_ref(), sub(*p, mulv(du, dot(sub(*p, o), du))))).fold((f64::MAX, f64::MIN), |(l, h), t| (l.min(t), h.max(t)));
                let (r0, r1) = c.range();
                let pad = 0.05 * (th - tl).max(1e-6);
                ((tl - pad).max(r0), (th + pad).min(r1))
            };
            (Box::new(ExtrS { c, d, u0, u1, v0: (lo - margin) / l, v1: (hi + margin) / l }), "extrusion")
        }
        "SURFACE_OF_REVOLUTION" => {
            let Some(c) = curve_in(m, a.rf(1)?, pts)? else { return Ok(None) };
            let ax = m.e.args(a.rf(2)?)?;
            (Box::new(RevS { c, a: m.pt(ax.rf(1)?)?, z: m.dir(ax.rf(2)?)? }), "revolution")
        }
        _ => return Ok(None),
    }))
}

// ------------------------------------------------------------------ import
/// a solid: its outer shell and its cavities (voids), as shells of the body
#[derive(Clone, Debug)]
pub struct Solid { pub id: u32, pub outer: Id<Shell>, pub voids: Vec<Id<Shell>> }

/// result of importing one STEP file
pub struct Import {
    pub body: Body,
    /// the vertex-box diagonal in millimetres (the scale of a normalized body)
    pub diag: f64,
    pub unsupported: HashMap<String, usize>,
    /// solids with their cavities: a void shell has its faces oriented away from the material, so its signed volume is negative
    pub solids: Vec<Solid>,
    /// surface colours (and the instance colours of mapped items)
    pub styles: style::Styles,
    /// AP242 triangulated faces and surface sets
    pub tess: Vec<TriSet>,
    /// ids (of faces, shells, solids) that `tess` sets stand for and that were imported as exact geometry
    pub exact: std::collections::HashSet<u32>,
    pub report: Report,
}

impl Import {
    /// the colour of each face of `faces` (0: none), looked up by the STEP id the face came from
    pub fn face_colors(&self, faces: &[Id<Face>]) -> Vec<Rgba> { colors_of(&self.body, faces, &self.styles.leaf) }
    /// the triangulated sets of the part's shape that have no exact counterpart in the body: what the mesh must add (annotation sets stay in `tess` only)
    pub fn loose_tess(&self) -> impl Iterator<Item = &TriSet> + '_ { self.tess.iter().filter(|t| !t.annotation && !t.link.is_some_and(|l| self.exact.contains(&l))) }
}

/// colour per face of `faces` from a map by STEP face id (0: none)
pub fn colors_of(b: &Body, faces: &[Id<Face>], by_src: &HashMap<u32, Rgba>) -> Vec<Rgba> { faces.iter().map(|&f| by_src.get(&b.faces.get(f).origin.src).copied().unwrap_or(0)).collect() }

/// `LENGTH_MEASURE(x)` of the first `UNCERTAINTY_MEASURE_WITH_UNIT` in the file, in millimetres, if any
fn model_tolerance(e: &Model, u: &UnitTable) -> Option<f64> {
    let first = e.ents().iter().filter(|x| x.ty == UNCERTAINTY).min_by_key(|x| x.at)?;
    let a = e.args_of(first);
    let (ty, v) = a.typed(0).ok()?;
    if ty != LENGTH_MEASURE { return None; }
    let mm = a.rf(1).ok().and_then(|r| UnitTable::length_of(e, r)).unwrap_or(u.global.0);
    Some(v.num(0).ok()? * mm)
}

/// bounding box of the vertex points, in millimetres
fn vertex_box(e: &Model, u: &UnitTable) -> R<(V, V)> {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for ent in e.ents().iter().filter(|x| x.ty == VERTEX_POINT) {
        let pid = e.args_of(ent).rf(1).map_err(|x| x.located(ent.at as usize))?;
        let c = e.args(pid).and_then(|p| p.list(1)).map_err(|x| x.located(ent.at as usize))?;
        let mm = if u.is_mixed() { u.at(e.slot(pid)).0 } else { u.global.0 };
        for k in 0..3 { let v = c.num(k).map_err(|x| x.located(ent.at as usize))? * mm; lo[k] = lo[k].min(v); hi[k] = hi[k].max(v); }
    }
    Ok((lo, hi))
}

/// the largest radius of the circles, ellipses and quadric surfaces, in millimetres (a torus: both radii), 0 if there are none
fn radius_extent(e: &Model, u: &UnitTable) -> R<f64> {
    let mut best = 0.0f64;
    for (name, radii) in [("CIRCLE", &[2][..]), ("ELLIPSE", &[2, 3]), ("CYLINDRICAL_SURFACE", &[2]), ("SPHERICAL_SURFACE", &[2]), ("CONICAL_SURFACE", &[2]), ("TOROIDAL_SURFACE", &[2, 3])] {
        let Some(ty) = e.ty(name) else { continue };
        for ent in e.ents().iter().filter(|x| x.ty == ty) {
            let mm = if u.is_mixed() { u.at(e.slot(ent.id)).0 } else { u.global.0 };
            let a = e.args_of(ent);
            let sum = radii.iter().map(|&k| a.num(k).map(f64::abs)).sum::<R<f64>>().map_err(|x| x.located(ent.at as usize))?;
            best = best.max(sum * mm);
        }
    }
    Ok(best)
}

/// edge geometry computed per EDGE_CURVE: curve and the parameters at its start and end vertex
struct EdgeBuild { curve: Option<Box<dyn Crv>>, t: [f64; 2], missing: Option<String> }

fn build_edge(m: &M, a: Args, p: [V; 2]) -> R<EdgeBuild> {
    let cid = a.rf(3)?;
    let curve = curve_in(m, cid, &p)?;
    let missing = if curve.is_none() { Some(format!("curve {}", m.kind(cid)?)) } else { None };
    let same = a.get(4).map(|_| a.is_enum(4, T))?;
    // parameters at the edge's start and end vertex, in edge direction (v0 -> v1)
    let t = curve.as_ref().map_or([0.0, 0.0], |c| {
        let (mut t0, mut t1) = (t_of(c.as_ref(), p[0]), t_of(c.as_ref(), p[1]));
        if c.periodic() {
            // the edge runs along the curve when same_sense, else against it; full circles when v0 == v1
            if same { while t1 <= t0 + 1e-12 { t1 += 2.0 * PI; } } else { while t0 <= t1 + 1e-12 { t0 += 2.0 * PI; } }
        } else {
            // a closed curve that is not periodic (a circle as a B-spline) has its seam at both ends of the range: a vertex
            // there is found at either end, and the edge runs on from the end the direction asks for
            let (a, b) = c.range();
            // an edge that starts and ends at one vertex is closed, however far apart its curve's ends are: the gap is the
            // file's tolerance (a closed B-spline whose ends differ by 1e-3 of its size would otherwise give a zero-length edge)
            let gap = if p[0] == p[1] && a.is_finite() && b.is_finite() { 1e-2 * (0..=8).map(|k| norm(sub(c.point(a + (b - a) * k as f64 / 8.0), c.point(a)))).fold(0.0, f64::max) } else { 0.0 };
            if b.is_finite() && a.is_finite() && norm(sub(c.point(a), c.point(b))) < gap.max(1e-8) {
                let at = |t: f64, end: f64| (t - end).abs() <= 1e-9 * (b - a);
                if same {
                    if at(t0, b) { t0 = a; }
                    if at(t1, a) { t1 = b; }
                } else {
                    if at(t0, a) { t0 = b; }
                    if at(t1, b) { t1 = a; }
                }
            }
        }
        [t0, t1]
    });
    Ok(EdgeBuild { curve, t, missing })
}

/// face geometry computed per ADVANCED_FACE: loops of (edge, along-edge) pairs in loop direction, and the surface
struct FaceBuild { sense: bool, loops: Vec<Vec<(Id<Edge>, bool)>>, surface: Option<Box<dyn Surf>>, missing: Option<String> }

fn build_face(m: &M, b: &Body, emap: &[Option<Id<Edge>>], a: Args) -> R<FaceBuild> {
    let (mut loops, mut samples) = (vec![], vec![]);
    for bound in a.list(1)?.refs()? {
        let ba = m.e.args(bound)?;
        let la = m.e.args(ba.rf(1)?)?;
        let Some(oes) = la.try_list(1)? else { continue }; // VERTEX_LOOP: point bound (apex), no coedges
        let mut ces = vec![];
        for oe in oes.refs()? {
            let oa = m.e.args(oe)?;
            let eid = m.e.slot(oa.rf(3)?).and_then(|s| emap[s]).ok_or(Error { at: UNLOCATED, msg: "oriented edge does not refer to an edge curve".into() })?;
            ces.push((eid, oa.get(4).map(|_| oa.is_enum(4, T))?));
        }
        if !ba.get(2).map(|_| ba.is_enum(2, T))? { ces.reverse(); for c in ces.iter_mut() { c.1 = !c.1; } }
        for &(e, _) in &ces {
            let ed = b.edges.get(e);
            samples.push(b.vertices.get(ed.v[0]).p);
            if let Some(c) = &ed.curve { samples.extend((1..8).map(|k| c.ev(ed.t[0] + (ed.t[1] - ed.t[0]) * k as f64 / 8.0).0)); }
        }
        loops.push(ces);
    }
    let sid = a.rf(2)?;
    let surface = surface(m, sid, &samples)?.map(|s| s.0);
    let missing = if surface.is_none() { Some(format!("surface {}", m.kind(sid)?)) } else { None };
    Ok(FaceBuild { sense: a.get(3).map(|_| a.is_enum(3, T))?, loops, surface, missing })
}

/// Import all B-rep faces of a STEP file into one `Body`. Coordinates are normalized to a unit model diagonal
/// (`diag`, in millimetres, gives the scale back); edges and vertices shared by faces are shared in the body.
pub fn import(path: &str) -> std::io::Result<Import> { import_with(path, par::WORKERS) }

pub fn import_with(path: &str, workers: usize) -> std::io::Result<Import> {
    let raw = std::fs::read(path)?;
    from_bytes(&raw, workers).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// parse a STEP file and normalize it: the model and the model tolerance (millimetres)
pub fn model(raw: &[u8], workers: usize) -> R<(M, f64)> {
    let e = parse(raw, workers)?;
    let u = UnitTable::read(&e);
    let (mut lo, mut hi) = vertex_box(&e, &u)?;
    // a body whose vertices coincide (a full torus has one) has no vertex box to normalize by: its size comes from the radii
    if lo[0] <= hi[0] && norm(sub(hi, lo)) <= 1e-9 {
        let r = radius_extent(&e, &u)?;
        if r > 0.0 { let c = mulv(addv(lo, hi), 0.5); lo = sub(c, [r; 3]); hi = addv(c, [r; 3]); }
    }
    let diag = norm(sub(hi, lo)).max(1e-9);
    let tol = if u.global.2 > 0.0 { u.global.2 } else { model_tolerance(&e, &u).unwrap_or(1e-6) };
    Ok((M { e, sc: 1.0 / diag, off: mulv(addv(lo, hi), 0.5), diag, unit: 1.0, u }, tol))
}

/// coordinates of an imported body: normalized (centred, unit vertex-box diagonal; `Import::diag` scales back) or in
/// millimetres. Angles are radians either way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Units { Normalized, Model }

/// the first quoted string of the instance at byte offset `at` (the parser keeps no string values)
pub fn first_string(raw: &[u8], at: usize) -> Option<String> {
    let i = at + raw[at..].iter().position(|&c| c == b'\'')? + 1;
    let j = i + raw[i..].iter().position(|&c| c == b'\'')?;
    Some(String::from_utf8_lossy(&raw[i..j]).into_owned())
}

pub use crate::assembly::product_faces;

/// import from the bytes of a STEP file, normalized; malformed input is an `Error` with the byte offset
pub fn from_bytes(raw: &[u8], workers: usize) -> R<Import> { from_bytes_in(raw, workers, Units::Normalized) }
/// `from_bytes` with the choice of coordinates
pub fn from_bytes_in(raw: &[u8], workers: usize, units: Units) -> R<Import> { from_bytes_part(raw, workers, units, None) }
/// `from_bytes_in` restricted to the faces of one product of an assembly (`product_faces`), when `part` is given
pub fn from_bytes_part(raw: &[u8], workers: usize, units: Units, part: Option<&str>) -> R<Import> {
    let (mut m, model_tol) = model(raw, workers)?;
    let only: Option<std::collections::HashSet<u32>> = match part { Some(id) => Some(product_faces(raw, &m, id)?.into_iter().collect()), None => None };
    import_subset(raw, &mut m, model_tol, units, only.as_ref(), workers)
}

type Ids = std::collections::HashSet<u32>;

/// the EDGE_CURVE ids on the boundaries of the given faces
fn face_edges(e: &Model, faces: &Ids) -> Ids {
    let mut out = Ids::new();
    for &f in faces {
        let Ok(a) = e.args(f) else { continue };
        let Ok(bounds) = a.list(1).and_then(|l| l.refs()) else { continue };
        for bd in bounds {
            let Ok(l) = e.args(bd).and_then(|b| b.rf(1)).and_then(|l| e.args(l)) else { continue };
            let Ok(Some(oes)) = l.try_list(1) else { continue };
            for oe in oes.refs().unwrap_or_default() { if let Ok(x) = e.args(oe).and_then(|o| o.rf(3)) { out.insert(x); } }
        }
    }
    out
}

/// A face with the opposite orientation: normal and loop directions reversed. `copy`: leave the face in place and
/// return a new one (sharing the edges) instead.
fn reverse_face(b: &mut Body, f: Id<Face>, copy: bool) -> Id<Face> {
    if copy {
        let mut face = b.faces.get(f).clone();
        face.sense = !face.sense;
        face.loops = face.loops.iter().map(|&l| {
            let coedges = b.loops.get(l).coedges.iter().rev().map(|&c| { let ce = b.coedges.get(c); b.coedges.push(Coedge { edge: ce.edge, sense: !ce.sense }) }).collect();
            b.loops.push(Loop { coedges })
        }).collect();
        return b.faces.push(face);
    }
    let loops = b.faces.get(f).loops.clone();
    for l in loops {
        b.loops.get_mut(l).coedges.reverse();
        for c in b.loops.get(l).coedges.clone() { let ce = b.coedges.get_mut(c); ce.sense = !ce.sense; }
    }
    let face = b.faces.get_mut(f);
    face.sense = !face.sense;
    f
}

/// ORIENTED_CLOSED_SHELL / ORIENTED_OPEN_SHELL: (wrapper id, shell id, orientation, closed)
fn oriented_shells(e: &Model) -> R<Vec<(u32, u32, bool, bool)>> {
    let mut out = vec![];
    for (name, closed) in [("ORIENTED_CLOSED_SHELL", true), ("ORIENTED_OPEN_SHELL", false)] {
        let Some(ty) = e.ty(name) else { continue };
        for x in e.ents().iter().filter(|x| x.ty == ty) {
            let a = e.args_of(x);
            out.push((x.id, a.rf(2).map_err(|er| er.located(x.at as usize))?, a.get(3).map(|_| a.is_enum(3, T)).map_err(|er| er.located(x.at as usize))?, closed));
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// Shells of the body. A plain shell is one shell. An oriented shell with orientation .F. has its faces reversed
/// (a cavity of a BREP_WITH_VOIDS: the faces then point out of the material and the signed volume is negative); a
/// shell used only that way is reversed in place, one also used the other way is copied. Returns the body shell of each
/// shell entity (plain or oriented).
fn build_shells(m: &M, b: &mut Body, fmap: &[Option<Id<Face>>], only: bool) -> R<HashMap<u32, Id<Shell>>> {
    let e = &m.e;
    let faces_of = |id: u32, ent: &Ent| -> R<Vec<Id<Face>>> {
        let l = e.args_of(ent).list(1).and_then(|l| l.refs()).map_err(|x| x.located(ent.at as usize))?;
        let _ = id;
        Ok(l.into_iter().filter_map(|f| e.slot(f).and_then(|s| fmap[s])).collect())
    };
    let oriented = oriented_shells(e)?;
    let targets: Ids = oriented.iter().map(|o| o.1).collect();
    // shells something other than an oriented shell refers to, and those some oriented shell keeps unreversed
    let mut plain_users = Ids::new();
    if !targets.is_empty() {
        let wrappers: Ids = oriented.iter().map(|o| o.0).collect();
        for x in e.ents().iter().filter(|x| !wrappers.contains(&x.id)) { plain_users.extend(e.refs_of(x).into_iter().filter(|r| targets.contains(r))); }
    }
    let unreversed: Ids = plain_users.iter().copied().chain(oriented.iter().filter(|o| o.2).map(|o| o.1)).collect();
    let mut shell_of: HashMap<u32, Id<Shell>> = HashMap::new();
    let mut emitted: HashMap<(u32, bool), Id<Shell>> = HashMap::new();
    for ent in e.ents().iter().filter(|x| x.ty == CLOSED_SHELL || x.ty == OPEN_SHELL) {
        if targets.contains(&ent.id) && !plain_users.contains(&ent.id) { continue; }
        let faces = faces_of(ent.id, ent)?;
        if faces.is_empty() && only { continue; }
        let s = b.shells.push(Shell { faces, closed: ent.ty == CLOSED_SHELL });
        shell_of.insert(ent.id, s);
        emitted.insert((ent.id, true), s);
    }
    for (w, target, orientation, closed) in oriented {
        let Some(ent) = e.peek(target).copied() else { return Err(Error { at: UNLOCATED, msg: format!("oriented shell #{w} refers to missing entity #{target}") }); };
        let s = match emitted.get(&(target, orientation)) {
            Some(&s) => s,
            None => {
                let mut faces = faces_of(target, &ent)?;
                if faces.is_empty() && only { continue; }
                if !orientation {
                    let copy = unreversed.contains(&target);
                    faces = faces.into_iter().map(|f| reverse_face(b, f, copy)).collect();
                }
                let s = b.shells.push(Shell { faces, closed });
                emitted.insert((target, orientation), s);
                s
            }
        };
        shell_of.insert(w, s);
    }
    Ok(shell_of)
}

/// MANIFOLD_SOLID_BREP and BREP_WITH_VOIDS: outer shell and cavities
fn build_solids(e: &Model, shell_of: &HashMap<u32, Id<Shell>>) -> R<Vec<Solid>> {
    let mut out = vec![];
    for name in ["MANIFOLD_SOLID_BREP", "BREP_WITH_VOIDS"] {
        let Some(ty) = e.ty(name) else { continue };
        for x in e.ents().iter().filter(|x| x.ty == ty) {
            let a = e.args_of(x);
            let located = |er: Error| er.located(x.at as usize);
            let Some(&outer) = shell_of.get(&a.rf(1).map_err(located)?) else { continue };
            let voids = if x.ty == e.ty("BREP_WITH_VOIDS").unwrap_or(u32::MAX - 1) { a.list(2).and_then(|l| l.refs()).map_err(located)?.into_iter().filter_map(|v| shell_of.get(&v).copied()).collect() } else { vec![] };
            out.push(Solid { id: x.id, outer, voids });
        }
    }
    Ok(out)
}

/// Import the faces `only` (all faces when None) of an already parsed model; `m` gets the coordinates `units`
/// asks for. Only the edges and vertices of those faces are built.
pub fn import_subset(raw: &[u8], m: &mut M, model_tol: f64, units: Units, only: Option<&Ids>, workers: usize) -> R<Import> {
    let used = only.map(|o| face_edges(&m.e, o));
    if units == Units::Model { m.sc = 1.0; m.off = [0.0; 3]; m.unit = m.diag; }
    let (m, only) = (&*m, only);
    let diag = m.diag;
    // every vertex, edge and face carries the uncertainty of its own representation's context (in body units)
    let tol_of = |id: u32| m.tol_mm(id, model_tol) * if units == Units::Model { 1.0 } else { 1.0 / diag };
    let mut b = Body { tol: if units == Units::Model { model_tol } else { model_tol / diag }, ..Default::default() };
    let mut unsupported: HashMap<String, usize> = HashMap::new();
    let ents = m.e.ents();
    let located = |x: Error, ent: &Ent| x.located(ent.at as usize);
    let of_ty = |ty: u32| ents.iter().enumerate().filter(move |(_, x)| x.ty == ty).collect::<Vec<_>>();
    // vertices: ids follow first use by the edges (start vertex before end vertex)
    let edges: Vec<_> = of_ty(EDGE_CURVE).into_iter().filter(|(_, x)| used.as_ref().is_none_or(|u| u.contains(&x.id))).collect();
    let mut vmap = vec![None; ents.len()];
    let mut ends = Vec::with_capacity(edges.len());
    for &(_, ent) in &edges {
        let a = m.e.args_of(ent);
        let mut vid = |r: u32| -> R<Id<Vertex>> {
            let s = m.e.slot(r).ok_or(Error { at: UNLOCATED, msg: format!("reference to missing entity #{r}") })?;
            if vmap[s].is_none() { vmap[s] = Some(b.vertices.push(Vertex { p: m.vertex(r)?, tol: tol_of(r) })); }
            Ok(vmap[s].unwrap())
        };
        let v0 = vid(a.rf(1).map_err(|x| located(x, ent))?).map_err(|x| located(x, ent))?;
        ends.push([v0, vid(a.rf(2).map_err(|x| located(x, ent))?).map_err(|x| located(x, ent))?]);
    }
    // edges (shared by every face that uses them)
    let built = map(edges.len(), workers, |i| {
        let p = ends[i].map(|v| b.vertices.get(v).p);
        build_edge(m, m.e.args_of(edges[i].1), p).map_err(|x| located(x, edges[i].1))
    });
    let mut emap: Vec<Option<Id<Edge>>> = vec![None; ents.len()];
    // an entity that cannot be built is reported and left out, the rest of the file still imports
    let mut invalid: Vec<String> = vec![];
    for (((slot, ent), v), eb) in edges.into_iter().zip(ends).zip(built) {
        let eb = eb.unwrap_or_else(|er| { invalid.push(format!("#{}: {er}", ent.id)); EdgeBuild { curve: None, t: [0.0, 0.0], missing: Some("curve (invalid)".into()) } });
        if let Some(k) = eb.missing { *unsupported.entry(k).or_default() += 1; }
        emap[slot] = Some(b.edges.push(Edge { curve: eb.curve.map(Arc::from), v, t: eb.t, tol: tol_of(ent.id), origin: Origin { op: 0, src: ent.id } }));
    }
    // faces with loops of coedges (ADVANCED_FACE; FACE_SURFACE has the same attributes)
    let faces: Vec<_> = ents.iter().enumerate().filter(|(_, x)| (x.ty == ADVANCED_FACE || x.ty == FACE_SURFACE) && only.is_none_or(|o| o.contains(&x.id))).collect();
    let built = map(faces.len(), workers, |i| build_face(m, &b, &emap, m.e.args_of(faces[i].1)).map_err(|x| located(x, faces[i].1)));
    let mut fmap: Vec<Option<Id<Face>>> = vec![None; ents.len()];
    for ((slot, ent), fb) in faces.into_iter().zip(built) {
        let fb = match fb { Ok(x) => x, Err(er) => { invalid.push(format!("#{}: {er}", ent.id)); *unsupported.entry("face (invalid)".into()).or_default() += 1; continue } };
        let mut loops = vec![];
        for ces in fb.loops {
            let coedges = ces.into_iter().map(|(edge, sense)| b.coedges.push(Coedge { edge, sense })).collect();
            loops.push(b.loops.push(Loop { coedges }));
        }
        match (fb.surface, fb.missing) {
            (Some(s), _) => fmap[slot] = Some(b.faces.push(Face { surface: Arc::from(s), sense: fb.sense, loops, tol: tol_of(ent.id), origin: Origin { op: 0, src: ent.id } })),
            (None, k) => *unsupported.entry(k.unwrap_or_default()).or_default() += 1,
        }
    }
    let shell_of = build_shells(m, &mut b, &fmap, only.is_some())?;
    let solids = build_solids(&m.e, &shell_of)?;
    let styles = style::read(raw, &m.e);
    let mut warnings = m.u.warnings.clone();
    warnings.extend(invalid);
    warnings.extend(styles.warnings.iter().cloned());
    let (tess, mut exact) = (tessellated::read(m, &mut warnings), Ids::new());
    exact.extend(ents.iter().enumerate().filter(|(s, _)| fmap[*s].is_some()).map(|(_, x)| x.id));
    exact.extend(shell_of.keys().copied());
    exact.extend(solids.iter().map(|s| s.id));
    let mut lines: Vec<_> = unsupported.iter().map(|(k, n)| format!("{n} {k} not built")).collect();
    lines.sort();
    warnings.extend(lines);
    let report = Report::of(&m.e, warnings);
    Ok(Import { body: b, diag, unsupported, solids, styles, tess, exact, report })
}
