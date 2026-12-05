//! the laxity host command.
//!
//! audit and tui are this binary's own, and they call crates/laxity-audit and crates/laxity-tui rather than carrying a second copy of either. every other subcommand still lives in the Python script and is handed to it untouched, which is a state to leave rather than a design to keep, so --help says which is which.

mod characterise;
mod console;
mod summary;

use laxity_audit::render::{prepare, text, verdict};
use laxity_audit::report::{self as toml_form, Paths};
use laxity_audit::Objects;
use laxity_core::application::{self, ApplicationDocument};
use laxity_core::characterisation::Characterisation;
use laxity_core::profile::Profile;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::{env, fs};

/// the subcommands the Python script still owns. each one leaves this list when it is ported, and the list is empty when the script goes.
const DELEGATED: [&str; 9] = [
    "doctor", "boards", "build", "flash", "capture", "analyse", "run", "sim", "wifi",
];

/// the environment variable that names the script, which is the last of the three places it is looked for.
const SCRIPT_ENV: &str = "LAXITY_PYTHON";

/// what tui answers in a build made without its default feature, which leaves the viewer and its terminal crates out.
#[cfg(not(feature = "tui"))]
const NO_VIEWER: &str =
    "this laxity was built without the viewer; reinstall it with the default features";

#[cfg(feature = "tui")]
const TUI_HELP: &str = "tui [options]  the telemetry viewer, laxity tui --help for its options";
#[cfg(not(feature = "tui"))]
const TUI_HELP: &str = "tui            the telemetry viewer, left out of this build";

fn main() -> ExitCode {
    let mut args: Vec<String> = env::args().skip(1).collect();
    // a global flag rather than a per subcommand one, so that a quoted command is checked by prefixing it rather than by editing it.
    let dry_run = args.first().is_some_and(|first| first == "--dry-run");
    if dry_run {
        args.remove(0);
    }
    let (command, rest) = match args.split_first() {
        None => {
            print_help();
            return ExitCode::from(2);
        }
        Some((first, _)) if first == "-h" || first == "--help" || first == "help" => {
            print_help();
            return ExitCode::SUCCESS;
        }
        Some((first, rest)) => (first.as_str(), rest.to_vec()),
    };

    if dry_run {
        return match check(command, &rest) {
            Ok(note) => {
                println!("laxity {command}: arguments accepted, {note}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("laxity {command}: {error}");
                ExitCode::FAILURE
            }
        };
    }

    match command {
        "audit" => match run_audit(&rest) {
            Ok(audited) => {
                print!("{}", audited.stdout);
                if let Some(line) = audited.stderr {
                    eprintln!("{line}");
                }
                ExitCode::from(audited.code)
            }
            Err(error) => {
                eprintln!("laxity audit: {error}");
                ExitCode::FAILURE
            }
        },
        "paper" => match run_paper(&rest) {
            Ok(code) => code,
            Err(error) => {
                eprintln!("laxity paper: {error}");
                ExitCode::FAILURE
            }
        },
        "console" => match console::run(&rest) {
            Ok(armed) => {
                print!("{}", armed.report);
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("laxity console: {error}");
                ExitCode::FAILURE
            }
        },
        "summary" => match summary::run(&rest) {
            Ok((text, refusal)) => {
                print!("{text}");
                match refusal {
                    None => ExitCode::SUCCESS,
                    Some(message) => {
                        eprintln!("{message}");
                        ExitCode::FAILURE
                    }
                }
            }
            Err(error) => {
                eprintln!("laxity summary: {error}");
                ExitCode::FAILURE
            }
        },
        "characterise" => match characterise::run(&rest) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("laxity characterise: {error}");
                ExitCode::FAILURE
            }
        },
        #[cfg(feature = "tui")]
        "tui" => laxity_tui::run_cli(rest),
        #[cfg(not(feature = "tui"))]
        "tui" => {
            eprintln!("laxity tui: {NO_VIEWER}");
            ExitCode::FAILURE
        }
        other if DELEGATED.contains(&other) => delegate(&args),
        other => {
            eprintln!("laxity: unknown subcommand {other}\n");
            print_help();
            ExitCode::from(2)
        }
    }
}

/// whether the binary accepts these arguments, reaching neither the board nor the filesystem.
///
/// every subcommand answers through the code that parses its own arguments, because a second copy of what each one accepts is the thing this check exists to catch. the prose in this tree quotes commands, and a quoted command that the binary refuses is the apparatus advertising a fix that does not run.
fn check(command: &str, rest: &[String]) -> Result<String, String> {
    match command {
        // the audit's arguments are flags and paths, and the dry run does not open the paths, so what it can answer for is the flags and how many paths were given.
        "audit" => match audit_flags(rest)?.1.len() {
            0 => Ok("none, so laxity.toml is found by walking up".to_string()),
            1 | 2 => Err(AUDIT_USAGE.to_string()),
            n => Ok(format!("{n} paths, unopened")),
        },
        "paper" => paper_flags(rest)
            .map(|_| "the captures and the output directory are unopened".to_string()),
        "console" => console::check(rest),
        "characterise" => characterise::check(rest),
        "summary" => summary::check(rest),
        #[cfg(feature = "tui")]
        "tui" => laxity_tui::check_cli(rest.to_vec()),
        #[cfg(not(feature = "tui"))]
        "tui" => Err(NO_VIEWER.to_string()),
        // a delegated subcommand's flags belong to the Python script and cannot be parsed from here, so the name is checked and the flags are reported as unchecked rather than passed in silence.
        other if DELEGATED.contains(&other) => {
            Ok("delegated to the Python script, so its flags are not checked here".to_string())
        }
        other => Err(format!("unknown subcommand {other}")),
    }
}

const AUDIT_USAGE: &str = "usage: laxity audit [--format text|toml] [--place OBJECT=REGION]... [--against PATH] [--explain] [--check-deadline] [<elf> <profile> <characterisation> [laxity.toml] [image-sha256]]";

/// the audit's flags, taken out of its arguments before the paths are counted.
#[derive(Default)]
struct AuditFlags {
    toml: bool,
    place: Vec<(String, String)>,
    against: Option<PathBuf>,
    explain: bool,
    check_deadline: bool,
}

/// the flags and the paths, in one pass that the dry run and the run share.
///
/// a repeated --place object, an unknown object and an unknown region are refused where the declaration is read, since only the declaration says which objects and regions exist.
fn audit_flags(args: &[String]) -> Result<(AuditFlags, Vec<String>), String> {
    let mut flags = AuditFlags::default();
    let mut paths = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--format" => match args.next().map(String::as_str) {
                Some("text") => flags.toml = false,
                Some("toml") => flags.toml = true,
                other => {
                    return Err(format!(
                        "--format takes text or toml, not {}",
                        other.unwrap_or("nothing")
                    ))
                }
            },
            "--place" => {
                let pair = args.next().map(String::as_str).unwrap_or_default();
                let Some((object, region)) = pair
                    .split_once('=')
                    .filter(|(object, region)| !object.is_empty() && !region.is_empty())
                else {
                    return Err(format!("--place takes OBJECT=REGION, not {pair:?}"));
                };
                flags.place.push((object.to_string(), region.to_string()));
            }
            "--against" => match args.next() {
                Some(path) => flags.against = Some(PathBuf::from(path)),
                None => {
                    return Err("--against takes a path to an ELF or an object table".to_string())
                }
            },
            "--explain" => flags.explain = true,
            "--check-deadline" => flags.check_deadline = true,
            flag if flag.starts_with("--") => {
                return Err(format!("unknown flag {flag}, {AUDIT_USAGE}"))
            }
            _ => paths.push(arg.clone()),
        }
    }
    if flags.explain && flags.toml {
        return Err("--explain writes arithmetic into the text form, so it does not combine with --format toml".to_string());
    }
    Ok((flags, paths))
}

/// what an audit reads, from the command line or from the laxity.toml found by walking up.
struct AuditInputs {
    source: PathBuf,
    table: bool,
    profile: PathBuf,
    characterisation: PathBuf,
    config: Option<String>,
    audited: Option<String>,
}

/// what one audit prints, where its verdict goes and the code it exits with.
struct Audited {
    stdout: String,
    stderr: Option<String>,
    code: u8,
}

fn run_audit(args: &[String]) -> Result<Audited, String> {
    let (flags, paths) = audit_flags(args)?;
    let inputs = match paths.len() {
        0 => discovered_audit()?,
        1 | 2 => return Err(AUDIT_USAGE.to_string()),
        _ => explicit_audit(&paths),
    };
    let profile = Profile::from_toml(&read(path_str(&inputs.profile))?)?;
    let characterisation = Characterisation::from_toml(&read(path_str(&inputs.characterisation))?)?;
    let source = match inputs.table {
        true => Objects::Table(&inputs.source),
        false => Objects::Elf(&inputs.source),
    };
    let against = flags.against.as_deref().map(Objects::sniff).transpose()?;
    let prepared = prepare(
        source,
        &profile,
        &characterisation,
        inputs.config.as_deref(),
        inputs.audited.as_deref(),
        &flags.place,
        against,
    )?;
    let mut audited = Audited {
        stdout: match flags.toml {
            true => toml_form::render(
                &prepared,
                &Paths {
                    profile: &inputs.profile,
                    characterisation: &inputs.characterisation,
                },
            )?,
            false => text(&prepared, flags.explain),
        },
        stderr: None,
        code: 0,
    };
    if flags.check_deadline {
        let (line, code) = verdict(&prepared)?;
        audited.code = code;
        // the TOML form is a document a parser reads, so the verdict goes beside it rather than into it.
        match flags.toml {
            true => audited.stderr = Some(line),
            false => audited.stdout.push_str(&format!("{line}\n")),
        }
    }
    Ok(audited)
}

const PAPER_USAGE: &str = "usage: laxity paper [--captures DIR] [--out DIR]";

/// the captures directory and the output directory laxity paper was given, each None when the default under the root applies.
fn paper_flags(args: &[String]) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    let (mut captures, mut out) = (None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let slot = match arg.as_str() {
            "--captures" => &mut captures,
            "--out" => &mut out,
            _ => return Err(format!("unknown argument {arg}, {PAPER_USAGE}")),
        };
        match args.next() {
            Some(dir) => *slot = Some(PathBuf::from(dir)),
            None => return Err(format!("{arg} takes a directory, {PAPER_USAGE}")),
        }
    }
    Ok((captures, out))
}

/// write the audit's TOML form into the output directory and hand it, with the captures, to tools/paper.py, whose exit code this returns.
fn run_paper(args: &[String]) -> Result<ExitCode, String> {
    let (captures, out) = paper_flags(args)?;
    let here = env::current_dir()
        .map_err(|error| format!("cannot read the current directory: {error}"))?;
    let config = application::discover(&here)?;
    let root = config.parent().unwrap_or(&here).to_path_buf();
    let document = ApplicationDocument::load(path_str(&config))?;
    // the table and never the ELF, so the paper's numbers do not depend on whether a firmware build sits in the tree, and the audited image is the one the table records.
    let table = document
        .object_table_path(&config)
        .filter(|path| path.is_file())
        .ok_or_else(|| {
            format!(
                "{} declares no object_table that is a file, and the paper is audited from the table alone",
                config.display()
            )
        })?;
    let profile_path = document.profile_path(&config)?;
    let characterisation_path = document.characterisation_path(&config)?;
    let profile = Profile::from_toml(&read(path_str(&profile_path))?)?;
    let characterisation = Characterisation::from_toml(&read(path_str(&characterisation_path))?)?;
    let prepared = prepare(
        Objects::Table(&table),
        &profile,
        &characterisation,
        Some(path_str(&config)),
        None,
        &[],
        None,
    )?;
    let audit = toml_form::render(
        &prepared,
        &Paths {
            profile: &profile_path,
            characterisation: &characterisation_path,
        },
    )?;
    let out = out.unwrap_or_else(|| root.join("paper/generated"));
    let captures = captures.unwrap_or_else(|| root.join("results/raw"));
    let audit_path = out.join("audit.toml");
    fs::create_dir_all(&out)
        .and_then(|()| {
            fs::write(
                &audit_path,
                format!("# written by laxity paper in the TOML form of laxity audit; edit the audit or its inputs, not this file, since every run rewrites it\n{audit}"),
            )
        })
        .map_err(|error| format!("could not write {}: {error}", audit_path.display()))?;
    let status = Command::new("python3")
        .arg(root.join("tools/paper.py"))
        .arg("--root")
        .arg(&root)
        .arg("--audit")
        .arg(&audit_path)
        .arg("--captures")
        .arg(&captures)
        .arg("--out")
        .arg(&out)
        .status()
        .map_err(|error| format!("could not run python3: {error}"))?;
    // a script killed by a signal has no code, and that is a failure rather than a success.
    Ok(status
        .code()
        .map_or(ExitCode::FAILURE, |code| ExitCode::from(code as u8)))
}

/// the audit with every path named.
fn explicit_audit(paths: &[String]) -> AuditInputs {
    // a fourth argument ending in .toml is the application config that declares the window and the deadline, and anything else in that position is the audited image's hash.
    let config = paths
        .get(3)
        .filter(|value| value.ends_with(".toml"))
        .cloned();
    let audited = paths.get(if config.is_some() { 4 } else { 3 }).cloned();
    AuditInputs {
        source: PathBuf::from(&paths[0]),
        table: false,
        profile: PathBuf::from(&paths[1]),
        characterisation: PathBuf::from(&paths[2]),
        config,
        audited,
    }
}

/// the audit with nothing on the command line, which is what pointing the tool at a project means.
///
/// the four paths the explicit form takes are all derivable: the configuration says the platform and the ELF, and the profile and its characterisation follow by convention from the platform. what the caller supplies is the directory they are standing in, and the configuration that governs it is found by walking up the way cargo and git find theirs.
fn discovered_audit() -> Result<AuditInputs, String> {
    let here = env::current_dir()
        .map_err(|error| format!("cannot read the current directory: {error}"))?;
    let config = application::discover(&here)?;
    let document = ApplicationDocument::load(config.to_str().unwrap_or_default())?;

    // the binary is preferred when both are declared and present, since what a machine links is the ground truth for that machine, and the table is what a clone that cannot build the firmware audits from instead. which one was taken is on stderr below, because a silent choice between two sources is the thing that wastes an afternoon.
    let elf = document.elf_path(&config).filter(|path| path.is_file());
    let table = document
        .object_table_path(&config)
        .filter(|path| path.is_file());
    let source = match (&elf, &table) {
        (Some(path), _) => Objects::Elf(path),
        (None, Some(path)) => Objects::Table(path),
        (None, None) => return Err(no_source(&config, &document)),
    };
    let profile_path = document.profile_path(&config)?;
    let characterisation_path = document.characterisation_path(&config)?;
    // what it found goes to stderr, not into the report. a tool that resolves four paths on its own and names none of them is a tool nobody can check, and a report that differs by how it was invoked is a report nobody can diff.
    eprintln!("laxity audit: found {}", config.display());
    eprintln!(
        "             objects from the {} {}",
        source.label(),
        source.path().display()
    );
    // the source that was declared and not taken is named too, so that a stale table beside a fresh binary cannot look like the only thing the audit could have read.
    if let Some(unused) = match source {
        Objects::Elf(_) => document.object_table_path(&config),
        Objects::Table(_) => document.elf_path(&config),
    } {
        eprintln!(
            "             {} is declared too and was not read{}",
            unused.display(),
            if unused.is_file() {
                ""
            } else {
                ", and is not a file"
            }
        );
    }
    eprintln!("             profile {}", profile_path.display());
    eprintln!(
        "             characterisation {}",
        characterisation_path.display()
    );
    Ok(AuditInputs {
        source: source.path().to_path_buf(),
        table: matches!(source, Objects::Table(_)),
        profile: profile_path,
        characterisation: characterisation_path,
        config: Some(path_str(&config).to_string()),
        audited: None,
    })
}

/// why there is nothing to audit, naming every path the configuration declared so that a typo in one of them is visible rather than reported as an absence.
fn no_source(config: &std::path::Path, document: &ApplicationDocument) -> String {
    let declared: Vec<String> = [
        ("elf", &document.elf),
        ("object_table", &document.object_table),
    ]
    .into_iter()
    .filter_map(|(key, value)| {
        let value = value.as_deref()?;
        let path = if key == "elf" {
            document.elf_path(config)
        } else {
            document.object_table_path(config)
        }?;
        Some(format!(
            "declares {key} = {value:?}, which is {} from there and is not a file",
            path.display()
        ))
    })
    .collect();
    if declared.is_empty() {
        return format!(
            "{} declares neither elf nor object_table, so there is nothing to audit",
            config.display()
        );
    }
    format!("{} {}", config.display(), declared.join(", and "))
}

fn path_str(path: &std::path::Path) -> &str {
    path.to_str().unwrap_or_default()
}

/// hand the whole command line to the Python script.
///
/// this call goes away one subcommand at a time, as each is ported to a crate and moves out of DELEGATED, and the whole function goes when that list is empty. until then the child keeps this process: exec replaces it, so the script's stdout, stderr and exit code are its own and nothing here can swallow a board error by reformatting it.
fn delegate(args: &[String]) -> ExitCode {
    let script = match find_script() {
        Ok(path) => path,
        Err(places) => {
            eprintln!("laxity: cannot find the laxity Python script. looked at:");
            for place in places {
                eprintln!("  {place}");
            }
            return ExitCode::FAILURE;
        }
    };
    let error = Command::new("python3").arg(&script).args(args).exec();
    eprintln!("laxity: could not run {}: {error}", script.display());
    ExitCode::FAILURE
}

/// the three places the script is looked for, in order, and what to say when it is in none of them.
fn script_places() -> Vec<PathBuf> {
    let mut places = Vec::new();
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            places.push(dir.join("tools/laxity"));
        }
    }
    places.push(PathBuf::from("tools/laxity"));
    if let Ok(value) = env::var(SCRIPT_ENV) {
        if !value.is_empty() {
            places.push(PathBuf::from(value));
        }
    }
    places
}

fn find_script() -> Result<PathBuf, Vec<String>> {
    let places = script_places();
    for place in &places {
        if place.is_file() {
            return Ok(place.clone());
        }
    }
    let mut named: Vec<String> = places.iter().map(|p| p.display().to_string()).collect();
    if env::var(SCRIPT_ENV).map(|v| v.is_empty()).unwrap_or(true) {
        named.push(format!("${SCRIPT_ENV}, which is not set"));
    }
    Err(named)
}

fn read(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("could not read {path}: {error}"))
}

fn print_help() {
    print!(
        r#"laxity

the host command for placement audits, telemetry and the board

usage:
  laxity [--dry-run] <subcommand> [arguments]

--dry-run checks the arguments and exits without touching the board or a file.

native, this binary:
  audit          price the placement laxity.toml declares, finding it by
                 walking up from here, from the elf it declares or, in a tree
                 with no binary, from the objects table it declares
  audit <elf> <profile> <characterisation> [laxity.toml] [image-sha256]
                 the same, with every path named
  audit flags, beside either form:
    --format text|toml     the report as text, the default, or as a TOML
                           document for a script to read
    --place OBJECT=REGION  price a run-time object in one region, repeatable
    --against PATH         list how the declared objects differ in a second
                           ELF or object table
    --explain              print the arithmetic under every priced row
    --check-deadline       end on a verdict against the deadline and exit 0
                           within it, 3 over it, and 4 when an overlap with
                           no number leaves no upper bound
  paper [--captures DIR] [--out DIR]
                 write the paper's numbers, tables, figures and paragraphs
                 from the captures, results/raw by default, into
                 paper/generated by default, through tools/paper.py
  {TUI_HELP}
  summary PATH   print what a capture holds, as tools/telemetry_parse.py does,
                 from a telemetry file or a capture directory, without the
                 viewer
  characterise --object OBJECT --requester NAME --endpoint ENDPOINT
                 measure one coefficient cell on the board and print it with
                 the TOML to paste, writing nothing into the characterisation
  console <keys> [--allow-reset]
                 send console keys to the board and report what it says it
                 became, for example laxity console i7c

handed to the Python script, until each one is ported:
  doctor         report the toolchain, the Cube packages and the board
  boards         list the attached ST-LINK boards
  build          build the firmware
  flash          flash the firmware
  capture        record a telemetry run into results/raw
  analyse        turn a capture into RESULTS.md
  run            build, flash, capture and analyse in one pass
  sim            the boardless simulator
  wifi           the radio credentials helper

the script is looked for next to this binary at tools/laxity, then at
tools/laxity under the current directory, then at ${SCRIPT_ENV}.
"#
    );
}
