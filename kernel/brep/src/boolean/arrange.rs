//! Arrangement of a face's split boundary and cuts in UV into regions.
use kcore::dmath::Det;
use super::*;

/// a region of a face: loops of (edge, coedge sense), outer first
/// marks a pole-line connector in an arrangement: part of the parameter-space boundary, not an edge
pub(super) fn no_edge() -> Id<Edge> { Id::new(u32::MAX as usize) }

pub(super) struct Region { pub(super) loops: Vec<Vec<(Id<Edge>, bool)>>, pub(super) probe: P2 }

/// arrangement of a face's split boundary and cuts in UV: regions inside the face, and the dangling count. A cut
/// where the surfaces only touch (`tangent`) separates no material: where it ends inside the face (a dangling end,
/// repeatedly) it is left out; every other dangling end is a failure the caller reports.
pub(super) fn arrange(w: &Body, s: &dyn Surf, tr: &Trim, cuts: &[Id<Edge>], cut_pts: &HashMap<Id<Edge>, Vec<V>>, tangent: &std::collections::HashSet<Id<Edge>>) -> (Vec<Region>, usize) {
    // items: (edge, polyline along the edge use, use sense, end vertices)
    let mut items: Vec<(Id<Edge>, Vec<P2>, bool, [Id<Vertex>; 2])> = tr.loops.iter().flatten().map(|it| (it.e, it.uv.clone(), it.sense, it.v)).collect();
    // a loop that passes a pole jumps along the pole line (one vertex, two parameters): a connector with no edge
    for l in &tr.loops {
        for (i, it) in l.iter().enumerate() {
            let nx = &l[(i + 1) % l.len()];
            let (a, b) = (it.uv[it.uv.len() - 1], nx.uv[0]);
            if a != b { items.push((no_edge(), vec![a, b], true, [it.v[1], nx.v[0]])); }
        }
    }
    let nbi = items.len();
    for &e in cuts {
        let ed = w.edges.get(e);
        let p: Vec<V> = match cut_pts.get(&e) {
            Some(p) => p.clone(),
            None => {
                let c = ed.curve.as_deref().unwrap();
                let mut p: Vec<V> = tess(c, ed.t[0], ed.t[1], topo_sag(c, ed.t[0], ed.t[1])).into_iter().map(|t| c.point(t)).collect();
                let n = p.len();
                p[0] = w.vertices.get(ed.v[0]).p;
                p[n - 1] = w.vertices.get(ed.v[1]).p;
                p
            }
        };
        items.push((e, tr.polyline(s, &p), true, ed.v));
    }
    let mut nodes: Vec<(Id<Vertex>, P2)> = vec![];
    let mut of_vertex: HashMap<Id<Vertex>, Vec<usize>> = HashMap::new();
    let mut node = |v: Id<Vertex>, q: P2| -> usize {
        let at = of_vertex.entry(v).or_default();
        if let Some(&i) = at.iter().find(|&&i| (nodes[i].1[0] - q[0]).dhypot(nodes[i].1[1] - q[1]) < NODE) { return i; }
        nodes.push((v, q));
        at.push(nodes.len() - 1);
        nodes.len() - 1
    };
    let ends: Vec<[usize; 2]> = items.iter().map(|it| [node(it.3[0], it.1[0]), node(it.3[1], it.1[it.1.len() - 1])]).collect();
    let mut alive = vec![true; items.len()];
    loop {
        let mut deg = vec![0usize; nodes.len()];
        for (i, e) in ends.iter().enumerate() { if alive[i] { deg[e[0]] += 1; deg[e[1]] += 1; } }
        let drop: Vec<usize> = (nbi..items.len()).filter(|&i| alive[i] && tangent.contains(&items[i].0) && (deg[ends[i][0]] == 1 || deg[ends[i][1]] == 1)).collect();
        if drop.is_empty() { break; }
        for i in drop { alive[i] = false; }
    }
    // half-edge h: item h/2, forward when even; region on the left
    let nh = 2 * items.len();
    let from = |h: usize| ends[h / 2][h % 2];
    let to = |h: usize| ends[h / 2][1 - h % 2];
    let path = |h: usize| -> Vec<P2> { let p = &items[h / 2].1; if h.is_multiple_of(2) { p.clone() } else { p.iter().rev().copied().collect() } };
    let angle = |h: usize| {
        let p = &items[h / 2].1;
        let at = |i: usize| if h.is_multiple_of(2) { p[i] } else { p[p.len() - 1 - i] };
        let o = at(0);
        let q = (1..p.len()).map(at).find(|q| *q != o).unwrap_or(o);
        (q[1] - o[1]).datan2(q[0] - o[0])
    };
    let mut out: Vec<Vec<usize>> = vec![vec![]; nodes.len()];
    for h in 0..nh { if alive[h / 2] { out[from(h)].push(h); } }
    let ang: Vec<f64> = (0..nh).map(angle).collect();
    for l in out.iter_mut() { l.sort_by(|&a, &b| ang[a].total_cmp(&ang[b])); }
    let dangling = out.iter().filter(|l| l.len() == 1).count();
    if dangling > 0 && crate::debug("bool") {
        for (n, l) in out.iter().enumerate().filter(|(_, l)| l.len() == 1).take(6) {
            let h = l[0];
            let same_v: Vec<(usize, P2)> = nodes.iter().enumerate().filter(|(_, x)| x.0 == nodes[n].0).map(|(i, x)| (i, x.1)).collect();
            let q = nodes[n].1;
            let near = items.iter().enumerate().filter(|(i, _)| *i != h / 2).map(|(i, it)| (it.1.windows(2).map(|w| crate::trim::pt_seg(q, w[0], w[1])).fold(f64::MAX, f64::min), i)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            let it = &items[near.1];
            eprintln!("     nearest other item edge {:?} at uv dist {:.2e}, its ends {:?} {:?} vertices {:?}", it.0, near.0, it.1[0], it.1[it.1.len() - 1], it.3);
            eprintln!("   dangling node {n} vertex {:?} uv {:?} item edge {:?} ({} pts, len uv {:.2e}) nodes of same vertex {same_v:?}", nodes[n].0, nodes[n].1, items[h / 2].0, items[h / 2].1.len(), { let p = &items[h / 2].1; p.windows(2).map(|q| (q[1][0] - q[0][0]).dhypot(q[1][1] - q[0][1])).sum::<f64>() });
        }
    }
    let mut pos = vec![0usize; nh];
    for l in &out { for (k, &h) in l.iter().enumerate() { pos[h] = k; } }
    let next = |h: usize| { let l = &out[to(h)]; l[(pos[h ^ 1] + l.len() - 1) % l.len()] };
    let mut seen: Vec<bool> = (0..nh).map(|h| !alive[h / 2]).collect();
    let mut outer: Vec<(Vec<usize>, Vec<P2>)> = vec![];
    let mut holes: Vec<(Vec<usize>, Vec<P2>)> = vec![];
    for h0 in 0..nh {
        if seen[h0] { continue; }
        let (mut cyc, mut h) = (vec![], h0);
        while !seen[h] { seen[h] = true; cyc.push(h); h = next(h); }
        let poly: Vec<P2> = cyc.iter().flat_map(|&h| { let mut p = path(h); p.pop(); p }).collect();
        let a = area(&poly);
        if a > 0.0 { outer.push((cyc, poly)); } else if a < 0.0 { holes.push((cyc, poly)); }
    }
    // a point left of the longest segments of `poly`, strictly inside it, accepted by `ok`
    let probe = |poly: &[P2], ok: &dyn Fn(P2) -> bool| -> Option<P2> {
        let n = poly.len();
        let size = area(poly).abs().sqrt();
        let mut segs: Vec<(f64, usize)> = (0..n).map(|i| { let (a, b) = (poly[i], poly[(i + 1) % n]); ((b[0] - a[0]).dhypot(b[1] - a[1]), i) }).filter(|x| x.0 > 0.0).collect();
        segs.sort_by(|x, y| y.0.total_cmp(&x.0));
        for f in [0.1, 0.03, 0.01, 1e-3, 1e-4, 1e-5] {
            for &(l, i) in segs.iter().take(8) {
                let (a, b) = (poly[i], poly[(i + 1) % n]);
                let d = f * size / l;
                let m = [(a[0] + b[0]) / 2.0 - (b[1] - a[1]) * d, (a[1] + b[1]) / 2.0 + (b[0] - a[0]) * d];
                if in_poly(m, poly) && ok(m) { return Some(m); }
            }
        }
        None
    };
    // regions: counter-clockwise cycles bounding face material (not the inside of a face hole)
    // a cycle through a boundary item has face material on its left exactly when it runs along the loop (forward half-edge);
    // a cycle of cuts only (a cut loop inside a region) is tested at a point
    let material = |c: &[usize], p: &[P2]| match c.iter().find(|&&h| h / 2 < nbi) { Some(&h) => h % 2 == 0, None => probe(p, &|m| tr.inside(m)).is_some() };
    let mut regs: Vec<(Vec<usize>, Vec<P2>, Vec<usize>)> = outer.into_iter().filter(|(c, p)| material(c, p)).map(|(c, p)| (c, p, vec![])).collect();
    // holes: clockwise cycles, owned by the smallest region containing a point just left of them (regions whose box
    // excludes the point cannot contain it)
    let rbox: Vec<([f64; 4], f64)> = regs.iter().map(|(_, p, _)| (p.iter().fold([f64::MAX, f64::MIN, f64::MAX, f64::MIN], |b, q| [b[0].min(q[0]), b[1].max(q[0]), b[2].min(q[1]), b[3].max(q[1])]), area(p))).collect();
    for (hi, (_, hp)) in holes.iter().enumerate() {
        let n = hp.len();
        let Some(i) = (0..n).max_by(|&i, &j| { let l = |i: usize| (hp[(i + 1) % n][0] - hp[i][0]).dhypot(hp[(i + 1) % n][1] - hp[i][1]); l(i).total_cmp(&l(j)) }) else { continue };
        let (a, b) = (hp[i], hp[(i + 1) % n]);
        let d = 1e-7 / (b[0] - a[0]).dhypot(b[1] - a[1]).max(1e-300);
        let m = [(a[0] + b[0]) / 2.0 - (b[1] - a[1]) * d, (a[1] + b[1]) / 2.0 + (b[0] - a[0]) * d];
        let in_box = |r: usize| { let b = rbox[r].0; m[0] >= b[0] && m[0] <= b[1] && m[1] >= b[2] && m[1] <= b[3] };
        if let Some(r) = (0..regs.len()).filter(|&r| in_box(r) && in_poly(m, &regs[r].1)).min_by(|&x, &y| rbox[x].1.total_cmp(&rbox[y].1)) { regs[r].2.push(hi); }
    }
    let lp = |cyc: &[usize]| cyc.iter().filter(|&&h| items[h / 2].0 != no_edge()).map(|&h| (items[h / 2].0, items[h / 2].2 == (h % 2 == 0))).collect::<Vec<_>>();
    let regions = regs.iter().filter_map(|(c, p, hs)| {
        let hp: Vec<&Vec<P2>> = hs.iter().map(|&i| &holes[i].1).collect();
        let m = probe(p, &|m| !hp.iter().any(|h| in_poly(m, h)))?;
        Some(Region { loops: std::iter::once(lp(c)).chain(hs.iter().map(|&i| lp(&holes[i].0))).collect(), probe: m })
    }).collect();
    (regions, dangling)
}
