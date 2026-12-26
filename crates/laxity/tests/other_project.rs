//! laxity audit pointed at a project that is not this repository, which is where a pass that was never earned does harm.
//!
//! every project here is written into a temporary directory against the shipped profile. the shipped characterisation names the reference application's own objects and requesters, so these projects are also the check that it stays usable beside a declaration it was not written for.

use std::path::{Path, PathBuf};
use std::process::Command;

/// the profile's third region, where every object and requester below sits unless a test moves it.
const TABLE: &str = "schema_version = 1\nplatform = \"stm32u585\"\n\n[[object]]\nname = \"fb\"\naddr = 0x20040000\nbytes = 200000\nsection = \".bss\"\nregion_ids = [\"sram3\"]\nstart_region = \"sram3\"\n";

const WORKLOAD: &str = "\n[workload.render]\nwindow_cycles = 1000000\ndeadline_cycles = 2666666\n\n[[object]]\nworkload = \"render\"\nname = \"framebuffer\"\nsymbol = \"fb\"\n";

const DMA2D: &str = "\n[[requester]]\nname = \"dma2d\"\nendpoint = \"output\"\nregion = \"sram3\"\ntransactions_per_second = 6900000\n";

struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn project(slug: &str, body: &str) -> Project {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .canonicalize()
        .unwrap();
    let dir = std::env::temp_dir().join(format!("laxity-other-{slug}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("objects.toml"), TABLE).unwrap();
    std::fs::write(
        dir.join("laxity.toml"),
        format!(
            "schema_version = 1\nplatform = \"stm32u585\"\nobject_table = \"objects.toml\"\nprofile = \"{0}/profiles/stm32u585.toml\"\ncharacterisation = \"{0}/profiles/stm32u585.characterisation.toml\"\n{body}",
            root.display()
        ),
    )
    .unwrap();
    Project(dir)
}

/// the exit code and everything printed, on one line so that a wrapped sentence can be searched for.
fn audit(project: &Project, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_laxity"))
        .arg("audit")
        .args(args)
        .current_dir(&project.0)
        .output()
        .expect("the laxity binary runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (
        out.status.code(),
        text.split_whitespace().collect::<Vec<_>>().join(" "),
    )
}

/// a requester nobody has measured shares the object's bank, and the characterisation carries no row for it, so the absence of a row must not read as the absence of a cost.
#[test]
fn an_overlap_with_no_row_in_the_characterisation_leaves_no_upper_bound() {
    let project = project("unmeasured", &format!("{WORKLOAD}{DMA2D}"));
    let (code, text) = audit(&project, &["--check-deadline"]);
    assert_eq!(code, Some(4), "{text}");
    assert!(text.contains("framebuffer x dma2d.output"), "{text}");
    assert!(
        text.contains(
            "laxity characterise --object framebuffer --requester dma2d --endpoint output"
        ),
        "{text}"
    );
}

#[test]
fn the_only_declared_workload_is_the_one_audited_whatever_it_is_called() {
    let project = project("name", &format!("{WORKLOAD}{DMA2D}"));
    let (_, text) = audit(&project, &[]);
    assert!(
        text.contains("workload render, window 1000000 cycles"),
        "{text}"
    );
    assert!(!text.contains("no laxity.toml was given"), "{text}");
}

#[test]
fn two_declared_workloads_need_a_name_and_an_unknown_name_is_refused() {
    let two = format!("{WORKLOAD}{DMA2D}\n[workload.audio]\nwindow_cycles = 5000\n");
    let project = project("two", &two);
    let (code, text) = audit(&project, &[]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("audio, render"), "{text}");
    assert!(text.contains("--workload"), "{text}");
    let (code, text) = audit(&project, &["--workload", "render"]);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("workload render"), "{text}");
    let (code, text) = audit(&project, &["--workload", "video"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("video"), "{text}");
}

/// a window nobody declared would put a number of this tool's own behind the application's name.
#[test]
fn a_workload_with_no_window_is_refused() {
    let project = project("window", &WORKLOAD.replace("window_cycles = 1000000\n", ""));
    let (code, text) = audit(&project, &[]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("window_cycles"), "{text}");
}

/// an object the binary does not carry was not checked, and a deadline passes only on what was checked.
#[test]
fn an_object_that_is_not_in_the_source_leaves_no_upper_bound() {
    let project = project(
        "absent",
        &WORKLOAD.replace("symbol = \"fb\"", "symbol = \"not_there\""),
    );
    let (code, text) = audit(&project, &["--check-deadline"]);
    assert_eq!(code, Some(4), "{text}");
    assert!(text.contains("framebuffer is not placed"), "{text}");
}

/// a requester the declaration does not place is left out of the model, so what it costs is unknown rather than nothing.
#[test]
fn a_requester_that_is_left_out_leaves_no_upper_bound() {
    let project = project(
        "left-out",
        &format!("{WORKLOAD}{}", DMA2D.replace("region = \"sram3\"\n", "")),
    );
    let (code, text) = audit(&project, &["--check-deadline"]);
    assert_eq!(code, Some(4), "{text}");
    assert!(text.contains("1 requester is left out"), "{text}");
}

/// the coefficients of the reference application attach to nothing here, and that is listed and not an error.
#[test]
fn a_coefficient_for_a_requester_this_project_does_not_declare_is_listed_and_not_refused() {
    let stack = "\n[[object]]\nworkload = \"render\"\nname = \"stack\"\nsymbol = \"fb\"\n";
    let project = project("listed", &format!("{WORKLOAD}{stack}{DMA2D}"));
    let (code, text) = audit(&project, &[]);
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains("stack x emw3080.spi dma, and no requester here is emw3080.spi dma"),
        "{text}"
    );
}

/// a coefficient carries no victim of its own, so another workload's object that happens to be called stack is priced from the reference application's stack. the quiet charges do name theirs, and none of them is this workload.
#[test]
fn a_coefficient_measured_on_another_workload_is_not_a_bound_on_this_one() {
    let stack = "\n[[object]]\nworkload = \"render\"\nname = \"stack\"\nsymbol = \"fb\"\n";
    let gpdma1 = DMA2D.replace("dma2d", "gpdma1").replace("output", "data");
    let workload = WORKLOAD.split("\n[[object]]").next().unwrap();
    let project = project("victim", &format!("{workload}{stack}{gpdma1}"));
    let (code, text) = audit(&project, &["--check-deadline"]);
    assert_eq!(code, Some(4), "{text}");
    assert!(
        text.contains("the priced coefficients were measured on inference and not on render"),
        "{text}"
    );
}

/// with nothing left out and nothing competing, the window alone decides, and that is a pass this audit can stand behind.
#[test]
fn an_object_alone_in_its_bank_passes_on_its_window() {
    let project = project(
        "alone",
        &format!("{WORKLOAD}{}", DMA2D.replace("sram3", "sram1")),
    );
    let (code, text) = audit(&project, &["--check-deadline"]);
    assert_eq!(code, Some(0), "{text}");
}

/// an object made of two symbols with one of them missing was priced at the half that was found.
#[test]
fn an_object_that_is_only_partly_in_the_source_leaves_no_upper_bound() {
    let project = project(
        "partly",
        &WORKLOAD.replace("symbol = \"fb\"", "symbols = [\"fb\", \"not_there\"]"),
    );
    let (code, text) = audit(&project, &["--check-deadline"]);
    assert_eq!(code, Some(4), "{text}");
    assert!(text.contains("framebuffer is only partly placed"), "{text}");
}

/// regions priced against a map that is not this project's say nothing about its deadline.
#[test]
fn a_profile_for_another_platform_leaves_no_upper_bound() {
    let project = project("platform", WORKLOAD);
    let path = project.0.join("laxity.toml");
    let declared = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        declared.replacen("platform = \"stm32u585\"", "platform = \"another\"", 1),
    )
    .unwrap();
    let (code, text) = audit(&project, &["--check-deadline"]);
    assert_eq!(code, Some(4), "{text}");
    assert!(
        text.contains("the profile may be for another part"),
        "{text}"
    );
}

/// a workload whose objects are declared under a misspelled name has none, and an audit of nothing used to pass.
#[test]
fn a_workload_with_no_object_leaves_no_upper_bound() {
    let project = project(
        "nothing",
        &WORKLOAD.replace("workload = \"render\"", "workload = \"rendr\""),
    );
    let (code, text) = audit(&project, &["--check-deadline"]);
    assert_eq!(code, Some(4), "{text}");
    assert!(text.contains("no object is declared for render"), "{text}");
}

/// a negative rate is a cost below nothing, which would buy back time against the deadline.
#[test]
fn a_rate_that_is_not_a_rate_is_refused() {
    for rate in ["-6900000", "nan", "inf"] {
        let project = project(
            &format!("rate{rate}"),
            &format!("{WORKLOAD}{}", DMA2D.replace("6900000", rate)),
        );
        let (code, text) = audit(&project, &["--check-deadline"]);
        assert_eq!(code, Some(1), "{text}");
        assert!(text.contains("dma2d.output"), "{text}");
    }
}
