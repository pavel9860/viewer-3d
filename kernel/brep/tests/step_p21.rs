//! Part-21 reader: grammar snippets, malformed input (errors, never panics), piece boundaries, number parsing.
use brep::p21::{parse, parse_real, Arg, Model, T};

fn file(data: &str) -> Vec<u8> { format!("ISO-10303-21;\nHEADER;\nFILE_NAME('a;b');\nENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n").into_bytes() }
fn model(data: &str) -> Model { parse(&file(data), 1).unwrap() }
fn fails(data: &str) -> brep::p21::Error { parse(&file(data), 1).err().expect("must be rejected") }

#[test]
fn simple_entity_arguments() {
    let m = model("#1=THING('it''s; ok',#2,.T.,$,*,(1,(2.5E-1,-3.),()),\"1F\",-.5e+2,7);");
    let e = m.ent(1).unwrap();
    assert_eq!(m.name(e.ty), "THING");
    let a = m.args_of(e);
    assert_eq!(a.len(), 9);
    assert_eq!(a.get(0).unwrap(), Arg::Str);
    assert_eq!(a.rf(1).unwrap(), 2);
    assert!(a.is_enum(2, T));
    assert_eq!(a.opt_ref(3).unwrap(), None);
    assert_eq!(a.opt_ref(4).unwrap(), None);
    let l = a.list(5).unwrap();
    assert_eq!(l.num(0).unwrap(), 1.0);
    assert_eq!(l.list(1).unwrap().nums().unwrap(), vec![0.25, -3.0]);
    assert!(l.list(2).unwrap().is_empty());
    assert_eq!(a.get(6).unwrap(), Arg::Str);
    assert_eq!(a.num(7).unwrap(), -50.0);
    assert_eq!(a.num(8).unwrap(), 7.0);
}

#[test]
fn complex_entity_parts() {
    let m = model("#5=(BOUNDED_CURVE() B_SPLINE_CURVE(3,(#1,#2)) RATIONAL_B_SPLINE_CURVE((1.,2.)));");
    assert_eq!(m.args(5).unwrap().len(), 0); // first part
    assert_eq!(m.part(5, "B_SPLINE_CURVE").unwrap().unwrap().num(0).unwrap(), 3.0);
    assert_eq!(m.part(5, "RATIONAL_B_SPLINE_CURVE").unwrap().unwrap().list(0).unwrap().nums().unwrap(), vec![1.0, 2.0]);
    assert!(m.part(5, "NOPE").unwrap().is_none());
    assert_eq!(m.kind(m.ent(5).unwrap()), "BOUNDED_CURVE");
}

#[test]
fn typed_values() {
    let m = model("#7=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-7),#3,'d','e');");
    let (ty, v) = m.args(7).unwrap().typed(0).unwrap();
    assert_eq!(m.name(ty), "LENGTH_MEASURE");
    assert_eq!(v.num(0).unwrap(), 1e-7);
}

#[test]
fn comments_are_whitespace_and_strings_are_not() {
    let m = model("/* a ; ' comment */ #1 /* x */ = /* ' */ A('/* not a comment ; */') /* ; */ ;\n#2=B(#1); /* tail ' */");
    assert_eq!(m.ents().len(), 2);
    assert_eq!(m.args(2).unwrap().rf(0).unwrap(), 1);
}

#[test]
fn entities_are_sorted_by_id_and_found_by_slot() {
    let m = model("#30=A();\n#2=B();\n#1000000=C();");
    assert_eq!(m.ents().iter().map(|e| e.id).collect::<Vec<_>>(), vec![2, 30, 1000000]);
    assert_eq!(m.ent(1000000).map(|e| m.name(e.ty)).unwrap(), "C");
    assert!(m.ent(3).is_err());
}

#[test]
fn malformed_input_is_an_error_with_an_offset() {
    let cases = [
        "#1=A(1,2)", "#1=A(1,2", "#1=A('x);", "#1=A(1 2);", "#1=A(1,,2);", "#1=A(#);", "#1=A(1.2.3);", "#1=A(.T);", "#1=(A();", "#1=();",
        "#1=A();\n#1=B();", "#x=A();", "#1 A();", "#1=A(1e);", "#1=A(#99999999999);", "/* open", "#1=A(\"abc);", "#1=A(@);", "#1=;",
    ];
    for c in cases {
        let e = fails(c);
        assert!(e.at <= file(c).len(), "{c}: {e}");
    }
    assert!(parse(b"", 1).is_err());
    assert!(parse(b"ISO-10303-21;\nHEADER;\nENDSEC;\n", 1).is_err());
    let truncated = file("#1=A(1);\n#2=B(2);\n#3=C(3);");
    for cut in 0..truncated.len() { let _ = parse(&truncated[..cut], 1); }
    assert!(parse(&truncated[..truncated.len() - 30], 1).is_err());
    let deep = format!("#1=A({}{});", "(".repeat(10000), ")".repeat(10000));
    assert!(fails(&deep).msg.contains("nested"));
}

#[test]
fn bad_references_are_errors_not_panics() {
    let m = model("#1=A(#2,1.5);");
    assert!(m.args(1).unwrap().rf(0).is_ok());
    assert!(m.ent(2).is_err());
    assert!(m.args(1).unwrap().rf(1).is_err());
    assert!(m.args(1).unwrap().num(5).is_err());
    assert!(m.args(1).unwrap().list(0).is_err());
    let s = brep::step::from_bytes(&file("#1=VERTEX_POINT('',#9);\n#2=EDGE_CURVE('',#1,#1,#8,.T.);"), 1);
    assert!(s.is_err());
    let s = brep::step::from_bytes(&file("#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=VERTEX_POINT('',#1);\n#3=EDGE_CURVE('',#2,#7,#8,.T.);"), 1);
    assert!(s.err().unwrap().msg.contains("#7"));
}

/// a file larger than one piece whose strings contain fake statement starts: every worker count gives the same model
#[test]
fn piece_boundaries_are_verified() {
    let mut d = String::new();
    for i in 1..=60000 {
        match i % 3 {
            0 => d += &format!("#{i}=NOTE('x;\n#{}=FAKE(1);\n/* ; */ y');\n", i + 100000),
            1 => d += &format!("#{i}=P(({}.5,{}.25,-0.125E1),#{});\n", i, i % 7, i / 2 + 1),
            _ => d += &format!("#{i}=(A(1) B(#{i},.F.,'s''t'));\n"),
        }
    }
    let raw = file(&d);
    assert!(raw.len() > 3 << 19);
    let a = parse(&raw, 1).unwrap();
    for w in [2, 4, 7] {
        let b = parse(&raw, w).unwrap();
        assert_eq!(a.ents().len(), b.ents().len());
        for (x, y) in a.ents().iter().zip(b.ents()) {
            assert_eq!((x.id, x.at, a.kind(x)), (y.id, y.at, b.kind(y)));
            let (p, q) = (a.args_of(x), b.args_of(y));
            assert_eq!(p.len(), q.len());
            for i in 0..p.len() { assert_eq!(p.get(i), q.get(i)); }
        }
    }
    assert_eq!(a.ents().len(), 60000);
    assert!(a.ent(100003).is_err()); // FAKE statements live inside strings
}

/// a malformed statement far from the start is reported at its offset whatever the worker count
#[test]
fn errors_in_later_pieces_are_reported() {
    let mut d: String = (1..=30000).map(|i| format!("#{i}=P({i}.5,#1);\n")).collect();
    let at = file(&d).len() - 20;
    d += "#30001=P(1 2);\n";
    let raw = file(&d);
    for w in [1, 4] { let e = parse(&raw, w).err().unwrap(); assert!(e.at > at, "{e}"); }
}

fn std_bits(s: &str) -> Option<u64> { s.parse::<f64>().ok().map(f64::to_bits) }

#[test]
fn numbers_match_str_parse() {
    let mut cases: Vec<String> = ["0", "-0", "0.0", "-0.0", "1.", ".5", "+.5e1", "1e22", "1e23", "9007199254740993", "9007199254740992.5", "0.1", "0.3", "123456789012345678901234567890", "1.7976931348623157e308", "1e309", "4.9e-324", "1e-400", "2.2250738585072014e-308", "5e-324", "12345.678901234567", "-3.14159265358979323846", "1.E-3", "1e", "e1", ".", "-", "+", "1.2.3", "0x10", "1e+", "00012.5000"].map(String::from).to_vec();
    let mut x = 0x2545F4914F6CDD1Du64;
    for _ in 0..200000 {
        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
        let digits = 1 + (x % 19) as usize;
        let m = (x >> 8) % 10u64.pow(digits as u32);
        let s = m.to_string();
        let (i, f) = s.split_at((x >> 40) as usize % (s.len() + 1));
        let e = ((x >> 52) as i32 % 50) - 25;
        cases.push(format!("{}{i}.{f}e{e}", if x & 1 == 0 { "-" } else { "" }));
        cases.push(format!("{i}.{f}"));
    }
    for c in &cases { assert_eq!(parse_real(c.as_bytes()).map(f64::to_bits), std_bits(c), "{c}"); }
}

/// every number token of the CATIA sample files (skipped when the samples are not on this machine)
#[test]
fn numbers_match_str_parse_on_the_corpus() {
    let list = concat!(env!("CARGO_MANIFEST_DIR"), "/../spike/catia_steps.tsv");
    let Ok(list) = std::fs::read_to_string(list) else { return };
    let mut n = 0;
    for path in list.lines().filter(|l| !l.is_empty()).map(|l| l.rsplit('\t').next().unwrap()) {
        let raw = std::fs::read(path).unwrap();
        for tok in raw.split(|&c| !(c.is_ascii_digit() || b".eE+-".contains(&c))).filter(|t| !t.is_empty()) {
            let want = std::str::from_utf8(tok).ok().and_then(std_bits);
            assert_eq!(parse_real(tok).map(f64::to_bits), want, "{}", String::from_utf8_lossy(tok));
            n += 1;
        }
    }
    assert!(n > 0);
}
