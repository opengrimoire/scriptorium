//! Puts together what every source has.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use scriptorium_protocol::{
    Catalog, Check, Company, Disk, Expected, Problem, Region, Report, ReportState, Source,
};

use crate::config::Settings;
use crate::definitions::{Definition, regions, sources};
use crate::files::count_parts;
use crate::folders::Folders;
use crate::grimoire::Grimoire;
use crate::plan::since_rest;
use crate::records::{Listing, Original, Records};
use crate::{Error, Result};

/// A company sends the report of a quarter on nearly the same weekday of the next year.
const YEAR_OF_WEEKS: i32 = 52;

/// Builds the catalog. A source that cannot be read does not hide the others: it becomes a problem.
///
/// # Errors
///
/// Fails if the records cannot be read.
pub fn build(
    folders: &Folders,
    settings: &Settings,
    records: &Records,
    now: Timestamp,
) -> Result<Catalog> {
    let definitions = sources(folders.is_practice())?;
    let mut problems = Vec::new();
    let mut datasets = Vec::new();
    let mut found: HashMap<&str, (String, Vec<Company>)> = HashMap::new();
    for definition in &definitions {
        let companies = if definition.companies.is_empty() {
            match &settings.finance_grimoire {
                None => Ok(Vec::new()),
                Some(folder) => {
                    let grimoire = Grimoire::new(folder.clone());
                    for dataset in &definition.datasets {
                        match grimoire.dataset(&definition.region, dataset) {
                            Ok(dataset) => datasets.push(dataset),
                            Err(error) => problems.push(unreadable(&error)),
                        }
                    }
                    grimoire
                        .companies()
                        .and_then(|companies| with_lists(companies, definition.id, records))
                }
            }
        } else {
            listed(definition, records)
        };
        match companies {
            Ok(companies) if companies.is_empty() => {}
            Ok(companies) => {
                found.insert(&definition.region, (definition.id.to_owned(), companies));
            }
            Err(error) => problems.push(unreadable(&error)),
        }
    }
    let files = count_parts(&folders.originals())?;
    if files > 0 && !records.runs()?.iter().any(|run| !run.state.is_over()) {
        problems.push(Problem::HalfWritten { files });
    }
    let regions = regions()?
        .into_iter()
        .filter_map(|region| {
            let (source, companies) = found.remove(region.id.as_str())?;
            Some(Region {
                id: region.id,
                name: region.name,
                source,
                companies,
            })
        })
        .collect();
    Ok(Catalog {
        regions,
        sources: definitions
            .into_iter()
            .map(|definition| source(definition, records, now))
            .collect::<Result<_>>()?,
        datasets,
        disk: disk(folders.data()),
        problems,
    })
}

fn unreadable(error: &Error) -> Problem {
    Problem::Unreadable {
        detail: error.to_string(),
    }
}

fn source(definition: Definition, records: &Records, now: Timestamp) -> Result<Source> {
    let pace = records.pace(definition.id)?;
    Ok(Source {
        id: definition.id.to_owned(),
        name: definition.name,
        site: definition.site,
        first_quarter: definition.first_quarter,
        script: definition.script,
        last_request: pace.map(|pace| pace.last_request),
        refusals: records.refusals(definition.id)?,
        since_rest: since_rest(&definition.pipeline, pace, now),
        pipeline: definition.pipeline,
    })
}

/// Returns the companies of a source from the records of its lists and its originals.
fn listed(definition: &Definition, records: &Records) -> Result<Vec<Company>> {
    let mut originals = by_report(records, definition.id)?;
    let mut checks = checks(records, definition.id)?;
    let mut reports: HashMap<String, Vec<Report>> = HashMap::new();
    for listing in records.listings(definition.id)? {
        let original = originals.remove(&listing.report);
        let check = checks.remove(&listing.report);
        reports
            .entry(listing.company.clone())
            .or_default()
            .push(report(listing, original, check)?);
    }
    if reports.is_empty() {
        return Ok(Vec::new());
    }
    Ok(definition
        .companies
        .iter()
        .map(|company| {
            let reports = reports.remove(&company.id).unwrap_or_default();
            Company {
                id: company.id.clone(),
                name: company.name.clone(),
                ticker: company.id.clone(),
                next: expected(&reports),
                reports,
            }
        })
        .collect())
}

fn report(listing: Listing, original: Option<Original>, check: Option<Check>) -> Result<Report> {
    let day = listing.received.get(..10).unwrap_or_default();
    let sent: Date = day
        .parse()
        .map_err(Error::form(format!("the day {day:?}")))?;
    Ok(Report {
        id: listing.report,
        quarter: listing.quarter,
        state: if original.is_none() {
            ReportState::Available
        } else {
            match check {
                None | Some(Check::Unread { .. }) => ReportState::Saved,
                Some(Check::Done {
                    failed: 0,
                    passed: 1..,
                    ..
                }) => ReportState::Checked,
                Some(Check::Done { .. }) => ReportState::Read,
            }
        },
        form: None,
        title: Some(listing.title),
        period_end: None,
        sent,
        address: listing
            .address
            .or_else(|| original.as_ref().map(|original| original.address.clone())),
        size: original.as_ref().map(|original| original.bytes),
        checksum: original.as_ref().map(|original| original.checksum.clone()),
        script: original.map(|original| original.script),
        check,
    })
}

/// Adds the reports that only the lists of a source have to the companies of another program.
fn with_lists(
    mut companies: Vec<Company>,
    source: &str,
    records: &Records,
) -> Result<Vec<Company>> {
    let mut originals = by_report(records, source)?;
    let mut checks = checks(records, source)?;
    let mut listings: HashMap<String, Vec<Listing>> = HashMap::new();
    for listing in records.listings(source)? {
        listings
            .entry(listing.company.clone())
            .or_default()
            .push(listing);
    }
    for company in &mut companies {
        let known: HashSet<String> = company
            .reports
            .iter()
            .map(|report| report.id.clone())
            .collect();
        for listing in listings.remove(&company.id).unwrap_or_default() {
            if !known.contains(&listing.report) {
                let original = originals.remove(&listing.report);
                let check = checks.remove(&listing.report);
                let report = report(listing, original, check)?;
                // These lists have the form of a report where others have a title.
                company.reports.push(Report {
                    form: report.title,
                    title: None,
                    ..report
                });
            }
        }
        company
            .reports
            .sort_by(|a, b| (a.quarter, a.sent, &a.id).cmp(&(b.quarter, b.sent, &b.id)));
        company.next = expected(&company.reports);
    }
    Ok(companies)
}

/// Says when the next report probably comes. The first report of the same quarter one year before gives the day.
#[must_use]
pub fn expected(reports: &[Report]) -> Option<Expected> {
    let last = reports.iter().map(|report| report.quarter).max()?;
    let quarter = last.plus(1)?;
    let before = quarter.plus(-4)?;
    let basis = reports.iter().find(|report| report.quarter == before)?.sent;
    Some(Expected {
        quarter,
        day: basis.checked_add(YEAR_OF_WEEKS.weeks()).ok()?,
        basis,
    })
}

/// Measures the disk that has a folder.
#[cfg(unix)]
#[must_use]
pub fn disk(folder: &Path) -> Option<Disk> {
    let existing = folder.ancestors().find(|path| path.exists())?;
    let disk = rustix::fs::statvfs(existing).ok()?;
    Some(Disk {
        free: disk.f_bavail.checked_mul(disk.f_frsize)?,
        total: disk.f_blocks.checked_mul(disk.f_frsize)?,
    })
}

/// Windows needs a call that is not in the safe libraries of this project, so the app shows no disk there.
#[cfg(not(unix))]
#[must_use]
pub fn disk(_: &Path) -> Option<Disk> {
    None
}

/// Returns what is on the disk, by report.
fn by_report(records: &Records, source: &str) -> Result<HashMap<String, Original>> {
    Ok(records
        .originals(source)?
        .into_iter()
        .map(|original| (original.report.clone(), original))
        .collect())
}

fn checks(records: &Records, source: &str) -> Result<HashMap<String, Check>> {
    Ok(records
        .checks(source)?
        .into_iter()
        .map(|checked| (checked.report, checked.check))
        .collect())
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn a_list_only_adds_the_reports_that_the_other_program_does_not_have() {
        let folder = tempfile::tempdir().unwrap();
        let mut records = Records::open(&folder.path().join("records.db")).unwrap();
        let listing = |report: &str, quarter: &str| Listing {
            report: report.to_owned(),
            company: "alfa".to_owned(),
            quarter: quarter.parse().unwrap(),
            received: "2015-05-01".to_owned(),
            title: "10-Q".to_owned(),
            address: None,
            rank: 1,
        };
        records
            .add_listings(
                "sec",
                &[listing("old", "2015-Q1"), listing("new", "2015-Q2")],
            )
            .unwrap();
        let checked = Report {
            state: ReportState::Checked,
            sent: date(2015, 8, 1),
            ..report(listing("new", "2015-Q2"), None, None).unwrap()
        };
        let company = Company {
            id: "alfa".to_owned(),
            name: "Alfa".to_owned(),
            ticker: "A".to_owned(),
            next: None,
            reports: vec![checked.clone()],
        };
        let found = with_lists(vec![company], "sec", &records).unwrap();
        let [old, new] = &found[0].reports[..] else {
            panic!("two reports were expected");
        };
        assert_eq!(
            (old.id.as_str(), old.state),
            ("old", ReportState::Available)
        );
        assert_eq!((old.form.as_deref(), &old.title), (Some("10-Q"), &None));
        assert_eq!(*new, checked);
    }
}
