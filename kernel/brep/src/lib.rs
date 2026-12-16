//! B-rep kernel core.

use std::sync::OnceLock;

/// diagnostics switch: BREP_DEBUG unset = off; empty, "1" or "all" = every topic; else a comma list of topics
/// (check, bool, time, mesh, tess, sew, orient, open, nonman, gaps, faces, tri, ...). Read once.
/// Always off in wasm32 builds: the environment is not read there, so the variable name is not in the module.
pub fn debug(topic: &str) -> bool {
    static TOPICS: OnceLock<Option<String>> = OnceLock::new();
    match TOPICS.get_or_init(env_debug) {
        None => false,
        Some(v) => v.is_empty() || v == "1" || v == "all" || v.split(',').any(|t| t == topic),
    }
}

/// BREP_FACE=ID: the source (STEP or CGM) id of the one face whose details the mesher prints. Read once.
pub fn debug_face() -> Option<u32> {
    static FACE: OnceLock<Option<u32>> = OnceLock::new();
    *FACE.get_or_init(env_face)
}
#[cfg(not(target_arch = "wasm32"))]
fn env_debug() -> Option<String> { std::env::var("BREP_DEBUG").ok() }
#[cfg(not(target_arch = "wasm32"))]
fn env_face() -> Option<u32> { std::env::var("BREP_FACE").ok().and_then(|x| x.parse().ok()) }
#[cfg(target_arch = "wasm32")]
fn env_debug() -> Option<String> { None }
#[cfg(target_arch = "wasm32")]
fn env_face() -> Option<u32> { None }
pub mod blend;
pub mod boolean;
pub mod check;
pub mod classify;
pub mod convert;
pub mod exact;
pub mod face_cache;
pub mod fit;
pub mod geom;
pub mod make;
pub mod mesh;
pub mod mesh_attr;
pub mod nurbs;
pub mod sew;
pub mod simplify;
pub mod par;
pub mod clock;
pub mod hash;
pub mod refine;
pub mod roundtrip;
pub mod ssi;
pub mod ssi_analytic;
pub mod tess;
pub mod topo;
pub mod tri;
pub mod trim;
pub mod xform;
