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

/// the most expensive declared candidate of either object carries an overlap with no number, so no upper bound exists and the verdict is the last line of the text.
#[test]
fn an_unpriced_overlap_exits_4_with_the_verdict_last() {
    let out = audit(&["--check-deadline"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(4), "{stdout}");
    let last = stdout.lines().last().unwrap_or_default();
    assert!(last.starts_with("deadline no upper bound"), "{last}");
}

/// under the TOML form the verdict goes to stderr, so that standard output stays a document a parser reads. the shipped configuration has no placement within its deadline while the radio's receive buffer shares SRAM3 with the inference state unmeasured, so this runs on a copy without the radio, with its paths made absolute.
#[test]
fn a_placement_within_the_deadline_exits_0_and_keeps_the_toml_clean() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .canonicalize()
        .unwrap();
    let shipped = std::fs::read_to_string(root.join("laxity.toml")).unwrap();
    let radio = "[[requester]]\nname = \"emw3080\"\nendpoint = \"spi dma\"\nobject = \"wifi.packet_pool\"\n";
    assert_eq!(shipped.matches(radio).count(), 1, "the radio block moved");
    let platform = "platform = \"stm32u585\"\n";
    let copy = shipped
        .replace(radio, "")
        .replace("= \"build/", &format!("= \"{}/build/", root.display()))
        .replace("= \"profiles/", &format!("= \"{}/profiles/", root.display()))
        .replacen(
            platform,
            &format!(
                "{platform}profile = \"{0}/profiles/stm32u585.toml\"\ncharacterisation = \"{0}/profiles/stm32u585.characterisation.toml\"\n",
                root.display()
            ),
            1,
        );
    let dir = std::env::temp_dir().join(format!("laxity-no-radio-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("laxity.toml"), copy).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_laxity"))
        .arg("audit")
        .args([
            "--format",
            "toml",
            "--place",
            "arena=sram1",
            "--place",
            "stack=sram1",
            "--check-deadline",
        ])
        .current_dir(&dir)
        .output()
        .expect("the laxity binary runs");
    std::fs::remove_dir_all(&dir).unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stdout}{stderr}");
    assert!(stdout.starts_with("report_version = 1\n"), "{stdout}");
    assert!(!stdout.contains("deadline within"), "{stdout}");
    assert!(stderr.contains("deadline within"), "{stderr}");
}

/// a deadline below the window is exceeded by the window alone, whatever the placement costs, and the binary says so with exit 3.
#[test]
fn a_deadline_below_the_window_exits_3() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .canonicalize()
        .unwrap();
    let declared = std::fs::read_to_string(root.join("laxity.toml")).unwrap();
    let field = |key: &str| -> u64 {
        let line = declared
            .lines()
            .find(|line| line.starts_with(&format!("{key} = ")))
            .unwrap_or_else(|| panic!("no {key} in laxity.toml"));
        line[key.len() + 3..].parse().unwrap()
    };
    let (window, deadline) = (field("window_cycles"), field("deadline_cycles"));
    let table = "object_table = \"profiles/stm32u585.objects.toml\"";
    assert_eq!(declared.matches(table).count(), 1);
    // the copy sits outside the tree, so every path it reads is written out in full, and the elf it still names is not a file there, which leaves the committed table.
    let copy = declared
        .replacen(
            table,
            &format!(
                "object_table = \"{0}/profiles/stm32u585.objects.toml\"\nprofile = \"{0}/profiles/stm32u585.toml\"\ncharacterisation = \"{0}/profiles/stm32u585.characterisation.toml\"",
                root.display()
            ),
            1,
        )
        .replacen(
            &format!("deadline_cycles = {deadline}"),
            &format!("deadline_cycles = {}", window - 1),
            1,
        );
    let dir = std::env::temp_dir().join(format!("laxity-deadline-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("laxity.toml"), copy).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_laxity"))
        .args(["audit", "--place", "stack=sram1", "--check-deadline"])
        .current_dir(&dir)
        .output()
        .expect("the laxity binary runs");
    std::fs::remove_dir_all(&dir).unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stdout}{stderr}");
    assert!(
        stdout
            .lines()
            .last()
            .unwrap_or_default()
            .starts_with("deadline exceeded"),
        "{stdout}"
    );
}
