use regex::Regex;

use super::{Finding, PatternKind, Severity};

/// Heuristic-only detector for unbounded `Vec`/`vec::Vec` growth: a
/// `push_back` / `push_front` call with no length/bound check anywhere in the
/// same source file.
///
/// This is intentionally conservative and *detection-only* -- see
/// `README.md` and the tracked issue for concrete fix generation
/// (bounded-vec rewrite, or migrating to a keyed Map so growth is amortized
/// across ledger entries instead of one Vec entry).
pub fn analyze(source: &str) -> Vec<Finding> {
    let push_re = Regex::new(r"\.\s*(push_back|push_front)\s*\(").expect("valid regex");
    let bound_re = Regex::new(r"\.len\s*\(\s*\)\s*(<|<=|==|>=|>)|MAX_[A-Z_]*LEN|MAX_[A-Z_]*SIZE")
        .expect("valid regex");

    let has_bound_check_anywhere = bound_re.is_match(source);
    let mut findings = Vec::new();

    for (idx, line) in source.lines().enumerate() {
        if push_re.is_match(line) && !has_bound_check_anywhere {
            findings.push(Finding {
                pattern: PatternKind::UnboundedVecGrowth,
                line: idx + 1,
                snippet: line.trim().to_string(),
                message: "push to a Vec with no visible length/bound check in this file. \
                          A storage-backed Vec that grows without bound means the whole \
                          collection is re-serialized on every future read/write, so cost \
                          grows linearly with history. Consider a capped Vec, a ring buffer, \
                          or a keyed Map so growth is spread across separate ledger entries."
                    .to_string(),
                severity: Severity::Medium,
                fixable: false,
                key_expr: None,
                accessor_method: None,
                instance_span: None,
                call_end: None,
            });
        }
    }

    findings
}
