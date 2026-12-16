//! Triangle mesh of a CGM model (`cgm::Model`).
//!
//! Each edge is sampled once, along its first coedge's p-curve, until the chord deviation is below
//! `sag`; every face using the edge reuses those 3D points (watertight by construction) and maps the
//! samples to its own p-curve by the coedge's parameter range. A face's loops become UV polygons
//! (outer loop counter-clockwise, holes clockwise: CGM stores each loop's senses up to one direction
//! for the whole loop), are triangulated (`tri`) and refined to `sag` by `refine` (the STEP mesher's: Delaunay
//! flips in the surface metric, longest-edge bisection, so facets stay tangent to the surface).
use kcore::dmath::Det;
use crate::cgm::*;
use brep::geom::*;
use brep::exact::orient2d;
use brep::mesh_attr::{classify, surface_normal, Corner, EdgeUse, MeshEdge};
use brep::trim::{area, P2};
use std::collections::HashMap;

pub struct Mesh {
    pub p: Vec<V>,
    pub tris: Vec<[u32; 3]>,
    /// per triangle: index into `faces`
    pub tri_face: Vec<u32>,
    /// per meshed face: (CGM id, face sense, shell sense, outer loop direction, outer loop UV area sign as chained)
    pub faces: Vec<(u32, i32, i32, i32, i32)>,
    /// faces that could not be triangulated, with the reason
    pub failed: Vec<(u32, String)>,
    /// per sampled B-rep edge: the edge index and its mesh points in order
    pub edge_pts: Vec<(usize, Vec<u32>)>,
    /// per sampled B-rep edge: how many coedges of the meshed faces use it
    pub edge_uses: HashMap<usize, u32>,
    /// faces whose refinement ran out of passes or triangles before meeting the chord (meshed, coarser than asked),
    /// with the largest deviation left
    pub coarse: Vec<(u32, f64)>,
    /// triangles by their largest measured deviation in units of `sag` (`brep::refine::dev_quantile`), and the largest deviation
    pub dev_hist: [u32; brep::refine::DEV_BINS],
    pub max_dev: f64,
    /// per triangle: the outward unit surface normals at its three corners (the face's surface at the corner's (u, v))
    pub nrm: Vec<Corner>,
    /// the B-rep edges as polylines (kind, faces: indices into `faces`; see `mesh_attr`)
    pub edges: Vec<MeshEdge>,
}

impl Mesh {
    /// the mesh in the form the STEP path produces (`tess::Mesh`), for the viewer's mesh file and detail levels
    pub fn into_tess(self) -> brep::tess::Mesh {
        brep::tess::Mesh { pos: self.p, tri: self.tris, face: self.tri_face, nrm: self.nrm, edges: self.edges }
    }
}

/// open mesh edges by cause: on a B-rep edge used by one meshed coedge (its other face is not in the mesh), on a
/// B-rep edge used by two or more (the tessellation does not join), or not on a B-rep edge (inside a face)
#[derive(Debug, Default)]
pub struct OpenCauses { pub lone: usize, pub joined: usize, pub inside: usize, pub lone_edges: Vec<usize>, pub joined_edges: Vec<usize>, pub inside_faces: Vec<u32>,
    /// B-rep edges carrying a mesh edge used by more than two triangles, and such mesh edges inside faces
    pub nonmanifold_edges: Vec<usize>, pub nonmanifold_inside: usize }

pub fn open_causes(m: &Mesh) -> OpenCauses {
    let mut uses: HashMap<(u32, u32), i32> = HashMap::new();
    let mut face_of: HashMap<(u32, u32), u32> = HashMap::new();
    for (ti, t) in m.tris.iter().enumerate() { for k in 0..3 { let (i, j) = (t[k], t[(k + 1) % 3]); *uses.entry((i.min(j), i.max(j))).or_default() += 1; face_of.insert((i.min(j), i.max(j)), m.faces[m.tri_face[ti] as usize].0); } }
    let mut on: HashMap<(u32, u32), usize> = HashMap::new();
    for (e, pts) in &m.edge_pts { for w in pts.windows(2) { on.insert((w[0].min(w[1]), w[0].max(w[1])), *e); } }
    let mut c = OpenCauses::default();
    let mut keys: Vec<_> = uses.iter().filter(|x| *x.1 == 1).map(|x| *x.0).collect();
    keys.sort_unstable();
    for k in keys {
        match on.get(&k) {
            None => { c.inside += 1; c.inside_faces.push(face_of[&k]); }
            Some(&e) if m.edge_uses.get(&e).copied().unwrap_or(0) < 2 => { c.lone += 1; c.lone_edges.push(e); }
            Some(&e) => { c.joined += 1; c.joined_edges.push(e); }
        }
    }
    for (k, _) in uses.iter().filter(|x| *x.1 > 2) { match on.get(k) { Some(&e) => c.nonmanifold_edges.push(e), None => c.nonmanifold_inside += 1 } }
    c.nonmanifold_edges.sort_unstable();
    c.nonmanifold_edges.dedup();
    c.lone_edges.sort_unstable();
    c.lone_edges.dedup();
    c.joined_edges.sort_unstable();
    c.joined_edges.dedup();
    c.inside_faces.sort_unstable();
    c.inside_faces.dedup();
    c
}

/// `q` within the domain `d` up to 1e-3 of its width
fn inside(q: P2, d: [f64; 4]) -> bool {
    let (mu, mv) = (1e-3 * (d[1] - d[0]), 1e-3 * (d[3] - d[2]));
    q[0] >= d[0] - mu && q[0] <= d[1] + mu && q[1] >= d[2] - mv && q[1] <= d[3] + mv
}

/// largest distance between the end points of the two coedges of an edge (each evaluated through its p-curve and
/// surface), per pair of (surface kind, p-curve kind) of the two coedges: (edges, largest gap)
pub fn edge_gaps(m: &Model) -> std::collections::BTreeMap<[(u32, u32); 2], (usize, f64)> {
    let mut by_edge: HashMap<usize, Vec<usize>> = HashMap::new();
    for f in &m.faces { for l in &f.loops { for c in l.clone() { by_edge.entry(m.coedges[c].edge).or_default().push(c); } } }
    let face_of: HashMap<usize, usize> = m.faces.iter().flat_map(|f| f.loops.iter().flat_map(|l| l.clone()).map(move |c| (c, f.surface))).collect();
    let mut out = std::collections::BTreeMap::new();
    for cs in by_edge.values().filter(|cs| cs.len() == 2) {
        let ends = |c: usize| { let ce = &m.coedges[c]; [m.point(ce, ce.t[0]), m.point(ce, ce.t[1])] };
        let (a, b) = (ends(cs[0]), ends(cs[1]));
        let d = |x: V, y: V| norm(sub(x, y));
        let gap = d(a[0], b[0]).max(d(a[1], b[1])).min(d(a[0], b[1]).max(d(a[1], b[0])));
        let kind = |c: usize| (m.surface_kinds[face_of[&c]], m.pcurve_kinds[m.coedges[c].pcurve]);
        let (x, y) = (kind(cs[0]), kind(cs[1]));
        let e: &mut (usize, f64) = out.entry([x.min(y), x.max(y)]).or_default();
        e.0 += 1;
        e.1 = e.1.max(gap);
    }
    out
}

/// closure and size measures of a mesh
#[derive(Debug, Default)]
pub struct Stats { pub tris: usize, pub area: f64, pub volume: f64, pub open_edges: usize, pub nonmanifold_edges: usize, pub bbox: [f64; 6] }

pub fn stats(m: &Mesh) -> Stats {
    let mut s = Stats { tris: m.tris.len(), bbox: [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN], ..Default::default() };
    let mut uses: HashMap<(u32, u32), i32> = HashMap::new();
    for t in &m.tris {
        let (a, b, c) = (m.p[t[0] as usize], m.p[t[1] as usize], m.p[t[2] as usize]);
        s.area += norm(cross(sub(b, a), sub(c, a))) / 2.0;
        s.volume += dot(a, cross(b, c)) / 6.0;
        for k in 0..3 {
            let (i, j) = (t[k], t[(k + 1) % 3]);
            *uses.entry((i.min(j), i.max(j))).or_default() += 1;
        }
    }
    for &q in &m.p { for k in 0..3 { s.bbox[k] = s.bbox[k].min(q[k]); s.bbox[k + 3] = s.bbox[k + 3].max(q[k]); } }
    s.open_edges = uses.values().filter(|&&n| n == 1).count();
    s.nonmanifold_edges = uses.values().filter(|&&n| n > 2).count();
    s
}

/// per meshed face, whether it must be flipped so that the mesh is consistently oriented with
/// positive volume (None when inconsistent within the face or the mesh has open/shared edges)
pub fn orientation_fix(m: &Mesh) -> Option<Vec<bool>> {
    let nf = m.faces.len();
    // face adjacency through directed edges: same direction in two faces = opposite orientation
    let mut dir: HashMap<(u32, u32), Vec<(u32, bool)>> = HashMap::new();
    for (t, f) in m.tris.iter().zip(&m.tri_face) {
        for k in 0..3 { let (a, b) = (t[k], t[(k + 1) % 3]); dir.entry((a.min(b), a.max(b))).or_default().push((*f, a < b)); }
    }
    let mut adj: Vec<Vec<(usize, bool)>> = vec![vec![]; nf]; // (other face, same relative orientation)
    for uses in dir.values() {
        if uses.len() != 2 { return None; }
        let ((f, d), (g, e)) = (uses[0], uses[1]);
        if f == g { if d == e { return None; } continue; }
        adj[f as usize].push((g as usize, d != e));
        adj[g as usize].push((f as usize, d != e));
    }
    let mut flip: Vec<Option<bool>> = vec![None; nf];
    for s in 0..nf {
        if flip[s].is_some() { continue; }
        flip[s] = Some(false);
        let mut stack = vec![s];
        let mut comp = vec![s];
        while let Some(f) = stack.pop() {
            for &(g, same) in &adj[f] {
                let want = if same { flip[f].unwrap() } else { !flip[f].unwrap() };
                match flip[g] { None => { flip[g] = Some(want); stack.push(g); comp.push(g); } Some(x) => if x != want { return None; } }
            }
        }
        // the component's volume sign decides its global flip
        let vol: f64 = m.tris.iter().zip(&m.tri_face).filter(|(_, f)| comp.contains(&(**f as usize))).map(|(t, f)| {
            let (a, b, c) = (m.p[t[0] as usize], m.p[t[1] as usize], m.p[t[2] as usize]);
            let v = dot(a, cross(b, c)) / 6.0;
            if flip[*f as usize].unwrap() { -v } else { v }
        }).sum();
        if vol < 0.0 { for &f in &comp { flip[f] = Some(!flip[f].unwrap()); } }
    }
    Some(flip.into_iter().map(|x| x.unwrap()).collect())
}

/// per vertex, the point most of the given coedges' ends at it lie at (within `tol`, the first such point on a tie);
/// no entry for a vertex where no two ends agree. A coedge's range starts at its edge's first vertex.
pub fn vertex_points(m: &Model, coedges: &[usize], tol: f64) -> HashMap<usize, V> {
    // each end carries its edge's stored tolerance: two ends agree within `tol`, or the sum of their edges' tolerances
    let mut ends: HashMap<usize, Vec<(V, f64)>> = HashMap::new();
    for &c in coedges {
        let ce = &m.coedges[c];
        for k in 0..2 { let p = m.point(ce, ce.t[k]); if p.iter().all(|x| x.is_finite()) { ends.entry(m.edges[ce.edge][k]).or_default().push((p, m.edge_tol(ce.edge))); } }
    }
    ends.into_iter().filter_map(|(v, ps)| {
        let (n, p) = ps.iter().map(|&(p, tp)| (ps.iter().filter(|&&(q, tq)| norm(sub(p, q)) <= tol.max(tp + tq)).count(), p)).fold((0, [0.0; 3]), |b, x| if x.0 > b.0 { x } else { b });
        (n >= 2).then_some((v, p))
    }).collect()
}

/// edge samples: parameters as fractions of the first coedge's range, and mesh point indices
struct EdgeSamples { f: Vec<f64>, idx: Vec<u32> }

/// Bit mask of `Body::flags`: the bodies listed in the first three lists of the part's CATSeeBodyCont. Corpus check against CATIA's stored
/// tessellation (494 CATParts with both): the displayed bodies are in list 0 (5-list form, with the reference planes), list 1 (3-list
/// form: solids) or list 2 (3-list form: the sheets, the reference planes among them); lists 3 and 4 add bodies the file does not
/// draw. A body only named by the stream header's roots (flag bit 0) is a history version, shown or not as the lists say.
pub const SHOWN_LISTS: u32 = 0b1110;

/// the shells of the bodies listed as shown (solids, and sheets when `sheets`), or every solid when the part lists none; `displayed_shells`
/// is what CATIA draws
pub fn shown_shells(m: &Model, sheets: bool) -> Vec<usize> {
    let listed: Vec<&Body> = m.bodies.iter().filter(|b| b.flags & SHOWN_LISTS != 0).collect();
    let mut out: Vec<usize> = if listed.is_empty() { (0..m.shells.len()).filter(|&i| m.shells[i].solid).collect() } else { listed.iter().flat_map(|b| b.shells.iter().copied()).filter(|&i| m.shells[i].solid || sheets).collect() };
    out.sort();
    out.dedup();
    out
}

/// A sheet CATIA keeps as a reference plane (an origin plane, a plane of an axis system): faces that are all planes, cut at a size no
/// part has (the corpus: 1e6 in an axis system's three planes, 2e6 and 2e7 in the origin planes; the largest real plane sheet is 2.4e5).
/// CATIA lists them with the shown bodies (list 0 of the 5-list form) but draws them as symbols, never as geometry.
pub fn is_reference_plane(m: &Model, shell: usize) -> bool {
    const PLANE: u32 = 1;
    const SIZE: f64 = 1e6;
    let sh = &m.shells[shell];
    if sh.solid || sh.faces.is_empty() || sh.faces.iter().any(|&(f, _)| m.surface_kinds[m.faces[f].surface] != PLANE) { return false; }
    let b = edge_bbox(m, &[shell]);
    let mut e = [b[3] - b[0], b[4] - b[1], b[5] - b[2]];
    e.sort_by(|a, b| a.total_cmp(b));
    e[1] >= SIZE
}

/// The shells CATIA displays for a part (CATSeeBodyCont, T6.4): the solids and the sheets of the shown bodies, without the reference
/// planes (a part may list nothing but reference planes: nothing is shown). A part that lists no body shows its solids, else every shell
/// it has but the reference planes (surfaces only).
pub fn displayed_shells(m: &Model) -> Vec<usize> {
    let keep = |v: Vec<usize>| -> Vec<usize> { v.into_iter().filter(|&i| !is_reference_plane(m, i)).collect() };
    if m.bodies.iter().any(|b| b.flags & SHOWN_LISTS != 0) { return keep(shown_shells(m, true)); }
    let solids = shown_shells(m, false);
    if !solids.is_empty() { return solids; }
    keep((0..m.shells.len()).collect())
}

/// bounding box of the shells' edges (each coedge's ends and middle): the part's size, for a tolerance relative to
/// it, without meshing
pub fn edge_bbox(m: &Model, shells: &[usize]) -> [f64; 6] {
    let mut b = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
    for &sh in shells {
        for &(f, _) in &m.shells[sh].faces {
            for c in m.faces[f].loops.iter().flat_map(|l| l.clone()) {
                let ce = &m.coedges[c];
                if m.bad_pcurve[ce.pcurve].is_some() || m.bad_surface[m.faces[f].surface].is_some() { continue; }
                for t in [ce.t[0], 0.5 * (ce.t[0] + ce.t[1]), ce.t[1]] {
                    let p = m.point(ce, t);
                    if p.iter().all(|x| x.is_finite()) { for k in 0..3 { b[k] = b[k].min(p[k]); b[k + 3] = b[k + 3].max(p[k]); } }
                }
            }
        }
    }
    b
}

/// meshes the faces of the given shells on `workers` threads (the result does not depend on their number)
pub fn tessellate(m: &Model, sag: f64, shells: &[usize], workers: usize) -> Mesh { tessellate_with(m, sag, 1.0, shells, workers) }

/// `tessellate` with the edges' chordal tolerance `edge_ratio * sag` (1.0: edges and faces alike, what `tessellate` does; the STEP mesher's
/// default is 0.1, see `brep::tess::Opts::edge_ratio`)
pub fn tessellate_with(m: &Model, sag: f64, edge_ratio: f64, shells: &[usize], workers: usize) -> Mesh {
    let timing = brep::debug("time");
    let t_all = brep::clock::Instant::now();
    let mut out = Mesh { p: vec![], tris: vec![], tri_face: vec![], faces: vec![], failed: vec![], edge_pts: vec![], edge_uses: HashMap::new(), coarse: vec![], dev_hist: Default::default(), max_dev: 0.0, nrm: vec![], edges: vec![] };
    let mut vtx: Vec<Option<u32>> = vec![None; m.vertices];
    let mut edges: HashMap<usize, EdgeSamples> = HashMap::new();
    // faces of the shells, each once
    let mut seen = vec![false; m.faces.len()];
    let faces: Vec<(usize, i32)> = shells.iter().flat_map(|&i| m.shells[i].faces.iter().copied()).filter(|&(f, _)| !std::mem::replace(&mut seen[f], true)).collect();
    let coedges: Vec<usize> = faces.iter().flat_map(|&(f, _)| m.faces[f].loops.iter().flat_map(|l| l.clone())).collect();
    // each edge is sampled along its first coedge whose p-curve stays in its surface's domain (ends and middle)
    let surf_of: HashMap<usize, usize> = faces.iter().flat_map(|&(f, _)| m.faces[f].loops.iter().flat_map(|l| l.clone()).map(move |c| (c, m.faces[f].surface))).collect();
    let in_dom = |c: usize| {
        let ce = &m.coedges[c];
        if m.bad_pcurve[ce.pcurve].is_some() || m.bad_surface[surf_of[&c]].is_some() { return false; }
        let d = m.surfaces[surf_of[&c]].dom();
        let pc = &m.pcurves[ce.pcurve].1;
        [ce.t[0], (ce.t[0] + ce.t[1]) / 2.0, ce.t[1]].iter().all(|&t| inside(pc.uv(t), d))
    };
    // a vertex lies where most coedge ends meeting there agree; an edge is sampled along a coedge that is in its
    // surface's domain and whose ends are at its vertices' points, so one coedge with bad data fails its own face
    // and does not move the vertex (and the neighbouring faces) with it
    let agree = 0.1 * sag;
    let usable: Vec<usize> = coedges.iter().copied().filter(|&c| m.bad_pcurve[m.coedges[c].pcurve].is_none() && m.bad_surface[surf_of[&c]].is_none()).collect();
    let at = vertex_points(m, &usable, agree);
    let rank = |c: usize| {
        let ce = &m.coedges[c];
        let ends = m.edges[ce.edge];
        let near = |k: usize| at.get(&ends[k]).map_or(true, |q| norm(sub(m.point(ce, ce.t[k]), *q)) <= agree);
        (in_dom(c), near(0) && near(1))
    };
    let mut along: HashMap<usize, usize> = HashMap::new();
    for &c in &coedges {
        let e = m.coedges[c].edge;
        match along.get(&e) { Some(&k) if rank(k) >= rank(c) => {} _ => { along.insert(e, c); } }
    }
    // edge samples as fractions of the sampling coedge's range; refined where a face's UV rings cross
    let mut fr: HashMap<usize, Vec<f64>> = HashMap::new();
    for &c in &coedges {
        *out.edge_uses.entry(m.coedges[c].edge).or_default() += 1;
        let ce = &m.coedges[along[&m.coedges[c].edge]];
        fr.entry(ce.edge).or_insert_with(|| sample(|t| m.point(ce, t), ce.t[0], ce.t[1], sag * edge_ratio));
    }
    let cap: HashMap<usize, usize> = fr.iter().map(|(&e, f)| (e, 4 * f.len() + 64)).collect();
    let valid = |fi: usize| { let f = &m.faces[fi]; m.bad_surface[f.surface].is_none() && f.loops.iter().flat_map(|l| l.clone()).all(|c| m.bad_pcurve[m.coedges[c].pcurve].is_none()) };
    // a face keeps refining only while its crossings decrease (crossings of the curves themselves, i.e. bad loops,
    // do not go away); a face found clean is looked at again when a later round splits one of its edges, because new
    // sample points move the chords of its rings (a thin face's two sides can cross only then)
    let mut users: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(f, _) in &faces { for c in m.faces[f].loops.iter().flat_map(|l| l.clone()) { users.entry(m.coedges[c].edge).or_default().push(f); } }
    let mut last: HashMap<usize, usize> = HashMap::new();
    let mut gave_up: std::collections::HashSet<usize> = Default::default();
    // per face: the fewest crossings seen and the rounds since
    let mut best: HashMap<usize, (usize, u32)> = HashMap::new();
    /// rounds without a new fewest crossings after which a face stops asking for samples
    const PATIENCE: u32 = 3;
    for _round in 0..10 {
        let mut split: HashMap<usize, Vec<usize>> = HashMap::new();
        let todo: Vec<usize> = faces.iter().map(|f| f.0).filter(|&fi| valid(fi) && last.get(&fi) != Some(&0)).collect();
        let found = brep::par::map(todo.len(), workers, |i| face_rings(m, todo[i], &fr, &along).ok().map(|r| crossing_segments(&r.0)));
        for (&fi, x) in todo.iter().zip(found) {
            let Some(x) = x else { continue };
            last.insert(fi, x.len());
            if x.is_empty() { best.remove(&fi); continue; }
            // the count can rise while the chords of a thin face's two sides are still resolving (more intervals
            // cross); crossings that never fall are those of the curves themselves
            let b = best.entry(fi).or_insert((usize::MAX, 0));
            if x.len() < b.0 { *b = (x.len(), 0); } else { b.1 += 1; }
            if b.1 >= PATIENCE { gave_up.insert(fi); last.insert(fi, 0); continue; }
            for (e, k) in x { split.entry(e).or_default().push(k); }
        }
        if split.is_empty() { break; }
        let mut grew = false;
        let mut es: Vec<usize> = split.keys().copied().collect();
        es.sort_unstable();
        for e in es {
            let mut ks = split.remove(&e).unwrap();
            ks.sort_unstable();
            ks.dedup();
            let f = fr.get_mut(&e).unwrap();
            // loops that really cross (bad input) cannot be cured by sampling: at most 4x the initial samples + 64
            if f.len() + ks.len() > cap[&e] { continue; }
            grew = true;
            for &k in ks.iter().rev() { let x = 0.5 * (f[k] + f[k + 1]); f.insert(k + 1, x); }
            for &fi in &users[&e] { if !gave_up.contains(&fi) && last.get(&fi) == Some(&0) { last.remove(&fi); } }
        }
        if !grew { break; }
    }
    // mesh points: one per sample, shared by every face using the edge; vertices shared across edges
    let mut keys: Vec<usize> = fr.keys().copied().collect();
    keys.sort_unstable();
    for e in keys {
        let f = fr.remove(&e).unwrap();
        let ce = &m.coedges[along[&e]];
        let ends = m.edges[e];
        let mut idx = Vec::with_capacity(f.len());
        for (k, &x) in f.iter().enumerate() {
            let at_end = if k == 0 { Some(ends[0]) } else if k + 1 == f.len() { Some(ends[1]) } else { None };
            let new = |out: &mut Mesh, v: Option<usize>| { out.p.push(v.and_then(|v| at.get(&v).copied()).unwrap_or_else(|| m.point(ce, ce.t[0] + x * (ce.t[1] - ce.t[0])))); (out.p.len() - 1) as u32 };
            idx.push(match at_end {
                Some(v) => *vtx[v].get_or_insert_with(|| new(&mut out, Some(v))),
                None => new(&mut out, None),
            });
        }
        out.edge_pts.push((e, idx.clone()));
        edges.insert(e, EdgeSamples { f, idx });
    }
    let fr: HashMap<usize, Vec<f64>> = edges.iter().map(|(&e, es)| (e, es.f.clone())).collect();
    // B-rep edges each edge-sample mesh point lies on (a vertex: every edge meeting there)
    let mut on_edge: HashMap<u32, Vec<usize>> = HashMap::new();
    for (e, idx) in &out.edge_pts { for &i in idx { on_edge.entry(i).or_default().push(*e); } }
    let ropts = brep::refine::Opts { chord: sag, max_tris: 200_000, flat: false };
    let t_edges = t_all.elapsed();
    // faces are independent once the edge points are fixed: meshed in parallel, merged in face order
    let cx = FaceCtx { m, sag, fr: &fr, along: &along, edges: &edges, p: &out.p, on_edge: &on_edge, ropts };
    let faces_out = brep::par::map(faces.len(), workers, |i| mesh_face(&cx, faces[i].0, faces[i].1));
    let (mut t_rings, mut t_tri, mut t_ref) = (0.0, 0.0, 0.0);
    let mut uses: Vec<(usize, u32, Vec<V>)> = vec![];
    // crossing points of faces' loops: (face, mesh point, the two edge segments through it)
    let mut crossed: Vec<(u32, u32, [(u32, u32); 2])> = vec![];
    let mut slow: Vec<(f64, u32, usize)> = vec![];
    for fo in faces_out {
        t_rings += fo.t[0];
        t_tri += fo.t[1];
        t_ref += fo.t[2];
        out.failed.extend(fo.failed.into_iter().map(|w| (fo.id, w)));
        if let Some(dev) = fo.coarse { out.coarse.push((fo.id, dev)); }
        out.max_dev = out.max_dev.max(fo.dev);
        for (a, b) in out.dev_hist.iter_mut().zip(fo.hist) { *a += b; }
        let Some(fm) = fo.mesh else { continue };
        let (rec, index, new, tri, flip) = (fm.rec, fm.index, fm.new, fm.tri, fm.flip);
        if timing { slow.push((fo.t.iter().sum(), fo.id, tri.len())); }
        let base = out.p.len() as u32;
        out.p.extend(new);
        if brep::debug("cross") { for (j, segs) in &fm.tj { eprintln!("cross: face {} pt {} segs {:?} at {:?} edges {:?}", fo.id, j, segs, out.p.get((base + *j as u32) as usize), segs.map(|(a, b)| (on_edge.get(&a).cloned().unwrap_or_default(), on_edge.get(&b).cloned().unwrap_or_default()))); } }
        crossed.extend(fm.touch.iter().map(|&(pt, seg)| (out.faces.len() as u32, pt, [seg, seg])));
        crossed.extend(fm.tj.iter().map(|&(j, segs)| ((out.faces.len()) as u32, base + j as u32, segs)));
        let n0 = index.len();
        let at = |i: usize| if i < n0 { index[i] } else { base + (i - n0) as u32 };
        out.faces.push(rec);
        let face_ix = (out.faces.len() - 1) as u32;
        uses.extend(fm.uses.into_iter().map(|(edge, nrm)| (edge, face_ix, nrm)));
        for t in tri {
            let (a, b, c) = (at(t[0]), at(t[1]), at(t[2]));
            // a triangle on a pole segment has the pole twice: no area, no part of the surface
            if a == b || b == c || c == a { continue; }
            out.tris.push(if flip { [a, c, b] } else { [a, b, c] });
            let n = |k: usize| fm.nrm[k].map(|x| x as f32);
            out.nrm.push(if flip { [n(t[0]), n(t[2]), n(t[1])] } else { [n(t[0]), n(t[1]), n(t[2])] });
            out.tri_face.push((out.faces.len() - 1) as u32);
        }
        // the folds (lobes of negative winding) are clockwise in UV: emitted the same way, they face the other way
        for t in fm.folds {
            let (a, b, c) = (at(t[0]), at(t[1]), at(t[2]));
            if a == b || b == c || c == a { continue; }
            out.tris.push(if flip { [a, c, b] } else { [a, b, c] });
            let n = |k: usize| fm.nrm[k].map(|x| x as f32);
            out.nrm.push(if flip { [n(t[0]), n(t[2]), n(t[1])] } else { [n(t[0]), n(t[1]), n(t[2])] });
            out.tri_face.push((out.faces.len() - 1) as u32);
        }
    }
    if !crossed.is_empty() { split_at_crossings(&mut out, &crossed); }
    // the B-rep edges: each use of an edge has the edge's points and its face's normals there
    let epts: HashMap<usize, Vec<V>> = out.edge_pts.iter().map(|(e, idx)| (*e, idx.iter().map(|&i| out.p[i as usize]).collect())).collect();
    if brep::debug("edges") {
        // the fate of every B-rep edge of the shells: used by a meshed coedge or not, written or dropped (and why)
        let used: std::collections::HashSet<usize> = uses.iter().map(|u| u.0).collect();
        let mut per: HashMap<usize, Vec<u32>> = HashMap::new();
        for u in &uses { per.entry(u.0).or_default().push(u.1); }
        let degenerate = per.keys().filter(|e| epts[e].windows(2).all(|w| norm(sub(w[1], w[0])) == 0.0)).count();
        let seams = per.iter().filter(|(e, f)| !epts[e].windows(2).all(|w| norm(sub(w[1], w[0])) == 0.0) && f.len() >= 2 && f.iter().all(|&x| x == f[0])).count();
        let unused = out.edge_uses.keys().filter(|e| !used.contains(e)).count();
        eprintln!("edges: {} B-rep edges of the shells' coedges, {} with a meshed use, {} without (unused), {} degenerate, {} seams, {} written", out.edge_uses.len(), used.len(), unused, degenerate, seams, per.len() - degenerate - seams);
    }
    out.edges = classify(uses.into_iter().map(|(e, face, nrm)| EdgeUse { edge: e as u32, face, pts: epts[&e].clone(), nrm }).collect());
    if timing {
        slow.sort_by(|x, y| y.0.total_cmp(&x.0));
        eprintln!("time: edges {:.1} ms, rings {:.1} ms, triangulation {:.1} ms, refinement {:.1} ms, total {:.1} ms; slowest faces (ms, id, triangles): {:?}",
            t_edges.as_secs_f64() * 1e3, t_rings * 1e3, t_tri * 1e3, t_ref * 1e3, t_all.elapsed().as_secs_f64() * 1e3,
            slow.iter().take(5).map(|x| (format!("{:.1}", x.0 * 1e3), x.1, x.2)).collect::<Vec<_>>());
    }
    out
}



/// Where a face's loops cross (a tip that pokes out through the boundary it nearly touches), the face's boundary runs
/// through the crossing points, which lie on two edge-sample segments the neighbouring faces use whole. Those faces' triangles
/// on the segments are split at the points (a fan from the opposite corner), so the meshes meet there; `crossed` lists
/// per crossing point its face (the face index it was made for), its mesh point and the two segments.
fn split_at_crossings(out: &mut Mesh, crossed: &[(u32, u32, [(u32, u32); 2])]) {
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    // per edge-sample segment: its end points and every crossing point on it (from any face), in order along it. Two
    // faces can cross the same segment at different points, and a face that uses only a piece of the segment (its own
    // crossing cut the rest away) meets the other's point on that piece, so a triangle edge is split by every chain
    // point strictly between its ends.
    let mut on: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for &(_, pt, segs) in crossed { for (a, b) in segs { if a != b { on.entry(key(a, b)).or_default().push(pt); } } }
    let mut pos: HashMap<u32, Vec<((u32, u32), usize)>> = HashMap::new();
    let mut chains: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for (k, mut pts) in on {
        let (pa, pb) = (out.p[k.0 as usize], out.p[k.1 as usize]);
        let ab = sub(pb, pa);
        let along = |x: u32| dot(sub(out.p[x as usize], pa), ab) / dot(ab, ab).max(1e-300);
        pts.sort_by(|&x, &y| along(x).total_cmp(&along(y)).then(x.cmp(&y)));
        pts.dedup();
        let chain: Vec<u32> = std::iter::once(k.0).chain(pts.into_iter().filter(|&x| x != k.0 && x != k.1)).chain(std::iter::once(k.1)).collect();
        for (i, &x) in chain.iter().enumerate() { pos.entry(x).or_default().push((k, i)); }
        chains.insert(k, chain);
    }
    // The chains of two segments can order the same points differently (crossing points of faces that fold over one another), and a
    // triangle split along one chain is then split back along the other, forever (millions of triangles). A piece of a split is one
    // level deeper than the triangle; none is split past `MAX_DEPTH` (a real chain splits a triangle's edge once, the pieces' new edges
    // seldom again).
    const MAX_DEPTH: u8 = 4;
    let mut depth: Vec<u8> = vec![0; out.tris.len()];
    let mut i = 0;
    while i < out.tris.len() {
        if depth[i] >= MAX_DEPTH { i += 1; continue; }
        let t = out.tris[i];
        let hit = (0..3).find_map(|k| {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            let (pu, pv) = (pos.get(&u)?, pos.get(&v)?);
            pu.iter().find_map(|&(s, a)| pv.iter().find(|&&(s2, b)| s2 == s && a.abs_diff(b) >= 2).map(|&(_, b)| {
                let c = &chains[&s];
                let mid: Vec<u32> = if a < b { c[a + 1..b].to_vec() } else { c[b + 1..a].iter().rev().copied().collect() };
                (k, mid)
            }))
        });
        let Some((k, pts)) = hit else { i += 1; continue };
        let owner = out.tri_face[i];
        let (a, b, apex) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        let (pa, pb) = (out.p[a as usize], out.p[b as usize]);
        let ab = sub(pb, pa);
        let along = |x: u32| dot(sub(out.p[x as usize], pa), ab) / dot(ab, ab).max(1e-300);
        let n = out.nrm[i];
        let (na, nb, nc) = (n[k], n[(k + 1) % 3], n[(k + 2) % 3]);
        let mix = |u: f32| { let v = [0, 1, 2].map(|c| na[c] * (1.0 - u) + nb[c] * u); let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-30); [v[0] / l, v[1] / l, v[2] / l] };
        let chain: Vec<(u32, [f32; 3])> = std::iter::once((a, na)).chain(pts.iter().map(|&x| (x, mix(along(x).clamp(0.0, 1.0) as f32)))).chain(std::iter::once((b, nb))).collect();
        let mut pieces = chain.windows(2).map(|w| ([w[0].0, w[1].0, apex], [w[0].1, w[1].1, nc]));
        let first = pieces.next().unwrap();
        out.tris[i] = first.0;
        out.nrm[i] = first.1;
        depth[i] += 1;
        for (tr, nr) in pieces { out.tris.push(tr); out.nrm.push(nr); out.tri_face.push(owner); depth.push(depth[i]); }
    }
}

/// what `mesh_face` reads: the model, the edge samples and their mesh points
struct FaceCtx<'a> {
    m: &'a Model,
    sag: f64,
    fr: &'a HashMap<usize, Vec<f64>>,
    along: &'a HashMap<usize, usize>,
    edges: &'a HashMap<usize, EdgeSamples>,
    /// mesh points of the edge samples
    p: &'a [V],
    on_edge: &'a HashMap<u32, Vec<usize>>,
    ropts: brep::refine::Opts,
}

/// one face's mesh: failure reasons, the deviation left when refinement ran out, seconds per phase (rings,
/// triangulation, refinement), and the mesh itself: the face record, global indices of the local points that are
/// edge points, the new interior points (local indices after those), triangles and whether to reverse them
struct FaceOut {
    id: u32,
    failed: Vec<String>,
    coarse: Option<f64>,
    dev: f64,
    hist: [u32; brep::refine::DEV_BINS],
    t: [f64; 3],
    mesh: Option<FaceMeshOut>,
}

/// a meshed face: its record, global indices of the local points that are edge points, the new interior points (local
/// indices after those), triangles, whether to reverse them, the outward normal of every local point, and per use of
/// an edge its normals along the edge's samples
struct FaceMeshOut { rec: (u32, i32, i32, i32, i32), index: Vec<u32>, new: Vec<V>, tri: Vec<[usize; 3]>, flip: bool, nrm: Vec<V>, uses: Vec<(usize, Vec<V>)>, tj: Vec<(usize, [(u32, u32); 2])>, folds: Vec<[usize; 3]>, touch: Vec<(u32, (u32, u32))> }

/// A coedge of no length (a collapsed edge) is a point of the loop. One whose neighbours do not both reach that point
/// is an edge that lost its range (both ends of its p-curve at one parameter): the loop is open in 3D. Its edge.
fn empty_range_edge(m: &Model, face: &Face, sag: f64) -> Option<usize> {
    for l in face.loops.iter().filter(|l| l.len() >= 3) {
        let cs: Vec<usize> = l.clone().collect();
        let ends = |c: usize| { let ce = &m.coedges[c]; [m.point(ce, ce.t[0]), m.point(ce, ce.t[1])] };
        for (i, &c) in cs.iter().enumerate() {
            let z = ends(c);
            if norm(sub(z[0], z[1])) > 1e-9 * sag { continue; }
            let reach = |n: usize| ends(n).iter().any(|&q| norm(sub(q, z[0])) <= sag);
            if !(reach(cs[(i + cs.len() - 1) % cs.len()]) && reach(cs[(i + 1) % cs.len()])) { return Some(m.coedges[c].edge); }
        }
    }
    None
}

/// a face that fails and has such an edge fails for that reason first
fn mesh_face(cx: &FaceCtx, fi: usize, shell_sense: i32) -> FaceOut {
    let mut fo = mesh_face_inner(cx, fi, shell_sense);
    if !fo.failed.is_empty() {
        if let Some(e) = empty_range_edge(cx.m, &cx.m.faces[fi], cx.sag) { fo.failed = vec![format!("edge {e} has an empty p-curve range but its neighbours do not meet at its point ({})", fo.failed.join("; "))]; }
    }
    fo
}

fn mesh_face_inner(cx: &FaceCtx, fi: usize, shell_sense: i32) -> FaceOut {
    let (m, sag) = (cx.m, cx.sag);
    let face = &m.faces[fi];
    let mut fo = FaceOut { id: face.id, failed: vec![], coarse: None, dev: 0.0, hist: Default::default(), t: [0.0; 3], mesh: None };
    let fail = |mut fo: FaceOut, why: String| { fo.failed.push(why); fo };
    if let Some(why) = &m.bad_surface[face.surface] { return fail(fo, format!("surface kind {}: {why}", m.surface_kinds[face.surface])); }
    if let Some(c) = face.loops.iter().flat_map(|l| l.clone()).find(|&c| m.bad_pcurve[m.coedges[c].pcurve].is_some()) {
        let pc = m.coedges[c].pcurve;
        return fail(fo, format!("p-curve kind {}: {}", m.pcurve_kinds[pc], m.bad_pcurve[pc].as_ref().unwrap()));
    }
    // a loop of two coedges that run along one another (a circle made of two half-circle edges that both trace the
    // same half) encloses nothing: no triangulation of it covers a face
    for l in face.loops.iter().filter(|l| l.len() == 2) {
        // each one's middle lies on the other's curve (a collapsed coedge lies on the other, not the other on it)
        let along = |a: &Coedge, b: &Coedge| {
            let mid = m.point(a, 0.5 * (a.t[0] + a.t[1]));
            let poly: Vec<V> = (0..=64).map(|k| m.point(b, b.t[0] + (b.t[1] - b.t[0]) * k as f64 / 64.0)).collect();
            poly.windows(2).map(|w| { let e = sub(w[1], w[0]); let q = dot(e, e); let t = if q > 0.0 { (dot(sub(mid, w[0]), e) / q).clamp(0.0, 1.0) } else { 0.0 }; norm(sub(mid, addv(w[0], mulv(e, t)))) }).fold(f64::MAX, f64::min) <= 1e-6 * sag
        };
        let (a, b) = (&m.coedges[l.start], &m.coedges[l.start + 1]);
        if along(a, b) && along(b, a) { return fail(fo, "a loop of two coedges runs along itself: the face encloses no area".into()); }
    }
    let s = m.surfaces[face.surface].as_ref();
    // UV rings with their mesh point indices and the edge whose coedge gave each point
    let t0 = brep::clock::Instant::now();
    let (mut rings, dirs, edge_uv) = match face_rings(m, fi, cx.fr, cx.along) {
        Ok((_, _, winds)) if !winds_balance(&winds) => return fail(fo, format!("the loops wind around the surface (net {:?} periods per loop, in no way that cancels): the face would be unbounded", winds)),
        Ok((r, edge_uv, _)) => {
            let dirs: Vec<i32> = r.iter().map(|x| x.2).collect();
            (r.into_iter().filter(|x| x.0.len() >= 3).map(|(uv, refs, _)| (uv, refs.iter().map(|&(e, k, _)| cx.edges[&e].idx[k]).collect::<Vec<u32>>(), refs.iter().map(|r| r.0).collect::<Vec<usize>>())).collect::<Vec<_>>(), dirs, edge_uv)
        }
        Err(why) => return fail(fo, why),
    };
    // boundary within the surface's parameter domain (surfaces with finite data: knots, profile ranges), with
    // a margin of 1e-3 of its width
    let d = s.dom();
    if let Some(q) = rings.iter().flat_map(|r| &r.0).find(|&&q| !inside(q, d)) {
        return fail(fo, format!("boundary point ({:.6}, {:.6}) outside the surface domain {d:?}", q[0], q[1]));
    }
    if rings.is_empty() { return fail(fo, "no loop with 3 points".into()); }
    // the face's own p-curves must put its boundary on the shared edge points (within the chord tolerance)
    // (a coedge may lie off the shared points up to its edge's stored tolerance: tolerant CATIA geometry). At a vertex
    // the shared point is where other edges' coedges end, each within its own edge's tolerance (CGM stores no vertex
    // tolerance: a vertex is a macro point of points on its edges' curves), so a coedge end lies within its edge's
    // tolerance plus the largest of the other edges meeting there, the bound `vertex_points` uses for two ends
    let allowed = |i: u32, e: usize| {
        let other = cx.on_edge.get(&i).map_or(0.0, |es| es.iter().filter(|&&f| f != e).map(|&f| m.edge_tol(f)).fold(0.0, f64::max));
        (m.edge_tol(e) + other).max(sag)
    };
    let (off, excess) = rings.iter().flat_map(|r| r.0.iter().zip(&r.1).zip(&r.2)).map(|((q, &i), &e)| { let d = norm(sub(s.ev(q[0], q[1]).p, cx.p[i as usize])); (d, d / allowed(i, e)) }).fold((0.0, 0.0), |a: (f64, f64), x| (a.0.max(x.0), a.1.max(x.1)));
    if off > sag && std::env::var("BREP_FACE").ok().and_then(|x| x.parse::<u32>().ok()) == Some(face.id) {
        for (ri, r) in rings.iter().enumerate() { for (k, q) in r.0.iter().enumerate() { let a = s.ev(q[0], q[1]).p; let b = cx.p[r.1[k] as usize]; eprintln!("off ring {ri} {k} idx {} uv {:?} surface {:?} mesh {:?} d {:.3e}", r.1[k], q, a, b, norm(sub(a, b))); } }
    }
    if excess > 1.0 { return fail(fo, format!("boundary {off:.3e} off the shared edge points (p-curves disagree with the neighbouring faces)")); }
    // The mesh points of the boundary are the shared edge points, which the face's own p-curves reach only within the
    // tolerance. Triangles thinner than that offset would turn over in 3D, so the boundary's UV is moved to where the
    // shared points lie on this surface (Gauss-Newton from the p-curve's UV).
    if off > 1e-3 * sag {
        for r in rings.iter_mut() { for (q, &i) in r.0.iter_mut().zip(&r.1) { let n = project_uv(s, *q, cx.p[i as usize]); if inside(n, d) { *q = n; } } }
    }
    // outer loop: largest area, counter-clockwise; the others clockwise
    let outer =(0..rings.len()).max_by(|&a, &b| area(&rings[a].0).abs().total_cmp(&area(&rings[b].0).abs())).unwrap();
    let chained = if area(&rings[outer].0) > 0.0 { 1 } else { -1 };
    for (i, r) in rings.iter_mut().enumerate() {
        let a = area(&r.0);
        if (i == outer) != (a > 0.0) { r.0.reverse(); r.1.reverse(); r.2.reverse(); }
    }
    // outer ring first, then the holes
    rings.swap(0, outer);
    let uv_rings: Vec<Vec<P2>> = rings.iter().map(|r| r.0.clone()).collect();
    fo.t[0] = t0.elapsed().as_secs_f64();
    let t0 = brep::clock::Instant::now();
    let region = brep::tri::triangulate_region(&uv_rings);
    fo.t[1] = t0.elapsed().as_secs_f64();
    // Where the face's own loops cross themselves the region is the part of positive winding and has points that are no
    // edge points (the crossings): those are put after the edge points, as the points refinement adds
    // (a point met twice, where cycles of the resolved outline touch, or in a fold: one point)
    let canon: Vec<usize> = { let mut first: HashMap<(usize, usize), usize> = HashMap::new(); (0..region.pts.len()).map(|i| *first.entry(region.src[i]).or_insert(i)).collect() };
    let uniq: Vec<usize> = (0..region.pts.len()).filter(|&i| canon[i] == i).collect();
    let shared: Vec<usize> = uniq.iter().copied().filter(|&i| region.src[i].0 != usize::MAX).collect();
    let private: Vec<usize> = uniq.iter().copied().filter(|&i| region.src[i].0 == usize::MAX).collect();
    let mut place = vec![0usize; region.pts.len()];
    for (n, &i) in shared.iter().chain(&private).enumerate() { place[i] = n; }
    for i in 0..region.pts.len() { place[i] = place[canon[i]]; }
    let mut pts = vec![[0.0; 2]; shared.len() + private.len()];
    for &i in shared.iter().chain(&private) { pts[place[i]] = region.pts[i]; }
    let tris: Vec<[usize; 3]> = region.tris.iter().map(|t| [place[t[0]], place[t[1]], place[t[2]]]).collect();
    let folds: Vec<[usize; 3]> = region.folds.iter().map(|t| [place[t[0]], place[t[1]], place[t[2]]]).collect();
    let index: Vec<u32> = shared.iter().map(|&i| { let (r, k) = region.src[i]; rings[r].1[k] }).collect();
    // where the loops crossed: each crossing point (the first new points) with the two edge-sample segments that cross there
    let touch: Vec<(u32, (u32, u32))> = region.touches.iter().map(|&((pr, pk), (sr, sk))| (rings[pr].1[pk], (rings[sr].1[sk], rings[sr].1[(sk + 1) % rings[sr].1.len()]))).collect();
    let tj: Vec<(usize, [(u32, u32); 2])> = private.iter().enumerate().map(|(j, &i)| {
        let seg = |(r, k): (usize, usize)| (rings[r].1[k], rings[r].1[(k + 1) % rings[r].1.len()]);
        let c = region.crossings[region.src[i].1];
        (j, [seg(c[0]), seg(c[1])])
    }).collect();
    let target = region.area.abs();
    let got: f64 = tris.iter().map(|t| area(&[pts[t[0]], pts[t[1]], pts[t[2]]]).abs()).sum();
    let covered = (got - target).abs() <= 1e-6 * target.max(1e-300);
    if !covered { fo.failed.push(format!("triangulation covered {got:.6e} of {target:.6e} (UV area)")); }
    // every boundary segment between distinct points must be a triangle edge
    let mut tedges: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
    for t in &tris { for k in 0..3 { let (x, y) = (t[k], t[(k + 1) % 3]); tedges.insert((x.min(y), x.max(y))); } }
    let lost = region.boundary.iter().filter(|&&(x, y)| {
        let (x, y) = (place[x], place[y]);
        // a pole segment (two parameter points, one surface point) is no triangle edge
        let pole = x < index.len() && y < index.len() && (index[x] == index[y] || cx.p[index[x] as usize] == cx.p[index[y] as usize]);
        !pole && !tedges.contains(&(x.min(y), x.max(y)))
    }).count();
    let dump = std::env::var("BREP_FACE").ok().and_then(|x| x.parse::<u32>().ok()) == Some(face.id);
    // BREP_FACE=ID: the face's UV rings and triangles
    if dump {
        for (ri, r) in rings.iter().enumerate() { for (k, q) in r.0.iter().enumerate() { eprintln!("ring {ri} {k} idx {} uv {:?} {:?}", r.1[k], q[0], q[1]); } }
        for (i, q) in region.pts.iter().enumerate() { eprintln!("pt {i} src {:?} uv {:?}", region.src[i], q); }
        eprintln!("boundary {:?}", region.boundary);
        for t in &tris { eprintln!("tri {:?}", t); }
    }
    if lost > 0 { fo.failed.push(format!("{lost} boundary segments are not triangle edges")); }
    let mut uvs = pts;
    let mut tri: Vec<[usize; 3]> = tris;
    // refined to the chord with the STEP mesher's refinement (metric Delaunay flips, longest-edge bisection). Its
    // input must be a conforming triangulation of the face; one that overlaps or lost boundary segments (already
    // reported above) is emitted as triangulated
    let mut pos: Vec<V> = (0..uvs.len()).map(|i| if i < index.len() { cx.p[index[i] as usize] } else { s.ev(uvs[i][0], uvs[i][1]).p }).collect();
    let same_edge = |a: usize, c: usize| a < index.len() && c < index.len() && cx.on_edge.get(&index[a]).zip(cx.on_edge.get(&index[c])).is_some_and(|(x, y)| x.iter().any(|e| y.contains(e)));
    let n0 = index.len();
    if covered && lost == 0 {
        let t0 = brep::clock::Instant::now();
        let r = brep::refine::refine(&|q: P2| s.ev(q[0], q[1]), &mut uvs, &mut pos, &mut tri, &same_edge, &cx.ropts);
        fo.t[2] = t0.elapsed().as_secs_f64();
        (fo.dev, fo.hist) = (r.dev, r.hist);
        if r.coarse || r.dev > 1.5 * sag { fo.coarse = Some(r.dev); }
    }
    // BREP_FACE=ID: also the refined triangles in UV
    if dump { for t in &tri { eprintln!("refined {:?} {:?} {:?}", uvs[t[0]], uvs[t[1]], uvs[t[2]]); } }
    // UV counter-clockwise gives the normal Su x Sv. A shell's sense +1 puts the material on the
    // surface-normal side, so the outward normal is -sense * (Su x Sv) (2,930 of 2,934 faces of
    // the closed meshes of the corpus; the face record's own i16 does not enter)
    // outward normals: Su x Sv for a counter-clockwise UV triangle, reversed with the triangles when the shell sense is +1
    let sg = if shell_sense > 0 { -1.0 } else { 1.0 };
    let ev = |q: P2| s.ev(q[0], q[1]);
    let (lo, hi) = uvs.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(l, h), q| ([l[0].min(q[0]), l[1].min(q[1])], [h[0].max(q[0]), h[1].max(q[1])]));
    let toward = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1])];
    let normal = |q: P2| surface_normal(&ev, q, toward).map_or([0.0; 3], |n| mulv(n, sg));
    let nrm: Vec<V> = uvs.iter().map(|&q| normal(q)).collect();
    let uses: Vec<(usize, Vec<V>)> = edge_uv.iter().map(|(e, uv)| (*e, uv.iter().map(|&q| normal(q)).collect())).collect();
    fo.mesh = Some(FaceMeshOut { rec: (face.id, face.sense, shell_sense, dirs[outer], chained), index, new: pos.split_off(n0), tri, flip: shell_sense > 0, nrm, uses, tj, folds, touch });
    fo
}

/// The UV near `q` whose surface point is closest to `p`: Gauss-Newton on the residual, kept only while it gets
/// smaller; `q` itself where the surface is singular (a pole) or no step helps.
fn project_uv(s: &dyn Surf, q: P2, p: V) -> P2 {
    let mut q = q;
    let mut d0 = sub(p, s.ev(q[0], q[1]).p);
    let mut e0 = norm(d0);
    for _ in 0..8 {
        let e = s.ev(q[0], q[1]);
        let (a, b, c) = (dot(e.u, e.u), dot(e.u, e.v), dot(e.v, e.v));
        let det = a * c - b * b;
        // a collapsed direction (a degenerate corner of a patch) leaves the position free along it: no projection there
        if !(det > 1e-8 * a * c) || !det.is_finite() || a.min(c) <= 1e-12 * a.max(c) { break; }
        let (r0, r1) = (dot(e.u, d0), dot(e.v, d0));
        let n = [q[0] + (c * r0 - b * r1) / det, q[1] + (a * r1 - b * r0) / det];
        // the move itself must be about the size of the offset (a pole or a fold sends Newton far away)
        let moved = norm(sub(s.ev(n[0], n[1]).p, s.ev(q[0], q[1]).p));
        let d1 = sub(p, s.ev(n[0], n[1]).p);
        let e1 = norm(d1);
        if !(e1 < e0) || moved > 2.0 * e0 + 1e-12 { break; }
        (q, d0, e0) = (n, d1, e1);
        if e0 <= 1e-14 * norm(p).max(1.0) { break; }
    }
    q
}

/// whether the loops' windings can cancel with some choice of loop directions (a bounded face's boundary is null-homologous
/// on a cylinder or torus: a cylinder's two circles wind +1 and -1, one loop that winds alone bounds an unbounded region)
fn winds_balance(w: &[[i64; 2]]) -> bool {
    if w.len() > 16 { return true; }
    (0u32..1 << w.len()).any(|mask| (0..2).all(|a| w.iter().enumerate().map(|(i, x)| if mask >> i & 1 == 1 { -x[a] } else { x[a] }).sum::<i64>() == 0))
}

/// UV rings of a face from edge sample fractions `fr`, each point with its (edge, sample index, interval of the
/// segment starting there), and the loop direction. On a periodic surface each coedge is shifted by whole periods to start where the previous one ended.
/// a face's UV rings (points, their (edge, sample, interval) and the loop direction), its coedges' sample UV, and each
/// loop's winding: the periods its UV gap closes over (a pole's gap is no whole number of periods and is not counted)
type FaceRings = (Vec<(Vec<P2>, Vec<(usize, usize, usize)>, i32)>, Vec<(usize, Vec<P2>)>, Vec<[i64; 2]>);

fn face_rings(m: &Model, fi: usize, fr: &HashMap<usize, Vec<f64>>, along: &HashMap<usize, usize>) -> Result<FaceRings, String> {
    let face = &m.faces[fi];
    // two parameter points of one vertex are a pole segment where the surface is singular there (Su x Sv vanishes:
    // a sphere's pole, a cone's or a spindle torus's apex) and they differ; elsewhere they differ by rounding only
    let surf = m.surfaces[face.surface].as_ref();
    let pole = |a: P2, b: P2| {
        if a == b { return false; }
        let d = surf.ev(a[0], a[1]);
        let (n, s2) = (norm(cross(d.u, d.v)), dot(d.u, d.u) + dot(d.v, d.v));
        n <= 1e-6 * s2
    };
    let per = m.surfaces[face.surface].periods();
    let mut rings = vec![];
    // per coedge: its edge and the UV of the edge's samples in sample order (the ends included)
    let mut edge_uv: Vec<(usize, Vec<P2>)> = vec![];
    let mut winds: Vec<[i64; 2]> = vec![];
    for l in &face.loops {
        let dir = loop_direction(m, l.clone()).ok_or("loop does not chain in either direction")?;
        let (mut uv, mut refs) = (vec![], vec![]);
        let mut last: Option<P2> = None;
        // the previous coedge's last point: dropped where the next coedge starts at it, kept where the next starts at
        // the vertex's other parameter point on a pole, so the ring keeps the pole segment
        let mut tail: Option<(P2, (usize, usize, usize))> = None;
        for c in l.clone() {
            let ce = &m.coedges[c];
            let f = &fr[&ce.edge];
            let pc = &m.pcurves[ce.pcurve].1;
            let n = f.len();
            let order: Vec<usize> = if ce.sense * dir > 0 { (0..n).collect() } else { (0..n).rev().collect() };
            // parameters on this coedge of the edge's sample points: the sampling coedge's own, else the projection
            // of the sample onto this coedge (coedges of one edge need not share a parametrization)
            let a = &m.coedges[along[&ce.edge]];
            let t_of = |x: f64| -> f64 {
                let t0 = ce.t[0] + x * (ce.t[1] - ce.t[0]);
                if along[&ce.edge] == c { return t0; }
                let target = m.point(a, a.t[0] + x * (a.t[1] - a.t[0]));
                // safeguarded Newton on the distance: t stays in the coedge's range and a step is taken only when it
                // brings the point closer (else halved), so an ill-conditioned projection (near a pole) cannot walk
                // the p-curve out of its range
                let (lo, hi) = (ce.t[0].min(ce.t[1]), ce.t[0].max(ce.t[1]));
                let h = 1e-7 * (hi - lo).max(1e-12);
                let dist = |t: f64| { let q = sub(m.point(ce, t), target); dot(q, q) };
                let (mut t, mut f) = (t0, dist(t0));
                for _ in 0..16 {
                    let q = sub(m.point(ce, t), target);
                    let d = mulv(sub(m.point(ce, t + h), m.point(ce, t - h)), 0.5 / h);
                    let dd = dot(d, d);
                    if dd <= 0.0 { break; }
                    let mut step = dot(q, d) / dd;
                    let mut moved = false;
                    for _ in 0..30 {
                        let tn = (t - step).clamp(lo, hi);
                        let fnew = dist(tn);
                        if fnew < f { t = tn; f = fnew; moved = true; break; }
                        step *= 0.5;
                    }
                    if !moved || step.abs() <= 1e-12 * (hi - lo) { break; }
                }
                t
            };
            let mut pts: Vec<P2> = order.iter().map(|&k| pc.uv(if k == 0 { ce.t[0] } else if k + 1 == n { ce.t[1] } else { t_of(f[k]) })).collect();
            // across a singular vertex the jump in u is free (it is no step of the boundary), so it keeps the stored
            // parameter: a jump of half a period would round to a whole one
            if let Some(e) = last.filter(|&e| !pole(e, pts[0])) {
                for a in 0..2 {
                    if per[a] <= 0.0 { continue; }
                    let k = ((e[a] - pts[0][a]) / per[a]).round();
                    if k != 0.0 { for q in pts.iter_mut() { q[a] += k * per[a]; } }
                }
            }
            edge_uv.push((ce.edge, if ce.sense * dir > 0 { pts.clone() } else { pts.iter().rev().copied().collect() }));
            if let Some((q, r)) = tail.take() { if pole(q, pts[0]) { uv.push(q); refs.push(r); } }
            last = pts.last().copied();
            for (j, &k) in order.iter().enumerate().take(n - 1) { uv.push(pts[j]); refs.push((ce.edge, k, k.min(order[j + 1]))); }
            tail = Some((pts[n - 1], (ce.edge, order[n - 1], POLE)));
        }
        if let Some((q, r)) = tail { if !uv.is_empty() && pole(q, uv[0]) { uv.push(q); refs.push(r); } }
        let mut w = [0i64; 2];
        if let (Some((q, _)), Some(f)) = (tail, uv.first()) {
            for a in 0..2 { if per[a] > 0.0 { let k = ((q[a] - f[a]) / per[a]).round(); if (q[a] - f[a] - k * per[a]).abs() <= 1e-6 * per[a] { w[a] = k as i64; } } }
        }
        winds.push(w);
        rings.push((uv, refs, dir));
    }
    // a vertex met again in the face (a hole touching another loop) takes its first UV when the two agree within
    // rounding (1e-9 of the face's UV extent); seam copies a period apart stay
    let mut ext = 0.0f64;
    for (uv, _, _) in &rings { for q in uv { ext = ext.max(q[0].abs()).max(q[1].abs()); } }
    let mut first: HashMap<usize, P2> = HashMap::new();
    for (uv, refs, _) in rings.iter_mut() {
        for (q, &(e, k, _)) in uv.iter_mut().zip(refs.iter()) {
            let n = fr[&e].len();
            let v = if k == 0 { m.edges[e][0] } else if k + 1 == n { m.edges[e][1] } else { continue };
            match first.get(&v) {
                Some(f) if (f[0] - q[0]).dhypot(f[1] - q[1]) <= 1e-9 * ext.max(1.0) => *q = *f,
                Some(_) => {}
                None => { first.insert(v, *q); }
            }
        }
    }
    Ok((rings, edge_uv, winds))
}

/// sample interval of a ring segment that lies on no edge (a pole segment between two parameter points of one vertex)
const POLE: usize = usize::MAX;

/// ring segments that properly cross another ring segment (sampling too coarse where loops come close, e.g. a
/// hole tangent to the outer loop), as (edge, sample interval) to bisect
fn crossing_segments(rings: &[(Vec<P2>, Vec<(usize, usize, usize)>, i32)]) -> Vec<(usize, usize)> {
    // segments (a, b, (edge, interval))
    let mut seg: Vec<(P2, P2, (usize, usize))> = vec![];
    for (uv, refs, _) in rings { for k in 0..uv.len() { seg.push((uv[k], uv[(k + 1) % uv.len()], (refs[k].0, refs[k].2))); } }
    let on_edge = |i: usize| seg[i].2 .1 != POLE;
    let mut order: Vec<usize> = (0..seg.len()).collect();
    let lo = |i: usize| seg[i].0[0].min(seg[i].1[0]);
    let hi = |i: usize| seg[i].0[0].max(seg[i].1[0]);
    order.sort_by(|&a, &b| lo(a).total_cmp(&lo(b)));
    let o2 = |a: P2, b: P2, c: P2| orient2d(a, b, c).0;
    let mut out = vec![];
    for (x, &i) in order.iter().enumerate() {
        for &j in &order[x + 1..] {
            if lo(j) > hi(i) { break; }
            let ((a, b, ri), (c, d, rj)) = (seg[i], seg[j]);
            if a == c || a == d || b == c || b == d { continue; }
            // a pole segment is no edge interval: only its partner can be bisected
            if o2(a, b, c) * o2(a, b, d) < 0 && o2(c, d, a) * o2(c, d, b) < 0 {
                if on_edge(i) { out.push(ri); }
                if on_edge(j) { out.push(rj); }
            }
        }
    }
    out
}

/// +1 when the loop's coedges chain end to start with their stored senses, -1 when they chain with all
/// senses negated (CGM stores the senses up to the loop's direction), None otherwise
fn loop_direction(m: &Model, l: std::ops::Range<usize>) -> Option<i32> {
    let ends = |c: usize, dir: i32| { let ce = &m.coedges[c]; let e = m.edges[ce.edge]; if ce.sense * dir > 0 { (e[0], e[1]) } else { (e[1], e[0]) } };
    let cs: Vec<usize> = l.collect();
    [1, -1].into_iter().find(|&d| (0..cs.len()).all(|j| ends(cs[j], d).1 == ends(cs[(j + 1) % cs.len()], d).0))
}

/// fractions in [0, 1] of the range [t0, t1] where the chord deviation of `f` is below `sag`
fn sample(f: impl Fn(f64) -> V, t0: f64, t1: f64, sag: f64) -> Vec<f64> {
    fn rec(f: &dyn Fn(f64) -> V, a: (f64, V), b: (f64, V), sag: f64, depth: u32, out: &mut Vec<f64>) {
        let m = 0.5 * (a.0 + b.0);
        let pm = f(m);
        if depth < 14 && norm(sub(pm, mulv(addv(a.1, b.1), 0.5))) > sag {
            rec(f, a, (m, pm), sag, depth + 1, out);
            rec(f, (m, pm), b, sag, depth + 1, out);
        } else { out.push(b.0); }
    }
    let g = |x: f64| f(t0 + x * (t1 - t0));
    let mut out = vec![0.0];
    for k in 0..4 {
        let (a, b) = (k as f64 / 4.0, (k + 1) as f64 / 4.0);
        rec(&g, (a, g(a)), (b, g(b)), sag, 0, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// plane z = 0 in (u, v) with the given p-curves: (curve, edge vertices, sense, range); one loop over coedges
    /// `loop_of`, one face, one solid shell
    fn model(pcs: Vec<PCurve>, edges: Vec<[usize; 2]>, coedges: Vec<(usize, usize, i32, [f64; 2])>, loop_of: Option<std::ops::Range<usize>>) -> Model {
        let n = pcs.len();
        Model {
            surfaces: vec![Arc::new(CgmPlane { o: [0.0; 3], u: [1.0, 0.0, 0.0], v: [0.0, 1.0, 0.0] })], surface_kinds: vec![1],
            pcurve_kinds: vec![1; n], pcurves: pcs.into_iter().map(|p| (0, Arc::new(p))).collect(), vertices: edges.iter().flatten().max().map_or(0, |v| v + 1), edges,
            coedges: coedges.into_iter().map(|(pcurve, edge, sense, t)| Coedge { pcurve, edge, sense, t }).collect(),
            faces: loop_of.map_or(vec![], |l| vec![Face { surface: 0, sense: 1, loops: vec![l], id: 1 }]),
            shells: vec![Shell { id: 1, solid: true, faces: vec![(0, 1)] }], bad_surface: vec![None], bad_pcurve: vec![None; n],
            ..Default::default()
        }
    }

    #[test]
    fn a_vertex_lies_where_most_coedge_ends_agree_not_at_the_first_one() {
        let line = |o: [f64; 2], d: [f64; 2]| PCurve::Line { o, d };
        // vertex 0 is the start of three edges; the first-listed coedge starts elsewhere
        let m = model(vec![line([5.0, 5.0], [1.0, 0.0]), line([0.0, 0.0], [1.0, 0.0]), line([0.0, 0.0], [0.0, 1.0])],
            vec![[0, 1], [0, 2], [0, 3]], vec![(0, 0, 1, [0.0, 1.0]), (1, 1, 1, [0.0, 1.0]), (2, 2, 1, [0.0, 1.0])], None);
        let at = vertex_points(&m, &[0, 1, 2], 1e-6);
        assert_eq!(at[&0], [0.0, 0.0, 0.0]);
        // the far ends of the three edges agree with nothing: no consensus
        assert!(!at.contains_key(&1) && !at.contains_key(&2));
    }

    /// a curved band of width `w` (plane z = 0): an outer arc of radius `r` over angle 0..th, the inner arc of radius
    /// r - w over dth..th - dth, closed by two short straight edges. Its sides are sampled independently, so where one
    /// side's sample points fall between the other's, the chords of the two sides cross when w is below the chord tolerance
    fn band(r: f64, w: f64, th: f64, dth: f64) -> Model {
        let r2 = r - w;
        let pt = |r: f64, a: f64| [r * a.dcos(), r * a.dsin()];
        let (p1, q1, p2, q2) = (pt(r, 0.0), pt(r, th), pt(r2, dth), pt(r2, th - dth));
        let seg = |a: [f64; 2], b: [f64; 2]| { let d = [b[0] - a[0], b[1] - a[1]]; let l = d[0].dhypot(d[1]); (PCurve::Line { o: a, d: [d[0] / l, d[1] / l] }, l) };
        let (l1, n1) = seg(q1, q2);
        let (l2, n2) = seg(p2, p1);
        model(vec![PCurve::Circle { c: [0.0; 2], r, s: 1.0 }, l1, PCurve::Circle { c: [0.0; 2], r: r2, s: 1.0 }, l2],
            vec![[0, 1], [1, 2], [3, 2], [3, 0]],
            vec![(0, 0, 1, [0.0, th * r]), (1, 1, 1, [0.0, n1]), (2, 2, -1, [dth * r2, (th - dth) * r2]), (3, 3, 1, [0.0, n2])], Some(0..4))
    }

    /// a band 2e-4 wide at chord tolerance 3e-3: the first round's refinement leaves more crossing chords than it
    /// found (each split interval crosses again), and only the later rounds clear them. A face that gives up when the
    /// count does not fall (PATIENCE 1) fails with a ring that crosses itself.
    #[test]
    fn a_band_thinner_than_the_tolerance_meshes() {
        let m = band(100.0, 2e-4, 0.2, 3e-3);
        let mesh = tessellate(&m, 3e-3, &[0], 1);
        assert!(mesh.failed.is_empty(), "{:?}", mesh.failed);
        assert!(mesh.tris.len() > 4);
    }

    /// two circular arcs between the same end points whose chords cross when sampled to the chord tolerance (the lune
    /// between them is thinner than the tolerance): the arcs' samples are refined until the ring is simple
    #[test]
    fn a_face_thinner_than_the_chord_tolerance_meshes() {
        let (r1, r2, th): (f64, f64, f64) = (10.0, 10.02, 0.3);
        let p = [r1, 0.0];
        let q = [r1 * th.dcos(), r1 * th.dsin()];
        let (mx, my) = ((p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0);
        let (l, ml) = (((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt(), mx.dhypot(my));
        let d2 = (r2 * r2 - l * l / 4.0).sqrt();
        let c2 = [mx - mx / ml * d2, my - my / ml * d2];
        let ang = |c: [f64; 2], x: [f64; 2]| (x[1] - c[1]).datan2(x[0] - c[0]);
        let (a0, a1) = (ang(c2, p), ang(c2, q));
        let m = model(vec![PCurve::Circle { c: [0.0; 2], r: r1, s: 1.0 }, PCurve::Circle { c: c2, r: r2, s: 1.0 }], vec![[0, 1], [0, 1]],
            vec![(0, 0, 1, [0.0, th * r1]), (1, 1, -1, [a0 * r2, a1 * r2])], Some(0..2));
        let seg = |r: f64, a: f64| 0.5 * r * r * (a - a.dsin());
        let want = seg(r1, th) - seg(r2, a1 - a0);
        let mesh = tessellate(&m, 3e-3, &[0], 1);
        assert!(mesh.failed.is_empty(), "{:?}", mesh.failed);
        let area: f64 = stats(&mesh).area;
        assert!((area - want).abs() < 0.02 * want, "area {area} vs {want}");
    }

    #[test]
    fn mesh_has_outward_normals_and_boundary_edges() {
        let line = |o: [f64; 2], d: [f64; 2]| PCurve::Line { o, d };
        // the unit square of the plane z = 0, counter-clockwise: edges 0..4, vertices 0..4
        let m = model(vec![line([0.0, 0.0], [1.0, 0.0]), line([1.0, 0.0], [0.0, 1.0]), line([1.0, 1.0], [-1.0, 0.0]), line([0.0, 1.0], [0.0, -1.0])],
            vec![[0, 1], [1, 2], [2, 3], [3, 0]], (0..4).map(|k| (k, k, 1, [0.0, 1.0])).collect(), Some(0..4));
        let mesh = tessellate(&m, 1e-3, &[0], 1);
        assert!(mesh.failed.is_empty());
        // shell sense +1: the material is on the surface-normal side, so the outward normal is -z
        assert_eq!(mesh.nrm.len(), mesh.tris.len());
        assert!(mesh.nrm.iter().flatten().all(|n| *n == [0.0, 0.0, -1.0]));
        // the triangles agree with the normals
        for (t, n) in mesh.tris.iter().zip(&mesh.nrm) {
            let [a, b, c] = t.map(|i| mesh.p[i as usize]);
            assert!(dot(cross(sub(b, a), sub(c, a)), n[0].map(|x| x as f64)) > 0.0);
        }
        assert_eq!(mesh.edges.len(), 4);
        assert!(mesh.edges.iter().all(|e| e.kind == brep::mesh_attr::EdgeKind::Boundary && e.faces == [0, u32::MAX] && e.pts.len() >= 2));
    }

    /// a disc given as two half-circle edges that trace the same half: its loop encloses nothing (a decoder fault the
    /// mesher must name, not mesh as a disc)
    #[test]
    fn a_loop_of_two_coedges_on_one_arc_is_reported() {
        let pi = std::f64::consts::PI;
        let c = || PCurve::Circle { c: [0.0; 2], r: 1.0, s: 1.0 };
        let m = model(vec![c(), c()], vec![[0, 1], [0, 1]], vec![(0, 0, 1, [0.0, pi]), (1, 1, -1, [0.0, pi])], Some(0..2));
        let mesh = tessellate(&m, 1e-3, &[0], 1);
        assert!(mesh.failed.iter().any(|f| f.1.contains("runs along itself")), "{:?}", mesh.failed);
        assert!(mesh.tris.is_empty());
    }

    /// a cylinder face whose single loop winds once around it is unbounded: the bottom runs over half the circle, the
    /// top over the other half, the sides at u = pi and u = 2 pi join them (closed in 3D, closed in UV only after one
    /// period). It is reported, not triangulated.
    #[test]
    fn a_loop_that_winds_around_a_cylinder_is_reported() {
        let pi = std::f64::consts::PI;
        let line = |o: [f64; 2], d: [f64; 2]| PCurve::Line { o, d };
        let mut m = model(vec![line([0.0, 0.0], [1.0, 0.0]), line([pi, 0.0], [0.0, 1.0]), line([pi, 1.0], [1.0, 0.0]), line([2.0 * pi, 1.0], [0.0, -1.0])],
            vec![[0, 1], [1, 2], [2, 3], [3, 0]], vec![(0, 0, 1, [0.0, pi]), (1, 1, 1, [0.0, 1.0]), (2, 2, 1, [0.0, pi]), (3, 3, 1, [0.0, 1.0])], Some(0..4));
        m.surfaces[0] = Arc::new(CgmCyl { o: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], r: 1.0, su: 1.0 });
        let mesh = tessellate(&m, 1e-3, &[0], 1);
        assert!(mesh.failed.iter().any(|f| f.1.contains("wind around the surface")), "{:?}", mesh.failed);
        assert!(mesh.tris.is_empty());
    }

    /// a face on the cone (half angle 45 degrees, apex at v = 0) over u in 0..th: the meridian u = 0 down to the apex,
    /// the meridian u = th up from it and the base line v = 1 back. The apex is one vertex with two parameter points
    /// th apart, and the jump is free there: it must not be unwrapped by a period, whatever th is (half a period
    /// rounds to a whole one)
    fn cone_sector(th: f64) -> Model {
        let line = |o: [f64; 2], d: [f64; 2]| PCurve::Line { o, d };
        let mut m = model(vec![line([0.0, 1.0], [0.0, -1.0]), line([th, 0.0], [0.0, 1.0]), line([0.0, 1.0], [1.0, 0.0])],
            vec![[0, 1], [1, 2], [0, 2]], vec![(0, 0, 1, [0.0, 1.0]), (1, 1, 1, [0.0, 1.0]), (2, 2, -1, [0.0, th])], Some(0..3));
        m.surfaces[0] = Arc::new(CgmCone { o: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], a: std::f64::consts::FRAC_PI_4, r0: 0.0, su: 1.0 });
        m
    }

    #[test]
    fn a_cone_sector_through_the_apex_meshes_for_any_angle() {
        for th in [0.5 * std::f64::consts::PI, std::f64::consts::PI, 1.5 * std::f64::consts::PI] {
            let mesh = tessellate(&cone_sector(th), 1e-3, &[0], 1);
            assert!(mesh.failed.is_empty(), "angle {th}: {:?}", mesh.failed);
            let want = th * std::f64::consts::FRAC_PI_4.dcos() / 2.0;
            let area = stats(&mesh).area;
            assert!((area - want).abs() < 2e-3 * want, "angle {th}: area {area} vs {want}");
        }
    }

    /// a lune of the unit sphere between two meridians th apart: both poles are vertices of the two edges
    #[test]
    fn a_sphere_lune_through_both_poles_meshes_for_any_angle() {
        let hp = std::f64::consts::FRAC_PI_2;
        let line = |o: [f64; 2], d: [f64; 2]| PCurve::Line { o, d };
        for th in [0.5 * std::f64::consts::PI, std::f64::consts::PI, 1.5 * std::f64::consts::PI] {
            let mut m = model(vec![line([0.0, -hp], [0.0, 1.0]), line([th, hp], [0.0, -1.0])], vec![[0, 1], [1, 0]],
                vec![(0, 0, 1, [0.0, 2.0 * hp]), (1, 1, 1, [0.0, 2.0 * hp])], Some(0..2));
            m.surfaces[0] = Arc::new(CgmSphere { o: [0.0; 3], a: [1.0, 0.0, 0.0], b: [0.0, 1.0, 0.0], c: [0.0, 0.0, 1.0], k: 1.0 });
            let mesh = tessellate(&m, 1e-3, &[0], 1);
            assert!(mesh.failed.is_empty(), "angle {th}: {:?}", mesh.failed);
            let area = stats(&mesh).area;
            assert!((area - 2.0 * th).abs() < 2e-3 * 2.0 * th, "angle {th}: area {area} vs {}", 2.0 * th);
        }
    }

    /// the unit square (counter-clockwise) with a coedge of zero length after its first corner: the edge's two ends are
    /// one vertex and its range is empty (a real collapsed edge, not bad data). `kind`: 0 an empty range on a line,
    /// 1 a full range on a line of no extent (a constant p-curve)
    fn square_with_a_point(kind: u32) -> Model {
        let line = |o: [f64; 2], d: [f64; 2]| PCurve::Line { o, d };
        let (z, t) = if kind == 0 { (line([1.0, 0.0], [0.0, 1.0]), [0.0, 0.0]) } else { (line([1.0, 0.0], [0.0, 0.0]), [0.0, 1.0]) };
        model(vec![line([0.0, 0.0], [1.0, 0.0]), z, line([1.0, 0.0], [0.0, 1.0]), line([1.0, 1.0], [-1.0, 0.0]), line([0.0, 1.0], [0.0, -1.0])],
            vec![[0, 1], [1, 1], [1, 2], [2, 3], [3, 0]],
            vec![(0, 0, 1, [0.0, 1.0]), (1, 1, 1, t), (2, 2, 1, [0.0, 1.0]), (3, 3, 1, [0.0, 1.0]), (4, 4, 1, [0.0, 1.0])], Some(0..5))
    }

    #[test]
    fn a_coedge_of_zero_length_is_a_point_of_the_loop_not_a_failure() {
        for kind in [0, 1] {
            let mesh = tessellate(&square_with_a_point(kind), 1e-3, &[0], 1);
            assert!(mesh.failed.is_empty(), "kind {kind}: {:?}", mesh.failed);
            let s = stats(&mesh);
            assert!((s.area - 1.0).abs() < 1e-9, "kind {kind}: area {}", s.area);
        }
    }

    /// the northern cap of the unit sphere (v from 0 to pi/2) with its pole as a collapsed edge (both ends one vertex,
    /// zero 3D length, a full turn in u): equator, seam up, the pole edge, seam down
    #[test]
    fn a_collapsed_edge_at_a_pole_meshes() {
        let (tau, hp) = (std::f64::consts::TAU, std::f64::consts::FRAC_PI_2);
        let line = |o: [f64; 2], d: [f64; 2]| PCurve::Line { o, d };
        let mut m = model(vec![line([0.0, 0.0], [1.0, 0.0]), line([tau, 0.0], [0.0, 1.0]), line([tau, hp], [-1.0, 0.0]), line([0.0, 0.0], [0.0, 1.0])],
            vec![[0, 0], [0, 1], [1, 1], [0, 1]], vec![(0, 0, 1, [0.0, tau]), (1, 1, 1, [0.0, hp]), (2, 2, 1, [0.0, tau]), (3, 3, -1, [0.0, hp])], Some(0..4));
        m.surfaces[0] = Arc::new(CgmSphere { o: [0.0; 3], a: [1.0, 0.0, 0.0], b: [0.0, 1.0, 0.0], c: [0.0, 0.0, 1.0], k: 1.0 });
        let mesh = tessellate(&m, 1e-3, &[0], 1);
        assert!(mesh.failed.is_empty(), "{:?}", mesh.failed);
        let area = stats(&mesh).area;
        assert!((area - 2.0 * std::f64::consts::PI).abs() < 5e-3 * area, "{area}");
    }

    /// an edge between two vertices a unit apart whose p-curve range is empty: the loop is open in 3D, named as such
    #[test]
    fn a_coedge_with_an_empty_range_between_distant_vertices_is_reported() {
        let line = |o: [f64; 2], d: [f64; 2]| PCurve::Line { o, d };
        let m = model(vec![line([0.0, 0.0], [1.0, 0.0]), line([1.0, 0.0], [0.0, 1.0]), line([1.0, 1.0], [-1.0, 0.0]), line([0.0, 1.0], [0.0, -1.0])],
            vec![[0, 1], [1, 2], [2, 3], [3, 0]], vec![(0, 0, 1, [0.0, 1.0]), (1, 1, 1, [0.0, 0.0]), (2, 2, 1, [0.0, 1.0]), (3, 3, 1, [0.0, 1.0])], Some(0..4));
        let mesh = tessellate(&m, 1e-3, &[0], 1);
        assert!(mesh.failed.iter().any(|f| f.1.contains("empty p-curve range")), "{:?}", mesh.failed);
    }

    /// the boundary's UV is moved to where a shared point lies on the face's surface: the p-curve's UV is off by 2e-4
    #[test]
    fn projection_moves_uv_to_the_shared_point_and_leaves_poles_alone() {
        let plane = CgmPlane { o: [0.0; 3], u: [1.0, 0.0, 0.0], v: [0.0, 1.0, 0.0] };
        let q = project_uv(&plane, [3.0, 1e-4], [3.0, -1e-4, 0.0]);
        assert!((q[0] - 3.0).abs() < 1e-12 && (q[1] + 1e-4).abs() < 1e-12, "{q:?}");
        // a sphere's pole: u is free there, nothing moves
        let sph = CgmSphere { o: [0.0; 3], a: [1.0, 0.0, 0.0], b: [0.0, 1.0, 0.0], c: [0.0, 0.0, 1.0], k: 1.0 };
        let pole = [0.7, std::f64::consts::FRAC_PI_2];
        assert_eq!(project_uv(&sph, pole, [0.0, 1e-6, 1.0]), pole);
    }

    /// two faces over the same four edges, the second on a plane 0.04 above the first: its coedges lie 0.04 off the
    /// shared edge points (those of the first face). Reported as a mismatch without a stored tolerance, meshed with 0.05.
    fn pillow(tol: f64, h: f64) -> Model {
        let mut m = model(vec![PCurve::Line { o: [0.0, 0.0], d: [1.0, 0.0] }, PCurve::Line { o: [1.0, 0.0], d: [0.0, 1.0] }, PCurve::Line { o: [1.0, h], d: [-1.0, 0.0] }, PCurve::Line { o: [0.0, h], d: [0.0, -1.0] }],
            vec![[0, 1], [1, 2], [2, 3], [3, 0]], (0..4).map(|k| (k, k, 1, [0.0, if k % 2 == 0 { 1.0 } else { h }])).collect(), Some(0..4));
        m.surfaces.push(Arc::new(CgmPlane { o: [0.0, 0.0, 0.04], u: [1.0, 0.0, 0.0], v: [0.0, 1.0, 0.0] }));
        m.surface_kinds.push(1);
        m.bad_surface.push(None);
        for k in 0..4 { let pc = m.pcurves[k].1.clone(); m.pcurves.push((1, pc)); m.pcurve_kinds.push(1); m.bad_pcurve.push(None); m.coedges.push(Coedge { pcurve: 4 + k, edge: k, sense: 1, t: [0.0, if k % 2 == 0 { 1.0 } else { h }] }); }
        m.faces.push(Face { surface: 1, sense: -1, loops: vec![4..8], id: 2 });
        m.shells[0].faces.push((1, 1));
        if tol > 0.0 { m.tol = vec![tol; 4]; }
        m
    }

    /// a strip 0.03 wide, narrower than the 0.05 tolerance of its edges (CATIA's tolerant geometry), still meshes
    #[test]
    fn a_strip_narrower_than_the_edge_tolerance_meshes() {
        let m = tessellate(&pillow(0.05, 0.03), 1e-3, &[0], 1);
        assert!(m.failed.is_empty(), "{:?}", m.failed);
        assert!(m.tris.len() >= 4);
    }

    #[test]
    fn a_coedge_off_its_edge_by_less_than_the_edge_tolerance_meshes() {
        let bad = tessellate(&pillow(0.0, 1.0), 1e-3, &[0], 1);
        assert!(bad.failed.iter().any(|f| f.1.contains("off the shared edge points")), "{:?}", bad.failed);
        let ok = tessellate(&pillow(0.05, 1.0), 1e-3, &[0], 1);
        assert!(ok.failed.is_empty(), "{:?}", ok.failed);
        // below the deviation the tolerance does not cover it
        let low = tessellate(&pillow(0.01, 1.0), 1e-3, &[0], 1);
        assert!(low.failed.iter().any(|f| f.1.contains("off the shared edge points")), "{:?}", low.failed);
    }

    /// a unit square x in [-1, 0] (edges A up x = 0, E1, E2, E3 into vertex 0) and a sliver between A and an edge B
    /// from vertex 0 to vertex 1 along x = `gap` (plane z = 0). Vertex 0 lies where A and E3 end, (0, 0); B starts `gap`
    /// off it. E3 stores `t3`, B stores `tb` (a CATIA vertex: no tolerance of its own, its edges' tolerances).
    fn sliver(gap: f64, t3: f64, tb: f64) -> Model {
        let line = |o: [f64; 2], d: [f64; 2]| PCurve::Line { o, d };
        let mut m = model(vec![line([0.0, 0.0], [0.0, 1.0]), line([0.0, 1.0], [-1.0, 0.0]), line([-1.0, 1.0], [0.0, -1.0]), line([-1.0, 0.0], [1.0, 0.0]), line([gap, 0.0], [0.0, 1.0])],
            vec![[0, 1], [1, 2], [2, 3], [3, 0], [0, 1]],
            vec![(0, 0, 1, [0.0, 1.0]), (1, 1, 1, [0.0, 1.0]), (2, 2, 1, [0.0, 1.0]), (3, 3, 1, [0.0, 1.0]), (0, 0, -1, [0.0, 1.0]), (4, 4, 1, [0.0, 1.0])], Some(0..4));
        m.faces.push(Face { surface: 0, sense: 1, loops: vec![4..6], id: 2 });
        m.shells[0].faces.push((1, 1));
        m.tol = vec![0.0, 0.0, 0.0, t3, tb];
        m
    }

    /// a coedge end at a vertex lies within its own edge's tolerance plus the largest tolerance of the other edges
    /// there (the CATPart case: 4.8428084e-3 off = 4.8428083e-3 of a neighbouring edge + 1.4e-10 of its own); the larger
    /// of the two alone does not cover it, and beyond the sum it is a mismatch
    #[test]
    fn a_coedge_end_off_a_vertex_by_its_edge_and_the_vertex_tolerances_meshes() {
        let ok = tessellate(&sliver(0.035, 0.03, 0.01), 1e-3, &[0], 1);
        assert!(ok.failed.is_empty(), "{:?}", ok.failed);
        let sl = ok.faces.iter().position(|f| f.0 == 2).expect("the sliver is meshed") as u32;
        assert!(ok.tri_face.contains(&sl), "the sliver has no triangles");
        let bad = tessellate(&sliver(0.045, 0.03, 0.01), 1e-3, &[0], 1);
        assert!(bad.failed.iter().any(|f| f.1.contains("off the shared edge points")), "{:?}", bad.failed);
    }

    /// a square with a notch cut in from the right whose tip pokes 0.1 out through the left side (an intersection curve
    /// that should touch the boundary line and overshoots it): the loop crosses itself twice, the face is the two parts
    /// above and below the notch (the tip's lobe outside the square has negative winding), covering the square minus the notch
    #[test]
    fn a_notch_poking_through_the_boundary_meshes_both_parts() {
        let pts: [[f64; 2]; 9] = [[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [1.0, 4.5], [-0.1, 5.0], [1.0, 5.5], [10.0, 6.0], [10.0, 10.0], [0.0, 10.0]];
        let n = pts.len();
        let mut pcs = vec![];
        let mut edges = vec![];
        let mut coedges = vec![];
        for k in 0..n {
            let (a, b) = (pts[k], pts[(k + 1) % n]);
            let l = (b[0] - a[0]).dhypot(b[1] - a[1]);
            pcs.push(PCurve::Line { o: a, d: [(b[0] - a[0]) / l, (b[1] - a[1]) / l] });
            edges.push([k, (k + 1) % n]);
            coedges.push((k, k, 1, [0.0, l]));
        }
        let m = model(pcs, edges, coedges, Some(0..n));
        let mesh = tessellate(&m, 1e-3, &[0], 1);
        assert!(mesh.failed.is_empty(), "{:?}", mesh.failed);
        // the square minus the part of the notch inside it (the tip's end beyond x = 0 is outside the square)
        let (y0, y1) = (4.5 + 0.5 / 1.1, 5.0 + 0.5 * 0.1 / 1.1);
        let notch = [[10.0, 4.0], [1.0, 4.5], [0.0, y0], [0.0, y1], [1.0, 5.5], [10.0, 6.0]];
        let notch_area = 0.5 * (0..notch.len()).map(|k| { let (a, b) = (notch[k], notch[(k + 1) % notch.len()]); a[0] * b[1] - a[1] * b[0] }).sum::<f64>().abs();
        let want = 100.0 - notch_area;
        let area: f64 = mesh.tris.iter().map(|t| { let (a, b, c) = (mesh.p[t[0] as usize], mesh.p[t[1] as usize], mesh.p[t[2] as usize]); 0.5 * norm(cross(sub(b, a), sub(c, a))) }).sum();
        // the tip's lobe is kept as a fold triangle (opposite orientation, the triangle of the two crossings and the tip): the
        // signed area is the region's minus the fold's, the absolute area the region's plus it
        let (c0, c1) = ([0.0, y0], [0.0, y1]);
        let tri = 0.5 * ((c1[0] - c0[0]) * (5.0 - c0[1]) - (-0.1 - c0[0]) * (c1[1] - c0[1])).abs();
        let signed: f64 = mesh.tris.iter().map(|t| { let (a, b, c) = (mesh.p[t[0] as usize], mesh.p[t[1] as usize], mesh.p[t[2] as usize]); 0.5 * cross(sub(b, a), sub(c, a))[2] }).sum();
        assert!((signed.abs() - (want - tri)).abs() < 1e-9, "signed area {signed}, want {}", want - tri);
        assert!((area - (want + tri)).abs() < 1e-9, "area {area}, want {}", want + tri);
    }

    /// IR bytes (v2) of one face on the last surface: surfaces (kind, values), p-curves (kind, surface, values), edges
    /// by vertex, the face's coedges (p-curve, edge, sense, range)
    fn ir(surfaces: &[(u32, Vec<f64>)], pcs: &[(u32, usize, Vec<f64>)], edges: &[[u32; 2]], coedges: &[(u32, u32, i32, [f64; 2])]) -> Vec<u8> {
        let mut b = b"CGMIR\0\0\x02".to_vec();
        let u = |b: &mut Vec<u8>, xs: &[u32]| for x in xs { b.extend(x.to_le_bytes()); };
        let f = |b: &mut Vec<u8>, xs: &[f64]| for x in xs { b.extend(x.to_le_bytes()); };
        let nv = edges.iter().flatten().max().unwrap() + 1;
        u(&mut b, &[surfaces.len() as u32, pcs.len() as u32, nv, edges.len() as u32, coedges.len() as u32, 1, 1, 1, 0, 0]);
        for (k, p) in surfaces { u(&mut b, &[*k, 0, p.len() as u32]); f(&mut b, p); }
        for (k, s, p) in pcs { u(&mut b, &[*k, *s as u32, 0, p.len() as u32]); f(&mut b, p); }
        for e in edges { u(&mut b, &[e[0], e[1], 0]); }
        for (pc, e, s, t) in coedges { u(&mut b, &[*pc, *e, *s as u32, 0]); f(&mut b, t); }
        u(&mut b, &[0, coedges.len() as u32, surfaces.len() as u32 - 1, 1, 0, 1, 0, 0, 1, 1, 0, 1]);
        b
    }

    /// kind 14 read from an IR: a square of the base plane's (u, v) bent about an axis meshes with the area of the
    /// unrolled sheet, R times the integral of 1 / rho
    #[test]
    fn a_bent_plane_face_read_from_an_ir_meshes() {
        let id = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let r = 11.0;
        let bent = [vec![0.0], id.to_vec(), vec![5.0, 0.0, 0.0], id.to_vec(), vec![0.0; 3], vec![r]].concat();
        let sq = [(1, 0, vec![0.0, 0.0, 1.0, 0.0]), (1, 0, vec![1.0, 0.0, 0.0, 1.0]), (1, 0, vec![1.0, 1.0, -1.0, 0.0]), (1, 0, vec![0.0, 1.0, 0.0, -1.0])];
        let ce: Vec<_> = (0..4).map(|i| (i, i, 1, [0.0, 1.0])).collect();
        let bytes = ir(&[(1, vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]), (14, bent)], &sq.iter().map(|p| (p.0, 1, p.2.clone())).collect::<Vec<_>>(), &[[0, 1], [1, 2], [2, 3], [3, 0]], &ce);
        let m = Model::read(&bytes).unwrap();
        assert_eq!((m.surface_kinds.clone(), m.bad_surface.clone()), (vec![1, 14], vec![None, None]));
        let mesh = tessellate(&m, 1e-3, &[0], 1);
        assert!(mesh.failed.is_empty(), "{:?}", mesh.failed);
        let n = 400;
        let want: f64 = (0..n * n).map(|k| { let (u, v) = ((k / n) as f64 + 0.5, (k % n) as f64 + 0.5); r / (5.0 + u / n as f64).dhypot(v / n as f64) / (n * n) as f64 }).sum();
        let area = stats(&mesh).area;
        assert!((area - want).abs() < 2e-3 * want, "{area} vs {want}");
    }

    /// kind 6 read from an IR: the face between the hyperbola x^2 - y^2 = 1 (t in -1..1) and the line x = sqrt 2
    #[test]
    fn a_hyperbola_pcurve_bounds_a_face() {
        let s2 = 2f64.sqrt();
        let pcs = [(1, 0, vec![s2, -1.0, 0.0, 1.0]), (6, 0, vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0])];
        let bytes = ir(&[(1, vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0])], &pcs, &[[0, 1], [0, 1]], &[(0, 0, 1, [0.0, 2.0]), (1, 1, -1, [-1.0, 1.0])]);
        let m = Model::read(&bytes).unwrap();
        assert_eq!((m.pcurve_kinds.clone(), m.bad_pcurve.clone()), (vec![1, 6], vec![None, None]));
        let mesh = tessellate(&m, 1e-4, &[0], 1);
        assert!(mesh.failed.is_empty(), "{:?}", mesh.failed);
        let want = s2 - 1f64.dasinh();
        let area = stats(&mesh).area;
        assert!((area - want).abs() < 1e-3 * want, "{area} vs {want}");
    }
}
