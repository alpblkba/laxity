//! laxity paper run on the configuration at the repository root, with an empty captures directory, so that every measured number becomes a gap and the test needs no capture on disk.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, process};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// every \lx name in a text, which is \lx followed by the letters TeX reads as one control sequence.
fn names(text: &str) -> BTreeSet<String> {
    text.match_indices("\\lx")
        .map(|(at, _)| {
            let letters: String = text[at + 1..]
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            letters
        })
        .collect()
}

#[test]
fn an_empty_captures_directory_writes_gaps_that_every_paragraph_can_name() {
    let scratch = env::temp_dir().join(format!("laxity-paper-{}", process::id()));
    let (captures, out) = (scratch.join("captures"), scratch.join("out"));
    fs::create_dir_all(&captures).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_laxity"))
        .arg("paper")
        .arg("--captures")
        .arg(&captures)
        .arg("--out")
        .arg(&out)
        .current_dir(ROOT)
        .output()
        .expect("the laxity binary runs");
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    let parsed = Command::new("python3")
        .arg("-c")
        .arg("import sys; sys.path.insert(0, 'tools'); import laxity_toml; laxity_toml.loads(open(sys.argv[1]).read())")
        .arg(out.join("audit.toml"))
        .current_dir(ROOT)
        .output()
        .expect("python3 runs");
    assert!(
        parsed.status.success(),
        "{}",
        String::from_utf8_lossy(&parsed.stderr)
    );

    let macros = fs::read_to_string(out.join("macros.tex")).unwrap();
    assert!(macros.contains("\\lxGap"), "{macros}");
    let defined: BTreeSet<String> = macros
        .lines()
        .filter_map(|line| line.strip_prefix("\\newcommand{\\"))
        .chain(
            macros
                .lines()
                .filter_map(|line| line.strip_prefix("\\providecommand{\\")),
        )
        .map(|rest| rest.split('}').next().unwrap_or_default().to_string())
        .collect();
    let mut paragraphs = Vec::new();
    files_under(&out.join("paragraphs"), &mut paragraphs);
    assert!(!paragraphs.is_empty());
    for path in &paragraphs {
        let used = names(&fs::read_to_string(path).unwrap());
        let missing: Vec<_> = used.difference(&defined).collect();
        assert!(missing.is_empty(), "{} uses {missing:?}", path.display());
    }

    let mut written = Vec::new();
    files_under(&out, &mut written);
    for path in &written {
        let text = fs::read_to_string(path).unwrap();
        for bad in ["--", "\u{2013}", "\u{2014}", "\u{2192}"] {
            assert!(!text.contains(bad), "{} contains {bad:?}", path.display());
        }
    }
    fs::remove_dir_all(&scratch).unwrap();
}
