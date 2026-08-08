use similar::TextDiff;

/// Builds a standard unified diff (git-apply-able) between `original` and
/// `fixed` source text, using `path` for both the `a/` and `b/` headers.
pub fn unified_diff(path: &str, original: &str, fixed: &str) -> String {
    let diff = TextDiff::from_lines(original, fixed);
    diff.unified_diff()
        .context_radius(3)
        .header(&format!("a/{path}"), &format!("b/{path}"))
        .to_string()
}
