//! what laxity and laxity tui do when neither standard stream is a terminal, which is how a script runs them and how this harness does.

use std::process::{Command, Output};

fn laxity(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_laxity"))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("the laxity binary runs")
}

/// bare laxity prints the text --help prints and exits 2, so a script that calls it bare never waits on a screen.
#[test]
fn bare_laxity_outside_a_terminal_prints_the_help_and_exits_2() {
    let bare = laxity(&[]);
    let help = laxity(&["--help"]);
    assert_eq!(bare.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&bare.stdout),
        String::from_utf8_lossy(&help.stdout)
    );
    assert!(bare.stderr.is_empty());
}

/// laxity tui with no source refuses as it always did, naming the sources on stderr and printing its help, and exits 1.
#[cfg(feature = "tui")]
#[test]
fn the_viewer_with_no_source_outside_a_terminal_refuses_and_exits_1() {
    let bare = laxity(&["tui"]);
    let help = laxity(&["tui", "--help"]);
    assert_eq!(bare.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&bare.stderr),
        "laxity-tui: choose one source: --udp, --serial or --file\n\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&bare.stdout),
        String::from_utf8_lossy(&help.stdout)
    );
}
