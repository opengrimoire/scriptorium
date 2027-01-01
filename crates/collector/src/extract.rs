//! Writes the numbers of the saved reports of a company into files that other programs read.
//!
//! Each saved report is one filing, with the day on which it became public. A number that a company states again
//! has one row for each report that states it, so a reader knows what was public on each day. The rows have the form
//! that Finance Grimoire reads. Nothing here asks a source: all comes from the originals and the records, and the
//! files can always be made again.

pub mod funds;
pub mod second;
mod table;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use jiff::civil::Date;
use scriptorium_protocol::{Check, Period, Statement};
use serde::Serialize;

use crate::cnbv::names::List;
use crate::files::{sha256, write_again};
use crate::folders::Folders;
use crate::numbers::Line;
use crate::plan::full_path;
use crate::records::{Original, Records};
use crate::rows::Exact;
use crate::taxonomy::{Element, Part, Taxonomy};
use crate::xbrl::Instance;
use crate::{Error, Result, cnbv};

/// Name of the file of the numbers.
pub const FACTS: &str = "facts.parquet";
/// Name of the file of the lines of the sections.
pub const LINES: &str = "lines.parquet";
/// Name of the file of the filings.
pub const FILINGS: &str = "filings.json";
/// Name of the file of the saved files that are not in the other ones, each one with its reason.
pub const LEFT_OUT: &str = "left-out.json";

/// Longest text of a fact in the files, in characters. A longer one is only in the original.
const LONGEST_TEXT: usize = 300;
/// A text with this character has marks of a page, so it is only in the original.
const MARK: char = '<';
/// What the only document of a filing is.
const INSTANCE: &str = "XBRL";

/// What the files of one company have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The company, by its short name.
    pub company: String,
    /// Reports in the files.
    pub filings: usize,
    /// Rows of numbers and texts.
    pub facts: usize,
    /// Rows of lines.
    pub lines: usize,
    /// Saved files that are not in the files.
    pub left_out: usize,
}

/// What every row of a filing repeats.
#[derive(Clone, Debug)]
pub(crate) struct Filed {
    pub source: String,
    /// Identifier of the report at the source.
    pub accession: String,
    pub form: String,
    /// The day on which the report became public.
    pub filed: Date,
    pub standard: String,
    /// Name of the file that has the numbers.
    pub document: String,
}

/// One fact of a report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FactRow {
    /// Address of its taxonomy.
    pub namespace: String,
    pub tag: String,
    pub dimensions: String,
    pub unit: Option<String>,
    pub period: Period,
    pub value: Option<Exact>,
    /// The number, if it fits in the file. A number with more decimals than the file keeps is here without them,
    /// if the report says that they are not exact. `written` is then the whole number.
    /// A short text. A long one is only in the original.
    pub text: Option<String>,
    /// The number as the report writes it, only if `value` is not exactly this number.
    pub written: Option<String>,
    pub decimals: Option<i32>,
    pub statement: Option<Statement>,
    /// Its own name in the file.
    pub anchor: Option<String>,
}

/// What a saved file is.
pub(crate) enum Content {
    Report(Box<Report>),
    /// Another kind of document, with its name.
    Other(String),
}

/// What a saved report gives the files.
pub(crate) struct Report {
    /// The kind of report, as the source names it.
    pub form: String,
    /// Last day of the period of the report.
    pub period: Date,
    /// The accounting standard of the numbers.
    pub standard: String,
    /// Address of the schema of its taxonomy.
    pub schema: String,
    /// Version of the taxonomy that gave the lines, and whether the report itself is of another version.
    pub lines_of: Option<(String, bool)>,
    /// The file with the numbers, inside the original.
    pub document: Inside,
    pub facts: Vec<FactRow>,
    pub lines: Vec<Line>,
}

/// A file inside an original.
pub(crate) struct Inside {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

impl Inside {
    pub(crate) fn new(name: String, content: &[u8]) -> Self {
        Self {
            name,
            sha256: sha256(content),
            size: content.len() as u64,
        }
    }
}

/// A filing, as the file of the filings has it.
#[derive(Serialize)]
struct Filing<'a> {
    source: &'a str,
    accession: &'a str,
    form: &'a str,
    filed: Date,
    period: Date,
    standard: &'a str,
    documents: [Document<'a>; 1],
    original: Saved<'a>,
    schema: &'a str,
    /// Version of the taxonomy that gave the order and the names of the lines.
    lines_of: Option<&'a str>,
    /// Whether that version is not the one of the report, because the files of its own version are not here.
    borrowed_lines: bool,
    /// Whether the numbers of the report agree, if the source has rules for that.
    check: Option<&'a Check>,
}

#[derive(Serialize)]
struct Document<'a> {
    name: &'a str,
    r#type: &'static str,
    /// Address that gave the original.
    url: &'a str,
    sha256: &'a str,
    size: u64,
}

/// The original, as the source gave it.
#[derive(Serialize)]
struct Saved<'a> {
    /// Path below the folder of the originals, with `/`.
    path: &'a str,
    sha256: &'a str,
    size: u64,
}

/// A saved file that is not in the other files.
#[derive(Serialize)]
struct LeftOut {
    report: String,
    quarter: String,
    path: String,
    reason: String,
}

/// The code that reads the files of a source.
enum Reader {
    Cnbv(List),
}

impl Reader {
    fn of(source: &str) -> Result<Self> {
        match source {
            cnbv::SOURCE => Ok(Self::Cnbv(List::tracked()?)),
            _ => Err(Error::NotFound(format!("a reader for {source}"))),
        }
    }

    fn read(&self, folders: &Folders, content: &[u8]) -> Result<Content> {
        match self {
            Self::Cnbv(list) => cnbv::extract::read(folders, list, content),
        }
    }
}

/// Writes the files of each company of a source, or of one company. Returns what each folder has.
///
/// A saved file that is another document, or that cannot be read, is not an error. Its reason is in its own file.
///
/// # Errors
///
/// Fails if the source has no reader, if the company has no saved file, or if the records or the folder of the
/// files cannot be used.
pub fn write(
    folders: &Folders,
    records: &Records,
    source: &str,
    company: Option<&str>,
) -> Result<Vec<Summary>> {
    let reader = Reader::of(source)?;
    let checks: HashMap<String, Check> = records
        .checks(source)?
        .into_iter()
        .map(|checked| (checked.report, checked.check))
        .collect();
    let mut received = records.received(source)?;
    let originals: Vec<Listed> = records
        .originals(source)?
        .into_iter()
        .filter(|original| company.is_none_or(|company| company == original.target.company))
        .map(|original| (received.remove(&original.report), original))
        .collect();
    if let (Some(company), true) = (company, originals.is_empty()) {
        return Err(Error::NotFound(format!("a saved file of {company}")));
    }
    write_all(folders, &reader, source, originals, &checks)
}

/// A saved file, with the moment in which the source listed it.
type Listed = (Option<String>, Original);

/// Writes the files of the companies of some saved files.
fn write_all(
    folders: &Folders,
    reader: &Reader,
    source: &str,
    originals: Vec<Listed>,
    checks: &HashMap<String, Check>,
) -> Result<Vec<Summary>> {
    let mut companies: BTreeMap<String, Vec<Listed>> = BTreeMap::new();
    for (received, original) in originals {
        companies
            .entry(original.target.company.clone())
            .or_default()
            .push((received, original));
    }
    let mut summaries = Vec::new();
    for (company, mut originals) in companies {
        // The order in which the reports became public.
        originals.sort_by(|(a_day, a), (b_day, b)| {
            (a_day, a.target.quarter, &a.report).cmp(&(b_day, b.target.quarter, &b.report))
        });
        let folder = folder_of(folders, source, &company)?;
        let mut filings = Vec::new();
        let mut left_out = Vec::new();
        for (received, original) in &originals {
            match filing(folders, reader, source, received.as_deref(), original) {
                Ok(filing) => filings.push(filing),
                Err(reason) => left_out.push(LeftOut {
                    report: original.report.clone(),
                    quarter: original.target.quarter.to_string(),
                    path: original.path.clone(),
                    reason,
                }),
            }
        }
        summaries.push(save(&folder, &company, &filings, &left_out, checks)?);
    }
    Ok(summaries)
}

/// A report that is in the files.
struct Read<'a> {
    filed: Filed,
    original: &'a Original,
    report: Box<Report>,
}

/// Reads one saved file. The error is the reason that leaves it out.
fn filing<'a>(
    folders: &Folders,
    reader: &Reader,
    source: &str,
    received: Option<&str>,
    original: &'a Original,
) -> std::result::Result<Read<'a>, String> {
    let received = received.ok_or("the records do not say when it became public")?;
    let filed = day_of(received)
        .ok_or_else(|| format!("the day on which it became public is not a day: {received}"))?;
    let path = full_path(folders, &original.path);
    let bytes = fs::read(&path).map_err(|error| Error::at(&path)(error).to_string())?;
    if sha256(&bytes) != original.checksum {
        return Err("the file changed after it was saved".to_owned());
    }
    let report = match reader.read(folders, &bytes) {
        Ok(Content::Report(report)) => report,
        Ok(Content::Other(kind)) => return Err(format!("it is another document: {kind}")),
        Err(error) => return Err(error.to_string()),
    };
    Ok(Read {
        filed: Filed {
            source: source.to_owned(),
            accession: original.report.clone(),
            form: report.form.clone(),
            filed,
            standard: report.standard.clone(),
            document: report.document.name.clone(),
        },
        original,
        report,
    })
}

/// Writes the files of one company.
fn save(
    folder: &std::path::Path,
    company: &str,
    filings: &[Read<'_>],
    left_out: &[LeftOut],
    checks: &HashMap<String, Check>,
) -> Result<Summary> {
    let facts: Vec<(&Filed, &FactRow)> = filings
        .iter()
        .flat_map(|read| read.report.facts.iter().map(|fact| (&read.filed, fact)))
        .collect();
    let lines: Vec<(&Filed, &Line)> = filings
        .iter()
        .flat_map(|read| read.report.lines.iter().map(|line| (&read.filed, line)))
        .collect();
    let list: Vec<Filing<'_>> = filings
        .iter()
        .map(|read| Filing {
            source: &read.filed.source,
            accession: &read.filed.accession,
            form: &read.filed.form,
            filed: read.filed.filed,
            period: read.report.period,
            standard: &read.filed.standard,
            documents: [Document {
                name: &read.report.document.name,
                r#type: INSTANCE,
                url: &read.original.address,
                sha256: &read.report.document.sha256,
                size: read.report.document.size,
            }],
            original: Saved {
                path: &read.original.path,
                sha256: &read.original.checksum,
                size: read.original.bytes,
            },
            schema: &read.report.schema,
            lines_of: read.report.lines_of.as_ref().map(|(id, _)| id.as_str()),
            borrowed_lines: read
                .report
                .lines_of
                .as_ref()
                .is_some_and(|(_, other)| *other),
            check: checks.get(&read.filed.accession),
        })
        .collect();
    write_again(&folder.join(FACTS), &table::facts(&facts)?)?;
    write_again(&folder.join(LINES), &table::lines(&lines)?)?;
    write_again(&folder.join(FILINGS), &json(&list)?)?;
    write_again(&folder.join(LEFT_OUT), &json(left_out)?)?;
    Ok(Summary {
        company: company.to_owned(),
        filings: filings.len(),
        facts: facts.len(),
        lines: lines.len(),
        left_out: left_out.len(),
    })
}

fn json<T: Serialize + ?Sized>(content: &T) -> Result<Vec<u8>> {
    let mut bytes =
        serde_json::to_vec_pretty(content).map_err(Error::form("the file of the filings"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Returns the folder of the files of a company. A name that can leave the folder of the source is refused.
fn folder_of(folders: &Folders, source: &str, company: &str) -> Result<PathBuf> {
    let is_plain = |name: &str| {
        !name.is_empty()
            && !name.starts_with('.')
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !is_plain(source) || !is_plain(company) {
        return Err(Error::form("the name of a company")(format!(
            "{source}/{company} cannot be the name of a folder"
        )));
    }
    Ok(folders.extracted().join(source).join(company))
}

/// Returns the day of a moment of the records, for example `2026-07-27T07:04`.
fn day_of(moment: &str) -> Option<Date> {
    moment.split('T').next()?.parse().ok()
}

/// Returns the facts of an instance, each one with the address of its taxonomy. `statements` says which elements
/// are on a main statement. Only a fact of the whole company gets one.
pub(crate) fn facts_of(
    instance: &Instance,
    statements: &HashMap<Element, Statement>,
) -> Vec<FactRow> {
    instance
        .facts
        .iter()
        .map(|raw| {
            let number = raw
                .unit
                .as_ref()
                .and(raw.value.as_deref())
                .and_then(|value| value.parse::<Exact>().ok());
            let text = match (&number, &raw.value) {
                (None, Some(text)) => short(text),
                _ => None,
            };
            let (value, written) = match number {
                Some(number) if table::fits(number) => (Some(number), None),
                Some(number) => (rounded(number, raw.decimals), raw.value.clone()),
                None => (None, None),
            };
            let element = Element {
                namespace: raw.namespace.clone(),
                tag: raw.tag.clone(),
            };
            let statement = raw
                .dimensions
                .is_empty()
                .then(|| statements.get(&element).copied())
                .flatten();
            FactRow {
                namespace: address(instance, &raw.namespace),
                tag: element.tag,
                dimensions: raw.dimensions.clone(),
                unit: raw.unit.clone(),
                period: raw.period,
                value,
                text,
                written,
                decimals: raw.decimals,
                statement,
                anchor: raw.id.clone(),
            }
        })
        .collect()
}

/// Returns a number with the decimals that the file keeps, if the report says that the other ones are not exact.
fn rounded(number: Exact, exact_decimals: Option<i32>) -> Option<Exact> {
    let kept = i32::try_from(table::VALUE_DECIMALS).ok()?;
    exact_decimals
        .filter(|exact| *exact <= kept)
        .map(|_| number.rounded(table::VALUE_DECIMALS))
        .filter(|rounded| table::fits(*rounded))
}

/// Returns a text with single spaces, or none if it is long or has marks of a page.
fn short(text: &str) -> Option<String> {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (words.chars().count() <= LONGEST_TEXT && !words.contains(MARK)).then_some(words)
}

/// Returns the address of a taxonomy. A prefix that the file does not explain stays as it is.
fn address(instance: &Instance, prefix: &str) -> String {
    instance
        .spaces
        .get(prefix)
        .map_or(prefix, String::as_str)
        .to_owned()
}

/// Returns the lines of the sections of a taxonomy for an instance, and the statement of each element that is on
/// one.
///
/// A taxonomy can have two forms of one statement, and a company uses one. The form with the most numbers of the
/// whole company stays, and the other one is left out. `describe` gives the title of a section and its statement.
///
/// # Errors
///
/// Fails if the taxonomy has an impossible order.
pub(crate) fn lines_of(
    instance: &Instance,
    taxonomy: &Taxonomy,
    mut describe: impl FnMut(&Part) -> (String, Option<Statement>),
) -> Result<(Vec<Line>, HashMap<Element, Statement>)> {
    let element = |raw: &crate::xbrl::RawFact| Element {
        namespace: raw.namespace.clone(),
        tag: raw.tag.clone(),
    };
    let known: HashSet<Element> = instance.facts.iter().map(element).collect();
    let whole: HashSet<Element> = instance
        .facts
        .iter()
        .filter(|raw| raw.dimensions.is_empty() && raw.unit.is_some() && raw.value.is_some())
        .map(element)
        .collect();
    let parts: Vec<(Part, String, Option<Statement>)> = taxonomy
        .parts()?
        .into_iter()
        .map(|part| {
            let (title, statement) = describe(&part);
            (part, title, statement)
        })
        .collect();
    // The first form with the most numbers wins.
    let mut used: HashMap<Statement, (usize, usize)> = HashMap::new();
    for (index, (part, _, statement)) in parts.iter().enumerate() {
        let Some(statement) = statement else {
            continue;
        };
        let numbers = part
            .places
            .iter()
            .map(|place| &place.element)
            .filter(|element| whole.contains(*element))
            .collect::<HashSet<_>>()
            .len();
        let best = used.entry(*statement).or_insert((index, numbers));
        if numbers > best.1 {
            *best = (index, numbers);
        }
    }
    let mut lines = Vec::new();
    let mut statements = HashMap::new();
    for (index, (part, title, statement)) in parts.iter().enumerate() {
        if let Some(statement) = statement {
            let is_used = used
                .get(statement)
                .is_some_and(|(winner, numbers)| *winner == index && *numbers > 0);
            if !is_used {
                continue;
            }
            for place in &part.places {
                statements
                    .entry(place.element.clone())
                    .or_insert(*statement);
            }
        }
        for place in &part.places {
            let has_facts = known.contains(&place.element);
            // The first line only repeats the title.
            if place.depth == 0 && !has_facts {
                continue;
            }
            lines.push(Line {
                role: part.role.clone(),
                title: title.clone(),
                statement: *statement,
                position: i32::try_from(lines.len()).unwrap_or(i32::MAX),
                depth: place.depth,
                namespace: address(instance, &place.element.namespace),
                tag: place.element.tag.clone(),
                label: place.name.clone(),
                heading: !has_facts,
                negated: place.negated,
                total: place.total,
            });
        }
    }
    Ok((lines, statements))
}
