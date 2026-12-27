//! Reads the lists of reports of EDGAR, the public system of the SEC, from files. Nothing here talks to the SEC.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use scriptorium_protocol::Quarter;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::records::Listing;
use crate::{Error, Result};

/// The annual and quarterly reports, without their corrections and without the notices of a delay.
const FORMS: [&str; 10] = [
    "10-K", "10-K405", "10-KSB", "10-KT", "10KT405", "10-Q", "10-QSB", "10-QT", "10KSB", "10QSB",
];
/// Largest list that is read. The real ones have about 1 MB.
const LARGEST: u64 = 64 * 1024 * 1024;
/// Folder of all the reports.
const ARCHIVE: &str = "https://www.sec.gov/Archives/edgar/data";
/// Digits of the three parts of the identifier of a report.
const REPORT_PARTS: [usize; 3] = [10, 2, 6];

/// A company at the SEC, and the days on which it sent the reports that count.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Filer {
    /// Its number at the SEC.
    pub cik: u64,
    /// First filing date.
    pub from: Option<Date>,
    /// Last filing date.
    pub until: Option<Date>,
}

impl Filer {
    fn covers(&self, day: Date) -> bool {
        self.from.is_none_or(|from| day >= from) && self.until.is_none_or(|until| day <= until)
    }
}

/// What the lists do not say, or say wrong.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notes {
    predecessor: Vec<Predecessor>,
    period: Vec<Period>,
}

/// A company that sent the reports before the usual one.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Predecessor {
    company: String,
    cik: u64,
    until: Date,
}

/// A report with a wrong period in the list.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Period {
    report: String,
    listed: Date,
    period: Date,
}

impl Notes {
    /// Reads the tracked file.
    ///
    /// # Errors
    ///
    /// Fails if the file has a wrong form.
    pub fn tracked() -> Result<Self> {
        toml::from_str(include_str!("../../../sources/sec/lists.toml"))
            .map_err(Error::form("sources/sec/lists.toml"))
    }

    fn predecessors(&self, company: &str) -> impl Iterator<Item = Filer> {
        self.predecessor
            .iter()
            .filter(move |predecessor| predecessor.company == company)
            .map(|predecessor| Filer {
                cik: predecessor.cik,
                from: None,
                until: Some(predecessor.until),
            })
    }

    fn period(&self, report: &str, listed: Date) -> Date {
        self.period
            .iter()
            .find(|known| known.report == report && known.listed == listed)
            .map_or(listed, |known| known.period)
    }
}

/// The first page of the list of a company, with the newest reports.
#[derive(Deserialize)]
struct FirstPage {
    filings: Filings,
}

#[derive(Deserialize)]
struct Filings {
    recent: Page,
    files: Vec<OlderPage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OlderPage {
    name: String,
    filing_count: usize,
}

/// A page of a list. The SEC gives columns, not rows.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    accession_number: Vec<String>,
    filing_date: Vec<String>,
    report_date: Vec<String>,
    form: Vec<String>,
    primary_document: Vec<String>,
}

impl Page {
    fn rows(&self) -> Option<impl Iterator<Item = Row<'_>>> {
        let count = self.form.len();
        [
            &self.accession_number,
            &self.filing_date,
            &self.report_date,
            &self.primary_document,
        ]
        .iter()
        .all(|column| column.len() == count)
        .then(|| {
            (0..count).map(|index| Row {
                report: &self.accession_number[index],
                sent: &self.filing_date[index],
                period: &self.report_date[index],
                form: &self.form[index],
                document: &self.primary_document[index],
            })
        })
    }
}

struct Row<'a> {
    report: &'a str,
    sent: &'a str,
    period: &'a str,
    form: &'a str,
    document: &'a str,
}

/// What the lists of a company have.
#[derive(Debug, Default)]
pub struct Found {
    /// The annual and quarterly reports, by quarter and by day.
    pub listings: Vec<Listing>,
    /// Reports without a period in the list. Nobody can say where they are on the map.
    pub without_period: Vec<String>,
}

/// Reads the lists of a company from some folders, which have a folder for each number of the SEC.
///
/// # Errors
///
/// Fails if a page of a list is missing, is not complete, or has a wrong form.
pub fn reports(
    folders: &[PathBuf],
    company: &str,
    filers: &[Filer],
    notes: &Notes,
) -> Result<Found> {
    let mut found = Found::default();
    let mut reports = BTreeMap::new();
    for filer in notes.predecessors(company).chain(filers.iter().cloned()) {
        for page in pages(folders, filer.cik)? {
            let wrong = |detail: String| Error::form(format!("a list of {company}"))(detail);
            let rows = page
                .rows()
                .ok_or_else(|| wrong("its columns are not equally long".to_owned()))?;
            for row in rows.filter(|row| FORMS.contains(&row.form)) {
                let day = |text: &str| {
                    text.parse::<Date>()
                        .map_err(|error| wrong(format!("{}: {error}", row.report)))
                };
                if !is_report(row.report) {
                    return Err(wrong(format!("{:?} is not a report", row.report)));
                }
                if !filer.covers(day(row.sent)?) {
                    continue;
                }
                if row.period.is_empty() {
                    found.without_period.push(row.report.to_owned());
                    continue;
                }
                let period = notes.period(row.report, day(row.period)?);
                let quarter = Quarter::of_period_end(period)
                    .ok_or_else(|| wrong(format!("{}: the period {period}", row.report)))?;
                let listing = Listing {
                    report: row.report.to_owned(),
                    company: company.to_owned(),
                    quarter,
                    received: row.sent.to_owned(),
                    title: row.form.to_owned(),
                    address: Some(address(filer.cik, row.report, row.document)),
                    rank: 0,
                };
                // The key gives the order. It also joins a report that is in two pages.
                reports.insert(
                    (quarter, listing.received.clone(), row.report.to_owned()),
                    listing,
                );
            }
        }
    }
    let mut last = None;
    let mut rank = 0;
    for listing in reports.into_values() {
        rank = if last == Some(listing.quarter) {
            rank + 1
        } else {
            1
        };
        last = Some(listing.quarter);
        found.listings.push(Listing { rank, ..listing });
    }
    Ok(found)
}

/// Reads all the pages of a list.
fn pages(folders: &[PathBuf], cik: u64) -> Result<Vec<Page>> {
    let find = |name: &str| {
        folders
            .iter()
            .map(|folder| folder.join(cik.to_string()).join(name))
            .find(|path| path.is_file())
            .ok_or_else(|| Error::NotFound(format!("the list {name}")))
    };
    let first: FirstPage = read(&find(&format!("CIK{cik:010}.json"))?)?;
    let mut pages = vec![first.filings.recent];
    for older in first.filings.files {
        if !is_file_name(&older.name) {
            return Err(Error::form("the name of a list")(older.name));
        }
        let path = find(&older.name)?;
        let page: Page = read(&path)?;
        if page.form.len() != older.filing_count {
            return Err(Error::form(path.display().to_string())(format!(
                "it has {} reports, and the first page says {}",
                page.form.len(),
                older.filing_count
            )));
        }
        pages.push(page);
    }
    Ok(pages)
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let mut text = Vec::new();
    File::open(path)
        .and_then(|file| file.take(LARGEST).read_to_end(&mut text))
        .map_err(Error::at(path))?;
    serde_json::from_slice(&text).map_err(Error::form(path.display().to_string()))
}

/// The address of a report. The old ones have no main document, only one file with everything.
fn address(cik: u64, report: &str, document: &str) -> String {
    if is_file_name(document) {
        format!("{ARCHIVE}/{cik}/{}/{document}", report.replace('-', ""))
    } else {
        format!("{ARCHIVE}/{cik}/{report}.txt")
    }
}

fn is_report(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    parts.len() == REPORT_PARTS.len()
        && parts.iter().zip(REPORT_PARTS).all(|(part, digits)| {
            part.len() == digits && part.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn is_file_name(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_alphanumeric())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{Value, json};

    use super::*;

    /// Columns from rows of report, day, period, form and document.
    fn page(rows: &[[&str; 5]]) -> Value {
        let column = |index: usize| rows.iter().map(|row| row[index]).collect::<Vec<_>>();
        json!({
            "accessionNumber": column(0),
            "filingDate": column(1),
            "reportDate": column(2),
            "form": column(3),
            "primaryDocument": column(4),
        })
    }

    fn save(folder: &Path, cik: u64, name: &str, value: &Value) {
        let folder = folder.join(cik.to_string());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(name), value.to_string()).unwrap();
    }

    const NEW: [&str; 5] = [
        "0000000007-10-000001",
        "2010-05-03",
        "2010-03-31",
        "10-Q",
        "q1.htm",
    ];
    const OLD: [[&str; 5]; 5] = [
        [
            "0000000007-97-000004",
            "1997-03-20",
            "1996-12-31",
            "10-K405",
            "",
        ],
        [
            "0000000007-97-000005",
            "1997-04-20",
            "1996-12-31",
            "10-K405/A",
            "",
        ],
        ["0000000007-97-000006", "1997-05-10", "", "10-Q", ""],
        [
            "0000000007-97-000007",
            "1997-08-14",
            "1997-08-14",
            "10-Q",
            "",
        ],
        ["0000000007-97-000008", "1997-08-15", "", "8-K", ""],
    ];

    fn notes() -> Notes {
        toml::from_str(
            r#"
            predecessor = [{ company = "alfa", cik = 5, until = "1996-12-31" }]
            period = [{ report = "0000000007-97-000007", listed = "1997-08-14", period = "1997-06-30" }]
            "#,
        )
        .unwrap()
    }

    fn filers() -> [Filer; 1] {
        [Filer {
            cik: 7,
            from: None,
            until: None,
        }]
    }

    #[test]
    fn two_folders_and_a_predecessor_give_one_list() {
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let files =
            json!([{ "name": "CIK0000000007-submissions-001.json", "filingCount": OLD.len() }]);
        let first = json!({ "filings": { "recent": page(&[NEW]), "files": files } });
        save(one.path(), 7, "CIK0000000007.json", &first);
        let folders = [one.path().to_owned(), two.path().to_owned()];
        assert!(reports(&folders, "alfa", &filers(), &Notes::default()).is_err());

        save(
            two.path(),
            7,
            "CIK0000000007-submissions-001.json",
            &page(&OLD),
        );
        let before = page(&[
            [
                "0000000005-96-000001",
                "1996-05-10",
                "1996-03-31",
                "10-Q",
                "",
            ],
            [
                "0000000005-97-000001",
                "1997-05-10",
                "1997-03-31",
                "10-Q",
                "",
            ],
        ]);
        let before = json!({ "filings": { "recent": before, "files": [] } });
        save(two.path(), 5, "CIK0000000005.json", &before);
        let found = reports(&folders, "alfa", &filers(), &notes()).unwrap();
        let shown: Vec<_> = found
            .listings
            .iter()
            .map(|listing| {
                let address = listing.address.as_deref().unwrap();
                (listing.quarter.to_string(), listing.title.as_str(), address)
            })
            .collect();
        let at = |quarter: &str, form, address| (quarter.to_owned(), form, address);
        assert_eq!(
            shown,
            [
                at(
                    "1996-Q1",
                    "10-Q",
                    "https://www.sec.gov/Archives/edgar/data/5/0000000005-96-000001.txt"
                ),
                at(
                    "1996-Q4",
                    "10-K405",
                    "https://www.sec.gov/Archives/edgar/data/7/0000000007-97-000004.txt"
                ),
                at(
                    "1997-Q2",
                    "10-Q",
                    "https://www.sec.gov/Archives/edgar/data/7/0000000007-97-000007.txt"
                ),
                at(
                    "2010-Q1",
                    "10-Q",
                    "https://www.sec.gov/Archives/edgar/data/7/000000000710000001/q1.htm"
                ),
            ]
        );
        assert_eq!(found.without_period, ["0000000007-97-000006"]);
    }

    #[test]
    fn a_page_that_is_not_complete_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let folders = [folder.path().to_owned()];
        let read = |first: &Value| {
            save(folder.path(), 7, "CIK0000000007.json", first);
            reports(&folders, "alfa", &filers(), &Notes::default())
        };
        let files = json!([{ "name": "CIK0000000007-submissions-001.json", "filingCount": 9 }]);
        save(
            folder.path(),
            7,
            "CIK0000000007-submissions-001.json",
            &page(&OLD),
        );
        assert!(read(&json!({ "filings": { "recent": page(&[NEW]), "files": files } })).is_err());
        let files = json!([{ "name": "../../secret.json", "filingCount": 1 }]);
        assert!(read(&json!({ "filings": { "recent": page(&[NEW]), "files": files } })).is_err());
        let mut short = page(&[NEW]);
        short["form"] = json!([]);
        assert!(read(&json!({ "filings": { "recent": short, "files": [] } })).is_err());
        let strange = page(&[["../7", "2010-05-03", "2010-03-31", "10-Q", ""]]);
        assert!(read(&json!({ "filings": { "recent": strange, "files": [] } })).is_err());
    }

    #[test]
    fn the_tracked_notes_can_be_read() {
        assert!(Notes::tracked().is_ok());
    }
}
