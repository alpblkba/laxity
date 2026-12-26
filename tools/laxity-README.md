# laxity, the operator command

`laxity` is one command that finds the board, works out which profile describes it, audits placements and drives the scripts already in `tools/`. The binary built from `crates/laxity` owns `audit`, `console`, `characterise`, `summary`, `paper` and `tui`. Every other subcommand is handed to the Python script `tools/laxity` untouched, so the build, the flash, the capture and the analysis keep one definition each and the command cannot drift away from them.

The binary needs a Rust toolchain to build. The script needs Python 3 and the standard library only, with no virtual environment and nothing to install.

## Install

```sh
./tools/install.sh
```

That builds the binary with `cargo install --path crates/laxity` into `~/.local/bin`, or under `$LAXITY_BIN_DIR` when you set it, and replaces any binary already there. If that directory is not on your PATH it prints the line to add and leaves your shell rc file alone. The script is not installed: the binary looks for it next to itself, then at `tools/laxity` under the current directory, then at `$LAXITY_PYTHON`, because two installed copies would leave it guessing which one is current.

To build without the viewer and its terminal crates, run `cargo install --path crates/laxity --no-default-features`, and `laxity tui` then answers that this build left it out.

Then check the machine:

```sh
laxity doctor
```

## Subcommands

```
laxity audit                 price what laxity.toml declares, found by walking up from here
laxity audit <elf> <profile> <characterisation> [laxity.toml] [image-sha256]
laxity paper                 write the paper's numbers, tables, figures and paragraphs into paper/generated
laxity summary <capture>     what a capture holds, as tools/telemetry_parse.py prints it, without the viewer
laxity tui                   the live viewer, or --file to read a capture back
laxity characterise          measure one coefficient cell and print the TOML to paste
laxity console <keys>        send console keys to the board and report what it became
laxity doctor                toolchain check, then the boards attached
laxity boards                each board: serial number, serial port, matching profile
laxity build                 build the firmware
laxity flash                 flash the built firmware
laxity capture               record a telemetry run, --seconds and --out
laxity analyse [capture]     turn a capture into RESULTS.md, newest if you name none
laxity run                   build, flash, capture, analyse, in one go
laxity sim <scenario>        play a scenario from the simulator into the viewer
laxity wifi                  put the board on a network and report what actually worked
```

`--help` prints the same split, and `--dry-run` placed before a subcommand checks its arguments without touching the board or a file. Only `run`, `capture`, `flash`, `console`, `characterise`, `wifi` and `tui` on a serial port need a board. Everything else, including `sim`, `analyse` and `tui --file`, runs on the host alone.

## Audit

`laxity audit` reads the declared workloads, objects and requester endpoints from `laxity.toml`, resolves their addresses and sizes from the ELF symbol table, or from the committed object table when no binary has been built, and prices them against the platform topology and its measured characterisation. With no arguments it finds `laxity.toml` by walking up from the current directory. With arguments it takes the ELF, the profile and the characterisation, then optionally the config and the hash of the audited image. It audits the only `[workload.*]` table the file declares, and `--workload` names one when there are several. A workload has to declare its `window_cycles`, since a transaction rate cannot be turned into a count without it.

The command does not discover objects, since it reads only what `laxity.toml` declares. It does not apply a plan, and no command does that yet. It does not measure the target, which is what `laxity characterise` is for. It does not resolve placement below a region.

The characterisation sits apart from the topology, in `profiles/<platform>.characterisation.toml`. A measured coefficient is a point estimate for the firmware image of the campaign it names, and the audit names that image when it prices a different one. A declared or bounded coefficient says so, a borrowed coefficient must carry a range and is reported as order of magnitude only, and a missing coefficient or transaction rate stays `unknown`. Every object that shares a region with a requester gets a row, so a pair the characterisation has no entry for is listed as unmeasured with the command that would measure it. A coefficient that names a region prices only an overlap in that region.

`laxity audit --format toml` writes the same audit as a TOML document for a script to read. It keeps to the subset `tools/laxity_toml.py` parses, with no escapes and no negative numbers, and writes its paths relative to the directory that holds `laxity.toml`. `--explain` does not combine with it, since the arithmetic is text.

`laxity audit --place arena=sram3` prices a run-time object in one region and adds that row to the total, and you repeat the flag to place a second object. A region the object does not declare among its candidates is priced anyway and marked `*`. The audit refuses an object it does not place at run time, an object that declares no size, a region the profile does not declare and an object named twice.

`laxity audit --against profiles/stm32u585.objects.toml` compares the declared objects with a second ELF or object table and lists each object whose regions, address or size differ, or that only one side holds. The first four bytes of the file tell an ELF from a table.

`laxity audit --explain` prints the arithmetic under every priced row: each coefficient with its basis and source, times the transaction rate `laxity.toml` declares, times the window in seconds, summed to the cycles on the row. An overlap that carries no number is named after the sum.

`laxity audit --check-deadline` ends the report with a verdict against the workload's deadline. Each run-time object counts at its most expensive declared candidate unless `--place` puts it elsewhere, and the window plus the priced cost is compared with the deadline. A coefficient filed as a range counts at its high end, which no recorded capture exceeds. That holds under two limits. The ranges were measured at 3.2 to 51.2 million transactions per second, so a requester declared outside that span is priced past what any capture checked. The audit also charges nothing for a requester that shares no bank with the workload, while the four cells of `closing-2026-09-19` with nothing shared read 8 to 11 cycles of median delta. The command exits 0 when that fits, 3 when it exceeds the deadline and 4 when there is no upper bound, so a script can branch on the code. An overlap with no number leaves no upper bound. A workload with no object, a declared object the source does not carry, a requester left out for want of a region, a profile that may be for another part and coefficients measured on another workload do the same. A priced part that misses the deadline by itself is exit 3 whatever else is unknown. The quiet charge is not in this sum, since `window_cycles` does not record which placement it was measured in. An object declared `movable = false` pays no quiet charge anywhere in the report, because the charges were measured by moving the other objects around it. Under `--format toml` the verdict goes to stderr and stdout stays a TOML document. A workload that declares no deadline is refused with exit 1.

## The viewer

`laxity tui` reads one source: `--udp PORT`, `--serial [PATH]`, `--file PATH` or `--demo NAME`. With no source on a terminal it opens the home screen, and so does `laxity` with no arguments. The home screen lists New session, Load capture, Audit, Help and Quit. New session reads a board over serial or over UDP on port 50505 and records like any live source. Load capture lists the built-in demos first, then the recordings under `recordings/` and the campaign captures under `results/raw/`, each newest first by name, and replays the one you choose without recording it. Audit opens the placement audit of the `laxity.toml` found from the current directory. In a session the home screen opened, `Esc` goes back to the home screen. Outside a terminal, `laxity tui` with no source refuses with exit 1 and `laxity` with no arguments prints the help and exits 2, so a script never waits on a screen.

`--demo NAME` replays one of three streams built into the binary: `baseline`, `same-region-contention` or `cross-region-contention`. Each is the simulator's output for that scenario at seed 1, and `./tools/laxity-sim/test.sh` fails when a fresh simulator run no longer matches the copy in `crates/laxity-tui/demo/`.

```sh
laxity tui --demo same-region-contention
laxity tui --demo baseline --screen memory --size 100x30
laxity tui --screen audit
```

`--screen NAME` reads a `--file` or `--demo` source to its end, prints one frame of `home`, `help`, `telemetry`, `memory` or `audit` as text and exits, with no terminal needed. `--size COLSxROWS` sets the frame, 120x40 by default. The same input prints the same text every time, which is what the screen goldens under `crates/laxity-tui/tests/screens/` compare against.

A session that records also writes a session log beside the recording, at the same path with `.log` in place of the extension. Its first line names the source, the recording and the start time in Unix seconds. Every later line starts with the seconds since the start, to the millisecond, and holds one line the log pane received or one host event: a source that failed to open, a recording error, or the end of the session with its byte and frame counts. A live session always records and so always writes a log, while a replay or a demo writes one only under `--record`. A recording whose name already ends in `.log` gets no log, since the log would take its name.

`tools/happy-path.sh` runs the path you take without a board, from the repository root. It builds `laxity` and the simulator, reads a fresh simulator stream, prints the home, telemetry and audit screens, runs the audit, its deadline check for two placements and its TOML form, and writes the paper's numbers into a temporary directory. Each step shows its command, its output and `PASS` or `FAIL` against the exit code and text it should give. The whole output goes to `target/happy-path.log`, and the script exits 1 when any step failed.

## Choosing between boards

The board subcommands the script runs take `--board <serial>`. With one board attached you are never asked. With several and no `--board`, you get a numbered list and pick one, and the choice is passed to the scripts as `LAXITY_STLINK_SN`, which is the variable they already use to narrow themselves to one probe. The binary's own `tui`, `console` and `characterise` take no `--board`. They read `LAXITY_PORT`, then `LAXITY_STLINK_SN`, and refuse to choose when several ST-LINK ports match, so set one of the two when more than one board is attached.

With no board attached, the command tells you what it looked for: ST-LINK probes in `STM32_Programmer_CLI -l`, and a serial port matching `/dev/cu.usbmodem*` on macOS or `/dev/ttyACM*` on Linux.

## Adding a board

Add a TOML file under `profiles/`. There is no code to change.

A profile matches a board when its `device.id`, lowercased with every non-alphanumeric character removed, is one of the part numbers the probe reports under the same normalisation, or a prefix of one. So `device.id = "stm32u585"` matches a probe reporting `STM32U585AI`, and it also matches `STM32U575/585`, because the programmer prints families with the tail after the slash standing for a suffix onto the head and `laxity` expands that form before comparing.

To find the part number a board reports, run `laxity boards` with it attached and read the `device` line. Identification connects to the probe in hotplug mode, which reads the part number without resetting or halting the core, so listing boards does not disturb a running experiment.

## Wi-Fi

`laxity wifi` uses the credentials already in `firmware/stm32u585/Inc/wifi_credentials.h` when they are real. Otherwise it reads the network this host is on and joins that, writing the header with both the SSID and the password quoted, and with this host's current address as the telemetry destination.

It reports two observations separately and never merges them:

```
1. association and DHCP     did the board join and take an address
2. UDP reached this host    did any datagram actually arrive here
```

They are separate because a guest network with a captive portal lets a client associate and then drops its traffic, so the first can pass while the second fails. That is a result, not a failure to report.

On current macOS the SSID is often unreadable. The old `airport` binary is gone, `networksetup -getairportnetwork` answers "not associated" even when you are, and `ipconfig getsummary` returns `<redacted>`, all because the SSID needs Location Services permission. When that happens `laxity wifi` says so and stops rather than writing a placeholder. Pass `--ssid` to get past it, or grant your terminal Location Services access.
