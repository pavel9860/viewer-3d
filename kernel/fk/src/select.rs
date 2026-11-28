//! Edge selections by meaning, never by index.
//!
//! A selection belongs to the solid it was taken from; an op given a selection of another solid fails (indices
//! of one body mean nothing in another). Filters combine with AND; an empty result is an error that lists what the
//! solid has, so the caller can correct the filter.
//!
//! Provenance (`brep::topo::Origin`) names the operation that created an entity's geometry and is kept through later
//! operations (a split edge's pieces and a cut face's regions keep it). `created_by`: "boolean" = an intersection
//! curve of a boolean, "fillet"/"chamfer" = made by the blend, "base" = made by a primitive or read from a file.
use crate::ops::{fail, R};
use brep::blend::{OP_CHAMFER, OP_FILLET};
use brep::boolean::OP_BOOLEAN;
use brep::geom::*;
use brep::nurbs::Crv;
use brep::topo::{Body, Edge, Id, Origin};
use std::sync::Arc;

/// edges of one solid, ascending ids
pub struct EdgeSel { pub body: Arc<Body>, pub edges: Vec<Id<Edge>> }

pub const CREATED_BY: [&str; 5] = ["any", "base", "boolean", "fillet", "chamfer"];
pub const CURVES: [&str; 4] = ["any", "line", "circle", "other"];

fn born(o: Origin, by: &str) -> bool {
    match by { "base" => o.op == 0, "boolean" => o.op == OP_BOOLEAN, "fillet" => o.op == OP_FILLET, "chamfer" => o.op == OP_CHAMFER, _ => true }
}
/// shape of an edge's curve from 5 samples: straight (no curvature), circle (constant curvature, planar), or other
fn curve_kind(c: &dyn Crv, t: [f64; 2]) -> &'static str {
    let ts = (0..5).map(|i| t[0] + (t[1] - t[0]) * (i as f64 + 0.5) / 5.0);
    let ds: Vec<(V, V, V)> = ts.map(|t| c.ev(t)).collect();
    let kappa = |d: &(V, V, V)| norm(cross(d.1, d.2)) / norm(d.1).powi(3);
    let k: Vec<f64> = ds.iter().map(kappa).collect();
    let kmax = k.iter().fold(0.0f64, |a, &b| a.max(b));
    let size = ds.iter().map(|d| norm(sub(d.0, ds[0].0))).fold(0.0f64, f64::max).max(1e-300);
    if kmax * size < 1e-9 { return "line"; }
    let n = unit(cross(ds[0].1, ds[0].2));
    let planar = ds.iter().all(|d| (dot(sub(d.0, ds[0].0), n)).abs() < 1e-9 * size);
    if planar && k.iter().all(|&x| (x - k[0]).abs() < 1e-9 * kmax) { "circle" } else { "other" }
}
/// edges used by a planar face whose outward normal is `dir` (within 1e-9 rad)
fn on_planar_face(b: &Body, dir: V) -> Vec<bool> {
    let mut on = vec![false; b.edges.len()];
    let d = unit(dir);
    for f in b.shell_faces() {
        let fc = b.faces.get(f);
        let Some(Analytic::Plane { n, .. }) = fc.surface.analytic() else { continue };
        let out = if fc.sense { n } else { mulv(n, -1.0) };
        if norm(cross(out, d)) < 1e-9 && dot(out, d) > 0.0 { for ce in b.face_coedges(f) { on[ce.edge.ix()] = true; } }
    }
    on
}

/// straight edge parallel to `d` (either sense, within 1e-9 rad); a curved edge is never parallel
fn parallel(e: &Edge, d: V) -> bool {
    let Some(c) = e.curve.as_deref() else { return false };
    if curve_kind(c, e.t) != "line" { return false; }
    let (a, b) = (c.ev(e.t[0]).0, c.ev(e.t[1]).0);
    let s = sub(b, a);
    norm(s) > 0.0 && norm(cross(unit(s), d)) < 1e-9
}

/// `select_edges`: used edges of `b` passing every filter; `normal` = [0, 0, 0] means any face, `direction` =
/// [0, 0, 0] any direction
pub fn select(b: &Arc<Body>, created_by: &str, curve: &str, normal: V, direction: V) -> R<EdgeSel> {
    if !CREATED_BY.contains(&created_by) { return fail("E_PARAM", format!("`created_by` must be one of {CREATED_BY:?}, got \"{created_by}\"")); }
    if !CURVES.contains(&curve) { return fail("E_PARAM", format!("`curve` must be one of {CURVES:?}, got \"{curve}\"")); }
    let uses = b.edge_uses();
    let face_ok = (norm(normal) > 0.0).then(|| on_planar_face(b, normal));
    let dir = (norm(direction) > 0.0).then(|| unit(direction));
    let kind = |e: &Edge| e.curve.as_deref().map_or("other", |c| curve_kind(c, e.t));
    let edges: Vec<Id<Edge>> = b.edges.iter().filter(|(id, e)| uses[id.ix()] > 0 && born(e.origin, created_by)
        && face_ok.as_ref().map_or(true, |f| f[id.ix()]) && (curve == "any" || kind(e) == curve)
        && dir.map_or(true, |d| parallel(e, d))).map(|(id, _)| id).collect();
    if edges.is_empty() {
        let used: Vec<&Edge> = b.edges.iter().filter(|(id, _)| uses[id.ix()] > 0).map(|x| x.1).collect();
        let count = |by: &str| used.iter().filter(|e| born(e.origin, by)).count();
        let kinds = |k: &str| used.iter().filter(|e| kind(e) == k).count();
        return fail("E_SELECT", format!("no edge matches; the solid has {} edges: base {}, boolean {}, fillet {}, chamfer {}; line {}, circle {}, other {}",
            used.len(), count("base"), count("boolean"), count("fillet"), count("chamfer"), kinds("line"), kinds("circle"), kinds("other")));
    }
    Ok(EdgeSel { body: b.clone(), edges })
}

/// `nearest_edge`: the one used edge closest to `p`; ties within 1e-9 of the solid size are ambiguous
pub fn nearest(b: &Arc<Body>, p: V) -> R<EdgeSel> {
    let uses = b.edge_uses();
    let dist = |e: &Edge| -> f64 {
        let Some(c) = e.curve.as_deref() else { return f64::MAX };
        let t = brep::nurbs::t_of(c, p);
        let (lo, hi) = (e.t[0].min(e.t[1]), e.t[0].max(e.t[1]));
        norm(sub(c.point(t.clamp(lo, hi)), p))
    };
    let mut d: Vec<(f64, Id<Edge>)> = b.edges.iter().filter(|(id, _)| uses[id.ix()] > 0).map(|(id, e)| (dist(e), id)).collect();
    d.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1 .0.cmp(&y.1 .0)));
    match d.as_slice() {
        [] => fail("E_SELECT", "the solid has no edges"),
        [a, b2, ..] if b2.0 - a.0 <= 1e-9 * (1.0 + a.0) => {
            let what = |id: Id<Edge>| { let e = b.edges.get(id); e.curve.as_deref().map_or("edge", |c| curve_kind(c, e.t)) };
            fail("E_SELECT", format!("ambiguous: a {} (#{}) and a {} (#{}) are both {:.6} from the point (it is where they meet); \
                give a point inside the edge you mean, away from its ends", what(a.1), a.1 .0, what(b2.1), b2.1 .0, a.0))
        }
        [a, ..] => Ok(EdgeSel { body: b.clone(), edges: vec![a.1] }),
    }
}

/// the selection's edges, if it was taken from `b`
pub fn edges_of<'a>(sel: &'a EdgeSel, b: &Arc<Body>) -> R<&'a [Id<Edge>]> {
    if Arc::ptr_eq(&sel.body, b) { Ok(&sel.edges) } else { fail("E_SELECT", "the edge selection was taken from another solid; select the edges of the solid you blend") }
}

// ---------------------------------------------------------------------------------------------------------------
// Face selections: the same conventions as edges (tied to one solid, filters AND together, an empty or ambiguous
// result is an error that lists what the solid has).

/// faces of one solid, ascending ids
pub struct FaceSel { pub body: Arc<Body>, pub faces: Vec<Id<brep::topo::Face>> }

pub const SURFACES: [&str; 7] = ["any", "plane", "cylinder", "cone", "sphere", "torus", "other"];

/// surface type of a face: the analytic kind, or "other" (extrusion, revolution, B-spline, fillet surfaces)
fn surface_kind(f: &brep::topo::Face) -> &'static str {
    match f.surface.analytic() {
        Some(Analytic::Plane { .. }) => "plane", Some(Analytic::Cylinder { .. }) => "cylinder", Some(Analytic::Cone { .. }) => "cone",
        Some(Analytic::Sphere { .. }) => "sphere", Some(Analytic::Torus { .. }) => "torus", None => "other",
    }
}
/// outward unit normal of a planar face
fn outward_normal(f: &brep::topo::Face) -> Option<V> {
    let Some(Analytic::Plane { n, .. }) = f.surface.analytic() else { return None };
    Some(if f.sense { n } else { mulv(n, -1.0) })
}

/// `select_faces`: faces of `b` passing every filter. `normal` ([0, 0, 0] = any) matches planar faces whose outward
/// normal points that way (within 1e-9 rad); a non-planar face never matches a given normal.
pub fn select_faces(b: &Arc<Body>, created_by: &str, surface: &str, normal: V) -> R<FaceSel> {
    if !CREATED_BY.contains(&created_by) { return fail("E_PARAM", format!("`created_by` must be one of {CREATED_BY:?}, got \"{created_by}\"")); }
    if !SURFACES.contains(&surface) { return fail("E_PARAM", format!("`surface` must be one of {SURFACES:?}, got \"{surface}\"")); }
    let want = (norm(normal) > 0.0).then(|| unit(normal));
    let ok = |f: &brep::topo::Face| born(f.origin, created_by) && (surface == "any" || surface_kind(f) == surface)
        && want.map_or(true, |d| outward_normal(f).is_some_and(|o| norm(cross(o, d)) < 1e-9 && dot(o, d) > 0.0));
    let mut faces: Vec<Id<brep::topo::Face>> = b.shell_faces().filter(|&f| ok(b.faces.get(f))).collect();
    faces.sort_by_key(|f| f.0);
    if faces.is_empty() {
        let all: Vec<&brep::topo::Face> = b.shell_faces().map(|f| b.faces.get(f)).collect();
        let by = |c: &str| all.iter().filter(|f| born(f.origin, c)).count();
        let kinds = |k: &str| all.iter().filter(|f| surface_kind(f) == k).count();
        return fail("E_SELECT", format!("no face matches; the solid has {} faces: base {}, boolean {}, fillet {}, chamfer {}; plane {}, cylinder {}, cone {}, sphere {}, torus {}, other {}",
            all.len(), by("base"), by("boolean"), by("fillet"), by("chamfer"), kinds("plane"), kinds("cylinder"), kinds("cone"), kinds("sphere"), kinds("torus"), kinds("other")));
    }
    Ok(FaceSel { body: b.clone(), faces })
}

/// distance from `p` to the closest point of the edge's curve
fn edge_dist(e: &Edge, p: V) -> f64 {
    let Some(c) = e.curve.as_deref() else { return f64::MAX };
    let (lo, hi) = (e.t[0].min(e.t[1]), e.t[0].max(e.t[1]));
    norm(sub(c.point(brep::nurbs::t_of(c, p).clamp(lo, hi)), p))
}
/// distance from `p` to a face: to the foot of the perpendicular on its surface when that lies inside the face,
/// otherwise to the nearest boundary edge
fn face_dist(b: &Body, f: Id<brep::topo::Face>, p: V) -> f64 {
    let (fc, trim) = (b.faces.get(f), brep::mesh::face_trim(b, f));
    let uv = trim.uv(fc.surface.as_ref(), p);
    let [u, v] = trim.raw(uv);
    if trim.inside(uv) { return norm(sub(fc.surface.ev(u, v).p, p)); }
    b.face_coedges(f).map(|ce| edge_dist(b.edges.get(ce.edge), p)).fold(f64::MAX, f64::min)
}
/// `nearest_face`: the one face closest to `p`; ties within 1e-9 are ambiguous
pub fn nearest_face(b: &Arc<Body>, p: V) -> R<FaceSel> {
    let mut d: Vec<(f64, Id<brep::topo::Face>)> = b.shell_faces().map(|f| (face_dist(b, f, p), f)).collect();
    d.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1 .0.cmp(&y.1 .0)));
    match d.as_slice() {
        [] => fail("E_SELECT", "the solid has no faces"),
        [a, c, ..] if c.0 - a.0 <= 1e-9 * (1.0 + a.0) => fail("E_SELECT", format!("ambiguous: faces #{} and #{} are both {:.6} from the point", a.1 .0, c.1 .0, a.0)),
        [a, ..] => Ok(FaceSel { body: b.clone(), faces: vec![a.1] }),
    }
}
/// `edges_of`: every edge bounding a selected face (outer and inner loops), once, ascending ids
pub fn boundary_edges(sel: &FaceSel) -> EdgeSel {
    let mut edges: Vec<Id<Edge>> = sel.faces.iter().flat_map(|&f| sel.body.face_coedges(f).map(|ce| ce.edge)).collect();
    edges.sort_by_key(|e| e.0);
    edges.dedup();
    EdgeSel { body: sel.body.clone(), edges }
}
