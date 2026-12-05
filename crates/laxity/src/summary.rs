//! laxity summary: the lines tools/telemetry_parse.py prints for a capture, read through the Rust parser so that reading one links no viewer.
//!
//! the two readers are independent implementations of one wire format, and tools/host-tests/summary_matches_parser.py holds them to the same output. the one difference is the cell label: the high byte of aggressor_idx is a footprint index on the arena cross path and a sweep point on the stress path, the record does not say which, so this prints the byte as an index rather than turning it into a size.

use laxity_telemetry::telemetry::{
    LxEvent, LxPlacement, LxRecord, Metadata, Stats, TelemetryState, PLACEMENT_ALT_ADDR,
    PLACEMENT_CONTROL,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::{fs, io};

const USAGE: &str =
    "usage: laxity summary PATH, where PATH is a telemetry file or a capture directory holding telemetry.bin";

pub fn check(rest: &[String]) -> Result<String, String> {
    match rest {
        [_] => Ok("one path, unopened".to_string()),
        _ => Err(USAGE.to_string()),
    }
}

/// the summary text, and the message to print after it when the stream carried no header frame.
pub fn run(rest: &[String]) -> Result<(String, Option<String>), String> {
    let [path] = rest else {
        return Err(USAGE.to_string());
    };
    let path = Path::new(path);
    let dir = path.is_dir().then_some(path);
    let stream = dir.map_or_else(|| path.to_path_buf(), |dir| dir.join("telemetry.bin"));
    let bytes = fs::read(&stream)
        .map_err(|error| format!("could not read {}: {error}", stream.display()))?;

    let mut state = TelemetryState::default();
    let mut records = Vec::new();
    for delta in [state.feed(&bytes), state.finish()] {
        records.extend(delta.events.into_iter().filter_map(|event| match event {
            LxEvent::Record(record) => Some(record),
            LxEvent::Header(_) => None,
        }));
    }
    // the parser keeps the last header, as telemetry_parse.py does, so the metadata and the region names are the ones the stream ended on.
    let header = state.latest_header.as_ref();
    let mut text = lines(
        header.map(|header| &header.metadata),
        header.map_or(&[][..], |header| &header.placements),
        &records,
        &state.stats,
    );

    if let Some(dir) = dir {
        for (name, file) in [("build", "build.txt"), ("stress", "stress.txt")] {
            let file = dir.join(file);
            match fs::read_to_string(&file) {
                Ok(content) => text += &capture_lines(name, &content),
                // only the stress path files a stress.txt, so a capture without one is an arena cross capture and not a damaged one.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("could not read {}: {error}", file.display())),
            }
        }
    }
    let refusal = header
        .is_none()
        .then(|| format!("no valid header frame in {}", stream.display()));
    Ok((text, refusal))
}

fn lines(
    metadata: Option<&Metadata>,
    placements: &[LxPlacement],
    records: &[LxRecord],
    stats: &Stats,
) -> String {
    let mut out = String::new();
    if let Some(meta) = metadata {
        // the key names are telemetry_parse.py's, which calls the placement count n_regions.
        let mut keys = vec![
            ("version", meta.version.to_string()),
            ("clock_hz", meta.clock_hz.to_string()),
            ("cyccnt_hz", meta.cyccnt_hz.to_string()),
            ("seq_next", meta.seq_next.to_string()),
            ("stall_available", flag_of(meta.stall_available)),
            ("stall_populated", flag_of(meta.stall_populated)),
            ("n_regions", meta.n_placements.to_string()),
            ("n_models", meta.n_models.to_string()),
            ("record_size", meta.record_size.to_string()),
        ];
        if meta.simulated {
            keys.push(("origin", "simulated".to_string()));
        }
        for (key, value) in [
            ("null_read_median", meta.null_read_median),
            ("null_read_p99", meta.null_read_p99),
            ("null_push_median", meta.null_push_median),
            ("null_push_p99", meta.null_push_p99),
            ("null_n", meta.null_n.map(u32::from)),
        ] {
            if let Some(value) = value {
                keys.push((key, value.to_string()));
            }
        }
        keys.sort();
        for (key, value) in keys {
            out += &format!("{key}={value}\n");
        }
    }
    // the eleven counters telemetry_parse.py keeps, in its sorted order. accepted_frames belongs to the viewer's headless block, whose set and order are its own.
    for (key, value) in [
        ("batch_frames", stats.batch_frames),
        ("crc_rejections", stats.crc_rejections),
        ("dropped", u64::from(stats.dropped)),
        ("false_sync", stats.false_sync),
        ("frames", stats.frames),
        ("gaps", stats.gaps),
        ("header_frames", stats.header_frames),
        ("records", stats.records),
        ("records_before_header", stats.records_before_header),
        ("skipped_bytes", stats.skipped_bytes),
        ("wrapped", stats.wrapped),
    ] {
        out += &format!("{key}={value}\n");
    }

    // a later placement entry with the same id replaces an earlier one, as the Python dictionary does.
    let info = |id: u8| placements.iter().rev().find(|placement| placement.id == id);
    let label = |id: u8| match info(id) {
        Some(placement) if !placement.name.is_empty() => placement.name.clone(),
        _ => format!("id{id}"),
    };

    let mut by_region: BTreeMap<u8, Vec<u32>> = BTreeMap::new();
    for record in records {
        by_region
            .entry(record.placement_id)
            .or_default()
            .push(record.exec_cyc);
    }
    // two ids with one name share a label, and the later one's figures take the earlier one's place, which is what keying a dictionary by the label does.
    let mut regions: Vec<(String, String)> = Vec::new();
    for (&id, values) in &by_region {
        let name = label(id);
        let has = |bit: u8| flag_of(info(id).is_some_and(|p| p.flags & bit != 0));
        let address = info(id).map_or(String::new(), |p| format!("0x{:08x}", p.arena_addr));
        let [n, min, median, p99, max] = spread(values);
        let block: String = [
            ("id", id.to_string()),
            ("n", n),
            ("min", min),
            ("median", median),
            ("p99", p99),
            ("max", max),
            ("control", has(PLACEMENT_CONTROL)),
            ("alt_addr", has(PLACEMENT_ALT_ADDR)),
            ("arena_addr", address),
        ]
        .iter()
        .map(|(key, value)| format!("region.{name}.{key}={value}\n"))
        .collect();
        match regions.iter_mut().find(|(seen, _)| *seen == name) {
            Some(slot) => slot.1 = block,
            None => regions.push((name, block)),
        }
    }
    for (_, block) in regions {
        out += &block;
    }

    let mut cells: BTreeMap<(String, String), Vec<&LxRecord>> = BTreeMap::new();
    for record in records {
        cells
            .entry((label(record.placement_id), aggressor(record.aggressor_idx)))
            .or_default()
            .push(record);
    }
    for ((arena, aggr), recs) in &cells {
        let values: Vec<u32> = recs.iter().map(|record| record.exec_cyc).collect();
        let [n, min, median, p99, max] = spread(&values);
        // a channel that never started leaves the same timing as one that caused no contention, so the progress counter travels with the cell.
        let advanced = recs[recs.len() - 1].aggr_progress > recs[0].aggr_progress;
        for (key, value) in [
            ("n", n),
            ("min", min),
            ("median", median),
            ("p99", p99),
            ("max", max),
            ("xfer_advanced", flag_of(advanced)),
        ] {
            out += &format!("cell.{arena}.{aggr}.{key}={value}\n");
        }
    }
    out
}

fn flag_of(value: bool) -> String {
    u8::from(value).to_string()
}

/// the cell's aggressor as the record carries it: off when the low byte is zero, and otherwise the region in the low byte with the high byte as a raw index.
fn aggressor(aggressor_idx: u16) -> String {
    let (region, index) = (aggressor_idx & 0xff, aggressor_idx >> 8);
    if region == 0 {
        "off".to_string()
    } else {
        format!("r{region}-i{index}")
    }
}

/// n, min, median, p99 and max of a non-empty window, with the median and p99 taken as the firmware takes them, the sorted element at n / 2 and at n * 99 / 100.
fn spread(values: &[u32]) -> [String; 5] {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let n = sorted.len();
    [
        n.to_string(),
        sorted[0].to_string(),
        sorted[n / 2].to_string(),
        sorted[n * 99 / 100].to_string(),
        sorted[n - 1].to_string(),
    ]
}

fn capture_lines(file: &str, content: &str) -> String {
    content
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| format!("capture.{file}.{key}={value}\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn record(placement_id: u8, aggressor_idx: u16, exec_cyc: u32, aggr_progress: u32) -> LxRecord {
        LxRecord {
            seq: 0,
            release_cyc: 0,
            exec_cyc,
            cpu_cyc: 0,
            stall_cyc: 0,
            model_id: 0,
            placement_id,
            flags: 0,
            aggressor_idx,
            audio_halves: 0,
            aggr_progress,
        }
    }

    fn placement(id: u8, name: &str) -> LxPlacement {
        LxPlacement {
            id,
            flags: 0,
            name: name.to_string(),
            rel_cost: 0,
            arena_addr: 0x2000_0000,
            arena_size: 0,
        }
    }

    fn cell_lines(text: &str) -> Vec<&str> {
        text.lines()
            .filter(|line| line.starts_with("cell."))
            .collect()
    }

    #[test]
    fn two_cells_print_two_blocks_with_the_firmware_median_and_p99() {
        let records = [
            record(1, 0, 40, 0),
            record(1, 0, 10, 0),
            record(1, 0, 30, 0),
            record(1, 0, 20, 0),
            record(1, 0x0102, 7, 1),
            record(1, 0x0102, 5, 2),
            record(1, 0x0102, 9, 3),
        ];
        let text = lines(None, &[placement(1, "SRAM1")], &records, &Stats::default());
        // the firmware takes the element at n / 2 and at n * 99 / 100 of the sorted window, so four values give the third and the fourth rather than an interpolated middle.
        assert_eq!(
            cell_lines(&text),
            [
                "cell.SRAM1.off.n=4",
                "cell.SRAM1.off.min=10",
                "cell.SRAM1.off.median=30",
                "cell.SRAM1.off.p99=40",
                "cell.SRAM1.off.max=40",
                "cell.SRAM1.off.xfer_advanced=0",
                "cell.SRAM1.r2-i1.n=3",
                "cell.SRAM1.r2-i1.min=5",
                "cell.SRAM1.r2-i1.median=7",
                "cell.SRAM1.r2-i1.p99=9",
                "cell.SRAM1.r2-i1.max=9",
                "cell.SRAM1.r2-i1.xfer_advanced=1",
            ]
        );
    }

    #[test]
    fn high_bytes_one_four_and_five_under_one_region_stay_three_cells() {
        let records = [
            record(2, 0x0103, 100, 0),
            record(2, 0x0403, 200, 0),
            record(2, 0x0503, 300, 0),
        ];
        let text = lines(None, &[placement(2, "SRAM2")], &records, &Stats::default());
        let labels: Vec<&str> = cell_lines(&text)
            .into_iter()
            .filter(|line| line.ends_with(".n=1"))
            .collect();
        assert_eq!(
            labels,
            [
                "cell.SRAM2.r3-i1.n=1",
                "cell.SRAM2.r3-i4.n=1",
                "cell.SRAM2.r3-i5.n=1"
            ]
        );
    }

    #[test]
    fn a_cell_whose_progress_counter_never_advances_says_so() {
        let records = [record(1, 0x0101, 10, 77), record(1, 0x0101, 11, 77)];
        let text = lines(None, &[placement(1, "SRAM1")], &records, &Stats::default());
        assert!(
            text.contains("cell.SRAM1.r1-i1.xfer_advanced=0\n"),
            "{text}"
        );
    }

    #[test]
    fn a_directory_prints_build_and_stress_lines_in_file_order() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("laxity-summary-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("telemetry.bin"), b"").unwrap();
        fs::write(dir.join("build.txt"), "opt=-O0\nboard=B-U585I-IOT02A\n").unwrap();
        fs::write(dir.join("stress.txt"), "sweep=bw\ncampaign=x\nhz=200000 \n").unwrap();
        let (text, refusal) = run(&[dir.to_string_lossy().into_owned()]).unwrap();
        let tail: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("capture."))
            .collect();
        assert_eq!(
            tail,
            [
                "capture.build.opt=-O0",
                "capture.build.board=B-U585I-IOT02A",
                "capture.stress.sweep=bw",
                "capture.stress.campaign=x",
                "capture.stress.hz=200000 ",
            ]
        );
        // an empty stream has no header frame, which is the parser's refusal.
        assert_eq!(
            refusal,
            Some(format!(
                "no valid header frame in {}",
                dir.join("telemetry.bin").display()
            ))
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
