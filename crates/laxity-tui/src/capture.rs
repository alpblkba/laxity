//! capture files: where a live session records to and how a recorded one is read back.

use super::*;

/// one reading of the board, for a caller that wants the records rather than a screen.
pub struct Capture {
    pub metadata: telemetry::Metadata,
    pub records: Vec<telemetry::LxRecord>,
    pub stats: telemetry::Stats,
}

/// what the parser made of a recorded stream.
///
/// this exists so that a measurement and this viewer read one wire format through one parser. it is the same TelemetryState the screen feeds, so a frame this accepts is a frame the screen would have accepted, and nothing here re-implements the framing, the CRC or the record layout.
pub fn records(bytes: &[u8]) -> Result<Capture, String> {
    let mut state = telemetry::TelemetryState::default();
    let mut records = Vec::new();
    let mut metadata = None;
    for delta in [state.feed(bytes), state.finish()] {
        for event in delta.events {
            match event {
                telemetry::LxEvent::Header(header) => {
                    if metadata.is_none() {
                        metadata = Some(header.metadata);
                    }
                }
                telemetry::LxEvent::Record(record) => records.push(record),
            }
        }
    }
    let metadata = metadata.ok_or_else(|| {
        "the capture carries no header frame, so the clock its cycles are counted on is unknown"
            .to_string()
    })?;
    Ok(Capture {
        metadata,
        records,
        stats: state.stats,
    })
}

/// where a live session records when it is not told where, relative to the directory it was launched from.
const RECORDINGS: &str = "recordings";

pub(crate) fn next_record_path() -> PathBuf {
    let plain = Path::new(RECORDINGS).join("telemetry.bin");
    if !plain.exists() {
        return plain;
    }

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    for suffix in 0..u16::MAX {
        let name = if suffix == 0 {
            format!("telemetry-{timestamp}.bin")
        } else {
            format!("telemetry-{timestamp}-{suffix}.bin")
        };
        let path = Path::new(RECORDINGS).join(name);
        if !path.exists() {
            return path;
        }
    }
    Path::new(RECORDINGS).join(format!("telemetry-{timestamp}-full.bin"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a live session records beside the others in recordings/ rather than in whatever directory it was launched from.
    #[test]
    fn a_live_recording_goes_into_the_recordings_directory() {
        let path = next_record_path();
        assert_eq!(path.parent(), Some(Path::new("recordings")), "{path:?}");
    }
}
