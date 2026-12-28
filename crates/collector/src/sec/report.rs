//! Turns the saved files of a report of the SEC into the sections and tables that the app shows.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use scriptorium_protocol::{Section, Statement, Table};

use crate::report::{Zeros, sections};
use crate::taxonomy::Taxonomy;
use crate::xbrl::Instance;
use crate::{Error, Result};

/// Language of the names of the lines.
const LANGUAGE: &str = "en";
/// Between the number, the kind and the name in the title of a section.
const BETWEEN: &str = " - ";
/// Kind of the sections with the statements.
const STATEMENT: &str = "Statement";

/// What a file of a report has, as its name says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Numbers,
    /// The titles, the order or the names of the lines.
    Taxonomy,
    Other,
}

impl Kind {
    fn of(file: &Path) -> Self {
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let Some(stem) = name.strip_suffix(".xml") else {
            return if name.ends_with(".xsd") {
                Self::Taxonomy
            } else {
                Self::Other
            };
        };
        match stem.rsplit('_').next() {
            Some("lab" | "pre") => Self::Taxonomy,
            Some("cal" | "def" | "ref") => Self::Other,
            _ => Self::Numbers,
        }
    }
}

/// Reads the sections of a report. A report without numbers in XBRL, as all the old ones, has none.
///
/// # Errors
///
/// Fails if a file is missing or damaged.
pub fn read(files: &[PathBuf]) -> Result<Vec<(Section, Table)>> {
    let of_kind = |kind| files.iter().filter(move |file| Kind::of(file) == kind);
    let Some(instance) = instance(files)? else {
        return Ok(Vec::new());
    };
    let mut taxonomy = Taxonomy::default();
    for file in of_kind(Kind::Taxonomy) {
        taxonomy.add(&text(file)?, LANGUAGE)?;
    }
    let mut found = HashSet::new();
    sections(&instance, &taxonomy, Zeros::OfTheCompany, |part| {
        let (kind, name) = split(&part.title);
        let statement = (kind == STATEMENT)
            .then(|| statement(name))
            .flatten()
            .filter(|statement| found.insert(*statement));
        (name.to_owned(), statement)
    })
}

/// Reads the facts of a report, or none if it has no numbers in XBRL.
///
/// # Errors
///
/// Fails if the file is missing or damaged.
pub fn instance(files: &[PathBuf]) -> Result<Option<Instance>> {
    files
        .iter()
        .find(|file| Kind::of(file) == Kind::Numbers)
        .map(|file| Instance::read(&text(file)?))
        .transpose()
}

fn text(path: &Path) -> Result<String> {
    let text = fs::read_to_string(path).map_err(Error::at(path))?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

/// Returns the kind and the name of a section, for example of "0000003 - Statement - Balance sheets".
fn split(title: &str) -> (&str, &str) {
    let mut parts = title.splitn(3, BETWEEN);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(_), Some(kind), Some(name)) => (kind.trim(), name.trim()),
        _ => ("", title),
    }
}

/// Returns the statement that a section has, by its name.
fn statement(name: &str) -> Option<Statement> {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if has(&["parenthetical"]) {
        None
    } else if has(&["balance sheet", "financial position", "financial condition"]) {
        Some(Statement::Balance)
    } else if has(&["cash flow"]) {
        Some(Statement::CashFlow)
    } else {
        // One statement can have both, for example "Statements of income and comprehensive income".
        let name = name
            .replace("comprehensive income", "")
            .replace("retained earnings", "");
        ["income", "operations", "earnings"]
            .iter()
            .any(|word| name.contains(word))
            .then_some(Statement::Income)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_tells_the_kind_of_a_file() {
        for (name, kind) in [
            ("aapl-20110625.xml", Kind::Numbers),
            ("aapl-20260926_htm.xml", Kind::Numbers),
            ("aapl-20260926.xsd", Kind::Taxonomy),
            ("aapl-20260926_lab.xml", Kind::Taxonomy),
            ("aapl-20260926_pre.xml", Kind::Taxonomy),
            ("aapl-20260926_cal.xml", Kind::Other),
            ("aapl-20260926.htm", Kind::Other),
        ] {
            assert_eq!(Kind::of(Path::new(name)), kind, "{name}");
        }
    }

    #[test]
    fn a_title_tells_the_statement() {
        for (title, expected) in [
            (
                "0000003 - Statement - CONSOLIDATED BALANCE SHEETS (Unaudited)",
                Some(Statement::Balance),
            ),
            (
                "0000004 - Statement - Consolidated Balance Sheets (Parenthetical)",
                None,
            ),
            (
                "002 - Statement - Statements of Income and Comprehensive Income",
                Some(Statement::Income),
            ),
            ("003 - Statement - Statements of Comprehensive Income", None),
            (
                "005 - Statement - Statements of Cash Flows",
                Some(Statement::CashFlow),
            ),
            ("Balance", None),
        ] {
            let (kind, name) = split(title);
            let found = (kind == STATEMENT).then(|| statement(name)).flatten();
            assert_eq!(found, expected, "{title}");
        }
    }

    /// Reads real reports that are only on the computer of a maintainer. The variable has a folder with one folder for
    /// each report.
    #[test]
    #[ignore = "it needs real reports"]
    fn real_reports_have_their_statements() {
        let folder =
            std::env::var_os("SCRIPTORIUM_SEC_REPORTS").expect("the folder of the reports");
        let files_of = |folder: PathBuf| -> Vec<_> {
            fs::read_dir(folder)
                .unwrap()
                .map(|file| file.unwrap().path())
                .filter(|file| !file.ends_with("FilingSummary.xml"))
                .collect()
        };
        for report in files_of(folder.into()) {
            if !report.is_dir() {
                continue;
            }
            let found = read(&files_of(report.clone())).unwrap();
            let statements: Vec<_> = found
                .iter()
                .filter_map(|(section, table)| {
                    let statement = section.statement?;
                    Some(format!(
                        "{statement:?} {:?} {}",
                        section.title,
                        table.rows.len()
                    ))
                })
                .collect();
            println!("{} {} {statements:#?}", report.display(), found.len());
        }
    }
}
