//! the audit as a TOML document, for a script or a paper that reads the numbers rather than the prose.
//!
//! it is a second rendering of the result the text form prints and not a second computation: everything here is read out of the same `Prepared` the text renderer reads, and a test holds every number in the reference document to the text of the same audit. something the text shows as unknown is left out and named by a status key, never written as 0.

use crate::render::{contention_of, unpriced_labels, Contention, Prepared, Sum};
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
    /// the requester endpoints behind that count, so that a reader of this form does not have to guess them from the characterisation.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unpriced_overlaps: Vec<String>,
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

/// cycles as the text form prints them, which is rounded by the formatter, so that the two cannot round one value two ways. a negative value stays negative here, so that the check in render refuses it rather than this dropping it, and a value with no integer form is an error naming its row, since a missing key reads as a row that was never priced.
fn cyc(value: f64, row: &str) -> Result<i64, String> {
    format!("{value:.0}").parse().map_err(|_| {
        format!(
            "{row} has a cycle count of {value}, which the TOML form cannot write as an integer"
        )
    })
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
        .map(|term| -> Result<TermOut, String> {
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
            let priced = term.high.is_some();
            let row = format!(
                "the term of {} against {} {} in {}",
                term.object,
                term.requester,
                term.endpoint,
                region(term.region)
            );
            Ok(TermOut {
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
                priced,
                cycles_low: term
                    .low
                    .filter(|_| priced)
                    .map(|low| cyc(low, &row))
                    .transpose()?,
                cycles_high: term.high.map(|high| cyc(high, &row)).transpose()?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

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
            let label = format!("the candidate {name} in {}", row.region);
            candidate.push(CandidateOut {
                object: name.clone(),
                region: row.region.clone(),
                declared: row.declared,
                chosen: prepared.is_chosen(name, &row.region).then_some(true),
                contention,
                contention_low: priced.map(|cost| cyc(cost.low, &label)).transpose()?,
                contention_high: priced
                    .filter(|_| unpriced == 0)
                    .map(|cost| cyc(cost.high, &label))
                    .transpose()?,
                unpriced,
                unpriced_overlaps: priced
                    .map(|cost| unpriced_labels(&cost.terms))
                    .unwrap_or_default(),
                quiet: if row.quiet.is_some() {
                    "priced"
                } else {
                    "unknown"
                },
                quiet_cyc: row.quiet.map(|quiet| cyc(quiet, &label)).transpose()?,
                quiet_campaign: quiet_source.map(|source| source.campaign.clone()),
                quiet_image: quiet_source.map(|source| source.image_sha256.clone()),
            });
        }
    }

    let total = total(prepared)?;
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
        toml::Value::String(text)
            if text.contains(['"', '\\']) || text.chars().any(char::is_control) =>
        {
            Some(format!("{text:?}"))
        }
        toml::Value::Integer(number) if *number < 0 => Some(number.to_string()),
        toml::Value::Float(number) if number.is_sign_negative() => Some(number.to_string()),
        toml::Value::Array(items) => items.iter().find_map(unreadable),
        toml::Value::Table(table) => table.values().find_map(unreadable),
        _ => None,
    }
}

fn total(prepared: &Prepared) -> Result<Total, String> {
    let Sum {
        low,
        high,
        unpriced,
        priced,
    } = prepared.total();
    let state = if priced + unpriced == 0 && prepared.chosen.is_empty() {
        "none"
    } else if unpriced > 0 {
        "lower_bound"
    } else {
        "priced"
    };
    let work = &prepared.declared.workload;
    Ok(Total {
        state,
        priced_terms: priced,
        cycles_low: (state != "none")
            .then(|| cyc(low, "the total"))
            .transpose()?,
        cycles_high: (state == "priced")
            .then(|| cyc(high, "the total"))
            .transpose()?,
        deadline_share_percent: prepared.declared.deadline_cycles.and_then(|deadline| {
            format!(
                "{:.1}",
                100.0 * (work.window_cycles as f64 + high) / deadline as f64
            )
            .parse()
            .ok()
        }),
    })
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

    /// the reference audit in its TOML form after one edit to a copy of laxity.toml and one to the characterisation, each a replacement that must match once.
    fn rendered_with(
        slug: &str,
        config: Option<(&str, &str)>,
        characterisation: Option<(&str, &str)>,
    ) -> Result<String, String> {
        use laxity_core::characterisation::Characterisation;
        use laxity_core::profile::Profile;
        use std::path::Path;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let edited = |path: &Path, edit: Option<(&str, &str)>| {
            let text = std::fs::read_to_string(path).unwrap();
            match edit {
                Some((from, to)) => {
                    assert_eq!(
                        text.matches(from).count(),
                        1,
                        "{from:?} in {}",
                        path.display()
                    );
                    text.replacen(from, to, 1)
                }
                None => text,
            }
        };
        let profile_path = root.join("profiles/stm32u585.toml");
        let characterisation_path = root.join("profiles/stm32u585.characterisation.toml");
        let profile = Profile::from_toml(&edited(&profile_path, None)).unwrap();
        let characterisation =
            Characterisation::from_toml(&edited(&characterisation_path, characterisation)).unwrap();
        let table = root.join("profiles/stm32u585.objects.toml");
        let path =
            std::env::temp_dir().join(format!("laxity-report-{slug}-{}.toml", std::process::id()));
        std::fs::write(&path, edited(&root.join("laxity.toml"), config)).unwrap();
        let prepared = crate::render::prepare(
            crate::Objects::Table(&table),
            &profile,
            &characterisation,
            path.to_str(),
            None,
            Default::default(),
        );
        std::fs::remove_file(&path).unwrap();
        let paths = super::Paths {
            profile: &profile_path,
            characterisation: &characterisation_path,
        };
        super::render(&prepared?, &paths)
    }

    /// a term row carries what the text form prints beside it and nothing more, since a number only the TOML form holds is one a reader of the text cannot check.
    #[test]
    fn a_priced_term_row_has_exactly_the_keys_the_text_form_prints() {
        // the reference places both objects at run time, so the stack is declared at link time in SRAM3 here to give the cost table a row.
        let from = "movable = true\nregions = [\"sram1\", \"sram2\", \"sram3\"]\nnote";
        let rendered =
            rendered_with("term-keys", Some((from, "region = \"sram3\"\nnote")), None).unwrap();
        let document = document(&rendered);
        let row = document["term"]
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row["basis"].as_str() == Some("mean"))
            })
            .unwrap_or_else(|| panic!("no mean term in {rendered}"));
        let mut keys: Vec<&str> = row.as_table().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "basis",
                "campaign",
                "cycles_high",
                "cycles_low",
                "endpoint",
                "image",
                "maximum",
                "minimum",
                "object",
                "priced",
                "region",
                "requester"
            ],
            "{rendered}"
        );
    }

    /// the restricted reader reads no escape, and the TOML crate writes a tab or a newline in a string as one, so a control character is refused like a quote.
    #[test]
    fn a_control_character_in_a_string_is_refused() {
        for bad in ["a = \"tab\\there\"", "a = [ { b = \"line\\nbreak\" } ]"] {
            assert!(unreadable(&document(bad)).is_some(), "{bad}");
        }
    }

    /// a cycle count that is not a finite number has no TOML integer, and dropping its key would read as a row that was never priced, so the row is named in an error instead.
    #[test]
    fn a_cycle_count_that_is_not_finite_is_an_error_naming_its_row() {
        let result = rendered_with(
            "non-finite",
            None,
            Some((
                "minimum = 0.145\nmaximum = 0.154",
                "minimum = 1e308\nmaximum = 1e308",
            )),
        );
        let error = match result {
            Ok(text) => panic!("the infinite count was written or dropped: {text}"),
            Err(error) => error,
        };
        assert!(error.contains("arena in sram3"), "{error}");
    }
}
