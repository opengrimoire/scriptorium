//! Turns a saved report of CNBV into the sections and tables that the app shows.

use scriptorium_protocol::{Section, Table};

use super::names::List;
use crate::Result;
use crate::folders::Folders;
use crate::report::{Zeros, sections};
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
        let number = part.role.rsplit('/').next().unwrap_or_default();
        (
            without_number(&part.title).to_owned(),
            list.statements.get(number).copied(),
        )
    })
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
}
