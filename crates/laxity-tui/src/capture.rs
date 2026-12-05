//! capture files: where a live session records to.

use super::*;

/// where a live session records when it is not told where, relative to the directory it was launched from.
pub(crate) const RECORDINGS: &str = "recordings";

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

pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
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
