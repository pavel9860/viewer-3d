//! brep CLI.
//!   brep check FILE.stp|LIST.tsv          import + validate
//!   brep bool FILE.stp|LIST.tsv [SHELLS]  booleans of the largest closed shells with a cylinder through them
//!   brep assembly FILE.stp [GT.tsv]       product structure, placements and instances; with a ground-truth occurrence table
//!                                         (cadcore/tools/step_assembly_gt.py) the deviation of every placement
//!   brep step-report FILE|LIST.tsv|DIR [--timeout S]
//!       per file, every entity type the reader did not use (count per type), the warnings and what was imported
//!       (faces, solids and cavities, colours, triangulated sets); totals over all files at the end
//!   brep write IN.stp OUT.stp [--ap214] [--name NAME] [--fit-tol MM]
//!       import in the file's own units and write the exact B-rep as STEP (AP242, or AP214); prints what was
//!       approximated (the loss list)
//!   brep roundtrip FILE.stp|LIST.tsv [--ap214]
//!   brep ir FILE.stp|LIST.tsv [OUT.cgmir]  (write CGM IR, read it back, mesh it, compare with the body's exact area and volume)
//!       write each file to memory and read it back: topology counts, geometry deviation, volume, area, validator,
//!       a second write; read and write times
//!   brep mesh FILE.stp|LIST.tsv [CHORD] [--out DIR] [--instanced]
//!       sew open shells, tessellate (chord relative to the model diagonal, default 1e-3; edges at 0.1 x chord, or
//!       --edge-ratio R x chord); --out writes DIR/<name>.kin2 (triangles, detail levels, corner normals, edge
//!       polylines: format in meshio::kins2) and DIR/index.json for the web viewer; --instanced writes an assembly with
//!       repeated parts as a KINS file (each part once, instances placed: meshio::kins2)
use brep::boolean::{boolean, Op};
use brep::geom::*;
use brep::topo::*;
use brep::{check, make, mesh};
use std::time::Instant;

use brep::par::WORKERS;
fn ms(t: Instant) -> f64 { t.elapsed().as_secs_f64() * 1e3 }
fn base(f: &str) -> &str { f.rsplit('/').next().unwrap() }
fn import(f: &str) -> Option<step::Import> { step::import(f).map_err(|e| println!("{f}: {e}")).ok() }

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 { eprintln!("usage: brep check|bool|mesh FILE.stp|LIST.tsv [SHELLS|CHORD] [--out DIR]"); std::process::exit(2); }
    let files: Vec<String> = if std::path::Path::new(&args[2]).is_dir() { step_files(&args[2]) } else if args[2].ends_with(".tsv") { std::fs::read_to_string(&args[2]).unwrap().lines().filter(|l| !l.is_empty()).map(|l| l.rsplit('\t').next().unwrap().to_string()).collect() } else { vec![args[2].clone()] };
    let bad = match args[1].as_str() {
        "check" => files.iter().map(|f| check_file(f)).sum::<usize>(),
        "bool" => { let n = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(2); files.iter().map(|f| bool_file(f, n)).sum() }
        "step-report" => {
            let limit = args.iter().position(|a| a == "--timeout").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(60.0);
            step_report(&files, limit)
        }
        "write" => write_file(&args),
        "ir" => files.iter().map(|f| ir_file(f, args.get(3).filter(|_| !args[2].ends_with(".tsv")))).sum(),
        "roundtrip" => { let ap214 = args.iter().any(|a| a == "--ap214"); files.iter().map(|f| roundtrip_file(f, ap214)).sum() }
        "assembly" => files.iter().map(|f| assembly_file(f, args.get(3).map(|s| s.as_str()))).sum(),
        "mesh" => {
            let out = args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)).cloned();
            let c = args.get(3).filter(|a| !a.starts_with("--")).and_then(|s| s.parse().ok()).unwrap_or(1e-3);
            let er = args.iter().position(|a| a == "--edge-ratio").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(brep::tess::Opts::default().edge_ratio);
            let inst = args.iter().any(|a| a == "--instanced");
            let q = args.iter().any(|a| a == "--quality");
            files.iter().map(|f| mesh_file(f, c, er, out.as_deref(), inst, q)).sum()
        }
        _ => { eprintln!("unknown command {}", args[1]); 2 }
    };
    std::process::exit((bad > 0) as i32);
}

fn check_file(f: &str) -> usize {
    let t0 = Instant::now();
    let Some(im) = import(f) else { return 1 };
    let ti = ms(t0);
    let t1 = Instant::now();
    let r = check::check(&im.body, 7, WORKERS);
    let mm = |x: f64| x * im.diag;
    println!("{:<26} {} | import {ti:.0} ms, check {:.0} ms | violations {} (open loops {}, edge use {}, orientation {}, vertex off curve {}, edge off surface {}) | non-manifold {} | max dev vertex {:.1e} mm edge {:.1e} mm | no curve {} | unsupported {:?}",
        base(f), im.body.stats(), ms(t1), r.violations(), r.loops_open, r.edge_use, r.orientation, r.vertex_off_curve, r.edge_off_surface, r.nonmanifold, mm(r.max_vertex_dev), mm(r.max_edge_dev), r.edges_without_curve, im.unsupported);
    r.violations()
}

fn write_opts(args: &[String]) -> step::step_write::Options {
    let arg = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1));
    let mut o = step::step_write::Options::default();
    if args.iter().any(|a| a == "--ap214") { o.schema = step::step_write::Schema::Ap214; }
    if let Some(n) = arg("--name") { o.name = n.clone(); }
    if let Some(t) = arg("--fit-tol").and_then(|t| t.parse().ok()) { o.fit_tol = t; }
    o
}
fn import_model(f: &str) -> std::io::Result<step::Import> {
    let raw = std::fs::read(f)?;
    step::from_bytes_in(&raw, WORKERS, step::Units::Model).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

fn write_file(args: &[String]) -> usize {
    let (Some(inp), Some(out)) = (args.get(2), args.get(3)) else { eprintln!("usage: brep write IN.stp OUT.stp [--ap214] [--name NAME] [--fit-tol MM]"); return 2 };
    let im = match import_model(inp) { Ok(i) => i, Err(e) => { println!("{inp}: {e}"); return 1 } };
    let mut o = write_opts(args);
    if !args.iter().any(|a| a == "--name") { o.name = out.rsplit('/').next().unwrap().trim_end_matches(".stp").trim_end_matches(".step").to_string(); }
    let t = Instant::now();
    match step::step_write::write(&im.body, &o) {
        Ok(w) => {
            let ms = ms(t);
            if let Err(e) = std::fs::write(out, &w.bytes) { println!("{out}: {e}"); return 1; }
            println!("{out}: {} | {} entities, {:.2} MB in {ms:.0} ms | loss list: {}", im.body.stats(), w.entities, w.bytes.len() as f64 / 1e6, if w.losses.is_empty() { "empty".to_string() } else { w.losses.to_string() });
            0
        }
        Err(e) => { println!("{out}: {e}"); 1 }
    }
}

/// import (the file's own units), write, read back, compare
fn roundtrip_file(f: &str, ap214: bool) -> usize {
    use step::step_write::{write, Options, Schema};
    let size = std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
    let t0 = Instant::now();
    let im = match import_model(f) { Ok(i) => i, Err(e) => { println!("{f}: {e}"); return 1 } };
    let read = ms(t0);
    let o = Options { schema: if ap214 { Schema::Ap214 } else { Schema::Ap242 }, name: base(f).to_string(), ..Default::default() };
    let t1 = Instant::now();
    let w = match write(&im.body, &o) { Ok(w) => w, Err(e) => { println!("{:<26} write failed: {e}", base(f)); return 1 } };
    let wr = ms(t1);
    let t2 = Instant::now();
    let back = match step::from_bytes_in(&w.bytes, WORKERS, step::Units::Model) { Ok(i) => i, Err(e) => { println!("{:<26} read back failed: {e}", base(f)); return 1 } };
    let rb = ms(t2);
    let c = brep::roundtrip::compare(&im.body, &back.body, WORKERS);
    let again = write(&back.body, &o).ok().map(|x| x.bytes == w.bytes);
    let mb = |b: usize| b as f64 / 1e6;
    let bad = (!c.counts_equal()) as usize + (c.topology > 0) as usize + (c.violations[1] > c.violations[0]) as usize + (c.volume_err() > 1e-9) as usize + (c.area_err() > 1e-9) as usize;
    println!("{:<26} {:.2} MB {} faces | read {read:.0} ms ({:.0} MB/s) | write {wr:.0} ms ({:.0} MB/s, {:.2} MB) | read back {rb:.0} ms | counts {} | topology diffs {} | dev vertex {:.1e} edge {:.1e} face {:.1e} | volume {:.3e} err {:.1e} | area err {:.1e} | violations {} -> {} | second write identical {} | losses: {}",
        base(f), mb(size as usize), c.counts[0].1, mb(size as usize) / (read / 1e3), mb(w.bytes.len()) / (wr / 1e3), mb(w.bytes.len()),
        if c.counts_equal() { "equal".to_string() } else { format!("{:?} vs {:?}", c.counts[0], c.counts[1]) }, c.topology, c.vertex_dev, c.edge_dev, c.face_dev, c.volume[0], c.volume_err(), c.area_err(), c.violations[0], c.violations[1],
        again.map_or("n/a".to_string(), |x| x.to_string()), if w.losses.is_empty() { "none".to_string() } else { w.losses.to_string() });
    bad
}

/// A (op) B for the `n` largest closed shells A of the file and a z-cylinder B through A's box centre.
/// No ground truth: checks are the validator, arrangement health and the volume identities
/// V(A-B) + V(A^B) = V(A) and V(AuB) = V(A) + V(B) - V(A^B).
fn bool_file(f: &str, n: usize) -> usize {
    let Some(im) = import(f) else { return 1 };
    let b = &im.body;
    let mut shells: Vec<&Shell> = b.shells.iter().map(|x| x.1).filter(|s| s.closed).collect();
    shells.sort_by_key(|s| std::cmp::Reverse(s.faces.len()));
    let mut bad = 0;
    for (si, sh) in shells.iter().take(n).enumerate() {
        let a = b.extract(&sh.faces);
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for (_, v) in a.vertices.iter() { for k in 0..3 { lo[k] = lo[k].min(v.p[k]); hi[k] = hi[k].max(v.p[k]); } }
        let c = mulv(addv(lo, hi), 0.5);
        let r = 0.2 * (hi[0] - lo[0]).min(hi[1] - lo[1]).max(1e-3);
        let cyl = make::cylinder(c, r, (hi[2] - lo[2]).max(r), [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let vol = |x: &Body| mesh::volume(x, &x.faces.ids().collect::<Vec<_>>());
        let (va, ba) = vol(&a);
        let vb = vol(&cyl).0;
        let mut v = [0.0; 3];
        let mut line = format!("{:<26} shell {si} ({} faces) V(A) {va:.4e}{}", base(f), sh.faces.len(), if ba > 0 { format!(" [{ba} faces lost area]") } else { String::new() });
        for (k, op) in [Op::Difference, Op::Intersection, Op::Union].into_iter().enumerate() {
            let t0 = Instant::now();
            let (res, st) = boolean(&a, &cyl, op, WORKERS);
            let t = ms(t0);
            let rep = check::check(&res, 5, WORKERS);
            let (vr, br) = vol(&res);
            v[k] = vr;
            if brep::debug("check") && rep.edge_use > 0 { unmatched(&res); }
            let fail = st.dangling + st.on + rep.violations() + br;
            bad += fail;
            line += &format!(" | {op:?} {} faces {t:.0} ms{}", res.faces.len(), if fail > 0 { format!(" FAIL dangling {} on {} violations {} (open {}, use {}, orient {}, vtx {}, edge {}) lost-area {br}", st.dangling, st.on, rep.violations(), rep.loops_open, rep.edge_use, rep.orientation, rep.vertex_off_curve, rep.edge_off_surface) } else { String::new() });
        }
        let id1 = (v[0] + v[1] - va).abs() / va.abs().max(1e-30);
        let id2 = (v[2] - (va + vb - v[1])).abs() / v[2].abs().max(1e-30);
        println!("{line} | identities {id1:.1e} {id2:.1e}");
    }
    bad
}

/// debug: closed-shell edges with unbalanced use, with the STEP ids of the faces they came from
fn unmatched(r: &Body) {
    let mut uses: std::collections::HashMap<Id<Edge>, Vec<(u32, bool)>> = Default::default();
    for (fid, _) in r.faces.iter() { for ce in r.face_coedges(fid) { uses.entry(ce.edge).or_default().push((fid.0, ce.sense)); } }
    for (e, u) in uses { let f = u.iter().filter(|x| x.1).count(); if 2 * f != u.len() {
        let ed = r.edges.get(e);
        let fs: Vec<String> = u.iter().map(|(fi, s)| { let o = r.faces.get(Id::new(*fi as usize)).origin; format!("{}{}", if o.src > 0 { format!("A#{}", o.src) } else { "B".into() }, if *s { "+" } else { "-" }) }).collect();
        eprintln!("  unmatched edge {e:?} origin {:?} {:?} -> {:?} faces {fs:?}", ed.origin, r.vertices.get(ed.v[0]).p, r.vertices.get(ed.v[1]).p);
    } }
}

/// tessellate every shell; closed shells must give closed meshes. Volume and area vs the exact face integrals are
/// indicators (area per face catches facets that cut across their surface, which volume does not).
fn mesh_file(f: &str, chord: f64, edge_ratio: f64, out: Option<&str>, instanced: bool, quality: bool) -> usize {
    use brep::tess::{open_edges, tessellate, Opts};
    let Some(mut im) = import(f) else { return 1 };
    let tol = im.body.tol;
    let sewn = brep::sew::sew(&mut im.body, tol);
    let sew_note = if sewn.free_before > 0 {
        format!(" | sewn: {} free edges -> {}, {} shells -> {} ({} closed), {} orientation conflicts", sewn.free_before, sewn.free_after, sewn.shells_before, sewn.shells_after, sewn.closed_after, sewn.conflicts)
    } else { String::new() };
    let b = &im.body;
    let o = Opts { chord, edge_ratio, ..Default::default() };
    // tessellation time only: the exact volume and area checks are not part of it
    let mut t = 0.0;
    let (mut open, mut nonman, mut empty, mut coarse, mut dev, mut vrel) = (0, 0, 0, 0, 0.0f64, 0.0f64);
    let (mut mv, mut ev) = (0.0, 0.0);
    let (mut ma, mut ea, mut arel) = (0.0, 0.0, 0.0f64);
    let mut all = brep::tess::Mesh::default();
    // one tessellation over every shell's faces (shells share no edges; a sewn model has thousands of small shells,
    // and meshing them one by one left the workers idle), then the checks per shell on its part of the mesh
    let shells: Vec<&Shell> = b.shells.iter().map(|(_, sh)| sh).collect();
    let faces: Vec<Id<Face>> = shells.iter().flat_map(|sh| sh.faces.iter().copied()).collect();
    let t0 = Instant::now();
    let (whole, st) = tessellate(b, &faces, &o, WORKERS);
    if let Some(id) = brep::debug_face() {
        // the B-rep edges of that face as the mesh has them
        let src = |f: u32| if f == u32::MAX { 0 } else { b.faces.get(faces[f as usize]).origin.src };
        for e in whole.edges.iter().filter(|e| e.faces.iter().any(|&f| f != u32::MAX && src(f) == id)) {
            eprintln!("  mesh edge of STEP face {id}: edge #{} {:?} faces STEP {:?} {} points, first {:?}", b.edges.get(Id::new(e.id as usize)).origin.src, e.kind, e.faces.map(src), e.pts.len(), e.pts[0]);
        }
    }
    t += ms(t0);
    if quality {
        // one JSON line: the visual error of this tessellation. Deviations are fractions of the model diagonal (the chord's unit):
        // largest and 99th percentile (per triangle: its edges' and centroid's distance to the exact surface, as the refinement measures it;
        // the percentile is the upper end of a histogram bin, 19 % wide), and the angle between the corners' exact normals and the facet's
        let (nmax, n99, n99a, nflip) = brep::tess::normal_deviation(&whole);
        let d99 = brep::refine::dev_quantile(&st.dev_hist, 0.99) * chord;
        println!("{{\"file\":\"{}\",\"chord\":{chord:e},\"edge_ratio\":{edge_ratio},\"tris\":{},\"ms\":{t:.1},\"diag_mm\":{:.6e},\"dev_max\":{:.4e},\"dev_p99\":{d99:.4e},\"normal_max_deg\":{nmax:.3},\"normal_p99_deg\":{n99:.3},\"normal_p99_area_deg\":{n99a:.3},\"normal_flipped\":{nflip:.4},\"coarse\":{},\"empty\":{},\"hist\":{:?}}}", base(f), whole.tri.len(), im.diag, st.max_dev, st.coarse, st.empty, st.dev_hist);
    }
    empty += st.empty;
    coarse += st.coarse;
    dev = dev.max(st.max_dev);
    let tris = whole.tri.len();
    // area per face, mesh vs exact (one parallel pass over all faces)
    let mut fa = vec![0.0f64; faces.len()];
    for (t, &fi) in whole.tri.iter().zip(&whole.face) { let [p, q, r] = t.map(|i| whole.pos[i as usize]); fa[fi as usize] += 0.5 * norm(cross(sub(q, p), sub(r, p))); }
    let ex = brep::par::map(faces.len(), WORKERS, |i| mesh::area_of(b, &faces[i..i + 1]).0);
    for (a, e) in fa.iter().zip(&ex) { ma += a; ea += e; arel = arel.max((a - e).abs() / e.abs().max(1e-30)); }
    // closure and volume per closed shell, on its triangles
    let mut start = 0u32;
    for sh in &shells {
        let end = start + sh.faces.len() as u32;
        if sh.closed {
            let mut m = brep::tess::Mesh::default();
            for (t, &f) in whole.tri.iter().zip(&whole.face) { if f >= start && f < end { m.tri.push(*t); m.face.push(f - start); } }
            let (op, nm) = open_edges(&m);
            if op + nm > 0 && brep::debug("check") { m.pos = whole.pos.clone(); mesh_defects(b, &sh.faces, &m); }
            open += op;
            nonman += nm;
            let (v, _) = mesh::volume(b, &sh.faces);
            let p = |i: u32| whole.pos[i as usize];
            let mvs = m.tri.iter().map(|t| dot(p(t[0]), cross(p(t[1]), p(t[2])))).sum::<f64>() / 6.0;
            mv += mvs;
            ev += v;
            vrel = vrel.max((mvs - v).abs() / v.abs().max(1e-30));
        }
        start = end;
    }
    let mut diag = im.diag;
    let mut placed_note = String::new();
    let mut tree: Option<String> = None;
    let mut placed_levels: Option<Vec<step::assembly::PlacedLevel>> = None;
    let mut placed_colors: Option<Vec<u32>> = None;
    let mut scene: Option<step::assembly::Instanced> = None;
    if out.is_some() {
        all = whole;
        // an assembly is written placed: each part tessellated once, instances baked (or, with --instanced, kept as instances;
        // an assembly the instanced file cannot hold is baked)
        if instanced {
            match std::fs::read(f).map_err(|e| e.to_string()).and_then(|raw| step::assembly::placed_instanced(&raw, chord, edge_ratio, WORKERS).map_err(|e| e.to_string())) {
                Ok(Some(p)) => {
                    placed_note = format!(" | assembly: {} instances of {} parts ({} triangles placed, {} notes)", p.structure.instances.len(), p.parts, p.scene.triangles(), p.structure.notes.len());
                    for n in &p.structure.notes { eprintln!("  note: {n}"); }
                    scene = Some(p);
                }
                Ok(None) => {}
                Err(e) => placed_note = format!(" | instanced file FAILED ({e}), baked instead"),
            }
        }
        if scene.is_none() { match std::fs::read(f).map_err(|e| e.to_string()).and_then(|raw| step::assembly::placed_mesh(&raw, chord, edge_ratio, WORKERS).map_err(|e| e.to_string())) {
            Ok(Some(p)) => {
                placed_note = format!(" | assembly: {} instances of {} parts -> {} triangles ({} notes)", p.structure.instances.len(), p.parts, p.mesh.tri.len(), p.structure.notes.len());
                for n in &p.structure.notes { eprintln!("  note: {n}"); }
                diag = p.diag;
                tree = Some(p.tree);
                all = p.mesh;
                placed_levels = Some(p.levels);
                placed_colors = Some(p.colors);
            }
            Ok(None) => {}
            Err(e) => placed_note = format!(" | assembly placement FAILED: {e}"),
        } }
    }
    let mut lods = String::new();
    if let (Some(dir), Some(p)) = (out, &scene) {
        let t1 = Instant::now();
        let name = format!("{}.kin2", base(f).trim_end_matches(".stp"));
        meshio::kins2::write(dir, &name, &p.scene).unwrap();
        lods = format!(" | KINS file: {} levels ({}) in {:.0} ms", p.scene.errs.len(), p.scene.errs.iter().map(|e| format!("{e:.1e}")).collect::<Vec<_>>().join(" "), ms(t1));
    } else if let Some(dir) = out {
        let t1 = Instant::now();
        // tolerances from a quarter of the chord, doubling; an assembly's levels come from its parts (simplified once, the
        // instances baked), a single body's from the whole mesh. Corner normals are exact: the surface evaluated at the
        // simplified vertices (the nearest full-mesh vertex's normal where that fails)
        let mut fell = (0usize, 0usize);
        let (mut lv, mut ln): (Vec<brep::simplify::Level>, Vec<Vec<brep::mesh_attr::Corner>>) = match placed_levels {
            Some(pl) => { fell = pl.iter().map(|l| (l.fell, 3 * l.tri.len())).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)); pl.into_iter().map(|l| (brep::simplify::Level { pos: l.pos, tri: l.tri, tag: l.tag, err: l.err }, l.nrm)).unzip() }
            None => {
                let tols: Vec<f64> = (0..10).map(|k| 0.25 * chord * (1u64 << k) as f64).collect();
                let lv = brep::simplify::levels(&all.pos, &all.tri, &all.face, &tols, WORKERS);
                let ln = lv.iter().map(|l| {
                    let fb = brep::mesh_attr::transfer_normals(&all, &l.pos, &l.tri, &l.tag, WORKERS);
                    let (n, f) = brep::mesh_attr::exact_normals(b, &faces, &l.pos, &l.tri, &l.tag, 2.0 * (l.err + chord), &fb, WORKERS);
                    fell.0 += f;
                    fell.1 += 3 * l.tri.len();
                    n
                }).collect();
                (lv, ln)
            }
        };
        // colours per face id; triangulated sets with no exact counterpart are added as faces after the B-rep faces
        let placed = placed_colors.is_some();
        let mut colors = placed_colors.unwrap_or_else(|| im.face_colors(&faces));
        let loose: Vec<&step::tessellated::TriSet> = im.loose_tess().collect();
        if placed && !loose.is_empty() { placed_note += &format!(" | {} triangulated sets placed with their parts (assembly)", loose.len()); }
        if !placed && !loose.is_empty() {
            let base = colors.len() as u32;
            let with_nrm = all.nrm.len() == all.tri.len();
            step::tessellated::append(&mut all.pos, &mut all.tri, &mut all.face, with_nrm.then_some(&mut all.nrm), base, &loose);
            for (l, n) in lv.iter_mut().zip(ln.iter_mut()) { step::tessellated::append(&mut l.pos, &mut l.tri, &mut l.tag, Some(n), base, &loose); }
            colors.extend(loose.iter().map(|t| im.styles.leaf.get(&t.id).copied().unwrap_or(0)));
            placed_note += &format!(" | {} triangulated sets added ({} triangles)", loose.len(), loose.iter().map(|t| t.tri.len()).sum::<usize>());
        }
        lods = format!(" | levels {} in {:.0} ms | level corners on the nearest-vertex normal {} of {}", lv.iter().map(|l| format!("{}@{:.1e}", l.tri.len(), l.err)).collect::<Vec<_>>().join(" "), ms(t1), fell.0, fell.1);
        write_mesh(dir, base(f), &all, chord, &lv, &ln, diag, tree.as_deref(), &colors);
    }
    let bad = open + empty + coarse;
    println!("{:<26} {} faces -> {tris} triangles in {t:.0} ms | open edges {open} non-manifold {nonman} | empty faces {empty} coarse {coarse} | max dev {:.1e} mm | volume mesh/exact {:.6} (worst shell rel {vrel:.1e}) | area mesh/exact {:.6} (worst face rel {arel:.1e}){sew_note}{placed_note}{lods}{}",
        base(f), b.faces.len(), dev * im.diag, mv / ev, ma / ea, if bad > 0 { " FAIL" } else { "" });
    bad
}

/// debug: non-manifold mesh edges and open mesh edges by face (STEP ids)
fn mesh_defects(b: &Body, faces: &[Id<Face>], m: &brep::tess::Mesh) {
    let src = |i: usize| b.faces.get(faces[m.face[i] as usize]).origin.src;
    let mut d: std::collections::HashMap<(u32, u32), Vec<usize>> = Default::default();
    for (i, t) in m.tri.iter().enumerate() { for k in 0..3 { d.entry((t[k], t[(k + 1) % 3])).or_default().push(i); } }
    let mut open: std::collections::BTreeMap<u32, usize> = Default::default();
    for (e, ts) in &d {
        let back = d.get(&(e.1, e.0)).map_or(0, |x| x.len());
        if back == 0 { for &i in ts { *open.entry(src(i)).or_default() += 1; if brep::debug_face() == Some(src(i)) { eprintln!("  open edge of STEP face {}: {:?} -> {:?}", src(i), m.pos[e.0 as usize], m.pos[e.1 as usize]); } } }
        if e.0 < e.1 && ts.len() + back > 2 { eprintln!("  non-manifold mesh edge {:?} -> {:?} faces STEP {:?}", m.pos[e.0 as usize], m.pos[e.1 as usize], ts.iter().chain(d.get(&(e.1, e.0)).into_iter().flatten()).map(|&i| src(i)).collect::<Vec<_>>()); }
    }
    if !open.is_empty() { eprintln!("  open edges by face (STEP id: count): {open:?}"); }
}

/// DIR/NAME.kin2 for the viewer (`meshio::kins2`), with the detail levels
fn write_mesh(dir: &str, name: &str, m: &brep::tess::Mesh, err: f64, lv: &[brep::simplify::Level], ln: &[Vec<brep::mesh_attr::Corner>], scale: f64, tree: Option<&str>, colors: &[u32]) {
    let levels = lv.iter().zip(ln).map(|(l, n)| meshio::kins2::level_of(l, n)).collect();
    let file = format!("{}.kin2", name.trim_end_matches(".stp"));
    meshio::kins2::write(dir, &file, &meshio::kins2::Scene::flat(m, err, levels, scale, tree, colors)).unwrap();
}

/// product structure of a file; with a ground-truth table, the placements compared
fn assembly_file(f: &str, gt: Option<&str>) -> usize {
    let t0 = Instant::now();
    let raw = std::fs::read(f).unwrap();
    let (m, _) = match step::model(&raw, WORKERS) { Ok(x) => x, Err(e) => { println!("{f}: {e}"); return 1; } };
    let st = match step::assembly::structure(&raw, &m) { Ok(s) => s, Err(e) => { println!("{f}: {e}"); return 1; } };
    let parts: std::collections::HashSet<u32> = st.instances.iter().map(|i| i.node).collect();
    println!("{:<26} {} occurrences, {} parts, {} instances ({} faces placed), {} notes | {:.0} ms", base(f), st.occurrences.len(), parts.len(), st.instances.len(), st.instances.iter().map(|i| st.nodes[&i.node].len()).sum::<usize>(), st.notes.len(), ms(t0));
    for n in &st.notes { println!("  note: {n}"); }
    let Some(gt) = gt else { return st.notes.len() };
    // ground truth rows by (name, parent, child): x y z axes then translation
    let mut rows: std::collections::HashMap<(String, u32, u32), Vec<[f64; 12]>> = Default::default();
    let mut total = 0;
    for l in std::fs::read_to_string(gt).unwrap().lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let c: Vec<&str> = l.split('\t').collect();
        let v: Vec<f64> = c[3].split_whitespace().map(|x| x.parse().unwrap()).collect();
        rows.entry((c[0].to_string(), c[1].parse().unwrap(), c[2].parse().unwrap())).or_default().push(v.try_into().unwrap());
        total += 1;
    }
    let (mut matched, mut missing, mut worst) = (0, 0, 0.0f64);
    for o in &st.occurrences {
        let ent = m.e.ent(o.nauo).unwrap();
        let name = step::first_string(&raw, ent.at as usize).unwrap_or_default();
        let Some(g) = rows.get_mut(&(name, o.parent, o.child)).and_then(|q| if q.is_empty() { None } else { Some(q.remove(0)) }) else { missing += 1; continue };
        let r = o.local.r;
        let ours = [r[0][0], r[1][0], r[2][0], r[0][1], r[1][1], r[2][1], r[0][2], r[1][2], r[2][2], o.local.t[0], o.local.t[1], o.local.t[2]];
        worst = worst.max(ours.iter().zip(&g).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max));
        matched += 1;
    }
    let extra: usize = rows.values().map(|q| q.len()).sum();
    println!("  ground truth: {total} rows, {matched} matched, {missing} occurrences without a row, {extra} rows without an occurrence, max deviation {worst:.3e}");
    missing + extra + (worst > 1e-9) as usize
}

/// import, write the CGM IR, read it back through `Model::read`, mesh it and compare with the body's exact volume and area
fn ir_file(f: &str, out: Option<&String>) -> usize {
    use cgmir::{cgm::Model, cgm_mesh, cgm_write};
    let im = match import_model(f) { Ok(i) => i, Err(e) => { println!("{f}: {e}"); return 1 } };
    let t = Instant::now();
    let w = match cgm_write::write(&im.body, &cgm_write::Options::default()) { Ok(w) => w, Err(e) => { println!("{:<26} write failed: {e}", base(f)); return 1 } };
    let wr = ms(t);
    if let Some(o) = out { if let Err(e) = std::fs::write(o, &w.bytes) { println!("{o}: {e}"); return 1; } }
    let tr = Instant::now();
    let m = match Model::read(&w.bytes) { Ok(m) => m, Err(e) => { println!("{:<26} read back failed: {e}", base(f)); return 1 } };
    let rd = ms(tr);
    let bad = m.bad_surface.iter().chain(&m.bad_pcurve).filter(|x| x.is_some()).count();
    let shells = cgm_mesh::shown_shells(&m, true);
    let bb = cgm_mesh::edge_bbox(&m, &shells);
    let size = (0..3).map(|k| bb[k + 3] - bb[k]).fold(0.0, f64::max);
    let t = Instant::now();
    let mesh = cgm_mesh::tessellate(&m, 1e-4 * size, &shells, WORKERS);
    let mt = ms(t);
    let s = cgm_mesh::stats(&mesh);
    let b = &im.body;
    let vol: f64 = b.shells.iter().filter(|(_, s)| s.closed).map(|(_, s)| brep::mesh::volume(b, &s.faces).0).sum();
    let area = brep::mesh::area_of(b, &b.shell_faces().collect::<Vec<_>>()).0;
    let open_body = b.shells.iter().any(|(_, s)| !s.closed);
    println!("{:<26} {} faces | IR {:.2} MB in {wr:.0} ms (read {rd:.0} ms) | skipped {} | unusable records {bad} | mesh failed {} open edges {} non-manifold {}{} in {mt:.0} ms | volume err {:.1e} area err {:.1e} (chord 1e-4 of the size) | losses: {}",
        base(f), b.faces.len(), w.bytes.len() as f64 / 1e6, w.skipped, mesh.failed.len(), s.open_edges, s.nonmanifold_edges, if open_body { " (body has open shells)" } else { "" },
        (s.volume.abs() - vol).abs() / vol.abs().max(1e-300), (s.area - area).abs() / area.max(1e-300), if w.losses.is_empty() { "none".into() } else { w.losses.to_string() });
    for (id, why) in mesh.failed.iter().take(3) { println!("    face {id}: {}", why.chars().take(160).collect::<String>()); }
    (w.skipped + mesh.failed.len() + bad) as usize
}

/// the STEP files below a directory, sorted
fn step_files(dir: &str) -> Vec<String> {
    let mut out = vec![];
    let mut todo = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { if p.file_name().is_some_and(|n| n == "_redundant") { continue; } todo.push(p); continue; }  // samples/_redundant: moved by tools/sample_prune.py
            let ext = p.extension().and_then(|x| x.to_str()).map(|x| x.to_ascii_lowercase()).unwrap_or_default();
            if matches!(ext.as_str(), "stp" | "step" | "p21") { out.push(p.to_string_lossy().into_owned()); }
        }
    }
    out.sort();
    out
}

/// one `brep step-report` file: a thread with a time limit (a file past it is reported and abandoned)
fn analyze_limited(f: &str, limit: f64) -> Result<step::report::FileReport, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let path = f.to_string();
    std::thread::spawn(move || { let _ = tx.send(std::fs::read(&path).map_err(|e| e.to_string()).and_then(|raw| step::report::analyze(&raw, WORKERS).map_err(|e| e.to_string()))); });
    match rx.recv_timeout(std::time::Duration::from_secs_f64(limit)) { Ok(r) => r, Err(_) => Err(format!("time limit of {limit} s exceeded")) }
}

fn step_report(files: &[String], limit: f64) -> usize {
    use std::collections::BTreeMap;
    let mut tot = step::report::Report::default();
    let mut uns: BTreeMap<String, usize> = BTreeMap::new();
    let (mut ok, mut failed, mut faces, mut colored, mut solids, mut voids, mut tess, mut loose, mut notes, mut ms_sum) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0.0f64);
    let mut with_unconsumed = 0;
    for f in files {
        match analyze_limited(f, limit) {
            Err(e) => { failed += 1; println!("{:<30} FAILED: {e}", base(f)); }
            Ok(r) => {
                ok += 1;
                faces += r.faces; colored += r.coloured_faces; solids += r.solids; voids += r.voids; tess += r.tess_sets; loose += r.tess_loose; notes += r.tess_annotation; ms_sum += r.import_ms;
                with_unconsumed += (r.report.unconsumed_total() > 0) as usize;
                println!("{:<30} {} entities, {} unused | {} faces ({} coloured), {} shells, {} solids ({} cavities), {} triangulated sets ({} of the shape without exact geometry, {} annotation) | diagonal {:.4e} mm | {:.0} ms{}",
                    base(f), r.report.entities, r.report.unconsumed_total(), r.faces, r.coloured_faces, r.shells, r.solids, r.voids, r.tess_sets, r.tess_loose, r.tess_annotation, r.diag_mm, r.import_ms,
                    if r.unsupported.is_empty() { String::new() } else { format!(" | not built {:?}", r.unsupported) });
                let mut un: Vec<_> = r.report.unconsumed.iter().collect();
                un.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
                if !un.is_empty() { println!("  unused: {}", un.iter().map(|(k, n)| format!("{k} x{n}")).collect::<Vec<_>>().join(", ")); }
                for w in &r.report.warnings { println!("  warning: {w}"); }
                for (k, n) in r.unsupported { *uns.entry(k).or_default() += n; }
                tot.add(&r.report);
            }
        }
    }
    println!("\n== {} files: {ok} read, {failed} failed | {faces} faces ({colored} coloured), {solids} solids ({voids} cavities), {tess} triangulated sets ({loose} of the shape without exact geometry, {notes} annotation) | import {ms_sum:.0} ms", files.len());
    println!("== entities {}: used {}, unused {} in {with_unconsumed} files | {} warnings | not built {uns:?}", tot.entities, tot.consumed, tot.unconsumed_total(), tot.warnings.len());
    let mut un: Vec<_> = tot.unconsumed.iter().collect();
    un.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    println!("== unused entity types (instances):");
    for (k, n) in un { println!("   {n:>9}  {k}"); }
    failed
}
