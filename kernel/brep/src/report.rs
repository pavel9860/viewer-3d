//! What an import did not use: every entity type the reader never interpreted, with its count, and the warnings.
//!
//! "Used" is derived, not listed: the parser marks each entity a reader fetched (`Model::ent`, `args`, `part`), so
//! an entity type is reported exactly when no code path touched its instances. Marking is per entity, not per
//! attribute: an interpreted entity may still have attributes the reader ignores.
use crate::p21::*;
use std::collections::{BTreeMap, HashMap};

#[derive(Default, Clone, Debug)]
pub struct Report {
    pub entities: usize,
    pub consumed: usize,
    /// type name (the parts joined by `+` for a complex instance) -> instances never used
    pub unconsumed: BTreeMap<String, usize>,
    pub warnings: Vec<String>,
}

impl Report {
    pub fn of(e: &Model, warnings: Vec<String>) -> Report {
        let mut simple: HashMap<u32, usize> = HashMap::new();
        let mut complex: BTreeMap<String, usize> = BTreeMap::new();
        let mut left = 0;
        for x in e.unconsumed() {
            left += 1;
            if x.ty == COMPLEX { *complex.entry(e.part_names(x).join("+")).or_default() += 1; } else { *simple.entry(x.ty).or_default() += 1; }
        }
        let mut unconsumed = complex;
        for (ty, n) in simple { *unconsumed.entry(e.name(ty).to_string()).or_default() += n; }
        Report { entities: e.ents().len(), consumed: e.ents().len() - left, unconsumed, warnings }
    }
    /// add another report's counts (corpus totals)
    pub fn add(&mut self, o: &Report) {
        self.entities += o.entities;
        self.consumed += o.consumed;
        for (k, n) in &o.unconsumed { *self.unconsumed.entry(k.clone()).or_default() += n; }
        self.warnings.extend(o.warnings.iter().cloned());
    }
    pub fn unconsumed_total(&self) -> usize { self.entities - self.consumed }
}

/// one file's import with everything the reader did and did not use
pub struct FileReport {
    pub report: Report,
    pub faces: usize,
    pub shells: usize,
    pub solids: usize,
    pub voids: usize,
    pub coloured_faces: usize,
    pub tess_sets: usize,
    pub tess_loose: usize,
    /// sets drawn by annotation occurrences (PMI symbols): kept in the import, never meshed with the part
    pub tess_annotation: usize,
    pub unsupported: BTreeMap<String, usize>,
    pub import_ms: f64,
    /// the diagonal of the vertex box in millimetres
    pub diag_mm: f64,
}

/// Read a file the way the viewer does (product structure, then every face in millimetres, colours, triangulated
/// sets) and report what was not used. The structure is read first so that its entities count as used.
pub fn analyze(raw: &[u8], workers: usize) -> R<FileReport> {
    let t0 = crate::clock::Instant::now();
    let (mut m, tol) = crate::step::model(raw, workers)?;
    let notes = match crate::assembly::structure(raw, &m) { Ok(s) => s.notes, Err(e) => vec![format!("product structure not read: {e}")] };
    let im = crate::step::import_subset(raw, &mut m, tol, crate::step::Units::Model, None, workers)?;
    let import_ms = t0.elapsed().as_secs_f64() * 1e3;
    let mut report = im.report.clone();
    report.warnings.extend(notes);
    Ok(FileReport {
        faces: im.body.faces.len(), shells: im.body.shells.len(), solids: im.solids.len(), voids: im.solids.iter().map(|s| s.voids.len()).sum(),
        coloured_faces: im.body.faces.iter().filter(|(_, f)| im.styles.leaf.contains_key(&f.origin.src)).count(),
        tess_sets: im.tess.len(), tess_loose: im.loose_tess().count(), tess_annotation: im.tess.iter().filter(|t| t.annotation).count(),
        unsupported: im.unsupported.iter().map(|(k, v)| (k.clone(), *v)).collect(),
        report, import_ms, diag_mm: im.diag,
    })
}
