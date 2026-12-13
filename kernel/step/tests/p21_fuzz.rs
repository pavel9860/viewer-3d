//! The part-21 reader and the STEP importer on damaged input: an error or a result, never a panic, hang or stack
//! overflow. Mutations are seeded (the kernel's PRNG): byte changes, deletions, duplications, truncations, inserted
//! tokens, numbers at the limits, and nesting far deeper than any file.
#[path = "../../brep/tests/common/mod.rs"]
mod common;
use common::*;
use testkit::{below, rng};

fn valid() -> Vec<u8> { step_boxes(&[(O, [1.0, 2.0, 3.0]), ([4.0, 0.0, 0.0], [1.0; 3])]).into_bytes() }

fn both(b: &[u8]) {
    // the reader, with the piece parallelism the real call uses, and the whole import
    let _ = step::p21::parse(b, 1);
    let _ = step::p21::parse(b, 4);
    let _ = step::from_bytes_in(b, 2, step::Units::Model);
}

const TOKENS: &[&str] = &[";", "(", ")", "'", "\"", "#", "$", "*", ".", ",", "=", "/*", "*/", "#0", "#99999999999999999999", "#4294967295", "1E999999999", "-1E-999999999", "1.5E", "--3", ".T.", ".", "()", "(((", ")))", "ENDSEC;", "DATA;", "#1=", "#1=(", "(A() B())", "\0", "\u{ff}"];

#[test]
fn seeded_mutations_never_panic() {
    let base = valid();
    let mut r = rng(51);
    for _ in 0..3000 {
        let mut b = base.clone();
        for _ in 0..1 + below(&mut r, 6) {
            let n = b.len();
            if n == 0 { break; }
            let i = below(&mut r, n);
            match below(&mut r, 7) {
                0 => b[i] = r.next() as u8,
                1 => { b.remove(i); }
                2 => { let j = (i + below(&mut r, 200)).min(n); let seg = b[i..j].to_vec(); b.splice(i..i, seg); }
                3 => b.truncate(i),
                4 => { let t = TOKENS[below(&mut r, TOKENS.len())]; b.splice(i..i, t.bytes()); }
                5 => { let j = (i + below(&mut r, 300)).min(n); b.drain(i..j); }
                _ => b[i] ^= 1 << below(&mut r, 8),
            }
        }
        both(&b);
    }
}

#[test]
fn every_truncation_of_a_small_file_is_handled() {
    let b = step_boxes(&[(O, [1.0; 3])]).into_bytes();
    for n in (0..b.len()).step_by(7) { both(&b[..n]); }
}

#[test]
fn degenerate_inputs() {
    let head = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n";
    let tail = "\nENDSEC;\nEND-ISO-10303-21;\n";
    let cases: Vec<String> = vec![
        String::new(), "ISO-10303-21;".into(), format!("{head}{tail}"), format!("{head}#1=;{tail}"), format!("{head}#1=A({tail}"),
        format!("{head}#1=A('unterminated{tail}"), format!("{head}#1=A(1E999999999,-1E999999999,1E-999999999);{tail}"),
        format!("{head}#4294967295=A();#4294967294=A(#4294967295);{tail}"), format!("{head}#0=A();{tail}"), format!("{head}#1=A(#1);{tail}"),
        format!("{head}#1=A(#2);#2=A(#1);{tail}"), format!("{head}#1=A();#1=B();{tail}"), format!("{head}#1=();{tail}"), format!("{head}#1=(A()(B()));{tail}"),
        format!("{head}#1=ADVANCED_FACE('',(#1),#1,.T.);#2=CLOSED_SHELL('',(#1));#3=MANIFOLD_SOLID_BREP('',#2);{tail}"),
        format!("{head}#1=CARTESIAN_POINT('',(1,2));#2=VERTEX_POINT('',#1);#3=EDGE_CURVE('',#2,#2,#1,.T.);{tail}"),
        format!("{head}#1=CARTESIAN_POINT('',(1E308,1E308,1E308));#2=VERTEX_POINT('',#1);{tail}"),
        format!("{head}#1=CARTESIAN_POINT('',(0,0,0/0));{tail}"), "\u{feff}ISO-10303-21;".into(),
    ];
    for c in &cases { both(c.as_bytes()); }
    both(&[0u8; 4096]);
    both(&[0xffu8; 4096]);
}

/// nesting and length far beyond a real file: lists nested 200000 deep, one entity with 2 million arguments, a million
/// entities; the reader must not recurse without bound
#[test]
fn extreme_sizes_do_not_overflow_the_stack() {
    let head = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n";
    let tail = ";\nENDSEC;\nEND-ISO-10303-21;\n";
    let deep = format!("{head}#1=A({}{}){tail}", "(".repeat(200_000), ")".repeat(200_000));
    // run on a thread with a normal 2 MiB stack, as a test thread has
    for text in [deep, format!("{head}#1=A({}){tail}", "1,".repeat(2_000_000)), format!("{head}{}{tail}", "#1=A();".repeat(1_000_000))] {
        let h = std::thread::Builder::new().stack_size(2 << 20).spawn(move || { let _ = step::p21::parse(text.as_bytes(), 2); let _ = step::from_bytes_in(text.as_bytes(), 2, step::Units::Model); }).unwrap();
        h.join().expect("parse survived");
    }
}
