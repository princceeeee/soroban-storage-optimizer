mod analyzer;
mod cli;
mod cost;
mod diff;
mod fixer;
mod patterns;

use std::fs;
use std::process::ExitCode;

use clap::Parser;

use cli::{Cli, Command};
use patterns::{Finding, PatternKind, Severity};

fn print_findings(path: &str, findings: &[Finding]) {
    if findings.is_empty() {
        println!("{path}: no storage cost anti-patterns found.");
        return;
    }

    for f in findings {
        let fixable = if f.fixable { "fixable" } else { "detection-only" };
        println!(
            "{path}:{}: [{}] {} ({})\n    {}\n    -> {}\n",
            f.line, f.severity, f.pattern, fixable, f.snippet, f.message
        );
    }

    let high = findings.iter().filter(|f| f.severity == Severity::High).count();
    let medium = findings.iter().filter(|f| f.severity == Severity::Medium).count();
    let low = findings.iter().filter(|f| f.severity == Severity::Low).count();
    println!("{path}: {} finding(s) -- {high} high, {medium} medium, {low} low.", findings.len());
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Command::Check { path } => {
            let path_str = path.display().to_string();
            let source = match fs::read_to_string(&path) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("error: could not read {path_str}: {e}");
                    return ExitCode::from(2);
                }
            };
            let findings = analyzer::analyze_source(&source);
            print_findings(&path_str, &findings);
            if findings.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }

        Command::Fix {
            path,
            llm,
            model,
            apply,
            out,
            cost_entry_count,
            cost_entry_bytes,
            no_cost_report,
        } => {
            let path_str = path.display().to_string();
            let source = match fs::read_to_string(&path) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("error: could not read {path_str}: {e}");
                    return ExitCode::from(2);
                }
            };

            let findings = analyzer::analyze_source(&source);
            let has_wrong_storage_type = findings
                .iter()
                .any(|f| f.pattern == PatternKind::WrongStorageType && f.fixable);

            let Some(fix_result) = fixer::generate_fix(&source, &findings, llm, &model) else {
                println!(
                    "{path_str}: no fixable anti-patterns found (this MVP generates concrete \
                     fixes for wrong-storage-type findings only; run `check` to see all detected \
                     patterns, including detection-only ones)."
                );
                return ExitCode::SUCCESS;
            };

            eprintln!(
                "info: fix generated via {}",
                match fix_result.method {
                    fixer::FixMethod::Template => "deterministic template (no LLM call)",
                    fixer::FixMethod::LlmRefined => "Claude-refined template",
                }
            );

            let unified = diff::unified_diff(&path_str, &source, &fix_result.fixed_source);

            if apply {
                if let Err(e) = fs::write(&path, &fix_result.fixed_source) {
                    eprintln!("error: could not write {path_str}: {e}");
                    return ExitCode::from(2);
                }
                println!("{path_str}: fix applied in place.");
            } else if let Some(out_path) = out {
                if let Err(e) = fs::write(&out_path, &unified) {
                    eprintln!("error: could not write {}: {e}", out_path.display());
                    return ExitCode::from(2);
                }
                println!(
                    "{}: wrote unified diff. Review it, then run `git apply {}`.",
                    out_path.display(),
                    out_path.display()
                );
            } else {
                print!("{unified}");
            }

            if !no_cost_report && has_wrong_storage_type {
                println!();
                println!("{}", cost::format_report(cost_entry_count, cost_entry_bytes));
            }

            ExitCode::SUCCESS
        }
    }
}
