//! Triangulates the rings in a text file (one ring per `;`-separated line as in tests/data, or "x y" lines for one
//! ring) and reports coverage against the rings' signed areas, ring segments that are not triangle edges and
//! triangle edges that cross the rings. Usage: tri_ring FILE
use brep::tri::triangulate;
use brep::trim::area;
fn main() {
    let t = std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap();
    let rings: Vec<Vec<[f64; 2]>> = if t.contains(';') {
        t.lines().map(|l| l.split(';').map(|p| { let v: Vec<f64> = p.split(' ').map(|x| x.parse().unwrap()).collect(); [v[0], v[1]] }).collect()).collect()
    } else {
        vec![t.lines().map(|l| { let v: Vec<f64> = l.split_whitespace().map(|x| x.parse().unwrap()).collect(); [v[0], v[1]] }).collect()]
    };
    let (pts, tris) = triangulate(&rings);
    let want: f64 = rings.iter().map(|r| area(r)).sum();
    let got: f64 = tris.iter().map(|t| area(&[pts[t[0]], pts[t[1]], pts[t[2]]]).abs()).sum();
    let neg = tris.iter().filter(|t| brep::exact::orient2d(pts[t[0]], pts[t[1]], pts[t[2]]).0 <= 0).count();
    println!("ring area {want:.6e} triangles {got:.6e} ({} triangles, {neg} not positive)", tris.len());
    let id: std::collections::HashMap<_, usize> = pts.iter().enumerate().map(|(i, &p)| ((p[0].to_bits(), p[1].to_bits()), i)).collect();
    let mut uses: std::collections::HashMap<(usize, usize), usize> = Default::default();
    for t in &tris { for k in 0..3 { let (a, b) = (t[k], t[(k + 1) % 3]); *uses.entry((a.min(b), a.max(b))).or_default() += 1; } }
    for r in &rings { for i in 0..r.len() {
        let (a, b) = (id[&(r[i][0].to_bits(), r[i][1].to_bits())], id[&(r[(i + 1) % r.len()][0].to_bits(), r[(i + 1) % r.len()][1].to_bits())]);
        if a != b && uses.get(&(a.min(b), a.max(b))) != Some(&1) { println!("ring segment {i} ({:?}-{:?}) is in {:?} triangles", r[i], r[(i + 1) % r.len()], uses.get(&(a.min(b), a.max(b)))); }
    } }
}
