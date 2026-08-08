use crate::patterns::{redundant_writes, storage_type, ttl_bump, unbounded_vec, Finding};

/// Runs every pattern detector against a single file's source text and
/// returns all findings, sorted by line number.
pub fn analyze_source(source: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    findings.extend(storage_type::analyze(source));
    findings.extend(unbounded_vec::analyze(source));
    findings.extend(redundant_writes::analyze(source));
    findings.extend(ttl_bump::analyze(source));
    findings.sort_by_key(|f| f.line);
    findings
}
