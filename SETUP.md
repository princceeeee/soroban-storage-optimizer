# SETUP.md

## Local development

```bash
git clone https://github.com/coolhillblack/soroban-storage-optimizer
cd soroban-storage-optimizer

cargo build           # debug build
cargo test             # unit tests (analyzer + fixer + cost model)
cargo build --release  # release build, used by the smoke test below
```

### Running the tool against the demo fixture

```bash
# Detection only:
cargo run -- check fixtures/vault_before.rs

# Generate a fix (deterministic template, no API key needed):
cargo run -- fix fixtures/vault_before.rs

# With Claude reviewing/polishing the template fix:
export ANTHROPIC_API_KEY=sk-ant-...
cargo run -- fix fixtures/vault_before.rs --llm
```

`--llm` shells out to `curl` (rather than pulling a full HTTP/TLS client
crate into the dependency tree) -- make sure `curl` is on your `PATH`. It
falls back to the deterministic fix with a warning if the API call fails or
the key is missing, so it's always safe to try.

### Reproducing the smoke test locally

This is what CI runs; useful to sanity-check before opening a PR:

```bash
cargo build --release
cp fixtures/vault_before.rs /tmp/smoke.rs
./target/release/soroban-storage-optimizer check /tmp/smoke.rs   # expect wrong-storage-type findings
./target/release/soroban-storage-optimizer fix /tmp/smoke.rs --apply
./target/release/soroban-storage-optimizer check /tmp/smoke.rs   # expect no wrong-storage-type findings

# Regression check: the checked-in demo patch should still reproduce vault_after.rs
mkdir -p /tmp/regression && cd /tmp/regression
cp ../../fixtures/vault_before.rs vault.rs   # adjust path as needed
cp ../../fixtures/vault_fix.patch fix.patch
patch -p1 < fix.patch
diff -u vault.rs ../../fixtures/vault_after.rs
```

## Project layout

```
src/
  main.rs               -- CLI wiring
  cli.rs                -- clap argument definitions
  analyzer.rs            -- runs all pattern detectors over a file
  patterns/
    storage_type.rs       -- fully implemented: detection + fix data
    unbounded_vec.rs       -- detection-only
    redundant_writes.rs    -- detection-only
    ttl_bump.rs            -- detection-only
  fixer.rs                -- deterministic template fix + optional LLM refinement
  diff.rs                 -- unified diff generation
  cost.rs                 -- illustrative before/after fee estimate
fixtures/
  vault_before.rs          -- demo contract with intentional anti-patterns
  vault_after.rs           -- result of running `fix --apply` on vault_before.rs
  vault_fix.patch          -- the diff between the two, as a demo artifact
```

## Open issues / good first contributions

These are scoped with concrete acceptance criteria. Please comment on an
issue before starting work so two people don't duplicate effort.

### 1. Concrete fix generation for missing TTL bumps

`src/patterns/ttl_bump.rs` currently only *detects* `persistent()` writes
with no `extend_ttl()` call anywhere in the file -- it doesn't generate a
fix. Since this shares its fix shape with the extend_ttl insertion already
implemented in `fixer.rs` for the wrong-storage-type pattern, this is mostly
a matter of generalizing that insertion logic to run independently of a
storage-type conversion.

**Acceptance criteria:**
- `fix` generates a concrete `extend_ttl()` insertion (with sensible default
  tuning constants, matching the existing convention) for `MissingTtlBump`
  findings, not just `WrongStorageType` ones.
- A new fixture (or an addition to the existing one) demonstrates a
  `persistent().set()` call with no TTL bump, fixed end-to-end, with a test
  asserting the generated diff applies cleanly and the fixed file re-checks
  clean.
- README's pattern-support table is updated.

### 2. Batch analysis across a whole crate

Currently the tool takes a single file path. Real contracts are usually
split across multiple modules.

**Acceptance criteria:**
- New `analyze` / `fix` mode (e.g. `soroban-storage-optimizer check --crate .`
  or a positional directory argument) that walks a directory tree, analyzing
  every `.rs` file under `src/` (respecting `.gitignore` / skipping
  `target/`).
- `check` output groups findings by file; `fix` produces either one combined
  diff (with correct multi-file unified-diff headers) or one diff per file
  written to an output directory -- pick one and document the choice.
- Unit or integration test covering at least two files, one with findings and
  one without.

### 3. Interactive mode to accept/reject individual fixes

**Acceptance criteria:**
- New `--interactive` flag on `fix` that, for each fixable finding, shows the
  relevant diff hunk and prompts the user (accept / reject / accept all
  remaining / quit), similar to `git add -p`.
- Only accepted hunks are included in the final diff/applied output.
- Works over a plain terminal (no dependency on a particular terminal
  emulator's advanced features); document the minimum terminal requirements
  if any new dependency is added.

### 4. GitHub Action: post suggested diffs on PRs

**Acceptance criteria:**
- A composite or Docker-based GitHub Action (in this repo, e.g. under
  `action.yml` + a small entrypoint script) that runs the analyzer+fixer
  against changed `.rs` files in a PR and posts the suggested diff(s) as a
  PR review comment (using `GITHUB_TOKEN`, no extra secrets required for the
  deterministic-template mode).
- A documented example workflow snippet in `README.md` showing how another
  repo would consume this action.
- Clearly documented behavior when there's nothing to fix (no-op, not a
  failing check) vs. when `check` finds detection-only issues (comment
  summary, doesn't block merge by default).

### 5. Cost regression detection between commits

**Acceptance criteria:**
- New subcommand (e.g. `soroban-storage-optimizer cost-diff --base <ref> --head <ref>`)
  that runs the analyzer against a file at two git refs and reports whether
  the estimated instance-storage cost model in `cost.rs` (entry count/size
  assumptions) got worse -- e.g. a previously-flagged-and-fixed key
  regressed back to `instance()` storage, or a new keyed variant was added to
  `instance()` storage.
- Non-zero exit code on a detected regression, suitable for a CI gate.
- Test fixture with a "before" and "after" commit-like pair (can be two files
  rather than an actual git history) demonstrating a caught regression and a
  clean pass.

### 6. AST-based parsing (replacing the regex-based analyzer)

Tracked as a larger, lower-priority follow-up: the current analyzer is
regex-based over source text (documented limitations in `README.md`). A
`syn`-based (or similar) parser would eliminate the remaining formatting-
edge-case blind spots and make patterns 1-5 above easier to build correctly,
at the cost of a heavier dependency and more implementation complexity.

**Acceptance criteria:**
- Existing behavior (all current unit tests) preserved.
- At least one previously-undetectable case (e.g. a storage call inside a
  macro invocation, or an unusual multi-statement formatting style) is now
  correctly handled, with a regression test.
- Performance on a real multi-thousand-line contract crate stays well under
  1 second (document the benchmark used).
