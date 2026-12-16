//! Exact CPU triangle rasterizer for kernel meshes (browser viewer without WebGL, and the tested reference path).
//!
//! Coverage is exact: vertices are snapped to 1/16 pixel and edge functions are evaluated on those integers (exact in
//! f64 for every coordinate a front vertex can reach), with a top-left fill rule, so the triangles of a watertight
//! mesh cover every pixel centre exactly once. Depth is 1/z interpolated in screen space (perspective-correct),
//! compared and stored as f32. Triangles crossing the near plane are clipped against it, from a canonical vertex
//! order so both triangles of a shared edge get the identical clip point. Closed meshes skip back faces, decided on
//! the snapped screen area (the same data as coverage).
//!
//! Parallel structure (sort-middle), two phases with a barrier between them:
//!   1. `bin`: each worker takes a contiguous range of triangles ("chunk"), transforms their vertices, clips, culls,
//!      and appends one record per screen triangle to its chunk (with the plane equations of its interpolated
//!      normal), indexed into the bands it overlaps; `bin_edges` does the same for a range of B-rep edges.
//!   2. `raster`: each worker owns a set of bands (rows `band*BH .. +BH`, interleaved across workers for balance). For
//!      each band: clear depth and record ids, draw the triangle records binned there, chunk by chunk, in triangle
//!      order (depth and record id only), then shade every covered pixel once from its record (deferred shading:
//!      per-pixel Blinn-Phong with the normal interpolated perspective-correct, as the WebGL path), then draw the
//!      B-rep edge segments binned there with a depth test against the finished surface.
//!
//! Every pixel therefore sees all its triangles in the original order: the frame is identical for any number of
//! workers and bands (the first triangle with the greatest depth wins).

use crate::simd::{F4, I4};

pub const SUB: f64 = 16.0;
pub const NEAR: f64 = 1e-3;

/// per-frame camera and options, shared by all workers
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Cam {
    /// rows of the world -> camera rotation
    pub r: [f64; 9],
    /// translation after rotation; the camera looks along -z
    pub t: [f64; 3],
    /// focal length in pixels
    pub f: f64,
    pub w: u32,
    pub h: u32,
    /// bit 0: cull back faces, bit 1: B-rep edges (when the mesh has them), bit 3: keep depth and ids (see KEEP_DEPTH)
    pub flags: u32,
    pub frame: u32,
    /// number of tiles across and down (tiles are `TW` x `TH` pixels)
    pub ntx: u32,
    pub nty: u32,
    pub look: Look,
}

/// colours and light of the CATIA V5 look (the WebGL path's `LOOK`), all RGB in 0..1
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Look {
    /// unit direction toward the light in view space
    pub light: [f32; 3],
    /// diffuse = ambient + (1 - ambient) max(n.l, 0)
    pub ambient: f32,
    pub spec: f32,
    pub shine: u32,
    /// edges farther behind the surface than this (view-space depth) are hidden
    pub bias: f32,
    /// how far a smooth (tangent) edge's colour goes to the edge colour: 0 hidden, 0.5 half visible, 1 full
    pub smooth: f32,
    /// background gradient
    pub top: [f32; 3],
    pub pad1: f32,
    pub bottom: [f32; 3],
    pub pad2: f32,
    pub edge: [f32; 3],
    pub pad3: f32,
}
impl Default for Look {
    fn default() -> Look {
        let l = (1.0 / crate::own_sqrt(0.4 * 0.4 + 0.6 * 0.6 + 1.0)) as f32;
        Look { light: [0.4 * l, 0.6 * l, l], ambient: 0.35, spec: 0.3, shine: 40, bias: 0.0, smooth: 0.5, top: [50.0 / 255.0, 70.0 / 255.0, 110.0 / 255.0], pad1: 0.0, bottom: [200.0 / 255.0, 210.0 / 255.0, 225.0 / 255.0], pad2: 0.0, edge: [0.0; 3], pad3: 0.0 }
    }
}

/// the mesh, normalized: positions, triangles, unit normals and base colours per triangle, and optionally the exact
/// surface normals at the triangle corners (`nc`: snorm 16-bit, 9 per triangle; empty: flat shading)
pub struct Mesh<'a> {
    /// positions as f64 (tests, native tools); empty when `v32` holds them
    pub v: &'a [f64],
    /// positions as the file stores them (f32 xyz): the vertex is `(v32 - org) * sc` in f64, exactly the page's scaled coordinate
    pub v32: &'a [f32],
    pub org: [f64; 3],
    pub sc: f64,
    pub t: &'a [u32],
    pub n: &'a [f64],
    pub c: &'a [f32],
    pub nc: &'a [i16],
}

impl Mesh<'_> {
    /// vertex `i` as f64 (the same value whichever column holds the positions)
    #[inline(always)]
    pub fn pos(&self, i: usize) -> [f64; 3] {
        if self.v32.is_empty() { [self.v[3 * i], self.v[3 * i + 1], self.v[3 * i + 2]] }
        else { let o = &self.org; [(self.v32[3 * i] as f64 - o[0]) * self.sc, (self.v32[3 * i + 1] as f64 - o[1]) * self.sc, (self.v32[3 * i + 2] as f64 - o[2]) * self.sc] }
    }
    pub fn nv(&self) -> usize { if self.v32.is_empty() { self.v.len() / 3 } else { self.v32.len() / 3 } }
}

/// B-rep edge polylines: points (x, y, z f32 triples) and `EW` words per edge: first point, point count, kind (0 sharp,
/// 1 smooth (tangent), 2 boundary), the packed RGB (0xBBGGRR) the edge mixes with, and the f32 bits of the centre and
/// radius of a sphere holding its points (`edge_bounds` fills them): an edge is rejected from the sphere alone when it is
/// off screen or its sphere is under a pixel across
pub const EW: usize = 8;
pub struct Edges<'a> {
    pub p: &'a [f32],
    pub e: &'a [u32],
}

/// per-worker vertex cache entry, valid when `stamp` equals the frame number: snapped screen position (1/16 px)
/// and 1/z, or iz = 0 when the vertex is not in front of the near plane (its camera position is then recomputed
/// for clipping, which is rare)
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Vtx {
    pub sx: i32,
    pub sy: i32,
    pub iz: f64,
    pub stamp: u32,
    pub pad: u32,
}
/// snapped coordinates are clamped to +-2^26 (4M pixels): edge-function products stay exact in f64
const SNAP_MAX: f64 = (1 << 26) as f64;

/// a run of `CL` consecutive triangles: bounding sphere and normal cone (unit axis, cos and sin of the half-angle;
/// cos = -1 when the normals span more than a hemisphere)
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Cluster {
    pub c: [f64; 3],
    pub rad: f64,
    pub axis: [f64; 3],
    pub cos: f64,
    pub sin: f64,
    /// 1 when every triangle of the cluster lies on a closed shell (back faces can be culled), else 0
    pub closed: f64,
}
pub const CL: usize = 32;
/// a cluster is culled as back-facing only with this margin (in cos of the view angle) to spare: triangles nearly
/// edge-on are left to the exact per-triangle test on snapped coordinates
const CONE_MARGIN: f64 = 0.05;

/// a screen triangle, counter-clockwise (positive area, y down), 1/16-pixel coordinates, 1/z depths
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Rec {
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub z: [f64; 3],
    pub area: f64,
    pub tid: u32,
    pub rgb: u32,
    /// pixels whose centre can be inside, clamped to the frame: columns minx..=maxx, rows miny..=maxy
    pub minx: i32,
    pub maxx: i32,
    pub miny: i32,
    pub maxy: i32,
    /// the interpolated view-space normal times 1/z (its direction is the normal's) as three planes, each c + cx dx +
    /// cy dy in pixels from (minx, miny): [c, cx, cy] for x, y, z
    pub pl: [f32; 9],
    /// 1 when the three corner normals are equal (a planar face, or flat shading): the direction is constant
    pub flat: u32,
    /// draw-order key of the record's cluster (`visible`): records of a chunk are written nearest cluster first
    pub key: u32,
    pub pad: u32,
}

/// a screen line segment of an edge: pixel coordinates (y down), 1/z at its ends, and its final colour
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Seg {
    pub x: [f32; 2],
    pub y: [f32; 2],
    pub z: [f32; 2],
    pub rgb: u32,
    /// drawing order of the segment (see `KEYED_EDGES`)
    pub order: u32,
}

/// one chunk's binning output: the records, and per tile (row-major) the indices of the records overlapping it in
/// record order: `list[start[t]..start[t + 1]]`. `need` is the list length the frame required; when it exceeds
/// `list.len()` the caller grows the list and bins again. The same for the edge segments (`sneed`, `slist`).
/// When the frame has more records than `rec.len()` (or segments than `seg.len()`) the excess is only counted: `need`
/// (`sneed`) is then the count with `OVER` set, the tile lists are not built, and the caller grows the array and bins again.
pub struct Bins<'a> {
    pub rec: &'a mut [Rec],
    pub start: &'a mut [u32],
    pub list: &'a mut [u32],
    pub need: &'a mut u32,
    pub seg: &'a mut [Seg],
    pub sstart: &'a mut [u32],
    pub slist: &'a mut [u32],
    pub sneed: &'a mut u32,
}

/// set in `Bins::need` / `sneed` (with the count in the low bits) when the records / segments did not fit their array
pub const OVER: u32 = 1 << 31;

/// the frame: colours, and with `KEEP_DEPTH` the depth (1/z) and triangle id of every pixel (else empty slices)
pub struct Frame<'a> {
    pub color: &'a mut [u32],
    pub depth: &'a mut [f32],
    pub id: &'a mut [i32],
    /// one byte per tile (or empty: off): 1 when the tile's colours are the plain background, left by an earlier frame of the same
    /// size and look in this same buffer. A tile with nothing to draw then keeps its pixels instead of filling them again; the
    /// caller zeroes the bytes whenever the size, the look or the buffer changes. Each tile belongs to one thread at a time.
    pub clean: &'a mut [u8],
}

#[inline(always)]
fn floor(x: f64) -> f64 {
    let t = x as i64 as f64;
    if t > x { t - 1.0 } else { t }
}
#[inline(always)]
fn ffloor(x: f32) -> f32 {
    // (|x| < 2^30: the conversion is exact in range and needs no saturation; NaN and larger values take the checked cast)
    let t = if x.abs() < 1073741824.0 {
        // SAFETY: x is finite and its truncation fits an i32
        (unsafe { x.to_int_unchecked::<i32>() }) as f32
    } else { x as i64 as f32 };
    if t > x { t - 1.0 } else { t }
}
#[inline(always)]
fn fceil(x: f32) -> f32 { -ffloor(-x) }
#[inline(always)]
fn round(x: f64) -> f64 { floor(x + 0.5) }
#[inline(always)]
fn min3(a: f64, b: f64, c: f64) -> f64 { a.min(b).min(c) }
#[inline(always)]
fn max3(a: f64, b: f64, c: f64) -> f64 { a.max(b).max(c) }

/// records needed per triangle in the worst case (a near-clipped quad gives two)
pub const RECS_PER_TRI: usize = 2;

/// camera-space position of vertex i (z = distance in front of the eye)
#[inline(always)]
fn cam_pos(m: &Mesh, cam: &Cam, i: usize) -> (f64, f64, f64) {
    let (r, t) = (&cam.r, &cam.t);
    let [x, y, z] = m.pos(i);
    (r[0] * x + r[1] * y + r[2] * z + t[0], r[3] * x + r[4] * y + r[5] * z + t[1], -(r[6] * x + r[7] * y + r[8] * z + t[2]))
}

// NaN maps to -SNAP_MAX here; `clamp` would pass it through
#[allow(clippy::manual_clamp)]
#[inline(always)]
fn snap(x: f64) -> i32 { round(x).max(-SNAP_MAX).min(SNAP_MAX) as i32 }

#[inline(always)]
fn vertex(m: &Mesh, cam: &Cam, c: &mut [Vtx], i: usize) -> Vtx {
    let c = &mut c[i];
    if c.stamp == cam.frame { return *c; }
    c.stamp = cam.frame;
    let (cx, cy, cz) = cam_pos(m, cam, i);
    if cz > NEAR {
        c.iz = 1.0 / cz;
        let s = cam.f * c.iz;
        c.sx = snap((cam.w as f64 / 2.0 + s * cx) * SUB);
        c.sy = snap((cam.h as f64 / 2.0 - s * cy) * SUB);
    } else {
        c.iz = 0.0;
    }
    *c
}

/// draw order for culling: triangles grouped by B-rep face, then along a Morton curve of their centroids, so each
/// cluster of `CL` consecutive triangles is compact with a narrow normal cone. Fills `perm` (new -> old index);
/// `keys` is scratch of the same length.
pub fn order(v: &[f64], t: &[u32], face: &[u32], keys: &mut [u128], perm: &mut [u32]) {
    order_by(v.len() / 3, |i| [v[3 * i], v[3 * i + 1], v[3 * i + 2]], t, face, keys, perm)
}
/// `order` for positions stored as f32 with an origin and scale (`Mesh::pos`)
pub fn order32(v: &[f32], org: [f64; 3], sc: f64, t: &[u32], face: &[u32], keys: &mut [u128], perm: &mut [u32]) {
    let m = Mesh { v: &[], v32: v, org, sc, t: &[], n: &[], c: &[], nc: &[] };
    order_by(v.len() / 3, |i| m.pos(i), t, face, keys, perm)
}
fn order_by(nv: usize, pos: impl Fn(usize) -> [f64; 3], t: &[u32], face: &[u32], keys: &mut [u128], perm: &mut [u32]) {
    let nt = t.len() / 3;
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for i in 0..nv {
        let p = pos(i);
        for q in 0..3 { lo[q] = lo[q].min(p[q]); hi[q] = hi[q].max(p[q]); }
    }
    let spread = |x: u64| {
        // 10 bits -> every third bit
        let mut x = x & 0x3ff;
        x = (x | x << 16) & 0x0300_00ff;
        x = (x | x << 8) & 0x0300_f00f;
        x = (x | x << 4) & 0x030c_30c3;
        (x | x << 2) & 0x0924_9249
    };
    for k in 0..nt {
        let mut q = [0u64; 3];
        for (d, qd) in q.iter_mut().enumerate() {
            let c = (pos(t[3 * k] as usize)[d] + pos(t[3 * k + 1] as usize)[d] + pos(t[3 * k + 2] as usize)[d]) / 3.0;
            let u = if hi[d] > lo[d] { (c - lo[d]) / (hi[d] - lo[d]) } else { 0.0 };
            *qd = ((u * 1023.0) as u64).min(1023);
        }
        let morton = spread(q[0]) | spread(q[1]) << 1 | spread(q[2]) << 2;
        keys[k] = (face[k] as u128) << 64 | (morton as u128) << 32 | k as u128;
    }
    keys[..nt].sort_unstable();
    for k in 0..nt { perm[k] = keys[k] as u32; }
}

/// position in `t` of the first vertex index that is not below `nv` (the other entry points index with `t` unchecked:
/// check a mesh from outside once, when it is loaded)
pub fn bad_index(t: &[u32], nv: usize) -> Option<usize> { t.iter().position(|&i| i as usize >= nv) }

/// renumber vertices in order of first use by `t` (rewritten in place), so the per-frame vertex cache is read
/// nearly sequentially; fills `old` (new -> old index, unused vertices last) using `new` (old -> new) as scratch
pub fn renumber(t: &mut [u32], new: &mut [u32], old: &mut [u32]) {
    new.fill(u32::MAX);
    let mut n = 0u32;
    for i in t.iter_mut() {
        let v = *i as usize;
        if new[v] == u32::MAX {
            new[v] = n;
            old[n as usize] = v as u32;
            n += 1;
        }
        *i = new[v];
    }
    #[allow(clippy::needless_range_loop)] for v in 0..new.len() {
        if new[v] == u32::MAX {
            new[v] = n;
            old[n as usize] = v as u32;
            n += 1;
        }
    }
}

/// bounding spheres and normal cones of the clusters of `CL` consecutive triangles (computed once per mesh)
/// `closed`: per triangle, 1 when it lies on a closed shell (empty: all do)
pub fn clusters(m: &Mesh, closed: &[u8], out: &mut [Cluster]) {
    let nt = m.t.len() / 3;
    for (k, cl) in out.iter_mut().enumerate().take(nt.div_ceil(CL)) {
        let (t0, t1) = (k * CL, ((k + 1) * CL).min(nt));
        let (mut lo, mut hi, mut ax) = ([f64::MAX; 3], [f64::MIN; 3], [0.0; 3]);
        for t in t0..t1 {
            for j in 0..3 {
                let p = m.pos(m.t[3 * t + j] as usize);
                for q in 0..3 { lo[q] = lo[q].min(p[q]); hi[q] = hi[q].max(p[q]); }
            }
            for q in 0..3 { ax[q] += m.n[3 * t + q]; }
        }
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        let mut r2: f64 = 0.0;
        for t in t0..t1 {
            for j in 0..3 {
                let p = m.pos(m.t[3 * t + j] as usize);
                let (dx, dy, dz) = (p[0] - c[0], p[1] - c[1], p[2] - c[2]);
                r2 = r2.max(dx * dx + dy * dy + dz * dz);
            }
        }
        // the sphere is grown slightly: it must contain every vertex despite rounding
        let rad = crate::own_sqrt(r2) * (1.0 + 1e-9) + 1e-12;
        let l = crate::own_sqrt(ax[0] * ax[0] + ax[1] * ax[1] + ax[2] * ax[2]);
        let (mut cos, mut axis): (f64, [f64; 3]) = (-1.0, [0.0; 3]);
        if l > 0.0 {
            axis = [ax[0] / l, ax[1] / l, ax[2] / l];
            cos = 1.0;
            for t in t0..t1 {
                let n = &m.n[3 * t..3 * t + 3];
                // degenerate triangles have a zero normal: they never cover a pixel centre, any cone holds them
                if n[0] == 0.0 && n[1] == 0.0 && n[2] == 0.0 { continue; }
                cos = cos.min(n[0] * axis[0] + n[1] * axis[1] + n[2] * axis[2]);
            }
        }
        let sin = if cos > 0.0 { crate::own_sqrt((1.0 - cos * cos).max(0.0)) } else { 1.0 };
        let all = closed.is_empty() || closed[t0..t1].iter().all(|&c| c != 0);
        *cl = Cluster { c, rad, axis, cos, sin, closed: all as u8 as f64 };
    }
}

/// how a part's coordinates reach the camera's: the `Cam` of a call holds the composed rotation (scale included) and
/// translation (`instance::compose`), `nrot` is the pure rotation for normals, `s` the uniform scale and `inv_s2` its inverse
/// square (the eye in the part's own coordinates is `-(r^T t) inv_s2`). `View::of` is the identity: a baked mesh.
#[derive(Clone, Copy)]
pub struct View {
    pub nrot: [f64; 9],
    pub s: f64,
    pub inv_s2: f64,
}
impl View {
    pub fn of(cam: &Cam) -> View { View { nrot: cam.r, s: 1.0, inv_s2: 1.0 } }
}

/// where a triangle's base colour comes from: the mesh's per-triangle `c`, or (with `face`) the palette entry of its face
/// `face0 + face[t]`: `pal[2 g]` for triangles (packed as the per-triangle path packs `c`), `pal[2 g + 1]` for edges
#[derive(Clone, Copy)]
pub struct Paint<'a> {
    pub face: &'a [u32],
    pub pal: &'a [u32],
    pub face0: u32,
}
impl Paint<'_> {
    pub const NONE: Paint<'static> = Paint { face: &[], pal: &[], face0: 0 };
}

/// `None` when the cluster cannot cover a pixel centre: outside the view (with a 2-pixel margin) or behind the near plane,
/// or (with back-face culling) every normal faces away from the eye by more than the margin; else its draw-order key: the
/// distance of its sphere's nearest point in front of the eye (as ordered f32 bits, nearest first)
/// the frustum's side planes for `visible`, widened by 2 pixels: (k, 1 / sqrt(1 + k^2)) for x and for y
pub(crate) fn frustum(cam: &Cam) -> ([f64; 2], [f64; 2]) {
    let kx0 = (cam.w as f64 / 2.0 + 2.0) / cam.f;
    let ky0 = (cam.h as f64 / 2.0 + 2.0) / cam.f;
    ([kx0, 1.0 / crate::own_sqrt(1.0 + kx0 * kx0)], [ky0, 1.0 / crate::own_sqrt(1.0 + ky0 * ky0)])
}

#[inline(always)]
pub(crate) fn visible(cam: &Cam, vw: &View, eye: &[f64; 3], kx: [f64; 2], ky: [f64; 2], cl: &Cluster, cull: bool) -> Option<u32> {
    let (r, t, c) = (&cam.r, &cam.t, &cl.c);
    let cx = r[0] * c[0] + r[1] * c[1] + r[2] * c[2] + t[0];
    let cy = r[3] * c[0] + r[4] * c[1] + r[5] * c[2] + t[1];
    let cz = -(r[6] * c[0] + r[7] * c[1] + r[8] * c[2] + t[2]);
    let rad = cl.rad * vw.s;
    if cz + rad <= NEAR { return None; }
    // side planes |x| <= k z, written as (x - k z) / sqrt(1 + k^2) <= 0 with k[1] = 1 / sqrt(1 + k^2)
    if (cx - kx[0] * cz) * kx[1] > rad || (-cx - kx[0] * cz) * kx[1] > rad { return None; }
    if (cy - ky[0] * cz) * ky[1] > rad || (-cy - ky[0] * cz) * ky[1] > rad { return None; }
    let key = ((cz - rad).max(0.0) as f32).to_bits();
    if !cull || cl.cos <= 0.0 { return Some(key); }
    // back-facing: n . (p - eye) > 0 for every normal n in the cone and point p in the sphere; with d = c - eye at
    // angle a to the axis and cone half-angle b, min n . d = |d| cos(a + b) and n . (p - c) >= -rad
    let d = [c[0] - eye[0], c[1] - eye[1], c[2] - eye[2]];
    let l2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let dt = d[0] * cl.axis[0] + d[1] * cl.axis[1] + d[2] * cl.axis[2];
    if dt <= 0.0 { return Some(key); }
    let l = crate::own_sqrt(l2);
    let cr = crate::own_sqrt((l2 - dt * dt).max(0.0));
    if dt * cl.cos - cr * cl.sin > cl.rad + CONE_MARGIN * l { None } else { Some(key) }
}

#[inline(always)]
pub fn pack(c: f32) -> u32 { ((c * 255.0 + 0.5) as i32).clamp(0, 255) as u32 }

/// the view-space unit normals at the corners of triangle `t`: the file's exact corner normals when present and
/// `smooth` (an unclipped triangle), else the triangle's normal; a corner without a normal takes the triangle's
fn corner_normals(m: &Mesh, r: &[f64; 9], t: usize, smooth: bool) -> [[f64; 3]; 3] {
    let rot = |n: [f64; 3]| [r[0] * n[0] + r[1] * n[1] + r[2] * n[2], r[3] * n[0] + r[4] * n[1] + r[5] * n[2], r[6] * n[0] + r[7] * n[1] + r[8] * n[2]];
    let flat = rot([m.n[3 * t], m.n[3 * t + 1], m.n[3 * t + 2]]);
    let mut out = [flat; 3];
    if smooth && m.nc.len() >= 9 * t + 9 {
        for (k, o) in out.iter_mut().enumerate() {
            let q = |i: usize| m.nc[9 * t + 3 * k + i] as f64 / 32767.0;
            let n = [q(0), q(1), q(2)];
            // a zero normal is "undefined" in the file
            if n[0] * n[0] + n[1] * n[1] + n[2] * n[2] > 0.25 { *o = rot(n); }
        }
    }
    out
}

/// the planes of the perspective-correct normal direction N = sum_i w_i n_i / z_i over a triangle (1/16-pixel vertex
/// coordinates, counter-clockwise, `area` the doubled area in the same units, w the barycentric weights): value at
/// pixel (minx + dx, miny + dy) = c + cx dx + cy dy, in `[c, cx, cy]` per component
fn planes(x: &[f64; 3], y: &[f64; 3], z: &[f64; 3], area: f64, n: &[[f64; 3]; 3], minx: i32, miny: i32) -> [f32; 9] {
    let (px, py) = (minx as f64 * SUB + SUB / 2.0, miny as f64 * SUB + SUB / 2.0);
    // edge k is opposite vertex k; w_k = E_k / area
    let e = [(x[2] - x[1]) * (py - y[1]) - (y[2] - y[1]) * (px - x[1]), (x[0] - x[2]) * (py - y[2]) - (y[0] - y[2]) * (px - x[2]), (x[1] - x[0]) * (py - y[0]) - (y[1] - y[0]) * (px - x[0])];
    let ax = [(y[1] - y[2]) * SUB, (y[2] - y[0]) * SUB, (y[0] - y[1]) * SUB];
    let by = [(x[2] - x[1]) * SUB, (x[0] - x[2]) * SUB, (x[1] - x[0]) * SUB];
    let inv = 1.0 / area;
    let mut out = [0f32; 9];
    for q in 0..3 {
        let (mut c, mut cx, mut cy) = (0.0, 0.0, 0.0);
        for i in 0..3 {
            let m = n[i][q] * z[i] * inv;
            c += e[i] * m;
            cx += ax[i] * m;
            cy += by[i] * m;
        }
        out[3 * q] = c as f32;
        out[3 * q + 1] = cx as f32;
        out[3 * q + 2] = cy as f32;
    }
    out
}

/// phase 1: transform, clip, cull and bin triangles [t0, t1); `t0` is a multiple of `CL`
pub fn bin(m: &Mesh, cl: &[Cluster], cam: &Cam, c: &mut [Vtx], b: &mut Bins, t0: usize, t1: usize) {
    let mut nr = 0usize;
    {
        let Bins { rec, list, .. } = &mut *b;
        // SAFETY: u64 has no invalid bit patterns; the list's bytes are scratch until `finish_bins`
        let (_, scratch, _) = unsafe { list.align_to_mut::<u64>() };
        bin_clusters(m, Paint::NONE, cl, cam, &View::of(cam), c, rec, scratch, t0, t1, 0, &mut nr);
    }
    finish_bins(cam, b, nr);
}

/// bucket the `nr` records written by `bin_clusters` into tiles
pub fn finish_bins(cam: &Cam, b: &mut Bins, nr: usize) {
    let (ntx, nty) = (cam.ntx as usize, cam.nty as usize);
    let rec = &*b.rec;
    if nr > rec.len() {
        *b.need = nr as u32 | OVER;
        return;
    }
    bucket(nr, |i| { let r = &rec[i]; [r.minx, r.maxx, r.miny, r.maxy] }, ntx, nty, b.start, b.list, b.need);
}

/// the records of the triangles [t0, t1) of one mesh (`t0` a multiple of `CL`), appended to `rec` from index `nr0`: the
/// clusters in view nearest first, `tid0 + t` the triangles' ids. `cam` and `vw` place the mesh's coordinates in the view
/// (see `View`); `c` is its vertex cache (entries valid for `cam.frame`). `scratch` holds the cluster sort keys.
#[allow(clippy::too_many_arguments)]
pub fn bin_clusters(m: &Mesh, paint: Paint, cl: &[Cluster], cam: &Cam, vw: &View, c: &mut [Vtx], rec: &mut [Rec], scratch: &mut [u64], t0: usize, t1: usize, tid0: u32, nr0: &mut usize) {
    let cull = cam.flags & 1 != 0;
    let (cxs, cys) = (cam.w as f64 / 2.0, cam.h as f64 / 2.0);
    let (wl, hl) = (cam.w as i32 - 1, cam.h as i32 - 1);
    let (r, tr) = (&cam.r, &cam.t);
    let eye = [-(r[0] * tr[0] + r[3] * tr[1] + r[6] * tr[2]) * vw.inv_s2, -(r[1] * tr[0] + r[4] * tr[1] + r[7] * tr[2]) * vw.inv_s2, -(r[2] * tr[0] + r[5] * tr[1] + r[8] * tr[2]) * vw.inv_s2];
    let (kx, ky) = frustum(cam);
    let mut nr = *nr0;
    let (mut sx, mut sy, mut iz) = ([0i32; 4], [0i32; 4], [0f64; 4]);
    // the clusters in view, nearest first (the records are then written in that order, which the tiles' occlusion test
    // relies on; the frame does not depend on it): sort keys (key << 32 | cluster) in `scratch`. Without room the
    // clusters are taken in index order.
    let (c0, c1) = (t0 / CL, t1.div_ceil(CL));
    let ks = scratch;
    let sorted = ks.len() >= c1 - c0;
    let mut nk = 0;
    if sorted {
        #[allow(clippy::needless_range_loop)] for ci in c0..c1 {
            if let Some(key) = visible(cam, vw, &eye, kx, ky, &cl[ci], cull && cl[ci].closed > 0.5) { ks[nk] = (key as u64) << 32 | ci as u64; nk += 1; }
        }
        ks[..nk].sort_unstable();
    }
    #[allow(clippy::needless_range_loop)] for i in 0..if sorted { nk } else { c1 - c0 } {
        let (ci, key) = if sorted { ((ks[i] & 0xffff_ffff) as usize, (ks[i] >> 32) as u32) } else {
            let ci = c0 + i;
            match visible(cam, vw, &eye, kx, ky, &cl[ci], cull && cl[ci].closed > 0.5) { Some(k) => (ci, k), None => continue }
        };
        let (t, te) = (ci * CL, ((ci + 1) * CL).min(t1));
        let ccull = cull && cl[ci].closed > 0.5;
        for t in t..te {
            let (a, bb, d) = (m.t[3 * t] as usize, m.t[3 * t + 1] as usize, m.t[3 * t + 2] as usize);
            let (va, vb, vd) = (vertex(m, cam, c, a), vertex(m, cam, c, bb), vertex(m, cam, c, d));
            let k;
            if va.iz > 0.0 && vb.iz > 0.0 && vd.iz > 0.0 {
                sx = [va.sx, vb.sx, vd.sx, 0];
                sy = [va.sy, vb.sy, vd.sy, 0];
                iz = [va.iz, vb.iz, vd.iz, 0.0];
                k = 3;
            } else {
                if va.iz == 0.0 && vb.iz == 0.0 && vd.iz == 0.0 { continue; }
                // clip against the near plane (Sutherland-Hodgman): at most 4 vertices
                let vs = [va, vb, vd];
                let ix = [a, bb, d];
                let mut n = 0;
                for j in 0..3 {
                    let (p, q) = (vs[j], vs[(j + 1) % 3]);
                    let (pin, qin) = (p.iz > 0.0, q.iz > 0.0);
                    if pin {
                        // the cached snapped position: identical to the unclipped triangles sharing the vertex
                        sx[n] = p.sx;
                        sy[n] = p.sy;
                        iz[n] = p.iz;
                        n += 1;
                    }
                    if pin != qin {
                        // from the lower vertex index: both triangles of a shared edge get the identical point
                        let (u, v) = if ix[j] < ix[(j + 1) % 3] { (ix[j], ix[(j + 1) % 3]) } else { (ix[(j + 1) % 3], ix[j]) };
                        let (ux, uy, uz) = cam_pos(m, cam, u);
                        let (vx, vy, vz) = cam_pos(m, cam, v);
                        let s = (NEAR - uz) / (vz - uz);
                        let sc = cam.f / NEAR;
                        sx[n] = snap((cxs + sc * (ux + s * (vx - ux))) * SUB);
                        sy[n] = snap((cys - sc * (uy + s * (vy - uy))) * SUB);
                        iz[n] = 1.0 / NEAR;
                        n += 1;
                    }
                }
                k = n;
            }
            // the corner normals (view space) of an unclipped triangle; a clipped one is flat
            let mut cn = [[0.0f64; 3]; 3];
            let mut cn_done = false;
            let mut rgb = 0;
            for j in 1..k.saturating_sub(1) {
                let (x, y) = ([sx[0], sx[j], sx[j + 1]], [sy[0], sy[j], sy[j + 1]]);
                // pixel-centre bounds (centres at 16 i + 8): rows/columns whose centre can be inside
                let minx = (x[0].min(x[1]).min(x[2]) + 7) >> 4;
                let maxx = (x[0].max(x[1]).max(x[2]) - 8) >> 4;
                let miny = ((y[0].min(y[1]).min(y[2]) + 7) >> 4).max(0);
                let maxy = ((y[0].max(y[1]).max(y[2]) - 8) >> 4).min(hl);
                if minx.max(0) > maxx.min(wl) || miny > maxy { continue; }
                let area = (x[1] - x[0]) as i64 * (y[2] - y[0]) as i64 - (x[2] - x[0]) as i64 * (y[1] - y[0]) as i64;
                if area == 0 { continue; }
                // a front face is counter-clockwise seen from the eye: negative area with y down
                if ccull && area > 0 { continue; }
                let (mut x, mut y, mut z) = (x.map(|v| v as f64), y.map(|v| v as f64), [iz[0], iz[j], iz[j + 1]]);
                let mut corner = [0usize, j, j + 1];
                if area < 0 {
                    x.swap(1, 2);
                    y.swap(1, 2);
                    z.swap(1, 2);
                    corner.swap(1, 2);
                }
                if rgb == 0 {
                    rgb = 0xff00_0000 | if paint.face.is_empty() { pack(m.c[3 * t]) | pack(m.c[3 * t + 1]) << 8 | pack(m.c[3 * t + 2]) << 16 } else { paint.pal[2 * (paint.face0 + paint.face[t]) as usize] };
                }
                if !cn_done {
                    cn_done = true;
                    cn = corner_normals(m, &vw.nrot, t, k == 3);
                }
                let (minx, maxx) = (minx.max(0), maxx.min(wl));
                let pl = planes(&x, &y, &z, area.abs() as f64, &[cn[corner[0].min(2)], cn[corner[1].min(2)], cn[corner[2].min(2)]], minx, miny);
                let flat = (cn[0] == cn[1] && cn[1] == cn[2]) as u32;
                // (records beyond the array are only counted: `finish_bins` reports them)
                if nr < rec.len() { rec[nr] = Rec { x, y, z, area: area.abs() as f64, tid: tid0 + t as u32, rgb, minx, maxx, miny, maxy, pl, flat, key, pad: 0 }; }
                nr += 1;
            }
        }
    }
    *nr0 = nr;
}

// ---- tiles

/// tile size in pixels: depth and record ids of a tile (16 KB) stay in the L1 cache while its triangles are drawn
pub const TW: usize = 64;
pub const TH: usize = 32;
/// the tile's local rows are padded by a group of four pixels, so four-pixel groups starting inside a row stay in it
const TS: usize = TW + 4;

/// stage switches in `Cam::flags` for profiling (a stage is skipped when its bit is set)
pub const NO_TRIS: u32 = 1 << 4;
pub const NO_SHADE: u32 = 1 << 5;
pub const NO_EDGES: u32 = 1 << 6;
/// `Cam::flags` bit 3: also store the frame's depth (1/z) and triangle ids (tests, picking)
pub const KEEP_DEPTH: u32 = 1 << 3;
/// `Cam::flags` bit 7: the chunks' edge segments carry an `order` (instanced scenes) and are drawn in that order, whichever
/// chunk they are in; without it chunks are drawn in turn (their ranges of edges are contiguous)
pub const KEYED_EDGES: u32 = 1 << 7;

/// record ids in a tile: chunk index above this many bits, the record's index below
const CHUNK_SHIFT: u32 = 26;

/// blocks of 8 x 8 pixels per tile row and column: each keeps the least depth in it, so a triangle that is behind
/// everything in the blocks it can reach is skipped before any row work
const BW: usize = 8;
const NBX: usize = TW / BW;
const NBY: usize = TH / BW;
/// at most this many chunks per frame
pub const MAXCH: usize = 32;

/// one tile's working set
struct Tile<'a> {
    depth: [f32; TS * TH],
    id: [i32; TS * TH],
    /// least depth (1/z) per block of pixels; the pixels outside the frame count as infinitely near
    bmin: [f32; NBX * NBY],
    /// per row: the pixels [rlo, rhi) (tile-local, `rhi` may reach into the row's padding) that a triangle may have touched;
    /// outside them every id is -1 (an empty row has rlo >= rhi)
    rlo: [u8; TH],
    rhi: [u8; TH],
    /// the chunks' records (to order equal depths by triangle index)
    ch: &'a [Bins<'a>],
    /// pixel box [x0, x1) x [y0, y1) in the frame
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
}

/// bucket `n` boxes (inclusive pixel bounds from `bx`, clamped to the frame) into tiles: `start[t]..start[t + 1]` of
/// `list` holds the indices of the boxes overlapping tile t, in index order. `need` is the list length required; when
/// it exceeds `list.len()` nothing was stored and the caller grows the list and calls again.
fn bucket(n: usize, bx: impl Fn(usize) -> [i32; 4], ntx: usize, nty: usize, start: &mut [u32], list: &mut [u32], need: &mut u32) {
    let nt = ntx * nty;
    start[..=nt].fill(0);
    let range = |i: usize| {
        let b = bx(i);
        ((b[0] as usize / TW).min(ntx - 1), (b[1] as usize / TW).min(ntx - 1), (b[2] as usize / TH).min(nty - 1), (b[3] as usize / TH).min(nty - 1))
    };
    for i in 0..n {
        let (a, b, c, d) = range(i);
        for ty in c..=d { for tx in a..=b { start[ty * ntx + tx + 1] += 1; } }
    }
    for t in 0..nt { start[t + 1] += start[t]; }
    *need = start[nt];
    if start[nt] as usize > list.len() { return; }
    // fill, advancing start[t] to the end of tile t's range, then shift back
    for i in 0..n {
        let (a, b, c, d) = range(i);
        for ty in c..=d { for tx in a..=b { let s = &mut start[ty * ntx + tx]; list[*s as usize] = i as u32; *s += 1; } }
    }
    for t in (1..=nt).rev() { start[t] = start[t - 1]; }
    start[0] = 0;
}

/// phase 2 for one tile: its triangles from every chunk in chunk order (depth and record id), the shading of the covered
/// pixels (each once, into the frame's colour), then the edge segments
pub fn draw_tile(cam: &Cam, chunks: &[Bins], fr: &mut Frame, tile: usize) {
    let (w, h) = (cam.w as usize, cam.h as usize);
    let (tx, ty) = (tile % cam.ntx as usize, tile / cam.ntx as usize);
    // nothing binned here (and no depth or ids to keep): the tile is background, without the depth and id arrays
    let edges = cam.flags & 2 != 0 && cam.flags & NO_EDGES == 0;
    if cam.flags & KEEP_DEPTH == 0 {
        let tris: u32 = if cam.flags & NO_TRIS == 0 { chunks.iter().map(|b| b.start[tile + 1] - b.start[tile]).sum() } else { 0 };
        let segs: u32 = if edges { chunks.iter().map(|b| b.sstart[tile + 1] - b.sstart[tile]).sum() } else { 0 };
        if tris == 0 && segs == 0 {
            if !fr.clean.is_empty() {
                if fr.clean[tile] != 0 { return; }
                fr.clean[tile] = 1;
            }
            fill_background(cam, (tx * TW, ((tx + 1) * TW).min(w), ty * TH, ((ty + 1) * TH).min(h)), fr);
            return;
        }
    }
    if !fr.clean.is_empty() { fr.clean[tile] = 0; }
    let mut t = Tile { depth: [0.0; TS * TH], id: [-1; TS * TH], bmin: [0.0; NBX * NBY], rlo: [u8::MAX; TH], rhi: [0; TH], ch: chunks, x0: tx * TW, x1: ((tx + 1) * TW).min(w), y0: ty * TH, y1: ((ty + 1) * TH).min(h) };
    let (nx, ny) = (t.x1 - t.x0, t.y1 - t.y0);
    if nx < TW || ny < TH {
        for y in 0..TH { for x in 0..TS { if x >= nx || y >= ny { t.depth[y * TS + x] = f32::MAX; } } }
        for by in 0..NBY { for bx in 0..NBX { if bx * BW >= nx || by * BW >= ny { t.bmin[by * NBX + bx] = f32::MAX; } } }
    }
    if cam.flags & NO_TRIS == 0 {
        // the chunks' lists are each ordered by the records' keys (nearest first): merged in that order, the nearest
        // triangles of the tile are drawn first and the blocks' least depths reject the ones behind them. The winner of a
        // pixel is the greatest depth, and of equal depths the lowest triangle index: the order does not matter.
        let n = chunks.len();
        assert!(n <= MAXCH);
        let (mut cur, mut end, mut head) = ([0usize; MAXCH], [0usize; MAXCH], [u32::MAX; MAXCH]);
        for (ci, b) in chunks.iter().enumerate() {
            cur[ci] = b.start[tile] as usize;
            end[ci] = b.start[tile + 1] as usize;
            if cur[ci] < end[ci] { head[ci] = b.rec[b.list[cur[ci]] as usize].key; }
        }
        loop {
            let (mut ci, mut best) = (0, u32::MAX);
            for (k, &h) in head[..n].iter().enumerate() { if h < best { ci = k; best = h; } }
            if best == u32::MAX { break; }
            let b = &chunks[ci];
            let ri = b.list[cur[ci]] as usize;
            tri(&b.rec[ri], ((ci as i32) << CHUNK_SHIFT) | ri as i32, &mut t);
            cur[ci] += 1;
            head[ci] = if cur[ci] < end[ci] { b.rec[b.list[cur[ci]] as usize].key } else { u32::MAX };
        }
    }
    if cam.flags & NO_SHADE == 0 { shade_tile(cam, chunks, &mut t, fr); } else { fill_background(cam, (t.x0, t.x1, t.y0, t.y1), fr); }
    if edges {
        if cam.flags & KEYED_EDGES == 0 {
            for b in chunks {
                for k in b.sstart[tile] as usize..b.sstart[tile + 1] as usize { draw_seg(&b.seg[b.slist[k] as usize], cam, &mut t, fr); }
            }
        } else {
            // the chunks' segment lists are each in ascending `order`: merged by it (the lower chunk first on equal keys, which
            // only one chunk has for one instance), so overlapping edges are drawn in the same order for any split
            let n = chunks.len();
            let (mut cur, mut end, mut head) = ([0usize; MAXCH], [0usize; MAXCH], [u32::MAX; MAXCH]);
            for (ci, b) in chunks.iter().enumerate() {
                cur[ci] = b.sstart[tile] as usize;
                end[ci] = b.sstart[tile + 1] as usize;
                if cur[ci] < end[ci] { head[ci] = b.seg[b.slist[cur[ci]] as usize].order; }
            }
            loop {
                // the chunk with the least head key, and the least key of the others: it draws until its keys pass that
                let (mut ci, mut best, mut second) = (usize::MAX, u32::MAX, u32::MAX);
                for (k, &h) in head[..n].iter().enumerate() {
                    if h < best { second = best; best = h; ci = k; } else if h < second { second = h; }
                }
                if ci == usize::MAX { break; }
                let b = &chunks[ci];
                loop {
                    draw_seg(&b.seg[b.slist[cur[ci]] as usize], cam, &mut t, fr);
                    cur[ci] += 1;
                    if cur[ci] >= end[ci] { head[ci] = u32::MAX; break; }
                    head[ci] = b.seg[b.slist[cur[ci]] as usize].order;
                    if head[ci] >= second { break; }
                }
            }
        }
    }
    if cam.flags & KEEP_DEPTH != 0 {
        for y in t.y0..t.y1 {
            for x in t.x0..t.x1 { fr.depth[y * w + x] = t.depth[(y - t.y0) * TS + x - t.x0]; fr.id[y * w + x] = t.id[(y - t.y0) * TS + x - t.x0]; }
        }
    }
}

/// some lane of `a` differs from `b` (`I4::any` looks at the sign bits: the difference and its negation are or-ed)
#[inline(always)]
fn differs(a: I4, b: I4) -> bool { let d = a.sub(b); d.or(I4::splat(0).sub(d)).any() }

/// the lesser, as one instruction (`f32::min` also handles NaN: depths are never NaN)
#[inline(always)]
fn fmin(a: f32, b: f32) -> f32 { if a < b { a } else { b } }

#[inline(always)]
fn clamp(z: f64, lo: f64, hi: f64) -> f64 {
    if z < lo { lo } else if z > hi { hi } else { z }
}

/// pixels [s, e) (tile-local indices) of one row: depth test; the winner's depth and record id are stored
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn span(t: &mut Tile, s: usize, e: usize, mut zz: f64, dzdx: f64, zlo: f64, zhi: f64, rid: i32, tid: u32) -> bool {
    let mut won = false;
    for o in s..e {
        // a near-degenerate triangle's snapped barycentrics can extrapolate: clamp to its vertex depths
        let zc = clamp(zz, zlo, zhi) as f32;
        if zc > t.depth[o] {
            t.depth[o] = zc;
            t.id[o] = rid;
            won = true;
        } else if zc == t.depth[o] && t.id[o] >= 0 && rec_of(t.ch, t.id[o]).tid > tid {
            t.id[o] = rid;
        }
        zz += dzdx;
    }
    won
}

/// the record a tile's id names
#[inline(always)]
fn rec_of<'a>(ch: &'a [Bins], id: i32) -> &'a Rec { &ch[(id >> CHUNK_SHIFT) as usize].rec[(id & ((1 << CHUNK_SHIFT) - 1)) as usize] }

/// equal depths in the lanes of `mask`: the lower triangle index wins (as if triangles were drawn in index order)
#[cold]
#[inline(never)]
fn tie_fix(ids: &mut [i32], ch: &[Bins], mask: I4, tid: u32, rid: i32) {
    let mut m = [0i32; 4];
    mask.store(&mut m);
    for i in 0..4 { if m[i] != 0 && ids[i] >= 0 && rec_of(ch, ids[i]).tid > tid { ids[i] = rid; } }
}

/// the least depth of the blocks [bx0, bx1] x [by0, by1] again
#[inline(always)]
fn refresh(t: &mut Tile, bx0: usize, bx1: usize, by0: usize, by1: usize) {
    for by in by0..=by1 {
        for bx in bx0..=bx1 {
            let mut m = F4::splat(f32::MAX);
            for r in 0..BW {
                let o = (by * BW + r) * TS + bx * BW;
                m = m.min(F4::load(&t.depth[o..o + 4])).min(F4::load(&t.depth[o + 4..o + 8]));
            }
            let a = m.to_array();
            t.bmin[by * NBX + bx] = fmin(fmin(a[0], a[1]), fmin(a[2], a[3]));
        }
    }
}

/// triangles whose snapped extent is below this many sixteenths of a pixel in both directions (16384 px) have per-pixel
/// and per-row steps of their edge functions below 2^22, so a tile's i32 edge functions cannot overflow (see `small`):
/// the rest take the f64 path
const SMALL: f64 = 262143.0;
const LIM: f64 = 1073741824.0;

/// a triangle with i32-exact edge functions (see `SMALL`) over the pixel box [xa, xb] x [ya, yb] of the tile: per row,
/// groups of four pixels tested together (coverage from the sign bits of the three edge functions, depth from the
/// plane); lanes past the box end fall in the row's padding or in pixels the triangle does not cover
#[inline(always)]
fn small(r: &Rec, rid: i32, xa: i64, xb: i64, ya: i64, yb: i64, t: &mut Tile) -> bool {
    let ([x0, x1, x2], [y0, y1, y2], [z0, z1, z2]) = (r.x, r.y, r.z);
    // edge k opposite vertex k: E increases by A per pixel in x and by B per row, in 1/256 px^2 (exact integers)
    let (a0, b0, a1, b1, a2, b2) = (((y1 - y2) * SUB) as i32, ((x2 - x1) * SUB) as i32, ((y2 - y0) * SUB) as i32, ((x0 - x2) * SUB) as i32, ((y0 - y1) * SUB) as i32, ((x1 - x0) * SUB) as i32);
    let tl = |dx: f64, dy: f64| if dy < 0.0 || (dy == 0.0 && dx > 0.0) { 0i32 } else { -1 };
    let (o0, o1, o2) = (tl(x2 - x1, y2 - y1), tl(x0 - x2, y0 - y2), tl(x1 - x0, y1 - y0));
    let px = xa as f64 * SUB + SUB / 2.0;
    let py = ya as f64 * SUB + SUB / 2.0;
    // the edge functions at the first pixel, exact in f64; their signs are all the coverage needs, and they change by
    // less than 2^29 over a tile, so values beyond 2^30 are clamped (the sign over the tile is that of the clamp)
    let (f0, f1, f2) = ((x2 - x1) * (py - y1) - (y2 - y1) * (px - x1), (x0 - x2) * (py - y2) - (y0 - y2) * (px - x2), (x1 - x0) * (py - y0) - (y1 - y0) * (px - x0));
    #[allow(clippy::manual_clamp)] // NaN -> -LIM, as before
    let cl = |f: f64, o: i32| f.max(-LIM).min(LIM) as i32 + o;
    let (mut e0, mut e1, mut e2) = (cl(f0, o0), cl(f1, o1), cl(f2, o2));
    // no pixel of the box is covered when, for some edge, even the box corner where its function is greatest is outside
    // (the functions are linear in x and y): a triangle that only crosses the tile's bounding box costs no row loop
    let (bx, by) = ((xb - xa), (yb - ya));
    let far = |e: i32, a: i32, b: i32| e as i64 + (a.max(0) as i64) * bx + (b.max(0) as i64) * by;
    if far(e0, a0, b0) < 0 || far(e1, a1, b1) < 0 || far(e2, a2, b2) < 0 { return false; }
    let inv = 1.0 / r.area;
    let (z0u, z1u, z2u) = (z0 * inv, z1 * inv, z2 * inv);
    let dzdx = a0 as f64 * z0u + a1 as f64 * z1u + a2 as f64 * z2u;
    let dzdy = b0 as f64 * z0u + b1 as f64 * z1u + b2 as f64 * z2u;
    // depth from the unbiased edge values (the fill-rule bias is not geometry) at the first pixel of the first row
    let mut zrow = f0 * z0u + f1 * z1u + f2 * z2u;
    let (zlo, zhi) = (F4::splat(min3(z0, z1, z2) as f32), F4::splat(max3(z0, z1, z2) as f32));
    let dz = dzdx as f32;
    let lanes = I4::new(0, 1, 2, 3);
    let (la0, la1, la2) = (I4::new(0, a0, 2 * a0, 3 * a0), I4::new(0, a1, 2 * a1, 3 * a1), I4::new(0, a2, 2 * a2, 3 * a2));
    let (st0, st1, st2) = (I4::splat(4 * a0), I4::splat(4 * a1), I4::splat(4 * a2));
    let (lz, stz) = (lanes.to_f32() * F4::splat(dz), F4::splat(4.0 * dz));
    let ridv = I4::splat(rid);
    let (ones, ch) = (I4::splat(-1), t.ch);
    let mut won = I4::splat(0);
    let nx = (xb - xa + 1) as i32;
    // the covered interval of a row from the edges' slopes (in f32: widened by a pixel, the exact test below decides)
    let inv = |a: i32| if a != 0 { 1.0 / a as f32 } else { 0.0 };
    let (ia0, ia1, ia2) = (inv(a0), inv(a1), inv(a2));
    let (p0, p1, p2, n0, n1, n2) = (a0 > 0, a1 > 0, a2 > 0, a0 < 0, a1 < 0, a2 < 0);
    for yy in ya..=yb {
        let row = (yy as usize - t.y0) * TS + xa as usize - t.x0;
        // branch-free: the edges with a > 0 raise the interval's start, those with a < 0 lower its end, a row of an edge
        // with a = 0 and e < 0 is empty
        let (mut lo, mut hi) = (0i32, nx - 1);
        if nx > 8 {
            for (e, ia, pos, neg) in [(e0, ia0, p0, n0), (e1, ia1, p1, n1), (e2, ia2, p2, n2)] {
                #[allow(clippy::manual_clamp)] // NaN -> -1e6, as before
                let q = (-(e as f32) * ia).max(-1e6).min(1e6) as i32;
                lo = lo.max(if pos { q - 1 } else { i32::MIN });
                hi = hi.min(if neg { q + 1 } else { i32::MAX });
                hi = if !pos & !neg & (e < 0) { -1 } else { hi };
            }
        }
        if lo <= hi {
            let (g0, g1) = (lo / 4, hi / 4);
            let ngroups = (g1 - g0 + 1) as usize;
            let s0 = 4 * g0;
            let (ry, xl) = (yy as usize - t.y0, xa as usize - t.x0 + s0 as usize);
            t.rlo[ry] = t.rlo[ry].min(xl as u8);
            t.rhi[ry] = t.rhi[ry].max((xl + 4 * ngroups) as u8);
            let (mut c0, mut c1, mut c2) = (I4::splat(e0 + a0 * s0) + la0, I4::splat(e1 + a1 * s0) + la1, I4::splat(e2 + a2 * s0) + la2);
            let mut zv = F4::splat((zrow + dzdx * s0 as f64) as f32) + lz;
            let base = row + s0 as usize;
            // the groups stay inside the tile's arrays: base + 4 ngroups <= (row + 1) TS (row padding), asserted once
            assert!(base + 4 * ngroups <= t.depth.len());
            let (dp, ip) = (t.depth.as_mut_ptr(), t.id.as_mut_ptr());
            for g in 0..ngroups {
                let o = base + 4 * g;
                // all ones where a pixel is NOT covered (some edge function negative)
                let out = (c0.or(c1).or(c2)).sra31();
                let z = zv.max(zlo).min(zhi);
                // SAFETY: o + 4 <= base + 4 ngroups <= depth.len() = id.len() (asserted above)
                unsafe {
                    let d = F4::loadp(dp.add(o));
                    let gt = z.gt(d);
                    let win = out.andnot(gt);
                    let tie = out.andnot(gt.or(d.gt(z)).andnot(ones));
                    win.select(z.bits(), d.bits()).bits().storep(dp.add(o));
                    win.select(ridv, I4::loadp(ip.add(o))).storep(ip.add(o));
                    won = won.or(win);
                    if tie.any() { tie_fix(core::slice::from_raw_parts_mut(ip.add(o), 4), ch, tie, r.tid, rid); }
                }
                c0 = c0 + st0;
                c1 = c1 + st1;
                c2 = c2 + st2;
                zv = zv + stz;
            }
        }
        e0 += b0;
        e1 += b1;
        e2 += b2;
        zrow += dzdy;
    }
    won.any()
}

/// an upper bound of the depths (1/z) triangle `r` gives the pixels [minx, maxx] x [miny, maxy]: its plane's greatest
/// value over the box (the plane is linear, so at a corner), at most the greatest vertex depth, raised by a relative
/// margin far above the rounding of the depths the rows compute
#[inline(always)]
fn plane_max(r: &Rec, minx: i64, maxx: i64, miny: i64, maxy: i64) -> f32 {
    let ([x0, x1, x2], [y0, y1, y2], [z0, z1, z2]) = (r.x, r.y, r.z);
    let (px, py) = (minx as f64 * SUB + SUB / 2.0, miny as f64 * SUB + SUB / 2.0);
    let (f0, f1, f2) = ((x2 - x1) * (py - y1) - (y2 - y1) * (px - x1), (x0 - x2) * (py - y2) - (y0 - y2) * (px - x2), (x1 - x0) * (py - y0) - (y1 - y0) * (px - x0));
    let inv = 1.0 / r.area;
    let (z0u, z1u, z2u) = (z0 * inv, z1 * inv, z2 * inv);
    let dzdx = ((y1 - y2) * z0u + (y2 - y0) * z1u + (y0 - y1) * z2u) * SUB;
    let dzdy = ((x2 - x1) * z0u + (x0 - x2) * z1u + (x1 - x0) * z2u) * SUB;
    let zm = f0 * z0u + f1 * z1u + f2 * z2u + dzdx.max(0.0) * (maxx - minx) as f64 + dzdy.max(0.0) * (maxy - miny) as f64;
    let zhi = max3(z0, z1, z2);
    (zm.min(zhi) * (1.0 + 1e-4) + 1e-9) as f32
}

/// one counter-clockwise triangle in 1/16-pixel integer coordinates, clipped to the tile: triangles of moderate size
/// by `small`, huge ones by spans from f64 edge functions with a top-left rule
#[inline(always)]
fn tri(r: &Rec, rid: i32, t: &mut Tile) {
    let ([x0, x1, x2], [y0, y1, y2], [z0, z1, z2]) = (r.x, r.y, r.z);
    let (minx, maxx) = ((r.minx as i64).max(t.x0 as i64), (r.maxx as i64).min(t.x1 as i64 - 1));
    let (miny, maxy) = ((r.miny as i64).max(t.y0 as i64), (r.maxy as i64).min(t.y1 as i64 - 1));
    if minx > maxx || miny > maxy { return; }
    // behind everything in the blocks it can reach: no pixel can take it (a pixel changes only to a greater depth, and
    // the triangle's depths are at most its greatest vertex depth)
    let zmax = max3(z0, z1, z2) as f32;
    let (bx0, bx1) = (((minx - t.x0 as i64) as usize) / BW, ((maxx - t.x0 as i64) as usize) / BW);
    let (by0, by1) = (((miny - t.y0 as i64) as usize) / BW, ((maxy - t.y0 as i64) as usize) / BW);
    // (an uncovered pixel in reach, depth 0, settles it: nothing can be rejected)
    let mut least = f32::MAX;
    'blocks: for by in by0..=by1 { for bx in bx0..=bx1 { least = fmin(least, t.bmin[by * NBX + bx]); if least <= 0.0 { break 'blocks; } } }
    if zmax <= least { return; }
    // some depth is there: the triangle's own plane over the box it can cover (a bound; the margin covers the rounding
    // of the f32 depths computed per pixel) is tighter for a triangle that is steep in depth
    if least > 0.0 && plane_max(r, minx, maxx, miny, maxy) <= least { return; }
    if max3(x0, x1, x2) - min3(x0, x1, x2) < SMALL && max3(y0, y1, y2) - min3(y0, y1, y2) < SMALL {
        if small(r, rid, minx, maxx, miny, maxy, t) { refresh(t, bx0, bx1, by0, by1); }
        return;
    }
    let mut won = false;
    // edge k opposite vertex k: E increases by A per pixel in x and by B per row
    let (a0, b0, a1, b1, a2, b2) = ((y1 - y2) * SUB, (x2 - x1) * SUB, (y2 - y0) * SUB, (x0 - x2) * SUB, (y0 - y1) * SUB, (x1 - x0) * SUB);
    // top-left rule: on an edge that is neither top nor left the boundary is outside (bias -1 on exact integers)
    let tl = |dx: f64, dy: f64| if dy < 0.0 || (dy == 0.0 && dx > 0.0) { 0.0 } else { -1.0 };
    let (o0, o1, o2) = (tl(x2 - x1, y2 - y1), tl(x0 - x2, y0 - y2), tl(x1 - x0, y1 - y0));
    let px = minx as f64 * SUB + SUB / 2.0;
    let py = miny as f64 * SUB + SUB / 2.0;
    let mut r0 = (x2 - x1) * (py - y1) - (y2 - y1) * (px - x1) + o0;
    let mut r1 = (x0 - x2) * (py - y2) - (y0 - y2) * (px - x2) + o1;
    let mut r2 = (x1 - x0) * (py - y0) - (y1 - y0) * (px - x0) + o2;
    let inv = 1.0 / r.area;
    let (z0u, z1u, z2u) = (z0 * inv, z1 * inv, z2 * inv);
    let dzdx = a0 * z0u + a1 * z1u + a2 * z2u;
    let (zlo, zhi) = (min3(z0, z1, z2), max3(z0, z1, z2));
    // depth from the unbiased edge values (the fill-rule bias is not geometry)
    let depth_at = |e0: f64, e1: f64, e2: f64| (e0 - o0) * z0u + (e1 - o1) * z1u + (e2 - o2) * z2u;
    // span ends from the reciprocal slopes (approximate; made exact by the widen-and-shrink below)
    let inva = |a: f64| if a != 0.0 { 1.0 / a } else { 0.0 };
    let (i0, i1, i2) = (inva(a0), inva(a1), inva(a2));
    let inside = |r0: f64, r1: f64, r2: f64, i: i64| {
        let i = i as f64;
        (r0 + a0 * i >= 0.0) & (r1 + a1 * i >= 0.0) & (r2 + a2 * i >= 0.0)
    };
    for yy in miny..=maxy {
        let (mut xs, mut xe) = (minx, maxx);
        let mut skip = false;
        for (r, a, ia) in [(r0, a0, i0), (r1, a1, i1), (r2, a2, i2)] {
            // truncation is within one pixel of floor/ceil: the widen-and-shrink below makes the ends exact
            #[allow(clippy::manual_clamp)] // NaN -> -1e15, as before
            let q = (-r * ia).max(-1e15).min(1e15) as i64;
            if a > 0.0 { xs = xs.max(minx + q); } else if a < 0.0 { xe = xe.min(minx + q); } else if r < 0.0 { skip = true; }
        }
        if !skip {
            // the products may round and truncate either way: widen by one pixel, then shrink with the exact test
            xs = (xs - 1).max(minx);
            xe = (xe + 1).min(maxx);
            while xs <= xe && !inside(r0, r1, r2, xs - minx) { xs += 1; }
            while xe >= xs && !inside(r0, r1, r2, xe - minx) { xe -= 1; }
            if xs <= xe {
                let i = (xs - minx) as f64;
                let ry = yy as usize - t.y0;
                // tile-relative offsets: the row start alone (ry * TS - x0) can dip below zero when ry is 0
                let row = ry * TS;
                t.rlo[ry] = t.rlo[ry].min((xs - t.x0 as i64) as u8);
                t.rhi[ry] = t.rhi[ry].max((xe + 1 - t.x0 as i64) as u8);
                won |= span(t, row + (xs as usize - t.x0), row + (xe as usize - t.x0) + 1, depth_at(r0 + a0 * i, r1 + a1 * i, r2 + a2 * i), dzdx, zlo, zhi, rid, r.tid);
            }
        }
        r0 += b0;
        r1 += b1;
        r2 += b2;
    }
    if won { refresh(t, bx0, bx1, by0, by1); }
}

// ---- shading

/// per-frame constants of the shading
pub struct Shade {
    pub light: [f32; 3],
    pub ambient: f32,
    pub spec: f32,
    pub shine: u32,
    /// pixel -> view-ray slope, and the principal point
    pub inv_f: f32,
    pub cx: f32,
    pub cy: f32,
}

impl Shade {
    pub fn new(cam: &Cam) -> Shade {
        let lk = &cam.look;
        Shade { light: lk.light, ambient: lk.ambient, spec: lk.spec, shine: lk.shine, inv_f: (1.0 / cam.f) as f32, cx: (cam.w as f64 / 2.0) as f32, cy: (cam.h as f64 / 2.0) as f32 }
    }
}

/// the lit colour of four pixels: the normal direction `n` (any length) and the pixel's view ray `d` = (dx, dy, -1)
/// (unnormalized), as the WebGL fragment shader: two-sided, ambient + diffuse, Blinn-Phong highlight with the half
/// vector between the light and the direction to the eye; returns the three channels (unclamped)
#[inline(always)]
pub fn light4(s: &Shade, n: [F4; 3], dx: F4, dy: F4, base: [f32; 3]) -> [F4; 3] {
    let l = s.light;
    let a = n[0] * F4::splat(l[0]) + n[1] * F4::splat(l[1]) + n[2] * F4::splat(l[2]);
    // b = -n . d ; n . v = b / (|d| |n|)
    let b = n[2] - n[0] * dx - n[1] * dy;
    let rn = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).rsqrt();
    let rd = (F4::splat(1.0) + dx * dx + dy * dy).rsqrt();
    // l . v = -(l . d) / |d|; |l + v|^2 = 2 + 2 l . v
    let lv = (F4::splat(l[2]) - dx * F4::splat(l[0]) - dy * F4::splat(l[1])) * rd;
    let rh = (F4::splat(2.0) + lv + lv).rsqrt();
    // two-sided: the normal faces the eye
    let sg = F4::splat(0.0).gt(b).select(F4::splat(-1.0).bits(), F4::splat(1.0).bits()).bits();
    let ndl = sg * a * rn;
    let ndh = sg * (a + b * rd) * rn * rh;
    let diff = F4::splat(s.ambient) + F4::splat(1.0 - s.ambient) * ndl.max(F4::splat(0.0));
    // (n.h)^shine by squaring
    let mut p = ndh.max(F4::splat(0.0));
    let mut acc = F4::splat(1.0);
    let mut e = s.shine;
    while e > 0 {
        if e & 1 != 0 { acc = acc * p; }
        e >>= 1;
        if e > 0 { p = p * p; }
    }
    let h = F4::splat(s.spec) * acc;
    [F4::splat(base[0]) * diff + h, F4::splat(base[1]) * diff + h, F4::splat(base[2]) * diff + h]
}

/// `light4` for a constant unit normal `n` (a planar face): the normal's own terms are scalars
#[inline(always)]
pub fn light4_flat(s: &Shade, n: [f32; 3], dx: F4, dy: F4, base: [f32; 3]) -> [F4; 3] {
    let l = s.light;
    let a = n[0] * l[0] + n[1] * l[1] + n[2] * l[2];
    let b = F4::splat(n[2]) - dx * F4::splat(n[0]) - dy * F4::splat(n[1]);
    let rd = (F4::splat(1.0) + dx * dx + dy * dy).rsqrt();
    let lv = (F4::splat(l[2]) - dx * F4::splat(l[0]) - dy * F4::splat(l[1])) * rd;
    let rh = (F4::splat(2.0) + lv + lv).rsqrt();
    let sg = F4::splat(0.0).gt(b).select(F4::splat(-1.0).bits(), F4::splat(1.0).bits()).bits();
    let ndl = sg * F4::splat(a);
    let ndh = sg * (F4::splat(a) + b * rd) * rh;
    let diff = F4::splat(s.ambient) + F4::splat(1.0 - s.ambient) * ndl.max(F4::splat(0.0));
    let mut p = ndh.max(F4::splat(0.0));
    let mut acc = F4::splat(1.0);
    let mut e = s.shine;
    while e > 0 {
        if e & 1 != 0 { acc = acc * p; }
        e >>= 1;
        if e > 0 { p = p * p; }
    }
    let h = F4::splat(s.spec) * acc;
    [F4::splat(base[0]) * diff + h, F4::splat(base[1]) * diff + h, F4::splat(base[2]) * diff + h]
}

// NaN gives 0 here; `clamp` would pass it through
#[allow(clippy::manual_clamp)]
#[inline(always)]
pub fn byte(x: f32) -> u32 { (x.max(0.0).min(1.0) * 255.0 + 0.5) as u32 }

/// four channels 0..1 to packed opaque colours
#[inline(always)]
fn pack4(c: [F4; 3]) -> I4 {
    let q = |v: F4| (v.max(F4::splat(0.0)).min(F4::splat(1.0)) * F4::splat(255.0) + F4::splat(0.5)).to_i32();
    q(c[0]).or(q(c[1]).shl8()).or(q(c[2]).shl16()).or(I4::splat(0xff00_0000u32 as i32))
}

/// the graduated background colour of row y (top colour at the top)
fn background(cam: &Cam, y: usize) -> u32 {
    let lk = &cam.look;
    let t = 1.0 - (y as f32 + 0.5) / cam.h as f32;
    0xff00_0000 | byte(lk.bottom[0] + (lk.top[0] - lk.bottom[0]) * t) | byte(lk.bottom[1] + (lk.top[1] - lk.bottom[1]) * t) << 8 | byte(lk.bottom[2] + (lk.top[2] - lk.bottom[2]) * t) << 16
}

/// the background over the pixel box (x0, x1, y0, y1)
fn fill_background(cam: &Cam, (x0, x1, y0, y1): (usize, usize, usize, usize), fr: &mut Frame) {
    let w = cam.w as usize;
    for y in y0..y1 { fr.color[y * w + x0..y * w + x1].fill(background(cam, y)); }
}

/// shade the covered pixels of a tile from their records (and set each pixel's id to the triangle's); the uncovered
/// ones get the background gradient
fn shade_tile(cam: &Cam, chunks: &[Bins], t: &mut Tile, fr: &mut Frame) {
    let w = cam.w as usize;
    let sh = Shade::new(cam);
    let nx = t.x1 - t.x0;
    let (mut nk, mut nv) = ([-1i32; 64], [[0f32; 3]; 64]);
    for y in t.y0..t.y1 {
        let (row, lrow) = (y * w + t.x0, (y - t.y0) * TS);
        let bg = background(cam, y);
        // only the pixels a triangle may have touched can be covered: the rest of the row is background
        let (lo, hi) = (t.rlo[y - t.y0] as usize, (t.rhi[y - t.y0] as usize).min(nx));
        if lo >= hi {
            fr.color[row..row + nx].fill(bg);
            continue;
        }
        fr.color[row..row + lo].fill(bg);
        fr.color[row + hi..row + nx].fill(bg);
        let dy = F4::splat(-((y as f32 + 0.5) - sh.cy) * sh.inv_f);
        let mut x = lo;
        while x < hi {
            let rid = t.id[lrow + x];
            let mut e = x + 1;
            // four ids at a time (the row's padding keeps the loads inside it), then singly up to the tile's width
            let ridv = I4::splat(rid);
            while e + 4 <= hi && !differs(I4::load(&t.id[lrow + e..lrow + e + 4]), ridv) { e += 4; }
            while e < hi && t.id[lrow + e] == rid { e += 1; }
            if rid < 0 {
                fr.color[row + x..row + e].fill(bg);
                x = e;
                continue;
            }
            let r = &chunks[(rid >> CHUNK_SHIFT) as usize].rec[(rid & ((1 << CHUNK_SHIFT) - 1)) as usize];
            let base = [(r.rgb & 255) as f32 / 255.0, (r.rgb >> 8 & 255) as f32 / 255.0, (r.rgb >> 16 & 255) as f32 / 255.0];
            let yi = (y as i32 - r.miny) as f32;
            let c0 = [r.pl[0] + r.pl[2] * yi, r.pl[3] + r.pl[5] * yi, r.pl[6] + r.pl[8] * yi];
            let (gx, gy, gz) = (r.pl[1], r.pl[4], r.pl[7]);
            // a planar triangle's unit normal: a square root per triangle, kept for the triangle's next rows in the tile
            let flat_n = if r.flat != 0 {
                let slot = (rid as u32).wrapping_mul(0x9E37_79B1) as usize >> 26;
                if nk[slot] != rid {
                    let (nx, ny, nz) = (r.pl[0], r.pl[3], r.pl[6]);
                    let il = 1.0 / crate::own_sqrt((nx * nx + ny * ny + nz * nz) as f64) as f32;
                    nk[slot] = rid;
                    nv[slot] = [nx * il, ny * il, nz * il];
                }
                Some(nv[slot])
            } else { None };
            let mut p = x;
            while p < e {
                let k = (e - p).min(4);
                let px = t.x0 + p;
                let lane = F4::new(0.0, 1.0, 2.0, 3.0);
                let dx = (F4::splat(px as f32 + 0.5 - sh.cx) + lane) * F4::splat(sh.inv_f);
                let c = if let Some(n) = flat_n {
                    light4_flat(&sh, n, dx, dy, base)
                } else {
                    let xi = F4::splat((px as i32 - r.minx) as f32) + lane;
                    let n = [F4::splat(c0[0]) + F4::splat(gx) * xi, F4::splat(c0[1]) + F4::splat(gy) * xi, F4::splat(c0[2]) + F4::splat(gz) * xi];
                    light4(&sh, n, dx, dy, base)
                };
                let px4 = pack4(c);
                if k == 4 {
                    let out = &mut fr.color[row + p..row + p + 4];
                    // SAFETY: four writable u32 (the slice is four long)
                    unsafe { px4.storep(out.as_mut_ptr() as *mut i32) };
                } else {
                    let mut a = [0i32; 4];
                    px4.store(&mut a);
                    for i in 0..k { fr.color[row + p + i] = a[i] as u32; }
                }
                p += 4;
            }
            // the ids become the triangles' (for picking and tests)
            for i in x..e { t.id[lrow + i] = r.tid as i32; }
            x = e;
        }
    }
}

// ---- edges

/// view-space position of a world point (z = distance in front of the eye)
#[inline(always)]
fn view(cam: &Cam, p: &[f32]) -> (f64, f64, f64) {
    let (r, t) = (&cam.r, &cam.t);
    let (x, y, z) = (p[0] as f64, p[1] as f64, p[2] as f64);
    (r[0] * x + r[1] * y + r[2] * z + t[0], r[3] * x + r[4] * y + r[5] * z + t[1], -(r[6] * x + r[7] * y + r[8] * z + t[2]))
}

/// the bounding spheres of the edges (words 4..8 of each `EW`): the centre of the points' box, the half diagonal (plus
/// the rounding of the f32 centre) as radius
pub fn edge_bounds(p: &[f32], e: &mut [u32]) {
    for w in e.as_chunks_mut::<EW>().0 {
        let (first, n) = (w[0] as usize, w[1] as usize);
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for q in p[3 * first..3 * (first + n)].as_chunks::<3>().0 { for k in 0..3 { lo[k] = lo[k].min(q[k]); hi[k] = hi[k].max(q[k]); } }
        if n == 0 { w[4..8].fill(0); continue; }
        let c: [f32; 3] = [0, 1, 2].map(|k| 0.5 * (lo[k] + hi[k]));
        let half = (0..3).map(|k| { let d = 0.5 * (hi[k] as f64 - lo[k] as f64); d * d }).sum::<f64>();
        let rad = crate::own_sqrt(half) + 2e-7 * (c[0].abs() + c[1].abs() + c[2].abs()) as f64 + 1e-30;
        for k in 0..3 { w[4 + k] = c[k].to_bits(); }
        w[7] = (rad as f32).next_up().to_bits();
    }
}

/// phase 1 for edges [e0, e1): clip each polyline segment to the near plane, project, and bin it into the tiles it
/// overlaps (call after `bin`). Smooth (tangent) edges are skipped when the look hides them, else their colour is
/// mixed `look.smooth` of the way to the edge colour.
pub fn bin_edges(es: &Edges, cam: &Cam, b: &mut Bins, e0: usize, e1: usize) {
    let mut nr = 0usize;
    edges_into(es, &[], Paint::NONE, cam, 1.0, 0, b.seg, e0, e1, &mut nr);
    finish_edges(cam, b, nr);
}

/// the segments of edges [e0, e1) of one part appended to `seg` from index `nr0` (segments beyond `seg.len()` are only
/// counted: `finish_edges` reports them). `cam` places the part's coordinates in the view and `s` is its uniform scale (see
/// `View`). With `ef` (the face of each edge, part-local) the colours come from the palette (`Paint`), else from the edge words.
#[allow(clippy::too_many_arguments)]
pub fn edges_into(es: &Edges, ef: &[u32], paint: Paint, cam: &Cam, s: f64, order: u32, seg: &mut [Seg], e0: usize, e1: usize, nr0: &mut usize) {
    let (cxs, cys) = (cam.w as f64 / 2.0, cam.h as f64 / 2.0);
    let (wf, hf) = (cam.w as f32, cam.h as f32);
    let mut nr = *nr0;
    let look = &cam.look;
    for e in e0..e1 {
        let w = &es.e[EW * e..EW * e + EW];
        let (first, n, kind) = (w[0] as usize, w[1] as usize, w[2]);
        let base = if ef.is_empty() { w[3] } else { paint.pal[2 * (paint.face0 + ef[e]) as usize + 1] };
        let mix = if kind == 1 { look.smooth } else { 1.0 };
        if mix <= 0.0 || n < 2 { continue; }
        // the sphere alone decides edges wholly behind the eye, off screen, or under a pixel across (the chord rule below
        // draws one pixel for anything shorter); the bound on the sphere's screen radius is f r sqrt(1 + (x^2 + y^2) / z^2)
        // / (z - r) (a point at most r from the centre is at least z - r deep and moves by at most r sqrt(1 + ..) / z * f)
        let (c, rad) = (view(cam, &[f32::from_bits(w[4]), f32::from_bits(w[5]), f32::from_bits(w[6])]), f32::from_bits(w[7]) as f64 * s);
        if c.2 + rad <= NEAR { continue; }
        if c.2 - rad > NEAR {
            let q = 1.0 + (c.0 * c.0 + c.1 * c.1) / (c.2 * c.2);
            let (sx, sy) = (cxs + cam.f * c.0 / c.2, cys - cam.f * c.1 / c.2);
            // rp^2 without the root, good to 1e-15 relative: the root is taken only where it can decide (rp within 1e-9 of half
            // a pixel, or a centre outside the frame, where rp is the margin)
            let (fr, dz) = (cam.f * rad, c.2 - rad);
            let rp2 = fr * fr * q / (dz * dz);
            if rp2 < 0.25 * (1.0 - 1e-9) { continue; }
            if !(rp2 > 0.25 * (1.0 + 1e-9) && sx >= 0.0 && sx <= cam.w as f64 && sy >= 0.0 && sy <= cam.h as f64) {
                let rp = cam.f * rad * crate::own_sqrt(q) / dz;
                if 2.0 * rp < 1.0 || sx + rp < 0.0 || sx - rp > cam.w as f64 || sy + rp < 0.0 || sy - rp > cam.h as f64 { continue; }
            }
        }
        let col = |q: usize| { let c = ((base >> (8 * q)) & 255) as f32 / 255.0; byte(c + (look.edge[q] - c) * mix) };
        let rgb = 0xff00_0000 | col(0) | col(1) << 8 | col(2) << 16;
        let mut prev = view(cam, &es.p[3 * first..3 * first + 3]);
        // consecutive segments are merged until the chord is a pixel long (shorter pieces draw the same pixels): the
        // pending segment runs from `anchor` to `last`
        let mut pend: Option<([f32; 3], [f32; 3])> = None;
        let mut emit = |nr: &mut usize, a: [f32; 3], l: [f32; 3]| {
            if a[0] == l[0] && a[1] == l[1] { return; }
            if *nr < seg.len() { seg[*nr] = Seg { x: [a[0], l[0]], y: [a[1], l[1]], z: [a[2], l[2]], rgb, order }; }
            *nr += 1;
        };
        for i in 1..n {
            let cur = view(cam, &es.p[3 * (first + i)..3 * (first + i) + 3]);
            let (mut p, mut q) = (prev, cur);
            prev = cur;
            // near plane z > NEAR
            if p.2 <= NEAR && q.2 <= NEAR { if let Some((a, l)) = pend.take() { emit(&mut nr, a, l); } continue; }
            if p.2 <= NEAR { let s = (NEAR - p.2) / (q.2 - p.2); p = (p.0 + s * (q.0 - p.0), p.1 + s * (q.1 - p.1), NEAR); }
            if q.2 <= NEAR { let s = (NEAR - q.2) / (p.2 - q.2); q = (q.0 + s * (p.0 - q.0), q.1 + s * (p.1 - q.1), NEAR); }
            let (sp, sq) = (cam.f / p.2, cam.f / q.2);
            let ps = [(cxs + sp * p.0) as f32, (cys - sp * p.1) as f32, (1.0 / p.2) as f32];
            let qs = [(cxs + sq * q.0) as f32, (cys - sq * q.1) as f32, (1.0 / q.2) as f32];
            // far outside the frame: nothing to draw (and a gap in the chain)
            if ps[0].max(qs[0]) < 0.0 || ps[0].min(qs[0]) > wf || ps[1].max(qs[1]) < 0.0 || ps[1].min(qs[1]) > hf {
                if let Some((a, l)) = pend.take() { emit(&mut nr, a, l); }
                continue;
            }
            match pend {
                Some((a, l)) if l == ps => {
                    let (dx, dy) = (qs[0] - a[0], qs[1] - a[1]);
                    if dx * dx + dy * dy >= 1.0 { emit(&mut nr, a, qs); pend = Some((qs, qs)); } else { pend = Some((a, qs)); }
                }
                _ => {
                    if let Some((a, l)) = pend.take() { emit(&mut nr, a, l); }
                    let (dx, dy) = (qs[0] - ps[0], qs[1] - ps[1]);
                    if dx * dx + dy * dy >= 1.0 { emit(&mut nr, ps, qs); pend = Some((qs, qs)); } else { pend = Some((ps, qs)); }
                }
            }
        }
        if let Some((a, l)) = pend.take() { emit(&mut nr, a, l); }
    }
    *nr0 = nr;
}

/// bucket the `nr` segments written by `edges_into` into tiles
pub fn finish_edges(cam: &Cam, b: &mut Bins, nr: usize) {
    let (ntx, nty) = (cam.ntx as usize, cam.nty as usize);
    let (wm, hm) = (cam.w as i32 - 1, cam.h as i32 - 1);
    let seg = &*b.seg;
    if nr > seg.len() {
        *b.sneed = nr as u32 | OVER;
        return;
    }
    let boxf = |i: usize| { let s = &seg[i]; [(s.x[0].min(s.x[1]).max(0.0) as i32).min(wm), (s.x[0].max(s.x[1]).max(0.0) as i32).min(wm), (s.y[0].min(s.y[1]).max(0.0) as i32).min(hm), (s.y[0].max(s.y[1]).max(0.0) as i32).min(hm)] };
    bucket(nr, boxf, ntx, nty, b.sstart, b.slist, b.sneed);
}

/// How much the surface depth (1/z) changes across one pixel at (lx, ly) of the tile: per axis the smaller of the two
/// neighbours' differences (a step to another surface shows on one side only, a slope on both), the larger axis. An edge
/// lies on the surface somewhere within the pixel, and where the surface is seen at a grazing angle (a silhouette, a
/// fillet's tangent edge) its depth moves by this much between the pixel's centre and the edge, far more than `look.bias`.
/// Neighbours outside the tile, outside the frame or without a surface are not used.
#[inline(always)]
fn depth_slope(t: &Tile, lx: usize, ly: usize, d: f32, nx: i64, ny: i64) -> f32 {
    if d <= 0.0 || d >= f32::MAX { return 0.0; }
    // the difference to a neighbour's depth; none (no surface there) is f32::MAX
    let diff = |n: f32| if n <= 0.0 || n >= f32::MAX { f32::MAX } else { (n - d).abs() };
    let axis = |a: f32, b: f32| { let m = if a < b { a } else { b }; if m == f32::MAX { 0.0 } else { m } };
    let (sx, sy) = if lx > 0 && ly > 0 && (lx as i64) + 1 < nx && (ly as i64) + 1 < ny {
        // all four neighbours are in the tile
        let i = ly * TS + lx;
        (axis(diff(t.depth[i - 1]), diff(t.depth[i + 1])), axis(diff(t.depth[i - TS]), diff(t.depth[i + TS])))
    } else {
        let at = |dx: i64, dy: i64| -> f32 {
            let (x, y) = (lx as i64 + dx, ly as i64 + dy);
            if x < 0 || y < 0 || x >= nx || y >= ny { return f32::MAX; }
            diff(t.depth[y as usize * TS + x as usize])
        };
        (axis(at(-1, 0), at(1, 0)), axis(at(0, -1), at(0, 1)))
    };
    if sx > sy { sx } else { sy }
}

/// draw a segment one pixel wide into the tile: stepping along the major axis, depth-tested against the surface with
/// `look.bias` of slack (an edge lies on its faces: the tessellated surface may pass in front of it by up to the chord)
fn draw_seg(s: &Seg, cam: &Cam, t: &mut Tile, fr: &mut Frame) {
    let w = cam.w as usize;
    let bias = cam.look.bias;
    let (dx, dy) = (s.x[1] - s.x[0], s.y[1] - s.y[0]);
    let (x0t, x1t, y0t, y1t) = (t.x0 as i64, t.x1 as i64, t.y0 as i64, t.y1 as i64);
    let mut put = |x: i64, y: i64, z: f32| {
        if x < x0t || x >= x1t || y < y0t || y >= y1t { return; }
        let (lx, ly) = ((x - x0t) as usize, (y - y0t) as usize);
        let d = t.depth[ly * TS + lx];
        // the slope is never negative: where the biased depth passes alone, it is not needed
        let lim = z * (1.0 + bias * d);
        if lim >= d || lim + depth_slope(t, lx, ly, d, x1t - x0t, y1t - y0t) >= d { fr.color[y as usize * w + x as usize] = s.rgb; }
    };
    if dx.abs() >= dy.abs() {
        let (lo, hi) = if s.x[0] <= s.x[1] { (0, 1) } else { (1, 0) };
        let (xl, xh) = (s.x[lo], s.x[hi]);
        let (xa, xb) = (fceil(xl - 0.5).max(x0t as f32) as i64, ffloor(xh - 0.5).min(x1t as f32 - 1.0) as i64);
        let inv = 1.0 / (xh - xl);
        for xi in xa..=xb {
            let k = (xi as f32 + 0.5 - xl) * inv;
            let y = s.y[lo] + k * (s.y[hi] - s.y[lo]);
            put(xi, ffloor(y) as i64, s.z[lo] + k * (s.z[hi] - s.z[lo]));
        }
    } else {
        let (lo, hi) = if s.y[0] <= s.y[1] { (0, 1) } else { (1, 0) };
        let (yl, yh) = (s.y[lo], s.y[hi]);
        let (ya, yb) = (fceil(yl - 0.5).max(y0t as f32) as i64, ffloor(yh - 0.5).min(y1t as f32 - 1.0) as i64);
        let inv = 1.0 / (yh - yl);
        for yi in ya..=yb {
            let k = (yi as f32 + 0.5 - yl) * inv;
            let x = s.x[lo] + k * (s.x[hi] - s.x[lo]);
            put(ffloor(x) as i64, yi, s.z[lo] + k * (s.z[hi] - s.z[lo]));
        }
    }
}
