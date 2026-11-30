//! How far a face's edge points lie off its surface (model units, and mm with the import's scale).
//! Usage: face_off FILE.stp STEP_FACE_ID...
use brep::geom::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let im = brep::step::import(&a[1]).unwrap();
    for id in a[2..].iter().map(|x| x.parse::<u32>().unwrap()) {
        let (fid, fc) = im.body.faces.iter().find(|(_, f)| f.origin.src == id).unwrap();
        let s = fc.surface.as_ref();
        let t = brep::trim::Trim::with_sag(&im.body, s, fc.sense, &im.body.face_loops(fid), 1e-7);
        for it in t.loops.iter().flatten() {
            let (mut worst, mut at) = (0.0f64, 0);
            for (k, &p) in it.p.iter().enumerate() {
                let uv = uv_newton(s, p);
                let d = norm(sub(s.ev(uv[0], uv[1]).p, p));
                if d > worst { worst = d; at = k; }
            }
            println!("face #{id} edge #{} pts {} worst off-surface {:.3e} mm at point {at}", im.body.edges.get(it.e).origin.src, it.p.len(), worst * im.diag);
        }
    }
}
