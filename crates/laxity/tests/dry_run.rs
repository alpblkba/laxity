//! the dry run reaches neither the board nor the filesystem.
//!
//! tools/check-style.sh runs every command this repository quotes through it, and a check that opened a port or read a capture would make the style check need hardware and would make it a side effect rather than a check.

use std::path::Path;
use std::process::Command;

fn binary() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_laxity"))
}

fn dry_run(args: &[&str]) -> (bool, String) {
    let out = Command::new(binary())
        .arg("--dry-run")
        .args(args)
        // the port is named through the environment, so pointing it at a path that cannot exist makes any attempt to open one fail loudly rather than pass in silence.
        .env("LAXITY_PORT", "/nonexistent/laxity-dry-run-port")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("the laxity binary runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

/// the working directory is the crate's own, which holds no build tree, no capture and no profile, so a subcommand that read one would fail here. every one of these accepts its arguments, which is what says the dry run stopped at them.
#[test]
fn every_subcommand_answers_without_reading_a_file_or_opening_a_port() {
    for args in [
        vec![
            "characterise",
            "--object",
            "arena",
            "--requester",
            "gpdma1",
            "--endpoint",
            "data",
        ],
        vec![
            "characterise",
            "--object",
            "arena",
            "--requester",
            "gpdma1",
            "--endpoint",
            "data",
            "--cell",
            "df-a1-s2-ag1",
        ],
        vec!["console", "i7c"],
        vec!["console", "j", "--allow-reset"],
        vec![
            "audit",
            "no-such.elf",
            "no-such-profile.toml",
            "no-such-characterisation.toml",
        ],
        // the discovering form takes no arguments and the dry run answers for it without walking anything.
        vec!["audit"],
        vec!["audit", "--format", "toml"],
        vec!["audit", "--place", "arena=sram3", "--place", "stack=sram1"],
        vec!["audit", "--against", "no-such-objects.toml"],
        vec!["audit", "--explain"],
        vec!["audit", "--workload", "inference"],
        vec!["audit", "--check-deadline"],
        vec![
            "audit",
            "--format",
            "text",
            "--check-deadline",
            "no-such.elf",
            "no-such-profile.toml",
            "no-such-characterisation.toml",
        ],
        vec!["summary", "a-capture-that-does-not-exist"],
        vec!["paper"],
        vec![
            "paper",
            "--captures",
            "no-such-captures",
            "--out",
            "no-such-out",
        ],
        vec!["doctor"],
    ] {
        let (ok, text) = dry_run(&args);
        assert!(ok, "{args:?} was refused: {text}");
        assert!(text.contains("arguments accepted"), "{args:?} said {text}");
    }
}

/// the viewer's arguments are checked by the viewer, so these run only in a build that carries it.
#[cfg(feature = "tui")]
#[test]
fn the_viewer_answers_without_reading_a_file_or_opening_a_port() {
    for args in [
        vec!["tui", "--file", "a-capture-that-does-not-exist.bin"],
        vec!["tui", "--serial"],
    ] {
        let (ok, text) = dry_run(&args);
        assert!(ok, "{args:?} was refused: {text}");
        assert!(text.contains("arguments accepted"), "{args:?} said {text}");
    }
}

/// with no source the viewer opens its home screen on a terminal, which a dry run cannot see, so the answer names both outcomes.
#[cfg(feature = "tui")]
#[test]
fn the_viewer_with_no_source_is_accepted_and_says_where_the_home_screen_opens() {
    let (ok, text) = dry_run(&["tui"]);
    assert!(ok, "{text}");
    assert_eq!(
        text.trim_end(),
        "laxity tui: arguments accepted, opens the home screen on a terminal and refuses elsewhere"
    );
}

/// a build without the viewer says so and how to get it back, rather than calling tui an unknown subcommand.
#[cfg(not(feature = "tui"))]
#[test]
fn a_build_without_the_viewer_refuses_tui_and_says_how_to_get_it() {
    let message = "laxity tui: this laxity was built without the viewer; reinstall it with the default features";
    for args in [
        vec!["--dry-run", "tui"],
        vec!["tui"],
        vec!["tui", "--file", "x.bin"],
    ] {
        let out = Command::new(binary())
            .args(&args)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("the laxity binary runs");
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr).trim_end(),
            message,
            "{args:?}"
        );
    }
    let help = Command::new(binary())
        .arg("--help")
        .output()
        .expect("the laxity binary runs");
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(!help.contains("laxity tui --help"), "{help}");
    assert!(help.contains("left out of this build"), "{help}");
}

/// a flag that takes a directory or a path takes the next word, and a word that begins with -- is the next flag rather than a name, so the run refuses it as the dry run does rather than writing into a directory called --captures.
#[test]
fn a_value_that_begins_with_two_hyphens_is_refused_by_the_dry_run_and_by_the_run() {
    let scratch = std::env::temp_dir().join(format!("laxity-two-hyphens-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    for (args, said) in [
        (
            vec!["paper", "--out", "--captures"],
            "--out takes a directory",
        ),
        (
            vec!["paper", "--captures", "--out"],
            "--captures takes a directory",
        ),
        (
            vec!["audit", "--against", "--explain"],
            "--against takes a path",
        ),
    ] {
        let (ok, text) = dry_run(&args);
        assert!(!ok, "{args:?} was accepted by the dry run: {text}");
        assert!(text.contains(said), "{args:?} said {text}");
        // the run starts where no laxity.toml can be found, so a refusal any later than the flags names the missing configuration and not the flag.
        let out = Command::new(binary())
            .args(&args)
            .current_dir(&scratch)
            .output()
            .expect("the laxity binary runs");
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{args:?} ran: {text}");
        assert!(text.contains(said), "{args:?} said {text}");
    }
    std::fs::remove_dir_all(&scratch).unwrap();
}

/// a console key outside the alphabet and a cell this binary does not carry are argument errors, so the dry run answers them without a board.
#[test]
fn an_argument_the_binary_does_not_accept_is_refused_by_the_dry_run() {
    let (ok, text) = dry_run(&["console", "i7u"]);
    assert!(!ok);
    assert!(text.contains("u is not a console key"), "{text}");

    let (ok, text) = dry_run(&[
        "characterise",
        "--object",
        "arena",
        "--requester",
        "gpdma1",
        "--endpoint",
        "data",
        "--cell",
        "df-nothing",
    ]);
    assert!(!ok);
    assert!(text.contains("no cell named df-nothing"), "{text}");

    // the line the shipped characterisation still quotes, which is what the style check catches.
    let (ok, text) = dry_run(&["characterise", "--requester", "emw3080"]);
    assert!(!ok);
    assert!(text.contains("usage: laxity characterise"), "{text}");

    let (ok, text) = dry_run(&["summary"]);
    assert!(!ok);
    assert!(text.contains("usage: laxity summary PATH"), "{text}");

    for (args, said) in [
        (
            vec!["audit", "--format", "yaml"],
            "--format takes text or toml",
        ),
        (
            vec!["audit", "--place", "arena"],
            "--place takes OBJECT=REGION",
        ),
        (vec!["audit", "--against"], "--against takes a path"),
        (
            vec!["audit", "--workload", "--explain"],
            "--workload takes the name",
        ),
        (vec!["audit", "--explain", "--format", "toml"], "--explain"),
        (
            vec!["audit", "--check-deadline=yes"],
            "unknown flag --check-deadline=yes",
        ),
        (
            vec!["audit", "--check-deadline", "one.elf"],
            "usage: laxity audit",
        ),
        (vec!["paper", "--out"], "--out takes a directory"),
        (vec!["paper", "generated"], "usage: laxity paper"),
    ] {
        let (ok, text) = dry_run(&args);
        assert!(!ok, "{args:?} was accepted: {text}");
        assert!(text.contains(said), "{args:?} said {text}");
    }

    let (ok, text) = dry_run(&["nonsense"]);
    assert!(!ok);
    assert!(text.contains("unknown subcommand nonsense"), "{text}");
}

/// a target this binary carries no cell for is not an argument error, because the audit prints that command as the next step and running it says no measurement is implemented.
#[test]
fn a_target_with_no_cell_is_accepted_because_the_audit_prints_it() {
    let (ok, text) = dry_run(&[
        "characterise",
        "--object",
        "stack",
        "--requester",
        "emw3080",
        "--endpoint",
        "spi dma",
    ]);
    assert!(ok, "{text}");
    assert!(text.contains("0 cells for that target"), "{text}");
}

/// nothing the dry run does leaves anything behind, which is what lets the style check run it over every quoted command.
#[test]
fn the_dry_run_writes_nothing() {
    let scratch = std::env::temp_dir().join(format!("laxity-dry-run-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let out = Command::new(binary())
        .args([
            "--dry-run",
            "characterise",
            "--object",
            "arena",
            "--requester",
            "gpdma1",
            "--endpoint",
            "data",
        ])
        .current_dir(&scratch)
        .output()
        .expect("the laxity binary runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let left: Vec<_> = std::fs::read_dir(&scratch).unwrap().collect();
    assert!(
        left.is_empty(),
        "the dry run left {} entries behind",
        left.len()
    );
    std::fs::remove_dir(&scratch).unwrap();
}
