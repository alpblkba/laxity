//! the command line of the viewer: what it accepts, how it is parsed and the entry points the laxity binary calls.

use super::*;

#[derive(Clone, Debug)]
pub(crate) enum SourceSpec {
    Udp(u16),
    Serial(Option<PathBuf>),
    File(PathBuf),
}

#[derive(Debug)]
pub(crate) struct Options {
    pub(crate) source: SourceSpec,
    pub(crate) record: Option<PathBuf>,
    pub(crate) profile: Option<PathBuf>,
    pub(crate) headless: bool,
    pub(crate) duration: Option<Duration>,
    /// the audit screen's three inputs. it appears when the ELF and the characterisation are both given, since neither the telemetry stream nor the device profile carries what a placement costs.
    pub(crate) elf: Option<PathBuf>,
    pub(crate) characterisation: Option<PathBuf>,
    pub(crate) app_config: Option<PathBuf>,
}

pub(crate) enum Args {
    Run(Options),
    Help,
}

/// the viewer's whole command line, given its arguments rather than reading them, so that the laxity binary can hand it a subcommand's arguments and this crate's own binary can hand it the process arguments.
/// whether this viewer would accept these arguments, without opening a port, a file or a screen.
///
/// it is the same parse_args the viewer runs, so a command quoted in the documentation is checked against what would run it.
pub fn check_cli(args: Vec<String>) -> Result<String, String> {
    match parse_args(args)? {
        Args::Help => Ok("help".to_string()),
        Args::Run(options) => Ok(match options.source {
            SourceSpec::Udp(port) => format!("reads UDP port {port}"),
            SourceSpec::Serial(None) => "reads the board's serial port".to_string(),
            SourceSpec::Serial(Some(path)) => format!("reads the serial port {}", path.display()),
            SourceSpec::File(path) => format!("reads the capture {}", path.display()),
        }),
    }
}

pub fn run_cli(args: Vec<String>) -> ExitCode {
    match parse_args(args) {
        Ok(Args::Help) => {
            print_help();
            ExitCode::SUCCESS
        }
        Ok(Args::Run(options)) => match run(options) {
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

    let source =
        source.ok_or_else(|| "choose one source: --udp, --serial or --file".to_string())?;
    if record.is_none() && !matches!(source, SourceSpec::File(_)) {
        record = Some(next_record_path());
    }
    if let (SourceSpec::File(input), Some(output)) = (&source, &record) {
        if same_path(input, output) {
            return Err("--record must not name the replay input".to_string());
        }
    }
    if duration.is_some() && matches!(source, SourceSpec::File(_)) {
        return Err("--duration is only valid for UDP or serial sources".to_string());
    }

    Ok(Args::Run(Options {
        source,
        record,
        profile,
        headless,
        duration,
        elf,
        characterisation,
        app_config,
    }))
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

the audit screen, reachable with m, needs three more inputs:
  --elf PATH              the binary whose objects are priced
  --characterisation PATH the measured coefficients
  --app PATH              the application config, for the window

sources:
  --udp PORT       listen on 0.0.0.0:PORT
  --serial [PATH]  read 921600 8N1; auto-detect one ST-LINK when omitted
  --file PATH      replay a byte-for-byte capture at demo pace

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
  q, esc, ctrl-c   quit"#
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
}
