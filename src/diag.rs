//! Diagnostics ("подсказки") shown to the user.

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug)]
pub struct Diag {
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    /// Optional bone index to highlight when the diagnostic is selected.
    pub bone: Option<usize>,
    /// Optional sequence (and frame) to jump to.
    pub seq: Option<(usize, usize)>,
}

impl Diag {
    pub fn new(severity: Severity, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self { severity, title: title.into(), detail: detail.into(), bone: None, seq: None }
    }
    pub fn err(t: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(Severity::Error, t, d)
    }
    pub fn warn(t: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(Severity::Warning, t, d)
    }
    pub fn info(t: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(Severity::Info, t, d)
    }
    pub fn with_bone(mut self, b: usize) -> Self {
        self.bone = Some(b);
        self
    }
    pub fn with_seq(mut self, s: usize, f: usize) -> Self {
        self.seq = Some((s, f));
        self
    }
}

pub fn sort(d: &mut [Diag]) {
    d.sort_by_key(|x| x.severity);
}
