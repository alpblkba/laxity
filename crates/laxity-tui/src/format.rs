//! the text and colour every panel formats its values with.

use super::*;

pub(crate) fn metric_color(metric: ViewMetric, value: Option<f64>) -> Color {
    match (metric, value) {
        (_, None) => FAINT,
        (ViewMetric::Slack, Some(value)) if value < 0.0 => DANGER,
        (ViewMetric::Slack, Some(_)) => SUCCESS,
        (ViewMetric::Penalty, Some(value)) if value < 0.0 => SUCCESS,
        (ViewMetric::Penalty, Some(value)) if value > 0.0 => WARNING,
        (ViewMetric::Penalty, Some(_)) => DIM,
        (_, Some(_)) => ACCENT_ALT,
    }
}

pub(crate) fn format_range(start: u64, end: Option<u64>) -> String {
    end.map(|end| format!("[{}, {})", format_address(start), format_address(end)))
        .unwrap_or_else(|| "invalid address range".to_string())
}

pub(crate) fn placement_name(placement: Option<&Placement>, fallback_id: String) -> String {
    placement
        .and_then(|placement| placement.label.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or(fallback_id)
}

pub(crate) fn placement_label(placement: &Placement) -> String {
    placement_name(Some(placement), placement.id.to_string())
}

pub(crate) fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Baseline => "BASELINE",
        Mode::Contention => "CONTENTION",
    }
}

pub(crate) fn relation_label(relation: Relation) -> &'static str {
    match relation {
        Relation::Off => "AGGRESSOR OFF",
        Relation::SameRegion => "SAME REGION",
        Relation::CrossRegion => "CROSS REGION",
        Relation::Unknown => "RELATION UNKNOWN",
    }
}

pub(crate) fn relation_message(relation: Relation) -> &'static str {
    match relation {
        Relation::Off => "REQUESTER OFF · BASELINE CELL",
        Relation::SameRegion => "SAME REGION · SHARED MEMORY TARGET",
        Relation::CrossRegion => "CROSS REGION · DISTINCT TARGETS / SHARED PATH POSSIBLE",
        Relation::Unknown => "RELATION UNKNOWN · METADATA INCOMPLETE",
    }
}

pub(crate) fn relation_color(relation: Relation) -> Color {
    match relation {
        Relation::Off => SUCCESS,
        Relation::SameRegion => DANGER,
        Relation::CrossRegion => ACCENT_ALT,
        Relation::Unknown => WARNING,
    }
}

pub(crate) fn activity_label(activity: Activity) -> &'static str {
    match activity {
        Activity::Inactive => "idle",
        Activity::Workload => "WORKLOAD",
        Activity::Requester => "REQUESTER",
        Activity::Collision => "WORKLOAD + REQUESTER",
    }
}

pub(crate) fn region_activity_label(region: &MemoryRegionState) -> String {
    match region
        .active_placement
        .as_ref()
        .filter(|arena| arena.id != region.placement.id)
    {
        Some(arena) => format!(
            "{} · {}",
            activity_label(region.activity),
            placement_label(arena)
        ),
        None => activity_label(region.activity).to_string(),
    }
}

pub(crate) fn activity_color(activity: Activity) -> Color {
    match activity {
        Activity::Inactive => DIM,
        Activity::Workload => ACCENT,
        Activity::Requester => WARNING,
        Activity::Collision => DANGER,
    }
}

pub(crate) fn aggressor_index_label(state: &ExperimentState) -> String {
    state
        .aggressor_index
        .map(|index| format!("index {index}"))
        .unwrap_or_else(|| "index unavailable".to_string())
}

pub(crate) fn arena_range(placement: &Placement) -> String {
    placement
        .range
        .end()
        .map(|end| {
            format!(
                "[{}, {})",
                format_address(placement.range.start),
                format_address(end)
            )
        })
        .unwrap_or_else(|| "invalid address range".to_string())
}

pub(crate) fn format_address(address: u64) -> String {
    format!("0x{address:08x}")
}

pub(crate) fn format_arena_size(bytes: u64) -> String {
    format!("{} B", comma(bytes))
}

pub(crate) fn format_cycle_time(cycles: u64, clock_hz: Option<u32>) -> String {
    match clock_hz {
        Some(clock) => format!(
            "{} cyc · {:.3} ms",
            comma(cycles),
            cycles as f64 * 1000.0 / clock as f64
        ),
        None => format!("{} cyc", comma(cycles)),
    }
}

pub(crate) fn optional_cycles(cycles: Option<u64>) -> String {
    cycles.map(comma).unwrap_or_else(|| "waiting".to_string())
}

pub(crate) fn format_penalty(penalty: Penalty) -> String {
    let cycles = format_signed(penalty.cycles);
    match penalty.percent {
        Some(percent) => format!("{cycles} cyc / {percent:+.2}%"),
        None => format!("{cycles} cyc / percent unavailable"),
    }
}

pub(crate) fn format_signed(value: i64) -> String {
    if value >= 0 {
        format!("+{}", comma(value as u64))
    } else {
        format!("-{}", comma(value.unsigned_abs()))
    }
}

pub(crate) fn penalty_color(penalty: Option<Penalty>) -> Color {
    match penalty.map(|penalty| penalty.cycles) {
        Some(cycles) if cycles > 0 => WARNING,
        Some(cycles) if cycles < 0 => SUCCESS,
        _ => DIM,
    }
}

pub(crate) fn comparison_change(mode: Mode, stats: &PlacementStats, lowest: Option<u64>) -> String {
    let penalty = match mode {
        Mode::Baseline => stats
            .p50()
            .zip(lowest)
            .map(|(median, base)| Penalty::between(median, base)),
        Mode::Contention => stats.penalty,
    };
    penalty
        .map(format_penalty)
        .unwrap_or_else(|| "waiting".to_string())
}

/// keep both ends of a long name around three dots, which is the convention crates/laxity-elf/examples/objects.rs and the audit report already use, so all three truncate the same way.
pub(crate) fn truncate_middle(text: &str, width: usize) -> String {
    if text.len() <= width || width < 5 {
        return text.to_string();
    }
    let left = (width - 3) / 2;
    let right = text.len() - (width - 3 - left);
    format!("{}...{}", &text[..left], &text[right..])
}

pub(crate) fn age(instant: Option<Instant>, now: Instant) -> String {
    match instant {
        Some(instant) => {
            let elapsed = now.duration_since(instant).as_secs_f32();
            if elapsed < 10.0 {
                format!("{elapsed:.1}s")
            } else {
                format!("{elapsed:.0}s")
            }
        }
        None => "never".to_string(),
    }
}

pub(crate) fn format_rate(bytes_per_second: f64) -> String {
    format!("{}/s", format_bytes(bytes_per_second.round() as u64))
}

pub(crate) fn fit_header_pair(source: &str, record: &str, width: usize) -> (String, String) {
    let separator_width = Span::raw(RECORD_SEPARATOR).width();
    let label_width = width.saturating_sub(separator_width);
    let source_width = Span::raw(source).width();
    let record_width = Span::raw(record).width();
    if source_width + record_width <= label_width {
        return (source.to_string(), record.to_string());
    }

    let record_budget = record_width.min(label_width / 2);
    let source_budget = label_width.saturating_sub(record_budget);
    (
        elide_middle(source, source_budget),
        elide_middle(record, record_budget),
    )
}

pub(crate) fn fit_status_labels(
    source: &str,
    profile: Option<&str>,
    record: &str,
    width: usize,
) -> (String, Option<String>, String) {
    let Some(profile) = profile else {
        let (source, record) = fit_header_pair(source, record, width);
        return (source, None, record);
    };

    let fixed_width = Span::raw(PROFILE_SEPARATOR).width()
        + Span::raw(SIMULATED_SEPARATOR).width()
        + Span::raw(SIMULATED_LABEL).width()
        + Span::raw(SIMULATED_RECORD_SEPARATOR).width();
    let label_width = width.saturating_sub(fixed_width);
    let source_width = Span::raw(source).width();
    let profile_width = Span::raw(profile).width();
    let record_width = Span::raw(record).width();
    let mut remaining = label_width;
    let mut source_budget = source_width.min(3).min(remaining);
    remaining -= source_budget;
    let mut profile_budget = profile_width.min(3).min(remaining);
    remaining -= profile_budget;
    let mut record_budget = record_width.min(3).min(remaining);
    remaining -= record_budget;

    for (budget, wanted) in [
        (&mut profile_budget, profile_width),
        (&mut source_budget, source_width),
        (&mut record_budget, record_width),
    ] {
        let extra = wanted.saturating_sub(*budget).min(remaining);
        *budget += extra;
        remaining -= extra;
    }

    (
        elide_middle(source, source_budget),
        Some(elide_middle(profile, profile_budget)),
        elide_middle(record, record_budget),
    )
}

pub(crate) fn elide_middle(value: &str, width: usize) -> String {
    if Span::raw(value).width() <= width {
        return value.to_string();
    }
    if width == 0 {
        return String::new();
    }
    if width == 1 {
        return "…".to_string();
    }

    let left_budget = (width - 1) / 2;
    let right_budget = width - 1 - left_budget;
    let mut left = String::new();
    for character in value.chars() {
        let mut candidate = left.clone();
        candidate.push(character);
        if Span::raw(&candidate).width() > left_budget {
            break;
        }
        left.push(character);
    }

    let mut right = String::new();
    for character in value.chars().rev() {
        let mut candidate = String::with_capacity(right.len() + character.len_utf8());
        candidate.push(character);
        candidate.push_str(&right);
        if Span::raw(&candidate).width() > right_budget {
            break;
        }
        right = candidate;
    }
    format!("{left}…{right}")
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MiB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub(crate) fn comma(value: u64) -> String {
    let raw = value.to_string();
    let mut out = String::with_capacity(raw.len() + raw.len() / 3);
    for (index, character) in raw.chars().enumerate() {
        if index > 0 && (raw.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(character);
    }
    out
}

pub(crate) fn region_color(index: usize) -> Color {
    match index % 5 {
        0 => ACCENT,
        1 => ACCENT_ALT,
        2 => WARNING,
        3 => SUCCESS,
        4 => Color::Rgb(174, 154, 214),
        _ => FG,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_pair_bounds_two_long_labels() {
        let width = 48;
        let (source, record) = fit_header_pair(
            "serial /a/very/long/device/path/cu.usbmodem21303 · 921600 8N1",
            "/a/very/long/capture/path/telemetry.bin",
            width,
        );

        assert!(source.contains('…'));
        assert!(record.contains('…'));
        assert!(
            Span::raw(&source).width()
                + Span::raw(RECORD_SEPARATOR).width()
                + Span::raw(&record).width()
                <= width
        );
    }

    #[test]
    fn metric_colors_treat_negative_slack_as_a_miss() {
        assert_eq!(metric_color(ViewMetric::Slack, Some(-1.0)), DANGER);
        assert_eq!(metric_color(ViewMetric::Slack, Some(1.0)), SUCCESS);
        assert_eq!(metric_color(ViewMetric::Penalty, Some(-1.0)), SUCCESS);
        assert_eq!(metric_color(ViewMetric::Penalty, Some(1.0)), WARNING);
        assert_eq!(metric_color(ViewMetric::P50, None), FAINT);
    }
}
