//! scratch: how many closed shells are nested, and what the sign test costs
use brep::step;
fn main() {
    let f = std::env::args().nth(1).unwrap();
    let raw = std::fs::read(&f).unwrap();
    let im = step::from_bytes_in(&raw, 4, step::Units::Model).unwrap();
    let b = &im.body;
    let t = std::time::Instant::now();
    let w = brep::step_write::write(b, &Default::default()).unwrap();
    println!("shells {} write {:?} bytes {}", b.shells.len(), t.elapsed(), w.bytes.len());
    for (_, s) in b.shells.iter() {
        let bb = { let mut bb = [f64::MAX; 3].to_vec(); bb.extend([f64::MIN; 3]); for &f in &s.faces { for ce in b.face_coedges(f) { for v in b.edges.get(ce.edge).v { let p = b.vertices.get(v).p; for k in 0..3 { bb[k] = bb[k].min(p[k]); bb[k + 3] = bb[k + 3].max(p[k]); } } } } bb };
        let diag = (0..3).map(|k| (bb[k + 3] - bb[k]).powi(2)).sum::<f64>().sqrt();
        let t = std::time::Instant::now();
        let (m, _) = brep::tess::tessellate(b, &s.faces, &brep::tess::Opts { chord: 1e-1 * diag, edge_ratio: 1.0, max_tris: 2000, ..Default::default() }, 1);
        println!("shell {} faces: tess {:?} vol {:.3e}", s.faces.len(), t.elapsed(), brep::tess::mesh_volume(&m));
    }
}
