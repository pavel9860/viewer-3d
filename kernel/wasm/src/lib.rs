//! wasm32 exports of kcore for the browser tests (shared memory, threads via workers).
#![no_std]
// every export is a raw-pointer entry point called from JS, which owns the memory: the whole body of each is the unsafe part
#![allow(unsafe_op_in_unsafe_fn)]
use core::slice::{from_raw_parts as sl, from_raw_parts_mut as slm};

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { core::arch::wasm32::unreachable() }

#[unsafe(no_mangle)] pub extern "C" fn patch_work(seed: u64, n: u32) -> u64 { kcore::patch_work(seed, n) }
#[unsafe(no_mangle)] pub unsafe extern "C" fn fill(p: *mut f64, n: usize, seed: u64) { kcore::fill(slm(p, n), seed) }
#[unsafe(no_mangle)] pub unsafe extern "C" fn sum(p: *const f64, n: usize) -> f64 { kcore::sum_seq(sl(p, n)) }
#[unsafe(no_mangle)] pub unsafe extern "C" fn hash(p: *const u8, n: usize) -> u64 { kcore::hash_bytes(sl(p, n)) }
#[unsafe(no_mangle)] pub extern "C" fn orient_hash(seed: u64, n: u32) -> u64 { kcore::orient_hash(seed, n) }
#[unsafe(no_mangle)] pub extern "C" fn sin_hash(seed: u64, n: u32) -> u64 { kcore::sin_hash(seed, n) }
#[unsafe(no_mangle)] pub extern "C" fn mesh_scratch_len(nv: usize) -> usize { kcore::mesh_scratch_len(nv) }
#[unsafe(no_mangle)] pub unsafe extern "C" fn mesh_work(pos: *const f32, nf: usize, scr: *mut u64, ns: usize) -> u64 { kcore::mesh_work(sl(pos, nf), slm(scr, ns)) }

// ---- CPU rasterizer (kcore::raster). Blocks laid out by raster.js:
// mesh: v f64[3nv], t u32[3nt], n f64[3nt], c f32[3nt], corner normals i16[9nt] (or none), clusters Cluster[nt / CL];
// cache: Vtx[nv]; edges: points f32[3np], words u32[EW ne] (first point, count, kind, packed rgb, bounding sphere f32 bits x4);
// chunk descriptor (DESC words): [rec ptr, tile starts ptr, list ptr, list capacity, need, record capacity,
//   seg ptr, seg tile starts ptr, seg list ptr, seg list capacity, seg need, seg capacity];
// frame: colour u32[w h], then (with KEEP_DEPTH) depth f32[w h] and triangle id i32[w h].
use kcore::instance::{Inst, Part};
use kcore::raster::{Bins, Cam, Cluster, Edges, Frame, Mesh, Rec, Seg, Vtx, CL, KEEP_DEPTH};
const MAXCH: usize = 32;
const DESC: usize = 16;
unsafe fn frame<'a>(p: *mut u8, n: usize, keep: bool, clean: *mut u8, tiles: usize) -> Frame<'a> {
    let m = if keep { n } else { 0 };
    Frame { color: slm(p as *mut u32, n), depth: slm(p.add(4 * n) as *mut f32, m), id: slm(p.add(8 * n) as *mut i32, m), clean: if clean.is_null() { &mut [] } else { slm(clean, tiles) } }
}
unsafe fn bins<'a>(d: *mut u32, tiles: usize) -> Bins<'a> {
    let u = |k: usize| *d.add(k);
    Bins {
        rec: slm(u(0) as *mut Rec, u(5) as usize),
        start: slm(u(1) as *mut u32, tiles + 1),
        list: slm(u(2) as *mut u32, u(3) as usize),
        need: &mut *d.add(4),
        seg: slm(u(6) as *mut Seg, u(11) as usize),
        sstart: slm(u(7) as *mut u32, tiles + 1),
        slist: slm(u(8) as *mut u32, u(9) as usize),
        sneed: &mut *d.add(10),
    }
}
/// positions are f32 xyz with their origin and scale in the 32 bytes before them (f64 org[3], sc): the vertex is `(v - org) * sc`
unsafe fn org(v: *const f32) -> ([f64; 3], f64) {
    let o = sl((v as *const u8).sub(32) as *const f64, 4);
    ([o[0], o[1], o[2]], o[3])
}
unsafe fn mesh<'a>(v: *const f32, t: *const u32, n: *const f64, c: *const f32, nc: *const i16, nv: usize, nt: usize) -> Mesh<'a> {
    let (org, sc) = org(v);
    Mesh { v: &[], v32: sl(v, 3 * nv), org, sc, t: sl(t, 3 * nt), n: sl(n, 3 * nt), c: if c.is_null() { &[] } else { sl(c, 3 * nt) }, nc: if nc.is_null() { &[] } else { sl(nc, 9 * nt) } }
}
#[unsafe(no_mangle)] pub extern "C" fn raster_sizes(what: u32) -> usize {
    match what { 0 => core::mem::size_of::<Vtx>(), 1 => core::mem::size_of::<Rec>(), 2 => core::mem::size_of::<Cluster>(), 3 => CL, 4 => kcore::raster::RECS_PER_TRI, 5 => core::mem::size_of::<Seg>(), 6 => core::mem::size_of::<Cam>(), 8 => kcore::raster::TW, 9 => kcore::raster::TH, 10 => kcore::raster::EW, 11 => core::mem::size_of::<Part>(), 12 => core::mem::size_of::<Inst>(), _ => DESC }
}
/// the position of the first triangle vertex index at or above `nv`, or u32::MAX when every index is valid
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_validate(t: *const u32, nv: usize, nt: usize) -> u32 {
    kcore::raster::bad_index(sl(t, 3 * nt), nv).map_or(u32::MAX, |i| i as u32)
}
/// draw order (new -> old triangle index) into `perm`; `keys` is scratch of 16 nt bytes
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_order(v: *const f32, t: *const u32, face: *const u32, nv: usize, nt: usize, keys: *mut u128, perm: *mut u32) {
    let (o, sc) = org(v);
    kcore::raster::order32(sl(v, 3 * nv), o, sc, sl(t, 3 * nt), sl(face, nt), slm(keys, nt), slm(perm, nt))
}
/// renumber vertices by first use in `t` (in place); `old` receives new -> old, `new` is scratch (old -> new)
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_renumber(t: *mut u32, nv: usize, nt: usize, new: *mut u32, old: *mut u32) {
    kcore::raster::renumber(slm(t, 3 * nt), slm(new, nv), slm(old, nv))
}
/// `closed`: one byte per triangle (1: on a closed shell), or null for all
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_clusters(v: *const f32, t: *const u32, n: *const f64, c: *const f32, nv: usize, nt: usize, closed: *const u8, out: *mut Cluster) {
    kcore::raster::clusters(&mesh(v, t, n, c, core::ptr::null(), nv, nt), if closed.is_null() { &[] } else { sl(closed, nt) }, slm(out, nt.div_ceil(CL)))
}
/// the frame's argument block (u32 words, built by raster.js): 0 camera, 1 v, 2 t, 3 n, 4 c, 5 nv, 6 nt, 7 clusters,
/// 8 descriptors, 9 chunk count, 10 frame, 11 corner normals (0: none), 12 edge points, 13 edge words, 14 edge count, 15 point count,
/// 16.. per chunk: vertex cache; then per chunk the triangle range (2 words) and the edge range (2 words)
const HEAD: usize = 16;
/// fills the bounding spheres of the edge words
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_edge_bounds(p: *const f32, np: usize, e: *mut u32, ne: usize) { kcore::raster::edge_bounds(sl(p, 3 * np), slm(e, kcore::raster::EW * ne)) }
/// phase 1 of chunk `i`: its triangles, then its edges, into its bins
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_bin(a: *const u32, i: usize) {
    let u = |k: usize| *a.add(k);
    let (cam, nw) = (&*(u(0) as *const Cam), u(9) as usize);
    let nv = u(5) as usize;
    let m = mesh(u(1) as *const f32, u(2) as *const u32, u(3) as *const f64, u(4) as *const f32, u(11) as *const i16, nv, u(6) as usize);
    let cache = u(HEAD + i) as *mut Vtx;
    let tiles = (cam.ntx * cam.nty) as usize;
    let mut b = bins((u(8) as *mut u32).add(DESC * i), tiles);
    let (t0, t1) = (u(HEAD + nw + 2 * i) as usize, u(HEAD + nw + 2 * i + 1) as usize);
    kcore::raster::bin(&m, sl(u(7) as *const Cluster, (u(6) as usize).div_ceil(CL)), cam, slm(cache, nv), &mut b, t0, t1);
    if u(14) > 0 {
        let es = Edges { p: sl(u(12) as *const f32, 3 * u(15) as usize), e: sl(u(13) as *const u32, kcore::raster::EW * u(14) as usize) };
        kcore::raster::bin_edges(&es, cam, &mut b, u(HEAD + 3 * nw + 2 * i) as usize, u(HEAD + 3 * nw + 2 * i + 1) as usize);
    } else {
        b.sstart.fill(0);
        *b.sneed = 0;
    }
}
/// phase 2: tiles taken from the shared counter `next` (zero at the start of the frame) until none is left, from `k`
/// chunks (descriptors at `descs`) into the frame at `fr`
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_draw(cam: *const Cam, descs: *mut u32, k: usize, fr: *mut u8, next: *const core::sync::atomic::AtomicU32, clean: *mut u8) {
    let cam = &*cam;
    let tiles = (cam.ntx * cam.nty) as usize;
    let k = k.min(MAXCH);
    let mut ch: [core::mem::MaybeUninit<Bins>; MAXCH] = core::mem::MaybeUninit::uninit().assume_init();
    for i in 0..k { ch[i].write(bins(descs.add(DESC * i), tiles)); }
    let ch = core::slice::from_raw_parts(ch.as_ptr() as *const Bins, k);
    let mut fr = frame(fr, cam.w as usize * cam.h as usize, cam.flags & KEEP_DEPTH != 0, clean, tiles);
    loop {
        let t = (*next).fetch_add(1, core::sync::atomic::Ordering::Relaxed) as usize;
        if t >= tiles { break; }
        kcore::raster::draw_tile(cam, ch, &mut fr, t);
    }
}

// ---- instanced scenes (kcore::instance, the mesh file "KINS"). Blocks laid out by raster.js:
// part table: `raster_sizes(11)` bytes per part, written by `raster_part_set`; instances: `raster_sizes(12)` bytes each (`Inst`:
// f64 m[9] at 0, f64 t[3] at 72, f64 s at 96, u32 part at 104, u32 face0 at 108, u32 tri0 at 112); palette: two u32 per face
// (triangle colour, edge colour); per chunk a list of instance indices (ascending) and a vertex cache (`Vtx` x the parts'
// vertex counts plus one each, laid out by the parts' `cache` offsets).
/// the clusters of a part's triangles (its colours come from the palette: no colour column); `closed` as for `raster_clusters`
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_part_clusters(v: *const f32, t: *const u32, n: *const f64, nc: *const i16, nv: usize, nt: usize, closed: *const u8, out: *mut Cluster) {
    let m = mesh(v, t, n, core::ptr::null(), nc, nv, nt);
    kcore::raster::clusters(&m, if closed.is_null() { &[] } else { sl(closed, nt) }, slm(out, nt.div_ceil(CL)))
}
/// write part `i` of the table: its mesh (`face`: the part-local face of each triangle, `nc` corner normals or null), clusters,
/// edge points (`np` points), edge words (`ne` edges, bounds filled) and the face of each edge, and the offset of its vertex cache
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_part_set(table: *mut Part, i: usize, v: *const f32, t: *const u32, n: *const f64, face: *const u32, nc: *const i16, cl: *const Cluster, nv: usize, nt: usize, ep: *const f32, np: usize, ew: *const u32, ne: usize, ef: *const u32, cache: usize) {
    let m = mesh(v, t, n, core::ptr::null(), nc, nv, nt);
    let (epl, ewl) = (if np > 0 { sl(ep, 3 * np) } else { &[] }, if ne > 0 { sl(ew, kcore::raster::EW * ne) } else { &[] });
    let bound = kcore::instance::part_bound_mesh(&m, epl);
    let part = Part { mesh: m, face: sl(face, nt), cl: sl(cl, nt.div_ceil(CL)), bound, edges: Edges { p: epl, e: ewl }, ef: if ne > 0 { sl(ef, ne) } else { &[] }, cache };
    core::ptr::write(table.add(i), part);
}
/// the triangle colours of a palette: `n` faces of three f32 each in `src`, packed into the even words of `dst`
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_palette(src: *const f32, n: usize, dst: *mut u32) {
    for g in 0..n {
        let c = |k: usize| kcore::raster::pack(*src.add(3 * g + k));
        *dst.add(2 * g) = c(0) | c(1) << 8 | c(2) << 16;
    }
}
/// phase 1 of chunk `i` of an instanced frame: its instances, triangles and edges, into its bins. The argument block (u32
/// words, built by raster.js): 0 camera, 1 part table, 2 instances, 3 palette, 4 palette words, 5 per chunk (list pointer,
/// length), 6 per chunk vertex cache pointer, 7 cache entries, 8 descriptors, 9 chunk count, 10 frame, 11 parts, 12 instances
#[unsafe(no_mangle)] pub unsafe extern "C" fn raster_scene_bin(a: *const u32, i: usize) {
    let u = |k: usize| *a.add(k);
    let cam = &*(u(0) as *const Cam);
    let tiles = (cam.ntx * cam.nty) as usize;
    let mut b = bins((u(8) as *mut u32).add(DESC * i), tiles);
    let (parts, insts) = (sl(u(1) as *const Part, u(11) as usize), sl(u(2) as *const Inst, u(12) as usize));
    let mine = (u(5) as *const u32).add(2 * i);
    let cache = slm(*(u(6) as *const u32).add(i) as *mut Vtx, u(7) as usize);
    kcore::instance::bin_scene(parts, insts, sl(*mine as *const u32, *mine.add(1) as usize), cache, sl(u(3) as *const u32, u(4) as usize), cam, &mut b);
}

// ---- KINS v2 decoding (kcore::kins2; layout of the file and of these blocks: kernel/KINS2.md, web/kins2.js)
/// scratch u16 words for a chunk of `nv` vertices
#[unsafe(no_mangle)] pub extern "C" fn kins2_scratch(nv: usize) -> usize { kcore::kins2::scratch_len(nv) }
/// one chunk (`src`, `len` bytes after the level error) into the output columns; box = f64 lo[3], hi[3] at `bx`; returns 0 failed, 1 without normals, 2 with
#[unsafe(no_mangle)] pub unsafe extern "C" fn kins2_chunk(src: *const u8, len: usize, nv: usize, nt: usize, bx: *const f64, qbits: u32, nbits: u32,
    scratch: *mut u16, p: *mut f32, t: *mut u32, f: *mut u32, nc: *mut i16) -> u32 {
    let b = sl(bx, 6);
    let (lo, hi) = ([b[0], b[1], b[2]], [b[3], b[4], b[5]]);
    match kcore::kins2::decode_chunk(sl(src, len), nv, nt, &lo, &hi, qbits, nbits, slm(scratch, kcore::kins2::scratch_len(nv)), slm(p, 3 * nv), slm(t, 3 * nt), slm(f, nt), slm(nc, 9 * nt)) {
        None => 0, Some(false) => 1, Some(true) => 2,
    }
}
/// a part's EDGE section; `np`, `ne` as in its first eight bytes; returns 1 on success
#[unsafe(no_mangle)] pub unsafe extern "C" fn kins2_edges(src: *const u8, len: usize, np: usize, ne: usize, bx: *const f64, qbits: u32, scratch: *mut u16, col: *mut u32, p: *mut f32, e: *mut u32) -> u32 {
    let b = sl(bx, 6);
    let (lo, hi) = ([b[0], b[1], b[2]], [b[3], b[4], b[5]]);
    kcore::kins2::decode_edges(sl(src, len), &lo, &hi, qbits, slm(scratch, 3 * np), slm(col, ne), slm(p, 3 * np), slm(e, 6 * ne)).is_some() as u32
}
