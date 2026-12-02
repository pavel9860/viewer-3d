//! Length and plane-angle units of a STEP file (ISO 10303-41 `SI_UNIT`, `CONVERSION_BASED_UNIT`; -42/-43 contexts).
//!
//! A representation names its units through its `GLOBAL_UNIT_ASSIGNED_CONTEXT`; the numbers of everything it
//! contains (points, radii, trim parameters) are in them. Lengths are converted to millimetres and plane angles to
//! radians. A file normally has one length and one angle unit; a file that mixes them (a part in inches under an
//! assembly in millimetres) gets a table by entity: an entity belongs to the first representation (in id order) that
//! reaches it without going through a `MAPPED_ITEM` (which belongs to another representation).
use crate::p21::*;
use std::collections::HashMap;

/// units of one context: millimetres and radians per unit
type Pair = (f64, f64);

#[derive(Default)]
pub struct UnitTable {
    /// the units of every entity when the file has one pair (otherwise the fallback for unowned entities)
    pub global: Pair,
    /// per entity slot, an index into `tab`, when the file mixes units (`u16::MAX`: unowned)
    per: Vec<u16>,
    tab: Vec<Pair>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Dim { Len, Ang, Other }

fn prefix(name: &str) -> Option<f64> {
    Some(match name {
        "EXA" => 1e18, "PETA" => 1e15, "TERA" => 1e12, "GIGA" => 1e9, "MEGA" => 1e6, "KILO" => 1e3, "HECTO" => 1e2, "DECA" => 1e1,
        "DECI" => 1e-1, "CENTI" => 1e-2, "MILLI" => 1e-3, "MICRO" => 1e-6, "NANO" => 1e-9, "PICO" => 1e-12, "FEMTO" => 1e-15, "ATTO" => 1e-18,
        _ => return None,
    })
}

/// the dimension of a unit and its size in metres or radians (None: not understood)
fn unit(e: &Model, id: u32, depth: u32) -> Option<(Dim, f64)> {
    if depth > 8 { return None; }
    e.ent(id).ok()?;
    let part_dim = if e.part(id, "LENGTH_UNIT").ok()?.is_some() { Some(Dim::Len) } else if e.part(id, "PLANE_ANGLE_UNIT").ok()?.is_some() { Some(Dim::Ang) } else { None };
    if let Some(si) = e.part(id, "SI_UNIT").ok()? {
        // the last two arguments are prefix and name (a `*` dimensions argument may or may not be written first)
        let n = si.len();
        if n < 2 { return None; }
        let name = match si.get(n - 1).ok()? { Arg::Enum(x) => e.name(x), _ => return None };
        let p = match si.get(n - 2).ok()? { Arg::Enum(x) => prefix(e.name(x))?, _ => 1.0 };
        let dim = match name { "METRE" => Dim::Len, "RADIAN" => Dim::Ang, _ => Dim::Other };
        return Some((part_dim.unwrap_or(dim), p));
    }
    let cb = e.part(id, "CONVERSION_BASED_UNIT").ok()??;
    // conversion_factor: a MEASURE_WITH_UNIT (value in the base unit)
    let m = e.args(cb.rf(1).ok()?).ok()?;
    let v = match m.get(0).ok()? { Arg::Num(x) => x, Arg::Typed { .. } => m.typed(0).ok()?.1.num(0).ok()?, _ => return None };
    let (dim, f) = unit(e, m.rf(1).ok()?, depth + 1)?;
    Some((part_dim.unwrap_or(dim), v * f))
}

/// the context's (millimetres per length unit, radians per angle unit) with a warning for each one it lacks
fn context_pair(e: &Model, id: u32, warnings: &mut Vec<String>) -> Pair {
    let list = e.part(id, "GLOBAL_UNIT_ASSIGNED_CONTEXT").ok().flatten().and_then(|a| a.list(0).ok());
    let (mut len, mut ang) = (None, None);
    for u in list.iter().flat_map(|l| l.iter()) {
        let Arg::Ref(r) = u else { continue };
        match unit(e, r, 0) { Some((Dim::Len, f)) => { len.get_or_insert(f * 1e3); } Some((Dim::Ang, f)) => { ang.get_or_insert(f); } _ => {} }
    }
    if len.is_none() { warnings.push(format!("context #{id} has no length unit: millimetres assumed")); }
    if ang.is_none() { warnings.push(format!("context #{id} has no plane angle unit: radians assumed")); }
    (len.unwrap_or(1.0), ang.unwrap_or(1.0))
}

/// the representation's context: `REPRESENTATION(name, items, context)` or a subtype of it
fn rep_context(e: &Model, x: &Ent, rep_ty: &[bool], ctx: &HashMap<u32, usize>) -> Option<usize> {
    let a = if x.ty == COMPLEX { e.part(x.id, "REPRESENTATION").ok()?? } else if rep_ty[x.ty as usize] { e.args_quiet(x) } else { return None };
    if a.len() != 3 { return None; }
    let c = *ctx.get(&a.opt_ref(2).ok()??)?;
    e.ent(x.id).ok()?;
    Some(c)
}

impl UnitTable {
    pub fn read(e: &Model) -> UnitTable {
        let mut u = UnitTable::default();
        let guc = e.ty("GLOBAL_UNIT_ASSIGNED_CONTEXT");
        let mut ctx: HashMap<u32, usize> = HashMap::new();
        let mut pairs: Vec<Pair> = vec![];
        for x in e.ents().iter().filter(|x| x.ty == COMPLEX || Some(x.ty) == guc) {
            if e.part(x.id, "GLOBAL_UNIT_ASSIGNED_CONTEXT").ok().flatten().is_none() { continue; }
            let p = context_pair(e, x.id, &mut u.warnings);
            let at = pairs.iter().position(|q| *q == p).unwrap_or_else(|| { pairs.push(p); pairs.len() - 1 });
            ctx.insert(x.id, at);
        }
        let rep_ty: Vec<bool> = e.names().iter().map(|n| n.ends_with("REPRESENTATION")).collect();
        let reps: Vec<(u32, usize)> = e.ents().iter().filter_map(|x| rep_context(e, x, &rep_ty, &ctx).map(|c| (x.id, c))).collect();
        let used: Vec<usize> = { let mut v: Vec<usize> = reps.iter().map(|r| r.1).collect(); v.sort_unstable(); v.dedup(); v };
        match used.len() {
            0 => { u.global = (1.0, 1.0); u.warnings.push("no representation has a unit context: millimetres and radians assumed".into()); }
            1 => u.global = pairs[used[0]],
            _ => u.mixed(e, &reps, pairs, &used),
        }
        u
    }
    /// several (length, angle) pairs: the table by entity
    fn mixed(&mut self, e: &Model, reps: &[(u32, usize)], pairs: Vec<Pair>, used: &[usize]) {
        self.global = pairs[used[0]];
        self.tab = pairs;
        self.per = vec![u16::MAX; e.ents().len()];
        self.warnings.push(format!("{} different unit pairs in one file: each entity converted by its representation's units", used.len()));
        let mapped = e.ty("MAPPED_ITEM");
        for &(rep, c) in reps {
            let Ok(items) = e.args(rep).and_then(|a| a.list(1)).and_then(|l| l.refs()) else { continue };
            let mut todo = items;
            while let Some(i) = todo.pop() {
                let Some(s) = e.slot(i) else { continue };
                if self.per[s] != u16::MAX { continue; }
                self.per[s] = c as u16;
                let x = &e.ents()[s];
                if Some(x.ty) != mapped { todo.extend(e.refs_of(x)); }
            }
        }
    }
    /// (millimetres per length unit, radians per angle unit) for the entity in `slot`
    pub fn at(&self, slot: Option<usize>) -> Pair {
        match slot.and_then(|s| self.per.get(s)) { Some(&i) if i != u16::MAX => self.tab[i as usize], _ => self.global }
    }
    pub fn is_mixed(&self) -> bool { !self.per.is_empty() }
    /// millimetres per unit of the unit entity `id` (the measure of an uncertainty), if it is a length unit
    pub fn length_of(e: &Model, id: u32) -> Option<f64> { match unit(e, id, 0)? { (Dim::Len, f) => Some(f * 1e3), _ => None } }
}
