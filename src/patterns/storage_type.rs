use regex::Regex;

use super::{Finding, PatternKind, Severity};

/// Matches `env.storage().instance().<method>(&Key::Variant` -- deliberately
/// stops right at the start of the key path's variant name, *not* including
/// any constructor args, because those need balanced-paren scanning (see
/// `scan_balanced_parens`) rather than a regex group: a key like
/// `DataKey::Balance(user.clone())` has nested parens that a single
/// non-recursive regex group can't correctly bound. `\s` in this pattern
/// matches newlines too, and matching runs over the whole file (not
/// line-by-line), because rustfmt very commonly wraps a long accessor chain
/// across several lines -- a naive per-line regex would miss most
/// real-world occurrences.
///
/// Capture groups:
/// 1. the `.instance()` token itself, captured on its own so a fixer can
///    replace exactly that span (whitespace/newline-formatting safe)
/// 2. the accessor method (set/get/has/extend_ttl/remove)
/// 3. the key enum path (e.g. `DataKey::Balance`)
fn instance_call_regex() -> Regex {
    Regex::new(
        r"env\s*\.\s*storage\s*\(\s*\)\s*(\.\s*instance\s*\(\s*\))\s*\.\s*(set|get|has|extend_ttl|remove)\s*\(\s*&\s*([A-Za-z_][A-Za-z0-9_]*::[A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid regex")
}

/// If `source[from..]` (after skipping whitespace) starts with `(`, scans
/// forward tracking paren depth to find that group's matching `)` and
/// returns the byte range `Some((open_idx, close_idx_exclusive))` covering
/// the whole `(...)` including nested parens (e.g. `(user.clone())`).
/// Returns `None` if there's no `(` there at all (a bare singleton variant
/// like `DataKey::Admin`).
fn scan_balanced_parens(source: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut idx = from;
    while idx < bytes.len() && (bytes[idx] as char).is_whitespace() {
        idx += 1;
    }
    if idx >= bytes.len() || bytes[idx] != b'(' {
        return None;
    }
    let open_idx = idx;
    let mut depth: i32 = 0;
    for (i, ch) in source[open_idx..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((open_idx, open_idx + i + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// Scans forward from `from`, where `from` is already one paren level
/// "inside" an open call (e.g. right after the key expression in
/// `set(&Key::X(..), &value)`), to find that enclosing call's own closing
/// `)`. Handles further nested parens in later arguments (e.g. `&(a + b)`)
/// correctly since it's a generic depth-tracking scan, not tied to any
/// particular argument shape.
fn find_call_close_paren(source: &str, from: usize) -> usize {
    let mut depth: i32 = 1;
    for (i, ch) in source[from..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return from + i + 1;
                }
            }
            _ => {}
        }
    }
    source.len()
}

/// Returns the 1-indexed line number containing byte offset `pos` in `s`.
fn line_number_at(s: &str, pos: usize) -> usize {
    s[..pos].bytes().filter(|&b| b == b'\n').count() + 1
}

/// Detects the "wrong storage type" anti-pattern: per-entity (keyed) data
/// written to `instance()` storage instead of `persistent()` storage.
///
/// Why this matters: instance storage is a single ledger entry shared by the
/// *entire* contract, and it's loaded on essentially every invocation. A
/// `Map<Address, Balance>`-shaped value living in instance storage grows
/// without bound as new users interact with the contract, and every single
/// call -- even ones from unrelated users -- now has to read and (on update)
/// rewrite that whole, ever-growing entry. Persistent storage gives each
/// keyed entry its own ledger entry, so cost stays O(1) per user instead of
/// O(n) across all users.
pub fn analyze(source: &str) -> Vec<Finding> {
    let re = instance_call_regex();
    let mut findings = Vec::new();

    for caps in re.captures_iter(source) {
        let whole = caps.get(0).expect("match 0 always present");
        let instance_tok = caps.get(1).expect("group 1 always present");
        let method = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let key_path_m = caps.get(3).expect("group 3 always present");
        let key_path = key_path_m.as_str();

        // A bare variant like `DataKey::Admin` has no constructor args and is
        // a legitimate use of instance storage (singleton/config data that's
        // read on every call anyway). A variant like `DataKey::Balance(addr)`
        // takes an argument identifying a specific entity -- that's the
        // signature of per-user data that does not belong in instance storage.
        let Some((args_open, args_close)) = scan_balanced_parens(source, key_path_m.end()) else {
            continue;
        };

        let key_expr = format!("{key_path}{}", &source[args_open..args_close]);
        let call_end = find_call_close_paren(source, args_close);
        let line = line_number_at(source, whole.start());
        let snippet = source
            .lines()
            .nth(line - 1)
            .unwrap_or(whole.as_str())
            .trim()
            .to_string();
        let fixable = method == "set" || method == "get" || method == "has";

        findings.push(Finding {
            pattern: PatternKind::WrongStorageType,
            line,
            snippet,
            message: format!(
                "keyed data `{key_expr}` stored in instance() storage; instance storage is a \
                 single shared ledger entry read/written on nearly every contract call, so this \
                 entry grows unbounded and taxes every invocation, not just calls that touch \
                 this key. Use persistent() storage instead, with an explicit TTL extension."
            ),
            severity: Severity::High,
            fixable,
            key_expr: Some(key_expr),
            accessor_method: Some(method.to_string()),
            instance_span: fixable.then_some((instance_tok.start(), instance_tok.end())),
            call_end: fixable.then_some(call_end),
        });
    }

    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_keyed_variant_in_instance_storage() {
        let src = r#"
            fn set_balance(env: Env, user: Address, amount: i128) {
                env.storage().instance().set(&DataKey::Balance(user), &amount);
            }
        "#;
        let findings = analyze(src);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].pattern, PatternKind::WrongStorageType);
        assert!(findings[0].fixable);
        assert_eq!(findings[0].key_expr.as_deref(), Some("DataKey::Balance(user)"));
    }

    #[test]
    fn flags_call_wrapped_across_multiple_lines_by_rustfmt() {
        let src = "fn get_balance(env: Env, user: Address) -> i128 {\n    env\n        .storage()\n        .instance()\n        .get(&DataKey::Balance(user))\n        .unwrap_or(0)\n}\n";
        let findings = analyze(src);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line, 2);
        assert!(findings[0].fixable);
    }

    #[test]
    fn handles_nested_parens_in_key_args_correctly() {
        let src = r#"
            fn set_balance(env: Env, user: Address, amount: i128) {
                env.storage().instance().set(&DataKey::Balance(user.clone()), &amount);
            }
        "#;
        let findings = analyze(src);
        assert_eq!(findings.len(), 1);
        assert_eq!(
            findings[0].key_expr.as_deref(),
            Some("DataKey::Balance(user.clone())")
        );
    }

    #[test]
    fn handles_nested_parens_in_value_arg_when_finding_call_end() {
        // The second `set()` argument here (`&(total + amount)`) has its own
        // parens; the call-end scan must not stop early on those.
        let src = "fn f(env: Env, user: Address, total: i128, amount: i128) { env.storage().instance().set(&DataKey::Balance(user), &(total + amount)); }";
        let findings = analyze(src);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].call_end.unwrap() > findings[0].instance_span.unwrap().1);
        // call_end should land right after the final `)` of the whole set(...) call.
        assert_eq!(&src[..findings[0].call_end.unwrap()].chars().last().unwrap().to_string(), ")");
    }

    #[test]
    fn does_not_flag_bare_singleton_variant() {
        let src = r#"
            fn set_admin(env: Env, admin: Address) {
                env.storage().instance().set(&DataKey::Admin, &admin);
            }
        "#;
        let findings = analyze(src);
        assert!(findings.is_empty());
    }

    #[test]
    fn does_not_flag_persistent_storage_already() {
        let src = r#"
            fn set_balance(env: Env, user: Address, amount: i128) {
                env.storage().persistent().set(&DataKey::Balance(user), &amount);
            }
        "#;
        let findings = analyze(src);
        assert!(findings.is_empty());
    }
}
