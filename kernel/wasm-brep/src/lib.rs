//! wasm32 exports of the brep kernel: STEP import in the page. Memory is the module's own; JS allocates
//! with `alloc`, writes the file, calls `step_hash`, and frees with `dealloc`.
use std::sync::Mutex;

static RESULT: Mutex<String> = Mutex::new(String::new());
static MESH: Mutex<Vec<u8>> = Mutex::new(Vec::new());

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
    match step::viewmesh::from_step(raw, 1e-3, brep::tess::Opts::default().edge_ratio, brep::par::WORKERS) {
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
    match cgmir::view::geometry(raw, brep::par::WORKERS) {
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
#[unsafe(no_mangle)]
pub extern "C" fn mesh_ptr() -> *const u8 { MESH.lock().unwrap().as_ptr() }
#[unsafe(no_mangle)]
pub extern "C" fn mesh_free() { *MESH.lock().unwrap() = Vec::new(); }
