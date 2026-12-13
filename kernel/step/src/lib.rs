//! STEP (ISO 10303-21): the P21 syntax, the reader that builds brep bodies, assemblies and styles, the writer, and hashes of results.
pub mod assembly;
pub mod hash;
pub mod p21;
pub mod report;
pub mod step;
pub mod step_ent;
pub mod step_write;
pub mod style;
pub mod tessellated;
pub mod units;
pub mod viewmesh;

// the reader's entry points at the crate root: `step::import_with`, `step::from_bytes`, `step::Import`
pub use step::*;
