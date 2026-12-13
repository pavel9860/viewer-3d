//! Intersection pieces of face pairs: SSI curves restricted to both faces, imprints of coincident faces, and the exact
//! points where they meet the faces' edges.
use super::*;
use super::contact::*;

#[derive(Clone)]
pub(super) struct Ev { pub(super) e: Id<Edge>, pub(super) t: f64, pub(super) p: V }

/// part of an intersection curve inside both faces; `ev[i]` = edges point i lies on. `crv` is the exact curve
/// the points lie on (closed-form intersections); traced curves have none: the polyline is the curve.
/// `tangent`: the surfaces touch along the piece (parallel normals): it separates no material, see `arrange`
pub(super) struct Piece { pub(super) f: [Id<Face>; 2], pub(super) pts: Vec<V>, pub(super) ev: Vec<Vec<Ev>>, pub(super) closed: bool, pub(super) crv: Option<Arc<dyn Crv>>, pub(super) tangent: bool }

/// an intersection curve of two surfaces, before restriction to the faces
/// `own`: the boundary edge (and the index of its face in the pair) a coincident face's edge curve is, see `imprint`
pub(super) struct Raw { pub(super) pts: Vec<V>, pub(super) closed: bool, pub(super) crv: Option<Arc<dyn Crv>>, pub(super) sag: f64, pub(super) own: Option<(Id<Edge>, usize)> }

/// the point at half the length of a polyline
pub(super) fn half_way(p: &[V]) -> V {
    let len: f64 = p.windows(2).map(|q| norm(sub(q[1], q[0]))).sum();
    let mut left = 0.5 * len;
    for q in p.windows(2) {
        let l = norm(sub(q[1], q[0]));
        if l >= left && l > 0.0 { return addv(q[0], mulv(sub(q[1], q[0]), left / l)); }
        left -= l;
    }
    p[p.len() / 2]
}

/// t moved by whole periods into the edge's range (within a relative slack), if possible
pub(super) fn on_edge(e: &Edge, c: &dyn Crv, t: f64) -> Option<f64> {
    let span = e.t[1] - e.t[0];
    let ks: &[f64] = if c.periodic() { &[0.0, 1.0, -1.0, 2.0, -2.0] } else { &[0.0] };
    ks.iter().map(|k| t + k * 2.0 * PI).find(|t| { let l = (t - e.t[0]) / span; (-1e-7..=1.0 + 1e-7).contains(&l) })
}

/// distance between the 3D segments ab and cd
pub(super) fn seg_dist3(a: V, b: V, c: V, d: V) -> f64 {
    let (u, v, w) = (sub(b, a), sub(d, c), sub(a, c));
    let (uu, uv, vv, uw, vw) = (dot(u, u), dot(u, v), dot(v, v), dot(u, w), dot(v, w));
    let den = uu * vv - uv * uv;
    let mut s = if den > 1e-30 * uu * vv { ((uv * vw - vv * uw) / den).clamp(0.0, 1.0) } else { 0.0 };
    let mut t = if vv > 0.0 { ((vw + s * uv) / vv).clamp(0.0, 1.0) } else { 0.0 };
    s = if uu > 0.0 { ((t * uv - uw) / uu).clamp(0.0, 1.0) } else { 0.0 };
    t = if vv > 0.0 { ((vw + s * uv) / vv).clamp(0.0, 1.0) } else { 0.0 };
    norm(sub(addv(a, mulv(u, s)), addv(c, mulv(v, t))))
}

/// exact points where the polyline `pts` (on the face's surface and on `other`) crosses or touches the face's edges
/// event points within `weld` of a polyline point are that point. `own`: the polyline is the boundary edge `own` of a
/// face on the same surface as this one (`other` is that surface): its meetings with this face's edges are those of
/// the two curves, and both edges get the event (an edge running along `own` has no isolated meeting)
pub(super) fn boundary_events(w: &Body, tr: &Trim, s: &dyn Surf, other: &dyn Surf, weld: f64, sag: f64, own: Option<Id<Edge>>, pts: &mut Vec<V>, ev: &mut Vec<Vec<Ev>>) {
    // a chord is within the samplings' tolerances of its curve, so a touch may show as a gap of that size in UV
    let touch = TOUCH + 2.0 * (tr.sag + sag) * tr.uv_scale;
    let uvs: Vec<P2> = pts.iter().map(|&p| tr.uv(s, p)).collect();
    let segs: Vec<(P2, P2)> = (0..pts.len() - 1).map(|j| (uvs[j], tr.unwrap(Some(uvs[j]), uvs[j + 1]))).collect();
    // per sheet, the boundary segments near the whole polyline: the only ones any of its chords can meet
    let shifts = tr.shifts();
    let cands: Vec<Vec<(&Item, usize)>> = shifts.iter().map(|sh| {
        let mut bb = [f64::MAX, f64::MIN, f64::MAX, f64::MIN];
        for &(a, b) in &segs { for q in [a, b] { bb = [bb[0].min(q[0] + sh[0] - touch), bb[1].max(q[0] + sh[0] + touch), bb[2].min(q[1] + sh[1] - touch), bb[3].max(q[1] + sh[1] + touch)]; } }
        let mut v = vec![];
        if !(bb[1] < tr.bb[0] || bb[0] > tr.bb[1] || bb[3] < tr.bb[2] || bb[2] > tr.bb[3]) { tr.each_segment_near(bb, |it, j| v.push((it, j))); }
        v.sort_unstable_by_key(|&(it, j)| (it as *const Item as usize, j));
        v.dedup_by_key(|&mut (it, j)| (it as *const Item as usize, j));
        v
    }).collect();
    if cands.iter().all(|c| c.is_empty()) { return; }
    let (mut k, mut jj) = (0, 0);
    while jj < segs.len() {
        let (p0, p1) = (pts[k], pts[k + 1]);
        let (a, b) = segs[jj];
        jj += 1;
        let mut hits: Vec<(f64, Ev)> = vec![];
        for (sh, cand) in shifts.iter().zip(&cands) {
            let (a, b) = ([a[0] + sh[0], a[1] + sh[1]], [b[0] + sh[0], b[1] + sh[1]]);
            let bb = [a[0].min(b[0]) - touch, a[0].max(b[0]) + touch, a[1].min(b[1]) - touch, a[1].max(b[1]) + touch];
            {
                for &(it, j) in cand {
                    let ed = w.edges.get(it.e);
                    let Some(c) = ed.curve.as_deref() else { continue };
                    let (c0, c1) = (it.uv[j], it.uv[j + 1]);
                    if c0[0].max(c1[0]) < bb[0] || c0[0].min(c1[0]) > bb[1] || c0[1].max(c1[1]) < bb[2] || c0[1].min(c1[1]) > bb[3] { continue; }
                    let (sa, sb, crossing) = match seg_cross(a, b, c0, c1) {
                        Some((x, y)) => (x, y, true),
                        None if seg_dist(a, b, c0, c1) <= touch => (0.5, 0.5, false),
                        None => continue,
                    };
                    let g = addv(p0, mulv(sub(p1, p0), sa));
                    // the chords of both polylines are within their tolerances of the curves: chords that meet (or touch)
                    // farther apart in space than that are no event
                    let apart = if crossing { norm(sub(g, addv(it.p[j], mulv(sub(it.p[j + 1], it.p[j]), sb)))) } else { seg_dist3(p0, p1, it.p[j], it.p[j + 1]) };
                    if apart > 3.0 * (tr.sag + sag) + weld { continue; }
                    let tg = it.t[j] + (it.t[j + 1] - it.t[j]) * sb;
                    let oc = own.and_then(|o| w.edges.get(o).curve.as_deref());
                    let (t, res, t_own) = match oc {
                        Some(o) => { let (s1, t, res) = curve_curve(o, c, t_of(o, g), tg); (t, res, Some(s1)) }
                        None => { let (t, res) = curve_surface(c, other, tg, g); (t, res, None) }
                    };
                    if !(res <= ACC) { continue; }
                    let Some(t) = on_edge(ed, c, t) else { continue };
                    // an edge running on the other surface overlaps it: no isolated point (its ends come from other edges)
                    let h = 1e-3 * (ed.t[1] - ed.t[0]);
                    let runs_on = |x: f64| match oc { Some(o) => { let q = c.ev(x).0; norm(sub(o.point(t_of(o, q)), q)) <= weld } None => dist(other, c.ev(x).0) <= ACC };
                    if [t - h, t + h].iter().all(|&x| runs_on(x)) { continue; }
                    let q = c.ev(t).0;
                    // the point must also lie on the own edge's range
                    let own_ev = match (own, t_own) { (Some(o), Some(t1)) => match on_edge(w.edges.get(o), oc.unwrap(), t1) { Some(t1) => Some(Ev { e: o, t: t1, p: q }), None => continue }, _ => None };
                    let ab = sub(p1, p0);
                    // a point beyond this segment's ends belongs to the neighbouring segment (which finds it too)
                    let raw = dot(sub(q, p0), ab) / dot(ab, ab);
                    let slack = weld / norm(ab).max(1e-300);
                    // (NaN-safe: a zero-length segment, a repeated polyline point, has no point of its own)
                    if !(raw >= -slack && raw <= 1.0 + slack) { continue; }
                    let along = raw.clamp(0.0, 1.0);
                    if norm(sub(q, addv(p0, mulv(ab, along)))) > 10.0 * sag.max(SSI_SAG) { continue; }
                    if !hits.iter().any(|h| h.1.e == it.e && norm(sub(h.1.p, q)) < weld) {
                        hits.push((along, Ev { e: it.e, t, p: q }));
                        if let Some(o) = own_ev { hits.push((along, o)); }
                    }
                }
            }
        }
        hits.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut ins: Vec<(V, Vec<Ev>)> = vec![];
        for (_, h) in hits {
            let at = if norm(sub(h.p, p0)) < weld { Some(k) } else if norm(sub(h.p, p1)) < weld { Some(k + 1) } else { None };
            match at {
                Some(i) => if !ev[i].iter().any(|x| x.e == h.e) { ev[i].push(h); },
                None => match ins.iter_mut().find(|x| norm(sub(x.0, h.p)) < weld) { Some(x) => x.1.push(h), None => ins.push((h.p, vec![h])) },
            }
        }
        let n = ins.len();
        for (j, (p, e)) in ins.into_iter().enumerate() { pts.insert(k + 1 + j, p); ev.insert(k + 1 + j, e); }
        k += 1 + n;
    }
}

/// SSI of two faces restricted to both, with boundary events
pub(super) fn pair_pieces(w: &Body, trims: &[Trim], weld: f64, fa: Id<Face>, fb: Id<Face>) -> Vec<Piece> {
    let (sa, sb) = (w.faces.get(fa).surface.as_ref(), w.faces.get(fb).surface.as_ref());
    if sa.analytic().zip(sb.analytic()).map_or(false, |(a, b)| crate::ssi_analytic::coincident(a, b, weld)) { return imprint(w, trims, weld, fa, fb); }
    // only the parts under the faces matter: intersect the surfaces over the faces' parameter boxes
    let (wa, wb) = (window(sa, &trims[fa.ix()]), window(sb, &trims[fb.ix()]));
    let t0 = crate::clock::Instant::now();
    let curves: Vec<Raw> = match crate::ssi_analytic::intersect(&wa, &wb) {
        Some(cs) => cs.into_iter().map(|Cut { crv, pts, closed, sag }| Raw { pts, closed, crv: Some(crv), sag, own: None }).collect(),
        None => intersect(&wa, &wb).0.into_iter().filter(|c| c.kind != Kind::Isolated).map(|c| Raw { closed: c.ends.0 == End::Closed && norm(sub(c.pts[0], c.pts[c.pts.len() - 1])) < 1e-12, pts: c.pts, crv: None, sag: SSI_SAG, own: None }).collect(),
    };
    if crate::debug("time") && t0.elapsed().as_secs_f64() > 0.5 { eprintln!("  ssi {:.1} s, {} curves", t0.elapsed().as_secs_f64(), curves.len()); }
    restrict(w, trims, weld, fa, fb, curves)
}

/// Faces on one surface have no intersection curves: each face's boundary edges, restricted to the other face, are
/// the cuts. A piece is a part of an edge inside the other face (or along its boundary); it is cut where it crosses
/// the other face's edges (`boundary_events` in `own` mode) and where edges along it end (`along_events`), so the
/// arrangement of each face gets its cuts as the edges of the other.
pub(super) fn imprint(w: &Body, trims: &[Trim], weld: f64, fa: Id<Face>, fb: Id<Face>) -> Vec<Piece> {
    let mut curves = vec![];
    for (k, f) in [fa, fb].into_iter().enumerate() {
        let tr = &trims[f.ix()];
        let mut seen: Vec<Id<Edge>> = vec![];
        for it in tr.loops.iter().flatten() {
            if seen.contains(&it.e) { continue; }
            seen.push(it.e);
            let ed = w.edges.get(it.e);
            let mut pts = it.p.clone();
            if !it.sense { pts.reverse(); }
            if ed.curve.is_none() || pts.len() < 2 { continue; }
            let closed = norm(sub(pts[0], pts[pts.len() - 1])) < weld;
            curves.push(Raw { pts, closed, crv: ed.curve.clone(), sag: tr.sag, own: Some((it.e, k)) });
        }
    }
    restrict(w, trims, weld, fa, fb, curves)
}

/// intersection curves of two faces' surfaces restricted to both faces, with boundary events
pub(super) fn restrict(w: &Body, trims: &[Trim], weld: f64, fa: Id<Face>, fb: Id<Face>, curves: Vec<Raw>) -> Vec<Piece> {
    let (sa, sb) = (w.faces.get(fa).surface.as_ref(), w.faces.get(fb).surface.as_ref());
    let mut out = vec![];
    let normal = |sf: &dyn Surf, p: V| { let [u, v] = sf.uv_of(p); let d = sf.ev(u, v); unit(cross(d.u, d.v)) };
    for c in curves {
        if c.pts.len() < 2 { continue; }
        // surfaces that touch along the curve (normals parallel at its middle and quarter points); a coincident face's
        // edge (`own`) is not a contact: it bounds the shared region
        let touching = |p: &[V]| c.own.is_none() && [p.len() / 4, p.len() / 2, 3 * p.len() / 4].iter().all(|&i| norm(cross(normal(sa, p[i]), normal(sb, p[i]))) < 1e-6);
        let mut pts = c.pts;
        let mut ev = vec![vec![]; pts.len()];
        for (k, (f, s, other)) in [(fa, sa, sb), (fb, sb, sa)].into_iter().enumerate() {
            if c.own.map_or(false, |o| o.1 == k) { continue; }
            boundary_events(w, &trims[f.ix()], s, other, weld, c.sag, c.own.map(|o| o.0), &mut pts, &mut ev);
        }
        let along = c.crv.as_deref().map(|k| along_events(w, trims, weld, c.sag, [fa, fb], k, &mut pts, &mut ev)).unwrap_or_default();
        // a point of the curve is in a face when it is inside its sampled boundary or on a boundary edge along the curve
        // (the sampled boundary and the sampled curve differ by their chordal tolerances there)
        let inside = |p: V| [(fa, sa), (fb, sb)].iter().enumerate().all(|(k, &(f, s))| {
            let t = &trims[f.ix()];
            // the chord's point moved onto the curve
            let q = c.crv.as_deref().map_or(p, |x| x.point(t_of(x, p)));
            t.covers(t.uv(s, p), UV_ON) || along[k].iter().any(|&e| { let ed = w.edges.get(e); let c = ed.curve.as_deref().unwrap(); let t = t_of(c, q); on_edge(ed, c, t).is_some() && norm(sub(c.point(t), q)) <= weld })
        });
        // an exact curve changes sides only at its events (every crossing of a boundary is one): one test per run between
        // events. A traced polyline is tested per segment.
        let at = |k: usize| inside(mulv(addv(pts[k], pts[k + 1]), 0.5));
        let mut seg_in: Vec<bool> = if c.crv.is_some() {
            let mut v = vec![false; pts.len() - 1];
            let mut a = 0;
            while a < v.len() {
                let mut b = a + 1;
                while b < v.len() && ev[b].is_empty() { b += 1; }
                let side = at((a + b) / 2);
                v[a..b].iter_mut().for_each(|x| *x = side);
                a = b;
            }
            v
        } else { (0..pts.len() - 1).map(at).collect() };
        let closed = c.closed;
        if closed {
            // cyclic: start at an outside segment, else at an event, else keep as a closed piece
            let n = pts.len() - 1;
            let start = seg_in.iter().position(|x| !x).or_else(|| (0..n).find(|&i| !ev[i].is_empty()));
            match start {
                Some(s) if s > 0 => {
                    let mut e0 = std::mem::take(&mut ev[0]);
                    e0.extend(ev[n].drain(..));
                    ev[0] = e0;
                    pts.pop(); ev.pop();
                    pts.rotate_left(s); ev.rotate_left(s); seg_in.rotate_left(s);
                    pts.push(pts[0]); ev.push(ev[0].clone());
                }
                Some(_) => {}
                None => { let tangent = touching(&pts); out.push(Piece { f: [fa, fb], pts, ev, closed: true, crv: c.crv.clone(), tangent }); continue; }
            }
        }
        let mut k = 0;
        while k < seg_in.len() {
            if !seg_in[k] { k += 1; continue; }
            let k0 = k;
            while k < seg_in.len() && seg_in[k] { k += 1; }
            // a run end without an event, within the weld tolerance (along the curve) of an event: the tail past the
            // boundary is below model resolution; the run ends at the event
            let (mut i0, mut i1) = (k0, k);
            let arc = |a: usize, b: usize| pts[a..=b].windows(2).map(|q| norm(sub(q[1], q[0]))).sum::<f64>();
            if ev[i0].is_empty() { if let Some(j) = (i0 + 1..i1).find(|&j| !ev[j].is_empty()) { if arc(i0, j) <= weld { i0 = j; } } }
            if ev[i1].is_empty() { if let Some(j) = (i0 + 1..i1).rev().find(|&j| !ev[j].is_empty()) { if arc(j, i1) <= weld { i1 = j; } } }
            out.push(Piece { f: [fa, fb], pts: pts[i0..=i1].to_vec(), ev: ev[i0..=i1].to_vec(), closed: false, crv: c.crv.clone(), tangent: touching(&pts[i0..=i1]) });
        }
    }
    out
}

/// Boundary edges of the faces that run along the exact curve `crv` of a piece (an edge the intersection curve
/// coincides with, or a face's own edge in an imprint) make their end vertices vertices of the piece, and every event
/// of the piece that lies on such an edge splits it too: the piece and the edges along it are then cut at the same
/// points, so that the pieces between them are identified with the edges. Returns those edges per face.
pub(super) fn along_events(w: &Body, trims: &[Trim], weld: f64, sag: f64, faces: [Id<Face>; 2], crv: &dyn Crv, pts: &mut Vec<V>, ev: &mut Vec<Vec<Ev>>) -> [Vec<Id<Edge>>; 2] {
    let on_crv = |q: V| norm(sub(crv.point(t_of(crv, q)), q)) <= weld;
    let mut edges: Vec<(Id<Edge>, [V; 2])> = vec![];
    let mut of_face: [Vec<Id<Edge>>; 2] = Default::default();
    for (k, f) in faces.iter().enumerate() {
        for it in trims[f.ix()].loops.iter().flatten() {
            let n = it.p.len();
            // along the whole edge: every sample and the edge's own point between consecutive samples (an edge that only
            // touches the curve at some samples fails between them)
            let mid = |i: usize| w.edges.get(it.e).curve.as_deref().map(|c| c.point(0.5 * (it.t[i] + it.t[i + 1])));
            if !of_face[k].contains(&it.e) && it.p.iter().all(|&q| on_crv(q)) && (0..n - 1).all(|i| mid(i).map_or(true, |q| on_crv(q))) {
                of_face[k].push(it.e);
                if !edges.iter().any(|x| x.0 == it.e) { edges.push((it.e, [it.p[0], it.p[n - 1]])); }
            }
        }
    }
    if edges.is_empty() { return of_face; }
    // candidate points: the piece's events and the ends of the edges along it
    let mut cand: Vec<V> = (0..pts.len()).filter(|&i| !ev[i].is_empty()).map(|i| pts[i]).collect();
    cand.extend(edges.iter().flat_map(|x| x.1));
    let closed = norm(sub(pts[0], pts[pts.len() - 1])) < weld;
    for q in cand {
        // the polyline point or chord the point belongs to (none: it is not on this part of the curve)
        let mut at = (0..pts.len()).find(|&k| norm(sub(pts[k], q)) < weld).map(|k| (k, false));
        if at.is_none() {
            at = (0..pts.len() - 1).filter_map(|k| {
                let ab = sub(pts[k + 1], pts[k]);
                let raw = dot(sub(q, pts[k]), ab) / dot(ab, ab).max(1e-300);
                let d = norm(sub(q, addv(pts[k], mulv(ab, raw.clamp(0.0, 1.0)))));
                (raw > 0.0 && raw < 1.0 && d <= 10.0 * sag.max(SSI_SAG) && on_crv(q)).then_some((d, k))
            }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|b| (b.1, true));
        }
        let Some((k, split)) = at else { continue };
        let evs: Vec<Ev> = edges.iter().filter_map(|&(e, _)| {
            let (ed, c) = (w.edges.get(e), w.edges.get(e).curve.as_deref()?);
            let t = t_of(c, q);
            (norm(sub(c.point(t), q)) <= weld).then_some(())?;
            on_edge(ed, c, t).map(|t| Ev { e, t, p: q })
        }).collect();
        let i = if split { pts.insert(k + 1, q); ev.insert(k + 1, vec![]); k + 1 } else { k };
        for x in evs { if !ev[i].iter().any(|y| y.e == x.e) { ev[i].push(x); } }
    }
    // a closed curve's first and last points are one
    if closed {
        let (n, first) = (pts.len() - 1, ev[0].clone());
        let last = std::mem::take(&mut ev[n]);
        for x in last.into_iter().chain(first) { if !ev[0].iter().any(|y| y.e == x.e) { ev[0].push(x); } }
        ev[n] = ev[0].clone();
    }
    of_face
}

/// the surface over the face's parameter box (raw parameters), padded by 2%
pub(super) fn window<'a>(s: &'a dyn Surf, tr: &Trim) -> Window<'a> {
    let (u0, u1) = { let a = tr.raw([tr.bb[0], 0.0])[0]; let b = tr.raw([tr.bb[1], 0.0])[0]; (a.min(b), a.max(b)) };
    let (pu, pv) = (0.02 * (u1 - u0) + 1e-9, 0.02 * (tr.bb[3] - tr.bb[2]) + 1e-9);
    Window::new(s, [u0 - pu, u1 + pu, tr.bb[2] - pv, tr.bb[3] + pv])
}
