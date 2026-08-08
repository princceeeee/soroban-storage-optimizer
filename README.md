# soroban-storage-optimizer

Finds Soroban contract storage cost anti-patterns and generates a **concrete,
reviewable fix** for them -- as a standard unified diff you `git apply`.

## How this relates to soroban-cost-linter

[`soroban-cost-linter`](https://github.com/search?q=soroban-cost-linter) (Tollcraft)
already does a great job telling you *what's wrong* with your contract's
storage usage. This tool is a companion, not a competitor:

> **soroban-cost-linter tells you what's wrong. soroban-storage-optimizer shows you the fix.**

Run the linter in CI to catch anti-patterns. Run this tool locally (or as a
suggested fix in a PR) when you're ready to actually resolve one -- it hands
you a diff instead of a TODO comment.

## What it detects

| Pattern | Detection | Concrete fix generated? |
|---|---|---|
| **Wrong storage type** (keyed/per-entity data in `instance()` storage) | ✅ | ✅ Yes -- this is the fully-implemented MVP pattern |
| Unbounded `Vec` growth | ✅ (heuristic) | Not yet -- [#2](../../issues) |
| Redundant repeated writes to the same key | ✅ (heuristic) | Not yet -- [#2](../../issues) |
| Missing TTL extension on persistent writes | ✅ (heuristic) | Not yet -- shares its fix shape with the pattern above; see [#1](../../issues) |

This is intentional, not a shortcut: the brief for this tool was to get one
anti-pattern working end-to-end with a real, correct fix before generalizing.
Wrong-storage-type was picked because it's the highest-leverage, most common
mistake in real Soroban contracts (see [Why this matters](#why-this-matters)
below), and it has an unambiguous, mechanical correct fix. The other three
patterns are still useful today as detection-only signals (run `check` to see
them) and are scoped out as concrete follow-up issues -- see [SETUP.md](SETUP.md).

## Why this matters

Soroban's `instance()` storage is a single ledger entry shared by your entire
contract, and it's loaded on essentially every invocation. If you store
per-user data there (`DataKey::Balance(Address)`, `DataKey::Allowance(from,
to)`, etc.), that one entry grows with every new user who ever interacts with
your contract -- and *every single call*, even ones from unrelated users, now
has to read (and on update, rewrite) that whole, ever-growing blob.

`persistent()` storage gives each keyed entry its own ledger entry instead, so
cost per call stays flat (O(1) in total users) rather than growing with your
contract's entire user base (O(n)). The tradeoff is that persistent (and
temporary) entries have a TTL and need to be explicitly extended, or they
expire -- which is why the fix this tool generates always pairs the
`persistent()` conversion with an `extend_ttl()` call.

## Installation

```bash
git clone https://github.com/coolhillblack/soroban-storage-optimizer
cd soroban-storage-optimizer
cargo build --release
# binary at target/release/soroban-storage-optimizer
```

## Usage

```bash
# Report anti-patterns only (like the linter) -- no fixes generated.
soroban-storage-optimizer check src/lib.rs

# Generate a fix as a unified diff, printed to stdout.
soroban-storage-optimizer fix src/lib.rs

# Write the diff to a file instead, then review and apply it yourself.
soroban-storage-optimizer fix src/lib.rs --out storage-fix.patch
git apply storage-fix.patch

# Apply the fix directly to the file instead of emitting a diff.
soroban-storage-optimizer fix src/lib.rs --apply

# Use Claude to review/polish the deterministic template fix (see below).
# Requires ANTHROPIC_API_KEY in the environment.
soroban-storage-optimizer fix src/lib.rs --llm
```

### How the fix is generated

By default, `fix` uses a **deterministic, rule-based template**: it swaps the
flagged `.instance()` for `.persistent()` (using precise byte-span matching,
so it correctly handles calls rustfmt has wrapped across several lines), and
inserts a matching `extend_ttl()` call plus the TTL tuning constants it needs
(added once, near the top of the file, if not already present). This always
works, requires no network access or API key, and is what CI's smoke test
exercises.

Pass `--llm` to additionally send that deterministic fix to Claude as a
*reference patch* and ask it to review and polish the result (fix
indentation/naming, catch anything the template missed) -- rather than asking
a model to invent Soroban storage semantics from scratch. If the API call
fails or `ANTHROPIC_API_KEY` isn't set, it falls back to the template fix
with a warning, so this is always a safe flag to pass.

## Before / after demo

[`fixtures/vault_before.rs`](fixtures/vault_before.rs) is a small vault
contract with the anti-pattern this tool fixes (plus an unrelated unbounded-Vec
issue, left as detection-only). Running:

```bash
soroban-storage-optimizer fix fixtures/vault_before.rs
```

produces [`fixtures/vault_fix.patch`](fixtures/vault_fix.patch), which applied
to the "before" file produces [`fixtures/vault_after.rs`](fixtures/vault_after.rs).
The diff:

```diff
--- a/vault.rs
+++ b/vault.rs
@@ -1,6 +1,12 @@
 #![no_std]
 use soroban_sdk::{contract, contractimpl, contracttype, Address, Env, Vec};
 
+// Added by soroban-storage-optimizer: TTL tuning constants for the
+// persistent-storage conversion below. Tune these to your contract's actual
+// access patterns -- see https://developers.stellar.org/docs/build/guides/storage
+const PERSISTENT_BUMP_AMOUNT: u32 = 518_400; // ~30 days at 5s ledger close time
+const PERSISTENT_LIFETIME_THRESHOLD: u32 = 501_120; // extend once < ~29 days remain
+
 #[contracttype]
 #[derive(Clone)]
 pub enum DataKey {
@@ -32,11 +38,12 @@
 
         let current: i128 = env
             .storage()
-            .instance()
+            .persistent()
             .get(&DataKey::Balance(user.clone()))
             .unwrap_or(0);
         let updated = current + amount;
-        env.storage().instance().set(&DataKey::Balance(user.clone()), &updated);
+        env.storage().persistent().set(&DataKey::Balance(user.clone()), &updated);
+        env.storage().persistent().extend_ttl(&DataKey::Balance(user.clone()), PERSISTENT_LIFETIME_THRESHOLD, PERSISTENT_BUMP_AMOUNT);
 
         let total: i128 = env.storage().instance().get(&DataKey::TotalDeposits).unwrap_or(0);
         env.storage().instance().set(&DataKey::TotalDeposits, &(total + amount));
@@ -53,10 +60,10 @@
     }
 
     pub fn get_balance(env: Env, user: Address) -> i128 {
-        env.storage().instance().get(&DataKey::Balance(user)).unwrap_or(0)
+        env.storage().persistent().get(&DataKey::Balance(user)).unwrap_or(0)
     }
 
     pub fn has_account(env: Env, user: Address) -> bool {
-        env.storage().instance().has(&DataKey::Balance(user))
+        env.storage().persistent().has(&DataKey::Balance(user))
     }
 }
```

Note what the tool correctly leaves alone: `DataKey::Admin` and
`DataKey::TotalDeposits` are bare singleton variants (no per-entity argument),
so instance storage is the *right* choice for them and they're untouched.
Only the keyed `DataKey::Balance(Address)` accessors are flagged and fixed.

## Cost estimate

`fix` also prints a before/after resource-cost comparison for the
wrong-storage-type fix:

```
Estimated cost of ONE more `set()` call on this key (illustrative, see cost.rs docs):

  before -- instance() storage, 10000 accumulated keyed entries      2566600 stroops (~0.2566600 XLM)
  after  -- persistent() storage, this key's own entry         6100 stroops (~0.0006100 XLM)
  -> ~2560500 stroops (99.8%) cheaper per call, and this gap widens as more users join --
     the "before" cost is O(n) in total users, the "after" cost is O(1).
```

**This is intentionally illustrative, not authoritative.** Soroban resource
fees are network-config-driven (see [CAP-0066](https://github.com/stellar/stellar-protocol)'s
per-KB write fee formula) and shift over time. The constants in
[`src/cost.rs`](src/cost.rs) are order-of-magnitude stand-ins chosen to make
the *relative, directional* comparison clear -- namely that instance-storage
misuse gets worse as your user base grows while persistent storage doesn't.
Always confirm real transaction costs with `stellar contract simulate` or the
RPC `simulateTransaction` method before relying on exact numbers. You can
adjust the assumed entry count/size with `--cost-entry-count` and
`--cost-entry-bytes`.

## Known limitations

- Detection is regex-based over source text, not a full AST/semantic
  analysis. It's deliberately built to handle real-world rustfmt formatting
  (multi-line chained calls, nested parens in arguments), but a sufficiently
  unusual formatting style or macro-generated storage call could still be
  missed. See [#4](../../issues) for the tracked follow-up (batch/crate-wide
  analysis with more robust parsing).
- The "keyed vs. bare singleton" heuristic (does the `DataKey` variant take a
  constructor argument?) covers the overwhelmingly common real-world
  convention, but a contract using a different `DataKey` shape entirely won't
  be recognized.
- The three detection-only patterns are heuristics with known false-
  positive/negative modes documented in their respective source files
  (`src/patterns/*.rs`).

## Contributing

See [SETUP.md](SETUP.md) for local dev setup and a list of scoped, open
issues if you'd like to contribute.

## License

MIT -- see [LICENSE](LICENSE).
