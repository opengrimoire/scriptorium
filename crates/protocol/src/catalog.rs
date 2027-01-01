//! What data exists, and in which state.

use std::ops::Range;

use jiff::Timestamp;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::{Check, Localized, Pipeline, Quarter};

/// Name of a source, for example `cnbv`.
pub type SourceId = String;

/// Everything that the map and the dashboard show.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    /// Regions with their companies.
    pub regions: Vec<Region>,
    /// Sources with their pipelines.
    pub sources: Vec<Source>,
    /// Data that is not a report of a company.
    pub datasets: Vec<Dataset>,
    /// Space on the disk that holds the data.
    pub disk: Option<Disk>,
    /// Problems that a person must look at.
    pub problems: Vec<Problem>,
}

impl Catalog {
    /// Returns a company of a source.
    #[must_use]
    pub fn company(&self, source: &str, id: &str) -> Option<&Company> {
        self.regions
            .iter()
            .filter(|region| region.source == source)
            .flat_map(|region| &region.companies)
            .find(|company| company.id == id)
    }

    /// Returns the state of a quarter of a company, or none if there is nothing to say about it.
    #[must_use]
    pub fn state(&self, region: &Region, company: &Company, quarter: Quarter) -> Option<CellState> {
        company.state(quarter).or_else(|| {
            self.unlisted(region)
                .filter(|quarters| quarters.contains(&quarter))
                .map(|_| CellState::Unlisted)
        })
    }

    /// Returns the quarters of a region that its source can have, and whose list nobody asked for. They go from the
    /// first quarter of the source to the first known report of the region.
    #[must_use]
    pub fn unlisted(&self, region: &Region) -> Option<Range<Quarter>> {
        let source = self
            .sources
            .iter()
            .find(|source| source.id == region.source)?;
        let first = source.first_quarter?;
        let known = region
            .companies
            .iter()
            .flat_map(|company| &company.reports)
            .map(|report| report.quarter)
            .min()?;
        let quarters = first..known;
        (!quarters.is_empty()).then_some(quarters)
    }
}

/// A problem with the stored data. The program never repairs it alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "problem", rename_all = "snake_case")]
pub enum Problem {
    /// Files that a power cut left half written.
    HalfWritten {
        /// Number of files.
        files: u32,
    },
    /// Something that the program cannot read.
    Unreadable {
        /// What it is, and the technical reason.
        detail: String,
    },
}

/// A region and its companies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    /// Short name, for example `mx`.
    pub id: String,
    /// Name of the region.
    pub name: Localized,
    /// Source of its reports.
    pub source: SourceId,
    /// The companies, in the order of the map.
    pub companies: Vec<Company>,
}

/// A company and its reports.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Company {
    /// Short name, unique in its region.
    pub id: String,
    /// Common name.
    pub name: String,
    /// Symbol of its share.
    pub ticker: String,
    /// All known reports, by quarter. The first one of a quarter is the one that the map shows.
    pub reports: Vec<Report>,
    /// The next report, if the last ones say when it comes.
    pub next: Option<Expected>,
}

impl Company {
    /// Returns the state of a quarter, or none if it is before the first report or after the next one.
    #[must_use]
    pub fn state(&self, quarter: Quarter) -> Option<CellState> {
        if let Some(report) = self.reports_of(quarter).next() {
            return Some(report.cell());
        }
        let first = self.reports.iter().map(|report| report.quarter).min()?;
        let last = self.reports.iter().map(|report| report.quarter).max()?;
        if quarter > first && quarter < last {
            return Some(CellState::Absent);
        }
        self.next
            .as_ref()
            .filter(|next| next.quarter == quarter)
            .map(|_| CellState::Expected)
    }

    /// Returns the reports of a quarter, with the one that the map shows first.
    pub fn reports_of(&self, quarter: Quarter) -> impl Iterator<Item = &Report> {
        self.reports
            .iter()
            .filter(move |report| report.quarter == quarter)
    }
}

/// State of one quarter of one company.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CellState {
    /// The source has the report.
    Report(ReportState),
    /// The report is here, and some of its numbers do not agree with others.
    Failed,
    /// The source did not list a report.
    Absent,
    /// The company did not send it yet.
    Expected,
    /// Nobody asked the source for the list of these years.
    Unlisted,
}

/// How far a report got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportState {
    /// The source lists it, and it is not here.
    Available,
    /// The original is here, unchanged.
    Saved,
    /// Its numbers were read.
    Read,
    /// Its numbers passed the checks.
    Checked,
    /// Users can download it.
    Published,
}

/// One report of a company.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Identifier at the source.
    pub id: String,
    /// Quarter on the map.
    pub quarter: Quarter,
    /// How far it got.
    pub state: ReportState,
    /// Form at the source, for example `10-K`.
    pub form: Option<String>,
    /// Title at the source.
    pub title: Option<String>,
    /// Last day of the reported period.
    pub period_end: Option<Date>,
    /// Day on which the company sent it.
    pub sent: Date,
    /// Address of the document at the source, if it is known.
    pub address: Option<String>,
    /// Size of all its files in bytes, if they are here.
    pub size: Option<u64>,
    /// SHA-256 of the main document, if it is here.
    pub checksum: Option<String>,
    /// The program that got it.
    pub script: Option<String>,
    /// What the automatic checks gave, if they looked at it.
    pub check: Option<Check>,
}

impl Report {
    /// Returns the state for the map.
    #[must_use]
    pub fn cell(&self) -> CellState {
        match self.check {
            Some(Check::Done { failed: 1.., .. }) => CellState::Failed,
            _ => CellState::Report(self.state),
        }
    }
}

/// A report that did not arrive yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Expected {
    /// Quarter on the map.
    pub quarter: Quarter,
    /// Probable day.
    pub day: Date,
    /// Day of the same report one year before, which gives the probable day.
    pub basis: Date,
}

/// A source and its script.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    /// Short name.
    pub id: SourceId,
    /// Name for people.
    pub name: Localized,
    /// Page of the source for people.
    pub site: String,
    /// First quarter that the source can have, if its lists are not here from the start.
    #[serde(default)]
    pub first_quarter: Option<Quarter>,
    /// What the script can do now.
    pub script: ScriptState,
    /// The steps of the script.
    pub pipeline: Pipeline,
    /// When the last request went out.
    pub last_request: Option<Timestamp>,
    /// When the source refused us, with the newest first.
    pub refusals: Vec<Timestamp>,
    /// Requests since the last rest.
    pub since_rest: u32,
}

/// What a script can do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptState {
    /// It works, and this program runs it.
    Working,
    /// It works, and another program runs it.
    Elsewhere,
    /// Its steps are known, and the program does not have it yet.
    Planned,
    /// The source changed, and the script does not work.
    Broken,
    /// Nobody uses it any more.
    Retired,
}

/// Data that is not a report of a company, for example prices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dataset {
    /// Name for people.
    pub name: Localized,
    /// Region of the data.
    pub region: String,
    /// Number of files.
    pub files: u64,
    /// Size of all files in bytes.
    pub size: u64,
}

/// Space on a disk, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disk {
    /// Space that is free.
    pub free: u64,
    /// Size of the disk.
    pub total: u64,
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn report(quarter: &str) -> Report {
        Report {
            id: quarter.to_owned(),
            quarter: quarter.parse().expect("a quarter"),
            state: ReportState::Checked,
            form: None,
            title: None,
            period_end: None,
            sent: date(2026, 1, 1),
            address: None,
            size: None,
            checksum: None,
            script: None,
            check: None,
        }
    }

    #[test]
    fn a_quarter_between_two_reports_is_absent() {
        let quarter = |text: &str| text.parse::<Quarter>().expect("a quarter");
        let company = Company {
            id: "a".to_owned(),
            name: "A".to_owned(),
            ticker: "A".to_owned(),
            reports: vec![report("2025-Q1"), report("2025-Q3")],
            next: Some(Expected {
                quarter: quarter("2025-Q4"),
                day: date(2026, 2, 1),
                basis: date(2025, 2, 2),
            }),
        };
        let state = |text| company.state(quarter(text));
        assert_eq!(state("2024-Q4"), None);
        assert_eq!(
            state("2025-Q1"),
            Some(CellState::Report(ReportState::Checked))
        );
        assert_eq!(state("2025-Q2"), Some(CellState::Absent));
        assert_eq!(state("2025-Q4"), Some(CellState::Expected));
        assert_eq!(state("2026-Q1"), None);
    }

    #[test]
    fn quarters_before_the_first_list_of_a_region_are_unlisted() {
        let quarter = |text: &str| text.parse::<Quarter>().expect("a quarter");
        let company = |id: &str, first: &str| Company {
            id: id.to_owned(),
            name: id.to_owned(),
            ticker: id.to_owned(),
            reports: vec![report(first)],
            next: None,
        };
        let text = Localized {
            en: String::new(),
            es: String::new(),
        };
        // An older collector does not send the first quarter.
        let mut source: Source = serde_json::from_value(serde_json::json!({
            "id": "s", "name": text, "site": "", "script": "planned",
            "pipeline": {
                "group": text, "group_by": "company", "steps": [],
                "shortest_wait": 1.0, "wait": { "from": 1.0, "to": 1.0 }, "rest": null,
            },
            "last_request": null, "refusals": [], "since_rest": 0,
        }))
        .expect("a source");
        let region = Region {
            id: "r".to_owned(),
            name: text,
            source: "s".to_owned(),
            companies: vec![company("a", "2016-Q1"), company("b", "2017-Q1")],
        };
        let catalog = |source: &Source| Catalog {
            regions: vec![region.clone()],
            sources: vec![source.clone()],
            datasets: vec![],
            disk: None,
            problems: vec![],
        };
        assert_eq!(catalog(&source).unlisted(&region), None);
        source.first_quarter = Some(quarter("2011-Q1"));
        let catalog = catalog(&source);
        let state = |company: usize, text: &str| {
            catalog.state(&region, &region.companies[company], quarter(text))
        };
        assert_eq!(state(0, "2010-Q4"), None);
        assert_eq!(state(0, "2011-Q1"), Some(CellState::Unlisted));
        assert_eq!(state(1, "2015-Q4"), Some(CellState::Unlisted));
        assert_eq!(
            state(0, "2016-Q1"),
            Some(CellState::Report(ReportState::Checked))
        );
        // The list of the region has this quarter, and it shows no report of this company.
        assert_eq!(state(1, "2016-Q1"), None);
    }
}
