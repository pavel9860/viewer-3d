//! Diagnostics of one model, one subcommand each (the evidence behind "kernel or decoder input" for a failing face).
//! CGM IR (from `cadcli cgm PART IR`):
//!   diag audit IR ...      coedge audit, one TSV line per coedge of a face
//!   diag edge IR EDGE      the uses of one edge
//!   diag edges IR KIND     edges between a surface kind and other faces: off-surface distances and end gaps
//!   diag face IR FACE      one face's loops in UV
//!   diag loops IR FACE...  loop gaps in 3D and UV per face
//!   diag tri IR FACE U0 V0 U1 V1 U2 V2   one triangle against the surface normals
//! STEP:
//!   diag trim FILE.stp STEP_FACE_ID [SAG] [DUMP_FILE]   loops in UV and the triangulation area
//!   diag off FILE.stp STEP_FACE_ID...                  how far a face's edge points lie off its surface
//! Each subcommand's own usage is in the doc comment of its module.

/// Coedge audit of a CGM IR, one TSV line per coedge of a face (no meshing): where its ends and middle lie against the
/// rest of the model. The evidence for "kernel or decoder input" per failing face.
/// FACE COEDGE EDGE SURFKIND PCKIND SENSE END0 END1 MID WINDU WINDV SPAN RANGE
/// END0/END1: distance of the coedge's end (t0 = the edge's first vertex, t1 = the second) from the vertex's consensus
/// point (the point most coedge ends of that vertex agree on within 1e-6 of the part's size; -1 when no two agree).
/// MID: distance from the coedge's middle to the polyline of the edge's nearest other coedge (-1: none). These are
/// fractions of the part's diagonal (edge ends of the solids). WINDU/WINDV: the face's loops' net winding in whole
/// periods of the surface (a bounded face has none: a loop that winds once alone bounds an unbounded region). SPAN: the
/// angle a circle p-curve's range sweeps (radians; -1 for other p-curves). RANGE: |t1 - t0|.
/// Usage: cgm_audit IR
mod audit {
    use cgmir::cgm::*;
    use brep::geom::*;
    use std::collections::HashMap;
    pub fn run(a: &[String]) {
        let m = Model::read(&std::fs::read(&a[1]).unwrap()).unwrap();
        let solids: Vec<usize> = (0..m.shells.len()).filter(|&i| m.shells[i].solid).collect();
        let b = cgmir::cgm_mesh::edge_bbox(&m, &solids);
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
                    for a in 0..2 { if per[a] > 0.0 && let Some(p) = prev { shift[a] = ((p[a] - s0[a]) / per[a]).round() * per[a]; } s0[a] += shift[a]; s1[a] += shift[a]; }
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
}

/// The uses of one CGM edge: per coedge its face (id, surface kind), p-curve kind, parameter range, UV and 3D
/// ends and middle.
/// Usage: cgm_edge IR EDGE
mod edge {
    use cgmir::cgm::*;
    pub fn run(a: &[String]) {
        let m = Model::read(&std::fs::read(&a[1]).unwrap()).unwrap();
        let e: usize = a[2].parse().unwrap();
        println!("edge {e}: vertices {:?} tolerance {:e}", m.edges[e], m.edge_tol(e));
        for f in &m.faces {
            for (li, l) in f.loops.iter().enumerate() {
                for c in l.clone().filter(|&c| m.coedges[c].edge == e) {
                    let ce = &m.coedges[c];
                    let pc = &m.pcurves[ce.pcurve].1;
                    let mid = (ce.t[0] + ce.t[1]) / 2.0;
                    println!("  face {} (surface kind {}) loop {li} of {}, coedge {c} sense {} p-curve kind {} t {:?}", f.id, m.surface_kinds[f.surface], f.loops.len(), ce.sense, m.pcurve_kinds[ce.pcurve], ce.t);
                    println!("    uv {:?} {:?} {:?}", pc.uv(ce.t[0]), pc.uv(mid), pc.uv(ce.t[1]));
                    println!("    3D {:?} {:?} {:?}", m.point(ce, ce.t[0]), m.point(ce, mid), m.point(ce, ce.t[1]));
                }
            }
        }
    }
}

/// Edges between a surface of the given IR kind and another face: how far the kind's coedge points lie off the
/// other face's surface (ends and middle), against the end gap between the two coedges.
/// Usage: cgm_edges IR KIND
mod edges {
    use cgmir::cgm::*;
    use brep::geom::*;
    pub fn run(a: &[String]) {
        let m = Model::read(&std::fs::read(&a[1]).unwrap()).unwrap();
        let kind: u32 = a[2].parse().unwrap();
        let mut by_edge: std::collections::HashMap<usize, Vec<(usize, usize)>> = Default::default();
        for f in &m.faces { for l in &f.loops { for c in l.clone() { by_edge.entry(m.coedges[c].edge).or_default().push((c, f.surface)); } } }
        let (mut n, mut off, mut mid_off, mut gap) = (0, 0.0f64, 0.0f64, 0.0f64);
        let mut worst = vec![];
        for cs in by_edge.values().filter(|cs| cs.len() == 2) {
            let Some(&(cf, _)) = cs.iter().find(|x| m.surface_kinds[x.1] == kind) else { continue };
            let &(co, so) = cs.iter().find(|x| x.0 != cf).unwrap();
            if m.surface_kinds[so] == kind { continue; }
            let (a, b) = (&m.coedges[cf], &m.coedges[co]);
            let s = m.surfaces[so].as_ref();
            let on = |p: V| { let uv = s.uv_of(p); norm(sub(s.ev(uv[0], uv[1]).p, p)) };
            let e = [on(m.point(a, a.t[0])), on(m.point(a, a.t[1]))];
            let mo = on(m.point(a, (a.t[0] + a.t[1]) / 2.0));
            let (pa, pb) = ([m.point(a, a.t[0]), m.point(a, a.t[1])], [m.point(b, b.t[0]), m.point(b, b.t[1])]);
            let d = |x: V, y: V| norm(sub(x, y));
            let g = d(pa[0], pb[0]).max(d(pa[1], pb[1])).min(d(pa[0], pb[1]).max(d(pa[1], pb[0])));
            n += 1;
            off = off.max(e[0].max(e[1]));
            mid_off = mid_off.max(mo);
            gap = gap.max(g);
            worst.push((mo, m.surface_kinds[so], m.pcurve_kinds[b.pcurve], g));
        }
        worst.sort_by(|x, y| y.0.total_cmp(&x.0));
        println!("{n} edges: off the other surface ends {off:.1e} middle {mid_off:.1e}; end gap {gap:.1e}; worst (middle off, other kind, other p-curve kind, gap) {:?}", &worst[..worst.len().min(4)]);
    }
}

/// One CGM face's loops in UV: per loop the direction, coedges (p-curve kind, edge, sense, UV start -> end) and
/// the UV gap where the loop does not close.
/// Usage: cgm_face IR FACE_ID
mod face {
    use cgmir::cgm::*;
    pub fn run(a: &[String]) {
        let m = Model::read(&std::fs::read(&a[1]).unwrap()).unwrap();
        let id: u32 = a[2].parse().unwrap();
        let f = m.faces.iter().find(|f| f.id == id).unwrap();
        println!("face {id}: surface kind {} sense {} dom {:?} periods {:?}, {} loops", m.surface_kinds[f.surface], f.sense, m.surfaces[f.surface].dom(), m.surfaces[f.surface].periods(), f.loops.len());
        for (li, l) in f.loops.iter().enumerate() {
            let mut ends = vec![];
            for c in l.clone() {
                let ce = &m.coedges[c];
                let pc = &m.pcurves[ce.pcurve].1;
                let (s, e) = (pc.uv(ce.t[0]), pc.uv(ce.t[1]));
                println!("  loop {li} coedge {c}: p-curve kind {} edge {} {:?} sense {} uv ({:.5}, {:.5}) -> ({:.5}, {:.5})", m.pcurve_kinds[ce.pcurve], ce.edge, m.edges[ce.edge], ce.sense, s[0], s[1], e[0], e[1]);
                ends.push(if ce.sense > 0 { (s, e) } else { (e, s) });
            }
            let gaps: Vec<f64> = (0..ends.len()).map(|k| { let (a, b) = (ends[k].1, ends[(k + 1) % ends.len()].0); (a[0] - b[0]).hypot(a[1] - b[1]) }).collect();
            println!("  loop {li} UV gaps between consecutive coedges (stored senses): {:?}", gaps.iter().map(|g| format!("{g:.1e}")).collect::<Vec<_>>());
        }
    }
}

/// Per listed face: the largest gap between consecutive coedges of its loops in 3D and in UV (loop direction as
/// the mesher chains it), and the largest distance from a coedge's midpoint to its partner coedge (the other use
/// of the same edge), one line per face: ID SURFACE_KIND GAP_3D GAP_UV PARTNER_OFF.
/// Usage: cgm_loops IR FACE_ID...
mod loops {
    use cgmir::cgm::*;
    use brep::geom::*;
    pub fn run(a: &[String]) {
        let m = Model::read(&std::fs::read(&a[1]).unwrap()).unwrap();
        let mut uses: std::collections::HashMap<usize, Vec<usize>> = Default::default();
        for f in &m.faces { for l in &f.loops { for c in l.clone() { uses.entry(m.coedges[c].edge).or_default().push(c); } } }
        let poly = |c: usize| -> Vec<V> { let ce = &m.coedges[c]; (0..=256).map(|k| m.point(ce, ce.t[0] + (ce.t[1] - ce.t[0]) * k as f64 / 256.0)).collect() };
        let seg = |p: V, a: V, b: V| { let d = sub(b, a); let l = dot(d, d); let t = if l > 0.0 { (dot(sub(p, a), d) / l).clamp(0.0, 1.0) } else { 0.0 }; norm(sub(p, addv(a, mulv(d, t)))) };
        for id in a[2..].iter().map(|x| x.parse::<u32>().unwrap()) {
            let f = m.faces.iter().find(|f| f.id == id).unwrap();
            let (mut g3, mut guv) = (0.0f64, 0.0f64);
            for l in &f.loops {
                let ends = |dir: i32| -> Vec<((V, [f64; 2]), (V, [f64; 2]))> {
                    l.clone().map(|c| {
                        let ce = &m.coedges[c];
                        let pc = &m.pcurves[ce.pcurve].1;
                        let at = |t: f64| (m.point(ce, t), pc.uv(t));
                        if ce.sense * dir > 0 { (at(ce.t[0]), at(ce.t[1])) } else { (at(ce.t[1]), at(ce.t[0])) }
                    }).collect()
                };
                // the direction whose 3D chaining is tighter
                let gap = |e: &Vec<((V, [f64; 2]), (V, [f64; 2]))>| (0..e.len()).map(|k| norm(sub(e[k].1 .0, e[(k + 1) % e.len()].0 .0))).fold(0.0, f64::max);
                let (e1, e2) = (ends(1), ends(-1));
                let e = if gap(&e1) <= gap(&e2) { e1 } else { e2 };
                g3 = g3.max(gap(&e));
                // UV gaps after shifting each coedge by whole periods to start where the previous one ended
                let per = m.surfaces[f.surface].periods();
                let mut shift = [0.0f64; 2];
                let mut prev_end: Option<[f64; 2]> = None;
                let mut first: Option<[f64; 2]> = None;
                #[allow(clippy::needless_range_loop)] for k in 0..e.len() {
                    let (mut st, mut en) = (e[k].0 .1, e[k].1 .1);
                    for a in 0..2 {
                        if per[a] > 0.0 && let Some(pe) = prev_end { shift[a] = ((pe[a] - st[a]) / per[a]).round() * per[a]; }
                        st[a] += shift[a];
                        en[a] += shift[a];
                    }
                    if let Some(pe) = prev_end { guv = guv.max((pe[0] - st[0]).hypot(pe[1] - st[1])); }
                    first.get_or_insert(st);
                    prev_end = Some(en);
                }
                if let (Some(a), Some(b)) = (first, prev_end) { guv = guv.max((a[0] - b[0]).hypot(a[1] - b[1])); }
            }
            let mut off = 0.0f64;
            for c in f.loops.iter().flat_map(|l| l.clone()) {
                let ce = &m.coedges[c];
                let mid = m.point(ce, (ce.t[0] + ce.t[1]) / 2.0);
                for &o in uses[&ce.edge].iter().filter(|&&o| o != c) {
                    let q = poly(o);
                    off = off.max(q.windows(2).map(|w| seg(mid, w[0], w[1])).fold(f64::MAX, f64::min));
                }
            }
            println!("{id} {} {g3:.3e} {guv:.3e} {off:.3e}", m.surface_kinds[f.surface]);
        }
    }
}

/// One triangle of a face given by its three (u, v): the surface points, the triangle's geometric normal and the surface
/// normal Su x Sv at each corner, and their dots.
/// Usage: cgm_tri IR FACE U0 V0 U1 V1 U2 V2
mod tri {
    use cgmir::cgm::*;
    use brep::geom::*;
    pub fn run(a: &[String]) {
        let m = Model::read(&std::fs::read(&a[1]).unwrap()).unwrap();
        let id: u32 = a[2].parse().unwrap();
        let f = m.faces.iter().find(|f| f.id == id).unwrap();
        let s = m.surfaces[f.surface].as_ref();
        let q: Vec<[f64; 2]> = (0..3).map(|k| [a[3 + 2 * k].parse().unwrap(), a[4 + 2 * k].parse().unwrap()]).collect();
        let d: Vec<D2> = q.iter().map(|q| s.ev(q[0], q[1])).collect();
        let g = cross(sub(d[1].p, d[0].p), sub(d[2].p, d[0].p));
        println!("geometric normal {:?}", unit(g));
        for (k, d) in d.iter().enumerate() {
            let n = unit(cross(d.u, d.v));
            println!("corner {k}: point {:?} Su x Sv {:?} dot {:.3}", d.p, n, dot(unit(g), n));
        }
    }
}

/// Debug one imported face: loops in UV (areas, extents, items), triangulation area.
/// Usage: face_dbg FILE.stp STEP_FACE_ID [SAG] [DUMP_FILE]
mod trim {
    use brep::trim::area;
    pub fn run(a: &[String]) {
        let im = step::import(&a[1]).unwrap();
        let id: u32 = a[2].parse().unwrap();
        let (fid, fc) = im.body.faces.iter().find(|(_, f)| f.origin.src == id).unwrap();
        let sag: f64 = a.get(3).and_then(|x| x.parse().ok()).unwrap_or(brep::trim::SAG);
        let loops: Vec<Vec<_>> = im.body.face_loops(fid);
        let t = brep::trim::Trim::with_sag(&im.body, fc.surface.as_ref(), fc.sense, &loops, sag);
        let rings: Vec<Vec<[f64; 2]>> = t.polygons().to_vec();
        let (pts, tris) = brep::tri::triangulate(&rings);
        let want: f64 = rings.iter().map(|r| area(r)).sum();
        let got: f64 = tris.iter().map(|x| area(&[pts[x[0]], pts[x[1]], pts[x[2]]])).sum();
        println!("triangulation: {} triangles, area {got:.6e} of {want:.6e}", tris.len());
        if let Some(d) = a.get(4) { std::fs::write(d, rings.iter().map(|r| r.iter().map(|q| format!("{} {}", q[0], q[1])).collect::<Vec<_>>().join(";")).collect::<Vec<_>>().join("\n")).unwrap(); }
        println!("face #{id} sense {} dom {:?} per {:?} sg {}", fc.sense, fc.surface.dom(), t.per, t.sg);
        for (i, (l, p)) in t.loops.iter().zip(t.polygons()).enumerate() {
            println!(" loop {i}: area {:.4e}, {} pts, items {}", area(p), p.len(), l.len());
            for it in l { println!("   edge #{} sense {} {} pts uv {:?} -> {:?}", im.body.edges.get(it.e).origin.src, it.sense, it.uv.len(), it.uv[0], it.uv[it.uv.len() - 1]); }
        }
    }
}

/// How far a face's edge points lie off its surface (model units, and mm with the import's scale).
/// Usage: face_off FILE.stp STEP_FACE_ID...
mod off {
    use brep::geom::*;
    pub fn run(a: &[String]) {
        let im = step::import(&a[1]).unwrap();
        for id in a[2..].iter().map(|x| x.parse::<u32>().unwrap()) {
            let (fid, fc) = im.body.faces.iter().find(|(_, f)| f.origin.src == id).unwrap();
            let s = fc.surface.as_ref();
            let t = brep::trim::Trim::with_sag(&im.body, s, fc.sense, &im.body.face_loops(fid), 1e-7);
            for it in t.loops.iter().flatten() {
                let (mut worst, mut at) = (0.0f64, 0);
                for (k, &p) in it.p.iter().enumerate() {
                    let uv = uv_newton(s, p);
                    let d = norm(sub(s.ev(uv[0], uv[1]).p, p));
                    if d > worst { worst = d; at = k; }
                }
                println!("face #{id} edge #{} pts {} worst off-surface {:.3e} mm at point {at}", im.body.edges.get(it.e).origin.src, it.p.len(), worst * im.diag);
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("audit") => audit::run(&args),
        Some("edge") => edge::run(&args),
        Some("edges") => edges::run(&args),
        Some("face") => face::run(&args),
        Some("loops") => loops::run(&args),
        Some("tri") => tri::run(&args),
        Some("trim") => trim::run(&args),
        Some("off") => off::run(&args),
    _ => { eprintln!("usage: diag audit|edge|edges|face|loops|tri IR ... | trim|off FILE.stp ... (see the doc comment)"); std::process::exit(2) }
    }
}
