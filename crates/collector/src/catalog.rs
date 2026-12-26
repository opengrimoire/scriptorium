//! Puts together what every source has.

use std::collections::HashMap;
use std::path::Path;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use scriptorium_protocol::{
    Catalog, Company, Disk, Expected, Problem, Region, Report, ReportState, Source,
};

use crate::config::Settings;
use crate::definitions::{Definition, regions, sources};
use crate::files::count_parts;
use crate::folders::Folders;
use crate::grimoire::Grimoire;
use crate::plan::since_rest;
use crate::records::Records;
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
                    grimoire.companies()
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
        script: definition.script,
        last_request: pace.map(|pace| pace.last_request),
        refusals: records.refusals(definition.id)?,
        since_rest: since_rest(&definition.pipeline, pace, now),
        pipeline: definition.pipeline,
    })
}

/// Returns the companies of a source from the records of its lists and its originals.
fn listed(definition: &Definition, records: &Records) -> Result<Vec<Company>> {
    let mut originals: HashMap<String, _> = records
        .originals(definition.id)?
        .into_iter()
        .map(|original| (original.report.clone(), original))
        .collect();
    let mut reports: HashMap<String, Vec<Report>> = HashMap::new();
    for listing in records.listings(definition.id)? {
        let original = originals.remove(&listing.report);
        let day = listing.received.get(..10).unwrap_or_default();
        let sent: Date = day
            .parse()
            .map_err(Error::form(format!("the day {day:?}")))?;
        reports.entry(listing.company).or_default().push(Report {
            id: listing.report,
            quarter: listing.quarter,
            state: if original.is_some() {
                ReportState::Saved
            } else {
                ReportState::Available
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
        });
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
