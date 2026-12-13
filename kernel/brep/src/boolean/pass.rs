//! One boolean pass over a working body: cut topology, per-face arrangement and classification, result assembly.
use super::*;
use super::arrange::*;
use super::events::*;
use super::rules::{boundary_rule, keeps};
use super::weld::*;

/// 3D box of a face: boundary points and a surface grid over its UV box, padded
pub(super) fn face_box(w: &Body, f: Id<Face>, tr: &Trim) -> [f64; 6] {
    let s = w.faces.get(f).surface.as_ref();
    let mut bb = [f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN];
    let mut add = |p: V| for k in 0..3 { bb[2 * k] = bb[2 * k].min(p[k]); bb[2 * k + 1] = bb[2 * k + 1].max(p[k]); };
    for it in tr.loops.iter().flatten() { for &p in &it.p { add(p); } }
    for i in 0..=8 { for j in 0..=8 {
        let q = [tr.bb[0] + (tr.bb[1] - tr.bb[0]) * i as f64 / 8.0, tr.bb[2] + (tr.bb[3] - tr.bb[2]) * j as f64 / 8.0];
        let r = tr.raw(q);
        add(s.ev(r[0], r[1]).p);
    } }
    let pad = 0.05 * (0..3).map(|k| bb[2 * k + 1] - bb[2 * k]).fold(0.0, f64::max) + 1e-6;
    for k in 0..3 { bb[2 * k] -= pad; bb[2 * k + 1] += pad; }
    bb
}

/// pairs of faces of different bodies whose boxes overlap, in (lower id, higher id) order: sweep over the boxes
/// sorted by their lower x
pub(super) fn box_pairs(boxes: &[[f64; 6]], body: &[usize]) -> Vec<(usize, usize)> {
    let mut idx: Vec<usize> = (0..boxes.len()).collect();
    idx.sort_by(|&i, &j| boxes[i][0].total_cmp(&boxes[j][0]).then(i.cmp(&j)));
    let mut out = vec![];
    for (k, &i) in idx.iter().enumerate() {
        for &j in &idx[k + 1..] {
            if boxes[j][0] > boxes[i][1] { break; }
            if body[i] != body[j] && (1..3).all(|a| boxes[i][2 * a] <= boxes[j][2 * a + 1] && boxes[j][2 * a] <= boxes[i][2 * a + 1]) { out.push((i.min(j), i.max(j))); }
        }
    }
    out.sort_unstable();
    out
}

/// the cut topology of the working body: where edges are split, which edges are one, and the cut edges of each face
struct Cuts { split: HashMap<Id<Edge>, Vec<Id<Edge>>>, alias: Alias, cuts: Vec<Vec<Id<Edge>>>, cut_pts: HashMap<Id<Edge>, Vec<V>>, tangent: std::collections::HashSet<Id<Edge>> }

/// per face: its kept regions (and whether each is reversed), region count, dangling cut ends, undecided regions
type FaceRes = (Vec<(Region, bool)>, usize, usize, usize);

/// what the classification of the faces reads
#[derive(Clone, Copy)]
struct Pass<'a> { w: &'a Body, faces: &'a [Id<Face>], body: &'a [usize], starts: &'a [u32], trims: &'a [Trim], boxes: &'a [[f64; 6]], nb: usize, op: Op, eps: f64, cache: &'a FaceCache, workers: usize }

/// event points welded to vertices (existing vertices first; piece ends without events become vertices): the splits
/// per edge and the vertex of each piece point
fn event_vertices(w: &mut Body, pieces: &[Piece], weld_tol: f64) -> (HashMap<Id<Edge>, Vec<(f64, Id<Vertex>)>>, Vec<Vec<Option<Id<Vertex>>>>) {
    let mut weld = Weld { tol: weld_tol, grid: HashMap::new() };
    for (id, v) in w.vertices.iter() { weld.add(id, v.p); }
    let mut splits: HashMap<Id<Edge>, Vec<(f64, Id<Vertex>)>> = HashMap::new();
    let mut pverts: Vec<Vec<Option<Id<Vertex>>>> = vec![];
    for pc in pieces {
        let n = pc.pts.len();
        let mut pv = vec![None; n];
        for i in 0..n {
            if pc.closed && i == n - 1 { pv[i] = pv[0]; continue; }
            if let Some(e0) = pc.ev[i].first() {
                let v = weld.get(w, e0.p);
                for e in &pc.ev[i] {
                    // the vertex tolerance covers every edge end that meets here
                    let d = norm(sub(e.p, w.vertices.get(v).p));
                    let vt = &mut w.vertices.get_mut(v).tol;
                    *vt = vt.max(d);
                    splits.entry(e.e).or_default().push((e.t, v));
                }
                pv[i] = Some(v);
            } else if (!pc.closed && (i == 0 || i == n - 1)) || (pc.closed && i == 0 && pc.ev.iter().all(|e| e.is_empty())) {
                pv[i] = Some(weld.get(w, pc.pts[i]));
            }
        }
        if pc.closed { pv[n - 1] = pv[0]; }
        pverts.push(pv);
    }
    (splits, pverts)
}

/// edges split at their event vertices: the pieces of each split edge
fn split_edges(w: &mut Body, splits: &HashMap<Id<Edge>, Vec<(f64, Id<Vertex>)>>) -> HashMap<Id<Edge>, Vec<Id<Edge>>> {
    let mut split: HashMap<Id<Edge>, Vec<Id<Edge>>> = HashMap::new();
    let mut ekeys: Vec<Id<Edge>> = splits.keys().copied().collect();
    ekeys.sort_unstable_by_key(|e| e.0);
    for e in ekeys {
        let ed = w.edges.get(e).clone();
        let span = ed.t[1] - ed.t[0];
        let mut sp: Vec<(f64, Id<Vertex>)> = splits[&e].iter().filter(|(_, v)| !ed.v.contains(v)).copied().collect();
        sp.sort_by(|x, y| ((x.0 - ed.t[0]) / span).total_cmp(&((y.0 - ed.t[0]) / span)));
        sp.dedup_by_key(|x| x.1);
        if sp.is_empty() { continue; }
        let mut cuts = vec![(ed.t[0], ed.v[0])];
        cuts.extend(sp);
        cuts.push((ed.t[1], ed.v[1]));
        let subs = cuts.windows(2).map(|c| w.edges.push(Edge { curve: ed.curve.clone(), v: [c[0].1, c[1].1], t: [c[0].0, c[1].0], tol: ed.tol, origin: ed.origin })).collect();
        split.insert(e, subs);
    }
    split
}

/// the curve pieces as edges (or the existing edges they run along) and the cuts of each face
fn cut_edges(w: &mut Body, pieces: &[Piece], pverts: &[Vec<Option<Id<Vertex>>>], split: HashMap<Id<Edge>, Vec<Id<Edge>>>, nfaces: usize, weld_tol: f64, st: &mut Stats) -> Cuts {
    // live edges by end vertices, to identify curve pieces running along existing edges
    let mut by_ends: HashMap<(u32, u32), Vec<Id<Edge>>> = HashMap::new();
    let key = |a: Id<Vertex>, b: Id<Vertex>| (a.0.min(b.0), a.0.max(b.0));
    for (id, e) in w.edges.iter() { if !split.contains_key(&id) { by_ends.entry(key(e.v[0], e.v[1])).or_default().push(id); } }
    let alias = alias_edges(w, &mut by_ends, weld_tol);
    let mut cuts: Vec<Vec<Id<Edge>>> = vec![vec![]; nfaces];
    let mut cut_pts: HashMap<Id<Edge>, Vec<V>> = HashMap::new();
    // cut edges where the two surfaces only touch
    let mut tangent: std::collections::HashSet<Id<Edge>> = Default::default();
    for (pc, pv) in pieces.iter().zip(pverts) {
        let idx: Vec<usize> = (0..pc.pts.len()).filter(|&i| pv[i].is_some()).collect();
        for s in idx.windows(2) {
            let (i, j) = (s[0], s[1]);
            let (va, vb) = (pv[i].unwrap(), pv[j].unwrap());
            let (pa, pb) = (w.vertices.get(va).p, w.vertices.get(vb).p);
            let mut p = pc.pts[i..=j].to_vec();
            p[0] = pa;
            *p.last_mut().unwrap() = pb;
            // a piece shorter than the weld tolerance that closes on one vertex is below model resolution
            if va == vb && p.windows(2).map(|q| norm(sub(q[1], q[0]))).sum::<f64>() <= weld_tol { continue; }
            // an exact piece runs along its curve over [ta, tb] (a period further on for a closed piece); the midpoint
            // is the curve's, a traced piece's the point at half its length along the polyline (its middle sample is an
            // end point when it has only its two ends)
            let range = pc.crv.as_ref().map(|c| {
                let ta = t_of(c.as_ref(), pa);
                let mut tb = t_of(c.as_ref(), pb);
                if c.periodic() { while tb <= ta + 1e-12 { tb += 2.0 * PI; } }
                [ta, tb]
            });
            let mid = match (&pc.crv, range) { (Some(c), Some(r)) => c.point(0.5 * (r[0] + r[1])), _ => half_way(&p) };
            let same = by_ends.get(&key(va, vb)).into_iter().flatten().copied().find(|&e| {
                let ed = w.edges.get(e);
                ed.curve.as_deref().map_or(false, |c| { let t = t_of(c, mid); on_edge(ed, c, t).is_some() && norm(sub(c.ev(t).0, mid)) < weld_tol.max(4.0 * SSI_SAG) })
            });
            // an identified edge serves these faces too: its tolerance covers their surfaces (tolerant modelling)
            if let Some(e) = same {
                let ed = w.edges.get(e);
                let c = ed.curve.clone().unwrap();
                let dev = tess(c.as_ref(), ed.t[0], ed.t[1], topo_sag(c.as_ref(), ed.t[0], ed.t[1])).into_iter().map(|t| c.point(t))
                    .map(|q| pc.f.iter().map(|&f| dist(w.faces.get(f).surface.as_ref(), q)).fold(0.0, f64::max)).fold(0.0, f64::max);
                let tol = &mut w.edges.get_mut(e).tol;
                *tol = tol.max(2.0 * dev);
            }
            let e = same.unwrap_or_else(|| {
                let (curve, t, dev): (Arc<dyn Crv>, [f64; 2], f64) = match (&pc.crv, range) {
                    // the exact curve lies on both surfaces: only the end vertices can be off it
                    (Some(c), Some(r)) => (c.clone(), r, norm(sub(c.point(r[0]), pa)).max(norm(sub(c.point(r[1]), pb)))),
                    _ => {
                        let (sa, sb) = (w.faces.get(pc.f[0]).surface.clone(), w.faces.get(pc.f[1]).surface.clone());
                        let dev = p.windows(2).flat_map(|q| [q[0], mulv(addv(q[0], q[1]), 0.5)]).map(|q| dist(sa.as_ref(), q).max(dist(sb.as_ref(), q))).fold(0.0, f64::max);
                        let c = PolyC::new(p.clone());
                        let t = [0.0, c.range().1];
                        (Arc::new(c), t, dev)
                    }
                };
                st.cut_edges += 1;
                let e = w.edges.push(Edge { curve: Some(curve), v: [va, vb], t, tol: (2.0 * dev).max(w.tol), origin: Origin { op: OP_BOOLEAN, src: 0 } });
                by_ends.entry(key(va, vb)).or_default().push(e);
                e
            });
            // the arrangement samples a new exact cut edge at the points its piece already has
            if same.is_none() && pc.crv.is_some() { cut_pts.entry(e).or_insert(p); }
            // a contact cut (also one that is an existing edge, e.g. a cylinder's seam on a touching plane)
            if pc.tangent { tangent.insert(e); }
            for f in pc.f { if !cuts[f.ix()].contains(&e) { cuts[f.ix()].push(e); } }
        }
    }
    Cuts { split, alias, cuts, cut_pts, tangent }
}

impl Pass<'_> {
    /// per face: arrangement, classification against the other bodies, selection. `loops0` of a face whose boundary
    /// was split get the new loops.
    fn classify(&self, loops0: &mut [Vec<Vec<(Id<Edge>, bool)>>], cuts: &Cuts) -> Vec<FaceRes> {
        let Pass { w, faces, body, starts, trims, boxes, nb, op, eps, cache, workers } = *self;
    // a face whose boundary edges were split gets new loops (and a new trim); cuts alone keep both
    let resplit: Vec<bool> = loops0.iter().map(|l| l.iter().flatten().any(|(e, _)| cuts.split.contains_key(e) || cuts.alias.contains_key(e))).collect();
    let touched: Vec<bool> = (0..faces.len()).map(|i| !cuts.cuts[i].is_empty() || resplit[i]).collect();
    for (i, &f) in faces.iter().enumerate() { if resplit[i] { loops0[i] = loops_of(w, f, &cuts.split, &cuts.alias); } }
    let sols: Vec<Solid> = (0..nb).map(|k| {
        let r = starts[k] as usize..starts.get(k + 1).map_or(faces.len(), |&s| s as usize);
        Solid::new(&w, &faces[r.clone()], &trims[r.clone()], &boxes[r])
    }).collect();
    let debug = crate::debug("bool");
    let res: Vec<(Vec<(Region, bool)>, usize, usize, usize)> = par::map(faces.len(), workers, |i| {
        let f = faces[i];
        let fc = w.faces.get(f);
        let s = fc.surface.as_ref();
        // an untouched face away from every other body is outside all of them: kept whole or dropped, by the rule
        if !touched[i] && (0..nb).filter(|&j| j != body[i]).all(|j| !sols[j].near(&boxes[i])) {
            let kept = match (op, body[i] > 0) { (Op::Union, _) | (Op::Difference, false) => vec![(Region { loops: loops0[i].clone(), probe: [0.0; 2] }, false)], _ => vec![] };
            return (kept, 1, 0, 0);
        }
        let own;
        let tr = if resplit[i] { own = cache.trim(&w, f, &loops0[i]); &own } else { &trims[i] };
        let bnd: Vec<Id<Edge>> = loops0[i].iter().flatten().map(|x| x.0).collect();
        let cs: Vec<Id<Edge>> = cuts.cuts[i].iter().copied().filter(|e| !bnd.contains(e)).collect();
        let (regions, dangling) = arrange(&w, s, tr, &cs, &cuts.cut_pts, &cuts.tangent);
        let (n, mut on) = (regions.len(), 0);
        if debug { eprintln!("face {i} (src {}) loops {} cuts {} regions {n} dangling {dangling} trim bb {:?}", fc.origin.src, loops0[i].len(), cs.len(), tr.bb); }
        let kept = regions.into_iter().filter_map(|r| {
            let q = tr.raw(r.probe);
            let d = s.ev(q[0], q[1]);
            let mut on_bodies = vec![];
            for j in (0..nb).filter(|&j| j != body[i]) {
                let side = sols[j].side(d.p, CLASSIFY_TOL);
                if debug { eprintln!("   region loops {} probe {:?} p {:?} vs body {j} -> {side:?}", r.loops.len(), r.probe, d.p); }
                if side == Side::On { on_bodies.push(j); } else if !keeps(op, body[i], j, side == Side::In) { return None; }
            }
            if on_bodies.is_empty() { return Some((r, op == Op::Difference && body[i] > 0)); }
            // on the boundary of other bodies (coincident faces): decided by the material on both sides of the region.
            // The bodies whose boundary holds the region have the same face there: only the lowest body keeps it.
            if body[i] > on_bodies[0] { return None; }
            let n = unit(cross(d.u, d.v));
            let n = if fc.sense { n } else { mulv(n, -1.0) };
            // per body: contains the point `eps` behind / in front of the region (its own body: behind only)
            let near = |k: f64| -> Option<Vec<bool>> {
                let q = addv(d.p, mulv(n, k * eps));
                (0..nb).map(|j| if j == body[i] { Some(k < 0.0) } else { match sols[j].side(if on_bodies.contains(&j) { q } else { d.p }, CLASSIFY_TOL) { Side::On => None, s => Some(s == Side::In) } }).collect()
            };
            let Some((minus, plus)) = near(-1.0).zip(near(1.0)) else { on += 1; return None };
            boundary_rule(op, &minus, &plus).map(|flip| (r, flip))
        }).collect();
        (kept, n, dangling, on)
    });
        res
    }
}

/// the result body from the kept regions: only their vertices and edges
fn assemble(w: &Body, faces: &[Id<Face>], res: Vec<FaceRes>, st: &mut Stats) -> Body {
    // result body
    let mut r = Body { tol: w.tol, ..Default::default() };
    let mut vmap: HashMap<Id<Vertex>, Id<Vertex>> = HashMap::new();
    let mut emap: HashMap<Id<Edge>, Id<Edge>> = HashMap::new();
    let mut shell = vec![];
    for (i, (kept, n, dangling, on)) in res.into_iter().enumerate() {
        st.regions += n; st.dangling += dangling; st.on += on; st.kept += kept.len();
        let fc = w.faces.get(faces[i]);
        for (reg, flip) in kept {
            let mut loops = vec![];
            for mut l in reg.loops {
                if flip { l.reverse(); for c in l.iter_mut() { c.1 = !c.1; } }
                let mut coedges = vec![];
                for (e, sense) in l {
                    let ne = *emap.entry(e).or_insert_with(|| {
                        let mut ed = w.edges.get(e).clone();
                        ed.v = ed.v.map(|v| *vmap.entry(v).or_insert_with(|| r.vertices.push(w.vertices.get(v).clone())));
                        r.edges.push(ed)
                    });
                    coedges.push(r.coedges.push(Coedge { edge: ne, sense }));
                }
                loops.push(r.loops.push(Loop { coedges }));
            }
            shell.push(r.faces.push(Face { surface: fc.surface.clone(), sense: fc.sense != flip, loops, tol: fc.tol, origin: fc.origin }));
        }
    }
    r.shells.push(Shell { faces: shell, closed: true });
    r
}

/// one pass; `unite`: first replace overlapping bodies by their unions (see `boolean_many`)
pub(super) fn many(a: &Body, tools: &[&Body], op: Op, workers: usize, unite: bool, cache: &FaceCache) -> (Body, Stats) {
    let mut st = Stats::default();
    let clock = crate::clock::Instant::now();
    let lap = |what: &str| if crate::debug("time") { eprintln!("  {what}: {:.2} ms", clock.elapsed().as_secs_f64() * 1e3); };
    let mut w = a.clone();
    w.tol = tools.iter().fold(a.tol, |t, b| t.max(b.tol));
    let mut starts = vec![0u32];
    let mut vstarts = vec![0u32];
    for t in tools { vstarts.push(w.vertices.len() as u32); starts.push(append(&mut w, t)); }
    let weld_tol = w.tol.max(1e-7);
    merge_vertices(&mut w, &vstarts, weld_tol);
    let nb = starts.len();
    let faces: Vec<Id<Face>> = w.faces.ids().collect();
    let body: Vec<usize> = faces.iter().map(|f| starts.partition_point(|&s| s <= f.0) - 1).collect();
    let mut loops0: Vec<Vec<Vec<(Id<Edge>, bool)>>> = faces.iter().map(|&f| loops_of(&w, f, &HashMap::new(), &Alias::new())).collect();
    lap("merge, loops");
    let (trims, boxes): (Vec<Trim>, Vec<[f64; 6]>) = par::map(faces.len(), workers, |i| cache.get(&w, faces[i], &loops0[i], || {
        let t = cache.trim(&w, faces[i], &loops0[i]);
        let bb = face_box(&w, faces[i], &t);
        (t, bb)
    })).into_iter().unzip();
    lap("trims");
    // offset for the boundary rule: small against the model, large against the classification tolerance
    let diag = (0..3).map(|k| { let (lo, hi) = boxes.iter().fold((f64::MAX, f64::MIN), |(l, h), b| (l.min(b[2 * k]), h.max(b[2 * k + 1]))); (hi - lo).max(0.0).powi(2) }).sum::<f64>().sqrt();
    let eps = (1e-5 * diag).max(10.0 * CLASSIFY_TOL);
    if unite && op != Op::Intersection && nb > 2 {
        // bodies cut against each other: the tools of a difference, all bodies of a union
        let first = (op == Op::Difference) as usize;
        let bb: Vec<[f64; 6]> = (first..nb).map(|k| {
            let mut x = [f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN];
            for b in boxes.iter().zip(&body).filter(|(_, bk)| **bk == k).map(|(b, _)| b) { for c in 0..3 { x[2 * c] = x[2 * c].min(b[2 * c]); x[2 * c + 1] = x[2 * c + 1].max(b[2 * c + 1]); } }
            x
        }).collect();
        let mut dsu = Dsu::new(bb.len());
        for (i, j) in box_pairs(&bb, &(0..bb.len()).collect::<Vec<_>>()) { dsu.union(i as u32, j as u32); }
        let roots: Vec<u32> = (0..bb.len() as u32).map(|i| dsu.find(i)).collect();
        if roots.iter().enumerate().any(|(i, &r)| r != i as u32) {
            let all: Vec<&Body> = std::iter::once(a).chain(tools.iter().copied()).collect();
            let mut united: Vec<Body> = vec![];
            for i in (0..roots.len()).filter(|&i| roots[i] == i as u32) {
                let members: Vec<usize> = (0..roots.len()).filter(|&m| roots[m] == i as u32).map(|m| m + first).collect();
                united.push(members[1..].iter().fold(all[members[0]].clone(), |acc, &m| many(&acc, &[all[m]], Op::Union, workers, false, cache).0));
            }
            let head: Body = if first == 1 { a.clone() } else { united.remove(0) };
            return many(&head, &united.iter().collect::<Vec<_>>(), op, workers, false, cache);
        }
    }
    let pairs: Vec<(Id<Face>, Id<Face>)> = box_pairs(&boxes, &body).into_iter().map(|(i, j)| (faces[i], faces[j])).collect();
    st.pairs = pairs.len();
    lap("trims, boxes, pairs");
    let pieces: Vec<Piece> = par::map(pairs.len(), workers, |i| pair_pieces(&w, &trims, weld_tol, pairs[i].0, pairs[i].1)).into_iter().flatten().collect();
    st.pieces = pieces.len();
    lap(&format!("face-pair intersections (tol {:.1e}, weld {weld_tol:.1e})", w.tol));

    let (splits, pverts) = event_vertices(&mut w, &pieces, weld_tol);
    let split = split_edges(&mut w, &splits);
    let cuts = cut_edges(&mut w, &pieces, &pverts, split, faces.len(), weld_tol, &mut st);
    lap("vertices, splits, cut edges");
    let pass = Pass { w: &w, faces: &faces, body: &body, starts: &starts, trims: &trims, boxes: &boxes, nb, op, eps, cache, workers };
    let res = pass.classify(&mut loops0, &cuts);
    lap("arrangements + classification");
    let r = assemble(&w, &faces, res, &mut st);
    lap("result");
    (r, st)
}
