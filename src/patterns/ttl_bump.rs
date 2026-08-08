use regex::Regex;

use super::{Finding, PatternKind, Severity};

/// Detection-only: flags a `persistent().set(...)` write that has no
/// `extend_ttl` call anywhere in the same file. Persistent (and temporary)
/// entries expire once their TTL runs out; if nothing in the contract ever
/// extends it, the entry archives/evicts and the next access fails or
/// silently sees default state.
///
/// File-wide presence check is a coarse proxy for "this contract extends TTL
/// for this key somewhere" -- it will under-flag contracts that bump TTL for
/// some keys but not others. See the tracked issue for per-key TTL coverage
/// and concrete fix generation (this pattern shares its fix shape with
/// `storage_type`'s persistent-conversion fix, which already inserts a
/// correctly-scoped `extend_ttl` call for the one pattern this MVP fixes
/// end-to-end).
pub fn analyze(source: &str) -> Vec<Finding> {
    let set_re = Regex::new(r"\.\s*storage\s*\(\s*\)\s*\.\s*persistent\s*\(\s*\)\s*\.\s*set\s*\(")
        .expect("valid regex");
    let ttl_re = Regex::new(r"\.\s*extend_ttl\s*\(").expect("valid regex");

    let has_any_ttl_bump = ttl_re.is_match(source);
    let mut findings = Vec::new();

    if has_any_ttl_bump {
        return findings;
    }

    for (idx, line) in source.lines().enumerate() {
        if set_re.is_match(line) {
            findings.push(Finding {
                pattern: PatternKind::MissingTtlBump,
                line: idx + 1,
                snippet: line.trim().to_string(),
                message: "persistent() write with no extend_ttl() call anywhere in this file. \
                          Without an explicit TTL bump the entry will eventually expire and \
                          archive; the next access will fail (or read as absent) until someone \
                          pays to restore it."
                    .to_string(),
                severity: Severity::High,
                fixable: false,
                key_expr: None,
                accessor_method: Some("set".to_string()),
                instance_span: None,
                call_end: None,
            });
        }
    }

    findings
}
