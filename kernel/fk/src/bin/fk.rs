//! `fk run FILE.fk [--workers N] [--json [--brief]]` and `fk check FILE.fk`.
use fk::diag::Lines;
use fk::eval::Memo;
use fk::report::Json;
use std::process::ExitCode;

fn usage() -> ExitCode { eprintln!("usage: fk run FILE.fk [--workers N] [--json [--brief]]\n       fk check FILE.fk\n       fk ops            (every op with its signature)"); ExitCode::from(2) }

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
        _ => usage(),
    }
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
