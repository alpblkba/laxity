//! the audit as text, which is what a terminal, a pipe and a CI job all want.
//!
//! the renderer lives here rather than in whatever runs it, so that the laxity binary and this crate's own example print the same report from the same code.

use crate::{
    audit_from, basis_from, candidates, drift, image_against, region_label, Audit, Candidate,
    Condition, DeclaredWorkload, Diagnostic, Drift, Objects, Workload, NO_REQUESTER,
};
use laxity_core::characterisation::{Basis, Characterisation};
use laxity_core::cost::{Cost, Term};
use laxity_core::placement::occupied_regions;
use laxity_core::profile::Profile;
use serde::Serialize;
use std::fmt::Write as _;
use std::path::Path;

/// one line of the report, written into the string the caller will print.
macro_rules! line {
    ($out:expr) => {{ let _ = writeln!($out); }};
    ($out:expr, $($arg:tt)*) => {{ let _ = writeln!($out, $($arg)*); }};
}

/// the digits a percentage is printed to.
///
/// the characterisation stores its coefficients to three decimals, so each measured term carries up to half a thousandth of rounding, which at this transaction count is about thirteen cycles a term. four such terms put about fifty cycles of rounding on a total of several thousand, which is a few hundredths of a percent of the window, so one decimal is what the inputs support and a second would be arithmetic rather than measurement.
const PERCENT_DIGITS: usize = 1;

/// the digits a coefficient is printed to, which is what the characterisation stores rather than what the float can hold.
const COEFFICIENT_DIGITS: usize = 3;

/// the whole report as text.
///
/// the audited image's hash is an argument rather than something computed here, since hashing would need a dependency this crate does not have, and an unsupplied hash reports as not known to be the measured image rather than as a match.
pub fn report(
    elf: &Path,
    profile: &Profile,
    characterisation: &Characterisation,
    config: Option<&str>,
    audited: Option<&str>,
) -> Result<String, String> {
    report_from(
        Objects::Elf(elf),
        profile,
        characterisation,
        config,
        audited,
    )
}

/// the same, from whichever source says where the symbols are.
/// the same, from whichever source says where the symbols are.
pub fn report_from(
    source: Objects,
    profile: &Profile,
    characterisation: &Characterisation,
    config: Option<&str>,
    audited: Option<&str>,
) -> Result<String, String> {
    prepare(
        source,
        profile,
        characterisation,
        config,
        audited,
        Asked::default(),
    )
    .map(|prepared| text(&prepared, false))
}

/// what the text form and the TOML form are both rendered from, computed once so that the two cannot price one placement two ways.
pub struct Prepared<'a> {
    pub source: Objects<'a>,
    pub profile: &'a Profile,
    pub characterisation: &'a Characterisation,
    pub config: Option<&'a str>,
    pub declared: DeclaredWorkload,
    pub audit: Audit,
    /// every run-time object that declares a size, with its row per profile region, in the order the audit lists the objects.
    pub candidates: Vec<(String, Vec<Candidate>)>,
    /// the object and region pairs --place chose, in the order given.
    pub chosen: Vec<(String, String)>,
    /// the second placement source --against named and how the declared objects differ in it.
    pub drift: Option<(Objects<'a>, Vec<Drift>)>,
}

/// what a candidate row says about contention, as the closed set the TOML form writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Contention {
    Priced,
    NoRequester,
    Unknown,
}

pub(crate) fn contention_of(row: &Candidate) -> Contention {
    match (&row.cost, row.note.as_deref()) {
        (Some(_), _) => Contention::Priced,
        (None, Some(NO_REQUESTER)) => Contention::NoRequester,
        _ => Contention::Unknown,
    }
}

/// a total over priced pieces, with the count of the pieces that carry no number.
#[derive(Default)]
pub(crate) struct Sum {
    pub low: f64,
    pub high: f64,
    pub unpriced: usize,
    pub priced: usize,
}

impl Sum {
    fn of(cost: &Cost) -> Sum {
        Sum {
            low: cost.low,
            high: cost.high,
            unpriced: cost.unpriced(),
            priced: cost.terms.len() - cost.unpriced(),
        }
    }

    /// a row with no cost at all is one more piece without a number, except where nothing competes for the region and the cost is zero.
    fn add(&mut self, row: &Candidate) {
        match (&row.cost, contention_of(row)) {
            (Some(cost), _) => {
                let row = Sum::of(cost);
                self.low += row.low;
                self.high += row.high;
                self.unpriced += row.unpriced;
                self.priced += row.priced;
            }
            (None, Contention::NoRequester) => {}
            (None, _) => self.unpriced += 1,
        }
    }
}

/// what the flags ask for on top of the files.
#[derive(Default)]
pub struct Asked<'a> {
    /// the workload --workload names, or none for the only one declared.
    pub workload: Option<&'a str>,
    pub place: Vec<(String, String)>,
    pub against: Option<Objects<'a>>,
}

/// the audit and everything the flags ask for on top of it.
pub fn prepare<'a>(
    source: Objects<'a>,
    profile: &'a Profile,
    characterisation: &'a Characterisation,
    config: Option<&'a str>,
    audited: Option<&str>,
    asked: Asked<'a>,
) -> Result<Prepared<'a>, String> {
    let Asked {
        workload,
        place,
        against,
    } = asked;
    // no laxity.toml means no declaration, so there is no workload to price and the report says what is missing rather than pricing a workload of its own.
    let declared = match config {
        Some(path) => DeclaredWorkload::load(path, workload, profile, source)?,
        None => DeclaredWorkload::undeclared("undeclared"),
    };
    let work = &declared.workload;
    let audit = audit_from(source, profile, characterisation, work, audited)?;
    let rows = audit
        .runtime_placed
        .iter()
        .filter_map(|object| {
            let bytes = object.declared_bytes?;
            let rows = candidates(
                &object.name,
                bytes,
                &object.section,
                profile,
                characterisation,
                work,
            );
            Some((object.name.clone(), rows))
        })
        .collect::<Vec<_>>();
    for (index, (object, region)) in place.iter().enumerate() {
        if place[..index].iter().any(|(earlier, _)| earlier == object) {
            return Err(format!(
                "--place names {object} twice, and an object is placed once"
            ));
        }
        if !rows.iter().any(|(name, _)| name == object) {
            return Err(match audit.runtime_placed.iter().any(|placed| &placed.name == object) {
                true => format!("--place {object}={region}: {object} declares no size, so no region can be priced for it"),
                false => format!("--place {object}={region}: {object} is not an object this workload places at run time"),
            });
        }
        if !profile.regions.iter().any(|known| &known.name == region) {
            return Err(format!(
                "--place {object}={region}: the profile declares no region {region}"
            ));
        }
    }
    let drift = match against {
        Some(other) => {
            let there = audit_from(other, profile, characterisation, work, None)?;
            Some((other, drift(&audit, &there, work, &profile.regions)))
        }
        None => None,
    };
    Ok(Prepared {
        source,
        profile,
        characterisation,
        config,
        declared,
        audit,
        candidates: rows,
        chosen: place,
        drift,
    })
}

impl Prepared<'_> {
    fn row(&self, object: &str, region: &str) -> Option<&Candidate> {
        self.candidates
            .iter()
            .find(|(name, _)| name == object)
            .and_then(|(_, rows)| rows.iter().find(|row| row.region == region))
    }

    pub(crate) fn is_chosen(&self, object: &str, region: &str) -> bool {
        self.chosen
            .iter()
            .any(|(name, at)| name == object && at == region)
    }

    /// the priced placement: the overlaps of the objects placed at link time and the rows --place chose.
    pub(crate) fn total(&self) -> Sum {
        let mut sum = Sum::of(&self.audit.cost);
        for (object, region) in &self.chosen {
            if let Some(row) = self.row(object, region) {
                sum.add(row);
            }
        }
        sum
    }

    /// every condition the text form reports, in the order it reports them, for the TOML form to name.
    pub(crate) fn diagnostics(&self) -> Vec<Diagnostic> {
        let declared = &self.declared;
        let mut out = declared.diagnostics.clone();
        if self.config.is_none() || declared.declared_window.is_none() {
            out.push(Diagnostic::bare(Condition::WindowNotDeclared));
        }
        if declared.deadline_cycles.is_none() {
            out.push(Diagnostic::bare(Condition::DeadlineNotDeclared));
        }
        out.extend(self.audit.diagnostics.iter().cloned());
        for object in &self.audit.runtime_placed {
            if object.declared_bytes.is_none() {
                out.push(Diagnostic::on(
                    Condition::RuntimeObjectHasNoSize,
                    &object.name,
                ));
            }
        }
        // one per row or term the text annotates with an image, so a row measured on two other images is still one condition.
        let audited = self.audit.provenance.audited_image.as_deref();
        let elsewhere = |images: Vec<String>| {
            audited.is_some_and(|image| images.iter().any(|measured| measured != image))
        };
        for term in &self.audit.cost.terms {
            if elsewhere(
                term.source
                    .iter()
                    .map(|source| source.image_sha256.clone())
                    .collect(),
            ) {
                out.push(Diagnostic::on(
                    Condition::MeasuredOnAnotherImage,
                    &term.object,
                ));
            }
        }
        for (object, rows) in &self.candidates {
            for row in rows {
                let condition = match (&row.cost, row.note.as_deref()) {
                    (Some(cost), _) if elsewhere(cost.images()) => {
                        Condition::MeasuredOnAnotherImage
                    }
                    (None, Some(note)) if note.starts_with("does not fit") => {
                        Condition::CandidateDoesNotFit
                    }
                    (None, Some(note)) if note.starts_with("not priced") => {
                        Condition::CandidateNotPriced
                    }
                    _ => continue,
                };
                out.push(Diagnostic::on(condition, object));
            }
        }
        if audited.is_none() {
            out.push(Diagnostic::bare(Condition::AuditedImageUnknown));
        }
        let regions = &self.profile.regions;
        let mut unscalable = false;
        for id in occupied_regions(&self.audit.quiet_placements, regions) {
            match self
                .characterisation
                .quiet_charge(&region_label(regions, id), &declared.workload.name)
            {
                Some(entry) => unscalable |= entry.accesses.is_none(),
                None => out.push(Diagnostic::bare(Condition::QuietChargeMissing)),
            }
        }
        if unscalable {
            out.push(Diagnostic::bare(Condition::QuietChargeNotScalable));
        }
        out
    }
}

/// the whole report as text, with the arithmetic under every priced row when `explain` is set.
pub fn text(prepared: &Prepared, explain: bool) -> String {
    let mut out = String::new();
    let (source, profile, declared) = (prepared.source, prepared.profile, &prepared.declared);
    header(&mut out, source, profile, prepared.config, declared);
    placement(&mut out, &prepared.audit, profile, declared);
    runtime_placed(&mut out, prepared, explain);
    cost(&mut out, prepared, explain);
    what_if(&mut out, prepared);
    quiet_charge(
        &mut out,
        &prepared.audit,
        profile,
        prepared.characterisation,
        &declared.workload,
    );
    unattached(&mut out, &prepared.audit);
    drift_section(&mut out, prepared);
    out
}

/// the one line --check-deadline ends on and the exit code that goes with it.
///
/// it prices the placement the audit prices, with each run-time object at its --place region or, without one, at its most expensive declared candidate, so that a pass is a pass wherever the object lands.
pub fn verdict(prepared: &Prepared) -> Result<(String, u8), String> {
    let work = &prepared.declared.workload;
    let Some(deadline) = prepared.declared.deadline_cycles else {
        return Err(format!(
            "--check-deadline needs a deadline, and none is declared for {}",
            work.name
        ));
    };
    let mut sum = Sum::of(&prepared.audit.cost);
    let mut placed = Vec::new();
    for object in &prepared.audit.runtime_placed {
        let chosen = prepared
            .chosen
            .iter()
            .find(|(name, _)| name == &object.name);
        let row = match chosen {
            Some((name, region)) => prepared.row(name, region),
            None => most_expensive(prepared, &object.name),
        };
        match row {
            Some(row) => {
                sum.add(row);
                placed.push(format!(
                    "{} at {}{}",
                    object.name,
                    row.region,
                    if chosen.is_none() {
                        " (its most expensive declared candidate)"
                    } else {
                        ""
                    }
                ));
            }
            None => {
                sum.unpriced += 1;
                placed.push(format!("{} at no region that can be priced", object.name));
            }
        }
    }
    let window = work.window_cycles;
    let gaps = gaps(prepared, &sum);
    // the priced part alone can already be over, and then nothing unpriced can bring it back under.
    let (state, code) = if window as f64 + sum.low > deadline as f64 {
        ("exceeded".to_string(), 3)
    } else if !gaps.is_empty() {
        (format!("no upper bound, because {}", gaps.join(" and ")), 4)
    } else if window as f64 + sum.high <= deadline as f64 {
        ("within".to_string(), 0)
    } else {
        ("exceeded".to_string(), 3)
    };
    let mut line = format!("deadline {state}, {window} cyc of window and {:+.0} cyc of priced cost against {deadline} cyc", sum.high);
    if !placed.is_empty() {
        line.push_str(&format!(", with {}", placed.join(" and ")));
    }
    Ok((line, code))
}

/// everything the declaration names that this audit could not put a number on, since a deadline passes only on what was checked.
fn gaps(prepared: &Prepared, sum: &Sum) -> Vec<String> {
    let (audit, declared) = (&prepared.audit, &prepared.declared);
    let mut out = Vec::new();
    if sum.unpriced > 0 {
        out.push(format!(
            "{} overlap{} no number",
            sum.unpriced,
            if sum.unpriced == 1 {
                " carries"
            } else {
                "s carry"
            }
        ));
    }
    // a coefficient does not name the workload it was measured on and a quiet charge does, so the charges are what says whose numbers these are until a coefficient can say it for itself.
    let work = &declared.workload.name;
    let quiet = &prepared.characterisation.quiet;
    if sum.priced > 0 && !quiet.is_empty() && !quiet.iter().any(|entry| &entry.victim == work) {
        out.push(format!(
            "the priced coefficients were measured on {} and not on {work}",
            quiet[0].victim
        ));
    }
    if declared.workload.objects.is_empty() {
        out.push(format!("no object is declared for {work}"));
    }
    for spec in &declared.workload.objects {
        let whole = audit.placements.iter().any(|p| p.object.name == spec.name)
            || audit.runtime_placed.iter().any(|o| o.name == spec.name);
        // an object made of several symbols with one of them missing was only partly checked, while two names for one object are expected to resolve once.
        let partly = !spec.aliases
            && audit.diagnostics.iter().any(|found| {
                found.kind == Condition::SymbolsPartlyFound
                    && found.object.as_deref() == Some(spec.name.as_str())
            });
        if !whole {
            out.push(format!("{} is not placed", spec.name));
        } else if partly {
            out.push(format!("{} is only partly placed", spec.name));
        }
    }
    let left_out = declared.unresolved.len();
    if left_out > 0 {
        out.push(format!(
            "{left_out} requester{} left out",
            if left_out == 1 { " is" } else { "s are" }
        ));
    }
    if declared.platform_mismatch.is_some() || audit.mismatch.is_some() {
        out.push("the profile may be for another part".to_string());
    }
    out
}

/// the declared candidate that costs the most, where a row with no upper bound costs more than any row with one.
fn most_expensive<'p>(prepared: &'p Prepared, object: &str) -> Option<&'p Candidate> {
    let (_, rows) = prepared
        .candidates
        .iter()
        .find(|(name, _)| name == object)?;
    let bound = |row: &Candidate| {
        let mut sum = Sum::default();
        sum.add(row);
        if sum.unpriced > 0 {
            f64::INFINITY
        } else {
            sum.high
        }
    };
    rows.iter().filter(|row| row.declared).fold(
        None,
        |worst: Option<&Candidate>, row| match worst {
            Some(worst) if bound(worst) >= bound(row) => Some(worst),
            _ => Some(row),
        },
    )
}

/// the first lines: what was audited, the platform, the workload, its window and its deadline.
fn header(
    out: &mut String,
    source: Objects,
    profile: &Profile,
    config: Option<&str>,
    declared: &DeclaredWorkload,
) {
    let work = &declared.workload;
    let deadline = declared.deadline_cycles;
    // the first line names the source as well as the path, since a reader handed a report has to be able to tell a verdict priced from a binary from one priced from a table.
    line!(
        out,
        "laxity audit  {}, from the {}",
        source.path().display(),
        source.label()
    );
    line!(out);
    line!(out, "  platform       {}", profile.platform);
    line!(
        out,
        "  workload       {}, window {} cycles at {} Hz, {:.2} ms",
        work.name,
        work.window_cycles,
        profile.clock_hz,
        1000.0 * work.window_cycles as f64 / profile.clock_hz as f64
    );
    match (config, declared.declared_window) {
        (Some(path), Some(_)) => line!(out, "  window         declared in {path}"),
        // the window belongs to the application, so when no laxity.toml declares it the output says the number is this example's and not anybody's measurement.
        _ => {
            line!(
                out,
                "  window         declared by neither the profile nor the"
            );
            line!(
                out,
                "                 characterisation, and no laxity.toml was given, so"
            );
            line!(
                out,
                "                 whether it is an inference pass, a deadline period or"
            );
            line!(
                out,
                "                 something else is not recorded anywhere this audit"
            );
            line!(
                out,
                "                 reads, and the number above is this example's own"
            );
        }
    }
    match deadline {
        Some(cycles) => line!(
            out,
            "  deadline       {} cycles, {:.2} ms",
            cycles,
            1000.0 * cycles as f64 / profile.clock_hz as f64
        ),
        None => line!(
            out,
            "  deadline       not declared, so no margin can be computed"
        ),
    }
    line!(out);
    if let Some(note) = &declared.platform_mismatch {
        paragraph(out, &format!("platform: {note}"), 76);
        line!(out);
    }
}

/// the objects the binary places, with every note that qualifies where they are.
fn placement(out: &mut String, report: &Audit, profile: &Profile, declared: &DeclaredWorkload) {
    let work = &declared.workload;
    line!(out, "placement");
    line!(out);
    line!(
        out,
        "  {:<14} {:<20} {:>10} {:>9}  {}",
        "object",
        "symbols",
        "address",
        "size",
        "region"
    );
    for placed in &report.placements {
        // the list is shortened rather than the text of the joined names, because two symbols with a shared prefix and a shared suffix truncate to something that names neither.
        let spec = work.objects.iter().find(|s| s.name == placed.object.name);
        let symbols = spec
            .map(|s| match s.symbols.len() {
                0 => String::new(),
                1 => s.symbols[0].clone(),
                n => format!("{} +{}", s.symbols[0], n - 1),
            })
            .unwrap_or_default();
        let regions: Vec<String> = placed
            .regions(&profile.regions)
            .into_iter()
            .map(|id| region_label(&profile.regions, id))
            .collect();
        line!(
            out,
            "  {:<14} {:<20} 0x{:08x} {:>7} B  {}",
            placed.object.name,
            truncate(&symbols, 20),
            placed.object.addr,
            placed.object.bytes,
            regions.join(", ")
        );
    }
    // the mismatch goes above the per object notes, since every one of them is a consequence of it whenever it is there.
    if let Some(note) = &report.mismatch {
        paragraph(out, note, 76);
    }
    for line in &report.unplaced {
        line!(out, "  not placed: {line}");
    }
    for note in &report.partial_symbols {
        paragraph(out, &format!("symbols: {note}"), 76);
    }
    for note in &declared.unresolved {
        paragraph(out, &format!("declaration: {note}"), 76);
    }
    // the audit reads a size from the ELF for one object and from the declaration for another, and this tree holds three true sizes for the stack alone, so every number above says which one it is.
    for entry in &report.size_from {
        paragraph(
            out,
            &format!(
                "source: {}, size from {}, address from {}.",
                entry.object, entry.size, entry.address
            ),
            76,
        );
    }
    for note in &report.contradictions {
        paragraph(out, &format!("disagreement: {note}"), 76);
    }
}

/// the objects placed at run time, each with its cost per candidate region.
fn runtime_placed(out: &mut String, prepared: &Prepared, explain: bool) {
    let (report, source, profile) = (&prepared.audit, prepared.source, prepared.profile);
    let (characterisation, work) = (prepared.characterisation, &prepared.declared.workload);
    if !report.runtime_placed.is_empty() {
        line!(out);
        line!(out, "placed at run time, so not in the total");
        line!(out);
        for object in &report.runtime_placed {
            let regions: Vec<String> = object
                .regions
                .iter()
                .map(|id| region_label(&profile.regions, *id))
                .collect();
            line!(out, "  {}", object.name);
            paragraph(out, &format!(
                "the symbol {} resolved for it is {} B at 0x{:08x}, which covers {}, and the declaration names no region of its own. that address is the extent this object may be placed within and not where it is, so where it went is chosen at run time and cannot be read out of this {}.",
                object.symbol, object.span_bytes, object.addr, regions.join(", "), source.label()), 76);
            let (Some(bytes), Some((_, rows))) = (
                object.declared_bytes,
                prepared
                    .candidates
                    .iter()
                    .find(|(name, _)| name == &object.name),
            ) else {
                paragraph(out, "the declaration gives no size for it either, so not even a cost per candidate region can be formed.", 76);
                continue;
            };
            paragraph(out, &format!(
                "the declaration says the object is {bytes} B, which is where the sizes below come from. there is no one placement for it and therefore no one placement cost, so the cost per candidate region is the answer."), 76);
            for coefficient in &object.coefficients {
                line!(out, "    {coefficient}, and not in the total above");
            }
            line!(out);
            line!(
                out,
                "    {:<8} {:>27} {:>9}  {}",
                "region",
                "contention",
                "quiet",
                "basis"
            );
            let undeclared = rows.iter().any(|candidate| !candidate.declared);
            for candidate in rows {
                let contention = contention_text(candidate);
                // the contention free charge is part of what the placement costs and nobody knows which one is paid until the object lands, so it sits beside the contention rather than under the total.
                let quiet = candidate
                    .quiet
                    .map(|cycles| format!("{cycles:+.0} cyc"))
                    .unwrap_or_else(|| "unknown".to_string());
                // the basis is read from the same entry the quiet figure came from, so that it can name that entry's campaign and image.
                let quiet_basis = characterisation
                    .quiet_charge(&candidate.region, &work.name)
                    .map(|entry| basis_from(&entry.basis, entry.source.as_ref()))
                    .unwrap_or_else(|| "no charge recorded".to_string());
                // the mark rides inside the region column rather than taking one of its own, since the region names are five characters in a field of eight and the rest of the table is read at these widths.
                let region = match candidate.declared {
                    true => candidate.region.clone(),
                    false => format!("{} *", candidate.region),
                };
                line!(
                    out,
                    "    {:<8} {:>27} {:>9}  {}",
                    region,
                    truncate(&contention, 27),
                    quiet,
                    quiet_basis
                );
                if let (true, Some(priced)) = (explain, &candidate.cost) {
                    line!(out, "      {}", arithmetic(&priced.terms, prepared));
                }
                // a number carried from the image it was measured on to another one says so under the row it produced.
                let audited = report.provenance.audited_image.as_deref();
                for image in candidate.cost.iter().flat_map(|priced| priced.images()) {
                    if audited != Some(image.as_str()) {
                        line!(out, "      {}", image_against(&image, audited));
                    }
                }
                // a count alone sends the reader to the characterisation to guess which overlap it was, so the row names them, and under --explain the arithmetic above already has.
                if let (false, Some(priced)) = (explain, &candidate.cost) {
                    for label in unpriced_labels(&priced.terms) {
                        line!(out, "      {label} carries no number");
                    }
                }
            }
            // the legend sits under the table it explains and only when something is marked, because a mark with nothing to read it against is worse than no mark.
            if undeclared {
                paragraph(out, "* this object does not declare that region among the ones it may move to, and the price is there to say what declaring it would buy.", 74);
            }
        }
    }
}

/// the priced overlaps, their total and what the total leaves of the deadline.
fn cost(out: &mut String, prepared: &Prepared, explain: bool) {
    let (report, profile, declared) = (&prepared.audit, prepared.profile, &prepared.declared);
    let work = &declared.workload;
    let audited = report.provenance.audited_image.as_deref();
    let deadline = declared.deadline_cycles;
    line!(out);
    line!(out, "cost");
    line!(out);
    line!(
        out,
        "  {:<34} {:<7} {:<14} {:>8} {:>14}",
        "overlap",
        "region",
        "coefficient",
        "xacts",
        "estimate"
    );
    for term in &report.cost.terms {
        let label = format!("{} x {}.{}", term.object, term.requester, term.endpoint);
        let region = region_label(&profile.regions, term.region);
        let xacts = term
            .transactions
            .map(|n| format!("{:.0}", n))
            .unwrap_or("unknown".into());
        match &term.basis {
            Basis::Measured { value } => {
                line!(
                    out,
                    "  {:<34} {:<7} {:<14} {:>8} {:>14}",
                    truncate(&label, 34),
                    region,
                    format!("{value:.*}/xact", COEFFICIENT_DIGITS),
                    xacts,
                    format!("{:+.0} cyc", term.high.unwrap_or(0.0))
                );
                line!(out, "    measured, {}", measured_on(term, audited));
            }
            Basis::Borrowed {
                from,
                minimum,
                maximum,
            } => {
                line!(
                    out,
                    "  {:<34} {:<7} {:<14} {:>8} {:>14}",
                    truncate(&label, 34),
                    region,
                    format!(
                        "{minimum:.*} .. {maximum:.*}",
                        COEFFICIENT_DIGITS, COEFFICIENT_DIGITS
                    ),
                    xacts,
                    format!(
                        "{:+.0} .. {:+.0}",
                        term.low.unwrap_or(0.0),
                        term.high.unwrap_or(0.0)
                    )
                );
                line!(
                    out,
                    "    borrowed from {from}, order of magnitude only, {}",
                    measured_on(term, audited)
                );
            }
            Basis::Bounded { minimum, maximum } => {
                line!(
                    out,
                    "  {:<34} {:<7} {:<14} {:>8} {:>14}",
                    truncate(&label, 34),
                    region,
                    format!("0 .. {maximum:.*}", COEFFICIENT_DIGITS),
                    xacts,
                    format!(
                        "{:+.0} .. {:+.0}",
                        term.low.unwrap_or(0.0),
                        term.high.unwrap_or(0.0)
                    )
                );
                let _ = minimum;
                line!(
                    out,
                    "    an upper bound, never isolated, {}",
                    measured_on(term, audited)
                );
            }
            Basis::Mean {
                minimum,
                maximum,
                cells,
            } => {
                line!(
                    out,
                    "  {:<34} {:<7} {:<14} {:>8} {:>14}",
                    truncate(&label, 34),
                    region,
                    format!(
                        "{minimum:.*} .. {maximum:.*}",
                        COEFFICIENT_DIGITS, COEFFICIENT_DIGITS
                    ),
                    xacts,
                    format!(
                        "{:+.0} .. {:+.0}",
                        term.low.unwrap_or(0.0),
                        term.high.unwrap_or(0.0)
                    )
                );
                line!(
                    out,
                    "    a mean over {cells} configurations, {}",
                    measured_on(term, audited)
                );
                // a reader who takes the spread for noise will trust the number more than it can bear, so the line says which kind of spread it is.
                line!(
                    out,
                    "    the spread is across configurations and not measurement uncertainty"
                );
            }
            Basis::Unmeasured { remediation } => {
                line!(
                    out,
                    "  {:<34} {:<7} {:<14} {:>8} {:>14}",
                    truncate(&label, 34),
                    region,
                    "unknown",
                    xacts,
                    "unknown"
                );
                line!(out, "    unmeasured, {remediation}");
            }
        }
        if explain && term.high.is_some() {
            line!(
                out,
                "    {}",
                arithmetic(std::slice::from_ref(term), prepared)
            );
        }
    }
    if report.cost.terms.is_empty() {
        if report.runtime_placed.is_empty() {
            line!(
                out,
                "  no object of this workload meets a requester in its own region"
            );
        } else {
            // an object placed at run time has no one region, so it carries no term here and its cost is the candidate table above. the sentence above alone would say that nothing competes for memory, which is the opposite of what a runtime placed object means.
            line!(
                out,
                "  no object placed in this binary meets a requester in its own"
            );
            line!(
                out,
                "  region, and the objects placed at run time are priced per"
            );
            line!(out, "  candidate above rather than here");
        }
    }
    line!(out);
    // an upper bound can only be formed when every term that carries no number is gone, since a fully unmeasured overlap has no maximum to add and a total that quietly left it out would read as complete.
    let unpriced = report.cost.unpriced();
    let window = work.window_cycles as f64;
    let low = report.cost.low;
    let high = report.cost.high;
    if report.cost.terms.is_empty() {
        // the three branches below answer what the priced overlaps cost, and with no term at all that question has no answer. the point estimate branch is true of the empty set, so without this one it reports every overlap as measured when there is no overlap, which reads as a clean bill of health for a placement that was never priced.
        line!(
            out,
            "  total  no overlap is priced for this placement, so there is no"
        );
        line!(
            out,
            "         total here and the cost is whichever candidate above is"
        );
        line!(out, "         chosen");
    } else if unpriced == 0 && report.cost.is_point_estimate() {
        line!(
            out,
            "  total  {:+.0} cyc, {:.*}% of the window, every overlap measured",
            high,
            PERCENT_DIGITS,
            100.0 * high / window
        );
    } else if unpriced == 0 {
        line!(
            out,
            "  total  {:+.0} .. {:+.0} cyc, {:.*}% .. {:.*}% of the window,",
            low,
            high,
            PERCENT_DIGITS,
            100.0 * low / window,
            PERCENT_DIGITS,
            100.0 * high / window
        );
        line!(out, "         every overlap carries a number");
    } else {
        line!(
            out,
            "  total  at least {:+.0} cyc, at least {:.*}% of the window, and no",
            low,
            PERCENT_DIGITS,
            100.0 * low / window
        );
        line!(
            out,
            "         upper bound can be formed, because {unpriced} overlap{} no",
            if unpriced == 1 { " carries" } else { "s carry" }
        );
        line!(out, "         number at all");
    }
    if let Some(cycles) = deadline {
        // a percentage of a pass and a percentage of a deadline read completely differently, so both are printed and each says which it is.
        let consumed = 100.0 * (work.window_cycles as f64 + report.cost.high) / cycles as f64;
        // a share computed from a cost with no upper bound is a floor, and so is one that leaves the run-time objects out, so the margin beside it is a ceiling and both say so.
        let (least, most) = if unpriced > 0 || !report.runtime_placed.is_empty() {
            ("at least ", "at most ")
        } else {
            ("", "")
        };
        line!(
            out,
            "         and {least}{consumed:.*}% of the deadline consumed by the window plus",
            PERCENT_DIGITS
        );
        line!(
            out,
            "         that cost, which leaves {most}{:.*}% of it",
            PERCENT_DIGITS,
            100.0 - consumed
        );
        // one decimal is what the coefficients support and the figure above has now held at the same value across two changes that moved the cycles underneath it, the priced cost going to nothing and the deadline itself moving by seventy thousand cycles. the three numbers it is computed from are printed here so that a percentage identical to the last one can be told from a percentage that did not change.
        line!(
            out,
            "         {} cyc of window, {:+.0} cyc of cost, {} cyc of deadline",
            work.window_cycles,
            report.cost.high,
            cycles
        );
        // the count is what tells a reader how many overlaps went into that cost, since a cost of nothing and a cost nobody priced print the same way.
        let priced = report.cost.terms.len() - unpriced;
        line!(
            out,
            "         from {priced} priced term{}",
            if priced == 1 { "" } else { "s" }
        );
    }
    // a characterisation assembled from several campaigns has no one image, and the count says how many the numbers above came from rather than the output picking one.
    let images = report.cost.images();
    if images.len() > 1 {
        line!(
            out,
            "         the numbers above come from {} distinct images: {}",
            images.len(),
            images
                .iter()
                .map(|i| i[..8].to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    line!(out);
    for line in wrap(&format!(
        "  every image named above is the one that entry was measured on. this binary's image hash was {}.",
        match report.provenance.audited_image.as_deref() {
            Some(image) => format!("given as {}", &image[..8.min(image.len())]),
            None => "not supplied, so no entry is known to have been measured on it".to_string(),
        }), 78) {
        line!(out, "{line}");
    }
}

/// the contention free charge of every region the placement occupies.
fn quiet_charge(
    out: &mut String,
    report: &Audit,
    profile: &Profile,
    characterisation: &Characterisation,
    work: &Workload,
) {
    line!(out);
    line!(out, "quiet charge");
    line!(out);
    // every region the placement occupies is listed, with its charge or with the reason there is none, rather than the section stopping at the first region nobody measured.
    let mut quiet_total = 0.0;
    let mut uncounted = Vec::new();
    for id in occupied_regions(&report.quiet_placements, &profile.regions) {
        let name = region_label(&profile.regions, id);
        match characterisation.quiet_charge(&name, &work.name) {
            Some(entry) => {
                let charge = entry
                    .cycles()
                    .map(|value| {
                        quiet_total += value;
                        format!("{value:+.0} cyc")
                    })
                    .unwrap_or_else(|| "unknown".into());
                line!(
                    out,
                    "  {:<8} {:>10}   {}",
                    name,
                    charge,
                    basis_from(&entry.basis, entry.source.as_ref())
                );
                // a coefficient row carries what would close its gap and a quiet row carried only the bare word, so an unmeasured charge said nothing about what it would take to measure one.
                if let laxity_core::characterisation::Basis::Unmeasured { remediation } =
                    &entry.basis
                {
                    line!(out, "  {:<8} {:>10}   {}", "", "", remediation);
                }
                if entry.accesses.is_none() {
                    uncounted.push(name);
                }
            }
            None => line!(
                out,
                "  {:<8} {:>10}   no charge for {} in this region",
                name,
                "unknown",
                work.name
            ),
        }
    }
    // the two facts on one line, because a total under a note saying the values cannot be scaled reads as a contradiction. they add across regions, which is the model, and they do not move to a victim with a different access count, which is the limit.
    if uncounted.is_empty() {
        line!(
            out,
            "  {:<8} {:>10}   summed across the regions occupied",
            "total",
            format!("{quiet_total:+.0} cyc")
        );
    } else {
        line!(
            out,
            "  {:<8} {:>10}   summed across the regions occupied, and not",
            "total",
            format!("{quiet_total:+.0} cyc")
        );
        line!(
            out,
            "  {:<8} {:>10}   scalable to a victim with a different access count",
            "",
            ""
        );
    }
}

/// the coefficients that name an object this binary does not carry or a requester nobody declares.
fn unattached(out: &mut String, report: &Audit) {
    // an object another workload declares is not missing from the binary, so its coefficients are kept apart from the ones that name nothing.
    if !report.other_workload.is_empty() {
        line!(out);
        line!(out, "coefficients for objects another workload declares");
        line!(out);
        for line in &report.other_workload {
            line!(out, "  {line}");
        }
    }
    if !report.unattached.is_empty() {
        line!(out);
        line!(out, "coefficients that attach to nothing here");
        line!(out);
        for line in &report.unattached {
            line!(out, "  {line}");
        }
    }
}

/// the rows --place chose and what the placement costs with them in it.
fn what_if(out: &mut String, prepared: &Prepared) {
    if prepared.chosen.is_empty() {
        return;
    }
    line!(out);
    line!(out, "what if");
    line!(out);
    line!(
        out,
        "  {:<14} {:<8} {:>27}",
        "object",
        "region",
        "contention"
    );
    let mut undeclared = false;
    for (object, region) in &prepared.chosen {
        let Some(row) = prepared.row(object, region) else {
            continue;
        };
        undeclared |= !row.declared;
        let region = match row.declared {
            true => region.clone(),
            false => format!("{region} *"),
        };
        line!(
            out,
            "  {:<14} {:<8} {:>27}",
            object,
            region,
            truncate(&contention_text(row), 27)
        );
    }
    if undeclared {
        paragraph(
            out,
            "* the object does not declare that region among the ones it may move to.",
            76,
        );
    }
    line!(out);
    let sum = prepared.total();
    let terms = format!(
        "from {} priced term{}",
        sum.priced,
        if sum.priced == 1 { "" } else { "s" }
    );
    let total = if sum.unpriced > 0 {
        format!(
            "total at least {:+.0} cyc, {terms}, with the rows above and the overlaps the cost section prices, and no upper bound can be formed, because {} overlap{} no number.",
            sum.low,
            sum.unpriced,
            if sum.unpriced == 1 { " carries" } else { "s carry" }
        )
    } else if sum.low == sum.high {
        format!("total {:+.0} cyc, {terms}, with the rows above and the overlaps the cost section prices.", sum.high)
    } else {
        format!("total {:+.0} .. {:+.0} cyc, {terms}, with the rows above and the overlaps the cost section prices.", sum.low, sum.high)
    };
    paragraph(out, &total, 76);
    if let Some(deadline) = prepared.declared.deadline_cycles {
        let window = prepared.declared.workload.window_cycles;
        let consumed = 100.0 * (window as f64 + sum.high) / deadline as f64;
        paragraph(
            out,
            &format!(
                "{window} cyc of window and {:+.0} cyc of priced cost consume {}{consumed:.*}% of the {deadline} cyc deadline.",
                sum.high,
                if sum.unpriced > 0 { "at least " } else { "" },
                PERCENT_DIGITS
            ),
            76,
        );
    }
}

/// how the declared objects differ in the placement source --against named.
fn drift_section(out: &mut String, prepared: &Prepared) {
    let Some((other, drift)) = &prepared.drift else {
        return;
    };
    line!(out);
    line!(
        out,
        "drift against {}, from the {}",
        other.path().display(),
        other.label()
    );
    line!(out);
    if drift.is_empty() {
        line!(out, "  no drift");
    }
    for entry in drift {
        line!(
            out,
            "  {:<14} {:<13} {} here, {} there",
            entry.object,
            entry.kind.label(),
            entry.here,
            entry.there
        );
    }
}

/// what a candidate row says about contention in its one column.
fn contention_text(candidate: &Candidate) -> String {
    match (&candidate.cost, &candidate.note) {
        (Some(priced), _) if priced.unpriced() == 0 && priced.is_point_estimate() => {
            format!("{:+.0} cyc", priced.high)
        }
        (Some(priced), _) if priced.unpriced() == 0 => {
            format!("{:+.0} .. {:+.0} cyc", priced.low, priced.high)
        }
        (Some(priced), _) => {
            format!("{:+.0} cyc, {} unpriced", priced.low, priced.unpriced())
        }
        // the table has one line per region, so a reason keeps its first clause and the full sentence stays on the audit screen.
        (None, Some(note)) => note.split(',').next().unwrap_or(note).to_string(),
        (None, None) => "unknown".to_string(),
    }
}

/// the requester endpoints of the terms that carry no number, in the order the terms came.
pub(crate) fn unpriced_labels(terms: &[Term]) -> Vec<String> {
    terms
        .iter()
        .filter(|term| term.high.is_none())
        .map(|term| format!("{}.{}", term.requester, term.endpoint))
        .collect()
}

/// the declared rate of the requester a term prices, in transactions per second.
pub(crate) fn rate_of(term: &Term, work: &Workload) -> Option<f64> {
    work.requesters
        .iter()
        .find(|requester| {
            requester.name == term.requester
                && requester.endpoint == term.endpoint
                && requester.region == term.region
        })
        .and_then(|requester| requester.transactions_per_second)
}

/// the arithmetic behind a set of terms on one line: coefficient times rate times window, summed, with each term that carries no number named after it.
fn arithmetic(terms: &[Term], prepared: &Prepared) -> String {
    let work = &prepared.declared.workload;
    let seconds = work.window_cycles as f64 / prepared.profile.clock_hz as f64;
    let from = prepared.config.unwrap_or("no laxity.toml");
    let (mut low, mut high) = (0.0, 0.0);
    let mut products = Vec::new();
    let mut unpriced = Vec::new();
    for term in terms {
        let (Some(term_low), Some(term_high), Some(rate)) =
            (term.low, term.high, rate_of(term, work))
        else {
            unpriced.push(format!("{}.{}", term.requester, term.endpoint));
            continue;
        };
        low += term_low;
        high += term_high;
        let coefficient = match &term.basis {
            Basis::Measured { value } => format!("{value:.*}", COEFFICIENT_DIGITS),
            Basis::Borrowed {
                minimum, maximum, ..
            }
            | Basis::Bounded { minimum, maximum }
            | Basis::Mean {
                minimum, maximum, ..
            } => format!(
                "{minimum:.*} .. {maximum:.*}",
                COEFFICIENT_DIGITS, COEFFICIENT_DIGITS
            ),
            Basis::Unmeasured { .. } => "unknown".to_string(),
        };
        products.push(format!(
            "{coefficient} cyc/xact ({}) x {rate} xact/s ({from}) x {seconds} s",
            basis_from(&term.basis, term.source.as_ref())
        ));
    }
    let cycles = match low == high {
        true => format!("{high:+.0} cyc"),
        false => format!("{low:+.0} .. {high:+.0} cyc"),
    };
    let mut line = format!("{} = {cycles}", products.join(" + "));
    for label in unpriced {
        line.push_str(&format!(", and {label} carries no number"));
    }
    line
}

/// one paragraph folded by `wrap` and indented under the section it belongs to.
fn paragraph(out: &mut String, text: &str, width: usize) {
    for line in wrap(text, width) {
        line!(out, "  {line}");
    }
}

/// fold a sentence onto lines of at most `width`, since the terminal is read at eighty columns and nothing here is worth a horizontal scroll.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let line = lines.last_mut().unwrap();
        if line.is_empty() {
            line.push_str("  ");
            line.push_str(word);
        } else if line.len() + 1 + word.len() <= width {
            line.push(' ');
            line.push_str(word);
        } else {
            lines.push(format!("  {word}"));
        }
    }
    lines
}

/// the campaign and the image one term was measured on, abbreviated the way every note in this tree abbreviates one.
fn measured_on(term: &Term, audited: Option<&str>) -> String {
    match &term.source {
        Some(source) => format!(
            "{}, {}",
            source.campaign,
            image_against(&source.image_sha256, audited)
        ),
        None => "no source recorded".to_string(),
    }
}

fn truncate(text: &str, width: usize) -> String {
    if text.len() <= width {
        return text.to_string();
    }
    let left = (width - 3) / 2;
    let right = text.len() - (width - 3 - left);
    format!("{}...{}", &text[..left], &text[right..])
}
