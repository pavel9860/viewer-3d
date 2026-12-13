//! Triangulation of a polygon with holes (de Berg et al., Computational Geometry, ch. 3): a sweep adds diagonals
//! that split the region into y-monotone pieces (holes need no bridges), each piece is triangulated with a stack.
//! Orientation decisions use exact predicates; the vertex order is total (y down, then x, then index), so
//! horizontal edges and repeated points are handled by the same rules.
use kcore::dmath::Det;
use crate::exact::orient2d;
use crate::trim::P2;
use std::cmp::Ordering;

fn o2(a: P2, b: P2, c: P2) -> i8 { orient2d(a, b, c).0 }
/// b lies on the line through a and c within an angle of 1e-9 rad seen from a (rounding of points sampled on a
/// straight edge); such corners are not clipped as ears but inserted into the neighbouring triangles
fn flat(a: P2, b: P2, c: P2) -> bool {
    let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
    let cr = u[0] * v[1] - u[1] * v[0];
    cr * cr <= 1e-18 * (u[0] * u[0] + u[1] * u[1]) * (v[0] * v[0] + v[1] * v[1])
}

/// A ring that passes through a point twice (rings that touch each other at several points, spliced at one of them) is
/// two rings that touch there, when both parts have positive area: cut at each such point, so the pieces meet only in
/// points. (A hole's splice point cuts into a clockwise part and is left: it is the hole.) A weakly simple ring with
/// more than one pinch otherwise loses area in the sweep.
fn pinch(r: Vec<(P2, (usize, usize))>) -> Vec<Vec<(P2, (usize, usize))>> {
    let ring_area = |q: &[(P2, (usize, usize))]| -> f64 { (0..q.len()).map(|k| { let (a, b) = (q[k].0, q[(k + 1) % q.len()].0); a[0] * b[1] - a[1] * b[0] }).sum::<f64>() * 0.5 };
    let mut out = vec![];
    let mut stack = vec![r];
    while let Some(r) = stack.pop() {
        let mut seen: std::collections::HashMap<(u64, u64), Vec<usize>> = Default::default();
        let mut cut = None;
        'find: for k in 0..r.len() {
            let key = (r[k].0[0].to_bits(), r[k].0[1].to_bits());
            for &i in seen.get(&key).into_iter().flatten() {
                let inner = r[i..k].to_vec();
                let rest: Vec<_> = r[..i].iter().chain(&r[k..]).copied().collect();
                if ring_area(&inner) > 0.0 && ring_area(&rest) > 0.0 { cut = Some((inner, rest)); break 'find; }
            }
            seen.entry(key).or_default().push(k);
        }
        match cut { Some((inner, rest)) => { stack.push(inner); stack.push(rest); } None => out.push(r) }
    }
    out
}

/// The rings as point lists with their source (ring, index). Where two segments coincide and run opposite ways (a slit:
/// two loops of a face that share an edge, the face on both sides of it) the region lies on both sides, so the pair is
/// no boundary: both are dropped and the rest is traced into new rings. Unchanged when there is no such pair.
fn cancel_slits(rings: &[Vec<P2>], force: bool) -> (Vec<Vec<(P2, (usize, usize))>>, Vec<Vec<(P2, (usize, usize))>>) {
    let plain = || (rings.iter().enumerate().map(|(ri, r)| r.iter().enumerate().map(|(k, &x)| (x, (ri, k))).collect()).collect::<Vec<Vec<_>>>(), vec![]);
    let key = |p: P2| (p[0].to_bits(), p[1].to_bits());
    let seg = |ri: usize, k: usize| { let r = &rings[ri]; (r[k], r[(k + 1) % r.len()]) };
    let mut at: std::collections::HashMap<((u64, u64), (u64, u64)), Vec<(usize, usize)>> = Default::default();
    for (ri, r) in rings.iter().enumerate() { for k in 0..r.len() { let (a, b) = seg(ri, k); if a != b { at.entry((key(a), key(b))).or_default().push((ri, k)); } } }
    let mut dead: std::collections::HashSet<(usize, usize)> = Default::default();
    for (&(a, b), us) in &at {
        if a >= b { continue; }
        if let Some(vs) = at.get(&(b, a)) { for (&u, &v) in us.iter().zip(vs) { dead.insert(u); dead.insert(v); } }
    }
    if crate::debug("slits") && !dead.is_empty() { eprintln!("slits: {} of {} segments cancel in {} rings", dead.len(), rings.iter().map(|r| r.len()).sum::<usize>(), rings.len()); }
    if dead.is_empty() && !force { return plain(); }
    // trace the remaining directed segments: from a point take the unused segment that turns most to the left
    // (clockwise-most would join the other side of a pinch), so touching cycles stay separate where they can
    let mut out_at: std::collections::HashMap<(u64, u64), Vec<(usize, usize)>> = Default::default();
    for (ri, r) in rings.iter().enumerate() { for k in 0..r.len() { if !dead.contains(&(ri, k)) && seg(ri, k).0 != seg(ri, k).1 { out_at.entry(key(seg(ri, k).0)).or_default().push((ri, k)); } } }
    let mut used: std::collections::HashSet<(usize, usize)> = Default::default();
    let mut starts: Vec<(usize, usize)> = out_at.values().flatten().copied().collect();
    starts.sort_unstable();
    let mut cycles = vec![];
    for s in starts {
        if used.contains(&s) { continue; }
        let mut cyc = vec![];
        let mut cur = s;
        loop {
            used.insert(cur);
            let (a, b) = seg(cur.0, cur.1);
            cyc.push((a, cur));
            // next: among the unused outgoing segments at b, the one making the smallest clockwise turn from the way back
            let next = out_at.get(&key(b)).into_iter().flatten().copied().filter(|c| !used.contains(c) || *c == s).min_by(|&x, &y| {
                let ang = |c: (usize, usize)| { let (p, q) = seg(c.0, c.1); let back = [a[0] - b[0], a[1] - b[1]]; let d = [q[0] - p[0], q[1] - p[1]]; let t = (back[0] * d[1] - back[1] * d[0]).datan2(back[0] * d[0] + back[1] * d[1]); if t <= 0.0 { t + std::f64::consts::TAU } else { t } };
                ang(x).total_cmp(&ang(y))
            });
            match next { Some(n) if n != s => cur = n, _ => break }
        }
        cycles.push(cyc);
    }
    let lobes = if force { drop_outside_lobes(&mut cycles) } else { vec![] };
    (cycles, lobes)
}

/// Of the cycles traced from a ring set that crossed itself: a clockwise cycle that no counter-clockwise cycle contains is
/// a lobe of negative winding (a tip that pokes out through a boundary, a bow-tie's inverted half), not a hole: it is no
/// part of the region and is dropped. A clockwise cycle inside a counter-clockwise one is a hole and stays.
fn drop_outside_lobes(cycles: &mut Vec<Vec<(P2, (usize, usize))>>) -> Vec<Vec<(P2, (usize, usize))>> {
    // a traced cycle may pass through a point twice (the loops it encloses touch there): one cycle per loop
    let mut simple = vec![];
    let mut stack: Vec<Vec<(P2, (usize, usize))>> = std::mem::take(cycles);
    while let Some(c) = stack.pop() {
        let mut seen: std::collections::HashMap<(u64, u64), usize> = Default::default();
        let mut cut = None;
        for (k, x) in c.iter().enumerate() {
            if let Some(&i) = seen.get(&(x.0[0].to_bits(), x.0[1].to_bits())) { cut = Some((i, k)); break; }
            seen.insert((x.0[0].to_bits(), x.0[1].to_bits()), k);
        }
        match cut {
            Some((i, k)) => { stack.push(c[i..k].to_vec()); stack.push(c[..i].iter().chain(&c[k..]).copied().collect()); }
            None => simple.push(c),
        }
    }
    simple.retain(|c| c.len() >= 3);
    *cycles = simple;
    let area = |c: &[(P2, (usize, usize))]| -> f64 { (0..c.len()).map(|k| { let (a, b) = (c[k].0, c[(k + 1) % c.len()].0); a[0] * b[1] - a[1] * b[0] }).sum::<f64>() * 0.5 };
    let areas: Vec<f64> = cycles.iter().map(|c| area(c)).collect();
    // the even-odd test of a point against a polygon (the caller passes a point that is no vertex of it)
    let inside = |q: P2, c: &[(P2, (usize, usize))]| -> bool {
        let mut w = false;
        for k in 0..c.len() {
            let (a, b) = (c[k].0, c[(k + 1) % c.len()].0);
            if (a[1] > q[1]) != (b[1] > q[1]) && q[0] < a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) { w = !w; }
        }
        w
    };
    let keep: Vec<bool> = (0..cycles.len()).map(|i| {
        if areas[i] >= 0.0 { return true; }
        (0..cycles.len()).filter(|&j| areas[j] > 0.0).any(|j| {
            cycles[i].iter().find(|v| !cycles[j].iter().any(|u| u.0 == v.0)).is_some_and(|v| inside(v.0, &cycles[j]))
        })
    }).collect();
    let mut lobes = vec![];
    for (c, k) in std::mem::take(cycles).into_iter().zip(keep) { if k { cycles.push(c); } else { lobes.push(c); } }
    lobes
}

/// Rings whose segments cross one another or run along one another (a face outline that overlaps itself: a tip that
/// pokes out through the boundary it nearly touches, an edge that is retraced past the corner), as rings with every
/// intersection point inserted into both segments (a crossing is one computed point, so both segments carry the same
/// bits; a point of the one that lies on the other, and the ends of a collinear overlap, are the existing points), and
/// for each point its source: the original (ring, index), or (usize::MAX, n) for the n-th computed crossing, whose two
/// segments (ring, index of the segment's first point) are listed in the third result. `None` when no
/// two segments cross properly or overlap along a stretch (touching rings stay as they are).
/// the fourth result: the ring points that lie on another segment (source of the point, (ring, index) of the segment)
type Planar = (Vec<Vec<P2>>, Vec<Vec<(usize, usize)>>, Vec<[(usize, usize); 2]>, Vec<((usize, usize), (usize, usize))>);
fn planarize(rings: &[Vec<P2>]) -> Option<Planar> {
    struct Seg { a: P2, b: P2, ri: usize, k: usize, lo: P2, hi: P2 }
    let mut segs: Vec<Seg> = vec![];
    for (ri, r) in rings.iter().enumerate() {
        for k in 0..r.len() {
            let (a, b) = (r[k], r[(k + 1) % r.len()]);
            if a != b { segs.push(Seg { a, b, ri, k, lo: [a[0].min(b[0]), a[1].min(b[1])], hi: [a[0].max(b[0]), a[1].max(b[1])] }); }
        }
    }
    let mut order: Vec<usize> = (0..segs.len()).collect();
    order.sort_by(|&i, &j| segs[i].lo[0].total_cmp(&segs[j].lo[0]));
    let param = |s: &Seg, p: P2| { let d = [s.b[0] - s.a[0], s.b[1] - s.a[1]]; ((p[0] - s.a[0]) * d[0] + (p[1] - s.a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]) };
    // extra points per segment: (parameter, point, source)
    let mut extra: std::collections::HashMap<usize, Vec<(f64, P2, (usize, usize))>> = Default::default();
    let end_src = |s: &Seg, at_b: bool| (s.ri, if at_b { (s.k + 1) % rings[s.ri].len() } else { s.k });
    let mut needed = false;
    let mut crossings: Vec<[(usize, usize); 2]> = vec![];
    let mut on_seg: Vec<((usize, usize), (usize, usize))> = vec![];
    for (oi, &i) in order.iter().enumerate() {
        for &j in &order[oi + 1..] {
            if segs[j].lo[0] > segs[i].hi[0] { break; }
            let (s, t) = (&segs[i], &segs[j]);
            if s.lo[1] > t.hi[1] || t.lo[1] > s.hi[1] { continue; }
            let (o1, o2_, o3, o4) = (o2(s.a, s.b, t.a), o2(s.a, s.b, t.b), o2(t.a, t.b, s.a), o2(t.a, t.b, s.b));
            if o1 * o2_ < 0 && o3 * o4 < 0 {
                needed = true;
                let (d, e) = ([s.b[0] - s.a[0], s.b[1] - s.a[1]], [t.b[0] - t.a[0], t.b[1] - t.a[1]]);
                let den = d[0] * e[1] - d[1] * e[0];
                let u = ((t.a[0] - s.a[0]) * e[1] - (t.a[1] - s.a[1]) * e[0]) / den;
                let x = [s.a[0] + u * d[0], s.a[1] + u * d[1]];
                crossings.push([(s.ri, s.k), (t.ri, t.k)]);
                extra.entry(i).or_default().push((u, x, (usize::MAX, crossings.len() - 1)));
                extra.entry(j).or_default().push((param(t, x), x, (usize::MAX, crossings.len() - 1)));
                continue;
            }
            // an end of one on the other (on it exactly, strictly between its ends): that point is also a point of the other
            let mut touches = vec![];
            for (p, src) in [(t.a, end_src(t, false)), (t.b, end_src(t, true))] { if on_seg_exact(p, s.a, s.b) { touches.push((i, p, src)); } }
            for (p, src) in [(s.a, end_src(s, false)), (s.b, end_src(s, true))] { if on_seg_exact(p, t.a, t.b) { touches.push((j, p, src)); } }
            if o1 == 0 && o2_ == 0 && !touches.is_empty() { needed = true; }
            for (target, p, src) in touches { on_seg.push((src, (segs[target].ri, segs[target].k))); extra.entry(target).or_default().push((param(&segs[target], p), p, src)); }
        }
    }
    if !needed { return None; }
    let mut at = std::collections::HashMap::new();
    for (i, s) in segs.iter().enumerate() { at.insert((s.ri, s.k), i); }
    let (mut out, mut origin) = (vec![], vec![]);
    for (ri, r) in rings.iter().enumerate() {
        let (mut pts, mut src) = (vec![], vec![]);
        for k in 0..r.len() {
            pts.push(r[k]);
            src.push((ri, k));
            let Some(&i) = at.get(&(ri, k)) else { continue };
            let Some(list) = extra.get_mut(&i) else { continue };
            list.sort_by(|x, y| x.0.total_cmp(&y.0));
            let (a, b) = (segs[i].a, segs[i].b);
            let mut last = a;
            for &(_, p, from) in list.iter() {
                if p == last || p == b { continue; }
                pts.push(p);
                src.push(from);
                last = p;
            }
        }
        out.push(pts);
        origin.push(src);
    }
    Some((out, origin, crossings, on_seg))
}

/// q lies on the segment ab exactly, strictly between its ends
fn on_seg_exact(q: P2, a: P2, b: P2) -> bool {
    q != a && q != b && o2(a, b, q) == 0 && (q[0] - a[0]) * (q[0] - b[0]) + (q[1] - a[1]) * (q[1] - b[1]) < 0.0
}

/// rings: counter-clockwise outer boundaries and clockwise holes (region on the left of every edge).
/// Returns the points (ring points, consecutive repeats removed) and counter-clockwise triangles.
pub fn triangulate(rings: &[Vec<P2>]) -> (Vec<P2>, Vec<[usize; 3]>) { let (p, _, t) = triangulate_src(rings); (p, t) }

/// as `triangulate`, also returning for each point its source (ring, index in ring)
pub fn triangulate_src(rings: &[Vec<P2>]) -> (Vec<P2>, Vec<(usize, usize)>, Vec<[usize; 3]>) { let r = region_of(rings, false); (r.pts, r.src, r.tris) }

/// A triangulated region: the points, their sources, the triangles, the region's area (the signed area of its boundary
/// rings: the outer rings minus the holes) and the boundary segments as pairs of point indices.
/// `crossings`: for a point with source (usize::MAX, n), the two input segments (ring, index of the first point) that cross there.
pub struct Region { pub pts: Vec<P2>, pub src: Vec<(usize, usize)>, pub tris: Vec<[usize; 3]>, pub area: f64, pub boundary: Vec<(usize, usize)>, pub crossings: Vec<[(usize, usize); 2]>,
    /// ring points that lie on another ring segment (the point's source, the segment as (ring, index of its first point)): where a
    /// collinear overlap or a touch cancelled part of the outline, the neighbours' edges there need each other's points
    pub touches: Vec<((usize, usize), (usize, usize))>,
    /// triangles of the lobes of negative winding (clockwise, in the order the outline traces them), over `pts` (their points follow the region's)
    pub folds: Vec<[usize; 3]> }

/// The region the rings bound (counter-clockwise outer boundaries, clockwise holes). Rings that cross themselves or
/// run along one another are first resolved to the region of positive winding (see `planarize`); other input is
/// triangulated as given.
pub fn triangulate_region(rings: &[Vec<P2>]) -> Region { region_of(rings, true) }

/// `triangulate_region` with the resolution of self-overlapping rings optional: `triangulate` and `triangulate_src` (the
/// STEP mesher) keep the rings as given, so every point has a ring source and their results do not depend on `planarize`
fn region_of(rings: &[Vec<P2>], resolve: bool) -> Region {
    // vertices with ring neighbours
    let (mut p, mut prev, mut next): (Vec<P2>, Vec<usize>, Vec<usize>) = (vec![], vec![], vec![]);
    let mut src = vec![];
    let mut area = 0.0;
    let mut boundary = vec![];
    // rings that touch another ring at a point are spliced into it there (one weakly simple ring)
    let mut merged: Vec<Vec<(P2, (usize, usize))>> = vec![];
    let mut crossings = vec![];
    let mut touches = vec![];
    let mut lobes: Vec<Vec<(P2, (usize, usize))>> = vec![];
    let resolved = match if resolve { planarize(rings) } else { None } {
        Some((r2, origin, cr, on)) => {
            crossings = cr;
            touches = on;
            let (cycles, dropped) = cancel_slits(&r2, true);
            let from = |cs: Vec<Vec<(P2, (usize, usize))>>| -> Vec<Vec<(P2, (usize, usize))>> { cs.into_iter().map(|c| c.into_iter().map(|(x, (ri, k))| (x, origin[ri][k])).collect()).collect() };
            lobes = from(dropped);
            from(cycles)
        }
        None => cancel_slits(rings, false).0,
    };
    for r in resolved {
        let mut q: Vec<(P2, (usize, usize))> = vec![];
        for &(x, from) in &r { if q.last().map(|l| l.0) != Some(x) { q.push((x, from)); } }
        while q.len() > 1 && q[0].0 == q[q.len() - 1].0 { q.pop(); }
        let touch = merged.iter().enumerate().find_map(|(mi, m)| q.iter().position(|a| m.iter().any(|b| b.0 == a.0)).map(|j| (mi, j, m.iter().position(|b| b.0 == q[j].0).unwrap())));
        match touch {
            Some((mi, j, i)) => {
                let m = &mut merged[mi];
                let spliced: Vec<_> = m[..=i].iter().copied().chain(q[j + 1..].iter().copied()).chain(q[..=j].iter().copied()).chain(m[i + 1..].iter().copied()).collect();
                *m = spliced;
            }
            None => merged.push(q),
        }
    }
    for q in merged.into_iter().flat_map(pinch) {
        if q.len() < 3 { continue; }
        let s = p.len();
        let n = q.len();
        area += (0..n).map(|k| { let (a, b) = (q[k].0, q[(k + 1) % n].0); a[0] * b[1] - a[1] * b[0] }).sum::<f64>() * 0.5;
        for (k, (x, from)) in q.into_iter().enumerate() { p.push(x); src.push(from); prev.push(s + (k + n - 1) % n); next.push(s + (k + 1) % n); boundary.push((s + k, s + (k + 1) % n)); }
    }
    let n = p.len();
    // a above b: greater y, then smaller x, then smaller index
    let above = |a: usize, b: usize| -> bool {
        match p[b][1].total_cmp(&p[a][1]) { Ordering::Less => true, Ordering::Greater => false, Ordering::Equal => (p[a][0], a) < (p[b][0], b) }
    };
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| if a == b { Ordering::Equal } else if above(a, b) { Ordering::Less } else { Ordering::Greater });

    // sweep: status = edges i -> next[i] crossing the sweep line, with their helper vertex
    let mut status: Vec<(usize, usize)> = vec![];
    let mut merge = vec![false; n];
    let mut diags: Vec<(usize, usize)> = vec![];
    // edge e as (upper, lower) vertex
    let ends = |e: usize| if above(e, next[e]) { (e, next[e]) } else { (next[e], e) };
    // q east of edge e (on the left of the edge walked downward)
    let east = |e: usize, q: P2| { let (u, l) = ends(e); o2(p[u], p[l], q) > 0 };
    // edge f east of edge e on the sweep line (non-crossing edges): judged at an endpoint of one inside the other's span
    let within = |x: usize, e: usize| { let (u, l) = ends(e); !above(x, u) && !above(l, x) };
    let east_of = |f: usize, e: usize| -> bool {
        let (fu, fl) = ends(f);
        if within(fu, e) && p[fu] != p[ends(e).0] && p[fu] != p[ends(e).1] { return east(e, p[fu]); }
        if within(fl, e) && p[fl] != p[ends(e).0] && p[fl] != p[ends(e).1] { return east(e, p[fl]); }
        let (eu, el) = ends(e);
        if within(eu, f) && p[eu] != p[fu] && p[eu] != p[fl] { return !east(f, p[eu]); }
        if within(el, f) { return !east(f, p[el]); }
        east(e, p[fu])
    };
    // the status edge directly left (west) of v: the most eastern of the edges that v is east of
    let left_of = |status: &Vec<(usize, usize)>, v: usize| -> Option<usize> {
        let mut best: Option<usize> = None;
        for (k, &(e, _)) in status.iter().enumerate() {
            if !east(e, p[v]) { continue; }
            if best.map_or(true, |b| east_of(e, status[b].0)) { best = Some(k); }
        }
        best
    };
    let remove = |status: &mut Vec<(usize, usize)>, e: usize| if let Some(k) = status.iter().position(|s| s.0 == e) { status.swap_remove(k); };
    let helper = |status: &Vec<(usize, usize)>, e: usize| status.iter().find(|s| s.0 == e).map(|s| s.1);
    for &v in &order {
        let (pv, nv) = (prev[v], next[v]);
        let (pa, na) = (above(pv, v), above(nv, v));
        let convex = o2(p[pv], p[v], p[nv]) > 0;
        if !pa && !na {
            // start or split
            if !convex {
                if let Some(k) = left_of(&status, v) { diags.push((v, status[k].1)); status[k].1 = v; }
            }
            status.push((v, v));
        } else if pa && na {
            // end or merge
            if let Some(h) = helper(&status, pv) { if merge[h] { diags.push((v, h)); } }
            remove(&mut status, pv);
            if !convex {
                merge[v] = true;
                if let Some(k) = left_of(&status, v) { if merge[status[k].1] { diags.push((v, status[k].1)); } status[k].1 = v; }
            }
        } else if pa {
            // regular vertex with the region to its right (boundary runs downward)
            if let Some(h) = helper(&status, pv) { if merge[h] { diags.push((v, h)); } }
            remove(&mut status, pv);
            status.push((v, v));
        } else if let Some(k) = left_of(&status, v) {
            // regular vertex with the region to its left
            if merge[status[k].1] { diags.push((v, status[k].1)); }
            status[k].1 = v;
        }
    }

    // monotone pieces: faces of the ring edges plus both directions of every diagonal (region on the left)
    let mut he: Vec<(usize, usize)> = (0..n).map(|v| (v, next[v])).collect();
    for &(a, b) in &diags { if a != b { he.push((a, b)); he.push((b, a)); } }
    let mut out: Vec<Vec<usize>> = vec![vec![]; n];
    for (h, &(a, _)) in he.iter().enumerate() { out[a].push(h); }
    // next half-edge: at the end vertex b, the outgoing edge with the smallest clockwise turn from the reversed
    // edge b -> a (exact: groups by side of b -> a, then orientation within a group)
    let succ = |h: usize| -> usize {
        let (a, b) = he[h];
        let (pa, pb) = (p[a], p[b]);
        let group = |g: usize| { let q = p[he[g].1]; match o2(pb, pa, q) { -1 => 0, 1 => 2, _ => if (q[0] - pb[0]) * (pa[0] - pb[0]) + (q[1] - pb[1]) * (pa[1] - pb[1]) < 0.0 { 1 } else { 3 } } };
        *out[b].iter().min_by(|&&g, &&k| group(g).cmp(&group(k)).then_with(|| o2(pb, p[he[g].1], p[he[k].1]).cmp(&0))).unwrap()
    };
    let mut seen = vec![false; he.len()];
    let mut tris = vec![];
    for h0 in 0..he.len() {
        if seen[h0] { continue; }
        let mut face = vec![];
        let mut h = h0;
        while !seen[h] { seen[h] = true; face.push(he[h].0); h = succ(h); }
        monotone(&p, &face, &above, &mut tris);
    }
    // The lobes of negative winding: clockwise cycles of the resolved rings that lie outside the region. They are folds of
    // the face's boundary (a tip that pokes out through the edge it nearly touches); they are kept as triangles of the
    // opposite orientation (the signed area of the boundary rings, as the winding number says), so that the neighbour
    // that owns the tip's edges meets a face there. Their points are copies of the cycle's (same coordinates and source).
    let mut folds: Vec<[usize; 3]> = vec![];
    for c in lobes {
        let mut q: Vec<(P2, (usize, usize))> = vec![];
        for &(x, from) in c.iter().rev() { if q.last().map(|l| l.0) != Some(x) { q.push((x, from)); } }
        while q.len() > 1 && q[0].0 == q[q.len() - 1].0 { q.pop(); }
        if q.len() < 3 { continue; }
        let sub = region_of(&[q.iter().map(|x| x.0).collect()], false);
        let s = p.len();
        for &(x, from) in &q { p.push(x); src.push(from); }
        let at = |i: usize| s + q.iter().position(|y| y.0 == sub.pts[i]).unwrap();
        for t in &sub.tris { folds.push([at(t[2]), at(t[1]), at(t[0])]); }
    }
    Region { pts: p, src, tris, area, boundary, crossings, touches, folds }
}

/// ear clipping of a simple counter-clockwise polygon (a monotone piece: no holes, no bridges). A corner is an ear
/// when it turns left and no other vertex lies in its triangle or on (or within the `flat` tolerance of) its closing
/// diagonal. Flat corners (points sampled along a straight edge) are cut off only when nothing else is left (a
/// sliver piece along a diagonal), so each stays until a proper triangle uses it: every ring point is a mesh vertex
/// and no T-junction arises.
/// Only reflex or flat vertices can lie in an ear's triangle or on its diagonal (a vertex inside the triangle of a
/// simple polygon implies a reflex one inside; one on the chord of an ear that lies in the polygon has an interior
/// angle of at least a half turn), so the ear test runs over those, not over the whole ring: the sample points of
/// convex arcs (the common loop) cost nothing. The ring is a linked list, the cursor moves as in the array form.
fn monotone(p: &[P2], face: &[usize], _above: &dyn Fn(usize, usize) -> bool, tris: &mut Vec<[usize; 3]>) {
    let m = face.len();
    let (mut prv, mut nxt): (Vec<usize>, Vec<usize>) = ((0..m).map(|i| (i + m - 1) % m).collect(), (0..m).map(|i| (i + 1) % m).collect());
    let mut alive = vec![true; m];
    let g = |i: usize| p[face[i]];
    // vertices that are reflex or flat now or were (a clip can only make a neighbour more convex or less: re-listed then)
    let turn_open = |prv: &[usize], nxt: &[usize], i: usize| { let (a, b, c) = (g(prv[i]), g(i), g(nxt[i])); o2(a, b, c) <= 0 || flat(a, b, c) };
    let mut open: Vec<usize> = (0..m).filter(|&i| turn_open(&prv, &nxt, i)).collect();
    let mut listed: Vec<bool> = vec![false; m];
    for &i in &open { listed[i] = true; }
    let (mut head, mut cur, mut n, mut misses, mut slivers) = (0usize, 0usize, m, 0usize, false);
    while n > 3 {
        let (ia, ic) = (prv[cur], nxt[cur]);
        let (a, b, c) = (g(ia), g(cur), g(ic));
        // a vertex farther than the `flat` tolerance outside the triangle's box is in neither test
        let slack = 1e-8 * ((a[0] - c[0]).abs() + (a[1] - c[1]).abs() + (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (b[0] - c[0]).abs() + (b[1] - c[1]).abs());
        let (lo, hi) = ([a[0].min(b[0]).min(c[0]) - slack, a[1].min(b[1]).min(c[1]) - slack], [a[0].max(b[0]).max(c[0]) + slack, a[1].max(b[1]).max(c[1]) + slack]);
        let ear = o2(a, b, c) > 0 && (slivers || !flat(a, b, c)) && open.iter().all(|&q| {
            if !alive[q] || q == ia || q == cur || q == ic { return true; }
            let x = g(q);
            if x[0] < lo[0] || x[0] > hi[0] || x[1] < lo[1] || x[1] > hi[1] { return true; }
            x == a || x == b || x == c || !((o2(a, b, x) > 0 && o2(b, c, x) > 0 && o2(c, a, x) >= 0) || (!slivers && on_seg(x, c, a)))
        });
        if ear {
            tris.push([face[ia], face[cur], face[ic]]);
            alive[cur] = false;
            nxt[ia] = ic;
            prv[ic] = ia;
            n -= 1;
            (misses, slivers) = (0, false);
            // the array form moved to the corner before the removed one, or stayed at the start when it was the first
            let removed_head = cur == head;
            if removed_head { head = ic; }
            cur = if removed_head { ic } else { ia };
            for q in [ia, ic] { if !listed[q] && turn_open(&prv, &nxt, q) { listed[q] = true; open.push(q); } }
        } else {
            cur = nxt[cur];
            misses += 1;
            if misses > n {
                // no proper ear: only flat corners left; then exact ears, then nothing (zero area)
                if slivers { break; }
                (misses, slivers) = (0, true);
            }
        }
    }
    if n == 3 {
        let (x, y, z) = (cur, nxt[cur], nxt[nxt[cur]]);
        // in ring order as the array form had them
        let mut t = [x, y, z];
        t.sort_by_key(|&i| (i + m - head) % m);
        if o2(g(t[0]), g(t[1]), g(t[2])) > 0 { tris.push([face[t[0]], face[t[1]], face[t[2]]]); }
    }
}

/// q on segment ab, exactly or within the `flat` tolerance, strictly between its ends
fn on_seg(q: P2, a: P2, b: P2) -> bool {
    q != a && q != b && (o2(a, b, q) == 0 || flat(a, q, b)) && (q[0] - a[0]) * (q[0] - b[0]) + (q[1] - a[1]) * (q[1] - b[1]) < 0.0
}
