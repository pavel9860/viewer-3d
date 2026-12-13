//! wasm32 exports of the brep kernel: STEP import in the page. Memory is the module's own; JS allocates
//! with `alloc`, writes the file, calls `step_hash`, and frees with `dealloc`.
use std::sync::Mutex;

static RESULT: Mutex<String> = Mutex::new(String::new());
static MESH: Mutex<Vec<u8>> = Mutex::new(Vec::new());
/// the tessellation density options of this instance (f64 bits; 0: the path's default), see `set_density`
static SAG_REL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static EDGE_RATIO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Sets the display tessellation's density for the following `step_view_mesh`, `cgm_view_geometry` and `view_merge` calls of this
/// instance: `sag_rel`, the chordal tolerance as a fraction of the part's diagonal, and `edge_ratio`, the edges' tolerance as a fraction
/// of that. A value that is not positive (or not finite) restores the default of the path: `sag_rel` 1e-3; `edge_ratio` 0.1 for STEP
/// and 1.0 for CGM parts.
#[unsafe(no_mangle)]
pub extern "C" fn set_density(sag_rel: f64, edge_ratio: f64) {
    let ok = |x: f64| if x.is_finite() && x > 0.0 { x.to_bits() } else { 0 };
    SAG_REL.store(ok(sag_rel), std::sync::atomic::Ordering::Relaxed);
    EDGE_RATIO.store(ok(edge_ratio), std::sync::atomic::Ordering::Relaxed);
}
/// the density set by `set_density`, with `edge_ratio` defaulting to `edge_default`
fn density(edge_default: f64) -> brep::tess::Density {
    let get = |a: &std::sync::atomic::AtomicU64, d: f64| match a.load(std::sync::atomic::Ordering::Relaxed) { 0 => d, b => f64::from_bits(b) };
    brep::tess::Density { sag_rel: get(&SAG_REL, brep::tess::SAG_REL), edge_ratio: get(&EDGE_RATIO, edge_default) }
}

#[unsafe(no_mangle)]
pub extern "C" fn alloc(n: usize) -> *mut u8 { let mut v = Vec::<u8>::with_capacity(n); let p = v.as_mut_ptr(); std::mem::forget(v); p }

/// # Safety
/// `p` and `n` must come from one `alloc(n)` call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dealloc(p: *mut u8, n: usize) { drop(unsafe { Vec::from_raw_parts(p, 0, n) }) }

/// Imports a STEP file; returns the body hash (`brep::hash::body_hash`), or 0 on error (message in `result_ptr`).
/// The statistics line is left in the result buffer on success.
///
/// # Safety
/// `p` must point at `n` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn step_hash(p: *const u8, n: usize) -> u64 {
    let raw = unsafe { std::slice::from_raw_parts(p, n) };
    match step::from_bytes(raw, brep::par::WORKERS) {
        Ok(im) => { *RESULT.lock().unwrap() = im.body.stats().to_string(); brep::hash::body_hash(&im.body, im.diag, &im.unsupported) }
        Err(e) => { *RESULT.lock().unwrap() = e.to_string(); 0 }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn result_ptr() -> *const u8 { RESULT.lock().unwrap().as_ptr() }
#[unsafe(no_mangle)]
pub extern "C" fn result_len() -> usize { RESULT.lock().unwrap().len() }

/// Import, sew and tessellate (`step::hash::step_mesh_hash`); returns the mesh hash, 0 on failure. The triangle count is left in the result buffer.
///
/// # Safety
/// `p` must point at `n` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn step_mesh_hash(p: *const u8, n: usize) -> u64 {
    let raw = unsafe { std::slice::from_raw_parts(p, n) };
    match step::hash::step_mesh_hash(raw, brep::par::WORKERS) {
        Some((h, t)) => { *RESULT.lock().unwrap() = format!("{t} triangles"); h }
        None => { *RESULT.lock().unwrap() = "import failed".into(); 0 }
    }
}

/// Entry of a helper job: a host worker on the shared memory calls this; it runs queued `brep::par` jobs until none is left.
#[unsafe(no_mangle)]
pub extern "C" fn par_helper_main() { brep::par::helper_main() }

/// CGM IR bytes (from `cadcli cgm`) -> mesh hash (`cgmir::hash::cgm_mesh_hash`), 0 on failure; triangle count in the result buffer.
///
/// # Safety
/// `p` must point at `n` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cgm_mesh_hash(p: *const u8, n: usize) -> u64 {
    let raw = unsafe { std::slice::from_raw_parts(p, n) };
    match cgmir::hash::cgm_mesh_hash(raw, brep::par::WORKERS) {
        Some((h, t)) => { *RESULT.lock().unwrap() = format!("{t} triangles"); h }
        None => { *RESULT.lock().unwrap() = "ir failed".into(); 0 }
    }
}

/// STEP -> the viewer's mesh file (`step::viewmesh::from_step`); returns its length (0 on failure, message in the result buffer),
/// the bytes are at `mesh_ptr`. One-line note in the result buffer.
///
/// # Safety
/// `p` must point at `n` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn step_view_mesh(p: *const u8, n: usize) -> usize {
    let raw = unsafe { std::slice::from_raw_parts(p, n) };
    match { let d = density(brep::tess::Density::default().edge_ratio); step::viewmesh::from_step(raw, d.sag_rel, d.edge_ratio, brep::par::WORKERS) } {
        Ok((b, note)) => { let l = b.len(); *MESH.lock().unwrap() = b; *RESULT.lock().unwrap() = note; l }
        Err(e) => { *RESULT.lock().unwrap() = e; 0 }
    }
}
/// CGM IR bytes -> the viewer's geometry for a part without stored tessellation (`cgmir::view::geometry`); returns the length of the
/// block at `mesh_ptr` (0 on failure, message in the result buffer): u32 vertices, u32 triangles, u32 faces, f32 positions, u32
/// triangle indices, u32 triangles per face.
///
/// # Safety
/// `p` must point at `n` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cgm_view_geometry(p: *const u8, n: usize) -> usize {
    let raw = unsafe { std::slice::from_raw_parts(p, n) };
    match cgmir::view::geometry_with(raw, density(1.0), brep::par::WORKERS) {
        Ok(g) => {
            let mut b = Vec::with_capacity(12 + 4 * (g.pos.len() + g.tri.len() + g.face_tris.len()));
            for x in [g.pos.len() / 3, g.tri.len() / 3, g.face_tris.len()] { b.extend((x as u32).to_le_bytes()); }
            for x in &g.pos { b.extend(x.to_le_bytes()); }
            for x in g.tri.iter().chain(&g.face_tris) { b.extend(x.to_le_bytes()); }
            let l = b.len();
            *MESH.lock().unwrap() = b;
            *RESULT.lock().unwrap() = format!("{} faces, {} failed", g.face_tris.len(), g.failed);
            l
        }
        Err(e) => { *RESULT.lock().unwrap() = e; 0 }
    }
}
/// A scene with parts shown from their exact B-rep -> its display file (`cgmir::view::merge`). Input block (little endian): u32 levels,
/// u32 has_stored, u32 vertices, u32 triangles, u32 stored faces, u32 B-rep parts, u32 tree length, u32 0; f32 positions, u32 triangle
/// indices, u32 face ids (the stored part); the tree text padded to 8 bytes; per B-rep part f64 world[16], u32 IR length, u32
/// warning length, the IR and the warning padded to 8 bytes. Returns the length of the block at `mesh_ptr` (0 on failure, message in
/// the result buffer): u32 B-rep parts, per part u32 triangles and u32 faces, then the display file.
///
/// # Safety
/// `p` must point at `n` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn view_merge(p: *const u8, n: usize) -> usize {
    let raw = unsafe { std::slice::from_raw_parts(p, n) };
    let fail = |m: &str| { *RESULT.lock().unwrap() = m.to_string(); 0usize };
    let u = |o: usize| raw.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let (Some(levels), Some(has), Some(nv), Some(nt), Some(faces), Some(nb), Some(tl)) = (u(0), u(4), u(8), u(12), u(16), u(20), u(24)) else { return fail("short block") };
    let (nv, nt, nb, tl) = (nv as usize, nt as usize, nb as usize, tl as usize);
    let mut o = 32;
    let f32s = |o: usize, k: usize| -> Option<Vec<f32>> { (0..k).map(|i| u(o + 4 * i).map(f32::from_bits)).collect() };
    let u32s = |o: usize, k: usize| -> Option<Vec<u32>> { (0..k).map(|i| u(o + 4 * i)).collect() };
    let (Some(pos), Some(tri), Some(face)) = (f32s(o, 3 * nv), u32s(o + 12 * nv, 3 * nt), u32s(o + 12 * nv + 12 * nt, nt)) else { return fail("short block (stored part)") };
    o += 12 * nv + 16 * nt;
    let Some(tree) = raw.get(o..o + tl).map(|t| String::from_utf8_lossy(t).into_owned()) else { return fail("short block (tree)") };
    o += tl.div_ceil(8) * 8;
    let mut breps = vec![];
    for _ in 0..nb {
        let Some(wb) = raw.get(o..o + 128) else { return fail("short block (matrix)") };
        let world: [f64; 16] = std::array::from_fn(|i| f64::from_le_bytes(wb[8 * i..8 * i + 8].try_into().unwrap()));
        let (Some(il), Some(wl)) = (u(o + 128), u(o + 132)) else { return fail("short block (lengths)") };
        let (il, wl) = (il as usize, wl as usize);
        let (Some(ir), Some(w)) = (raw.get(o + 136..o + 136 + il), raw.get(o + 136 + il..o + 136 + il + wl)) else { return fail("short block (IR)") };
        breps.push(cgmir::view::Brep { ir: ir.to_vec(), world, warning: String::from_utf8_lossy(w).into_owned() });
        o += (136 + il + wl).div_ceil(8) * 8;
    }
    let stored = (has != 0).then_some(cgmir::view::Stored { pos, tri, face, faces });
    let m = cgmir::view::merge(stored, &breps, &tree, levels as usize, density(1.0), brep::par::WORKERS);
    let mut b = Vec::with_capacity(4 + 8 * nb + m.bytes.len());
    b.extend((nb as u32).to_le_bytes());
    for (t, f) in &m.counts { b.extend(t.to_le_bytes()); b.extend(f.to_le_bytes()); }
    b.extend(&m.bytes);
    let l = b.len();
    *MESH.lock().unwrap() = b;
    *RESULT.lock().unwrap() = format!("{} B-rep parts, {} bytes", nb, m.bytes.len());
    l
}
#[unsafe(no_mangle)]
pub extern "C" fn mesh_ptr() -> *const u8 { MESH.lock().unwrap().as_ptr() }
#[unsafe(no_mangle)]
pub extern "C" fn mesh_free() { *MESH.lock().unwrap() = Vec::new(); }
