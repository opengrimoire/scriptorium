//! Writes what funds of the United States held of the shares of a company of another source.
//!
//! The rows come from the data sets of the SEC that are here, and nothing here asks a source. Each row is what one
//! fund wrote about one holding on one day. The files of the reports of the company do not depend on them.

use std::collections::BTreeMap;
use std::{fs, io};

use jiff::civil::Date;

use super::{folder_of, table};
use crate::files::write_again;
use crate::folders::Folders;
use crate::sec::holdings::List;
use crate::{Error, Result};

/// Name of the file of the holdings of funds.
pub const FUND_HOLDINGS: &str = "fund-holdings.parquet";

/// The months, as the SEC writes them in a day.
const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];

const NO_REPORT_DAY: &str = "the day of the report cannot be read";
const NO_FILING_DAY: &str = "the day of the filing cannot be read";
const NO_REPORT: &str = "the data set does not have the report of the holding";
const NO_FORM: &str = "the row has another form";

/// What the file of one company has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The company, by its short name.
    pub company: String,
    /// Holdings in the file.
    pub holdings: usize,
    /// How many holdings are not in the file, by their reason.
    pub left_out: BTreeMap<&'static str, usize>,
}

/// A row of the file.
#[derive(Debug)]
pub(super) struct Row<'a> {
    /// Name of the data set of the SEC.
    pub data_set: String,
    pub accession: &'a str,
    pub form: &'a str,
    pub filed: Date,
    /// The day that the report describes.
    pub reported: Date,
    /// What the SEC calls the holding in the data set.
    pub holding: &'a str,
    pub isin: &'a str,
    pub issuer: &'a str,
    pub title: &'a str,
    pub kind: &'a str,
    pub balance: &'a str,
    pub unit: &'a str,
    pub currency: &'a str,
    /// The value in dollars.
    pub value: &'a str,
    pub exchange_rate: &'a str,
    /// Name of the fund, and what the SEC calls it. A fund without a series has none.
    pub fund: &'a str,
    pub series: &'a str,
    /// The company that sent the report for its funds, and its number at the SEC.
    pub registrant: &'a str,
    pub registrant_cik: &'a str,
}

/// Writes the holdings of funds for each listed company of a source, or for one company.
///
/// A company has no file if no data set is here, or if no fund held its shares. A file that an earlier run wrote
/// for it is removed, because the rows of the data sets stay and the file can be written again from them.
///
/// # Errors
///
/// Fails if the saved rows have a wrong form, or if the folder of the files cannot be used.
pub fn write(
    folders: &Folders,
    list: &List,
    source: &str,
    company: Option<&str>,
) -> Result<Vec<Summary>> {
    let sets = list.rows(folders)?;
    let mut summaries = Vec::new();
    for share in &list.share {
        if share.source != source || company.is_some_and(|company| company != share.id) {
            continue;
        }
        let mut rows = Vec::new();
        let mut left_out = BTreeMap::new();
        for (set, cut) in &sets {
            for fields in cut.iter().filter(|fields| share.isin.contains(&fields[0])) {
                match row(set.name(), fields) {
                    Ok(row) => rows.push(row),
                    Err(reason) => *left_out.entry(reason).or_default() += 1,
                }
            }
        }
        // Equal keys keep the order of the data sets.
        rows.sort_by_key(|row| (row.reported, row.accession, row.holding));
        let place = folder_of(folders, source, &share.id)?.join(FUND_HOLDINGS);
        if rows.is_empty() {
            // A file of an earlier list would still say that funds hold the share.
            match fs::remove_file(&place) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    return Err(Error::at(&place)(error));
                }
                _ => {}
            }
        } else {
            write_again(&place, &table::fund_holdings(&rows)?)?;
        }
        if sets.is_empty() {
            continue;
        }
        summaries.push(Summary {
            company: share.id.clone(),
            holdings: rows.len(),
            left_out,
        });
    }
    Ok(summaries)
}

/// Returns the row of a holding, or the reason why it has none.
fn row(data_set: String, fields: &[String]) -> std::result::Result<Row<'_>, &'static str> {
    let [
        isin,
        issuer,
        title,
        reported,
        filed,
        form,
        accession,
        holding,
        balance,
        unit,
        currency,
        value,
        exchange_rate,
        kind,
        fund,
        series,
        registrant,
        registrant_cik,
    ] = fields
    else {
        return Err(NO_FORM);
    };
    if reported.is_empty() && filed.is_empty() {
        return Err(NO_REPORT);
    }
    Ok(Row {
        data_set,
        accession,
        form,
        reported: day(reported).ok_or(NO_REPORT_DAY)?,
        filed: day(filed).ok_or(NO_FILING_DAY)?,
        holding,
        isin,
        issuer,
        title,
        kind,
        fund,
        series,
        registrant,
        registrant_cik,
        balance,
        unit,
        currency,
        value,
        exchange_rate,
    })
}

/// Reads a day as the SEC writes it in the data sets, for example `30-JUN-2026`, or as `2026-06-30`.
fn day(text: &str) -> Option<Date> {
    if let Ok(day) = text.parse() {
        return Some(day);
    }
    let mut parts = text.split('-');
    let (day, month, year) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let month = MONTHS
        .iter()
        .position(|name| name.eq_ignore_ascii_case(month))?;
    Date::new(
        year.parse().ok()?,
        i8::try_from(month + 1).ok()?,
        day.parse().ok()?,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::Path;

    use parquet::file::reader::{FileReader, SerializedFileReader};
    use parquet::record::RowAccessor;
    use tempfile::tempdir;

    use super::*;
    use crate::extract::tests::{UPDATE, example_folder};
    use crate::sec::data_set::example::{ABSENT, ALFA, BETA, FIRST, SECOND, data_set, zip};
    use crate::sec::holdings::tests::{list, save};

    #[test]
    fn each_company_gets_what_funds_held_of_its_shares() {
        let home = tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let list = list("http://localhost");
        assert!(write(&folders, &list, "cnbv", None).unwrap().is_empty());

        // The same rows in two data sets, as a report that a fund sends again is in the next one too.
        save(&folders, "2026-Q2", &data_set());
        save(&folders, "2026-Q3", &data_set());
        assert_eq!(list.cut_missing(&folders).unwrap().len(), 2);

        let summaries = write(&folders, &list, "cnbv", None).unwrap();
        let alfa = Summary {
            company: "ALFA".to_owned(),
            holdings: 4,
            left_out: BTreeMap::from([(NO_REPORT, 2)]),
        };
        let beta = Summary {
            company: "BETA".to_owned(),
            holdings: 2,
            left_out: BTreeMap::new(),
        };
        let gama = Summary {
            company: "GAMA".to_owned(),
            holdings: 0,
            left_out: BTreeMap::new(),
        };
        assert_eq!(summaries, [alfa.clone(), beta, gama]);
        assert_eq!(
            write(&folders, &list, "cnbv", Some("ALFA")).unwrap(),
            [alfa]
        );
        assert!(write(&folders, &list, "sec", None).unwrap().is_empty());

        let folder = folders.extracted().join("cnbv");
        assert!(!folder.join("GAMA").exists());
        let file = File::open(folder.join("ALFA").join(FUND_HOLDINGS)).unwrap();
        let rows: Vec<_> = SerializedFileReader::new(file)
            .unwrap()
            .get_row_iter(None)
            .unwrap()
            .map(std::result::Result::unwrap)
            .collect();
        let texts = |column| -> Vec<&str> {
            rows.iter()
                .map(|row| row.get_string(column).map_or("", String::as_str))
                .collect()
        };
        assert_eq!(texts(0), ["sec"; 4]);
        assert_eq!(texts(1), ["2026q2", "2026q3", "2026q2", "2026q3"]);
        assert_eq!(texts(2), [FIRST, FIRST, SECOND, SECOND]);
        assert_eq!(texts(3), ["NPORT-P", "NPORT-P", "NPORT-P/A", "NPORT-P/A"]);
        assert_eq!(texts(7), [ALFA; 4]);
        assert_eq!(texts(11), ["1000.00", "1000.00", "400", "400"]);
        assert_eq!(texts(14), ["2500.50", "2500.50", "1000.2", "1000.2"]);
        assert_eq!(texts(15), ["", "", "18.50123456789", "18.50123456789"]);
        assert_eq!(
            texts(16),
            ["Fondo Uno", "Fondo Uno", "Fondo Dos", "Fondo Dos"]
        );
        assert_eq!(texts(17), ["S000000001", "S000000001", "", ""]);
        assert_eq!(texts(18), ["Casa Uno", "Casa Uno", "Casa Dos", "Casa Dos"]);
        assert_eq!(
            texts(19),
            ["0000000011", "0000000011", "0000000012", "0000000012"]
        );
        let first = rows[0].to_string();
        assert!(
            first.contains("filed: 2026-08-28") && first.contains("reported: 2026-06-30"),
            "{first}"
        );
        assert!(first.contains("exchange_rate: null"), "{first}");
        assert!(!first.contains(ABSENT) && !first.contains(BETA));

        let before = fs::read(folder.join("ALFA").join(FUND_HOLDINGS)).unwrap();
        write(&folders, &list, "cnbv", None).unwrap();
        let again = fs::read(folder.join("ALFA").join(FUND_HOLDINGS)).unwrap();
        assert_eq!(before, again, "the same rows give the same file");
    }

    /// A data set where nine funds hold the share of ALFA at the end of three months. In June one fund is far from
    /// the others, one gives a principal amount, one gives the exchange rate in the other direction and one gives
    /// none. May has three funds. In April two funds report another day.
    fn months() -> Vec<u8> {
        const JUNE: [(&str, &str, &str, &str, &str); 9] = [
            ("1000", "NS", "MXN", "2500.00", "18.5"),
            ("400", "NS", "MXN", "1000.00", "18.5"),
            ("12345", "NS", "MXN", "30862.50", "18.5"),
            ("10", "NS", "MXN", "25.01", "18.51"),
            ("2000000", "NS", "MXN", "4990000", "18.5"),
            ("100", "NS", "MXN", "310", "18.5"),
            ("5000", "PA", "USD", "4900", ""),
            ("800", "NS", "MXN", "2000", "0.054054"),
            ("300", "NS", "USD", "750", ""),
        ];
        const MAY: [(&str, &str, &str, &str, &str); 3] = [
            ("1000", "NS", "MXN", "2450", "18.2"),
            ("400", "NS", "MXN", "980", "18.2"),
            ("12345", "NS", "MXN", "30245.25", "18.2"),
        ];
        const APRIL: [(&str, &str, &str, &str, &str); 7] = [
            ("1000", "NS", "MXN", "2400", "18"),
            ("400", "NS", "MXN", "960", "18"),
            ("12345", "NS", "MXN", "29628", "18"),
            ("10", "NS", "MXN", "24", "18"),
            ("2000000", "NS", "MXN", "4800000", "18"),
            ("100", "NS", "MXN", "238", "18"),
            ("5000", "NS", "MXN", "11900", "18"),
        ];
        let mut tables = [
            String::from("HOLDING_ID\tIDENTIFIER_ISIN\n"),
            String::from(
                "ACCESSION_NUMBER\tHOLDING_ID\tISSUER_NAME\tISSUER_TITLE\tBALANCE\tUNIT\tCURRENCY_CODE\t\
                 CURRENCY_VALUE\tEXCHANGE_RATE\tASSET_CAT\n",
            ),
            String::from("ACCESSION_NUMBER\tREPORT_DATE\tFILING_DATE\tSUB_TYPE\n"),
            String::from("ACCESSION_NUMBER\tSERIES_NAME\tSERIES_ID\n"),
            String::from("ACCESSION_NUMBER\tREGISTRANT_NAME\tCIK\n"),
        ];
        for (month, filed, held) in [
            (4, "29-JUN-2026", &APRIL[..]),
            (5, "28-JUL-2026", &MAY[..]),
            (6, "28-AUG-2026", &JUNE[..]),
        ] {
            for (fund, (balance, unit, currency, value, rate)) in (1..).zip(held) {
                let accession = format!("{fund:010}-26-{:06}", month * 100 + fund);
                let holding = month * 1000 + fund;
                let reported = match (month, fund) {
                    (4, 6 | 7) => "29-APR-2026",
                    (4, _) => "30-APR-2026",
                    (5, _) => "29-MAY-2026",
                    _ => "30-JUN-2026",
                };
                tables[0] += &format!("{holding}\t{ALFA}\n");
                tables[1] += &format!(
                    "{accession}\t{holding}\tAlfa SAB de CV\tALFA A\t{balance}\t{unit}\t{currency}\t{value}\t{rate}\tEC\n"
                );
                tables[2] += &format!("{accession}\t{reported}\t{filed}\tNPORT-P\n");
                tables[3] += &format!("{accession}\tFondo {fund}\tS{fund:09}\n");
                tables[4] += &format!("{accession}\tCasa {fund}\t{fund:010}\n");
            }
        }
        let names = [
            "IDENTIFIERS.tsv",
            "FUND_REPORTED_HOLDING.tsv",
            "SUBMISSION.tsv",
            "FUND_REPORTED_INFO.tsv",
            "REGISTRANT.tsv",
        ];
        let files: Vec<(&str, &[u8])> = names
            .into_iter()
            .zip(tables.iter().map(String::as_bytes))
            .collect();
        zip(&files)
    }

    /// Returns the rows of a file as texts.
    fn read(path: &Path) -> Vec<String> {
        SerializedFileReader::new(File::open(path).unwrap())
            .unwrap()
            .get_row_iter(None)
            .unwrap()
            .map(|row| row.unwrap().to_string())
            .collect()
    }

    #[test]
    fn the_file_of_the_example_has_three_months_of_nine_funds() {
        let home = tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let list = list("http://localhost");
        save(&folders, "2026-Q3", &months());
        let cuts = list.cut_missing(&folders).unwrap();
        assert!(cuts[0].1.without.is_empty() && cuts[0].1.unread_lines == 0);
        let summaries = write(&folders, &list, "cnbv", Some("ALFA")).unwrap();
        assert_eq!(
            (summaries[0].holdings, summaries[0].left_out.len()),
            (19, 0)
        );

        let path = folders.extracted().join("cnbv/ALFA").join(FUND_HOLDINGS);
        let found = read(&path);
        assert!(found[0].contains("reported: 2026-04-29"), "{}", found[0]);
        assert!(found[18].contains("fund: \"Fondo 9\""), "{}", found[18]);
        let example = example_folder().join(FUND_HOLDINGS);
        if std::env::var_os(UPDATE).is_some() {
            fs::copy(&path, &example).unwrap();
        }
        assert_eq!(read(&example), found, "the example for other programs");
    }
    #[test]
    fn a_file_of_an_earlier_list_is_removed_if_the_company_has_no_rows_now() {
        let home = tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let mut list = list("http://localhost");
        save(&folders, "2026-Q3", &data_set());
        list.cut_missing(&folders).unwrap();
        write(&folders, &list, "cnbv", None).unwrap();
        let folder = folders.extracted().join("cnbv");
        let (alfa, beta) = (folder.join("ALFA"), folder.join("BETA"));
        assert!(alfa.join(FUND_HOLDINGS).exists() && beta.join(FUND_HOLDINGS).exists());

        // The share of BETA was wrong in the list, and no fund holds the right one.
        for share in &mut list.share {
            if share.id == "BETA" {
                share.isin = vec!["MX0000000009".to_owned()];
            }
        }
        let summaries = write(&folders, &list, "cnbv", None).unwrap();
        assert_eq!(summaries[1].holdings, 0);
        assert!(!beta.join(FUND_HOLDINGS).exists());
        assert!(alfa.join(FUND_HOLDINGS).exists());
    }

    #[test]
    fn a_day_is_read_as_the_sec_writes_it() {
        let date = |year, month, day| Date::new(year, month, day).ok();
        assert_eq!(day("30-JUN-2026"), date(2026, 6, 30));
        assert_eq!(day("01-jan-2020"), date(2020, 1, 1));
        assert_eq!(day("9-Dec-2019"), date(2019, 12, 9));
        assert_eq!(day("2026-06-30"), date(2026, 6, 30));
        for wrong in [
            "",
            "31-JUN-2026",
            "30-JUNE-2026",
            "30-JUN-2026-1",
            "30/06/2026",
            "JUN-30-2026",
        ] {
            assert_eq!(day(wrong), None, "{wrong}");
        }
    }
}
