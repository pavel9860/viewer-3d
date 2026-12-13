//! KINS v2 against the old v1 files of the local corpus (`web/meshes/v1`, git-ignored; the test passes without them): converting
//! a v1 file and reading it back gives the same triangles and face ids, positions within the declared quantization (the part box
//! diagonal / (2 * (2^QUANT_BITS - 1)) plus the f32 rounding), corner normals within the declared angle, and the file is smaller.
#[path = "legacy_v1.rs"]
mod legacy_v1;
use kcore::kins2::{NORMAL_SPLIT_DEG, QUANT_BITS};
use meshio::kins2;

#[test]
fn v2_files_equal_their_v1_files_within_the_declared_quantization() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../web/meshes/v1");
    let Ok(rd) = std::fs::read_dir(&dir) else { eprintln!("no v1 corpus at {dir:?}: skipped"); return };
    let (mut files, mut v1_bytes, mut v2_bytes, mut worst_n) = (0, 0usize, 0usize, 0f64);
    for e in rd {
        let p = e.unwrap().path();
        if p.extension().is_none_or(|x| x != "mesh") || p.is_symlink() { continue; }
        let old = std::fs::read(&p).unwrap();
        let s = legacy_v1::read(&old).unwrap();
        let new = kins2::bytes(&s);
        let d = kins2::read(&new).unwrap();
        files += 1; v1_bytes += old.len(); v2_bytes += new.len();
        assert_eq!(d.parts, s.parts.len());
        for (pi, part) in s.parts.iter().enumerate() {
            let (lo, hi) = d.boxes[pi];
            let diag = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt();
            let bound = diag / (2.0 * (((1u32 << QUANT_BITS) - 1) as f64)) * 1.001 + diag * 1e-6;
            for (li, lv) in part.levels.iter().enumerate() {
                let c = &d.chunks[pi][li];
                assert_eq!(c.nt, lv.tri.len(), "{p:?}: triangles");
                // face ids per triangle in order, and every corner within the bound of its original position
                assert_eq!(c.face, lv.face, "{p:?}: face ids");
                for t in 0..c.nt {
                    for k in 0..3 {
                        let a = lv.pos[lv.tri[t][k] as usize];
                        let o = 3 * c.tri[3 * t + k] as usize;
                        let err = (0..3).map(|j| (c.pos[o + j] as f64 - a[j]).powi(2)).sum::<f64>().sqrt();
                        assert!(err <= bound, "{p:?}: part {pi} level {li} tri {t}/{} corner {k}: position error {err} > {bound}", c.nt);
                    }
                }
                if !lv.nrm.is_empty() {
                    let n = c.nrm.as_ref().expect("normals are kept");
                    for t in 0..c.nt { for k in 0..3 {
                        let a = lv.nrm[t][k];
                        let b = [0, 1, 2].map(|j| n[9 * t + 3 * k + j] as f64 / 32767.0);
                        let dot = (a[0] as f64 * b[0] + a[1] as f64 * b[1] + a[2] as f64 * b[2]) / ((b[0] * b[0] + b[1] * b[1] + b[2] * b[2]).sqrt() * (a[0] as f64).hypot(a[1] as f64).hypot(a[2] as f64)).max(1e-12);
                        worst_n = worst_n.max(dot.clamp(-1.0, 1.0).acos().to_degrees());
                    } }
                }
            }
        }
    }
    eprintln!("{files} files: v1 {v1_bytes} bytes, v2 {v2_bytes} bytes ({:.3}), worst normal deviation {worst_n:.2} degrees", v2_bytes as f64 / v1_bytes.max(1) as f64);
    if files > 0 {
        assert!(v2_bytes < v1_bytes);
        assert!(worst_n <= NORMAL_SPLIT_DEG + 0.2, "normal deviation {worst_n}");
    }
}
