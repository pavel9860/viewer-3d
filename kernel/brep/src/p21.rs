//! ISO 10303-21 (STEP physical file) reader: the DATA section into a dense entity table.
//!
//! Format rules implemented:
//! - `DATA;` starts the section, `ENDSEC` at a statement start ends it; whitespace is any byte <= space and
//!   `/* ... */` comments count as whitespace (a `'` inside a comment is not a string quote).
//! - An instance is `#id = NAME(args);` (simple) or `#id = (NAME(args) NAME(args) ...);` (complex).
//! - Arguments: `#n` reference, `'...'` string (`''` is a quote), `"..."` binary, `.NAME.` enumeration, `$` and
//!   `*` null, `(...)` list, number, `NAME(args)` typed value.
//!
//! Layout: every argument list is a contiguous block of 16-byte `Arg`s in one arena; an entity is a type id plus
//! its block (a complex entity's block holds one `Typed` per part). Type and enumeration names are interned to
//! `u32`. The DATA text is split at statement ends and the pieces are parsed in parallel: a piece boundary is
//! guessed (`;` + whitespace + `#`) and verified (the previous piece must end exactly there), otherwise the piece
//! is parsed again from the verified position, so a wrong guess costs time, never correctness.
//! Malformed input returns an `Error` with the byte offset; nothing panics.
mod float;
pub use float::parse as parse_real;

use crate::par;
use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

/// `par::map`, run inline when there is too little work to pay for spawning threads
pub fn map<T: Send>(n: usize, workers: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    if workers <= 1 || n < 2 { (0..n).map(f).collect() } else { par::map(n, workers, f) }
}

/// parse or model error: byte offset in the file (`UNLOCATED` until the caller knows it) and reason
#[derive(Clone, Debug, PartialEq)]
pub struct Error { pub at: usize, pub msg: String }
pub const UNLOCATED: usize = usize::MAX;
pub type R<T> = Result<T, Error>;
fn err<T>(at: usize, msg: impl Into<String>) -> R<T> { Err(Error { at, msg: msg.into() }) }
impl Error {
    /// give an unlocated error the offset of the entity being processed
    pub fn located(mut self, at: usize) -> Self { if self.at == UNLOCATED { self.at = at; } self }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.at == UNLOCATED { write!(f, "{}", self.msg) } else { write!(f, "byte {}: {}", self.at, self.msg) }
    }
}
impl std::error::Error for Error {}

/// one argument; `List` and `Typed` point at a block of the arena
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arg { Num(f64), Ref(u32), Enum(u32), Str, Null, List { start: u32, len: u32 }, Typed { ty: u32, start: u32, len: u32 } }

/// an entity instance: `ty` is `COMPLEX` for complex instances; `at` is the byte offset of its `#`
#[derive(Clone, Copy, Debug)]
pub struct Ent { pub id: u32, pub ty: u32, start: u32, len: u32, pub at: u32 }
pub const COMPLEX: u32 = u32::MAX;

/// names every consumer tests, interned first so their ids are constants
const SEED: [&str; 10] = ["T", "F", "VERTEX_POINT", "EDGE_CURVE", "ADVANCED_FACE", "CLOSED_SHELL", "OPEN_SHELL", "UNCERTAINTY_MEASURE_WITH_UNIT", "LENGTH_MEASURE", "FACE_SURFACE"];
pub const T: u32 = 0;
pub const VERTEX_POINT: u32 = 2;
pub const EDGE_CURVE: u32 = 3;
pub const ADVANCED_FACE: u32 = 4;
pub const CLOSED_SHELL: u32 = 5;
pub const OPEN_SHELL: u32 = 6;
pub const UNCERTAINTY: u32 = 7;
pub const LENGTH_MEASURE: u32 = 8;
pub const FACE_SURFACE: u32 = 9;

#[derive(Default)]
struct Fnv(u64);
impl Hasher for Fnv {
    fn write(&mut self, b: &[u8]) { let mut h = self.0 ^ 0xcbf29ce484222325; for &x in b { h = (h ^ x as u64).wrapping_mul(0x100000001b3); } self.0 = h; }
    fn finish(&self) -> u64 { self.0 }
}
type FnvMap<K, V> = HashMap<K, V, BuildHasherDefault<Fnv>>;

/// string interner over slices of the file
struct Names<'a> { map: FnvMap<&'a [u8], u32>, list: Vec<&'a [u8]> }
impl<'a> Names<'a> {
    fn seeded() -> Self { let mut n = Names { map: FnvMap::default(), list: vec![] }; for s in SEED { n.id(s.as_bytes()); } n }
    fn id(&mut self, s: &'a [u8]) -> u32 {
        let next = self.list.len() as u32;
        *self.map.entry(s).or_insert_with(|| { self.list.push(s); next })
    }
}

/// result of parsing one piece of the DATA section
struct Chunk<'a> { ents: Vec<Ent>, args: Vec<Arg>, names: Names<'a>, pos: usize, done: bool, err: Option<Error> }

const MAX_DEPTH: u32 = 64;
/// bytes that can belong to a number token
fn number_byte(c: u8) -> bool { c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-') }
fn name_byte(c: u8) -> bool { c.is_ascii_alphanumeric() || c == b'_' }

struct P<'a> { b: &'a [u8], i: usize, out: Chunk<'a>, stack: Vec<Arg> }
impl<'a> P<'a> {
    fn peek(&self) -> u8 { self.b.get(self.i).copied().unwrap_or(0) }
    fn fail<T>(&self, msg: &str) -> R<T> { err(self.i, if self.i >= self.b.len() { format!("{msg} (unexpected end of file)") } else { msg.to_string() }) }
    fn expect(&mut self, c: u8, msg: &str) -> R<()> { if self.peek() == c { self.i += 1; Ok(()) } else { self.fail(msg) } }
    fn ws(&mut self) -> R<()> {
        loop {
            match self.peek() {
                0 if self.i >= self.b.len() => return Ok(()),
                c if c <= b' ' => self.i += 1,
                b'/' if self.b.get(self.i + 1) == Some(&b'*') => {
                    let from = self.i;
                    self.i += 2;
                    match self.b[self.i..].windows(2).position(|w| w == b"*/") { Some(p) => self.i += p + 2, None => return err(from, "unterminated comment") }
                }
                _ => return Ok(()),
            }
        }
    }
    fn uint(&mut self) -> R<u32> {
        let s = self.i;
        let mut n = 0u32;
        while self.peek().is_ascii_digit() { n = match n.checked_mul(10).and_then(|n| n.checked_add((self.peek() - b'0') as u32)) { Some(n) => n, None => return self.fail("number too large") }; self.i += 1; }
        if self.i == s { self.fail("digits expected") } else { Ok(n) }
    }
    fn name(&mut self) -> R<u32> {
        let s = self.i;
        while name_byte(self.peek()) { self.i += 1; }
        if self.i == s { return self.fail("name expected"); }
        Ok(self.out.names.id(&self.b[s..self.i]))
    }
    /// skip a quoted run up to the closing `q`; `doubled`: `qq` is an escaped quote
    fn quoted(&mut self, q: u8, doubled: bool) -> R<()> {
        let from = self.i;
        self.i += 1;
        loop {
            match self.b[self.i..].iter().position(|&c| c == q) {
                None => return err(from, "unterminated string"),
                Some(p) => self.i += p + 1,
            }
            if doubled && self.peek() == q { self.i += 1 } else { return Ok(()); }
        }
    }
    fn value(&mut self, depth: u32) -> R<Arg> {
        Ok(match self.peek() {
            b'#' => { self.i += 1; Arg::Ref(self.uint()?) }
            b'\'' => { self.quoted(b'\'', true)?; Arg::Str }
            b'"' => { self.quoted(b'"', false)?; Arg::Str }
            b'.' => {
                self.i += 1;
                let s = self.i;
                match self.b[s..].iter().position(|&c| c == b'.') { Some(p) => self.i = s + p + 1, None => return self.fail("unterminated enumeration") }
                Arg::Enum(self.out.names.id(&self.b[s..self.i - 1]))
            }
            b'(' => { let (start, len) = self.list(depth)?; Arg::List { start, len } }
            b'$' | b'*' => { self.i += 1; Arg::Null }
            b'-' | b'+' | b'0'..=b'9' => {
                let s = self.i;
                while number_byte(self.peek()) { self.i += 1; }
                match float::parse(&self.b[s..self.i]) { Some(x) => Arg::Num(x), None => return err(s, "malformed number") }
            }
            c if c.is_ascii_alphabetic() => {
                let ty = self.name()?;
                self.ws()?;
                let (start, len) = self.list(depth)?;
                Arg::Typed { ty, start, len }
            }
            _ => return self.fail("value expected"),
        })
    }
    /// `( v, v, ... )`: the elements are appended to the arena as one block (nested lists were appended first)
    fn list(&mut self, depth: u32) -> R<(u32, u32)> {
        if depth >= MAX_DEPTH { return self.fail("lists nested too deeply"); }
        self.expect(b'(', "'(' expected")?;
        let base = self.stack.len();
        self.ws()?;
        if self.peek() == b')' { self.i += 1; } else {
            loop {
                self.ws()?;
                let v = self.value(depth + 1)?;
                self.stack.push(v);
                self.ws()?;
                match self.peek() { b',' => self.i += 1, b')' => { self.i += 1; break; } _ => return self.fail("',' or ')' expected") }
            }
        }
        Ok(self.flush(base))
    }
    /// move the scratch elements above `base` into the arena
    fn flush(&mut self, base: usize) -> (u32, u32) {
        let start = self.out.args.len();
        self.out.args.extend(self.stack.drain(base..));
        (start as u32, (self.out.args.len() - start) as u32)
    }
    /// `#id = NAME(args);` or `#id = (NAME(args) ...);`
    fn entity(&mut self) -> R<()> {
        let at = self.i;
        self.expect(b'#', "'#' expected")?;
        let id = self.uint()?;
        self.ws()?;
        self.expect(b'=', "'=' expected")?;
        self.ws()?;
        let (ty, start, len) = if self.peek() == b'(' {
            self.i += 1;
            let base = self.stack.len();
            loop {
                self.ws()?;
                if self.peek() == b')' { self.i += 1; break; }
                let ty = self.name()?;
                self.ws()?;
                let (start, len) = self.list(0)?;
                self.stack.push(Arg::Typed { ty, start, len });
            }
            if self.stack.len() == base { return err(at, "empty complex entity"); }
            let (s, l) = self.flush(base);
            (COMPLEX, s, l)
        } else {
            let ty = self.name()?;
            self.ws()?;
            let (s, l) = self.list(0)?;
            (ty, s, l)
        };
        self.ws()?;
        self.expect(b';', "';' expected")?;
        self.out.ents.push(Ent { id, ty, start, len, at: at as u32 });
        Ok(())
    }
    /// statements until `limit` is reached (at a statement start) or `ENDSEC`; true when `ENDSEC` was found
    fn run(&mut self, limit: usize) -> R<bool> {
        loop {
            self.ws()?;
            if self.i >= limit { return Ok(false); }
            if self.b[self.i..].starts_with(b"ENDSEC") { return Ok(true); }
            self.entity()?;
        }
    }
}

fn parse_chunk(b: &[u8], from: usize, limit: usize) -> Chunk<'_> {
    let out = Chunk { ents: Vec::with_capacity((limit - from) / 48), args: Vec::with_capacity((limit - from) / 6), names: Names::seeded(), pos: from, done: false, err: None };
    let mut p = P { b, i: from, out, stack: vec![] };
    match p.run(limit) { Ok(done) => p.out.done = done, Err(e) => p.out.err = Some(e) }
    p.out.pos = p.i;
    p.out
}

const PIECE: usize = 1 << 19;

/// candidate piece starts inside `b[from..]`: the first `#` after a `;` near each multiple of `PIECE`
fn guess_starts(b: &[u8], from: usize) -> Vec<usize> {
    let mut starts = vec![from];
    let mut at = from + PIECE;
    while at < b.len() {
        let Some(semi) = b[at..].iter().position(|&c| c == b';') else { break };
        let mut j = at + semi + 1;
        while j < b.len() && b[j] <= b' ' { j += 1; }
        if j < b.len() && b[j] == b'#' { starts.push(j); at = j + PIECE; } else { at = j.max(at + 1); }
    }
    starts
}

/// parse the pieces in parallel, then walk them in order re-parsing any piece whose start was not verified
fn parse_pieces(b: &[u8], from: usize, workers: usize) -> R<Vec<Chunk<'_>>> {
    let starts = guess_starts(b, from);
    let n = starts.len();
    let limit = |i: usize| starts.get(i + 1).copied().unwrap_or(b.len());
    let pieces = map(n, workers, |i| parse_chunk(b, starts[i], limit(i)));
    let mut kept: Vec<Chunk> = vec![];
    for (i, mut c) in pieces.into_iter().enumerate() {
        if let Some(prev) = kept.last() {
            if prev.pos != starts[i] { c = parse_chunk(b, prev.pos, limit(i)); }
        }
        if let Some(e) = c.err { return Err(e); }
        let done = c.done;
        kept.push(c);
        if done { return Ok(kept); }
    }
    err(b.len(), "unexpected end of file: ENDSEC not found")
}

/// the parsed DATA section. `seen` marks the entities a consumer interpreted (`ent`, `args`, `part`, `args_of`);
/// `peek`, `ents` and `refs_of` do not mark: what is left unmarked is what no reader used (`unconsumed`).
pub struct Model { ents: Vec<Ent>, args: Vec<Arg>, names: Vec<String>, name_ids: HashMap<String, u32>, dense: Vec<u32>, seen: Vec<AtomicBool> }

/// parse a whole file with up to `workers` threads
pub fn parse(raw: &[u8], workers: usize) -> R<Model> {
    if raw.len() >= u32::MAX as usize { return err(0, "file larger than 4 GB"); }
    let Some(p) = raw.windows(5).position(|w| w == b"DATA;") else { return err(0, "DATA section not found") };
    Model::assemble(parse_pieces(raw, p + 5, workers)?, workers)
}

impl Model {
    /// merge name tables, move all pieces into one arena (offsetting block starts, remapping name ids)
    fn assemble(chunks: Vec<Chunk>, workers: usize) -> R<Model> {
        let mut names = Names::seeded();
        let remap: Vec<Vec<u32>> = chunks.iter().map(|c| c.names.list.iter().map(|&s| names.id(s)).collect()).collect();
        let bases: Vec<usize> = chunks.iter().scan(0usize, |acc, c| { let b = *acc; *acc += c.args.len(); Some(b) }).collect();
        let total = bases.last().zip(chunks.last()).map_or(0, |(b, c)| b + c.args.len());
        if total >= u32::MAX as usize { return err(0, "too many arguments"); }
        let cells: Vec<Mutex<Chunk>> = chunks.into_iter().map(Mutex::new).collect();
        map(cells.len(), workers, |i| {
            let mut c = cells[i].lock().unwrap();
            let (base, map) = (bases[i] as u32, &remap[i]);
            for a in c.args.iter_mut() {
                match a {
                    Arg::List { start, .. } => *start += base,
                    Arg::Typed { ty, start, .. } => { *ty = map[*ty as usize]; *start += base; }
                    Arg::Enum(e) => *e = map[*e as usize],
                    _ => {}
                }
            }
            for e in c.ents.iter_mut() { if e.ty != COMPLEX { e.ty = map[e.ty as usize]; } e.start += base; }
        });
        let (mut ents, mut args) = (vec![], Vec::with_capacity(total));
        for c in cells { let mut c = c.into_inner().unwrap(); ents.append(&mut c.ents); args.append(&mut c.args); }
        if !ents.windows(2).all(|w| w[0].id < w[1].id) { ents.sort_unstable_by_key(|e| e.id); }
        if let Some(w) = ents.windows(2).find(|w| w[0].id == w[1].id) { return err(w[1].at as usize, format!("duplicate entity #{}", w[1].id)); }
        let names: Vec<String> = names.list.iter().map(|s| String::from_utf8_lossy(s).into_owned()).collect();
        let name_ids = names.iter().enumerate().map(|(i, s)| (s.clone(), i as u32)).collect();
        let max = ents.last().map_or(0, |e| e.id as usize);
        let dense = if max < 4 * ents.len() + 1024 { let mut d = vec![u32::MAX; max + 1]; for (i, e) in ents.iter().enumerate() { d[e.id as usize] = i as u32; } d } else { vec![] };
        let seen = (0..ents.len()).map(|_| AtomicBool::new(false)).collect();
        Ok(Model { ents, args, names, name_ids, dense, seen })
    }
    /// entities in ascending id order
    pub fn ents(&self) -> &[Ent] { &self.ents }
    pub fn name(&self, ty: u32) -> &str { &self.names[ty as usize] }
    pub fn names(&self) -> &[String] { &self.names }
    pub fn ty(&self, name: &str) -> Option<u32> { self.name_ids.get(name).copied() }
    /// index into `ents()` of entity `id`
    pub fn slot(&self, id: u32) -> Option<usize> {
        if self.dense.is_empty() { self.ents.binary_search_by_key(&id, |e| e.id).ok() } else { self.dense.get(id as usize).filter(|&&s| s != u32::MAX).map(|&s| s as usize) }
    }
    /// entity `id`, marked as consumed
    pub fn ent(&self, id: u32) -> R<&Ent> {
        let s = self.slot(id).ok_or_else(|| Error { at: UNLOCATED, msg: format!("reference to missing entity #{id}") })?;
        self.mark(s);
        Ok(&self.ents[s])
    }
    /// entity `id` without marking it (type tests and structure walks)
    pub fn peek(&self, id: u32) -> Option<&Ent> { self.slot(id).map(|s| &self.ents[s]) }
    fn mark(&self, slot: usize) { let s = &self.seen[slot]; if !s.load(Relaxed) { s.store(true, Relaxed); } }
    /// entities no reader interpreted
    pub fn unconsumed(&self) -> impl Iterator<Item = &Ent> + '_ { self.ents.iter().zip(&self.seen).filter(|(_, s)| !s.load(Relaxed)).map(|(e, _)| e) }
    /// names of all parts of an entity (one for a simple entity)
    pub fn part_names(&self, e: &Ent) -> Vec<&str> {
        if e.ty != COMPLEX { return vec![self.name(e.ty)]; }
        self.block(e.start, e.len, e.at).s.iter().filter_map(|a| match *a { Arg::Typed { ty, .. } => Some(self.name(ty)), _ => None }).collect()
    }
    fn block(&self, start: u32, len: u32, at: u32) -> Args<'_> { Args { all: &self.args, s: &self.args[start as usize..(start + len) as usize], at: at as usize } }
    /// arguments of a simple entity, or of the first part of a complex one
    pub fn args_of(&self, e: &Ent) -> Args<'_> {
        if let Some(s) = self.slot(e.id) { self.mark(s); }
        self.args_quiet(e)
    }
    /// `args_of` without marking the entity
    pub fn args_quiet(&self, e: &Ent) -> Args<'_> {
        if e.ty != COMPLEX { return self.block(e.start, e.len, e.at); }
        match self.args[e.start as usize] { Arg::Typed { start, len, .. } => self.block(start, len, e.at), _ => unreachable!("complex entity blocks hold typed parts") }
    }
    pub fn args(&self, id: u32) -> R<Args<'_>> { Ok(self.args_of(self.ent(id)?)) }
    /// arguments of the part called `name` (the entity itself when simple with that name)
    pub fn part(&self, id: u32, name: &str) -> R<Option<Args<'_>>> {
        let s = self.slot(id).ok_or_else(|| Error { at: UNLOCATED, msg: format!("reference to missing entity #{id}") })?;
        let e = &self.ents[s];
        let Some(ty) = self.ty(name) else { return Ok(None) };
        let found = if e.ty != COMPLEX { (e.ty == ty).then(|| self.args_quiet(e)) } else {
            self.block(e.start, e.len, e.at).s.iter().find_map(|a| match *a { Arg::Typed { ty: t, start, len } if t == ty => Some(self.block(start, len, e.at)), _ => None })
        };
        if found.is_some() { self.mark(s); }
        Ok(found)
    }
    /// every entity the instance refers to, in argument order (through lists and the parts of a complex instance)
    pub fn refs_of(&self, e: &Ent) -> Vec<u32> {
        let mut out = vec![];
        let mut todo: Vec<(u32, u32)> = vec![(e.start, e.len)];
        while let Some((start, len)) = todo.pop() {
            for a in &self.args[start as usize..(start + len) as usize] {
                match *a { Arg::Ref(r) => out.push(r), Arg::List { start, len } | Arg::Typed { start, len, .. } => todo.push((start, len)), _ => {} }
            }
        }
        out
    }
    /// type name; for complex entities the first part's, except that a B-spline (with knots, or uniform,
    /// quasi-uniform, Bezier) anywhere in the instance is reported as `RATIONAL_<name>` (the rational form is a
    /// complex instance)
    pub fn kind(&self, e: &Ent) -> Cow<'_, str> {
        if e.ty != COMPLEX { return Cow::Borrowed(self.name(e.ty)); }
        let parts = self.block(e.start, e.len, e.at).s;
        let name = |a: &Arg| match *a { Arg::Typed { ty, .. } => self.name(ty), _ => "" };
        match parts.iter().map(name).find(|n| is_knotting(n)) {
            Some(n) => Cow::Owned(format!("RATIONAL_{n}")),
            None => Cow::Borrowed(name(&parts[0])),
        }
    }
}

/// the parts that give a B-spline its knots: explicit, or derived from the form
pub fn is_knotting(n: &str) -> bool {
    matches!(n, "B_SPLINE_CURVE_WITH_KNOTS" | "B_SPLINE_SURFACE_WITH_KNOTS" | "QUASI_UNIFORM_CURVE" | "QUASI_UNIFORM_SURFACE" | "UNIFORM_CURVE" | "UNIFORM_SURFACE" | "BEZIER_CURVE" | "BEZIER_SURFACE")
}

/// a view of one argument list
#[derive(Clone, Copy)]
pub struct Args<'a> { all: &'a [Arg], s: &'a [Arg], at: usize }
impl<'a> Args<'a> {
    pub fn len(&self) -> usize { self.s.len() }
    pub fn is_empty(&self) -> bool { self.s.is_empty() }
    pub fn iter(&self) -> impl Iterator<Item = Arg> + 'a { self.s.iter().copied() }
    pub fn get(&self, i: usize) -> R<Arg> { self.s.get(i).copied().ok_or_else(|| Error { at: self.at, msg: format!("argument {} missing ({} given)", i + 1, self.s.len()) }) }
    fn wrong<T>(&self, i: usize, want: &str) -> R<T> { err(self.at, format!("argument {} is not {want}", i + 1)) }
    pub fn num(&self, i: usize) -> R<f64> { match self.get(i)? { Arg::Num(x) => Ok(x), _ => self.wrong(i, "a number") } }
    pub fn rf(&self, i: usize) -> R<u32> { match self.get(i)? { Arg::Ref(x) => Ok(x), _ => self.wrong(i, "a reference") } }
    /// the reference at `i`, or `None` for `$` and `*`
    pub fn opt_ref(&self, i: usize) -> R<Option<u32>> { match self.get(i)? { Arg::Ref(x) => Ok(Some(x)), Arg::Null => Ok(None), _ => self.wrong(i, "a reference or null") } }
    /// the list at `i`, or `None` when the argument is not a list
    pub fn try_list(&self, i: usize) -> R<Option<Args<'a>>> { Ok(match self.get(i)? { Arg::List { start, len } => Some(self.sub(start, len)), _ => None }) }
    pub fn list(&self, i: usize) -> R<Args<'a>> { match self.try_list(i)? { Some(l) => Ok(l), None => self.wrong(i, "a list") } }
    /// the typed value `NAME(args)` at `i`
    pub fn typed(&self, i: usize) -> R<(u32, Args<'a>)> { match self.get(i)? { Arg::Typed { ty, start, len } => Ok((ty, self.sub(start, len))), _ => self.wrong(i, "a typed value") } }
    pub fn is_enum(&self, i: usize, e: u32) -> bool { self.s.get(i) == Some(&Arg::Enum(e)) }
    pub fn nums(&self) -> R<Vec<f64>> { (0..self.len()).map(|i| self.num(i)).collect() }
    pub fn refs(&self) -> R<Vec<u32>> { (0..self.len()).map(|i| self.rf(i)).collect() }
    fn sub(&self, start: u32, len: u32) -> Args<'a> { Args { all: self.all, s: &self.all[start as usize..(start + len) as usize], at: self.at } }
}
