//! Watertight tessellation of B-rep faces.
//!
//! Every edge is tessellated once (the same parameters for each face that uses it; the end points are the
//! topological vertices), so neighbouring faces share their boundary points exactly. Each face is triangulated in
//! its normalized UV frame (sweep-line triangulation of the trimmed loops) and refined by conforming red-green
//! subdivision of interior edges until every triangle is within the chordal tolerance of the surface. The face
//! meshes are merged on their shared points into one indexed mesh.
use crate::geom::*;
use crate::mesh_attr::{classify, surface_normal, Corner, EdgeUse, MeshEdge};
use crate::fxhash::FxMap;
use crate::par;
use crate::topo::*;
use crate::tri::triangulate_src;
use crate::trim::{Seam, Trim, P2};

#[derive(Clone, Copy, Debug)]
pub struct Opts {
    /// chordal tolerance (model units): edges and triangles stay this close to the exact geometry
    pub chord: f64,
    /// triangle budget per face
    pub max_tris: usize,
    /// the edges' chordal tolerance as a fraction of `chord` (CATIA draws curves finer than surfaces: 0.1)
    pub edge_ratio: f64,
}
impl Default for Opts { fn default() -> Self { Opts { chord: 1e-3, max_tris: 200_000, edge_ratio: 0.1 } } }
/// The display tessellation's density as plain options: the chordal tolerance as a fraction of the part's diagonal (`sag_rel`), and the
/// edges' as a fraction of that (`edge_ratio`). Defaults: the values every mesh hash and file is made with (`SAG_REL`, `Opts::default()`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Density { pub sag_rel: f64, pub edge_ratio: f64 }
impl Default for Density { fn default() -> Self { Density { sag_rel: SAG_REL, edge_ratio: Opts::default().edge_ratio } } }
/// the default chordal tolerance relative to the part's diagonal
pub const SAG_REL: f64 = 1e-3;
impl Opts { fn edge_chord(&self) -> f64 { self.chord * self.edge_ratio } }

/// identity of a mesh point: a topological vertex, the k-th tessellation point of an edge, or a face-interior point
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Key { V(u32), E(u32, u32), F(u32, u32) }

/// indexed triangle mesh; `face[i]` is the B-rep face of triangle i (index into the face list given); `nrm[i]` the
/// surface normals at its corners and `edges` the B-rep edges (see `mesh_attr`)
#[derive(Default)]
pub struct Mesh { pub pos: Vec<V>, pub tri: Vec<[u32; 3]>, pub face: Vec<u32>, pub nrm: Vec<Corner>, pub edges: Vec<MeshEdge> }

#[derive(Default, Debug, Clone)]
pub struct Stats {
    pub faces: usize,
    /// faces whose loops gave no triangles
    pub empty: usize,
    /// faces that hit the pass or triangle budget before meeting the chordal tolerance
    pub coarse: usize,
    /// largest measured chord deviation (at edge midpoints and triangle centroids)
    pub max_dev: f64,
    /// triangles by their largest measured deviation, in units of `Opts::chord` (see `refine::dev_quantile`)
    pub dev_hist: [u32; crate::refine::DEV_BINS],
    /// corners whose surface normal is undefined (zero vector in the mesh)
    pub bad_normals: usize,
}

struct FaceMesh { keys: Vec<Key>, pos: Vec<V>, nrm: Vec<V>, uses: Vec<EdgeUse>, tri: Vec<[usize; 3]>, coarse: bool, dev: f64, hist: [u32; crate::refine::DEV_BINS] }


/// The mesh of a face whose boundary points all lie within `4 chord` of each other: the loops' points projected into the
/// plane of their Newell normal (the face's outward normal: its loops run counter-clockwise about it), triangulated
/// there. None for a bigger face, or a loop with no area.
fn tiny_face(tr: &Trim, rkeys: &[Vec<(Key, V)>], fi: u32, chord: f64) -> Option<FaceMesh> {
    let (keys, pos, tri, n) = tiny_triangles(rkeys, chord)?;
    let nrm = vec![n; pos.len()];
    let uses = tr.loops.iter().flatten().map(|it| {
        let mut pts = it.p.clone();
        if !it.sense { pts.reverse(); }
        EdgeUse { edge: it.e.0, face: fi, nrm: vec![n; pts.len()], pts }
    }).collect();
    Some(FaceMesh { keys, pos, nrm, uses, tri, coarse: false, dev: 0.0, hist: Default::default() })
}

/// the points, triangles and outward normal of `tiny_face`
fn tiny_triangles(rkeys: &[Vec<(Key, V)>], chord: f64) -> Option<(Vec<Key>, Vec<V>, Vec<[usize; 3]>, V)> {
    let loops: Vec<Vec<(Key, V)>> = rkeys.iter().map(|r| { let mut q: Vec<(Key, V)> = vec![]; for &x in r { if q.last().map(|l| l.0) != Some(x.0) { q.push(x); } } while q.len() > 1 && q[0].0 == q[q.len() - 1].0 { q.pop(); } q }).filter(|q| q.len() >= 3).collect();
    if loops.is_empty() { return None; }
    let all: Vec<V> = loops.iter().flatten().map(|x| x.1).collect();
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in &all { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
    if norm(sub(hi, lo)) > 4.0 * chord { return None; }
    let mut nw = [0.0; 3];
    for q in &loops { for k in 0..q.len() { nw = addv(nw, cross(q[k].1, q[(k + 1) % q.len()].1)); } }
    if !(norm(nw) > 0.0) { return None; }
    let n = unit(nw);
    let a = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let e1 = unit(cross(n, a));
    let e2 = cross(n, e1);
    let rings: Vec<Vec<P2>> = loops.iter().map(|q| q.iter().map(|x| [dot(x.1, e1), dot(x.1, e2)]).collect()).collect();
    let (_, src, tri) = triangulate_src(&rings);
    if tri.is_empty() { return None; }
    let keys = src.iter().map(|&(r, i)| loops[r][i].0).collect();
    let pos = src.iter().map(|&(r, i)| loops[r][i].1).collect();
    Some((keys, pos, tri, n))
}

/// points between `a` and `c` (UV, surface point), bisecting the straight UV link until its facets are within half the chord
fn bisect(ev: &dyn Fn(P2) -> D2, a: (P2, V), c: (P2, V), chord: f64, depth: u32, out: &mut Vec<P2>) {
    let m = [(a.0[0] + c.0[0]) / 2.0, (a.0[1] + c.0[1]) / 2.0];
    let pm = ev(m).p;
    if depth == 0 || norm(sub(pm, mulv(addv(a.1, c.1), 0.5))) <= 0.5 * chord { return; }
    bisect(ev, a, (m, pm), chord, depth - 1, out);
    out.push(m);
    bisect(ev, (m, pm), c, chord, depth - 1, out);
}

/// Loops that wrap a period of the surface (two circles round a cylinder, with no seam edge between them) enclose no area in UV on
/// their own: the ring of each is open (its last point is its first, a period on). Such a pair, one running +period and one
/// -period, becomes one ring: the first loop, its end point (the start's key, a period on), a link to the second loop's point
/// nearest in the period direction (the second loop starts there), that loop and its end point, and the same link back to the
/// first loop's start. The link is one seam curve of the surface traversed both ways, sampled to `chord` (its points are the
/// same mesh points on both sides), so the faces next to it stay watertight and its facets stay on the surface.
fn sub2(a: P2, b: P2) -> P2 { [a[0] - b[0], a[1] - b[1]] }

fn wrap_pairs(tr: &Trim, sf: &dyn Surf, ev: &dyn Fn(P2) -> D2, fi: u32, chord: f64, rings: &mut Vec<Vec<P2>>, rkeys: &mut Vec<Vec<(Key, V)>>, ron: &mut Vec<Vec<[u32; 2]>>) {
    for k in 0..2 {
        if !(tr.per[k] > 0.0) { continue; }
        let per = tr.per[k];
        // the whole periods each loop advances along direction k
        let wind: Vec<i64> = tr.loops.iter().map(|l| match (l.first(), l.last()) {
            (Some(f), Some(e)) => {
                let (a, b) = (f.uv[0], e.uv[e.uv.len() - 1]);
                let w = ((b[k] - a[k]) / per).round();
                // a loop that wraps ends exactly on its start (same vertex) a whole period on
                if w != 0.0 && (b[k] - a[k] - w * per).abs() < 1e-6 * per && (b[1 - k] - a[1 - k]).abs() < 1e-6 * (1.0 + a[1 - k].abs()) { w as i64 } else { 0 }
            }
            _ => 0,
        }).collect();
        // one wrapping loop alone round a pole (a sphere's or cone's cap): the face reaches the pole, which closes it
        if k == 0 && wind.iter().filter(|&&w| w != 0).count() == 1 {
            let a = wind.iter().position(|&w| w != 0).unwrap();
            let (pl, d) = (sf.poles(), sf.dom());
            // the face is on the left of its loop: above it (+v) when the loop runs +u
            let up = wind[a] > 0;
            if !(if up { pl[1] } else { pl[0] }) || rings[a].len() < 2 { continue; }
            let vp = if up { d[3] } else { d[2] };
            { let n = rings[a].len(); if n > 2 && rkeys[a][n - 1].0 == rkeys[a][0].0 { rings[a].pop(); rkeys[a].pop(); ron[a].pop(); } }
            let start = rings[a][0];
            let end_a = [start[0] + wind[a] as f64 * per, start[1]];
            let top = [end_a[0], vp];
            let pole_pos = ev(top).p;
            let mut mid: Vec<P2> = vec![];
            bisect(ev, (end_a, rkeys[a][0].1), (top, pole_pos), chord, 14, &mut mid);
            let link: Vec<(Key, V)> = mid.iter().enumerate().map(|(i, &q)| (Key::F(fi, u32::MAX - i as u32), ev(q).p)).collect();
            let pole = (Key::F(fi, u32::MAX - 100_000), pole_pos);
            let (mut ring, mut keys, mut on) = (rings[a].clone(), rkeys[a].clone(), ron[a].clone());
            ring.push(end_a); keys.push(rkeys[a][0]); on.push(ron[a][0]);
            ring.extend(mid.iter().copied()); keys.extend(link.iter().copied()); on.extend(mid.iter().map(|_| [u32::MAX - 1; 2]));
            ring.push(top); keys.push(pole); on.push([u32::MAX - 3; 2]);
            // along the pole line back a period, then down the link reversed
            ring.push([start[0], vp]); keys.push(pole); on.push([u32::MAX - 3; 2]);
            ring.extend(mid.iter().rev().map(|&q| [q[0] - wind[a] as f64 * per, q[1]])); keys.extend(link.iter().rev().copied()); on.extend(mid.iter().map(|_| [u32::MAX - 2; 2]));
            rings[a] = ring; rkeys[a] = keys; ron[a] = on;
            return;
        }
        let (Some(a), Some(b)) = (wind.iter().position(|&w| w == 1), wind.iter().position(|&w| w == -1)) else { continue };
        if wind.iter().filter(|&&w| w != 0).count() != 2 || rings[a].len() < 2 || rings[b].len() < 2 { continue; }
        // a wrapping loop's ring ends with its end point (its start's key, a period on): the links add it back where it belongs
        for &i in &[a, b] {
            let n = rings[i].len();
            if n > 2 && rkeys[i][n - 1].0 == rkeys[i][0].0 { rings[i].pop(); rkeys[i].pop(); ron[i].pop(); }
        }
        // the second loop rotated to start at its point nearest the first loop's start in direction k, on the sheet next to the first's end
        let shifted = |q: P2, x: f64| { let mut q = q; q[k] += x; q };
        let start = rings[a][0];
        let nb = rings[b].len();
        let drift = wind[b] as f64 * per;
        let rotated = |j: usize| -> Vec<P2> {
            let mut rb: Vec<P2> = (0..nb).map(|i| if i + j < nb { rings[b][i + j] } else { shifted(rings[b][i + j - nb], drift) }).collect();
            let sh = ((start[k] + per - rb[0][k]) / per).round() * per;
            for q in rb.iter_mut() { q[k] += sh; }
            rb
        };
        // the link must not run along or across the loops: candidates by distance, the first that leaves them alone
        let end_a0 = shifted(start, per);
        let clear = |rb: &Vec<P2>| -> bool {
            let ra = &rings[a];
            let segs: Vec<(P2, P2)> = (0..ra.len() - 1).map(|i| (ra[i], ra[i + 1])).chain((0..nb - 1).map(|i| (rb[i], rb[i + 1]))).chain([(ra[ra.len() - 1], end_a0), (rb[nb - 1], shifted(rb[0], -per))]).collect();
            let same = |p: P2, q: P2| (p[0] - q[0]).abs() < 1e-12 && (p[1] - q[1]).abs() < 1e-12;
            [(end_a0, rb[0]), (shifted(rb[0], -per), start)].iter().all(|&(x, y)| segs.iter().all(|&(c, d)| {
                let touches = same(c, x) || same(c, y) || same(d, x) || same(d, y);
                if touches {
                    // sharing an end is fine unless the segment lies along the link
                    let (l, m) = (sub2(y, x), sub2(d, c));
                    let cr = l[0] * m[1] - l[1] * m[0];
                    return cr.abs() > 1e-6 * (l[0].hypot(l[1]) * m[0].hypot(m[1]));
                }
                crate::trim::seg_cross(x, y, c, d).is_none()
            }))
        };
        let dist = |q: P2| { let d = (q[k] - start[k]) / per; (d - d.round()).abs() };
        let mut order: Vec<usize> = (0..nb).collect();
        order.sort_by(|&x, &y| dist(rings[b][x]).total_cmp(&dist(rings[b][y])).then(x.cmp(&y)));
        let j = order.iter().copied().find(|&j| clear(&rotated(j))).unwrap_or(order[0]);
        let rb = rotated(j);
        let kb: Vec<(Key, V)> = (0..nb).map(|i| rkeys[b][(i + j) % nb]).collect();
        let ob: Vec<[u32; 2]> = (0..nb).map(|i| ron[b][(i + j) % nb]).collect();
        let end_a = shifted(start, per);
        let end_b = shifted(rb[0], -per);
        // the link from the first loop's end to the second's start: points between them, on the surface, within the chord of their facets
        let (x, y) = (end_a, rb[0]);
        let mut mid: Vec<P2> = vec![];
        bisect(ev, (x, rkeys[a][0].1), (y, kb[0].1), chord, 14, &mut mid);
        // keys of the link's points: high face-point numbers no refinement point reaches
        let link: Vec<(Key, V)> = mid.iter().enumerate().map(|(i, &q)| (Key::F(fi, u32::MAX - i as u32), ev(q).p)).collect();
        let (mut ring, mut keys, mut on) = (rings[a].clone(), rkeys[a].clone(), ron[a].clone());
        ring.push(end_a); keys.push(rkeys[a][0]); on.push(ron[a][0]);
        ring.extend(mid.iter().copied()); keys.extend(link.iter().copied()); on.extend(mid.iter().map(|_| [u32::MAX - 1; 2]));
        ring.extend(rb); keys.extend(kb.iter().copied()); on.extend(ob.iter().copied());
        ring.push(end_b); keys.push(kb[0]); on.push(ob[0]);
        // back from the second loop's end to the first's start: the link reversed, a period back
        ring.extend(mid.iter().rev().map(|&q| shifted(q, -per))); keys.extend(link.iter().rev().copied()); on.extend(mid.iter().map(|_| [u32::MAX - 2; 2]));
        // the other loops (holes) stay; the merged ring replaces the two
        let (mut nr, mut nk, mut no) = (vec![ring], vec![keys], vec![on]);
        for i in (0..rings.len()).filter(|&i| i != a && i != b) { nr.push(rings[i].clone()); nk.push(rkeys[i].clone()); no.push(ron[i].clone()); }
        *rings = nr; *rkeys = nk; *ron = no;
        return;
    }
}

fn face_mesh(b: &Body, fi: u32, f: Id<Face>, o: &Opts, tr: &Trim) -> FaceMesh {
    let fc = b.faces.get(f);
    let sw = Seam::of(fc.surface.as_ref());
    let s: &dyn Surf = sw.as_ref().map_or(fc.surface.as_ref(), |x| x);
    // ring points and their keys (the ring of a loop is its items' points without each item's last point)
    let mut rings: Vec<Vec<P2>> = vec![];
    let mut rkeys: Vec<Vec<(Key, V)>> = vec![];
    // B-rep edges each ring point lies on (a vertex lies on two)
    let mut ron: Vec<Vec<[u32; 2]>> = vec![];
    for l in &tr.loops {
        let (mut r, mut k) = (vec![], vec![]);
        let mut on = vec![];
        for (ii, it) in l.iter().enumerate() {
            let n = it.uv.len();
            // as Trim::ring: the last point stays when the next edge starts elsewhere in UV (a pole line)
            let upto = if it.uv[n - 1] != l[(ii + 1) % l.len()].uv[0] { n } else { n - 1 };
            for j in 0..upto {
                let key = if j == 0 { Key::V(it.v[0].0) } else if j == n - 1 { Key::V(it.v[1].0) } else { Key::E(it.e.0, if it.sense { j } else { n - 1 - j } as u32) };
                r.push(it.uv[j]);
                k.push((key, it.p[j]));
                let other = if j == 0 { l[(ii + l.len() - 1) % l.len()].e.0 } else if j == n - 1 { l[(ii + 1) % l.len()].e.0 } else { it.e.0 };
                on.push([it.e.0, other]);
            }
        }
        rings.push(r);
        rkeys.push(k);
        ron.push(on);
    }
    {
        let ev0 = |q: P2| { let r = tr.raw(q); let d = s.ev1(r[0], r[1]); D2 { u: mulv(d.u, tr.sg), uv: mulv(d.uv, tr.sg), ..d } };
        wrap_pairs(tr, s, &ev0, fi, o.chord, &mut rings, &mut rkeys, &mut ron);
    }
    // a single clockwise loop (not wrapping a period) still bounds the region inside it: triangulate it reversed and
    // orient the triangles along the loop, so shared edges stay opposite to the neighbouring faces
    let cw = rings.len() == 1 && crate::trim::area(&rings[0]) < 0.0;
    if cw { rings[0].reverse(); rkeys[0].reverse(); }
    let (mut uv, src, mut tri) = triangulate_src(&rings);
    let mut keys: Vec<Key> = src.iter().map(|&(r, i)| rkeys[r][i].0).collect();
    // a face no larger than the chord (its UV loop has collapsed: all its points lie within the tolerance of a pole, say) is
    // flat to the tolerance: its triangles come from its boundary points in their best-fit plane
    if tri.is_empty() {
        if cw { rkeys[0].reverse(); }
        if let Some(fm) = tiny_face(tr, &rkeys, fi, o.chord) { return fm; }
        if cw { rkeys[0].reverse(); }
    }
    if crate::debug_face() == Some(b.faces.get(f).origin.src) {
        eprintln!("surface dom {:?} per {:?} poles {:?} sense {}", s.dom(), s.periods(), s.poles(), tr.sg);
        for l in &tr.loops { for it in l { eprintln!("item edge #{} sense {} uv {:?} p {:?}", b.edges.get(it.e).origin.src, it.sense, it.uv, it.p); } }
        for r in &rings { eprintln!("ring {}", r.iter().map(|q| format!("{:e} {:e}", q[0], q[1])).collect::<Vec<_>>().join(";")); }
    }
    if crate::debug("lost") {
        // ring segments that are not triangle edges (the triangulation skipped a ring point or cut across it)
        let mut te: std::collections::HashSet<(usize, usize)> = Default::default();
        for t in &tri { for k in 0..3 { let (a, c) = (t[k], t[(k + 1) % 3]); te.insert((a.min(c), a.max(c))); } }
        let id: FxMap<(usize, usize), usize> = src.iter().enumerate().map(|(i, &x)| (x, i)).collect();
        let lost = rings.iter().enumerate().flat_map(|(r, q)| (0..q.len()).map(move |k| (r, k))).filter(|&(r, k)| {
            let n = rings[r].len();
            match (id.get(&(r, k)), id.get(&(r, (k + 1) % n))) { (Some(&a), Some(&c)) => a != c && !te.contains(&(a.min(c), a.max(c))), _ => false }
        }).count();
        if lost > 0 { eprintln!("face STEP #{}: {lost} ring segments are not triangle edges ({} rings, {} points)", b.faces.get(f).origin.src, rings.len(), src.len()); }
    }
    let on: Vec<[u32; 2]> = src.iter().map(|&(r, i)| ron[r][i]).collect();
    // an interior edge between two points of the same B-rep edge would also exist in the neighbouring face
    // (non-manifold connectivity): such edges are always split
    let same_edge = |a: usize, c: usize| a < on.len() && c < on.len() && on[a].iter().any(|e| on[c].contains(e));
    let mut pos: Vec<V> = src.iter().map(|&(r, i)| rkeys[r][i].1).collect();
    // the surface over the triangulation's UV (u mirrored when the face is reversed: derivatives in u follow)
    let ev = |q: P2| { let r = tr.raw(q); let d = s.ev(r[0], r[1]); D2 { u: mulv(d.u, tr.sg), uv: mulv(d.uv, tr.sg), ..d } };
    let n0 = uv.len();
    let ro = crate::refine::Opts { chord: o.chord, max_tris: o.max_tris, flat: matches!(s.analytic(), Some(Analytic::Plane { .. })) };
    let ev1 = |q: P2| { let r = tr.raw(q); let d = s.ev1(r[0], r[1]); D2 { u: mulv(d.u, tr.sg), uv: mulv(d.uv, tr.sg), ..d } };
    let r = crate::refine::refine_with(&ev, &ev1, &mut uv, &mut pos, &mut tri, &same_edge, &ro);
    keys.extend((n0..uv.len()).map(|i| Key::F(fi, i as u32)));
    let (coarse, dev, hist) = (r.coarse, r.dev, r.hist);
    if cw { for t in tri.iter_mut() { t.swap(1, 2); } }
    // outward surface normals at the mesh points and along the edges (zero where undefined)
    let toward = [0.5 * (uv.iter().map(|q| q[0]).fold(f64::MAX, f64::min) + uv.iter().map(|q| q[0]).fold(f64::MIN, f64::max)), 0.5 * (uv.iter().map(|q| q[1]).fold(f64::MAX, f64::min) + uv.iter().map(|q| q[1]).fold(f64::MIN, f64::max))];
    let normal = |q: P2| surface_normal(&ev, q, toward).unwrap_or([0.0; 3]);
    let nrm: Vec<V> = uv.iter().map(|&q| normal(q)).collect();
    let uses: Vec<EdgeUse> = tr.loops.iter().flatten().map(|it| {
        let (mut pts, mut nrm): (Vec<V>, Vec<V>) = (it.p.clone(), it.uv.iter().map(|&q| normal(q)).collect());
        if !it.sense { pts.reverse(); nrm.reverse(); }
        EdgeUse { edge: it.e.0, face: fi, pts, nrm }
    }).collect();
    FaceMesh { keys, pos, nrm, uses, tri, coarse, dev, hist }
}

/// tessellate the given faces into one mesh, merged on shared vertices and edge points
pub fn tessellate(b: &Body, faces: &[Id<Face>], o: &Opts, workers: usize) -> (Mesh, Stats) {
    // edge tolerances: start at the chord; edges whose tessellation makes loops cross (loops closer than the chord)
    // or whose UV segments leave the chord tolerance are refined, for every face that uses them
    let mut sag: FxMap<Id<Edge>, f64> = FxMap::default();
    let t0 = crate::clock::Instant::now();
    // only faces using an edge refined in the previous round can change: the others are not rebuilt (a sewn model
    // has edges that never resolve, and rebuilding every face's trim each round cost 8 passes over the model)
    let mut users: FxMap<Id<Edge>, Vec<usize>> = FxMap::default();
    for (i, &f) in faces.iter().enumerate() { for l in b.face_loops(f) { for (e, _) in l { users.entry(e).or_default().push(i); } } }
    let mut todo: Vec<usize> = (0..faces.len()).collect();
    // each face's trim at the current edge tolerances: meshing reuses the last one built (a face is rebuilt only when
    // one of its edges was refined)
    let mut trims: Vec<Option<Trim>> = faces.iter().map(|_| None).collect();
    let build = |i: usize, sag: &FxMap<Id<Edge>, f64>| { let fc = b.faces.get(faces[i]); let sw = Seam::of(fc.surface.as_ref()); Trim::with_edge_sag(b, sw.as_ref().map_or(fc.surface.as_ref(), |x| x as &dyn Surf), fc.sense != sw.as_ref().map_or(false, |x| x.flipped()), &b.face_loops(faces[i]), &|e| sag.get(&e).copied().unwrap_or(o.edge_chord())) };
    // the violation each edge showed when last refined, per kind (crossing pairs; bent distance): an edge is refined
    // again only while its violation keeps falling (a face whose edges lie farther off its surface than the chord, or
    // whose loops touch, would otherwise be refined to the round limit for nothing)
    let mut last: FxMap<(bool, Id<Edge>), f64> = FxMap::default();
    for _ in 0..8 {
        let built: Vec<(Trim, Vec<(bool, Id<Edge>, f64)>)> = par::map(todo.len(), workers, |j| {
            let t = build(todo[j], &sag);
            let fs = b.faces.get(faces[todo[j]]).surface.as_ref();
            let sw = Seam::of(fs);
            let sd: &dyn Surf = sw.as_ref().map_or(fs, |x| x);
            let mut v: Vec<(bool, Id<Edge>, f64)> = t.crossing_edges().into_iter().map(|(e, n)| (true, e, n as f64)).collect();
            v.extend(t.bent_edges(sd, o.chord).into_iter().map(|(e, d)| (false, e, d)));
            (t, v)
        });
        let mut now: FxMap<(bool, Id<Edge>), f64> = FxMap::default();
        for (&i, (t, v)) in todo.iter().zip(built) {
            trims[i] = Some(t);
            for (k, e, m) in v { let x = now.entry((k, e)).or_insert(0.0); *x = x.max(m); }
        }
        if crate::debug("tess") {
            eprintln!("refine round: {} edge violations in {} faces", now.len(), todo.len());
            let mut v: Vec<_> = now.iter().map(|(&(k, e), &m)| (b.edges.get(e).origin.src, if k { "crossing pairs" } else { "bent distance" }, m)).collect();
            v.sort_by(|x, y| x.0.cmp(&y.0));
            for (e, k, m) in v { eprintln!("  edge #{e}: {k} {m:.3e}"); }
        }
        let mut changed: Vec<Id<Edge>> = vec![];
        for (&(k, e), &m) in &now {
            // falling: fewer crossing pairs, or a bent distance down by a third
            let falling = last.get(&(k, e)).map_or(true, |&p| if k { m < p } else { m < 0.7 * p });
            if falling { last.insert((k, e), m); changed.push(e); }
        }
        changed.sort_unstable_by_key(|e| e.0);
        changed.dedup();
        if changed.is_empty() { todo.clear(); break; }
        for &e in &changed { let v = sag.entry(e).or_insert(o.edge_chord()); *v *= 0.25; }
        todo = changed.iter().flat_map(|e| users.get(e).into_iter().flatten().copied()).collect();
        todo.sort_unstable();
        todo.dedup();
    }
    // the rounds are bounded: faces whose edges the last round refined are not yet rebuilt
    let built = par::map(todo.len(), workers, |j| build(todo[j], &sag));
    for (&i, t) in todo.iter().zip(built) { trims[i] = Some(t); }
    let t1 = crate::clock::Instant::now();
    // the faces with the most boundary points go first: they cost the most, and a big one met last leaves the other
    // workers idle at the end
    let mut order: Vec<usize> = (0..faces.len()).collect();
    let cost = |i: usize| trims[i].as_ref().map_or(0, |t| t.loops.iter().flatten().map(|it| it.uv.len()).sum::<usize>());
    order.sort_by_key(|&i| std::cmp::Reverse(cost(i)));
    let mut meshed: Vec<Option<FaceMesh>> = par::map(faces.len(), workers, |j| { let i = order[j]; face_mesh(b, i as u32, faces[i], o, trims[i].as_ref().unwrap()) }).into_iter().map(Some).collect();
    let mut fms: Vec<FaceMesh> = Vec::with_capacity(faces.len());
    let mut slot: Vec<usize> = vec![0; faces.len()];
    for (j, &i) in order.iter().enumerate() { slot[i] = j; }
    for i in 0..faces.len() { fms.push(meshed[slot[i]].take().unwrap()); }
    let t2 = crate::clock::Instant::now();
    let mut st = Stats { faces: faces.len(), ..Default::default() };
    let mut m = Mesh::default();
    let mut uses: Vec<EdgeUse> = vec![];
    let mut index: FxMap<Key, u32> = FxMap::default();
    for (fi, fm) in fms.into_iter().enumerate() {
        if fm.tri.is_empty() { st.empty += 1; if crate::debug("tess") { eprintln!("empty face STEP #{}", b.faces.get(faces[fi]).origin.src); } }
        st.coarse += fm.coarse as usize;
        if fm.coarse && crate::debug("tess") { let f = b.faces.get(faces[fi]); eprintln!("coarse face STEP #{} dom {:?} per {} {} tris {} dev {:.2e}", f.origin.src, f.surface.dom(), f.surface.per_u(), f.surface.per_v(), fm.tri.len(), fm.dev); }
        if fm.dev > 1.5 * o.chord && crate::debug("tess") { let f = b.faces.get(faces[fi]); eprintln!("deviant face STEP #{} dom {:?} per {} {} tris {} dev {:.2e} (chord {:.2e})", f.origin.src, f.surface.dom(), f.surface.per_u(), f.surface.per_v(), fm.tri.len(), fm.dev, o.chord); }
        st.max_dev = st.max_dev.max(fm.dev);
        for (a, b) in st.dev_hist.iter_mut().zip(fm.hist) { *a += b; }
        let ids: Vec<u32> = fm.keys.iter().zip(&fm.pos).map(|(k, p)| *index.entry(*k).or_insert_with(|| { m.pos.push(*p); (m.pos.len() - 1) as u32 })).collect();
        for c in fm.tri {
            let t = [ids[c[0]], ids[c[1]], ids[c[2]]];
            if t[0] == t[1] || t[1] == t[2] || t[2] == t[0] { continue; }
            m.tri.push(t);
            m.face.push(fi as u32);
            m.nrm.push(c.map(|k| fm.nrm[k].map(|x| x as f32)));
        }
        uses.extend(fm.uses);
    }
    st.bad_normals = m.nrm.iter().flatten().filter(|n| **n == [0.0; 3]).count();
    m.edges = classify(uses);
    if crate::debug("time") { eprintln!("tessellate: edge rounds {:.0} ms, faces {:.0} ms, merge {:.0} ms ({workers} workers)", (t1 - t0).as_secs_f64() * 1e3, (t2 - t1).as_secs_f64() * 1e3, t2.elapsed().as_secs_f64() * 1e3); }
    (m, st)
}

/// watertightness: directed edges without their reverse (open), and undirected edges used more than twice
pub fn open_edges(m: &Mesh) -> (usize, usize) {
    let mut d: FxMap<(u32, u32), i32> = FxMap::default();
    let mut u: FxMap<(u32, u32), u32> = FxMap::default();
    for t in &m.tri {
        for k in 0..3 {
            let (a, c) = (t[k], t[(k + 1) % 3]);
            *d.entry((a, c)).or_default() += 1;
            *d.entry((c, a)).or_default() -= 1;
            *u.entry((a.min(c), a.max(c))).or_default() += 1;
        }
    }
    (d.values().filter(|v| **v > 0).map(|v| *v as usize).sum(), u.values().filter(|v| **v > 2).count())
}

/// enclosed volume of a closed mesh (divergence theorem)
/// the angle (degrees, orientation ignored) between each corner's exact surface normal and its triangle's normal, per triangle the
/// largest: (maximum, the value 99 % of the triangles stay within, the value 99 % of the surface area stays within, the fraction of
/// corners whose normal points against the triangle's); corners without a normal are skipped
pub fn normal_deviation(m: &Mesh) -> (f64, f64, f64, f64) {
    let (mut flipped, mut corners) = (0usize, 0usize);
    let mut d: Vec<(f64, f64)> = vec![];
    for (t, n) in m.tri.iter().zip(&m.nrm) {
        let [a, b, c] = t.map(|i| m.pos[i as usize]);
        let g = cross(sub(b, a), sub(c, a));
        let gl = norm(g);
        if gl <= 0.0 { continue; }
        let mut w = 0.0f64;
        for k in n {
            let nl = norm(k.map(|x| x as f64));
            if nl > 0.0 { let c = dot(g, k.map(|x| x as f64)) / (gl * nl); corners += 1; flipped += (c < 0.0) as usize; w = w.max(c.abs().clamp(0.0, 1.0).acos().to_degrees()); }
        }
        d.push((w, 0.5 * gl));
    }
    if d.is_empty() { return (0.0, 0.0, 0.0, 0.0); }
    d.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: f64 = d.iter().map(|x| x.1).sum();
    let mut acc = 0.0;
    let by_area = d.iter().find(|x| { acc += x.1; acc >= 0.99 * total }).map_or(d[d.len() - 1].0, |x| x.0);
    (d[d.len() - 1].0, d[((d.len() as f64 * 0.99).ceil() as usize).clamp(1, d.len()) - 1].0, by_area, flipped as f64 / corners.max(1) as f64)
}

pub fn mesh_volume(m: &Mesh) -> f64 { m.tri.iter().map(|t| dot(m.pos[t[0] as usize], cross(m.pos[t[1] as usize], m.pos[t[2] as usize]))).sum::<f64>() / 6.0 }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::make::{block, cylinder};
    #[test]
    fn the_default_density_is_what_hashes_and_files_are_made_at() {
        assert_eq!(Density::default(), Density { sag_rel: 1e-3, edge_ratio: 0.1 });
        assert_eq!(Opts::default().edge_ratio, Density::default().edge_ratio);
    }

    #[test]
    fn deviation_bins_and_quantiles() {
        use crate::refine::{dev_bin, dev_quantile, DEV_BINS};
        assert_eq!((dev_bin(0.0, 1.0), dev_bin(1e-9, 1.0), dev_bin(100.0, 1.0)), (0, 0, DEV_BINS - 1));
        // a deviation lies below the upper end of its bin, within a factor 2^(1/4)
        for r in [0.02, 0.1, 0.5, 0.99, 1.0, 2.5] {
            let mut h = [0u32; DEV_BINS];
            h[dev_bin(r, 1.0)] = 1;
            let q = dev_quantile(&h, 1.0);
            assert!(q >= r && q <= r * 2f64.powf(0.25) * 1.0001, "{r} -> {q}");
        }
    }

    #[test]
    fn normal_deviation_of_a_flat_mesh_is_zero() {
        let m = Mesh { pos: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], tri: vec![[0, 1, 2]], face: vec![0], nrm: vec![[[[0.0, 0.0, 1.0]; 3]; 1][0]], edges: vec![] };
        let (max, p99, area, flipped) = normal_deviation(&m);
        assert!(max < 1e-6 && p99 < 1e-6 && area < 1e-6 && flipped == 0.0);
    }

    #[test]
    fn primitives_tessellate_watertight_and_converge() {
        for (b, v) in [(block([0.0; 3], [1.0, 2.0, 3.0]), 48.0), (cylinder([0.0; 3], 0.5, 2.0, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), std::f64::consts::PI)] {
            let faces: Vec<Id<Face>> = b.faces.ids().collect();
            let (m, st) = tessellate(&b, &faces, &Opts { chord: 1e-4, ..Default::default() }, 2);
            assert_eq!(open_edges(&m), (0, 0));
            assert_eq!((st.empty, st.coarse), (0, 0));
            assert!(st.max_dev <= 1e-4, "{st:?}");
            // the deviation histogram counts every curved triangle once and puts 99 % of them within the chord
            assert!(st.dev_hist.iter().sum::<u32>() as usize <= m.tri.len());
            assert!(crate::refine::dev_quantile(&st.dev_hist, 0.99) <= 1.0, "{:?}", st.dev_hist);
            assert!((mesh_volume(&m) - v).abs() / v < 1e-3, "volume {}", mesh_volume(&m));
        }
    }

    /// a face no bigger than the chord, whose UV loop has collapsed (all points at a pole): triangulated in the plane of
    /// its boundary points, oriented along its loop; a bigger face is left to the UV triangulation
    #[test]
    fn a_face_smaller_than_the_chord_meshes_from_its_boundary_points() {
        let sq = |s: f64| vec![(Key::V(0), [0.0, 0.0, 5.0]), (Key::V(1), [s, 0.0, 5.0]), (Key::V(2), [s, s, 5.0]), (Key::V(3), [0.0, s, 5.0])];
        let (keys, pos, tri, n) = tiny_triangles(&[sq(1e-4)], 1e-3).unwrap();
        assert_eq!((keys.len(), tri.len()), (4, 2));
        assert!(n[2] > 0.999);
        for t in &tri {
            let g = cross(sub(pos[t[1]], pos[t[0]]), sub(pos[t[2]], pos[t[0]]));
            assert!(g[2] > 0.0);
        }
        // reversed loop: the normal turns with it
        let mut r = sq(1e-4);
        r.reverse();
        assert!(tiny_triangles(&[r], 1e-3).unwrap().3[2] < -0.999);
        assert!(tiny_triangles(&[sq(1e-2)], 1e-3).is_none());
    }
}
