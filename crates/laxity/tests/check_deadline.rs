//! the exit codes of laxity audit --check-deadline, run on the configuration at the repository root.
//!
//! the verdict arithmetic is tested in crates/laxity-audit/tests/reference.rs, so what this file holds is what only the binary decides: the exit code and which stream the verdict goes to.

use std::process::{Command, Output};

fn audit(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_laxity"))
        .arg("audit")
        .args(args)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .output()
        .expect("the laxity binary runs")
}

/// the stack's most expensive declared candidate carries an overlap with no number, so no upper bound exists and the verdict is the last line of the text.
#[test]
fn an_unpriced_overlap_exits_4_with_the_verdict_last() {
    let out = audit(&["--check-deadline"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(4), "{stdout}");
    let last = stdout.lines().last().unwrap_or_default();
    assert!(last.starts_with("deadline no upper bound"), "{last}");
}

/// under the TOML form the verdict goes to stderr, so that standard output stays a document a parser reads.
#[test]
fn a_placement_within_the_deadline_exits_0_and_keeps_the_toml_clean() {
    let out = audit(&[
        "--format",
        "toml",
        "--place",
        "stack=sram1",
        "--check-deadline",
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stdout}{stderr}");
    assert!(stdout.starts_with("report_version = 1\n"), "{stdout}");
    assert!(!stdout.contains("deadline within"), "{stdout}");
    assert!(stderr.contains("deadline within"), "{stderr}");
}
