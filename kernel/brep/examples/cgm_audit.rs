//! Coedge audit of a CGM IR, one TSV line per coedge of a face (no meshing): where its ends and middle lie against the
//! rest of the model. The evidence for "kernel or decoder input" per failing face.
//!   FACE COEDGE EDGE SURFKIND PCKIND SENSE END0 END1 MID WINDU WINDV SPAN RANGE
//! END0/END1: distance of the coedge's end (t0 = the edge's first vertex, t1 = the second) from the vertex's consensus
//! point (the point most coedge ends of that vertex agree on within 1e-6 of the part's size; -1 when no two agree).
//! MID: distance from the coedge's middle to the polyline of the edge's nearest other coedge (-1: none). These are
//! fractions of the part's diagonal (edge ends of the solids). WINDU/WINDV: the face's loops' net winding in whole
//! periods of the surface (a bounded face has none: a loop that winds once alone bounds an unbounded region). SPAN: the
//! angle a circle p-curve's range sweeps (radians; -1 for other p-curves). RANGE: |t1 - t0|.
//! Usage: cgm_audit IR
use brep::cgm::*;
use brep::geom::*;
use std::collections::HashMap;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let m = Model::read(&std::fs::read(&a[1]).unwrap()).unwrap();
    let solids: Vec<usize> = (0..m.shells.len()).filter(|&i| m.shells[i].solid).collect();
    let b = brep::cgm_mesh::edge_bbox(&m, &solids);
    let diag = ((b[3] - b[0]).powi(2) + (b[4] - b[1]).powi(2) + (b[5] - b[2]).powi(2)).sqrt().max(1e-300);
    let usable = |f: &Face, c: usize| m.bad_surface[f.surface].is_none() && m.bad_pcurve[m.coedges[c].pcurve].is_none();
    let mut ends: HashMap<usize, Vec<V>> = HashMap::new();
    let mut by_edge: HashMap<usize, Vec<usize>> = HashMap::new();
    for f in &m.faces { for c in f.loops.iter().flat_map(|l| l.clone()) {
        if !usable(f, c) { continue; }
        let ce = &m.coedges[c];
        let e = m.edges[ce.edge];
        for (k, v) in [(0, e[0]), (1, e[1])] { let p = m.point(ce, ce.t[k]); if p.iter().all(|x| x.is_finite()) { ends.entry(v).or_default().push(p); } }
        by_edge.entry(ce.edge).or_default().push(c);
    } }
    let tol = 1e-6 * diag;
    let consensus: HashMap<usize, V> = ends.iter().filter_map(|(&v, ps)| {
        let best = ps.iter().map(|&p| (ps.iter().filter(|&&q| norm(sub(p, q)) <= tol).count(), p)).max_by_key(|x| x.0)?;
        (best.0 >= 2).then_some((v, best.1))
    }).collect();
    let poly = |c: usize| -> Vec<V> { let ce = &m.coedges[c]; (0..=128).map(|k| m.point(ce, ce.t[0] + (ce.t[1] - ce.t[0]) * k as f64 / 128.0)).collect() };
    let seg = |p: V, a: V, b: V| { let d = sub(b, a); let l = dot(d, d); let t = if l > 0.0 { (dot(sub(p, a), d) / l).clamp(0.0, 1.0) } else { 0.0 }; norm(sub(p, addv(a, mulv(d, t)))) };
    // winding of a face: its loops chained end to start (each coedge shifted by whole periods), the closing gap in periods
    let winding = |f: &Face| -> [i64; 2] {
        let per = m.surfaces[f.surface].periods();
        let mut w = [0i64; 2];
        for l in &f.loops {
            let cs: Vec<usize> = l.clone().collect();
            let ends = |c: usize, dir: i32| { let ce = &m.coedges[c]; let e = m.edges[ce.edge]; if ce.sense * dir > 0 { (e[0], e[1]) } else { (e[1], e[0]) } };
            let Some(dir) = [1, -1].into_iter().find(|&d| (0..cs.len()).all(|j| ends(cs[j], d).1 == ends(cs[(j + 1) % cs.len()], d).0)) else { continue };
            let mut prev: Option<[f64; 2]> = None;
            let mut first: Option<[f64; 2]> = None;
            let mut shift = [0.0f64; 2];
            for &c in &cs {
                let ce = &m.coedges[c];
                let pc = &m.pcurves[ce.pcurve].1;
                let (mut s0, mut s1) = if ce.sense * dir > 0 { (pc.uv(ce.t[0]), pc.uv(ce.t[1])) } else { (pc.uv(ce.t[1]), pc.uv(ce.t[0])) };
                for a in 0..2 { if per[a] > 0.0 { if let Some(p) = prev { shift[a] = ((p[a] - s0[a]) / per[a]).round() * per[a]; } } s0[a] += shift[a]; s1[a] += shift[a]; }
                first.get_or_insert(s0);
                prev = Some(s1);
            }
            if let (Some(a), Some(b)) = (first, prev) { for k in 0..2 { if per[k] > 0.0 { w[k] += ((b[k] - a[k]) / per[k]).round() as i64; } } }
        }
        w
    };
    for f in &m.faces {
        let w = winding(f);
        for c in f.loops.iter().flat_map(|l| l.clone()) {
        if !usable(f, c) { continue; }
        let ce = &m.coedges[c];
        let e = m.edges[ce.edge];
        let end = |k: usize, v: usize| consensus.get(&v).map_or(-1.0, |q| norm(sub(m.point(ce, ce.t[k]), *q)) / diag);
        let mid = m.point(ce, 0.5 * (ce.t[0] + ce.t[1]));
        let others: Vec<usize> = by_edge[&ce.edge].iter().copied().filter(|&o| o != c).collect();
        let mid_dev = if others.is_empty() { -1.0 } else { others.iter().map(|&o| { let q = poly(o); q.windows(2).map(|w| seg(mid, w[0], w[1])).fold(f64::MAX, f64::min) }).fold(f64::MAX, f64::min) / diag };
        let span = if let PCurve::Circle { r, s, .. } = m.pcurves[ce.pcurve].1.as_ref() { (ce.t[1] - ce.t[0]).abs() / (r * s).abs() } else { -1.0 };
        println!("{}\t{c}\t{}\t{}\t{}\t{}\t{:.3e}\t{:.3e}\t{:.3e}\t{}\t{}\t{span:.6}\t{:.3e}", f.id, ce.edge, m.surface_kinds[f.surface], m.pcurve_kinds[ce.pcurve], ce.sense, end(0, e[0]), end(1, e[1]), mid_dev, w[0], w[1], (ce.t[1] - ce.t[0]).abs());
    } }
}
