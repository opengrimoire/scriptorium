//! Reads a saved report of CNBV for the files that other programs read.

use jiff::civil::Date;

use super::names::List;
use super::report::describe;
use crate::extract::{Content, Inside, Report, facts_of, lines_of};
use crate::folders::Folders;
use crate::xbrl::{self, Instance};
use crate::{Error, Result};

/// Longest name of a kind of report, in characters.
const LONGEST_FORM: usize = 8;

/// Reads a saved file.
///
/// The order and the names of the lines come from the files of the taxonomy. Without the files of the version of
/// the report, another version gives them, and the report says so. Without any version, the report has no lines.
///
/// # Errors
///
/// Fails if the file is damaged, if the report does not say its quarter or the last day of its period, or if a
/// file of the taxonomy changed after it was saved.
pub(crate) fn read(folders: &Folders, list: &List, content: &[u8]) -> Result<Content> {
    let (name, inside) = xbrl::unpack(content)?;
    let document = Inside::new(name.clone(), &inside);
    let instance = Instance::from_file(name, &inside)?;
    if let Some(kind) = list.other_document(&instance.schema) {
        return Ok(Content::Other(kind.to_owned()));
    }
    let form = cover(&instance, &list.cover.form)?;
    if form.chars().count() > LONGEST_FORM || !form.chars().all(char::is_alphanumeric) {
        return Err(wrong(format!("its quarter is {form:?}")));
    }
    let period_end = cover(&instance, &list.cover.period_end)?;
    let period: Date = period_end
        .parse()
        .map_err(|_| wrong(format!("the last day of its period is {period_end:?}")))?;
    let named = list.read_named(folders, &instance.schema)?;
    let lines_of_version = named.as_ref().map(|(id, _)| {
        let is_other = !instance.schema.split('/').any(|part| part == *id);
        ((*id).to_owned(), is_other)
    });
    let taxonomy = named.map(|(_, taxonomy)| taxonomy).unwrap_or_default();
    let (lines, statements) = lines_of(&instance, &taxonomy, |part| describe(list, part))?;
    Ok(Content::Report(Box::new(Report {
        form: form.to_owned(),
        period,
        standard: list.standard.clone(),
        facts: facts_of(&instance, &statements),
        schema: instance.schema,
        lines_of: lines_of_version,
        document,
        lines,
    })))
}

/// Returns what a report says about itself.
fn cover<'a>(instance: &'a Instance, tag: &str) -> Result<&'a str> {
    instance
        .first(tag)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| wrong(format!("it has no {tag}")))
}

fn wrong(detail: String) -> Error {
    Error::form("a report of CNBV")(detail)
}
