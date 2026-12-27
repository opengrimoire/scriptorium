//! Brings what earlier work found into the records. Nothing here talks to a source.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use jiff::Timestamp;
use scriptorium_protocol::Quarter;

use crate::edgar::{Notes, reports};
use crate::grimoire::Grimoire;
use crate::plan::find_source;
use crate::records::{Listing, Records};
use crate::{Error, Result};

const COLUMNS: [&str; 9] = [
    "ticker",
    "issuer",
    "row",
    "received",
    "title",
    "likely",
    "quarter",
    "pass",
    "detail_url",
];

/// Adds the reports of a list that an earlier search of CNBV gave, from a quarter on. Returns how many there are.
///
/// The list has one report in each line, with tabs between its columns. A line without a quarter is not a report.
///
/// # Errors
///
/// Fails if a line has a wrong form. Then nothing is added.
pub fn cnbv(records: &mut Records, path: &Path, from: Quarter) -> Result<usize> {
    let text = fs::read_to_string(path).map_err(Error::at(path))?;
    let companies: Vec<String> = find_source(false, "cnbv")?
        .companies
        .into_iter()
        .map(|company| company.id)
        .collect();
    let mut lines = text.lines();
    let wrong = |number: usize, detail: &str| {
        Error::form(path.display().to_string())(format!("line {number}: {detail}"))
    };
    if lines
        .next()
        .map(|line| line.split('\t').collect::<Vec<_>>())
        != Some(COLUMNS.to_vec())
    {
        return Err(wrong(1, "other columns were expected"));
    }
    let mut found = Vec::new();
    for (index, line) in lines.enumerate() {
        let number = index + 2;
        let fields: Vec<&str> = line.split('\t').collect();
        let [
            company,
            _,
            report,
            received,
            title,
            _,
            quarter,
            pass,
            address,
        ] = fields[..]
        else {
            return Err(wrong(number, "it does not have 9 columns"));
        };
        if quarter.is_empty() {
            continue;
        }
        let quarter: Quarter = quarter
            .parse()
            .map_err(|error| wrong(number, &format!("{error}")))?;
        if quarter < from {
            continue;
        }
        if !companies.iter().any(|known| known == company) {
            return Err(wrong(
                number,
                "the company is not in the file of the source",
            ));
        }
        let listing = Listing {
            report: report.to_owned(),
            company: company.to_owned(),
            quarter,
            received: received.to_owned(),
            title: title.to_owned(),
            address: (!address.is_empty()).then(|| address.to_owned()),
            rank: 0,
        };
        // The first pass found the usual report. The others are possible corrections.
        found.push((pass != "1", listing));
    }
    found.sort_by(|(later, a), (other_later, b)| {
        (later, &a.received, &a.report).cmp(&(other_later, &b.received, &b.report))
    });
    let mut ranks: HashMap<(String, Quarter), u32> = HashMap::new();
    let listings: Vec<Listing> = found
        .into_iter()
        .map(|(_, listing)| {
            let rank = ranks
                .entry((listing.company.clone(), listing.quarter))
                .or_default();
            *rank += 1;
            Listing {
                rank: *rank,
                ..listing
            }
        })
        .collect();
    records.add_listings("cnbv", &listings)?;
    Ok(listings.len())
}

/// What an import of the SEC added.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FromSec {
    /// Reports with a place on the map.
    pub reports: usize,
    /// Reports that the lists show without a period, so they have no place.
    pub without_period: usize,
}

/// Adds the reports in the lists of the SEC, for the companies of Finance Grimoire.
///
/// `folder` has the pages that Finance Grimoire does not have, in a folder for each number of the SEC.
///
/// # Errors
///
/// Fails if a page of a list is missing or has a wrong form. Then nothing is added.
pub fn sec(records: &mut Records, grimoire: &Grimoire, folder: &Path) -> Result<FromSec> {
    let folders = [grimoire.from_sec(), folder.to_owned()];
    let notes = Notes::tracked()?;
    let mut listings = Vec::new();
    let mut without_period = 0;
    for (company, filers) in grimoire.filers()? {
        let found = reports(&folders, &company, &filers, &notes)?;
        without_period += found.without_period.len();
        listings.extend(found.listings);
    }
    records.add_listings("sec", &listings)?;
    Ok(FromSec {
        reports: listings.len(),
        without_period,
    })
}

/// Adds a refusal that happened before this program existed.
///
/// # Errors
///
/// Fails if the source does not exist.
pub fn refusal(records: &mut Records, source: &str, at: Timestamp, detail: &str) -> Result<()> {
    let source = find_source(false, source)?;
    records.add_refusal(source.id, at, detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_pass_goes_first_and_older_quarters_stay_out() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("list.tsv");
        let mut records = Records::open(&folder.path().join("records.db")).unwrap();
        let head = COLUMNS.join("\t");
        let lines = [
            "AMX\t1\t9\t2025-04-20T10:00\tA\tyes\t2025-Q1\t2\t",
            "AMX\t1\t8\t2025-04-28T10:00\tB\tyes\t2025-Q1\t1\thttps://a",
            "AMX\t1\t7\t2015-04-28T10:00\tC\tyes\t2015-Q1\t1\t",
            "AMX\t1\t6\t2015-04-28T10:00\tD\tno\t\t\t",
        ];
        fs::write(&path, format!("{head}\n{}\n", lines.join("\n"))).unwrap();
        let from = "2016-Q1".parse().unwrap();
        for _ in 0..2 {
            assert_eq!(cnbv(&mut records, &path, from).unwrap(), 2);
        }
        let listings = records.listings("cnbv").unwrap();
        let shown: Vec<_> = listings
            .iter()
            .map(|listing| (listing.report.as_str(), listing.rank))
            .collect();
        assert_eq!(shown, [("8", 1), ("9", 2)]);
        fs::write(&path, format!("{head}\nAMX\t1\n")).unwrap();
        assert!(cnbv(&mut records, &path, from).is_err());
    }
}
