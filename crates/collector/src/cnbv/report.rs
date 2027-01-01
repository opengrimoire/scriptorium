//! Turns a saved report of CNBV into the sections and tables that the app shows.

use scriptorium_protocol::{Section, Statement, Table};

use std::collections::HashMap;

use super::names::List;
use crate::Result;
use crate::folders::Folders;
use crate::report::{Zeros, sections};
use crate::taxonomy::Part;
use crate::xbrl::Instance;

/// Reads the sections of a report.
///
/// Without the files of the taxonomy, all facts are in one section with the names of the taxonomy itself.
///
/// # Errors
///
/// Fails if the report or a file of the taxonomy is damaged.
pub fn read(folders: &Folders, content: &[u8]) -> Result<Vec<(Section, Table)>> {
    let list = List::tracked()?;
    let instance = Instance::from_zip(content)?;
    let taxonomy = list.read(folders, &instance.schema)?.unwrap_or_default();
    // The form of CNBV fills all its parts with zeros.
    sections(&instance, &taxonomy, Zeros::OfTheForm, |part| {
        describe(&list, part)
    })
}

/// Returns the title of a section without the number of the form, and its statement.
pub(crate) fn describe(list: &List, part: &Part) -> (String, Option<Statement>) {
    (
        without_number(&part.title).to_owned(),
        statement(&list.statements, &part.role),
    )
}

/// Finds the statement of a section by the end of its address, for example `/ifrs/ias_1_2017-03-09_role-210000`.
fn statement(statements: &HashMap<String, Statement>, role: &str) -> Option<Statement> {
    let number = role.rsplit(['/', '_']).next()?;
    statements.get(number).copied()
}

/// Removes the number of the form, for example "[210000] ".
fn without_number(title: &str) -> &str {
    title
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        .filter(|(number, rest)| {
            number.bytes().all(|byte| byte.is_ascii_digit()) && !rest.trim().is_empty()
        })
        .map_or(title, |(_, rest)| rest.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_has_no_number_of_the_form() {
        assert_eq!(without_number("[210000] Balance"), "Balance");
        assert_eq!(without_number("[Note] Debt"), "[Note] Debt");
        assert_eq!(without_number("[210000]"), "[210000]");
    }

    #[test]
    fn the_address_of_a_section_tells_its_statement() {
        let list = List::tracked().unwrap();
        let of = |role: &str| statement(&list.statements, role);
        let start = "http://cnbv.gob.mx/role/ifrs";
        assert_eq!(
            of(&format!("{start}/ias_1_2017-03-09_role-210000")),
            Some(Statement::Balance)
        );
        assert_eq!(
            of(&format!("{start}/ias_7_2017-03-09_role-520000")),
            Some(Statement::CashFlow)
        );
        assert_eq!(of(&format!("{start}/role-310000")), Some(Statement::Income));
        assert_eq!(of(&format!("{start}/ias_1_2017-03-09_role-610000")), None);
    }

    /// Reads real reports that are only on the computer of a maintainer. The first variable has the folder of the ZIP
    /// files, and the second one has the data folder with the taxonomies.
    #[test]
    #[ignore = "it needs real reports"]
    fn real_reports_have_their_statements() {
        let variable = |name: &str| std::path::PathBuf::from(std::env::var_os(name).expect(name));
        let data = variable("SCRIPTORIUM_CNBV_DATA");
        let folders = Folders::new(&data, &data, false);
        for file in std::fs::read_dir(variable("SCRIPTORIUM_CNBV_REPORTS")).unwrap() {
            let file = file.unwrap().path();
            let found = read(&folders, &std::fs::read(&file).unwrap()).unwrap();
            println!("{}", file.display());
            for (section, table) in &found {
                println!("## {:?} {}", section.statement, section.title);
                for row in &table.rows {
                    let values: Vec<_> = row
                        .values
                        .iter()
                        .map(|value| value.as_ref().map_or("", |value| value.text.as_str()))
                        .map(|text| text.chars().take(24).collect::<String>())
                        .collect();
                    println!(
                        "{}{} | {}",
                        "  ".repeat(row.depth.into()),
                        row.label,
                        values.join(" | ")
                    );
                }
            }
            let statements = found
                .iter()
                .filter(|(section, _)| section.statement.is_some());
            assert_eq!(statements.count(), 3, "{}", file.display());
        }
    }
}
