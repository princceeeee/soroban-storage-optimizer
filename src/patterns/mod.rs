pub mod redundant_writes;
pub mod storage_type;
pub mod ttl_bump;
pub mod unbounded_vec;

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternKind {
    WrongStorageType,
    UnboundedVecGrowth,
    RedundantKeyWrites,
    MissingTtlBump,
}

impl fmt::Display for PatternKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            PatternKind::WrongStorageType => "wrong-storage-type",
            PatternKind::UnboundedVecGrowth => "unbounded-vec-growth",
            PatternKind::RedundantKeyWrites => "redundant-key-writes",
            PatternKind::MissingTtlBump => "missing-ttl-bump",
        };
        write!(f, "{s}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    High,
    Medium,
    Low,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Severity::High => "high",
            Severity::Medium => "medium",
            Severity::Low => "low",
        };
        write!(f, "{s}")
    }
}

/// A single anti-pattern instance found in a source file.
#[derive(Debug, Clone)]
pub struct Finding {
    pub pattern: PatternKind,
    /// 1-indexed line number of the primary offending line.
    pub line: usize,
    pub snippet: String,
    pub message: String,
    pub severity: Severity,
    /// Whether this build of the tool can generate a concrete fix for this finding.
    /// Only `WrongStorageType` is fully wired end-to-end today; see README/issues
    /// for the roadmap on the rest.
    pub fixable: bool,
    /// Extra structured data a fixer needs (e.g. the storage key expression).
    pub key_expr: Option<String>,
    pub accessor_method: Option<String>,
    /// Byte range of the `.instance()` token itself in the source, if this
    /// finding came from a fixer that needs to replace it precisely
    /// (whitespace/newline-formatting safe, unlike a line-based string
    /// replace). `None` for patterns that don't generate fixes.
    pub instance_span: Option<(usize, usize)>,
    /// Byte offset immediately after the closing `)` of the flagged accessor
    /// call itself (before any chained calls like `.unwrap_or(0)`), used to
    /// find the end of the enclosing statement when inserting new code.
    pub call_end: Option<usize>,
}
