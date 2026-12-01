# laxity, the operator command

`laxity` is one command that finds the board, works out which profile describes it, audits placements and drives the scripts already in `tools/`. The binary built from `crates/laxity` owns `audit`, `console`, `characterise` and `tui`. Every other subcommand is handed to the Python script `tools/laxity` untouched, so the build, the flash, the capture and the analysis keep one definition each and the command cannot drift away from them.

The binary needs a Rust toolchain to build. The script needs Python 3 and the standard library only, with no virtual environment and nothing to install.

## Install

```sh
./tools/install.sh
```

That builds the binary with `cargo install --path crates/laxity` into `~/.local/bin`, or under `$LAXITY_BIN_DIR` when you set it, and replaces any binary already there. If that directory is not on your PATH it prints the line to add and leaves your shell rc file alone. The script is not installed: the binary looks for it next to itself, then at `tools/laxity` under the current directory, then at `$LAXITY_PYTHON`, because two installed copies would leave it guessing which one is current.

Then check the machine:

```sh
laxity doctor
```

## Subcommands

```
laxity audit                 price what laxity.toml declares, found by walking up from here
laxity audit <elf> <profile> <characterisation> [laxity.toml] [image-sha256]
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

`laxity audit` reads the declared workloads, objects and requester endpoints from `laxity.toml`, resolves their addresses and sizes from the ELF symbol table, or from the committed object table when no binary has been built, and prices them against the platform topology and its measured characterisation. With no arguments it finds `laxity.toml` by walking up from the current directory. With arguments it takes the ELF, the profile and the characterisation, then optionally the config and the hash of the audited image.

The command does not discover objects, since it reads only what `laxity.toml` declares. It does not apply a plan, and no command does that yet. It does not measure the target, which is what `laxity characterise` is for. It does not resolve placement below a region.

The characterisation sits apart from the topology, in `profiles/<platform>.characterisation.toml`. A measured coefficient is a point estimate for the firmware image of the campaign it names, and the audit names that image when it prices a different one. A declared or bounded coefficient says so, a borrowed coefficient must carry a range and is reported as order of magnitude only, and a missing coefficient or transaction rate stays `unknown`. A coefficient that names a region prices only an overlap in that region.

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
