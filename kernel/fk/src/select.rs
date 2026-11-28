//! Edge selections by meaning, never by index.
//!
//! A selection belongs to the solid it was taken from; an op given a selection of another solid fails (indices
//! of one body mean nothing in another). Filters combine with AND; an empty result is an error that lists what the
//! solid has, so the caller can correct the filter.
//!
//! Provenance (`brep::topo::Origin`): a boolean marks the edges it creates (intersection curves) with `src = 0` and
//! the pieces of input edges with `src = input + 1`; a fillet or chamfer marks every entity it makes with its op.
//! `created_by` follows that: "boolean" = born in a boolean (src 0), "fillet"/"chamfer" = made by the blend,
//! "base" = made by a primitive or read from a file (op 0).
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
    match by { "base" => o.op == 0, "boolean" => o.op == OP_BOOLEAN && o.src == 0, "fillet" => o.op == OP_FILLET, "chamfer" => o.op == OP_CHAMFER, _ => true }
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

/// `select_edges`: used edges of `b` passing every filter; `normal` = [0, 0, 0] means any face
pub fn select(b: &Arc<Body>, created_by: &str, curve: &str, normal: V) -> R<EdgeSel> {
    if !CREATED_BY.contains(&created_by) { return fail("E_PARAM", format!("`created_by` must be one of {CREATED_BY:?}, got \"{created_by}\"")); }
    if !CURVES.contains(&curve) { return fail("E_PARAM", format!("`curve` must be one of {CURVES:?}, got \"{curve}\"")); }
    let uses = b.edge_uses();
    let face_ok = (norm(normal) > 0.0).then(|| on_planar_face(b, normal));
    let kind = |e: &Edge| e.curve.as_deref().map_or("other", |c| curve_kind(c, e.t));
    let edges: Vec<Id<Edge>> = b.edges.iter().filter(|(id, e)| uses[id.ix()] > 0 && born(e.origin, created_by)
        && face_ok.as_ref().map_or(true, |f| f[id.ix()]) && (curve == "any" || kind(e) == curve)).map(|(id, _)| id).collect();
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
        [a, b2, ..] if b2.0 - a.0 <= 1e-9 * (1.0 + a.0) => fail("E_SELECT", format!("ambiguous: edges #{} and #{} are both {:.6} from the point", a.1 .0, b2.1 .0, a.0)),
        [a, ..] => Ok(EdgeSel { body: b.clone(), edges: vec![a.1] }),
    }
}

/// the selection's edges, if it was taken from `b`
pub fn edges_of<'a>(sel: &'a EdgeSel, b: &Arc<Body>) -> R<&'a [Id<Edge>]> {
    if Arc::ptr_eq(&sel.body, b) { Ok(&sel.edges) } else { fail("E_SELECT", "the edge selection was taken from another solid; select the edges of the solid you blend") }
}
