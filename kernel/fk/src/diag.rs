//! Source spans, diagnostics and the line/column map used to render them.

/// Byte range `[lo, hi)` in the source text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Span { pub lo: u32, pub hi: u32 }
impl Span {
    pub fn new(lo: usize, hi: usize) -> Span { Span { lo: lo as u32, hi: hi as u32 } }
    /// Smallest span covering both.
    pub fn to(self, o: Span) -> Span { Span { lo: self.lo.min(o.lo), hi: self.hi.max(o.hi) } }
}

/// One problem found in a document: a stable `code`, a message, where it is, and an optional repair hint.
#[derive(Clone, Debug)]
pub struct Diag { pub code: &'static str, pub message: String, pub span: Span, pub hint: Option<String> }
impl Diag {
    pub fn new(code: &'static str, message: impl Into<String>, span: Span) -> Diag { Diag { code, message: message.into(), span, hint: None } }
    pub fn hint(mut self, h: impl Into<String>) -> Diag { self.hint = Some(h.into()); self }
}

/// Levenshtein distance over chars.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let cur = row[j];
            row[j] = (prev + (a[i - 1] != b[j - 1]) as usize).min(row[j] + 1).min(row[j - 1] + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// Up to three candidates within distance `max(2, len/3)` of `name`: prefix relatives first, then by distance, then alphabetical.
pub fn nearest<'a>(name: &str, cands: impl Iterator<Item = &'a str>) -> Vec<String> {
    let lim = 2.max(name.chars().count() / 3);
    let mut v: Vec<(bool, usize, &str)> = cands.map(|c| (!(c.starts_with(name) || name.starts_with(c)), edit_distance(name, c), c)).filter(|(p, d, _)| !p || *d <= lim).collect();
    v.sort();
    v.dedup();
    v.into_iter().take(3).map(|(_, _, c)| c.to_string()).collect()
}

/// Offset to line/column (1-based, columns in chars) and line text lookup.
pub struct Lines<'a> { src: &'a str, starts: Vec<usize> }
impl<'a> Lines<'a> {
    pub fn new(src: &'a str) -> Lines<'a> {
        let mut starts = vec![0];
        starts.extend(src.char_indices().filter(|(_, c)| *c == '\n').map(|(i, _)| i + 1));
        Lines { src, starts }
    }
    /// `(line, col)` of a byte offset (clamped to the text; offsets inside a char round down).
    pub fn pos(&self, off: usize) -> (usize, usize) {
        let mut off = off.min(self.src.len());
        while !self.src.is_char_boundary(off) { off -= 1; }
        let line = self.starts.partition_point(|&s| s <= off) - 1;
        (line + 1, self.src[self.starts[line]..off].chars().count() + 1)
    }
    /// Text of a 1-based line without its line break.
    pub fn text(&self, line: usize) -> &'a str {
        let lo = self.starts[line.clamp(1, self.starts.len()) - 1];
        self.src[lo..].split('\n').next().unwrap_or("").trim_end_matches('\r')
    }
    /// `line:col–line:col`
    pub fn range(&self, s: Span) -> String {
        let (a, b) = (self.pos(s.lo as usize), self.pos(s.hi as usize));
        format!("{}:{}\u{2013}{}:{}", a.0, a.1, b.0, b.1)
    }
}
