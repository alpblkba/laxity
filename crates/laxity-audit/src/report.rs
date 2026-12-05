//! the audit as a TOML document, for a script or a paper that reads the numbers rather than the prose.
//!
//! it is a second rendering of the result the text form prints and not a second computation: everything here is read out of the same `Prepared` the text renderer reads, and a test holds every number in the reference document to the text of the same audit. something the text shows as unknown is left out and named by a status key, never written as 0.

use crate::render::{contention_of, rate_of, Contention, Prepared, Sum};
use crate::{Diagnostic, Drift, Objects};
use laxity_core::application::SymbolKind;
use laxity_core::characterisation::Basis;
use serde::Serialize;
use std::path::Path;

/// the two paths the audit read that `Prepared` does not carry, as the caller resolved them.
pub struct Paths<'a> {
    pub profile: &'a Path,
    pub characterisation: &'a Path,
}

#[derive(Serialize)]
struct Report {
    report_version: u32,
    inputs: Inputs,
    workload: WorkloadOut,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    object: Vec<ObjectOut>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    term: Vec<TermOut>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    candidate: Vec<CandidateOut>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    diagnostic: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    drift: Vec<Drift>,
    total: Total,
}

#[derive(Serialize)]
struct Inputs {
    #[serde(skip_serializing_if = "Option::is_none")]
    config: Option<String>,
    profile: String,
    characterisation: String,
    placement_source: &'static str,
    placement_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    audited_image: Option<String>,
}

#[derive(Serialize)]
struct WorkloadOut {
    name: String,
    clock_hz: u64,
    window_cyc: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    deadline_cyc: Option<u64>,
}

#[derive(Serialize)]
struct ObjectOut {
    name: String,
    placed: &'static str,
    symbols: Vec<String>,
    regions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size_from: Option<&'static str>,
    /// written as the text form writes it, in hexadecimal, so that the number reads the same in both.
    #[serde(skip_serializing_if = "Option::is_none")]
    address: Option<String>,
}

#[derive(Serialize)]
struct TermOut {
    object: String,
    requester: String,
    endpoint: String,
    region: String,
    basis: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    minimum: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    maximum: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    campaign: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rate_per_s: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    xacts: Option<i64>,
    priced: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    cycles_low: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cycles_high: Option<i64>,
}

#[derive(Serialize)]
struct CandidateOut {
    object: String,
    region: String,
    declared: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    chosen: Option<bool>,
    contention: Contention,
    #[serde(skip_serializing_if = "Option::is_none")]
    contention_low: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    contention_high: Option<i64>,
    unpriced: usize,
    quiet: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    quiet_cyc: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quiet_campaign: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quiet_image: Option<String>,
}

#[derive(Serialize)]
struct Total {
    state: &'static str,
    priced_terms: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    cycles_low: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cycles_high: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    deadline_share_percent: Option<f64>,
}

/// cycles as the text form prints them, which is rounded by the formatter, so that the two cannot round one value two ways. a negative value stays negative here, so that the check in render refuses it rather than this dropping it.
fn cyc(value: f64) -> Option<i64> {
    format!("{value:.0}").parse().ok()
}

/// a path relative to the directory holding laxity.toml when it lies inside it, so that the document reads the same on every clone.
fn relative(path: &Path, base: Option<&Path>) -> String {
    base.and_then(|base| path.strip_prefix(base).ok())
        .unwrap_or(path)
        .display()
        .to_string()
}

/// the TOML form of the audit `prepared` holds.
pub fn render(prepared: &Prepared, paths: &Paths) -> Result<String, String> {
    let (audit, source, profile) = (&prepared.audit, prepared.source, prepared.profile);
    let work = &prepared.declared.workload;
    let config = prepared.config.map(Path::new);
    let base = config.and_then(Path::parent);
    let region = |id: u8| crate::region_label(&profile.regions, id);

    let inputs = Inputs {
        config: config.map(|path| relative(path, base)),
        profile: relative(paths.profile, base),
        characterisation: relative(paths.characterisation, base),
        placement_source: match source {
            Objects::Elf(_) => "elf",
            Objects::Table(_) => "object_table",
        },
        placement_path: relative(source.path(), base),
        audited_image: audit.provenance.audited_image.clone(),
    };

    let object = work
        .objects
        .iter()
        .map(|spec| {
            let linked = audit
                .placements
                .iter()
                .find(|placed| placed.object.name == spec.name);
            let runtime = audit
                .runtime_placed
                .iter()
                .find(|object| object.name == spec.name);
            let (placed, regions, size_bytes, address) = match (linked, runtime) {
                (Some(placed), _) => (
                    "link",
                    placed.regions(&profile.regions),
                    Some(placed.object.bytes),
                    Some(format!("0x{:08x}", placed.object.addr)),
                ),
                (None, Some(object)) => (
                    "run_time",
                    object.regions.clone(),
                    object.declared_bytes,
                    None,
                ),
                (None, None) => ("absent", Vec::new(), None, None),
            };
            ObjectOut {
                name: spec.name.clone(),
                placed,
                symbols: spec.symbols.clone(),
                regions: regions.into_iter().map(region).collect(),
                size_from: size_bytes.map(|_| match (placed, spec.symbol_kind) {
                    ("link", SymbolKind::Object) => "symbol",
                    _ => "declared",
                }),
                size_bytes,
                address,
            }
        })
        .collect();

    let term = audit
        .cost
        .terms
        .iter()
        .map(|term| {
            let (basis, value, minimum, maximum) = match &term.basis {
                Basis::Measured { value } => ("measured", Some(*value), None, None),
                Basis::Borrowed {
                    minimum, maximum, ..
                } => ("borrowed", None, Some(*minimum), Some(*maximum)),
                Basis::Bounded { minimum, maximum } => {
                    ("bounded", None, Some(*minimum), Some(*maximum))
                }
                Basis::Mean {
                    minimum, maximum, ..
                } => ("mean", None, Some(*minimum), Some(*maximum)),
                Basis::Unmeasured { .. } => ("unmeasured", None, None, None),
            };
            let rate = rate_of(term, work);
            let priced = term.high.is_some();
            TermOut {
                object: term.object.clone(),
                requester: term.requester.clone(),
                endpoint: term.endpoint.clone(),
                region: region(term.region),
                basis,
                value,
                minimum,
                maximum,
                campaign: term.source.as_ref().map(|source| source.campaign.clone()),
                image: term
                    .source
                    .as_ref()
                    .map(|source| source.image_sha256.clone()),
                rate_per_s: rate.and_then(cyc),
                xacts: term.transactions.and_then(cyc),
                priced,
                cycles_low: term.low.filter(|_| priced).and_then(cyc),
                cycles_high: term.high.and_then(cyc),
            }
        })
        .collect();

    let mut candidate = Vec::new();
    for (name, rows) in &prepared.candidates {
        for row in rows {
            let contention = contention_of(row);
            let priced = row
                .cost
                .as_ref()
                .filter(|_| contention == Contention::Priced);
            let unpriced = priced.map_or(0, |cost| cost.unpriced());
            let entry = prepared
                .characterisation
                .quiet_charge(&row.region, &work.name);
            let quiet_source = entry
                .and_then(|entry| entry.source.as_ref())
                .filter(|_| row.quiet.is_some());
            candidate.push(CandidateOut {
                object: name.clone(),
                region: row.region.clone(),
                declared: row.declared,
                chosen: prepared.is_chosen(name, &row.region).then_some(true),
                contention,
                contention_low: priced.and_then(|cost| cyc(cost.low)),
                contention_high: priced
                    .filter(|_| unpriced == 0)
                    .and_then(|cost| cyc(cost.high)),
                unpriced,
                quiet: if row.quiet.is_some() {
                    "priced"
                } else {
                    "unknown"
                },
                quiet_cyc: row.quiet.and_then(cyc),
                quiet_campaign: quiet_source.map(|source| source.campaign.clone()),
                quiet_image: quiet_source.map(|source| source.image_sha256.clone()),
            });
        }
    }

    let total = total(prepared);
    let report = Report {
        report_version: 1,
        inputs,
        workload: WorkloadOut {
            name: work.name.clone(),
            clock_hz: profile.clock_hz,
            window_cyc: work.window_cycles,
            deadline_cyc: prepared.declared.deadline_cycles,
        },
        object,
        term,
        candidate,
        diagnostic: prepared.diagnostics(),
        drift: prepared
            .drift
            .as_ref()
            .map(|(_, drift)| drift.clone())
            .unwrap_or_default(),
        total,
    };

    // tools/laxity_toml.py reads neither string escapes nor negative numbers, so a value that would need either is refused here rather than written as a document that reader cannot open.
    let value = toml::Value::try_from(&report).map_err(|error| error.to_string())?;
    if let Some(bad) = unreadable(&value) {
        return Err(format!(
            "{bad} cannot be written in the TOML form, since tools/laxity_toml.py reads neither escapes nor negative numbers"
        ));
    }
    toml::to_string(&report).map_err(|error| error.to_string())
}

fn unreadable(value: &toml::Value) -> Option<String> {
    match value {
        toml::Value::String(text) if text.contains(['"', '\\']) => Some(format!("{text:?}")),
        toml::Value::Integer(number) if *number < 0 => Some(number.to_string()),
        toml::Value::Float(number) if number.is_sign_negative() => Some(number.to_string()),
        toml::Value::Array(items) => items.iter().find_map(unreadable),
        toml::Value::Table(table) => table.values().find_map(unreadable),
        _ => None,
    }
}

fn total(prepared: &Prepared) -> Total {
    let Sum {
        low,
        high,
        unpriced,
        terms,
    } = prepared.total();
    let state = if terms == 0 && prepared.chosen.is_empty() {
        "none"
    } else if unpriced > 0 {
        "lower_bound"
    } else {
        "priced"
    };
    let work = &prepared.declared.workload;
    Total {
        state,
        priced_terms: terms,
        cycles_low: (state != "none").then(|| cyc(low)).flatten(),
        cycles_high: (state == "priced").then(|| cyc(high)).flatten(),
        deadline_share_percent: prepared.declared.deadline_cycles.and_then(|deadline| {
            format!(
                "{:.1}",
                100.0 * (work.window_cycles as f64 + high) / deadline as f64
            )
            .parse()
            .ok()
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::unreadable;

    fn document(text: &str) -> toml::Value {
        toml::Value::Table(text.parse().unwrap())
    }

    /// the restricted reader refuses these, so the writer has to refuse them before it writes a document nothing in tools/ can open.
    #[test]
    fn a_quote_a_backslash_or_a_negative_number_is_refused() {
        for bad in [
            r#"a = "say \"so\"""#,
            r#"a = 'back\slash'"#,
            "a = -1",
            "a = [ { b = -0.5 } ]",
        ] {
            assert!(unreadable(&document(bad)).is_some(), "{bad}");
        }
        assert_eq!(unreadable(&document("a = \"plain\"\nb = [1, 2.5]")), None);
    }
}
