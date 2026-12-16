//! Instanced scenes for the CPU renderer: each distinct part's mesh is stored once and placed by per-instance transforms
//! (the KINS v2 display file, `meshio::kins2`), instead of baking every instance into one triangle column.
//!
//! An instance places a part by `world = m p + t`, where `m` is a rotation times the uniform scale `s` (no reflection:
//! the writer stores a mirrored instance as its own part). Binning composes the instance with the camera (`compose`), so
//! the existing per-triangle code runs on the part's own coordinates unchanged, and culls whole instances by the
//! part's bounding sphere before it looks at a cluster. Instances are binned nearest first, each part has one vertex
//! cache per chunk that every instance of the part reuses in turn (an epoch counter in the cache's last entry replaces the
//! frame number as the validity stamp). Triangle ids are `tri0 + t`: the numbering of the instances laid out one after
//! the other, so a tie in depth goes to the earlier instance, and picking reads the same ids as the baked mesh.

use crate::raster::*;

/// a placed part: `world = m p + t` (row-major `m`, a rotation times the uniform scale `s`); `face0` the instance's
/// first face in the palette, `tri0` the id of its first triangle
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Inst {
    pub m: [f64; 9],
    pub t: [f64; 3],
    pub s: f64,
    pub part: u32,
    pub face0: u32,
    pub tri0: u32,
    pub pad: u32,
}

/// one distinct part: its mesh (colours come from the palette through `face`, so `mesh.c` is empty), the cluster bounds, the
/// sphere around everything it draws, its edges with the (part-local) face of each, and where its vertex cache starts in a
/// chunk's cache (`nv + 1` entries: the last holds the epoch)
pub struct Part<'a> {
    pub mesh: Mesh<'a>,
    pub face: &'a [u32],
    pub cl: &'a [Cluster],
    pub bound: Cluster,
    pub edges: Edges<'a>,
    pub ef: &'a [u32],
    pub cache: usize,
}

/// the sphere around a part's vertices and edge points, as a cluster that is never culled by its normals
pub fn part_bound(v: &[f64], ep: &[f32]) -> Cluster { part_bound_by(v.len() / 3, |i| [v[3 * i], v[3 * i + 1], v[3 * i + 2]], ep) }
/// `part_bound` of a mesh whichever column holds its positions
pub fn part_bound_mesh(m: &Mesh, ep: &[f32]) -> Cluster { part_bound_by(m.nv(), |i| m.pos(i), ep) }
fn part_bound_by(nv: usize, pos: impl Fn(usize) -> [f64; 3], ep: &[f32]) -> Cluster {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    let mut grow = |p: [f64; 3]| for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); };
    for i in 0..nv { grow(pos(i)); }
    for q in ep.as_chunks::<3>().0 { grow([q[0] as f64, q[1] as f64, q[2] as f64]); }
    if lo[0] > hi[0] { return Cluster { cos: -1.0, sin: 1.0, ..Cluster::default() }; }
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let mut r2: f64 = 0.0;
    let mut far = |p: [f64; 3]| { let d = [p[0] - c[0], p[1] - c[1], p[2] - c[2]]; r2 = r2.max(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]); };
    for i in 0..nv { far(pos(i)); }
    for q in ep.as_chunks::<3>().0 { far([q[0] as f64, q[1] as f64, q[2] as f64]); }
    Cluster { c, rad: crate::own_sqrt(r2) * (1.0 + 1e-9) + 1e-12, cos: -1.0, sin: 1.0, ..Cluster::default() }
}

/// the camera of one instance: the world -> camera transform of `cam` after the instance's placement, with `epoch` as the
/// validity stamp of the vertex cache; and its `View`
pub fn compose(cam: &Cam, i: &Inst, epoch: u32) -> (Cam, View) {
    let (r, m) = (&cam.r, &i.m);
    let mut cr = [0.0; 9];
    let mut nr = [0.0; 9];
    let is = 1.0 / i.s;
    let q = m.map(|x| x * is);
    for a in 0..3 {
        for b in 0..3 {
            cr[3 * a + b] = r[3 * a] * m[b] + r[3 * a + 1] * m[3 + b] + r[3 * a + 2] * m[6 + b];
            nr[3 * a + b] = r[3 * a] * q[b] + r[3 * a + 1] * q[3 + b] + r[3 * a + 2] * q[6 + b];
        }
    }
    let t = [
        r[0] * i.t[0] + r[1] * i.t[1] + r[2] * i.t[2] + cam.t[0],
        r[3] * i.t[0] + r[4] * i.t[1] + r[5] * i.t[2] + cam.t[1],
        r[6] * i.t[0] + r[7] * i.t[1] + r[8] * i.t[2] + cam.t[2],
    ];
    (Cam { r: cr, t, frame: epoch, ..*cam }, View { nrot: nr, s: i.s, inv_s2: is * is })
}

/// phase 1 of one chunk: the instances `mine` (indices into `insts`, ascending) of the scene: whole instances outside the view are
/// dropped by their part's bounding sphere, the rest are binned nearest first (triangles by cluster, then edges when
/// `cam.flags` has bit 1), all into the chunk's bins. `caches` is the chunk's vertex cache, `pal` the palette (two words per
/// face: triangle colour, edge colour). The list's storage is scratch for the sort keys until the tiles are bucketed.
pub fn bin_scene(parts: &[Part], insts: &[Inst], mine: &[u32], caches: &mut [Vtx], pal: &[u32], cam: &Cam, b: &mut Bins) {
    let (mut nr, mut ns) = (0usize, 0usize);
    {
        let Bins { rec, list, seg, .. } = &mut *b;
        // SAFETY: u64 has no invalid bit patterns; the list's bytes are scratch until `finish_bins`
        let (_, scratch, _) = unsafe { list.align_to_mut::<u64>() };
        let (kx, ky) = frustum(cam);
        let eye = [0.0; 3];
        // the instances in view, nearest first; without room for the keys, in the order given
        let sorted = scratch.len() >= mine.len();
        let (ks, rest) = scratch.split_at_mut(if sorted { mine.len() } else { 0 });
        let mut nk = 0;
        if sorted {
            for (slot, &ii) in mine.iter().enumerate() {
                let (inst, part) = (&insts[ii as usize], &parts[insts[ii as usize].part as usize]);
                if part.mesh.t.is_empty() && part.edges.e.is_empty() { continue; }
                let (c, vw) = compose(cam, inst, 0);
                if let Some(key) = visible(&c, &vw, &eye, kx, ky, &part.bound, false) { ks[nk] = (key as u64) << 32 | slot as u64; nk += 1; }
            }
            ks[..nk].sort_unstable();
        }
        #[allow(clippy::needless_range_loop)] for k in 0..if sorted { nk } else { mine.len() } {
            let slot = if sorted { (ks[k] & 0xffff_ffff) as usize } else { k };
            let (inst, part) = (&insts[mine[slot] as usize], &parts[insts[mine[slot] as usize].part as usize]);
            if !sorted {
                if part.mesh.t.is_empty() && part.edges.e.is_empty() { continue; }
                let (c, vw) = compose(cam, inst, 0);
                if visible(&c, &vw, &eye, kx, ky, &part.bound, false).is_none() { continue; }
            }
            let nv = part.mesh.nv();
            let cache = &mut caches[part.cache..part.cache + nv + 1];
            // a fresh stamp for this visit (zero marks an entry never computed: wrapping clears the cache)
            let mut epoch = cache[nv].stamp.wrapping_add(1);
            if epoch == 0 {
                cache.fill(Vtx::default());
                epoch = 1;
            }
            cache[nv].stamp = epoch;
            let (c, vw) = compose(cam, inst, epoch);
            let nt = part.mesh.t.len() / 3;
            if nt > 0 {
                let paint = Paint { face: part.face, pal, face0: inst.face0 };
                bin_clusters(&part.mesh, paint, part.cl, &c, &vw, &mut cache[..nv], rec, rest, 0, nt, inst.tri0, &mut nr);
            }
        }
        // the edges, in the order of `mine` (ascending instance index, the segments' draw order: `KEYED_EDGES`)
        if cam.flags & 2 != 0 {
            for &ii in mine {
                let (inst, part) = (&insts[ii as usize], &parts[insts[ii as usize].part as usize]);
                if part.edges.e.is_empty() { continue; }
                let (c, vw) = compose(cam, inst, 0);
                if visible(&c, &vw, &eye, kx, ky, &part.bound, false).is_none() { continue; }
                edges_into(&part.edges, part.ef, Paint { face: &[], pal, face0: inst.face0 }, &c, inst.s, ii, seg, 0, part.edges.e.len() / EW, &mut ns);
            }
        }
    }
    finish_bins(cam, b, nr);
    finish_edges(cam, b, ns);
}
