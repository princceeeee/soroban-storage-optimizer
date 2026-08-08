use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "soroban-storage-optimizer",
    version,
    about = "Finds Soroban contract storage cost anti-patterns and generates concrete fixes as unified diffs.",
    long_about = "soroban-storage-optimizer is a companion to soroban-cost-linter: the linter tells you \
what's wrong, this tool shows you the fix. It analyzes Soroban contract source for storage cost \
anti-patterns and, for supported patterns, generates a concrete rewritten version of the flagged \
code as a unified diff you can review and `git apply`."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Analyze a file and report anti-patterns (no fixes generated).
    Check {
        /// Path to a Rust source file (typically lib.rs or a contract module).
        path: PathBuf,
    },
    /// Analyze a file and generate a concrete fix for supported patterns,
    /// printed as a unified diff (or written with --apply).
    Fix {
        /// Path to a Rust source file (typically lib.rs or a contract module).
        path: PathBuf,

        /// Use Claude to review and polish the deterministic template fix
        /// instead of using the template as-is. Requires ANTHROPIC_API_KEY.
        /// Falls back to the template fix (with a warning) if the API call
        /// fails or the key is missing.
        #[arg(long)]
        llm: bool,

        /// Model to use when --llm is set.
        #[arg(long, default_value = "claude-sonnet-5")]
        model: String,

        /// Apply the fix directly to the file instead of printing a diff.
        #[arg(long)]
        apply: bool,

        /// Write the unified diff to this path instead of stdout.
        #[arg(long)]
        out: Option<PathBuf>,

        /// Assumed number of distinct keyed entries already accumulated,
        /// for the cost comparison (e.g. number of users who've interacted
        /// with the contract so far).
        #[arg(long, default_value_t = 10_000)]
        cost_entry_count: u64,

        /// Assumed average size in bytes of one keyed entry's value, for the
        /// cost comparison.
        #[arg(long, default_value_t = 64)]
        cost_entry_bytes: u64,

        /// Skip printing the before/after cost comparison.
        #[arg(long)]
        no_cost_report: bool,
    },
}
