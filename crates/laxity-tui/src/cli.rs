//! the command line of the viewer: what it accepts, how it is parsed and the entry points the laxity binary calls.

use super::*;

#[derive(Clone, Debug)]
pub(crate) enum SourceSpec {
    Udp(u16),
    Serial(Option<PathBuf>),
    File(PathBuf),
    /// a built-in stream, by name and bytes, replayed the way a file is.
    Demo(&'static str, &'static [u8]),
}

/// the frame size --screen draws at when --size is not given.
pub(crate) const SCREEN_SIZE: (u16, u16) = (120, 40);

/// what --screen prints: the home screen, its help, or one view of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Screen {
    Home,
    Help,
    View(View),
}

/// the screens --screen prints, by the name it takes.
const SCREENS: [(&str, Screen); 5] = [
    ("home", Screen::Home),
    ("help", Screen::Help),
    ("telemetry", Screen::View(View::Telemetry)),
    ("memory", Screen::View(View::Memory)),
    ("audit", Screen::View(View::Audit)),
];

/// the refusal when no source is given and the home screen cannot open, which is the one laxity tui always gave.
const NO_SOURCE: &str = "choose one source: --udp, --serial or --file";

/// the four source flags, printed by laxity tui --help and shown on the help screen, so the two cannot disagree.
pub(crate) const SOURCE_FLAGS: &str = "  --udp PORT       listen on 0.0.0.0:PORT
  --serial [PATH]  read 921600 8N1; auto-detect one ST-LINK when omitted
  --file PATH      replay a byte-for-byte capture at demo pace
  --demo NAME      replay a built-in demo: baseline, same-region-contention or cross-region-contention";

/// the home screen's keys, printed by laxity tui --help and shown on the help screen.
pub(crate) const HOME_KEYS: &str = "  up, down, enter  choose an entry
  n, l, a, h, q    choose New session, Load capture, Audit, Help or Quit directly
  esc              back one level, and from a session the home screen opened, back to it
  q, ctrl-c        quit from the home screen or from a session it opened";

#[derive(Clone, Debug)]
pub(crate) struct Options {
    /// none only for --screen, which draws a screen's empty state when nothing is read.
    pub(crate) source: Option<SourceSpec>,
    pub(crate) record: Option<PathBuf>,
    pub(crate) profile: Option<PathBuf>,
    pub(crate) headless: bool,
    pub(crate) duration: Option<Duration>,
    /// the audit screen's three inputs, which win over discovery when the ELF and the characterisation are both given. with neither, the screen audits what laxity audit finds from laxity.toml, since neither the telemetry stream nor the device profile carries what a placement costs.
    pub(crate) elf: Option<PathBuf>,
    pub(crate) characterisation: Option<PathBuf>,
    pub(crate) app_config: Option<PathBuf>,
    /// the screen to print as text instead of opening the terminal, and the frame size it is drawn at.
    pub(crate) screen: Option<Screen>,
    pub(crate) size: (u16, u16),
}

pub(crate) enum Args {
    Run(Options),
    /// no source and no --screen, which opens the home screen when a person is at a terminal.
    Home(Options),
    Help,
}

/// whether laxity tui with these arguments opens the home screen: no source flag, and a terminal on both standard input and standard output, since a script that pipes either one must get the refusal rather than wait on a screen.
pub fn opens_home(args: Vec<String>, stdin_terminal: bool, stdout_terminal: bool) -> bool {
    stdin_terminal && stdout_terminal && matches!(parse_args(args), Ok(Args::Home(_)))
}

/// the viewer's whole command line, given its arguments rather than reading them, so that the laxity binary can hand it a subcommand's arguments and this crate's own binary can hand it the process arguments.
/// whether this viewer would accept these arguments, without opening a port, a file or a screen.
///
/// it is the same parse_args the viewer runs, so a command quoted in the documentation is checked against what would run it.
pub fn check_cli(args: Vec<String>) -> Result<String, String> {
    match parse_args(args)? {
        Args::Help => Ok("help".to_string()),
        Args::Home(_) => {
            Ok("opens the home screen on a terminal and refuses elsewhere".to_string())
        }
        Args::Run(options) => Ok(match options.source {
            Some(SourceSpec::Udp(port)) => format!("reads UDP port {port}"),
            Some(SourceSpec::Serial(None)) => "reads the board's serial port".to_string(),
            Some(SourceSpec::Serial(Some(path))) => {
                format!("reads the serial port {}", path.display())
            }
            Some(SourceSpec::File(path)) => format!("reads the capture {}", path.display()),
            Some(SourceSpec::Demo(name, _)) => format!("replays the built-in demo {name}"),
            None => "reads no source".to_string(),
        }),
    }
}

pub fn run_cli(args: Vec<String>) -> ExitCode {
    let home = opens_home(
        args.clone(),
        io::stdin().is_terminal(),
        io::stdout().is_terminal(),
    );
    let parsed = match parse_args(args) {
        Ok(Args::Home(_)) if !home => Err(NO_SOURCE.to_string()),
        parsed => parsed,
    };
    match parsed {
        Ok(Args::Help) => {
            print_help();
            ExitCode::SUCCESS
        }
        Ok(Args::Run(options) | Args::Home(options)) => match run(options) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("laxity-tui: {error}");
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("laxity-tui: {error}\n");
            print_help();
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn parse_args(argv: Vec<String>) -> Result<Args, String> {
    let mut args = argv.into_iter().peekable();
    let mut source = None;
    let mut record = None;
    let mut profile = None;
    let mut headless = false;
    let mut duration = None;
    let mut elf = None;
    let mut characterisation = None;
    let mut app_config = None;
    let mut screen = None;
    let mut size = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Args::Help),
            "--headless" => headless = true,
            "--udp" => {
                let value = required_value(&mut args, "--udp")?;
                let port = value
                    .parse::<u16>()
                    .map_err(|_| format!("invalid UDP port: {value}"))?;
                set_source(&mut source, SourceSpec::Udp(port))?;
            }
            "--serial" => {
                let path = if args.peek().is_some_and(|value| !value.starts_with('-')) {
                    args.next().map(PathBuf::from)
                } else {
                    None
                };
                set_source(&mut source, SourceSpec::Serial(path))?;
            }
            "--file" => {
                let path = PathBuf::from(required_value(&mut args, "--file")?);
                set_source(&mut source, SourceSpec::File(path))?;
            }
            "--demo" => {
                let name = required_value(&mut args, "--demo")?;
                let (name, bytes) = DEMOS
                    .into_iter()
                    .find(|(known, _)| *known == name)
                    .ok_or_else(|| {
                        let known: Vec<&str> = DEMOS.iter().map(|(known, _)| *known).collect();
                        format!("unknown demo {name}: choose {}", known.join(", "))
                    })?;
                set_source(&mut source, SourceSpec::Demo(name, bytes))?;
            }
            "--screen" => {
                let name = required_value(&mut args, "--screen")?;
                let (_, which) = SCREENS
                    .into_iter()
                    .find(|(known, _)| *known == name)
                    .ok_or_else(|| {
                        let known: Vec<&str> = SCREENS.iter().map(|(known, _)| *known).collect();
                        format!("unknown screen {name}: choose {}", known.join(", "))
                    })?;
                screen = Some(which);
            }
            "--size" => {
                let value = required_value(&mut args, "--size")?;
                let parsed = value
                    .split_once('x')
                    .and_then(|(cols, rows)| {
                        Some((cols.parse::<u16>().ok()?, rows.parse::<u16>().ok()?))
                    })
                    .filter(|(cols, rows)| *cols > 0 && *rows > 0)
                    .ok_or_else(|| {
                        format!(
                            "invalid size {value}: write COLSxROWS, such as {}x{}",
                            SCREEN_SIZE.0, SCREEN_SIZE.1
                        )
                    })?;
                size = Some(parsed);
            }
            "--record" => record = Some(PathBuf::from(required_value(&mut args, "--record")?)),
            "--profile" => profile = Some(PathBuf::from(required_value(&mut args, "--profile")?)),
            "--elf" => elf = Some(PathBuf::from(required_value(&mut args, "--elf")?)),
            "--characterisation" => {
                characterisation = Some(PathBuf::from(required_value(
                    &mut args,
                    "--characterisation",
                )?))
            }
            "--app" => app_config = Some(PathBuf::from(required_value(&mut args, "--app")?)),
            "--duration" => {
                let value = required_value(&mut args, "--duration")?;
                duration = Some(parse_duration(&value)?);
            }
            _ => return Err(format!("unknown flag: {arg}")),
        }
    }

    let home = source.is_none() && screen.is_none();
    // the home screen has no use for a duration or a headless run, so with no source these refuse as they always did.
    if home && (headless || duration.is_some()) {
        return Err(NO_SOURCE.to_string());
    }
    let live = matches!(source, Some(SourceSpec::Udp(_) | SourceSpec::Serial(_)));
    if screen.is_some() && live {
        return Err("--screen reads its source to the end, so it takes --file, --demo or no source, not a live one".to_string());
    }
    if screen.is_some() && headless {
        return Err(
            "--screen and --headless both print instead of drawing, so choose one".to_string(),
        );
    }
    if screen.is_none() && size.is_some() {
        return Err("--size only applies to --screen".to_string());
    }
    if record.is_none() && live {
        record = Some(next_record_path());
    }
    if let (Some(SourceSpec::File(input)), Some(output)) = (&source, &record) {
        if same_path(input, output) {
            return Err("--record must not name the replay input".to_string());
        }
    }
    if duration.is_some() && !live {
        return Err("--duration is only valid for UDP or serial sources".to_string());
    }

    let options = Options {
        source,
        record,
        profile,
        headless,
        duration,
        elf,
        characterisation,
        app_config,
        screen,
        size: size.unwrap_or(SCREEN_SIZE),
    };
    Ok(if home {
        Args::Home(options)
    } else {
        Args::Run(options)
    })
}

pub(crate) fn required_value<I>(
    args: &mut std::iter::Peekable<I>,
    flag: &str,
) -> Result<String, String>
where
    I: Iterator<Item = String>,
{
    args.next()
        .ok_or_else(|| format!("{flag} requires a value"))
}

pub(crate) fn parse_duration(value: &str) -> Result<Duration, String> {
    value
        .parse::<u64>()
        .ok()
        .filter(|seconds| *seconds > 0)
        .map(Duration::from_secs)
        .ok_or_else(|| format!("invalid duration in seconds: {value}"))
}

pub(crate) fn set_source(target: &mut Option<SourceSpec>, value: SourceSpec) -> Result<(), String> {
    if target.is_some() {
        return Err("choose exactly one source".to_string());
    }
    *target = Some(value);
    Ok(())
}

pub(crate) fn print_help() {
    println!(
        r#"laxity-tui

hardware-independent logical memory and exact-cell Laxity telemetry

usage:
  laxity-tui --udp PORT [--record PATH] [--duration SECONDS] [--profile PATH]
  laxity-tui --serial [PATH] [--record PATH] [--duration SECONDS] [--profile PATH]
  laxity-tui --file PATH [--headless] [--record PATH] [--profile PATH]
  laxity-tui --demo NAME [--headless] [--record PATH] [--profile PATH]
  laxity-tui [--file PATH | --demo NAME] --screen NAME [--size COLSxROWS]

the audit screen, reachable with m, needs three more inputs:
  --elf PATH              the binary whose objects are priced
  --characterisation PATH the measured coefficients
  --app PATH              the application config, for the window

sources:
{SOURCE_FLAGS}

text:
  --screen NAME    print one frame of home, help, telemetry, memory or audit as text after reading the source to its end
  --size COLSxROWS the frame size for --screen; default is 120x40

device model:
  --profile PATH   load a capability and logical-memory profile; default is STM32U585

live control:
  --duration SEC   stop a UDP or serial session cleanly after SEC; default is no limit
  --headless       print counters; live sources also require --duration

recording:
  live sources write recordings/telemetry.bin in the launch directory and rotate if it exists
  file replay does not record unless --record is provided

interpretation:
  p50 retains the newest 4,096 samples per exact cell
  off p50 is this placement with aggressor_idx zero
  LX v2 contention cells match the exact requester target and aggressor index
  cross region means distinct logical targets; the physical path may be shared
  observed best is measured, not a planner decision
  exec_cyc can contain both preemption and memory contention

serial ownership:
  run either this TUI or capture.sh on one serial port, never both

keys:
  m                switch telemetry and memory views
  tab              change memory metric
  up, down         select a logical memory region
  q, esc, ctrl-c   quit

home screen, opened by laxity tui with no source on a terminal:
{HOME_KEYS}"#
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_requires_positive_whole_seconds() {
        assert_eq!(parse_duration("10").unwrap(), Duration::from_secs(10));
        assert!(parse_duration("0").is_err());
        assert!(parse_duration("1.5").is_err());
    }

    #[test]
    fn a_live_source_or_headless_is_refused_with_screen() {
        for argv in [
            vec!["--udp", "5005", "--screen", "telemetry"],
            vec!["--serial", "--screen", "memory"],
            vec![
                "--file",
                "capture.bin",
                "--headless",
                "--screen",
                "telemetry",
            ],
        ] {
            let parsed = parse_args(argv.iter().map(|arg| arg.to_string()).collect());
            assert!(parsed.is_err(), "{argv:?} was accepted");
        }
    }

    #[test]
    fn an_unknown_screen_name_is_refused_with_the_names_it_takes() {
        let Err(error) = parse_args(vec!["--screen".to_string(), "dashboard".to_string()]) else {
            panic!("--screen dashboard was accepted");
        };
        assert_eq!(
            error,
            "unknown screen dashboard: choose home, help, telemetry, memory, audit"
        );
    }

    #[test]
    fn the_home_screen_opens_only_with_no_source_and_a_terminal_on_both_ends() {
        let args = |argv: &[&str]| argv.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        assert!(opens_home(args(&[]), true, true));
        assert!(opens_home(args(&["--profile", "board.toml"]), true, true));
        for (stdin, stdout) in [(true, false), (false, true), (false, false)] {
            assert!(!opens_home(args(&[]), stdin, stdout), "{stdin} {stdout}");
        }
        for argv in [
            &["--demo", "baseline"][..],
            &["--udp", "5005"],
            &["--screen", "home"],
            &["--headless"],
            &["--duration", "5"],
        ] {
            assert!(!opens_home(args(argv), true, true), "{argv:?}");
        }
    }
}
