//! Reads a data set of the SEC with what funds hold, and cuts the rows of some shares out of it.
//!
//! A data set is a ZIP with tables of tab-separated text. Three of them are needed: the identifiers of each holding,
//! the holdings, and the reports that the holdings come from. Two more name the fund of each report and the company
//! that sent it. Nothing here asks a source.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek};
use std::path::Path;

use zip::ZipArchive;

use crate::{Error, Result};

/// Table with the identifiers of each holding.
const IDENTIFIERS: &str = "IDENTIFIERS.tsv";
/// Table with the holdings of each report.
const HOLDINGS: &str = "FUND_REPORTED_HOLDING.tsv";
/// Table with the reports.
const REPORTS: &str = "SUBMISSION.tsv";

/// The columns that are read from each table, in the order in which a row gives them.
const OF_IDENTIFIERS: [&str; 2] = ["HOLDING_ID", "IDENTIFIER_ISIN"];
const OF_HOLDINGS: [&str; 10] = [
    "HOLDING_ID",
    "ACCESSION_NUMBER",
    "ASSET_CAT",
    "ISSUER_NAME",
    "ISSUER_TITLE",
    "BALANCE",
    "UNIT",
    "CURRENCY_CODE",
    "CURRENCY_VALUE",
    "EXCHANGE_RATE",
];
const OF_REPORTS: [&str; 4] = ["ACCESSION_NUMBER", "REPORT_DATE", "FILING_DATE", "SUB_TYPE"];
/// Table with the fund of each report. A data set without it in this form is read without the names of the funds.
const FUNDS: &str = "FUND_REPORTED_INFO.tsv";
const OF_FUNDS: [&str; 3] = ["ACCESSION_NUMBER", "SERIES_NAME", "SERIES_ID"];
/// Table with the company that sent each report for its funds. It is read like the table of the funds.
const REGISTRANTS: &str = "REGISTRANT.tsv";
const OF_REGISTRANTS: [&str; 3] = ["ACCESSION_NUMBER", "REGISTRANT_NAME", "CIK"];

/// The columns of a row that was cut out, in their order. The texts are the ones of the data set.
pub(crate) const COLUMNS: [&str; 18] = [
    "isin",
    "issuer",
    "title",
    "reported",
    "filed",
    "form",
    "accession",
    "holding",
    "balance",
    "unit",
    "currency",
    "value",
    "exchange_rate",
    "kind",
    "fund",
    "series",
    "registrant",
    "registrant_cik",
];

/// Size of the buffer for a table. The tables have millions of lines.
const BUFFER: usize = 1024 * 1024;
/// The mark that some programs put at the start of a text in UTF-8.
const MARK: &[u8] = b"\xEF\xBB\xBF";
/// Most bytes of one line of a table. A line of the tables has some hundreds, so a longer one is not a line.
const LONGEST_LINE: u64 = 1024 * 1024;

/// Which holdings are cut out.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wanted<'a> {
    /// A holding is wanted if its ISIN starts with one of these.
    pub countries: &'a [String],
    /// And if its kind is one of these.
    pub kinds: &'a [String],
}

/// What was cut out of a data set.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Cut {
    /// The rows, in the order of the table of the holdings. Each one has the columns of [`COLUMNS`].
    pub rows: Vec<Vec<String>>,
    /// Lines that were not used: a line with another number of columns than its table names, and the lines that
    /// give two wanted shares to one holding.
    pub unread_lines: u64,
    /// The reason for each table with names that the data set does not have in the known form. Its columns are
    /// empty in every row.
    pub without: Vec<String>,
}

/// Says why a file is not a complete ZIP, or nothing if it is one. The list of the files of a ZIP is at its end, so
/// a file that lost its end is not one.
pub(crate) fn broken(path: &Path) -> Option<String> {
    open(path)
        .err()
        .map(|error| format!("expected a ZIP with the tables of the holdings of funds: {error}"))
}

/// Cuts the rows of the wanted holdings out of a data set.
///
/// # Errors
///
/// Fails if the file is not a data set, or if it cannot be read to its end.
pub(crate) fn cut(path: &Path, wanted: Wanted<'_>) -> Result<Cut> {
    let mut archive = open(path)?;
    let mut cut = Cut::default();

    let mut shares: HashMap<Vec<u8>, Option<String>> = HashMap::new();
    let mut rows = Rows::new(&mut archive, IDENTIFIERS, &OF_IDENTIFIERS)?;
    while let Some(row) = rows.next()? {
        let isin = row[1];
        if !wanted
            .countries
            .iter()
            .any(|country| isin.starts_with(country.as_bytes()))
        {
            continue;
        }
        match shares.entry(row[0].to_vec()) {
            Entry::Vacant(place) => {
                place.insert(Some(text(isin)));
            }
            Entry::Occupied(mut place) => {
                let same = place
                    .get()
                    .as_ref()
                    .is_some_and(|known| known.as_bytes() == isin);
                if !same {
                    // Two wanted shares for one holding: no line says which one the fund holds.
                    cut.unread_lines += if place.insert(None).is_some() { 2 } else { 1 };
                }
            }
        }
    }
    cut.unread_lines += rows.unread;
    drop(rows);

    let mut held = Vec::new();
    let mut rows = Rows::new(&mut archive, HOLDINGS, &OF_HOLDINGS)?;
    while let Some(row) = rows.next()? {
        let Some(Some(isin)) = shares.get(row[0]) else {
            continue;
        };
        if wanted.kinds.iter().any(|kind| kind.as_bytes() == row[2]) {
            held.push((
                isin.clone(),
                row.iter().map(|field| text(field)).collect::<Vec<_>>(),
            ));
        }
    }
    cut.unread_lines += rows.unread;
    drop(rows);

    let accessions: HashSet<&str> = held.iter().map(|(_, row)| row[1].as_str()).collect();
    let reports: HashMap<String, [String; 3]> = by_report(
        Rows::new(&mut archive, REPORTS, &OF_REPORTS)?,
        &accessions,
        &mut cut.unread_lines,
    )?;
    // The names are not needed for a price, so a data set without them is still read.
    let mut named = |table, columns: &[&str]| match Rows::new(&mut archive, table, columns) {
        Ok(rows) => by_report(rows, &accessions, &mut cut.unread_lines),
        Err(error) => {
            cut.without.push(error.to_string());
            Ok(HashMap::new())
        }
    };
    let funds: HashMap<String, [String; 2]> = named(FUNDS, &OF_FUNDS)?;
    let registrants: HashMap<String, [String; 2]> = named(REGISTRANTS, &OF_REGISTRANTS)?;
    drop(named);
    drop(accessions);

    for (isin, row) in held {
        // A holding without its report keeps empty days, so that nothing leaves without a word.
        let [reported, filed, form] = reports.get(&row[1]).cloned().unwrap_or_default();
        let [fund, series] = funds.get(&row[1]).cloned().unwrap_or_default();
        let [registrant, cik] = registrants.get(&row[1]).cloned().unwrap_or_default();
        let [
            holding,
            accession,
            kind,
            issuer,
            title,
            balance,
            unit,
            currency,
            value,
            rate,
        ] = <[String; 10]>::try_from(row).map_err(|_| wrong(path)("a row has another size"))?;
        cut.rows.push(vec![
            isin, issuer, title, reported, filed, form, accession, holding, balance, unit,
            currency, value, rate, kind, fund, series, registrant, cik,
        ]);
    }
    Ok(cut)
}

/// Reads some columns of a table for some reports. The first wanted column has the number of the report.
fn by_report<R: BufRead, const N: usize>(
    mut rows: Rows<R>,
    accessions: &HashSet<&str>,
    unread: &mut u64,
) -> Result<HashMap<String, [String; N]>> {
    let mut found = HashMap::new();
    while let Some(row) = rows.next()? {
        let accession = text(row[0]);
        if accessions.contains(accession.as_str()) {
            found.insert(accession, std::array::from_fn(|place| text(row[place + 1])));
        }
    }
    *unread += rows.unread;
    Ok(found)
}

fn open(path: &Path) -> Result<ZipArchive<File>> {
    let file = File::open(path).map_err(Error::at(path))?;
    ZipArchive::new(file).map_err(wrong(path))
}

fn wrong<E: std::fmt::Display>(path: &Path) -> impl Fn(E) -> Error {
    let name = path.display().to_string();
    move |error| Error::form(name.clone())(error.to_string())
}

/// Returns a text of the data set. Bytes that are not UTF-8 become the replacement character.
fn text(field: &[u8]) -> String {
    String::from_utf8_lossy(field).into_owned()
}

/// The rows of one table, with only the columns that were asked for.
struct Rows<R> {
    reader: R,
    /// Place of each wanted column in a line.
    places: Vec<usize>,
    /// Columns that the table names.
    width: usize,
    line: Vec<u8>,
    unread: u64,
    name: String,
}

impl<'a> Rows<Box<dyn BufRead + 'a>> {
    /// Opens a table and reads its first line, which names the columns.
    fn new<S: Read + Seek>(
        archive: &'a mut ZipArchive<S>,
        table: &str,
        columns: &[&str],
    ) -> Result<Self> {
        let missing = |what: String| Error::form("a data set")(what);
        // The tables can be in a folder.
        let index = archive
            .file_names_raw()
            .position(|name| name.rsplit(|byte| *byte == b'/').next() == Some(table.as_bytes()))
            .ok_or_else(|| missing(format!("it has no table {table}")))?;
        let file = archive
            .by_index(index)
            .map_err(|error| missing(format!("{table}: {error}")))?;
        let mut rows = Rows {
            reader: Box::new(BufReader::with_capacity(BUFFER, file)) as Box<dyn BufRead + 'a>,
            places: Vec::new(),
            width: 0,
            line: Vec::new(),
            unread: 0,
            name: table.to_owned(),
        };
        if !rows.read_line()? {
            return Err(missing(format!("the table {table} is empty")));
        }
        // Some programs put a mark of the encoding before the first name.
        let names = rows.line.strip_prefix(MARK).unwrap_or(&rows.line);
        let head: Vec<&[u8]> = names.split(|byte| *byte == b'\t').collect();
        rows.width = head.len();
        rows.places = columns
            .iter()
            .map(|column| {
                head.iter()
                    .position(|name| *name == column.as_bytes())
                    .ok_or_else(|| missing(format!("the table {table} has no column {column}")))
            })
            .collect::<Result<_>>()?;
        Ok(rows)
    }
}

impl<R: BufRead> Rows<R> {
    /// Reads the next line without its end. Returns false at the end of the table.
    fn read_line(&mut self) -> Result<bool> {
        self.line.clear();
        let wrong = |detail: String| Error::form(format!("the table {}", self.name))(detail);
        // One more byte than the limit tells a longer line from a line of exactly the limit.
        let read = (&mut self.reader)
            .take(LONGEST_LINE + 1)
            .read_until(b'\n', &mut self.line)
            .map_err(|error| wrong(error.to_string()))?;
        if read as u64 > LONGEST_LINE && self.line.last() != Some(&b'\n') {
            return Err(wrong(format!("a line has more than {LONGEST_LINE} bytes")));
        }
        while matches!(self.line.last(), Some(b'\n' | b'\r')) {
            self.line.pop();
        }
        Ok(read > 0)
    }

    /// Returns the wanted columns of the next row, or none at the end. A line with another number of columns than the
    /// table names is counted and left, because its columns cannot be told apart.
    fn next(&mut self) -> Result<Option<Vec<&[u8]>>> {
        loop {
            if !self.read_line()? {
                return Ok(None);
            }
            if self.line.is_empty() {
                continue;
            }
            if self.line.split(|byte| *byte == b'\t').count() == self.width {
                break;
            }
            self.unread += 1;
        }
        let fields: Vec<&[u8]> = self.line.split(|byte| *byte == b'\t').collect();
        Ok(Some(
            self.places.iter().map(|place| fields[*place]).collect(),
        ))
    }
}

/// An invented data set for tests.
#[cfg(test)]
pub(crate) mod example {
    use std::io::{Cursor, Write};

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::{FUNDS, HOLDINGS, IDENTIFIERS, REGISTRANTS, REPORTS};

    /// The report of the first fund.
    pub(crate) const FIRST: &str = "0000000001-26-000001";
    /// The report of the second fund.
    pub(crate) const SECOND: &str = "0000000002-26-000002";
    /// A report that the data set does not have.
    pub(crate) const ABSENT: &str = "0000000003-26-000003";
    /// The share of the invented company ALFA.
    pub(crate) const ALFA: &str = "MX01AA000001";
    /// The share of the invented company BETA.
    pub(crate) const BETA: &str = "MXP000000002";

    const OF_IDENTIFIERS: &str = "HOLDING_ID\tIDENTIFIERS_ID\tIDENTIFIER_ISIN\tIDENTIFIER_TICKER";
    const OF_HOLDINGS: &str = "ACCESSION_NUMBER\tHOLDING_ID\tISSUER_NAME\tISSUER_LEI\tISSUER_TITLE\tISSUER_CUSIP\t\
        BALANCE\tUNIT\tOTHER_UNIT_DESC\tCURRENCY_CODE\tCURRENCY_VALUE\tEXCHANGE_RATE\tPERCENTAGE\tPAYOFF_PROFILE\t\
        ASSET_CAT";
    const OF_REPORTS: &str =
        "ACCESSION_NUMBER\tFILING_DATE\tFILE_NUM\tSUB_TYPE\tREPORT_ENDING_PERIOD\tREPORT_DATE";

    /// Makes a ZIP with some files.
    pub(crate) fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    /// Makes a table from the line of its names and its rows.
    pub(crate) fn table(names: &str, rows: &[&[&str]]) -> Vec<u8> {
        let mut text = format!("{names}\n");
        for row in rows {
            text.push_str(&row.join("\t"));
            text.push('\n');
        }
        text.into_bytes()
    }

    /// The table of the identifiers: four holdings of ALFA, one of BETA, one of another country, and one that no
    /// fund has.
    pub(crate) fn identifiers() -> Vec<u8> {
        table(
            OF_IDENTIFIERS,
            &[
                &["1001", "1", ALFA, "ALFAA"],
                &["1002", "2", ALFA, ""],
                &["1003", "3", "US0000000001", "OTH"],
                &["1004", "4", ALFA, ""],
                &["1005", "5", BETA, ""],
                &["1006", "6", ALFA, ""],
                &["1999", "7", ALFA, ""],
            ],
        )
    }

    /// The table of the holdings. One is a debt, one has a report that the data set does not have, and one line is
    /// broken.
    pub(crate) fn holdings() -> Vec<u8> {
        let share = |accession, holding, issuer, title, balance, currency, value, rate, kind| {
            [
                accession, holding, issuer, "", title, "", balance, "NS", "", currency, value,
                rate, "0.5", "Long", kind,
            ]
        };
        table(
            OF_HOLDINGS,
            &[
                &share(
                    FIRST,
                    "1001",
                    "Alfa SAB de CV",
                    "ALFA A",
                    "1000.00",
                    "USD",
                    "2500.50",
                    "",
                    "EC",
                ),
                &share(
                    SECOND,
                    "1002",
                    "ALFA S.A.B.",
                    "Alfa Ser A",
                    "400",
                    "MXN",
                    "1000.2",
                    "18.50123456789",
                    "EC",
                ),
                &share(
                    FIRST,
                    "1003",
                    "Other Inc",
                    "Common",
                    "5",
                    "USD",
                    "50",
                    "",
                    "EC",
                ),
                &share(
                    SECOND,
                    "1004",
                    "Alfa SAB de CV",
                    "ALFA 5.25 2030",
                    "5000",
                    "USD",
                    "4900",
                    "",
                    "DBT",
                ),
                &share(
                    SECOND,
                    "1005",
                    "Beta",
                    "BETA PREF",
                    "10",
                    "USD",
                    "30",
                    "",
                    "EP",
                ),
                &share(
                    ABSENT, "1006", "Alfa", "ALFA A", "7", "USD", "17.5", "", "EC",
                ),
                &[FIRST, "1007", "a broken line"],
            ],
        )
    }

    /// The table of the reports of two funds and of one more that holds nothing of the countries.
    pub(crate) fn reports() -> Vec<u8> {
        table(
            OF_REPORTS,
            &[
                &[
                    FIRST,
                    "28-AUG-2026",
                    "811-00001",
                    "NPORT-P",
                    "31-DEC-2026",
                    "30-JUN-2026",
                ],
                &[
                    SECOND,
                    "27-AUG-2026",
                    "811-00002",
                    "NPORT-P/A",
                    "31-DEC-2026",
                    "30-JUN-2026",
                ],
                &[
                    "0000000009-26-000009",
                    "26-AUG-2026",
                    "811-00009",
                    "NPORT-P",
                    "31-DEC-2026",
                    "30-JUN-2026",
                ],
            ],
        )
    }

    /// The table of the funds. The second fund has no series.
    pub(crate) fn funds() -> Vec<u8> {
        table(
            "ACCESSION_NUMBER\tSERIES_NAME\tSERIES_ID\tSERIES_LEI\tTOTAL_ASSETS",
            &[
                &[FIRST, "Fondo Uno", "S000000001", "", "1000000"],
                &[SECOND, "Fondo Dos", "", "", "500"],
            ],
        )
    }

    /// The table of the companies that sent the reports.
    pub(crate) fn registrants() -> Vec<u8> {
        table(
            "ACCESSION_NUMBER\tCIK\tREGISTRANT_NAME\tFILE_NUM",
            &[
                &[FIRST, "0000000011", "Casa Uno", "811-00001"],
                &[SECOND, "0000000012", "Casa Dos", "811-00002"],
            ],
        )
    }

    /// The invented data set, with its tables in a folder as some data sets of the SEC have them.
    pub(crate) fn data_set() -> Vec<u8> {
        zip(&[
            ("2026q3_nport/readme.htm", b"<html></html>"),
            (&format!("2026q3_nport/{REPORTS}"), &reports()),
            (&format!("2026q3_nport/{REGISTRANTS}"), &registrants()),
            (&format!("2026q3_nport/{FUNDS}"), &funds()),
            (&format!("2026q3_nport/{HOLDINGS}"), &holdings()),
            (&format!("2026q3_nport/{IDENTIFIERS}"), &identifiers()),
        ])
    }

    /// The rows that the cut of the invented data set has, for the country `MX` and the kinds `EC` and `EP`. The
    /// columns are apart by `|` here.
    pub(crate) fn rows() -> Vec<Vec<String>> {
        let one = "Fondo Uno|S000000001|Casa Uno|0000000011";
        let two = "Fondo Dos||Casa Dos|0000000012";
        let days = "30-JUN-2026|28-AUG-2026|NPORT-P";
        let later = "30-JUN-2026|27-AUG-2026|NPORT-P/A";
        [
            format!("{ALFA}|Alfa SAB de CV|ALFA A|{days}|{FIRST}|1001|1000.00|NS|USD|2500.50||EC|{one}"),
            format!("{ALFA}|ALFA S.A.B.|Alfa Ser A|{later}|{SECOND}|1002|400|NS|MXN|1000.2|18.50123456789|EC|{two}"),
            format!("{BETA}|Beta|BETA PREF|{later}|{SECOND}|1005|10|NS|USD|30||EP|{two}"),
            format!("{ALFA}|Alfa|ALFA A||||{ABSENT}|1006|7|NS|USD|17.5||EC||||"),
        ]
        .iter()
        .map(|row| row.split('|').map(str::to_owned).collect())
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::example::{self, data_set, holdings, identifiers, reports, rows, table, zip};
    use super::*;

    fn wanted<'a>(countries: &'a [String], kinds: &'a [String]) -> Wanted<'a> {
        Wanted { countries, kinds }
    }

    fn texts(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| (*text).to_owned()).collect()
    }

    #[test]
    fn a_cut_has_the_shares_of_the_wanted_countries_as_the_funds_wrote_them() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("set.zip");
        fs::write(&path, data_set()).unwrap();
        assert_eq!(broken(&path), None);

        let (countries, kinds) = (texts(&["MX"]), texts(&["EC", "EP"]));
        let cut = cut(&path, wanted(&countries, &kinds)).unwrap();
        assert_eq!(cut.rows, rows());
        assert_eq!(cut.unread_lines, 1, "the broken line is counted");
        assert!(cut.without.is_empty(), "{:?}", cut.without);

        let kinds = texts(&["DBT"]);
        let debts = super::cut(&path, wanted(&countries, &kinds)).unwrap();
        assert_eq!(debts.rows.len(), 1);
        assert_eq!(debts.rows[0][2], "ALFA 5.25 2030");
        let countries = texts(&["BR"]);
        let none = super::cut(&path, wanted(&countries, &kinds)).unwrap();
        assert!(none.rows.is_empty());
    }

    #[test]
    fn a_text_in_another_encoding_stays_a_text_and_a_mark_before_the_names_is_left() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("set.zip");
        let mut marked = MARK.to_vec();
        marked.extend(identifiers());
        let held = String::from_utf8(holdings())
            .unwrap()
            .replace("Alfa SAB de CV", "Alfa S\u{e9}rie");
        let held: Vec<u8> = held
            .chars()
            .map(|letter| u8::try_from(u32::from(letter)).unwrap())
            .collect();
        let content = zip(&[
            (IDENTIFIERS, &marked),
            (HOLDINGS, &held),
            (REPORTS, &reports()),
        ]);
        fs::write(&path, content).unwrap();
        assert_eq!(broken(&path), None);
        let (countries, kinds) = (texts(&["MX"]), texts(&["EC"]));
        let cut = cut(&path, wanted(&countries, &kinds)).unwrap();
        assert_eq!(cut.rows[0][1], "Alfa S\u{fffd}rie");
        assert_eq!(cut.rows.len(), 3);
    }

    #[test]
    fn a_data_set_without_the_names_of_the_funds_is_read_and_says_so() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("set.zip");
        let other = table("ACCESSION_NUMBER\tNAME", &[&[example::FIRST, "Fondo Uno"]]);
        let content = zip(&[
            (IDENTIFIERS, &identifiers()),
            (HOLDINGS, &holdings()),
            (REPORTS, &reports()),
            (FUNDS, &other),
        ]);
        fs::write(&path, content).unwrap();
        assert_eq!(broken(&path), None);
        let (countries, kinds) = (texts(&["MX"]), texts(&["EC", "EP"]));
        let cut = cut(&path, wanted(&countries, &kinds)).unwrap();
        assert_eq!(cut.without.len(), 2, "{:?}", cut.without);
        assert!(cut.without[0].contains("FUND_REPORTED_INFO.tsv has no column SERIES_NAME"));
        assert!(cut.without[1].contains("no table REGISTRANT.tsv"));
        let mut expected = rows();
        for row in &mut expected {
            row[14..].fill(String::new());
        }
        assert_eq!(cut.rows, expected);
    }

    #[test]
    fn a_file_without_its_end_is_not_a_zip_and_a_zip_without_the_tables_is_not_cut() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("set.zip");
        let whole = data_set();
        for content in [
            b"<html>a page</html>".as_slice(),
            &whole[..whole.len() - 30],
        ] {
            fs::write(&path, content).unwrap();
            let problem = broken(&path).unwrap();
            assert!(
                problem.starts_with("expected a ZIP with the tables"),
                "{problem}"
            );
        }

        let short = table("HOLDING_ID\tIDENTIFIER_TICKER", &[&["1001", "ALFAA"]]);
        let cases: [(Vec<u8>, &str); 4] = [
            (zip(&[("readme.htm", b"")]), IDENTIFIERS),
            (
                zip(&[(IDENTIFIERS, &identifiers()), (REPORTS, &reports())]),
                HOLDINGS,
            ),
            (
                zip(&[
                    (IDENTIFIERS, &short),
                    (HOLDINGS, &holdings()),
                    (REPORTS, &reports()),
                ]),
                "no column IDENTIFIER_ISIN",
            ),
            (
                zip(&[
                    (IDENTIFIERS, &identifiers()),
                    (HOLDINGS, &holdings()),
                    (REPORTS, b""),
                ]),
                "is empty",
            ),
        ];
        let (countries, kinds) = (texts(&["MX"]), texts(&["EC"]));
        for (content, said) in cases {
            fs::write(&path, content).unwrap();
            assert_eq!(broken(&path), None, "it is a complete ZIP");
            let error = cut(&path, wanted(&countries, &kinds))
                .unwrap_err()
                .to_string();
            assert!(error.contains(said), "{error}");
        }
    }

    #[test]
    fn a_holding_with_two_wanted_shares_is_left_out_and_its_lines_are_counted() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("set.zip");
        let mut doubled = identifiers();
        // The first holding of the example gets a second line with the same share, and then one with another.
        let first = String::from_utf8(identifiers()).unwrap();
        let line = first.lines().nth(1).unwrap().to_owned();
        assert!(line.contains(example::ALFA), "{line}");
        doubled.extend(format!("{line}\n{}\n", line.replace(example::ALFA, example::BETA)).bytes());
        let content = zip(&[
            (IDENTIFIERS, &doubled),
            (HOLDINGS, &holdings()),
            (REPORTS, &reports()),
        ]);
        fs::write(&path, content).unwrap();
        let (countries, kinds) = (texts(&["MX"]), texts(&["EC", "EP"]));
        let cut = cut(&path, wanted(&countries, &kinds)).unwrap();
        let holding = line.split('\t').next().unwrap();
        assert!(
            cut.rows.iter().all(|row| row[7] != holding),
            "{:?}",
            cut.rows
        );
        assert_eq!(cut.rows.len(), rows().len() - 1);
        assert_eq!(
            cut.unread_lines,
            1 + 2,
            "the broken line and the two lines of the holding"
        );
    }

    #[test]
    fn a_line_that_is_too_long_stops_the_cut() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("set.zip");
        let mut long = identifiers();
        long.extend(vec![b'x'; usize::try_from(LONGEST_LINE).unwrap() + 1]);
        let content = zip(&[
            (IDENTIFIERS, &long),
            (HOLDINGS, &holdings()),
            (REPORTS, &reports()),
        ]);
        fs::write(&path, content).unwrap();
        let (countries, kinds) = (texts(&["MX"]), texts(&["EC"]));
        let error = cut(&path, wanted(&countries, &kinds))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("IDENTIFIERS.tsv") && error.contains("a line has more than"),
            "{error}"
        );
    }
}
