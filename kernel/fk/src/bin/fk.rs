//! `fk run FILE.fk [--workers N] [--json [--brief]]` and `fk check FILE.fk`.
use fk::diag::Lines;
use fk::eval::Memo;
use fk::report::Json;
use std::process::ExitCode;

fn usage() -> ExitCode { eprintln!("usage: fk run FILE.fk [--workers N] [--json [--brief]]\n       fk check FILE.fk\n       fk describe FILE.fk [--section x|y|z=VALUE]...   (each exported solid as text)\n       fk mesh FILE.fk --out DIR [--chord C]   (each exported solid as DIR/NAME-K.mesh for web/view.html)\n       fk compare A.fk B.fk   (volumes of A - B and B - A between the first exported solids)\n       fk ops            (every op with its signature)"); ExitCode::from(2) }

fn print_diags(src: &str, diags: &[fk::diag::Diag]) {
    let lines = Lines::new(src);
    for d in diags {
        let (l, c) = lines.pos(d.span.lo as usize);
        eprintln!("error[{}] {}:{}: {}\n    {}", d.code, l, c, d.message, lines.text(l));
        if let Some(h) = &d.hint { eprintln!("    hint: {h}"); }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("ops") { for o in fk::ops::OPS { println!("{}", o.signature()); } return ExitCode::SUCCESS; }
    let (Some(cmd), Some(file)) = (args.first(), args.get(1)) else { return usage() };
    if cmd == "compare" { return compare(file, args.get(2).map(String::as_str)); }
    let Ok(src) = std::fs::read_to_string(file) else { eprintln!("cannot read {file}"); return ExitCode::from(2) };
    match cmd.as_str() {
        "check" => {
            let (g, diags, _) = fk::compile(&src);
            print_diags(&src, &diags);
            println!("{} items, {} graph nodes, {} errors", g.items.len(), g.nodes.len(), diags.len());
            if diags.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        "run" => {
            let mut workers = 4;
            let (mut json, mut brief) = (false, false);
            let mut it = args[2..].iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--json" => json = true,
                    "--brief" => brief = true,
                    "--workers" => match it.next().and_then(|n| n.parse().ok()) { Some(n) => workers = n, None => return usage() },
                    _ => return usage(),
                }
            }
            let run = fk::run(&src, &mut Memo::new(), workers);
            let rep = run.report();
            let rep_ok = matches!(rep.get("ok"), Some(Json::Bool(true)));
            if !json { summarize(&rep); } else { println!("{}", if brief { brief_of(rep) } else { rep }.render(true)); }
            if rep_ok { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        "describe" => {
            let mut cuts = vec![];
            let mut it = args[2..].iter();
            while let Some(a) = it.next() {
                let parsed = (a == "--section").then(|| it.next()).flatten().and_then(|c| c.split_once('=')).and_then(|(k, v)| Some((["x", "y", "z"].iter().position(|n| *n == k)?, v.parse::<f64>().ok()?)));
                match parsed { Some(c) => cuts.push(c), None => return usage() }
            }
            let run = fk::run(&src, &mut Memo::new(), 4);
            let rep = run.report();
            if !matches!(rep.get("ok"), Some(Json::Bool(true))) { summarize(&rep); return ExitCode::from(1); }
            let mut k = 0;
            for item in &run.graph.items {
                let fk::graph::Item::Export { arg, .. } = item else { continue };
                let v = run.eval.arg(arg);
                let fk::value::Value::Solid(b) = &*v else { continue };
                k += 1;
                println!("export {k}");
                let text = fk::describe::describe(b).and_then(|mut t| { for &(ax, at) in &cuts { t += &fk::describe::section(b, ax, at, 4)?; } Ok(t) });
                match text { Ok(t) => print!("{t}"), Err(e) => { eprintln!("error: {}", e.message); return ExitCode::from(1); } }
            }
            ExitCode::SUCCESS
        }
        "mesh" => {
            let (mut dir, mut chord) = (None, 0.01);
            let mut it = args[2..].iter();
            while let Some(a) = it.next() {
                match (a.as_str(), it.next()) {
                    ("--out", Some(d)) => dir = Some(d.clone()),
                    ("--chord", Some(c)) => match c.parse() { Ok(c) => chord = c, Err(_) => return usage() },
                    _ => return usage(),
                }
            }
            let Some(dir) = dir else { return usage() };
            let run = fk::run(&src, &mut Memo::new(), 4);
            let rep = run.report();
            if !matches!(rep.get("ok"), Some(Json::Bool(true))) { summarize(&rep); return ExitCode::from(1); }
            let stem = std::path::Path::new(file).file_stem().map_or("part".into(), |s| s.to_string_lossy().to_string());
            let mut k = 0;
            for item in &run.graph.items {
                let fk::graph::Item::Export { arg, .. } = item else { continue };
                let v = run.eval.arg(arg);
                let fk::value::Value::Solid(b) = &*v else { continue };
                k += 1;
                let name = format!("{stem}-{k}.mesh");
                if let Err(e) = write_mesh(b, chord, &dir, &name) { eprintln!("cannot write {dir}/{name}: {e}"); return ExitCode::from(2); }
                println!("{dir}/{name}");
            }
            ExitCode::SUCCESS
        }
        _ => usage(),
    }
}

/// The viewer's mesh file (the base block of `brep mesh --out`): u32 vertex count, u32 triangle count, f32 xyz per
/// vertex, u32 x3 per triangle, u32 face id per triangle, little-endian; DIR/index.json lists the files.
fn write_mesh(b: &brep::topo::Body, chord: f64, dir: &str, name: &str) -> std::io::Result<()> {
    let faces: Vec<_> = b.shell_faces().collect();
    let (m, _) = brep::tess::tessellate(b, &faces, &brep::tess::Opts { chord, ..Default::default() }, 4);
    let mut out: Vec<u8> = vec![];
    out.extend((m.pos.len() as u32).to_le_bytes());
    out.extend((m.tri.len() as u32).to_le_bytes());
    for p in &m.pos { for x in p { out.extend((*x as f32).to_le_bytes()); } }
    for t in &m.tri { for i in t { out.extend(i.to_le_bytes()); } }
    for f in &m.face { out.extend(f.to_le_bytes()); }
    std::fs::create_dir_all(dir)?;
    std::fs::write(format!("{dir}/{name}"), out)?;
    let idx = format!("{dir}/index.json");
    let mut list: Vec<String> = std::fs::read_to_string(&idx).ok().map(|s| s.trim().trim_matches(|c| c == '[' || c == ']').split(',').map(|x| x.trim().trim_matches('"').to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
    if !list.iter().any(|x| x == name) { list.push(name.to_string()); }
    list.sort();
    std::fs::write(idx, format!("[{}]", list.iter().map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(",")))
}

/// One line per binding, then diagnostics and stats.
fn summarize(rep: &Json) {
    let items = |k: &str| match rep.get(k) { Some(Json::Arr(v)) => v.iter().collect::<Vec<_>>(), _ => vec![] };
    for b in items("bindings").into_iter().chain(items("exports")) {
        let s = |k: &str| b.get(k).map(|j| j.render(false)).unwrap_or_default();
        let detail = ["metrics", "value", "error"].iter().find_map(|k| b.get(k)).map(|j| j.render(false)).unwrap_or_default();
        println!("{:<10} {:<7} {} {}", s("name").trim_matches('"'), s("kind").trim_matches('"'), detail, if s("cached") == "true" { "(cached)" } else { "" });
    }
    for a in items("asserts") { println!("assert {} {}", a.get("span").map(|j| j.render(false)).unwrap_or_default(), if matches!(a.get("pass"), Some(Json::Bool(true))) { "ok" } else { "FAILED" }); }
    if let Some(Json::Arr(ds)) = rep.get("diagnostics") {
        for d in ds { let f = |k: &str| d.get(k).map(|j| j.render(false)).unwrap_or_default(); eprintln!("error[{}] {}: {}\n    {}", f("code").trim_matches('"'), f("span").trim_matches('"'), f("message").trim_matches('"'), f("source").trim_matches('"')); if !matches!(d.get("hint"), Some(Json::Null) | None) { eprintln!("    hint: {}", f("hint").trim_matches('"')); } }
    }
    if let Some(s) = rep.get("stats") { println!("{}", s.render(false)); }
}

/// `--brief`: the report without the per-binding entries (exports, asserts, diagnostics and stats stay).
fn brief_of(rep: Json) -> Json {
    match rep { Json::Obj(f) => Json::Obj(f.into_iter().filter(|(k, _)| k != "bindings").collect()), j => j }
}

/// The first exported solid of a document, or the report's message.
fn first_export(file: &str) -> Result<std::sync::Arc<brep::topo::Body>, String> {
    let src = std::fs::read_to_string(file).map_err(|e| format!("cannot read {file}: {e}"))?;
    let run = fk::run(&src, &mut Memo::new(), 4);
    let solid = run.graph.items.iter().find_map(|it| match it { fk::graph::Item::Export { arg, .. } => Some(run.eval.arg(arg)), _ => None });
    match solid.as_deref() { Some(fk::value::Value::Solid(b)) => Ok(b.clone()), Some(fk::value::Value::Err(e)) => Err(format!("{file}: {}", e.message)), _ => Err(format!("{file}: no exported solid")) }
}

/// `fk compare A B`: the material in A and not in B, and in B and not in A; both 0 = the same solid.
fn compare(a: &str, b: Option<&str>) -> ExitCode {
    let Some(b) = b else { return usage() };
    let (x, y) = match (first_export(a), first_export(b)) { (Ok(x), Ok(y)) => (x, y), (Err(e), _) | (_, Err(e)) => { eprintln!("{e}"); return ExitCode::from(2); } };
    let diff = |p: &brep::topo::Body, q: &brep::topo::Body| -> Result<f64, String> {
        let (d, st) = brep::boolean::boolean(p, q, brep::boolean::Op::Difference, 4);
        if st.dangling > 0 || st.on > 0 { return Err(format!("boolean failed: {} dangling cut ends, {} unclassified regions", st.dangling, st.on)); }
        if d.shell_faces().next().is_none() { return Ok(0.0); }
        fk::ops::volume_of(&d).map_err(|e| e.message.to_string())
    };
    match (diff(&x, &y), diff(&y, &x), fk::ops::volume_of(&x)) {
        (Ok(p), Ok(q), Ok(v)) => { println!("volume A {v:.6}, A - B {p:.6}, B - A {q:.6}, relative {:.2e}", (p + q) / v.abs().max(1e-300)); if (p + q) <= 1e-6 * v.abs() { ExitCode::SUCCESS } else { ExitCode::from(1) } }
        (Err(e), _, _) | (_, Err(e), _) => { eprintln!("{e}"); ExitCode::from(2) }
        (_, _, Err(e)) => { eprintln!("{}", e.message); ExitCode::from(2) }
    }
}
