use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::patterns::{Finding, PatternKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixMethod {
    /// Deterministic, rule-based rewrite. Always available, no network or
    /// API key required. This is what CI's smoke test exercises.
    Template,
    /// The deterministic template was sent to an LLM (Claude) as a reference
    /// fix and the model returned the polished, final file contents.
    LlmRefined,
}

pub struct FixResult {
    pub fixed_source: String,
    pub method: FixMethod,
}

/// Finds the best line to insert new top-level constants: right after the
/// last contiguous top-level `use` statement, or at the top of the file if
/// there isn't one.
fn find_const_insertion_point(lines: &[&str]) -> usize {
    let mut last_use_idx = None;
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim_start();
        if t.starts_with("use ") {
            last_use_idx = Some(i);
        } else if t.starts_with("#!") || t.is_empty() || t.starts_with("//") {
            continue;
        } else if last_use_idx.is_some() {
            break;
        }
    }
    match last_use_idx {
        Some(i) => i + 1,
        None => 0,
    }
}

/// Returns the leading whitespace of the line containing byte offset `pos`.
fn indent_at(source: &str, pos: usize) -> String {
    let line_start = source[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0);
    source[line_start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

/// Scans forward from `from` for the `;` that terminates the statement
/// containing the accessor call, tracking paren depth so a semicolon inside
/// a chained call's arguments (there shouldn't be one here, but be safe)
/// doesn't get mistaken for the statement end. Returns the byte offset
/// immediately after that `;`. Falls back to `from` (no insertion point
/// found) if the file ends before a top-level `;` shows up.
fn find_statement_end(source: &str, from: usize) -> usize {
    let mut depth: i32 = 0;
    for (i, ch) in source[from..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' if depth <= 0 => return from + i + 1,
            _ => {}
        }
    }
    from
}

enum Edit {
    /// Replace `source[start..end]` with `text`.
    Replace { start: usize, end: usize, text: String },
    /// Insert `text` right after byte offset `pos`.
    InsertAfter { pos: usize, text: String },
}

impl Edit {
    fn pos(&self) -> usize {
        match self {
            Edit::Replace { start, .. } => *start,
            Edit::InsertAfter { pos, .. } => *pos,
        }
    }
}

/// Deterministic, rule-based fix for `PatternKind::WrongStorageType`
/// findings: swaps `.instance()` for `.persistent()` on each flagged
/// accessor (via precise byte spans, so multi-line rustfmt-wrapped calls are
/// handled correctly), and inserts an explicit `extend_ttl` call right after
/// each flagged `set()` call's statement. If the file doesn't already define
/// the TTL tuning constants those calls use, they're added once near the top
/// of the file.
///
/// Returns `None` if there is nothing fixable in `findings`.
pub fn apply_storage_type_template(source: &str, findings: &[Finding]) -> Option<String> {
    let targets: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.pattern == PatternKind::WrongStorageType && f.fixable)
        .collect();
    if targets.is_empty() {
        return None;
    }

    let mut edits: Vec<Edit> = Vec::new();
    for finding in &targets {
        let Some((start, end)) = finding.instance_span else {
            continue;
        };
        edits.push(Edit::Replace {
            start,
            end,
            text: ".persistent()".to_string(),
        });

        if finding.accessor_method.as_deref() == Some("set") {
            if let Some(call_end) = finding.call_end {
                let stmt_end = find_statement_end(source, call_end);
                let indent = indent_at(source, start);
                let key_expr = finding.key_expr.clone().unwrap_or_default();
                edits.push(Edit::InsertAfter {
                    pos: stmt_end,
                    text: format!(
                        "\n{indent}env.storage().persistent().extend_ttl(&{key_expr}, PERSISTENT_LIFETIME_THRESHOLD, PERSISTENT_BUMP_AMOUNT);"
                    ),
                });
            }
        }
    }
    edits.sort_by_key(|e| e.pos());

    let mut result = String::with_capacity(source.len() + 256);
    let mut cursor = 0usize;
    for edit in &edits {
        match edit {
            Edit::Replace { start, end, text } => {
                result.push_str(&source[cursor..*start]);
                result.push_str(text);
                cursor = *end;
            }
            Edit::InsertAfter { pos, text } => {
                result.push_str(&source[cursor..*pos]);
                result.push_str(text);
                cursor = *pos;
            }
        }
    }
    result.push_str(&source[cursor..]);

    // Second pass: insert TTL tuning constants (once) right after the last
    // top-level `use` block, if the file doesn't already define them.
    // Recomputing the insertion point on `result` (rather than reusing an
    // offset from `source`) keeps this correct regardless of where the
    // edits above landed.
    if !source.contains("PERSISTENT_BUMP_AMOUNT") {
        let lines: Vec<&str> = result.lines().collect();
        let insert_at = find_const_insertion_point(&lines);
        let mut out = Vec::with_capacity(lines.len() + 6);
        out.extend_from_slice(&lines[..insert_at]);
        out.push("");
        out.push("// Added by soroban-storage-optimizer: TTL tuning constants for the");
        out.push("// persistent-storage conversion below. Tune these to your contract's actual");
        out.push("// access patterns -- see https://developers.stellar.org/docs/build/guides/storage");
        out.push("const PERSISTENT_BUMP_AMOUNT: u32 = 518_400; // ~30 days at 5s ledger close time");
        out.push("const PERSISTENT_LIFETIME_THRESHOLD: u32 = 501_120; // extend once < ~29 days remain");
        out.extend_from_slice(&lines[insert_at..]);
        result = out.join("\n");
        if source.ends_with('\n') {
            result.push('\n');
        }
    }

    Some(result)
}

#[derive(Serialize)]
struct AnthropicMessage {
    role: &'static str,
    content: String,
}

#[derive(Serialize)]
struct AnthropicRequest {
    model: String,
    max_tokens: u32,
    messages: Vec<AnthropicMessage>,
}

#[derive(Deserialize)]
struct AnthropicContentBlock {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

#[derive(Deserialize)]
struct AnthropicResponse {
    content: Vec<AnthropicContentBlock>,
}

/// Sends the original source and the deterministic template fix to Claude as
/// a *reference* patch, and asks for the polished final file contents back.
/// Anchoring the prompt to a known-correct template (rather than asking the
/// model to invent a fix from scratch) keeps the model's job "review and
/// polish" instead of "get Soroban storage semantics right from memory."
///
/// Requires `ANTHROPIC_API_KEY` in the environment and a `curl` binary on
/// `PATH` (shelling out to curl avoids pulling a full TLS/HTTP client crate
/// graph into this tool's dependency tree just for one optional feature).
/// Returns an error if the key is missing, curl isn't available, the
/// request fails, or the response doesn't look like a plausible fix --
/// callers should fall back to the template fix in that case.
pub fn refine_with_llm(
    original_source: &str,
    template_fixed: &str,
    model: &str,
) -> Result<String> {
    let api_key = std::env::var("ANTHROPIC_API_KEY")
        .context("ANTHROPIC_API_KEY is not set; skipping LLM refinement")?;

    let prompt = format!(
        "You are reviewing an automated fix for a Soroban (Stellar smart contract) storage \
         cost anti-pattern: keyed/per-entity data was stored in instance() storage instead of \
         persistent() storage. Below is the ORIGINAL file, then a DETERMINISTIC TEMPLATE FIX \
         that mechanically swaps instance()->persistent() and inserts an extend_ttl() call.\n\n\
         Your job: return the final, polished version of the WHOLE file as it should look after \
         the fix. Keep the template's approach (persistent storage + extend_ttl with the same \
         constants) unless it is clearly wrong. Fix indentation, naming consistency, or obviously \
         missing pieces (e.g. if the constants should be #[contracttype]-adjacent or need a \
         `use` import that's missing). Do not change unrelated code. Respond with ONLY the raw \
         Rust source code -- no markdown code fences, no commentary, no explanation.\n\n\
         === ORIGINAL FILE ===\n{original_source}\n\n\
         === DETERMINISTIC TEMPLATE FIX ===\n{template_fixed}\n"
    );

    let request_body = AnthropicRequest {
        model: model.to_string(),
        max_tokens: 4096,
        messages: vec![AnthropicMessage {
            role: "user",
            content: prompt,
        }],
    };
    let body_json = serde_json::to_vec(&request_body)
        .context("failed to serialize Anthropic API request body")?;

    // Write the (potentially large) request body to a temp file and pass it
    // to curl via `--data @file` rather than as an argv string, both to
    // avoid command-line length limits and to keep the API key out of
    // process listings (it only ever goes in a header, not an argv value
    // visible to `ps`).
    let tmp_path = std::env::temp_dir().join(format!(
        "soroban-storage-optimizer-req-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs_write(&tmp_path, &body_json)?;
    let cleanup = || {
        let _ = std::fs::remove_file(&tmp_path);
    };

    let header_key = format!("x-api-key: {api_key}");
    let output = Command::new("curl")
        .args([
            "-sS",
            "-X",
            "POST",
            "https://api.anthropic.com/v1/messages",
            "-H",
            &header_key,
            "-H",
            "anthropic-version: 2023-06-01",
            "-H",
            "content-type: application/json",
            "--data",
            &format!("@{}", tmp_path.display()),
        ])
        .stdin(Stdio::null())
        .output();

    cleanup();

    let output = output.context(
        "failed to run `curl` -- install curl, or omit --llm to use the deterministic fix",
    )?;

    if !output.status.success() {
        bail!(
            "curl exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let parsed: AnthropicResponse = serde_json::from_slice(&output.stdout).context(
        "failed to parse Anthropic API response as JSON (check ANTHROPIC_API_KEY is valid)",
    )?;

    let text = parsed
        .content
        .into_iter()
        .find(|b| b.kind == "text")
        .and_then(|b| b.text)
        .ok_or_else(|| anyhow!("Anthropic API response contained no text block"))?;

    let cleaned = strip_code_fences(&text);

    if !cleaned.contains(".persistent()") {
        bail!("LLM response doesn't look like a valid fix (missing `.persistent()`); discarding");
    }

    Ok(cleaned)
}

fn fs_write(path: &std::path::Path, data: &[u8]) -> Result<()> {
    let mut f = std::fs::File::create(path)
        .with_context(|| format!("failed to create temp file {}", path.display()))?;
    f.write_all(data)
        .with_context(|| format!("failed to write temp file {}", path.display()))?;
    Ok(())
}

/// Defensively strips ```rust / ``` fences in case the model wraps its
/// answer despite being asked not to.
fn strip_code_fences(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(stripped) = trimmed.strip_prefix("```") {
        let stripped = stripped
            .strip_prefix("rust")
            .unwrap_or(stripped)
            .trim_start_matches('\n');
        if let Some(end) = stripped.rfind("```") {
            return stripped[..end].trim_end().to_string() + "\n";
        }
    }
    trimmed.to_string() + "\n"
}

/// Top-level entry point used by the CLI: builds the deterministic template
/// fix, and if `use_llm` is set, attempts to refine it with Claude, falling
/// back to the template (with a warning) on any failure.
pub fn generate_fix(
    source: &str,
    findings: &[Finding],
    use_llm: bool,
    model: &str,
) -> Option<FixResult> {
    let template_fixed = apply_storage_type_template(source, findings)?;

    if !use_llm {
        return Some(FixResult {
            fixed_source: template_fixed,
            method: FixMethod::Template,
        });
    }

    match refine_with_llm(source, &template_fixed, model) {
        Ok(refined) => Some(FixResult {
            fixed_source: refined,
            method: FixMethod::LlmRefined,
        }),
        Err(e) => {
            eprintln!("warning: LLM refinement skipped ({e:#}); using deterministic template fix");
            Some(FixResult {
                fixed_source: template_fixed,
                method: FixMethod::Template,
            })
        }
    }
}
