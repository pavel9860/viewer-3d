//! B-rep kernel core.

use std::sync::OnceLock;

/// diagnostics switch: BREP_DEBUG unset = off; empty, "1" or "all" = every topic; else a comma list of topics
/// (check, bool, time, mesh, tess, sew, orient, open, nonman, gaps, faces, tri, ...). Read once.
pub fn debug(topic: &str) -> bool {
    static TOPICS: OnceLock<Option<String>> = OnceLock::new();
    match TOPICS.get_or_init(|| std::env::var("BREP_DEBUG").ok()) {
        None => false,
        Some(v) => v.is_empty() || v == "1" || v == "all" || v.split(',').any(|t| t == topic),
    }
}

/// BREP_FACE=ID: the source (STEP or CGM) id of the one face whose details the mesher prints. Read once.
pub fn debug_face() -> Option<u32> {
    static FACE: OnceLock<Option<u32>> = OnceLock::new();
    *FACE.get_or_init(|| std::env::var("BREP_FACE").ok().and_then(|x| x.parse().ok()))
}
pub mod assembly;
pub mod blend;
pub mod boolean;
pub mod cgm;
pub mod cgm_mesh;
pub mod cgm_quad;
pub mod cgm_write;
pub mod check;
pub mod classify;
pub mod convert;
pub mod exact;
pub mod face_cache;
pub mod fit;
pub mod fxhash;
pub mod geom;
pub mod make;
pub mod mesh;
pub mod mesh_attr;
pub mod inst_file;
pub mod mesh_file;
pub mod nurbs;
pub mod p21;
pub mod sew;
pub mod report;
pub mod simplify;
pub mod style;
pub mod par;
pub mod clock;
pub mod hash;
pub mod viewmesh;
pub mod refine;
pub mod roundtrip;
pub mod ssi;
pub mod ssi_analytic;
pub mod step;
pub mod step_ent;
pub mod step_write;
pub mod tess;
pub mod tessellated;
pub mod topo;
pub mod tri;
pub mod trim;
pub mod units;
pub mod xform;
