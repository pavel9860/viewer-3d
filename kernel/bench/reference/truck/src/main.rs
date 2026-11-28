//! Truck reference runner. `truck-bench --case NAME --threads N [--step FILE]` prints one `key=value;...` line
//! with the per-rep times (ms) and the measurements; the Python driver (truck.py) adds the exact values and TSV.
use std::f64::consts::PI;
use std::time::Instant;
use truck_meshalgo::prelude::*;
use truck_modeling::*;
use truck_shapeops::{and, or};
use truck_stepio::r#in::Table;

const BOOL_TOL: f64 = 0.05;
const MEASURE_TOL: f64 = 0.001;
type Sol = Solid;
type Res<T> = std::result::Result<T, String>;

trait Tri { fn tri(self) -> PolygonMesh; }
impl Tri for PolygonMesh { fn tri(mut self) -> PolygonMesh { self.triangulate(); self } }

fn rot(s: &Sol, axis: &str) -> Sol {
    match axis {
        "x" => builder::rotated(s, Point3::origin(), Vector3::unit_y(), Rad(PI / 2.0)),
        "y" => builder::rotated(s, Point3::origin(), Vector3::unit_x(), Rad(-PI / 2.0)),
        _ => s.clone(),
    }
}

fn revolve(wire: Wire) -> Sol {
    let f = builder::try_attach_plane(&[wire]).unwrap();
    builder::rsweep(&f, Point3::origin(), Vector3::unit_z(), Rad(2.0 * PI))
}

fn revolve_shell(wire: Wire) -> Sol {
    let shell: Shell = builder::rsweep(&wire, Point3::origin(), Vector3::unit_z(), Rad(2.0 * PI));
    Solid::new(vec![shell])
}

fn make_box(lo: [f64; 3], hi: [f64; 3]) -> Sol {
    let v = builder::vertex(Point3::new(lo[0], lo[1], lo[2]));
    let e = builder::tsweep(&v, Vector3::new(hi[0] - lo[0], 0.0, 0.0));
    let f = builder::tsweep(&e, Vector3::new(0.0, hi[1] - lo[1], 0.0));
    builder::tsweep(&f, Vector3::new(0.0, 0.0, hi[2] - lo[2]))
}

fn make_cyl(r: f64, h: f64, axis: &str, at: [f64; 3]) -> Sol {
    let v = builder::vertex(Point3::new(r, 0.0, -h / 2.0));
    let w: Wire = builder::rsweep(&v, Point3::new(0.0, 0.0, -h / 2.0), Vector3::unit_z(), Rad(2.0 * PI));
    let f = builder::try_attach_plane(&[w]).unwrap();
    let s = builder::tsweep(&f, Vector3::new(0.0, 0.0, h));
    builder::translated(&rot(&s, axis), Vector3::new(at[0], at[1], at[2]))
}

fn make_sphere(r: f64) -> Sol {
    // profile in the xz plane, revolved about z
    let top = builder::vertex(Point3::new(0.0, 0.0, r));
    let bot = builder::vertex(Point3::new(0.0, 0.0, -r));
    let arc = builder::circle_arc(&top, &bot, Point3::new(r, 0.0, 0.0));
    let line = builder::line(&bot, &top);
    revolve(Wire::from(vec![arc, line]))
}

fn make_cone(r1: f64, r2: f64, h: f64) -> Sol {
    let v: Vec<_> = [(0.0, 0.0), (0.0, h), (r2, h), (r1, 0.0)]
        .iter().map(|&(x, z)| builder::vertex(Point3::new(x, 0.0, z))).collect();
    let edges: Vec<_> = (0..4).map(|i| builder::line(&v[i], &v[(i + 1) % 4])).collect();
    revolve(Wire::from(edges))
}

fn make_torus(big: f64, r: f64) -> Sol {
    let v = builder::vertex(Point3::new(big + r, 0.0, 0.0));
    let w: Wire = builder::rsweep(&v, Point3::new(big, 0.0, 0.0), Vector3::unit_y(), Rad(2.0 * PI));
    revolve_shell(w)
}

fn cut(a: &Sol, b: &Sol) -> Res<Sol> {
    let mut nb = b.clone();
    nb.not();
    and(a, &nb, BOOL_TOL).ok_or_else(|| "boolean returned None".to_string())
}

fn plate_tools(n: usize) -> Vec<Sol> {
    let mut v = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let c = |k: usize| -50.0 + (k as f64 + 0.5) * 100.0 / n as f64;
            v.push(make_cyl(2.0, 10.0, "z", [c(i), c(j), 0.0]));
        }
    }
    v
}

fn faces(s: &Sol) -> usize { s.boundaries().iter().map(|b| b.len()).sum() }
fn closed(s: &Sol) -> bool { s.boundaries().iter().all(|b| b.shell_condition() == ShellCondition::Closed) }

fn mesh_area(m: &PolygonMesh) -> f64 {
    let p = m.positions();
    m.tri_faces().iter().map(|t| (p[t[1].pos] - p[t[0].pos]).cross(p[t[2].pos] - p[t[0].pos]).magnitude() / 2.0).sum()
}

/// Closed check on welded positions (1e-6 grid): every undirected edge of the non-degenerate triangles is shared by two.
fn welded_closed(m: &PolygonMesh) -> bool {
    use std::collections::HashMap;
    let key = |p: Point3| [(p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64, (p.z * 1e6).round() as i64];
    let pos = m.positions();
    let mut count: HashMap<([i64; 3], [i64; 3]), u32> = HashMap::new();
    for t in m.tri_faces() {
        let k = [key(pos[t[0].pos]), key(pos[t[1].pos]), key(pos[t[2].pos])];
        if k[0] == k[1] || k[1] == k[2] || k[0] == k[2] { continue; }
        for i in 0..3 {
            let (a, b) = (k[i], k[(i + 1) % 3]);
            *count.entry(if a < b { (a, b) } else { (b, a) }).or_default() += 1;
        }
    }
    count.values().all(|&c| c == 2)
}

fn time<T>(reps: usize, mut f: impl FnMut() -> Res<T>) -> Res<(Vec<f64>, T)> {
    let mut last = f()?; // warm-up
    let mut ts = Vec::new();
    for _ in 0..reps {
        let t0 = Instant::now();
        last = f()?;
        ts.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    Ok((ts, last))
}

struct Out(Vec<(String, String)>);
impl Out {
    fn put(&mut self, k: &str, v: impl ToString) { self.0.push((k.into(), v.to_string().replace(';', ","))); }
    fn times(&mut self, ts: &[f64]) { self.put("times", ts.iter().map(|t| format!("{t:.4}")).collect::<Vec<_>>().join(",")); }
    fn solid(&mut self, s: &Sol) {
        let m = s.triangulation(MEASURE_TOL).to_polygon().tri();
        self.put("faces", faces(s));
        self.put("volume", m.volume());
        self.put("area", mesh_area(&m));
        self.put("valid", closed(s));
        self.put("note", "volume and area from a mesh at tol 0.001 (no B-rep integrals); valid = every shell closed (ShellCondition)");
    }
}

fn run(case: &str, step: Option<&str>) -> Res<Out> {
    let mut o = Out(vec![]);
    let (kind, rest) = case.split_once(':').unwrap_or((case, ""));
    let _ = rest;
    match kind {
        "prim_box" | "prim_cyl" | "prim_sphere" | "prim_cone" | "prim_torus" => {
            let mk = || -> Res<Sol> {
                Ok(match kind {
                    "prim_box" => make_box([-5.0, -10.0, -15.0], [5.0, 10.0, 15.0]),
                    "prim_cyl" => make_cyl(5.0, 20.0, "z", [0.0; 3]),
                    "prim_sphere" => make_sphere(5.0),
                    "prim_cone" => make_cone(5.0, 2.0, 10.0),
                    _ => make_torus(10.0, 2.0),
                })
            };
            let (ts, last) = time(5, || { let mut l = mk()?; for _ in 1..1000 { l = std::hint::black_box(mk()?); } Ok(l) })?;
            o.times(&ts);
            o.solid(&last);
        }
        "bool_box_cyl" | "bool_sphere_box" | "bool_tee" | "bool_torus_box" => {
            let (a, b, op) = match kind {
                "bool_box_cyl" => (make_box([-10.0; 3], [10.0; 3]), make_cyl(4.0, 30.0, "z", [0.0; 3]), "cut"),
                "bool_sphere_box" => (make_sphere(10.0), make_box([-7.0; 3], [7.0; 3]), "and"),
                "bool_tee" => (make_cyl(5.0, 40.0, "x", [0.0; 3]), make_cyl(5.0, 40.0, "y", [0.0; 3]), "or"),
                _ => (make_torus(10.0, 2.0), make_box([0.0, -20.0, -20.0], [20.0; 3]), "cut"),
            };
            let (ts, last) = time(5, || match op {
                "cut" => cut(&a, &b),
                "and" => and(&a, &b, BOOL_TOL).ok_or("boolean returned None".to_string()),
                _ => or(&a, &b, BOOL_TOL).ok_or("boolean returned None".to_string()),
            })?;
            o.times(&ts);
            o.solid(&last);
        }
        k if k.starts_with("bool_plate_") => {
            let n: usize = k.trim_start_matches("bool_plate_").trim_end_matches("_batch").parse().map_err(|_| "bad case")?;
            if k.ends_with("_batch") {
                return Err("unsupported: no multi-tool boolean; union of the tools first is the same fold".into());
            }
            let plate = make_box([-50.0, -50.0, -2.5], [50.0, 50.0, 2.5]);
            let tools = plate_tools(n);
            let (ts, last) = time(5, || { let mut r = plate.clone(); for t in &tools { r = cut(&r, t)?; } Ok(r) })?;
            o.times(&ts);
            o.solid(&last);
        }
        "fillet_box" | "chamfer_box" | "fillet_plate_holes" => return Err("unsupported: no fillet or chamfer".into()),
        "tess_sphere" => {
            let s = make_sphere(10.0);
            let (ts, m) = time(5, || Ok(s.triangulation(0.001).to_polygon().tri()))?;
            o.times(&ts);
            o.put("tris", m.tri_faces().len());
            o.put("mesh_volume", m.volume());
            o.put("mesh_area", mesh_area(&m));
            o.put("closed", welded_closed(&m));
            o.put("faces", faces(&s));
            o.put("valid", closed(&s));
        }
        "step_import" | "tess" => {
            let text = std::fs::read(step.ok_or("no file")?).map_err(|e| e.to_string())?;
            let load = || -> Res<Vec<_>> {
                let s = String::from_utf8_lossy(&text);
                let t = Table::from_step(&s).ok_or("STEP parse failed")?;
                t.shell.values().map(|sh| t.to_compressed_shell(sh).map_err(|e| format!("{e:?}"))).collect()
            };
            if kind == "step_import" {
                let (ts, shells) = time(3, load)?;
                o.times(&ts);
                o.put("faces", shells.iter().map(|s| s.faces.len()).sum::<usize>());
                o.put("note", format!("{} shells; no B-rep volume/validity available", shells.len()));
            } else {
                let shells = load()?;
                let (ts, meshes) = time(3, || Ok(shells.iter().map(|s| s.triangulation(0.01).to_polygon().tri()).collect::<Vec<_>>()))?;
                o.times(&ts);
                let (mut tris, mut vol, mut area, mut all_closed) = (0, 0.0, 0.0, true);
                for m in meshes {
                    
                    tris += m.tri_faces().len();
                    vol += m.volume();
                    area += mesh_area(&m);
                    all_closed &= welded_closed(&m);
                }
                o.put("faces", shells.iter().map(|s| s.faces.len()).sum::<usize>());
                o.put("tris", tris);
                o.put("mesh_volume", vol);
                o.put("mesh_area", area);
                o.put("closed", all_closed);
                o.put("note", "tol 0.01 absolute; no angular deflection parameter");
            }
        }
        _ => return Err("unsupported: unknown case".into()),
    }
    Ok(o)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let get = |k: &str| a.iter().position(|x| x == k).map(|i| a[i + 1].clone());
    let threads: usize = get("--threads").and_then(|t| t.parse().ok()).unwrap_or(1);
    rayon::ThreadPoolBuilder::new().num_threads(threads).build_global().unwrap();
    let (case, step) = (get("--case").expect("--case"), get("--step"));
    std::panic::set_hook(Box::new(|i| eprintln!("panic: {}", i.to_string().replace('\n', " "))));
    let r = std::panic::catch_unwind(|| run(&case, step.as_deref()));
    let line = match r {
        Ok(Ok(o)) => o.0.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(";"),
        Ok(Err(e)) => format!("error={}", e.replace(['\n', ';'], " ")),
        Err(_) => "error=panic (see stderr)".to_string(),
    };
    println!("{line}");
}
