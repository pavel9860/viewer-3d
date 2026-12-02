//! One triangle of a face given by its three (u, v): the surface points, the triangle's geometric normal and the surface
//! normal Su x Sv at each corner, and their dots.
//! Usage: cgm_tri IR FACE U0 V0 U1 V1 U2 V2
use brep::cgm::*;
use brep::geom::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let m = Model::read(&std::fs::read(&a[1]).unwrap()).unwrap();
    let id: u32 = a[2].parse().unwrap();
    let f = m.faces.iter().find(|f| f.id == id).unwrap();
    let s = m.surfaces[f.surface].as_ref();
    let q: Vec<[f64; 2]> = (0..3).map(|k| [a[3 + 2 * k].parse().unwrap(), a[4 + 2 * k].parse().unwrap()]).collect();
    let d: Vec<D2> = q.iter().map(|q| s.ev(q[0], q[1])).collect();
    let g = cross(sub(d[1].p, d[0].p), sub(d[2].p, d[0].p));
    println!("geometric normal {:?}", unit(g));
    for (k, d) in d.iter().enumerate() {
        let n = unit(cross(d.u, d.v));
        println!("corner {k}: point {:?} Su x Sv {:?} dot {:.3}", d.p, n, dot(unit(g), n));
    }
}
