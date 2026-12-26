//! the reference audit, boardless, which is what the Python's audit test checked before the audit moved here.
//!
//! it needs the reference ELF, the same way the Python test needed the reference linker map, so it says what is missing rather than failing on a path when the firmware has not been built.
//!
//! both configurations are carried here as complete text and neither is read from the laxity.toml at this repository's root. these tests assert what each state of symbol_kind produces, so a state read out of a file that anybody may edit is a test that changes its own subject. that the shipped file still parses is checked where it belongs, in the schema's own tests in crates/laxity-core/src/application.rs.

use laxity_audit::render::{
    self as report, prepare, report, report_from, text, verdict, Asked, Prepared,
};
use laxity_audit::report::Paths;
use laxity_audit::{audit_from, DeclaredWorkload, DriftKind, Objects};
use laxity_core::characterisation::Characterisation;
use laxity_core::profile::Profile;
use laxity_elf::table::{write_table, ObjectTable};
use std::path::{Path, PathBuf};

/// the reference application with no symbol_kind anywhere, so every symbol is taken to be its own object.
const AS_OBJECTS: &str = r#"schema_version = 1
platform = "stm32u585"
map = "build/target/laxity-u585.map"
elf = "build/target/laxity-u585.elf"

[workload.inference]
window_cycles = 320320
deadline_cycles = 5119994

[[object]]
workload = "inference"
name = "arena"
symbol = "laxity_arena_s1"
map_symbol = "laxity_arena_span"
size = 2944
movable = true
regions = ["sram1", "sram2", "sram3", "sram4"]

[[object]]
workload = "inference"
name = "stack"
symbol = "tx_byte_pool_buffer"
size = 3072
region = "sram3"
movable = true
regions = ["sram1", "sram2", "sram3"]

[[object]]
workload = "wifi"
name = "packet_pool"
symbol = "s_pool_mem"
movable = false

[[object]]
workload = "laxity"
name = "desc"
symbol = "qos_stress_nodes"
address = 0x2004b000
size = 1024
region = "sram3"
movable = true
regions = ["sram1", "sram2", "sram3", "sram4"]

[[object]]
workload = "runtime"
name = "state"
symbols = ["laxity_net_ctx", "laxity_out", "laxity_arena", "laxity_net"]
movable = false

[[requester]]
name = "gpdma1"
endpoint = "data"
region = "sram3"
transactions_per_second = 12800000

[[requester]]
name = "gpdma1"
endpoint = "descriptors"
object = "laxity.desc"
transactions_per_second = 200000

[[requester]]
name = "emw3080"
endpoint = "spi dma"
object = "wifi.packet_pool"
"#;

/// the same application with symbol_kind on both objects whose symbol is a container: the arena's reservation, which names no region, and the stack's byte pool, which does.
const AS_RESERVATIONS: &str = r#"schema_version = 1
platform = "stm32u585"
map = "build/target/laxity-u585.map"
elf = "build/target/laxity-u585.elf"

[workload.inference]
window_cycles = 320320
deadline_cycles = 5119994

[[object]]
workload = "inference"
name = "arena"
symbol = "laxity_arena_s1"
symbol_kind = "reservation"
map_symbol = "laxity_arena_span"
size = 2944
movable = true
regions = ["sram1", "sram2", "sram3", "sram4"]

[[object]]
workload = "inference"
name = "stack"
symbol = "tx_byte_pool_buffer"
symbol_kind = "reservation"
size = 3072
region = "sram3"
movable = true
regions = ["sram1", "sram2", "sram3"]

[[object]]
workload = "wifi"
name = "packet_pool"
symbol = "s_pool_mem"
movable = false

[[object]]
workload = "laxity"
name = "desc"
symbol = "qos_stress_nodes"
address = 0x2004b000
size = 1024
region = "sram3"
movable = true
regions = ["sram1", "sram2", "sram3", "sram4"]

[[object]]
workload = "runtime"
name = "state"
symbols = ["laxity_net_ctx", "laxity_out", "laxity_arena", "laxity_net"]
movable = false

[[requester]]
name = "gpdma1"
endpoint = "data"
region = "sram3"
transactions_per_second = 12800000

[[requester]]
name = "gpdma1"
endpoint = "descriptors"
object = "laxity.desc"
transactions_per_second = 200000

[[requester]]
name = "emw3080"
endpoint = "spi dma"
object = "wifi.packet_pool"
"#;

/// the stack block AS_RESERVATIONS carries, which is a reservation that still names a region and is therefore placed.
const STACK_PLACED: &str = r#"[[object]]
workload = "inference"
name = "stack"
symbol = "tx_byte_pool_buffer"
symbol_kind = "reservation"
size = 3072
region = "sram3"
movable = true
regions = ["sram1", "sram2", "sram3"]
"#;

/// the same block after the 28 September 2026 decision, naming no region, so both inference objects are placed at run time and the priced total is empty. this is what the repository's own laxity.toml now declares.
const STACK_RUNTIME: &str = r#"[[object]]
workload = "inference"
name = "stack"
symbol = "tx_byte_pool_buffer"
symbol_kind = "reservation"
size = 4096
movable = true
regions = ["sram1", "sram2", "sram3"]
"#;

/// the configuration with every inference object placed at run time, which is the state that leaves the priced total empty.
fn all_runtime_placed() -> String {
    assert!(
        AS_RESERVATIONS.contains(STACK_PLACED),
        "the stack block moved in AS_RESERVATIONS"
    );
    AS_RESERVATIONS.replace(STACK_PLACED, STACK_RUNTIME)
}

/// the report as one line. the renderer writes several line! calls per sentence rather than wrapping one, so a search for a sentence has to put it back together first.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// the two configurations above are copies of one another and a field that drifts into one of them would make the two tests describe different workloads while still passing. this fails if they come to differ by anything but the two declared lines.
#[test]
fn the_two_configurations_differ_only_by_the_two_symbol_kind_lines() {
    let stripped: String = AS_RESERVATIONS
        .lines()
        .filter(|line| *line != "symbol_kind = \"reservation\"")
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(stripped, AS_OBJECTS);
    assert_eq!(AS_RESERVATIONS.matches("symbol_kind").count(), 2);
    assert!(!AS_OBJECTS.contains("symbol_kind"));
}

#[test]
fn a_symbol_taken_for_its_own_object_is_priced_at_the_size_the_elf_gives_it() {
    let Some(text) = audit_of(AS_OBJECTS) else {
        return;
    };

    // the objects the configuration declares, each priced in the region it lands in.
    for wanted in [
        "placement",
        "arena",
        "stack",
        "runtime.state",
        "cost",
        "quiet charge",
    ] {
        assert!(text.contains(wanted), "missing {wanted}");
    }
    // the total is a lower bound while one overlap carries no number, which is the emw3080 endpoint.
    assert!(
        text.contains("total  at least"),
        "the total does not read as a lower bound"
    );
    // the arena declares two symbol names and this ELF carries one of them, which the report says rather than resolving quietly.
    assert!(text.contains("laxity_arena_s1") && text.contains("laxity_arena_span"));
    assert!(
        text.contains("this ELF carries no"),
        "the unresolved symbol name is not reported"
    );
    // the remediation names every argument the command requires and quotes the endpoint, which carries a space, so the printed line is one that runs.
    assert!(text.contains(
        "unmeasured, run: laxity characterise --object stack --requester emw3080 --endpoint 'spi dma'"
    ));
    // every size is the ELF's, and the arena's symbol is the reservation, so its size is the reservation's and the disagreement is said out loud rather than swallowed.
    assert!(text.contains("source: arena, size from the ELF symbol laxity_arena_span"));
    assert!(text.contains("source: stack, size from the ELF symbol tx_byte_pool_buffer"));
    assert!(
        text.contains("348160 B"),
        "the arena is not priced at the reservation's size"
    );
    assert!(text.contains("disagreement: arena is declared as the object itself and its"));
    assert!(text.contains("laxity_arena_span covers sram1, sram2, sram3, so it is priced in"));
    assert!(
        !text.contains("placed at run time"),
        "nothing declares itself a reservation here"
    );
    // nothing here opens a port or a probe, which the Python test asserted by looking for ST-LINK in its output.
    assert!(!text.contains("ST-LINK"));
}

#[test]
fn a_symbol_declared_a_reservation_is_the_container_and_not_the_object() {
    let Some(text) = audit_of(AS_RESERVATIONS) else {
        return;
    };

    // the arena declares no region, so its place is chosen at run time and there is no one placement cost for it.
    assert!(text.contains("placed at run time, so not in the total"));
    assert!(text.contains("the declaration says the object is 2944 B"));
    assert!(
        text.contains("arena x gpdma1.data, a mean over 30 configurations, descriptor-free-2026-09-26, image 653627b4, not a measurement of one, and not in the total above")
    );
    let cost = text.split("\ncost\n").nth(1).unwrap();
    assert!(
        !cost.contains("arena x"),
        "the arena is still priced as a placement"
    );
    assert!(
        !text.contains("source: arena"),
        "the arena has no placement to source a size for"
    );

    // the stack declares its region, so it is placed, at the size the declaration gives rather than at the size of the pool it is carved out of.
    assert!(text.contains("source: stack, size from the declaration, object.size, since"));
    assert!(text.contains("address from the base of sram3,"));
    assert!(
        text.contains("3072 B"),
        "the stack is not priced at its declared size"
    );
    assert!(
        !text.contains("16384 B"),
        "the pool's size is still being reported as the stack's"
    );
    // the pool is larger than the object, so that pair is not a disagreement, and nothing claims a symbol is both.
    assert!(!text.contains("so the container is smaller than the object"));
    // the per candidate table carries the contention free charge beside the contention, since neither is known until the object lands.
    assert!(
        text.contains("contention"),
        "the per candidate table is missing"
    );
    assert!(text.contains("quiet"));
    assert!(!text.contains("ST-LINK"));
}

/// the report for one configuration, or nothing when the reference image has not been built.
///
/// the configuration is written to a temporary file because report() takes a path, and the name carries the process id so two tests running at once cannot read each other's file.
fn audit_of(config: &str) -> Option<String> {
    let root = root();
    let elf = root.join("build/target/laxity-u585.elf");
    if !elf.is_file() {
        println!("no {} yet, so this audit is not exercised", elf.display());
        return None;
    }
    let path = write_temp(&format!("{:x}", config.len()), config);
    let profile = Profile::from_toml(&read(&root.join("profiles/stm32u585.toml"))).unwrap();
    let characterisation = Characterisation::from_toml(&read(
        &root.join("profiles/stm32u585.characterisation.toml"),
    ))
    .unwrap();
    let text = report(
        &elf,
        &profile,
        &characterisation,
        Some(path.to_str().unwrap()),
        None,
    );
    std::fs::remove_file(&path).unwrap();
    Some(text.unwrap())
}

/// a configuration on disk, because report() takes a path. the name carries the process id and a per call counter, since two configurations of the same length in two tests running at once used to resolve to one path and each would delete the other's file.
fn write_temp(slug: &str, config: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "laxity-reference-{}-{slug}-{serial}.toml",
        std::process::id()
    ));
    std::fs::write(&path, config).unwrap();
    path
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// the claim the object table exists to make: a table written out of a binary prices that binary the way the binary does.
///
/// the comparison is narrowed to the channels a table can reach. a table is a transcription, so the three checks that hold the declaration against what the linker did cannot run on it, and `contradictions` is asserted on separately rather than dropped from the test: the ELF path carries the candidate disagreements and the table path carries the sentence saying the comparison did not run, and neither is allowed to be silent. every other channel, and the priced total, must agree exactly.
#[test]
fn a_table_written_from_the_elf_audits_to_what_the_elf_audits_to() {
    let root = root();
    let elf = root.join("build/target/laxity-u585.elf");
    if !elf.is_file() {
        println!(
            "no {} yet, so the two sources are not compared",
            elf.display()
        );
        return;
    }
    let profile = Profile::from_toml(&read(&root.join("profiles/stm32u585.toml"))).unwrap();
    let characterisation = Characterisation::from_toml(&read(
        &root.join("profiles/stm32u585.characterisation.toml"),
    ))
    .unwrap();
    let config = write_temp("pair", AS_RESERVATIONS);

    let table = ObjectTable {
        objects: laxity_elf::read_elf(&elf, &profile.regions).unwrap(),
        platform: profile.platform.clone(),
        image_sha256: None,
    };
    let path =
        std::env::temp_dir().join(format!("laxity-pair-{}.objects.toml", std::process::id()));
    std::fs::write(&path, write_table(&table, &profile.regions, &[])).unwrap();

    let from_elf = one(Objects::Elf(&elf), &config, &profile, &characterisation);
    let from_table = one(Objects::Table(&path), &config, &profile, &characterisation);
    std::fs::remove_file(&config).unwrap();
    std::fs::remove_file(&path).unwrap();

    assert_eq!(same(&from_table.unplaced), same(&from_elf.unplaced));
    assert_eq!(
        same(&from_table.partial_symbols),
        same(&from_elf.partial_symbols)
    );
    assert_eq!(same(&from_table.unattached), same(&from_elf.unattached));
    assert_eq!(same(&from_table.mismatch), same(&from_elf.mismatch));
    assert_eq!(same(&from_table.size_from), same(&from_elf.size_from));
    assert_eq!(
        same(&from_table.runtime_placed),
        same(&from_elf.runtime_placed)
    );
    assert_eq!(same(&from_table.placements), same(&from_elf.placements));
    assert_eq!(
        (
            from_table.cost.low,
            from_table.cost.high,
            from_table.cost.unpriced()
        ),
        (
            from_elf.cost.low,
            from_elf.cost.high,
            from_elf.cost.unpriced()
        )
    );

    // the one channel that cannot match, and neither side of it may be silent.
    assert!(
        from_elf
            .contradictions
            .iter()
            .any(|note| note.contains("as a candidate")),
        "{:?}",
        from_elf.contradictions
    );
    assert!(
        from_table
            .contradictions
            .iter()
            .any(|note| note.contains("could not be checked")),
        "{:?}",
        from_table.contradictions
    );
    assert!(
        !from_table
            .contradictions
            .iter()
            .any(|note| note.contains("as a candidate")),
        "{:?}",
        from_table.contradictions
    );
}

/// the audit of one source against one configuration.
fn one(
    source: Objects,
    config: &Path,
    profile: &Profile,
    characterisation: &Characterisation,
) -> laxity_audit::Audit {
    let declared = DeclaredWorkload::load(config.to_str().unwrap(), None, profile, source).unwrap();
    audit_from(source, profile, characterisation, &declared.workload, None).unwrap()
}

/// one channel with the source's own name taken out, since every sentence that names the source differs by that name and by nothing else.
fn same<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}").replace("object table", "ELF")
}

/// the declared size and address were parsed and never compared with anything, so a declaration that had gone stale produced a clean report and the ELF's number quietly won.
///
/// both numbers are named and neither is picked, since which of the two is wrong is not something an audit can know. AS_OBJECTS is the stale declaration as it stood: 3072 B declared against the 16384 B byte pool.
#[test]
fn a_declared_size_or_address_the_binary_contradicts_names_both_numbers() {
    let Some(text) = audit_of(AS_OBJECTS) else {
        return;
    };
    assert!(
        text.contains("3072"),
        "the declared size is not in the report: {text}"
    );
    assert!(
        text.contains("16384"),
        "the binary's size is not in the report: {text}"
    );
    assert!(
        text.lines()
            .any(|line| line.contains("disagreement:") && line.contains("stack")),
        "{text}"
    );

    let moved = AS_OBJECTS.replace(
        "symbol = \"tx_byte_pool_buffer\"",
        "symbol = \"tx_byte_pool_buffer\"\naddress = 0x20000000",
    );
    let Some(text) = audit_of(&moved) else { return };
    assert!(
        text.contains("0x20000000"),
        "the declared address is not in the report: {text}"
    );
    assert!(
        text.contains("0x2005764c"),
        "the binary's address is not in the report: {text}"
    );
}

/// arena.regions lists sram4 and the reservation it is carved out of reaches sram1 to sram3, so the declaration names a placement this firmware cannot produce. nothing read the field at all before this.
#[test]
fn a_candidate_region_the_reservation_cannot_reach_is_reported() {
    let Some(text) = audit_of(AS_RESERVATIONS) else {
        return;
    };
    assert!(
        text.lines()
            .any(|line| line.contains("disagreement:") && line.contains("sram4")),
        "{text}"
    );
    // a candidate the profile does not declare at all is the same class and is named the same way.
    let absent = AS_RESERVATIONS.replace(
        r#"regions = ["sram1", "sram2", "sram3", "sram4"]"#,
        r#"regions = ["sram1", "sram9"]"#,
    );
    let Some(text) = audit_of(&absent) else {
        return;
    };
    assert!(text.contains("sram9"), "{text}");
}

/// the platform field was parsed and never compared with the profile's, so an audit of one part's declaration against another part's profile said nothing about it.
#[test]
fn a_platform_the_profile_does_not_match_is_reported() {
    let other = AS_RESERVATIONS.replace(r#"platform = "stm32u585""#, r#"platform = "stm32h7""#);
    let Some(text) = audit_of(&other) else { return };
    assert!(text.contains("stm32h7"), "{text}");
    assert!(text.contains("stm32u585"), "{text}");
}

/// the audit must not have become noisy for a declaration that is right, which is the other half of every check above.
#[test]
fn a_declaration_the_binary_agrees_with_stays_clean() {
    let clean = AS_RESERVATIONS
        .replace(
            r#"regions = ["sram1", "sram2", "sram3", "sram4"]

[[object]]
workload = "inference"
name = "stack""#,
            r#"regions = ["sram1", "sram2", "sram3"]

[[object]]
workload = "inference"
name = "stack""#,
        )
        .replace(
            r#"symbol = "laxity_arena_s1""#,
            r#"symbol = "laxity_arena_span""#,
        )
        .replace("map_symbol = \"laxity_arena_span\"\n", "")
        // the stack's declared symbol is the RTOS pool, which is in SRAM3 alone, so a clean declaration names that one region and not the three the firmware moves it between.
        .replace(
            r#"regions = ["sram1", "sram2", "sram3"]"#,
            r#"regions = ["sram3"]"#,
        );
    let Some(text) = audit_of(&clean) else { return };
    let noise: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("disagreement:") || line.contains("could not be checked"))
        .collect();
    assert!(
        noise.is_empty(),
        "a correct declaration produced {noise:?} in {text}"
    );
}

/// a table is a transcription of a binary and not the binary, so a declaration written from the same stale source agrees with it without the firmware agreeing. the checks that compare the two therefore say they did not run rather than reporting a clean result.
#[test]
fn the_table_path_reports_the_binary_comparing_checks_as_unchecked() {
    let root = root();
    let elf = root.join("build/target/laxity-u585.elf");
    if !elf.is_file() {
        println!(
            "no {} yet, so the table path is not exercised",
            elf.display()
        );
        return;
    }
    let profile = Profile::from_toml(&read(&root.join("profiles/stm32u585.toml"))).unwrap();
    let characterisation = Characterisation::from_toml(&read(
        &root.join("profiles/stm32u585.characterisation.toml"),
    ))
    .unwrap();
    let config = write_temp("unchecked", AS_OBJECTS);
    let path = std::env::temp_dir().join(format!(
        "laxity-unchecked-{}.objects.toml",
        std::process::id()
    ));
    let table = ObjectTable {
        objects: laxity_elf::read_elf(&elf, &profile.regions).unwrap(),
        platform: profile.platform.clone(),
        image_sha256: None,
    };
    std::fs::write(&path, write_table(&table, &profile.regions, &[])).unwrap();

    let text = report_from(
        Objects::Table(&path),
        &profile,
        &characterisation,
        Some(config.to_str().unwrap()),
        None,
    )
    .unwrap();
    std::fs::remove_file(&config).unwrap();
    std::fs::remove_file(&path).unwrap();

    // the renderer folds at seventy six columns, so the sentence is searched for after the wrapping is undone.
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("could not be checked against the binary"),
        "{text}"
    );
    // the stale 3072 against the 16384 byte pool is the disagreement the ELF path names, and the table path must not report it as absent.
    assert!(!flat.contains("is declared 3072 B"), "{text}");
}

/// what the 28 September 2026 stack decision moves, in the numbers the report rounds past.
///
/// the report prints the deadline consumed to one decimal and both states print 6.3%, so the only place the movement can be read is the `Audit` value. the two stack blocks are written out here rather than read from the repository's laxity.toml, the way the two configurations above are, since a test whose subject is a file anybody may edit changes its own subject.
#[test]
fn the_stack_decision_moves_every_stack_term_out_of_the_priced_total() {
    let root = root();
    let elf = root.join("build/target/laxity-u585.elf");
    if !elf.is_file() {
        println!(
            "no {} yet, so the stack decision is not measured",
            elf.display()
        );
        return;
    }
    const BEFORE: &str = r#"[[object]]
workload = "inference"
name = "stack"
symbol = "tx_byte_pool_buffer"
size = 3072
region = "sram3"
movable = true
regions = ["sram1", "sram2", "sram3"]
"#;
    let (after, stack_block) = (STACK_RUNTIME, STACK_PLACED);
    assert!(
        AS_RESERVATIONS.contains(stack_block),
        "the stack block moved in AS_RESERVATIONS"
    );

    let profile = Profile::from_toml(&read(&root.join("profiles/stm32u585.toml"))).unwrap();
    let characterisation = Characterisation::from_toml(&read(
        &root.join("profiles/stm32u585.characterisation.toml"),
    ))
    .unwrap();
    let mut priced = Vec::new();
    for (name, block) in [("before", BEFORE), ("after", after)] {
        let config = write_temp(name, &AS_RESERVATIONS.replace(stack_block, block));
        let report = one(Objects::Elf(&elf), &config, &profile, &characterisation);
        std::fs::remove_file(&config).unwrap();
        println!(
            "{name}: terms {}, low {:.0}, high {:.0}, unpriced {}, runtime placed {:?}",
            report.cost.terms.len(),
            report.cost.low,
            report.cost.high,
            report.cost.unpriced(),
            report
                .runtime_placed
                .iter()
                .map(|o| o.name.as_str())
                .collect::<Vec<_>>()
        );
        priced.push(report);
    }
    let (before, after) = (&priced[0], &priced[1]);

    // the stack was the only priced object, so the decision empties the total and the three terms move to the per candidate table beside the arena's.
    assert_eq!(before.cost.terms.len(), 3);
    assert_eq!(after.cost.terms.len(), 0);
    assert_eq!(before.cost.unpriced(), 1);
    assert_eq!(after.cost.unpriced(), 0);
    assert_eq!(after.cost.low, 0.0);
    assert_eq!(after.cost.high, 0.0);
    let names: Vec<&str> = after
        .runtime_placed
        .iter()
        .map(|o| o.name.as_str())
        .collect();
    assert_eq!(names, ["arena", "stack"]);
    assert_eq!(after.runtime_placed[1].declared_bytes, Some(4096));
}

/// the report as text and as the value it was rendered from, for a test that checks the text against a number the value carries rather than against a number written into the test.
fn text_and_audit(slug: &str, config: &str) -> Option<(String, laxity_audit::Audit)> {
    let root = root();
    let elf = root.join("build/target/laxity-u585.elf");
    if !elf.is_file() {
        println!(
            "no {} yet, so this report state is not exercised",
            elf.display()
        );
        return None;
    }
    let profile = Profile::from_toml(&read(&root.join("profiles/stm32u585.toml"))).unwrap();
    let characterisation = Characterisation::from_toml(&read(
        &root.join("profiles/stm32u585.characterisation.toml"),
    ))
    .unwrap();
    let path = write_temp(slug, config);
    let text = report(
        &elf,
        &profile,
        &characterisation,
        Some(path.to_str().unwrap()),
        None,
    )
    .unwrap();
    let audit = one(Objects::Elf(&elf), &path, &profile, &characterisation);
    std::fs::remove_file(&path).unwrap();
    Some((text, audit))
}

/// an empty cost table has two causes and they are opposite, so one sentence cannot serve both.
///
/// a workload whose objects all meet no requester competes with nothing. a workload whose objects are all placed at run time competes with whatever its chosen candidate competes with, and the cost is in the candidate table above. the second reported as the first for as long as the two shared a sentence, which read as a clean placement for one that had not been priced at all.
#[test]
fn an_empty_cost_table_says_which_of_its_two_causes_it_has() {
    let Some(text) = audit_of(&all_runtime_placed()) else {
        return;
    };
    let placed_at_run_time = flat(&text);
    assert!(
        placed_at_run_time.contains(
            "the objects placed at run time are priced per candidate above rather than here"
        ),
        "{text}"
    );
    assert!(
        !placed_at_run_time
            .contains("no object of this workload meets a requester in its own region"),
        "{text}"
    );

    // the other cause, with nothing placed at run time and nothing to compete with. AS_OBJECTS makes both inference objects their own symbols, so the ELF places them and nothing is runtime placed, and every requester moves to sram4, where no object is. the requesters stay declared because the model refuses a coefficient naming an endpoint the workload does not declare, so a configuration with no requester at all cannot be audited.
    let no_requester = AS_OBJECTS
        .replace(r#"region = "sram3""#, r#"region = "sram4""#)
        .replace(
            "name = \"packet_pool\"\nsymbol = \"s_pool_mem\"\n",
            "name = \"packet_pool\"\nsymbol = \"s_pool_mem\"\nregion = \"sram4\"\n",
        );
    let Some(text) = audit_of(&no_requester) else {
        return;
    };
    let no_requester = flat(&text);
    assert!(
        no_requester.contains("no object of this workload meets a requester in its own region"),
        "{text}"
    );
    assert!(
        !no_requester.contains("priced per candidate above rather than here"),
        "{text}"
    );
}

/// the point estimate branch is true of the empty set, so a placement with no priced overlap at all reported every overlap as measured, which is a sentence true of nothing and reads as a clean bill of health.
#[test]
fn a_total_with_no_term_at_all_is_not_reported_as_every_overlap_measured() {
    let Some((text, report)) = text_and_audit("empty-total", &all_runtime_placed()) else {
        return;
    };
    assert!(
        report.cost.terms.is_empty(),
        "this configuration should price nothing"
    );
    let flat = flat(&text);
    assert!(!flat.contains("every overlap measured"), "{text}");
    assert!(
        flat.contains(
            "total no overlap is priced for this placement, so there is no total here and the cost is whichever candidate above is chosen"
        ),
        "{text}"
    );
}

/// the deadline percentage is printed to one decimal, which is what the coefficients support, so it did not move when the stack decision took the priced total from 2724 cycles to nothing. the term count is what tells a reader that a figure identical to the last one is a different figure.
#[test]
fn the_deadline_block_carries_the_count_of_terms_the_percentage_cannot_show() {
    let Some((text, report)) = text_and_audit("terms-priced", AS_RESERVATIONS) else {
        return;
    };
    assert!(
        !report.cost.terms.is_empty(),
        "this configuration should price something"
    );
    // the count is read off the value rather than written in, so a change to the characterisation moves both together.
    assert!(
        flat(&text).contains(&format!(
            "from {} priced term",
            report.cost.terms.len() - report.cost.unpriced()
        )),
        "{text}"
    );

    let Some((text, report)) = text_and_audit("terms-none", &all_runtime_placed()) else {
        return;
    };
    assert!(report.cost.terms.is_empty());
    assert!(flat(&text).contains("from 0 priced terms"), "{text}");
}

/// the candidate rows of one object's table, which are the lines after its region header that name a region, without the lines under them.
fn candidate_rows(text: &str, object: &str) -> Vec<String> {
    let at = text
        .find(&format!("\n  {object}\n"))
        .unwrap_or_else(|| panic!("{object} has no runtime placed block in {text}"));
    let after = &text[at + 1..];
    let header = after
        .find("    region ")
        .unwrap_or_else(|| panic!("{object} has no candidate table in {text}"));
    after[header..]
        .lines()
        .skip(1)
        // a row priced from another image carries the images on the lines under it and the overlaps with no number after them, and those belong to the row rather than ending the table.
        .take_while(|line| line.starts_with("    sram") || line.starts_with("      "))
        .filter(|line| line.starts_with("    sram"))
        .map(str::to_string)
        .collect()
}

/// the table prices every region the profile declares and the object's own list reached nothing, so a region removed from a declaration was still printed and priced and the two read as agreeing.
///
/// the rows stay, since a price for a region the object does not name is what says what naming it would buy, and the mark is what stops that reading as a placement the declaration allows.
#[test]
fn the_candidate_table_marks_every_region_the_object_does_not_declare() {
    let Some(text) = audit_of(&all_runtime_placed()) else {
        return;
    };
    // the stack declares sram1 to sram3 and the profile declares four, so exactly one row is undeclared.
    let stack = candidate_rows(&text, "stack");
    assert_eq!(stack.len(), 4, "{stack:?}");
    for row in &stack[..3] {
        assert!(!row.contains('*'), "a declared row carries the mark: {row}");
    }
    assert!(stack[3].contains("sram4"), "{:?}", stack[3]);
    assert!(
        stack[3].contains('*'),
        "the undeclared row carries no mark: {}",
        stack[3]
    );

    // the arena in this fixture declares all four, so none of its rows is marked.
    let arena = candidate_rows(&text, "arena");
    assert_eq!(arena.len(), 4, "{arena:?}");
    for row in &arena {
        assert!(!row.contains('*'), "a declared row carries the mark: {row}");
    }

    // a mark nobody can read is noise, so the table says what it means where it is used and nowhere else.
    assert!(
        flat(&text).contains("* this object does not declare"),
        "{text}"
    );
}

/// an object naming `symbol` and `map_symbol` means one thing under two names, and an object naming `symbols` is several symbols that together are the object. the audit sums whatever resolves either way, so the first case is wrong the moment both names are in the image and nothing said so.
///
/// the stack is the case: `tx_byte_pool_buffer` is the RTOS pool and `laxity_arena_span` is the reservation, both are in this binary, and summing them gives a span no symbol has.
#[test]
fn two_declared_aliases_that_both_resolve_are_reported_with_both_sizes_and_the_sum() {
    let aliased = all_runtime_placed().replace(
        "name = \"stack\"\nsymbol = \"tx_byte_pool_buffer\"\n",
        "name = \"stack\"\nsymbol = \"tx_byte_pool_buffer\"\nmap_symbol = \"laxity_arena_span\"\n",
    );
    let Some((text, report)) = text_and_audit("aliases", &aliased) else {
        return;
    };
    let note = report
        .contradictions
        .iter()
        .find(|note| note.contains("stack") && note.contains("tx_byte_pool_buffer"))
        .unwrap_or_else(|| panic!("no alias disagreement in {:?}", report.contradictions));
    assert!(note.contains("laxity_arena_span"), "{note}");
    assert!(
        note.contains("16384"),
        "the pool's own size is missing: {note}"
    );
    assert!(
        note.contains("348160"),
        "the reservation's own size is missing: {note}"
    );
    assert!(
        note.contains("364544"),
        "the sum it used is missing: {note}"
    );
    // the audit still computes what it computed, so the sum is reported and not replaced.
    let stack = report
        .runtime_placed
        .iter()
        .find(|object| object.name == "stack")
        .unwrap();
    assert_eq!(stack.span_bytes, 364_544);
    assert!(flat(&text).contains("364544"), "{text}");
}

/// the candidate diagnostic tested a declared region against the extent of whatever symbol resolved, and for an object carved out of something else that symbol is not the extent, so the report could not tell an unreachable candidate from a declaration naming the wrong symbol.
///
/// the stack is that object. its symbol is the RTOS pool in SRAM3 and the firmware carves its page out of laxity_arena_span, so declaring the extent separately is what makes its three candidates read as reachable.
#[test]
fn a_declared_extent_symbol_is_what_the_candidates_are_tested_against() {
    let carved = all_runtime_placed().replace(
        "name = \"stack\"\nsymbol = \"tx_byte_pool_buffer\"\n",
        "name = \"stack\"\nsymbol = \"tx_byte_pool_buffer\"\nextent_symbol = \"laxity_arena_span\"\n",
    );
    let Some((_, report)) = text_and_audit("extent", &carved) else {
        return;
    };
    // the three candidates all sit inside the span, so nothing is reported against them any more.
    assert!(
        !report
            .contradictions
            .iter()
            .any(|note| note.contains("stack") && note.contains("as a candidate")),
        "{:?}",
        report.contradictions
    );
    // the extent reaches the candidate check and nothing else: the size and the address stay the resolved symbol's.
    let stack = report
        .runtime_placed
        .iter()
        .find(|object| object.name == "stack")
        .unwrap();
    assert_eq!(
        stack.span_bytes, 16_384,
        "the extent reached the reported size"
    );
    assert_eq!(
        stack.addr, 0x2005_764c,
        "the extent reached the reported address"
    );
    assert_eq!(stack.symbol, "tx_byte_pool_buffer");
}

/// the other half: an object that declares no extent is tested against its resolved symbol exactly as before, which for the stack is the pool in SRAM3 and is what makes its declaration ambiguous.
#[test]
fn an_object_with_no_declared_extent_is_tested_against_its_resolved_symbol() {
    let Some((_, report)) = text_and_audit("no-extent", &all_runtime_placed()) else {
        return;
    };
    let notes: Vec<&String> = report
        .contradictions
        .iter()
        .filter(|note| note.contains("stack") && note.contains("as a candidate"))
        .collect();
    assert_eq!(notes.len(), 2, "{:?}", report.contradictions);
    for note in notes {
        assert!(note.contains("tx_byte_pool_buffer"), "{note}");
    }
}

/// the deadline percentage is printed to one decimal, which is what the coefficients support, and two real changes in a row moved the cycles underneath it without moving the figure: the stack decision took the priced cost from 2724 to 0 and the deadline itself went from 5119994 to 5046524, and both printed 6.3 before and after.
///
/// the cycles are therefore printed beside the percentage, so that a figure identical to the last one can be told from a figure that did not change. the three numbers are read off the values the report was rendered from rather than written into this test, so a change to the declaration moves the test and the line together.
#[test]
fn the_deadline_line_carries_the_window_the_cost_and_the_deadline_in_cycles() {
    let root = root();
    let elf = root.join("build/target/laxity-u585.elf");
    if !elf.is_file() {
        println!(
            "no {} yet, so the deadline line is not exercised",
            elf.display()
        );
        return;
    }
    let profile = Profile::from_toml(&read(&root.join("profiles/stm32u585.toml"))).unwrap();
    let characterisation = Characterisation::from_toml(&read(
        &root.join("profiles/stm32u585.characterisation.toml"),
    ))
    .unwrap();
    let config = write_temp("deadline", AS_RESERVATIONS);
    let declared =
        DeclaredWorkload::load(config.to_str().unwrap(), None, &profile, Objects::Elf(&elf))
            .unwrap();
    let report = audit_from(
        Objects::Elf(&elf),
        &profile,
        &characterisation,
        &declared.workload,
        None,
    )
    .unwrap();
    let text = report::report(
        &elf,
        &profile,
        &characterisation,
        Some(config.to_str().unwrap()),
        None,
    )
    .unwrap();
    std::fs::remove_file(&config).unwrap();

    let deadline = declared
        .deadline_cycles
        .expect("this fixture declares a deadline");
    let wanted = format!(
        "{} cyc of window, {:+.0} cyc of cost, {} cyc of deadline",
        declared.workload.window_cycles, report.cost.high, deadline
    );
    assert!(flat(&text).contains(&wanted), "{wanted} is not in {text}");
    // the percentages and the term count stay, since the cycles are beside them and not instead of them.
    assert!(flat(&text).contains("% of the deadline consumed"), "{text}");
    // three overlaps and two numbers, since nobody has measured the stack against the radio.
    assert!(flat(&text).contains("from 2 priced terms"), "{text}");
}

/// a declared extent the image does not carry resolved to nothing and fell through to the resolved symbol, so a declaration that cannot be honoured produced the same report as one that was never written.
///
/// the fallback stays, since an audit that refused to run on a bad name would be less useful than one that runs and says the name was bad, and what changes is that it says so.
#[test]
fn a_declared_extent_the_image_does_not_carry_is_reported_rather_than_fallen_through() {
    let present = all_runtime_placed().replace(
        "name = \"stack\"\nsymbol = \"tx_byte_pool_buffer\"\n",
        "name = \"stack\"\nsymbol = \"tx_byte_pool_buffer\"\nextent_symbol = \"laxity_arena_span\"\n",
    );
    let Some((_, report)) = text_and_audit("extent-present", &present) else {
        return;
    };
    assert!(
        !report
            .contradictions
            .iter()
            .any(|note| note.contains("declares extent_symbol")),
        "an extent that resolves is reported: {:?}",
        report.contradictions
    );

    // built from the base fixture rather than by patching the one above, since the arena's map_symbol also names laxity_arena_span and a looser edit lands there instead.
    let absent = all_runtime_placed().replace(
        "name = \"stack\"\nsymbol = \"tx_byte_pool_buffer\"\n",
        "name = \"stack\"\nsymbol = \"tx_byte_pool_buffer\"\nextent_symbol = \"not_in_this_image\"\n",
    );
    assert!(
        absent.contains("not_in_this_image"),
        "the fixture did not take the edit"
    );
    assert!(
        absent.contains("map_symbol = \"laxity_arena_span\""),
        "the arena was edited by mistake"
    );
    let Some((text, report)) = text_and_audit("extent-absent", &absent) else {
        return;
    };
    let notes: Vec<&String> = report
        .contradictions
        .iter()
        .filter(|note| note.contains("not_in_this_image"))
        .collect();
    assert_eq!(notes.len(), 1, "{:?}", report.contradictions);
    // both names, since a reader has to see what was asked for and what was used instead.
    assert!(notes[0].contains("stack"), "{}", notes[0]);
    assert!(notes[0].contains("tx_byte_pool_buffer"), "{}", notes[0]);
    assert!(flat(&text).contains("not_in_this_image"), "{text}");
}

/// a coefficient beside a runtime-placed object is printed with the basis its own entry declares, since the radio's entry is unmeasured and the same object's candidate rows already count it as unpriced.
#[test]
fn a_runtime_placed_coefficient_prints_its_own_basis() {
    let Some(text) = audit_of(&all_runtime_placed()) else {
        return;
    };
    assert!(
        text.contains("    stack x emw3080.spi dma, unmeasured, and not in the total above"),
        "{text}"
    );
    assert!(text
        .contains("    stack x gpdma1.data, a mean over 30 configurations, descriptor-free-2026-09-26, image 653627b4, not a measurement of one, and not in the total above"));
    assert!(!text.contains("emw3080.spi dma, measured"));
}

/// a number carried from the image it was measured on to another one says so beside the number, with both images, and says when the audited image is not known.
#[test]
fn a_row_priced_from_another_image_names_both_images() {
    let root = root();
    let profile = Profile::from_toml(&read(&root.join("profiles/stm32u585.toml"))).unwrap();
    let characterisation = Characterisation::from_toml(&read(
        &root.join("profiles/stm32u585.characterisation.toml"),
    ))
    .unwrap();
    let config = write_temp("images", &all_runtime_placed());
    let table = root.join("profiles/stm32u585.objects.toml");
    let text = report_from(
        Objects::Table(&table),
        &profile,
        &characterisation,
        Some(config.to_str().unwrap()),
        None,
    )
    .unwrap();
    std::fs::remove_file(&config).unwrap();
    // the stack's sram3 row is priced from the data term of one campaign and the descriptor term of another, and the table names the image it was taken from.
    let stack = text.split("\n  stack\n").nth(1).unwrap();
    let row = stack.split("\n    sram3 ").nth(1).unwrap();
    let under: Vec<&str> = row.lines().skip(1).take(2).collect();
    assert_eq!(
        under,
        [
            "      image 653627b4, not this binary, which is 0b78c30a",
            "      image 1d8018d5, not this binary, which is 0b78c30a",
        ],
        "{text}"
    );

    // a priced placement read from a binary whose image was not given cannot be called a match.
    let Some(text) = audit_of(AS_RESERVATIONS) else {
        return;
    };
    assert!(
        text.contains(
            "    a mean over 30 configurations, descriptor-free-2026-09-26, image 653627b4, this binary not known to be it"
        ),
        "{text}"
    );
}

/// an object another workload declares is in the binary, so a coefficient naming it is reported under its own heading rather than among the objects the binary does not carry.
#[test]
fn an_object_another_workload_declares_has_its_own_heading() {
    let Some(text) = audit_of(AS_RESERVATIONS) else {
        return;
    };
    let other = text
        .split("\ncoefficients for objects another workload declares\n")
        .nth(1)
        .unwrap_or_else(|| panic!("{text}"));
    assert!(other.contains("  runtime.state x gpdma1.data"), "{text}");
    assert!(
        !text.contains("coefficients this binary carries no object for"),
        "{text}"
    );
}

/// the reference audit, read from the committed object table so that it does not depend on whether a firmware build sits in the tree.
fn reference_text() -> String {
    text(&Reference::new().prepare(&[], None).unwrap(), false)
}

/// the reference inputs, read from the committed files so that the result does not depend on whether a firmware build exists.
struct Reference {
    profile_path: PathBuf,
    characterisation_path: PathBuf,
    profile: Profile,
    characterisation: Characterisation,
    table: PathBuf,
    config: String,
}

impl Reference {
    fn new() -> Reference {
        let root = root();
        let profile_path = root.join("profiles/stm32u585.toml");
        let characterisation_path = root.join("profiles/stm32u585.characterisation.toml");
        Reference {
            profile: Profile::from_toml(&read(&profile_path)).unwrap(),
            characterisation: Characterisation::from_toml(&read(&characterisation_path)).unwrap(),
            profile_path,
            characterisation_path,
            table: root.join("profiles/stm32u585.objects.toml"),
            config: root.join("laxity.toml").to_str().unwrap().to_string(),
        }
    }

    fn prepare<'a>(
        &'a self,
        place: &[(&str, &str)],
        against: Option<&'a Path>,
    ) -> Result<Prepared<'a>, String> {
        self.prepare_from(&self.table, &self.config, place, against)
    }

    fn prepare_from<'a>(
        &'a self,
        table: &'a Path,
        config: &'a str,
        place: &[(&str, &str)],
        against: Option<&'a Path>,
    ) -> Result<Prepared<'a>, String> {
        let place: Vec<(String, String)> = place
            .iter()
            .map(|(object, region)| (object.to_string(), region.to_string()))
            .collect();
        prepare(
            Objects::Table(table),
            &self.profile,
            &self.characterisation,
            Some(config),
            None,
            Asked {
                place,
                against: against.map(Objects::Table),
                ..Asked::default()
            },
        )
    }

    fn toml(&self, prepared: &Prepared) -> String {
        let paths = Paths {
            profile: &self.profile_path,
            characterisation: &self.characterisation_path,
        };
        laxity_audit::report::render(prepared, &paths).unwrap()
    }
}

/// a copy of a committed file with one edit, written where the test can point the audit at it.
fn edited_copy(slug: &str, path: &Path, from: &str, to: &str) -> PathBuf {
    let text = read(path);
    assert_eq!(
        text.matches(from).count(),
        1,
        "{from:?} in {}",
        path.display()
    );
    write_temp(slug, &text.replacen(from, to, 1))
}

/// a coefficient belongs to the image it was measured on and not to the part, so every basis names its campaign and that campaign's image instead of the platform.
#[test]
fn every_basis_names_its_campaign_and_image_rather_than_the_platform() {
    let text = reference_text();
    let arena = text.split("\n  arena\n").nth(1).unwrap();
    let row = arena
        .lines()
        .find(|line| line.trim_start().starts_with("sram3 "))
        .unwrap();
    assert!(
        row.contains("measured, closing-2026-09-19, image e64f6083"),
        "{row}"
    );
    let platform: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("this platform"))
        .collect();
    assert!(platform.is_empty(), "{platform:#?}");
}

/// the TOML form is a second rendering of one audit, so the reference renders to a document a person read line by line against the text form before it was committed.
#[test]
fn the_toml_form_of_the_reference_audit_is_the_fixture() {
    let reference = Reference::new();
    let toml = reference.toml(&reference.prepare(&[], None).unwrap());
    let fixture = read(&root().join("crates/laxity-audit/tests/fixtures/reference-audit.toml"));
    assert_eq!(toml, fixture);
}

/// every number in a text, read the way a person reads it, so "+3741 cyc" is 3741 and "6.3%" is 6.3.
fn numbers_in(text: &str) -> Vec<f64> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .filter_map(|token| token.trim_matches('.').parse().ok())
        .collect()
}

/// each number of the TOML form appears as a value somewhere in the text form, and not necessarily beside the field it belongs to, so it catches a number only the TOML form holds and misses one the text prints under another field. report_version is left out because it numbers the format and not the audit.
#[test]
fn every_number_in_the_toml_form_appears_in_the_text_form() {
    fn walk(key: &str, value: &toml::Value, out: &mut Vec<(String, f64)>) {
        match value {
            toml::Value::Integer(n) => out.push((key.to_string(), *n as f64)),
            toml::Value::Float(n) => out.push((key.to_string(), *n)),
            toml::Value::Array(items) => items.iter().for_each(|item| walk(key, item, out)),
            toml::Value::Table(table) => table.iter().for_each(|(key, item)| walk(key, item, out)),
            _ => {}
        }
    }
    let reference = Reference::new();
    let prepared = reference.prepare(&[], None).unwrap();
    let document: toml::Value = toml::from_str(&reference.toml(&prepared)).unwrap();
    let mut numbers = Vec::new();
    walk("", &document, &mut numbers);
    numbers.retain(|(key, _)| key != "report_version");
    assert!(numbers.len() > 10, "{numbers:?}");
    let shown = numbers_in(&text(&prepared, false));
    let missing: Vec<_> = numbers
        .iter()
        .filter(|(_, value)| !shown.contains(value))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// --place makes a candidate row part of the priced placement, in the text form's what if section and in the TOML form's total.
#[test]
fn placing_the_arena_in_sram3_puts_its_row_into_the_total() {
    let reference = Reference::new();
    let prepared = reference.prepare(&[("arena", "sram3")], None).unwrap();
    let text = text(&prepared, false);
    let what_if = text
        .split("\nwhat if\n")
        .nth(1)
        .expect("no what if section");
    // SRAM3 also holds the descriptor page, which the arena-or-stack round measured against the arena, and the receive buffer the radio's DMA writes, which nobody has measured the arena against.
    assert!(
        flat(what_if).contains("arena sram3 +4203 cyc, 1 unpriced"),
        "{what_if}"
    );
    assert!(
        flat(what_if).contains("total at least +4203 cyc, from 4 priced terms"),
        "{what_if}"
    );
    assert!(
        flat(what_if).contains("no upper bound can be formed, because 2 overlaps carry no number"),
        "{what_if}"
    );
    let toml = reference.toml(&prepared);
    let document: toml::Value = toml::from_str(&toml).unwrap();
    let chosen: Vec<_> = document["candidate"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row.get("chosen").is_some())
        .map(|row| {
            (
                row["object"].as_str().unwrap(),
                row["region"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(chosen, [("arena", "sram3")]);
    let total = &document["total"];
    assert_eq!(total["state"].as_str(), Some("lower_bound"));
    assert_eq!(total["cycles_low"].as_integer(), Some(4203));
    assert!(total.get("cycles_high").is_none(), "{total}");
}

#[test]
fn an_unknown_object_an_unknown_region_and_a_repeated_object_are_refused() {
    let reference = Reference::new();
    for (place, said) in [
        (
            vec![("heap", "sram1")],
            "heap is not an object this workload places at run time",
        ),
        (
            vec![("arena", "sram9")],
            "the profile declares no region sram9",
        ),
        (
            vec![("arena", "sram1"), ("arena", "sram3")],
            "--place names arena twice",
        ),
    ] {
        match reference.prepare(&place, None) {
            Ok(_) => panic!("{place:?} was accepted"),
            Err(error) => assert!(error.contains(said), "{place:?}: {error}"),
        }
    }
}

/// a region the object does not declare is priced all the same, and marked, since the point of asking is to see what declaring it would buy.
#[test]
fn a_region_outside_the_declared_candidates_is_priced_and_marked() {
    let reference = Reference::new();
    let prepared = reference.prepare(&[("stack", "sram4")], None).unwrap();
    let text = text(&prepared, false);
    let what_if = text
        .split("\nwhat if\n")
        .nth(1)
        .expect("no what if section");
    assert!(
        flat(what_if).contains("stack sram4 * no requester in this region"),
        "{what_if}"
    );
    assert!(
        what_if.contains("* the object does not declare that region"),
        "{what_if}"
    );
    assert!(
        flat(what_if).contains("total at least +0 cyc, from 2 priced terms"),
        "{what_if}"
    );
}

/// the table with one object moved, which is what --against exists to notice.
#[test]
fn an_object_whose_address_moved_reports_address_drift() {
    let reference = Reference::new();
    let moved = edited_copy(
        "moved",
        &reference.table,
        "addr = 0x20002000",
        "addr = 0x20003000",
    );
    let prepared = reference.prepare(&[], Some(&moved)).unwrap();
    let drift = &prepared.drift.as_ref().unwrap().1;
    assert_eq!(drift.len(), 1, "{drift:?}");
    assert_eq!(
        (drift[0].object.as_str(), drift[0].kind),
        ("arena", DriftKind::Address)
    );
    assert_eq!(
        (drift[0].here.as_str(), drift[0].there.as_str()),
        ("0x20002000", "0x20003000")
    );
    let text = text(&prepared, false);
    assert!(
        text.contains("  arena          address       0x20002000 here, 0x20003000 there"),
        "{text}"
    );
    let toml = reference.toml(&prepared);
    assert!(toml.contains("[[drift]]\nobject = \"arena\"\nkind = \"address\"\nhere = \"0x20002000\"\nthere = \"0x20003000\"\n"), "{toml}");
}

#[test]
fn an_identical_table_reports_no_drift() {
    let reference = Reference::new();
    let prepared = reference.prepare(&[], Some(&reference.table)).unwrap();
    assert!(text(&prepared, false).contains("\n  no drift\n"));
    assert!(!reference.toml(&prepared).contains("[[drift]]"));
}

#[test]
fn an_object_missing_from_one_side_reports_which_side() {
    let reference = Reference::new();
    let table = read(&reference.table);
    let start = table
        .find("[[object]]\nname = \"tx_byte_pool_buffer\"")
        .expect("no stack block");
    let end = table[start + 1..]
        .find("[[object]]")
        .map_or(table.len(), |at| start + 1 + at);
    let without = write_temp(
        "without-stack",
        &format!("{}{}", &table[..start], &table[end..]),
    );
    let there = reference.prepare(&[], Some(&without)).unwrap();
    let kinds: Vec<_> = there
        .drift
        .as_ref()
        .unwrap()
        .1
        .iter()
        .map(|entry| (entry.object.clone(), entry.kind))
        .collect();
    assert_eq!(kinds, [("stack".to_string(), DriftKind::AbsentThere)]);
    let here = reference
        .prepare_from(&without, &reference.config, &[], Some(&reference.table))
        .unwrap();
    let kinds: Vec<_> = here
        .drift
        .as_ref()
        .unwrap()
        .1
        .iter()
        .map(|entry| (entry.object.clone(), entry.kind))
        .collect();
    assert_eq!(kinds, [("stack".to_string(), DriftKind::AbsentHere)]);
}

/// the product of the printed coefficient, rate and window, summed over the terms of one explanation line, taking the high end of a coefficient printed as a range when `high` is set and its low end otherwise.
fn product_of(line: &str, high: bool) -> f64 {
    let (left, _) = line.split_once(" = ").unwrap();
    left.split(" + ")
        .map(|term| {
            let words: Vec<&str> = term.split_whitespace().collect();
            let before = |unit: &str| -> f64 {
                let at = words
                    .iter()
                    .position(|word| *word == unit)
                    .unwrap_or_else(|| panic!("no {unit} in {term}"));
                words[at - 1].parse().unwrap()
            };
            let at = words.iter().position(|word| *word == "cyc/xact").unwrap();
            let coefficient = if !high && at >= 2 && words[at - 2] == ".." {
                words[at - 3].parse().unwrap()
            } else {
                before("cyc/xact")
            };
            coefficient * before("xact/s") * before("s")
        })
        .sum()
}

/// an explanation is only worth printing if a reader who multiplies it out gets the number on the row above.
#[test]
fn each_explanation_multiplies_out_to_the_cycles_on_its_row() {
    let reference = Reference::new();
    let text = text(&reference.prepare(&[], None).unwrap(), true);
    let lines: Vec<&str> = text.lines().collect();
    let mut checked = 0;
    for (index, line) in lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains(" cyc/xact ("))
    {
        let printed: Vec<&str> = line
            .rsplit_once(" = ")
            .unwrap()
            .1
            .split_whitespace()
            .collect();
        let cycles: f64 = printed[0].parse().unwrap();
        // a total printed as a range is low .. high, and each end has to multiply out from the matching end of every coefficient.
        let high: f64 = match printed[1] {
            ".." => printed[2].parse().unwrap(),
            _ => cycles,
        };
        assert!((product_of(line, false) - cycles).abs() <= 0.5, "{line}");
        assert!((product_of(line, true) - high).abs() <= 0.5, "{line}");
        // a candidate row prints its low end and sits right above, and a cost section row prints both ends and has its basis line between.
        let row = &lines[index.saturating_sub(2)..index];
        assert!(
            row.iter()
                .any(|above| above.contains(&format!("{cycles:+} cyc"))
                    || above.contains(&format!("{cycles:+} .. {high:+}"))),
            "{row:?} then {line}"
        );
        checked += 1;
    }
    // the arena's and the stack's SRAM3 candidates, and the inference state's data and descriptor rows in the cost section.
    assert_eq!(checked, 4, "{text}");
}

/// the stack declared at link time in SRAM3 puts two radio overlaps into the cost section, the stack's and the inference state's, and the sentence counting them agrees with its number.
#[test]
fn the_cost_section_counts_two_unpriced_overlaps_in_the_plural() {
    let reference = Reference::new();
    let config = edited_copy(
        "plural",
        &root().join("laxity.toml"),
        "movable = true\nregions = [\"sram1\", \"sram2\", \"sram3\"]\nnote",
        "region = \"sram3\"\nnote",
    );
    let prepared = reference
        .prepare_from(&reference.table, config.to_str().unwrap(), &[], None)
        .unwrap();
    let cost = text(&prepared, false);
    let cost = flat(cost.split("\ncost\n").nth(1).unwrap());
    assert!(
        cost.contains("because 2 overlaps carry no number at all"),
        "{cost}"
    );
}

/// the 88 bytes of inference state are linked into SRAM3 and no console key moves them, so an audit of inference prices them against the aggressor data there whichever regions the arena and the stack take.
#[test]
fn the_reference_audit_prices_the_inference_state_in_its_total() {
    let reference = Reference::new();
    let prepared = reference
        .prepare(&[("arena", "sram1"), ("stack", "sram1")], None)
        .unwrap();
    let document: toml::Value = toml::from_str(&reference.toml(&prepared)).unwrap();
    let terms = document.get("term").and_then(|terms| terms.as_array());
    let state = terms
        .into_iter()
        .flatten()
        .find(|term| {
            term["object"].as_str() == Some("runtime.state")
                && term["requester"].as_str() == Some("gpdma1")
                && term["endpoint"].as_str() == Some("data")
        })
        .unwrap_or_else(|| panic!("no runtime.state x gpdma1.data term in {document}"));
    assert_eq!(state["region"].as_str(), Some("sram3"), "{state}");
    assert_eq!(state["priced"].as_bool(), Some(true), "{state}");
    assert!(
        state["cycles_high"].as_integer().unwrap_or(0) > 0,
        "{state}"
    );
}

/// the quiet charges were measured by moving the arena and the stack with the 88 bytes in SRAM3 in all nine cells, and the cell with both in SRAM1 is the one that reads 0. an audit that charges SRAM3 for the bytes that never moved counts them twice.
#[test]
fn the_immovable_inference_state_adds_no_quiet_charge() {
    let reference = Reference::new();
    let prepared = reference
        .prepare(&[("arena", "sram1"), ("stack", "sram1")], None)
        .unwrap();
    let whole = text(&prepared, false);
    let quiet = flat(whole.split("\nquiet charge\n").nth(1).unwrap());
    assert!(quiet.contains("total +0 cyc"), "{quiet}");
    assert!(!quiet.contains("sram3"), "{quiet}");
}

/// the reference has no placement within its deadline while the radio's receive buffer shares SRAM3 with the inference state unmeasured, so a pass comes from a copy of the configuration without the radio.
#[test]
fn a_placement_within_the_deadline_passes() {
    let reference = Reference::new();
    let config = edited_copy(
        "no-radio",
        &root().join("laxity.toml"),
        "[[requester]]\nname = \"emw3080\"\nendpoint = \"spi dma\"\nobject = \"wifi.packet_pool\"\n",
        "",
    );
    let prepared = reference
        .prepare_from(
            &reference.table,
            config.to_str().unwrap(),
            &[("arena", "sram1"), ("stack", "sram1")],
            None,
        )
        .unwrap();
    let (line, code) = verdict(&prepared).unwrap();
    assert_eq!(code, 0, "{line}");
    assert!(
        line.starts_with(
            "deadline within, 320320 cyc of window and +256 cyc of priced cost against 5046524 cyc"
        ),
        "{line}"
    );
}

/// this placement used to pass, since the arena was priced against the one endpoint somebody had filed and the other two in SRAM3 went unmentioned. the descriptor page now has a number, and the radio's receive buffer still has none against the arena or against the inference state.
#[test]
fn an_arena_in_sram3_has_no_upper_bound_until_the_radio_is_measured() {
    let reference = Reference::new();
    let prepared = reference.prepare(&[("stack", "sram1")], None).unwrap();
    let (line, code) = verdict(&prepared).unwrap();
    assert_eq!(code, 4, "{line}");
    assert!(
        line.starts_with("deadline no upper bound, because 2 overlaps carry no number"),
        "{line}"
    );
    assert!(
        line.contains("arena at sram3 (its most expensive declared candidate)"),
        "{line}"
    );
    let text = flat(&text(&prepared, false));
    assert!(text.contains("emw3080.spi dma carries no number"), "{text}");
    assert!(
        !text.contains("gpdma1.descriptors carries no number"),
        "{text}"
    );
}

/// an overlap nobody measured cannot bring a placement back under a deadline its priced part already misses, so the answer is over and not unknown.
#[test]
fn a_priced_part_over_the_deadline_is_exceeded_whatever_else_is_unmeasured() {
    let reference = Reference::new();
    let config = edited_copy(
        "priced-over",
        Path::new(&reference.config),
        "deadline_cycles = 5046524",
        "deadline_cycles = 324000",
    );
    let prepared = reference
        .prepare_from(
            &reference.table,
            config.to_str().unwrap(),
            &[("arena", "sram3"), ("stack", "sram1")],
            None,
        )
        .unwrap();
    let (line, code) = verdict(&prepared).unwrap();
    assert_eq!(code, 3, "{line}");
}

#[test]
fn a_deadline_shorter_than_the_window_and_its_cost_fails() {
    let reference = Reference::new();
    let config = edited_copy(
        "short-deadline",
        Path::new(&reference.config),
        "deadline_cycles = 5046524",
        "deadline_cycles = 320321",
    );
    let prepared = reference
        .prepare_from(
            &reference.table,
            config.to_str().unwrap(),
            &[("stack", "sram1")],
            None,
        )
        .unwrap();
    let (line, code) = verdict(&prepared).unwrap();
    assert_eq!(code, 3, "{line}");
    assert!(line.starts_with("deadline exceeded"), "{line}");
}

/// without a --place both objects are priced at their most expensive declared candidate, SRAM3, where the radio's receive buffer meets the stack, the arena and the inference state with no number for any of them.
#[test]
fn the_reference_without_a_place_for_the_stack_has_no_upper_bound() {
    let reference = Reference::new();
    let (line, code) = verdict(&reference.prepare(&[], None).unwrap()).unwrap();
    assert_eq!(code, 4, "{line}");
    assert!(
        line.starts_with("deadline no upper bound, because 3 overlaps carry no number"),
        "{line}"
    );
    assert!(
        line.contains("stack at sram3 (its most expensive declared candidate)"),
        "{line}"
    );
}
