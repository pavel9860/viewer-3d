//! Dump a face's loop items: per point the 3D position and the UV found. Usage: face_pts FILE.stp STEP_FACE_ID
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let im = brep::step::import(&a[1]).unwrap();
    let id: u32 = a[2].parse().unwrap();
    let (fid, fc) = im.body.faces.iter().find(|(_, f)| f.origin.src == id).unwrap();
    let t = brep::trim::Trim::with_sag(&im.body, fc.surface.as_ref(), fc.sense, &im.body.face_loops(fid), 1e-4);
    for it in t.loops.iter().flatten() {
        println!("edge #{} sense {}", im.body.edges.get(it.e).origin.src, it.sense);
        for (p, q) in it.p.iter().zip(&it.uv) { println!("  {:.9} {:.9} {:.9}   uv {:.9} {:.9}", p[0] * im.diag, p[1] * im.diag, p[2] * im.diag, q[0], q[1]); }
    }
}
