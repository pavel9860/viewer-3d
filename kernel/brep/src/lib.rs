//! B-rep kernel core.

/// diagnostics switch: BREP_DEBUG unset = off; empty, "1" or "all" = every topic; else a comma list of topics
/// (check, bool, time, mesh, tess, sew, orient, open, nonman, gaps, faces, tri)
pub fn debug(topic: &str) -> bool {
    match std::env::var("BREP_DEBUG") {
        Err(_) => false,
        Ok(v) => v.is_empty() || v == "1" || v == "all" || v.split(',').any(|t| t == topic),
    }
}
pub mod assembly;
pub mod blend;
pub mod boolean;
pub mod cgm;
pub mod cgm_mesh;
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
pub mod mesh_file;
pub mod nurbs;
pub mod p21;
pub mod sew;
pub mod simplify;
pub mod par;
pub mod refine;
pub mod roundtrip;
pub mod ssi;
pub mod ssi_analytic;
pub mod step;
pub mod step_ent;
pub mod step_write;
pub mod tess;
pub mod topo;
pub mod tri;
pub mod trim;
pub mod xform;
