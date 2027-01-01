//! Writes the numbers that the SEC read from the reports of a company of another source.
//!
//! They come from the saved file of the SEC, and nothing here asks a source. The files of the reports of the company
//! do not depend on them.

use std::collections::BTreeMap;

use jiff::civil::Date;
use serde::Deserialize;
use serde_json::value::RawValue;

use super::{folder_of, table};
use crate::files::write_again;
use crate::folders::Folders;
use crate::rows::Exact;
use crate::sec::readings::List;
use crate::{Error, Result};

/// Name of the file of the second reading.
pub const SECOND_READING: &str = "second-reading.parquet";

/// What the second reading of one company has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The company, by its short name.
    pub company: String,
    /// Numbers in the file.
    pub numbers: usize,
    /// How many numbers are not in the file, by their reason.
    pub left_out: BTreeMap<&'static str, usize>,
}

/// The file of the SEC.
#[derive(Deserialize)]
struct Saved<'a> {
    /// The concepts of each taxonomy.
    #[serde(borrow)]
    facts: BTreeMap<String, BTreeMap<String, Concept<'a>>>,
}

#[derive(Deserialize)]
struct Concept<'a> {
    #[serde(borrow)]
    units: BTreeMap<String, Vec<Entry<'a>>>,
}

/// A number, as the SEC writes it.
#[derive(Deserialize)]
struct Entry<'a> {
    start: Option<Date>,
    end: Date,
    /// The text of the number, because a binary number would lose digits.
    #[serde(borrow)]
    val: &'a RawValue,
    accn: String,
    form: String,
    filed: Date,
}

/// A row of the file.
#[derive(Debug)]
pub(super) struct Row<'a> {
    pub accession: &'a str,
    pub form: &'a str,
    pub filed: Date,
    pub taxonomy: &'a str,
    pub tag: &'a str,
    pub unit: &'a str,
    pub start: Option<Date>,
    pub end: Date,
    pub value: Exact,
}

/// Writes the second reading of each company of a source that has one here, or of one company.
///
/// A company without a saved file of the SEC gets no file.
///
/// # Errors
///
/// Fails if a saved file changed or has a wrong form, or if the folder of the files cannot be used.
pub fn write(
    folders: &Folders,
    list: &List,
    source: &str,
    company: Option<&str>,
) -> Result<Vec<Summary>> {
    let mut summaries = Vec::new();
    for reading in &list.reading {
        if reading.source != source || company.is_some_and(|company| company != reading.id) {
            continue;
        }
        let Some(content) = reading.read(folders)? else {
            continue;
        };
        let saved: Saved<'_> = serde_json::from_slice(&content)
            .map_err(Error::form(reading.place(folders).display().to_string()))?;
        let (rows, left_out) = rows(&saved);
        let folder = folder_of(folders, source, &reading.id)?;
        write_again(&folder.join(SECOND_READING), &table::second_reading(&rows)?)?;
        summaries.push(Summary {
            company: reading.id.clone(),
            numbers: rows.len(),
            left_out,
        });
    }
    Ok(summaries)
}

/// Returns the rows in a fixed order, and how many numbers are not there, by their reason.
fn rows<'a>(saved: &'a Saved<'_>) -> (Vec<Row<'a>>, BTreeMap<&'static str, usize>) {
    let mut rows = Vec::new();
    let mut left_out = BTreeMap::new();
    for (taxonomy, concepts) in &saved.facts {
        for (tag, concept) in concepts {
            for (unit, entries) in &concept.units {
                for entry in entries {
                    match number(entry.val.get()) {
                        Ok(value) => rows.push(Row {
                            accession: &entry.accn,
                            form: &entry.form,
                            filed: entry.filed,
                            taxonomy,
                            tag,
                            unit,
                            start: entry.start,
                            end: entry.end,
                            value,
                        }),
                        Err(reason) => *left_out.entry(reason).or_default() += 1,
                    }
                }
            }
        }
    }
    // Equal keys keep the order of the SEC.
    rows.sort_by_key(|row| {
        (
            row.taxonomy,
            row.tag,
            row.unit,
            row.end,
            row.start,
            row.filed,
            row.accession,
            row.form,
        )
    });
    (rows, left_out)
}

/// Reads a JSON value as an exact number that the file can have. The error is the reason that leaves it out.
fn number(text: &str) -> std::result::Result<Exact, &'static str> {
    if !text.starts_with(|first: char| first == '-' || first.is_ascii_digit()) {
        return Err("the value is not a number");
    }
    exact(text)
        .filter(|value| table::fits(*value))
        .ok_or("the number does not fit in 38 digits with 8 decimals")
}

/// Reads a JSON number, which can have an exponent. Returns none if it is too large.
fn exact(text: &str) -> Option<Exact> {
    let (digits, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    digits
        .parse::<Exact>()
        .ok()?
        .shifted(exponent.parse().ok()?)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use jiff::Timestamp;
    use tempfile::tempdir;

    use super::*;
    use crate::extract::tests::{UPDATE, example_folder};
    use crate::rows;
    use crate::sec::readings::Reading;

    /// An invented file, with its entries in no order.
    const SAVED: &str = r#"{"cik": 7, "entityName": "Alfa", "facts": {
  "ifrs-full": {
    "Revenue": {"label": "Revenue", "description": null, "units": {
      "USD": [
        {"start": "2017-01-01", "end": "2017-12-31", "val": 55.5, "accn": "0000000007-18-000001", "fy": 2017, "fp": "FY", "form": "20-F", "filed": "2018-04-26"}],
      "MXN": [
        {"start": "2018-01-01", "end": "2018-12-31", "val": -12345678901234567890.12345678, "accn": "0000000007-19-000001", "fy": null, "fp": null, "form": "20-F/A", "filed": "2019-04-26"},
        {"start": "2017-01-01", "end": "2017-12-31", "val": 1021633535000, "accn": "0000000007-19-000001", "form": "20-F", "filed": "2019-04-26"},
        {"start": "2017-01-01", "end": "2017-12-31", "val": 1021633535000, "accn": "0000000007-18-000001", "form": "20-F", "filed": "2018-04-26", "frame": "CY2017"}]}},
    "Rate": {"units": {"pure": [
        {"end": "2017-12-31", "val": 0.123456789, "accn": "0000000007-18-000001", "form": "20-F", "filed": "2018-04-26"},
        {"end": "2017-12-31", "val": null, "accn": "0000000007-18-000001", "form": "20-F", "filed": "2018-04-26"},
        {"end": "2017-12-31", "val": 7.5e-3, "accn": "0000000007-18-000001", "form": "20-F", "filed": "2018-04-26"}]}}},
  "dei": {"Shares": {"units": {"shares": [
        {"end": "2018-03-31", "val": 100, "accn": "0000000007-18-000001", "form": "20-F", "filed": "2018-04-26"}]}}}}}"#;

    fn list() -> List {
        List {
            site: "https://example.invalid/".to_owned(),
            reading: ["ALFA", "BETA"]
                .into_iter()
                .zip(7..)
                .map(|(id, cik)| Reading {
                    source: "cnbv".to_owned(),
                    id: id.to_owned(),
                    cik,
                })
                .collect(),
        }
    }

    #[test]
    fn the_file_has_each_exact_number_in_a_fixed_order() {
        let place = tempdir().unwrap();
        let folders = Folders::new(place.path(), place.path(), false);
        let list = list();
        list.reading[0]
            .save(&folders, "a", SAVED.as_bytes(), Timestamp::UNIX_EPOCH)
            .unwrap();
        let summaries = write(&folders, &list, "cnbv", None).unwrap();
        assert_eq!(
            summaries,
            [Summary {
                company: "ALFA".to_owned(),
                numbers: 6,
                left_out: BTreeMap::from([
                    ("the number does not fit in 38 digits with 8 decimals", 1),
                    ("the value is not a number", 1),
                ]),
            }],
            "a company without a saved file is not here"
        );

        let source = folders.extracted().join("cnbv");
        assert!(!source.join("BETA").exists());
        let path = source.join("ALFA").join(SECOND_READING);
        let names = [
            "source",
            "accession",
            "form",
            "filed",
            "taxonomy",
            "tag",
            "unit",
            "period_start",
            "period_end",
            "value",
        ];
        let read = |path: &Path| {
            rows::read(path, &names, |row| {
                let start = row.optional_date("period_start")?;
                Ok([
                    row.text("source")?,
                    row.text("accession")?,
                    row.text("form")?,
                    row.date("filed")?.to_string(),
                    row.text("taxonomy")?,
                    row.text("tag")?,
                    row.text("unit")?,
                    start.map_or_else(|| "none".to_owned(), |day| day.to_string()),
                    row.date("period_end")?.to_string(),
                    row.optional_decimal("value")?.unwrap().to_string(),
                ]
                .join(" "))
            })
            .unwrap()
        };
        let found = read(&path);
        assert_eq!(
            found,
            [
                "sec 0000000007-18-000001 20-F 2018-04-26 dei Shares shares none 2018-03-31 100",
                "sec 0000000007-18-000001 20-F 2018-04-26 ifrs-full Rate pure none 2017-12-31 0.0075",
                "sec 0000000007-18-000001 20-F 2018-04-26 ifrs-full Revenue MXN 2017-01-01 2017-12-31 1021633535000",
                "sec 0000000007-19-000001 20-F 2019-04-26 ifrs-full Revenue MXN 2017-01-01 2017-12-31 1021633535000",
                "sec 0000000007-19-000001 20-F/A 2019-04-26 ifrs-full Revenue MXN 2018-01-01 2018-12-31 -12345678901234567890.12345678",
                "sec 0000000007-18-000001 20-F 2018-04-26 ifrs-full Revenue USD 2017-01-01 2017-12-31 55.5",
            ]
        );

        let first = fs::read(&path).unwrap();
        let example = example_folder().join(SECOND_READING);
        if std::env::var_os(UPDATE).is_some() {
            fs::write(&example, &first).unwrap();
        }
        assert_eq!(read(&example), found, "the example for other programs");
        write(&folders, &list, "cnbv", Some("ALFA")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), first, "the same bytes");
        assert!(
            write(&folders, &list, "cnbv", Some("BETA"))
                .unwrap()
                .is_empty()
        );
        assert!(write(&folders, &list, "other", None).unwrap().is_empty());
    }

    #[test]
    fn a_number_is_exact_or_has_a_reason() {
        for (text, value) in [
            ("1.5E3", "1500"),
            ("-25e-2", "-0.25"),
            ("0.00000001", "0.00000001"),
            ("1.0", "1"),
            ("0e-4000000000", "none"),
            ("0e-400", "0"),
            ("1e-9", "none"),
            ("1e30", "none"),
            ("1e400", "none"),
            (
                "999999999999999999999999999999.99999999",
                "999999999999999999999999999999.99999999",
            ),
            ("\"1\"", "none"),
        ] {
            let read = number(text).map_or_else(|_| "none".to_owned(), |value| value.to_string());
            assert_eq!(read, value, "{text}");
        }
    }
}
