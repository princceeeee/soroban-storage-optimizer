use std::collections::HashMap;

use regex::Regex;

use super::{Finding, PatternKind, Severity};

/// Detection-only: flags the same storage key being `.set()` more than once
/// within a short window of lines, which usually means the value was
/// recomputed and re-written when a single write (after all mutations) would
/// do -- each `.set()` is a full ledger write fee.
///
/// This is a line-window heuristic, not a control-flow analysis, so it can
/// miss writes that are legitimately conditional across branches. See the
/// tracked issue for a proper CFG-aware version and concrete fix generation.
pub fn analyze(source: &str) -> Vec<Finding> {
    let set_re = Regex::new(
        r"\.\s*set\s*\(\s*&\s*([A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)?(?:\([^)]*\))?)",
    )
    .expect("valid regex");

    const WINDOW: usize = 12;
    let lines: Vec<&str> = source.lines().collect();
    let mut last_seen: HashMap<String, usize> = HashMap::new();
    let mut findings = Vec::new();

    for (idx, line) in lines.iter().enumerate() {
        let Some(caps) = set_re.captures(line) else {
            continue;
        };
        let key = caps.get(1).map(|m| m.as_str().to_string()).unwrap_or_default();

        if let Some(&prev_idx) = last_seen.get(&key) {
            if idx - prev_idx <= WINDOW {
                findings.push(Finding {
                    pattern: PatternKind::RedundantKeyWrites,
                    line: idx + 1,
                    snippet: line.trim().to_string(),
                    message: format!(
                        "key `{key}` was written again only {} line(s) after a previous write \
                         (line {}). Each write is a separate ledger write fee -- if both writes \
                         happen unconditionally on this path, consider batching mutations and \
                         writing once.",
                        idx - prev_idx,
                        prev_idx + 1
                    ),
                    severity: Severity::Low,
                    fixable: false,
                    key_expr: Some(key.clone()),
                    accessor_method: Some("set".to_string()),
                    instance_span: None,
                    call_end: None,
                });
            }
        }
        last_seen.insert(key, idx);
    }

    findings
}
