//! cgm IR... [--sag S] [--edge-ratio R] [--quality] [--sheets] [--all-solids] [--bodies] [--shells] [--stl OUT.stl] [--out DIR]
//!
//! Meshes CATIA CGM B-reps (IR from `cadcli cgm PART OUT`) and prints one JSON line per part:
//! faces, left-out faces, triangles, area, volume, closure. By default the shells the part shows
//! (`cgm_mesh::displayed_shells`: the solids and sheets of the shown bodies, no reference planes; `--sheets`: the old
//! `shown_shells` with all sheets); `--all-solids` meshes every solid; `--bodies` prints one line per body
//! with the volume of its solids and its flags instead. `--out DIR` also writes DIR/NAME.kin2, the viewer's display file
//! (`meshio::kins2`) with detail levels, per-corner surface normals and the B-rep edges, as the STEP path does.
use cgmir::cgm::Model;
use cgmir::cgm_mesh::{displayed_shells, shown_shells, stats, tessellate};
use std::io::Write;
use std::time::Instant;

/// threads (the resource limit: at most 4)
use brep::par::WORKERS;

/// a JSON number with 6 decimals, null when not finite
fn num(x: f64) -> String { if x.is_finite() { format!("{x:.6}") } else { "null".into() } }

/// DIR/NAME.kin2: the mesh with detail levels (tolerances from a quarter of the chord, doubling), normals and edges
fn write_mesh(dir: &str, name: &str, m: brep::tess::Mesh, chord: f64) {
    let timing = brep::debug("time");
    let t0 = Instant::now();
    let tols: Vec<f64> = (0..10).map(|k| 0.25 * chord * (1u64 << k) as f64).collect();
    let lv = brep::simplify::levels(&m.pos, &m.tri, &m.face, &tols, WORKERS);
    let t1 = t0.elapsed();
    let ln: Vec<Vec<brep::mesh_attr::Corner>> = lv.iter().map(|l| brep::mesh_attr::transfer_normals(&m, &l.pos, &l.tri, &l.tag, WORKERS)).collect();
    let t2 = t0.elapsed();
    let levels = lv.iter().zip(&ln).map(|(l, n)| meshio::kins2::level_of(l, n)).collect();
    meshio::kins2::write(dir, &format!("{name}.kin2"), &meshio::kins2::Scene::flat(&m, chord, levels, 1.0, None, &[])).expect("cannot write the display file");
    if timing { eprintln!("write: levels {:.1} ms, normals {:.1} ms, file {:.1} ms", t1.as_secs_f64() * 1e3, (t2 - t1).as_secs_f64() * 1e3, (t0.elapsed() - t2).as_secs_f64() * 1e3); }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut files = vec![];
    let (mut sag_rel, mut stl, mut sheets, mut all, mut bodies, mut out) = (brep::tess::SAG_REL, None, false, false, false, None);
    let mut shells_mode = false;
    let (mut edge_ratio, mut quality) = (1.0f64, false);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--sag" => { sag_rel = args[i + 1].parse().expect("--sag S (fraction of the part's diagonal)"); i += 1; }
            "--edge-ratio" => { edge_ratio = args[i + 1].parse().expect("--edge-ratio R (the edges' tolerance as a fraction of --sag; default 1)"); i += 1; }
            "--quality" => quality = true,
            "--stl" => { stl = Some(args[i + 1].clone()); i += 1; }
            "--out" => { out = Some(args[i + 1].clone()); i += 1; }
            "--sheets" => sheets = true,
            "--all-solids" => all = true,
            "--bodies" => bodies = true,
            "--shells" => shells_mode = true,
            f => files.push(f.to_string()),
        }
        i += 1;
    }
    if files.is_empty() { eprintln!("usage: cgm IR... [--sag S] [--edge-ratio R] [--quality] [--sheets] [--all-solids] [--bodies] [--shells] [--stl OUT.stl] [--out DIR]"); std::process::exit(2); }
    let mut bad = 0;
    for f in &files {
        let t0 = Instant::now();
        let m = match std::fs::read(f).map_err(|e| e.to_string()).and_then(|b| Model::read(&b)) {
            Ok(m) => m,
            Err(e) => { println!("{{\"ir\":\"{f}\",\"error\":\"{e}\"}}"); bad += 1; continue; }
        };
        let solids: Vec<usize> = (0..m.shells.len()).filter(|&i| m.shells[i].solid).collect();
        // sag relative to the size of the solids' edge end points
        let b = cgmir::cgm_mesh::edge_bbox(&m, &if solids.is_empty() { displayed_shells(&m) } else { solids.clone() });
        let diag = ((b[3] - b[0]).powi(2) + (b[4] - b[1]).powi(2) + (b[5] - b[2]).powi(2)).sqrt();
        let sag = sag_rel * if diag.is_finite() && diag > 0.0 { diag } else { 1.0 };
        if shells_mode {
            // one line per shell: the bodies that list it (id:flags), solid or sheet, faces, mesh area and box, surface kinds
            for (si, sh) in m.shells.iter().enumerate() {
                let t1 = Instant::now();
                let st = stats(&tessellate(&m, sag, &[si], WORKERS));
                let ms = t1.elapsed().as_secs_f64() * 1e3;
                let owners: Vec<String> = m.bodies.iter().filter(|bd| bd.shells.contains(&si)).map(|bd| format!("{}:{}", bd.id, bd.flags)).collect();
                let mut kinds: Vec<u32> = sh.faces.iter().map(|&(f, _)| m.surface_kinds[m.faces[f].surface]).collect();
                kinds.sort();
                kinds.dedup();
                println!("{{\"shell\":{si},\"id\":{},\"solid\":{},\"bodies\":{:?},\"faces\":{},\"area\":{},\"volume\":{},\"bbox\":[{}],\"kinds\":{:?},\"ms\":{:.0}}}", sh.id, sh.solid, owners, sh.faces.len(), num(st.area), num(st.volume), st.bbox.map(num).join(","), kinds, ms);
            }
            continue;
        }
        if bodies {
            for bd in &m.bodies {
                let sh: Vec<usize> = bd.shells.iter().copied().filter(|&i| m.shells[i].solid).collect();
                let st = stats(&tessellate(&m, sag, &sh, WORKERS));
                println!("{{\"ir\":\"{f}\",\"body\":{},\"flags\":{},\"solid_shells\":{},\"volume\":{:.6},\"open_edges\":{}}}", bd.id, bd.flags, sh.len(), st.volume, st.open_edges);
            }
            continue;
        }
        if brep::debug("gaps") { for (k, (n, g)) in cgmir::cgm_mesh::edge_gaps(&m) { eprintln!("{f}: gap (surface, p-curve) {:?} x {:?}: {n} edges, max {:.1e} of diag", k[0], k[1], g / sag * sag_rel); } }
        let shells = if all { solids.clone() } else if sheets { shown_shells(&m, true) } else { displayed_shells(&m) };
        let tq = Instant::now();
        let mesh = cgmir::cgm_mesh::tessellate_with(&m, sag, edge_ratio, &shells, WORKERS);
        let tq = tq.elapsed().as_secs_f64() * 1e3;
        let s = stats(&mesh);
        if quality {
            // one JSON line: the visual error (fractions of the solids' diagonal; see `brep mesh --quality`)
            let (d99, hist) = (brep::refine::dev_quantile(&mesh.dev_hist, 0.99) * sag_rel, mesh.max_dev / (sag / sag_rel));
            let nm = { let t = brep::tess::Mesh { pos: mesh.p.clone(), tri: mesh.tris.clone(), face: mesh.tri_face.clone(), nrm: mesh.nrm.clone(), edges: vec![] }; brep::tess::normal_deviation(&t) };
            println!("{{\"file\":\"{}\",\"chord\":{sag_rel:e},\"edge_ratio\":{edge_ratio},\"tris\":{},\"ms\":{tq:.1},\"diag\":{:.6e},\"dev_max\":{hist:.4e},\"dev_p99\":{d99:.4e},\"normal_max_deg\":{:.3},\"normal_p99_deg\":{:.3},\"normal_p99_area_deg\":{:.3},\"normal_flipped\":{:.4},\"coarse\":{},\"failed\":{},\"hist\":{:?}}}", f.rsplit('/').next().unwrap(), mesh.tris.len(), sag / sag_rel, nm.0, nm.1, nm.2, nm.3, mesh.coarse.len(), mesh.failed.len(), mesh.dev_hist);
        }
        let oc = cgmir::cgm_mesh::open_causes(&mesh);
        let bb = s.bbox;
        let bb = bb.map(num);
        println!("{{\"ir\":\"{f}\",\"solids\":{},\"shells\":{},\"faces\":{},\"skipped\":{},\"failed\":{},\"coarse\":{},\"tris\":{},\"area\":{},\"volume\":{},\"open_edges\":{},\"nonmanifold_edges\":{},\"brep_edges\":{},\"open_brep_edges\":{},\"open_inside_faces\":{},\"nonmanifold_brep_edges\":{},\"bad_normals\":{},\"flipped_normals\":{},\"bbox\":[{}],\"ms\":{:.1}}}",
            solids.len(), shells.len(), m.faces.len(), m.skipped.len(), mesh.failed.len(), mesh.coarse.len(), s.tris, num(s.area), num(s.volume), s.open_edges, s.nonmanifold_edges, mesh.edges.len(), oc.lone_edges.len() + oc.joined_edges.len(), oc.inside_faces.len(), oc.nonmanifold_edges.len(), mesh.nrm.iter().flatten().filter(|n| **n == [0.0; 3]).count(), mesh.tris.iter().zip(&mesh.nrm).map(|(t, n)| { let [a, b, c] = t.map(|i| mesh.p[i as usize]); let g = brep::geom::cross(brep::geom::sub(b, a), brep::geom::sub(c, a)); n.iter().filter(|n| brep::geom::dot(g, n.map(|x| x as f64)) < 0.0).count() }).sum::<usize>(), bb.join(","), t0.elapsed().as_secs_f64() * 1e3);
        if brep::debug("orient") {
            match cgmir::cgm_mesh::orientation_fix(&mesh) {
                Some(fix) => for (f, x) in mesh.faces.iter().zip(fix) { eprintln!("orient {} {} {} {} {} {}", f.0, f.1, f.2, f.3, f.4, x as i32); },
                None => eprintln!("orient none"),
            }
        }
        if brep::debug("nonman") {
            let mut u: std::collections::HashMap<(u32, u32), Vec<usize>> = Default::default();
            for (i, t) in mesh.tris.iter().enumerate() { for k in 0..3 { let (a, b) = (t[k], t[(k + 1) % 3]); u.entry((a.min(b), a.max(b))).or_default().push(i); } }
            for (e, ts) in u.iter().filter(|x| x.1.len() > 2) { eprintln!("non-manifold edge {:?} -> {:?}: faces {:?}", mesh.p[e.0 as usize], mesh.p[e.1 as usize], ts.iter().map(|&t| mesh.faces[mesh.tri_face[t] as usize].0).collect::<Vec<_>>()); }
        }
        if brep::debug("open") {
            let c = cgmir::cgm_mesh::open_causes(&mesh);
            eprintln!("open edges: {} on edges whose other face is not meshed ({} edges), {} on edges of two faces ({} edges: {:?}), {} inside faces {:?}", c.lone, c.lone_edges.len(), c.joined, c.joined_edges.len(), &c.joined_edges[..c.joined_edges.len().min(20)], c.inside, c.inside_faces);
        }
        if brep::debug("openlist") {
            let mut u: std::collections::HashMap<(u32, u32), Vec<usize>> = Default::default();
            for (i, t) in mesh.tris.iter().enumerate() { for k in 0..3 { let (a, b) = (t[k], t[(k + 1) % 3]); u.entry((a.min(b), a.max(b))).or_default().push(i); } }
            let mut o: Vec<_> = u.iter().filter(|x| x.1.len() == 1).collect();
            o.sort();
            for (e, ts) in o { eprintln!("open edge {} {}: face {} {:?} -> {:?}", e.0, e.1, mesh.faces[mesh.tri_face[ts[0]] as usize].0, mesh.p[e.0 as usize], mesh.p[e.1 as usize]); }
        }
        if brep::debug("normals") {
            // corners whose normal is opposite to their triangle's, per face
            let mut per: std::collections::BTreeMap<u32, (usize, usize)> = Default::default();
            for ((t, n), &f) in mesh.tris.iter().zip(&mesh.nrm).zip(&mesh.tri_face) {
                let [a, b, c] = t.map(|i| mesh.p[i as usize]);
                let g = brep::geom::cross(brep::geom::sub(b, a), brep::geom::sub(c, a));
                let e = per.entry(mesh.faces[f as usize].0).or_default();
                if n.iter().any(|n| brep::geom::dot(g, n.map(|x| x as f64)) < 0.0) { let l2 = [brep::geom::sub(b, a), brep::geom::sub(c, b), brep::geom::sub(a, c)].map(|d| brep::geom::dot(d, d)).iter().cloned().fold(0.0, f64::max); if std::env::var("BREP_TRI").is_ok() { eprintln!("  corners {:?} normals {:?} geometric {:?}", [a, b, c], n, brep::geom::unit(g)); } eprintln!("normals: triangle in face {} flat measure {:.2e} twice-area {:.2e} longest edge {:.2} sag", mesh.faces[f as usize].0, brep::geom::norm(g) / l2.max(1e-300), brep::geom::norm(g), l2.sqrt() / sag); }
                e.0 += n.iter().filter(|n| brep::geom::dot(g, n.map(|x| x as f64)) < 0.0).count();
                e.1 += 3;
            }
            let by_id: std::collections::HashMap<u32, &cgmir::cgm::Face> = m.faces.iter().map(|f| (f.id, f)).collect();
            for (id, (bad, all)) in per.iter().filter(|x| x.1 .0 > 0) { eprintln!("normals: face {id} surface kind {} sense {} {bad} of {all} corners opposite", m.surface_kinds[by_id[id].surface], by_id[id].sense); }
        }
        if brep::debug("faces") {
            // largest faces by mesh area, with surface kind and p-curve kinds
            let mut area = vec![0.0f64; mesh.faces.len()];
            for (t, &f) in mesh.tris.iter().zip(&mesh.tri_face) {
                let [a, b, c] = t.map(|i| mesh.p[i as usize]);
                area[f as usize] += 0.5 * brep::geom::norm(brep::geom::cross(brep::geom::sub(b, a), brep::geom::sub(c, a)));
            }
            let by_id: std::collections::HashMap<u32, &cgmir::cgm::Face> = m.faces.iter().map(|f| (f.id, f)).collect();
            let mut order: Vec<usize> = (0..area.len()).collect();
            order.sort_by(|&x, &y| area[y].total_cmp(&area[x]));
            for &i in order.iter().take(5) {
                let fc = by_id[&mesh.faces[i].0];
                let mut pk: Vec<u32> = fc.loops.iter().flat_map(|l| l.clone()).map(|c| m.pcurve_kinds[m.coedges[c].pcurve]).collect();
                pk.sort_unstable();
                pk.dedup();
                eprintln!("face {} surface kind {} p-curves {pk:?} area {:.3e}", fc.id, m.surface_kinds[fc.surface], area[i]);
            }
        }
        for (id, why) in &mesh.failed { eprintln!("{f}: face {id}: {why}"); }
        for (id, dev) in &mesh.coarse { eprintln!("{f}: face {id}: coarse (refinement budget ran out, deviation {:.2e} of sag {sag:.2e})", dev); }
        if let Some(dir) = &out {
            let name = f.rsplit('/').next().unwrap().trim_end_matches(".cgmir");
            write_mesh(dir, name, mesh.into_tess(), sag);
        } else if let Some(out) = &stl {
            let mut w = std::io::BufWriter::new(std::fs::File::create(out).expect("cannot create the STL"));
            w.write_all(&[0u8; 80]).unwrap();
            w.write_all(&(mesh.tris.len() as u32).to_le_bytes()).unwrap();
            for t in &mesh.tris {
                w.write_all(&[0u8; 12]).unwrap();
                for &k in t { for c in mesh.p[k as usize] { w.write_all(&(c as f32).to_le_bytes()).unwrap(); } }
                w.write_all(&[0u8; 2]).unwrap();
            }
        }
    }
    std::process::exit((bad > 0) as i32);
}
