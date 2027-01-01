//! The script of the SEC: it gets the annual and quarterly reports of companies of the United States from EDGAR.
//!
//! EDGAR gives its files to programs, and asks for a name and a limited speed. The script only asks for what the
//! lists and the pages of EDGAR name.

pub(crate) mod data_set;
pub mod holdings;
pub mod readings;
pub mod report;

use std::collections::HashMap;

use scriptorium_protocol::{StepKind, StopReason};

use crate::definitions::Definition;
use crate::edgar::{Filer, Notes, is_file_name, list_address, newest};
use crate::engine::{Call, Problem, Reaction, Script};
use crate::html::{Tag, tags, words};
use crate::http::{Client, origin};
use crate::plan::{Group, Job};
use crate::records::Listing;
use crate::{Error, Result};

/// Short name of the source.
pub const SOURCE: &str = "sec";

/// Site of the lists. The reports are at the site of the source.
const LISTS: &str = "https://data.sec.gov";
/// Folder of all the reports.
const ARCHIVE: &str = "/Archives/edgar/data/";
/// Start of the address of a document in the viewer of the SEC. The rest is the address of the file.
const VIEWER: &str = "/ix?doc=";
/// Start of the kinds of files with XBRL data.
const XBRL: &str = "EX-101";
/// Start of the kinds of files with the annual report to the shareholders, which can have the statements.
const ANNUAL: &str = "EX-13";
/// End of the name of the numbers that the SEC takes out of a document.
const EXTRACTED: &str = "_htm.xml";
/// Endings of documents that a program can read.
const DOCUMENTS: [&str; 3] = [".htm", ".html", ".txt"];

/// The script, with what the last answers gave.
#[derive(Debug)]
pub struct SecScript {
    archive: Client,
    lists: Client,
    archive_site: String,
    lists_site: String,
    /// The numbers of each company at the SEC.
    filers: HashMap<String, Vec<Filer>>,
    notes: Notes,
    /// The reports of the last list.
    listed: Vec<Listing>,
    /// Addresses of the files of the report, with the main document first.
    files: Vec<String>,
}

impl SecScript {
    /// Makes the script. `filers` has the numbers of each company at the SEC.
    ///
    /// # Errors
    ///
    /// Fails if the file of the source has no safe address, or no name for the program.
    pub fn new(definition: &Definition, filers: Vec<(String, Vec<Filer>)>) -> Result<Self> {
        Self::with_lists(definition, filers, LISTS)
    }

    fn with_lists(
        definition: &Definition,
        filers: Vec<(String, Vec<Filer>)>,
        lists: &str,
    ) -> Result<Self> {
        let program = definition
            .client
            .as_deref()
            .ok_or_else(|| Error::form("the source")("it does not name the program"))?;
        Ok(Self {
            archive: Client::new(&definition.site, program, None)?,
            lists: Client::new(lists, program, None)?,
            archive_site: origin(&definition.site)?,
            lists_site: origin(lists)?,
            filers: filers.into_iter().collect(),
            notes: Notes::tracked()?,
            listed: Vec::new(),
            files: Vec::new(),
        })
    }

    /// Returns the parts of the address of a report: the number of its company, its folder and its main document.
    /// An old report has no folder.
    fn place<'a>(&self, job: &'a Job) -> Result<Place<'a>> {
        let wrong =
            || Error::form("the list")(format!("the report {} has no usable address", job.report));
        let address = job.address.as_deref().ok_or_else(wrong)?;
        let mut parts = address
            .strip_prefix(&self.archive_site)
            .and_then(|path| path.strip_prefix(ARCHIVE))
            .ok_or_else(wrong)?
            .split('/');
        let cik = parts
            .next()
            .and_then(|cik| cik.parse().ok())
            .ok_or_else(wrong)?;
        let (folder, document) = match (parts.next(), parts.next(), parts.next()) {
            (Some(document), None, None) => (None, document),
            (Some(folder), Some(document), None) if folder == job.report.replace('-', "") => {
                (Some(folder), document)
            }
            _ => return Err(wrong()),
        };
        if !is_file_name(document) {
            return Err(wrong());
        }
        Ok(Place {
            cik,
            folder,
            document,
        })
    }

    fn list_of(&self, group: &Group) -> Result<u64> {
        let job = group
            .jobs
            .first()
            .ok_or_else(|| Error::form("the plan")("a group has no reports"))?;
        Ok(self.place(job)?.cik)
    }

    fn search(&mut self, group: &Group, address: &str) -> Reaction {
        let reaction = self.lists.ask(address, None);
        if reaction.problem.is_some() {
            return reaction;
        }
        let filers = self
            .filers
            .get(&group.company)
            .map_or(&[][..], Vec::as_slice);
        let listed = self
            .list_of(group)
            .and_then(|cik| newest(&reaction.content, cik, &group.company, filers, &self.notes));
        match listed {
            Ok(listed) => {
                self.listed = listed;
                reaction
            }
            Err(error) => stop(reaction, &error.to_string()),
        }
    }

    fn open_index(&mut self, job: &Job, address: &str) -> Reaction {
        let reaction = self.archive.ask(address, None);
        if reaction.problem.is_some() {
            return reaction;
        }
        let files = self
            .place(job)
            .map_err(|error| error.to_string())
            .and_then(|place| files(&String::from_utf8_lossy(&reaction.content), &place));
        match files {
            Ok(files) => {
                self.files = files
                    .into_iter()
                    .map(|path| format!("{}{path}", self.archive_site))
                    .collect();
                reaction
            }
            Err(detail) => stop(reaction, &detail),
        }
    }

    fn download(&self, address: &str) -> Reaction {
        let mut reaction = self.archive.ask(address, None);
        if reaction.problem.is_some() {
            return reaction;
        }
        if reaction.content.is_empty() {
            return stop(reaction, "the file is empty");
        }
        remove_added_script(&mut reaction.content);
        reaction
    }
}

impl Script for SecScript {
    fn address(&mut self, call: &Call<'_>) -> Result<Option<String>> {
        match (call.step, call.job) {
            (StepKind::Search, _) if call.sent == 0 => Ok(Some(list_address(
                &self.lists_site,
                self.list_of(call.group)?,
            ))),
            (StepKind::Page, Some(job)) if call.sent == 0 => {
                self.files.clear();
                let place = self.place(job)?;
                let Some(folder) = place.folder else {
                    // An old report is only one file, so there is nothing to look for.
                    self.files.extend(job.address.clone());
                    return Ok(None);
                };
                Ok(Some(format!(
                    "{}{ARCHIVE}{}/{folder}/{}-index.htm",
                    self.archive_site, place.cik, job.report
                )))
            }
            (StepKind::File, _) => Ok(self
                .files
                .iter()
                .find(|address| {
                    !call
                        .here
                        .iter()
                        .any(|file| address.rsplit('/').next() == Some(file.name()))
                })
                .cloned()),
            _ => Ok(None),
        }
    }

    fn ask(&mut self, call: &Call<'_>, address: &str) -> Reaction {
        match (call.step, call.job) {
            (StepKind::Search, _) => self.search(call.group, address),
            (StepKind::Page, Some(job)) => self.open_index(job, address),
            (StepKind::File, _) => self.download(address),
            _ => stop(
                Reaction::default(),
                "the script does not know this step, so nothing was sent",
            ),
        }
    }

    fn listed(&mut self) -> Vec<Listing> {
        std::mem::take(&mut self.listed)
    }
}

/// Where a report is.
#[derive(Clone, Copy, Debug)]
struct Place<'a> {
    cik: u64,
    folder: Option<&'a str>,
    document: &'a str,
}

fn stop(reaction: Reaction, detail: &str) -> Reaction {
    Reaction {
        problem: Some(Problem {
            reason: StopReason::Unexpected,
            detail: detail.to_owned(),
        }),
        ..reaction
    }
}

/// Reads the page with the files of a report, and returns the paths of those that have its text or its numbers.
fn files(page: &str, place: &Place<'_>) -> std::result::Result<Vec<String>, String> {
    let folder = format!(
        "{ARCHIVE}{}/{}/",
        place.cik,
        place.folder.unwrap_or_default()
    );
    let mut main = None;
    let mut others = Vec::new();
    for table in tags(page, "table")
        .filter(|table| table.attribute("class").as_deref() == Some("tableFile"))
        .map(|table| table.content("table"))
    {
        for row in tags(table, "tr").map(|row| row.content("tr")) {
            let Some(link) = tags(row, "a").find_map(|link| link.attribute("href")) else {
                continue;
            };
            let path = link.strip_prefix(VIEWER).unwrap_or(&link);
            let name = path
                .strip_prefix(&folder)
                .filter(|name| is_file_name(name))
                .ok_or_else(|| format!("the file {link:?} is not in the folder of the report"))?;
            let kind = tags(row, "td").nth(3).map(cell).unwrap_or_default();
            if name == place.document {
                main = Some(path.to_owned());
            } else if is_wanted(&kind, name) && !others.iter().any(|other| other == path) {
                others.push(path.to_owned());
            }
        }
    }
    let main = main.ok_or_else(|| format!("the page does not have {:?}", place.document))?;
    Ok([main].into_iter().chain(others).collect())
}

fn cell(tag: Tag<'_>) -> String {
    words(tag.content("td"))
}

fn is_wanted(kind: &str, name: &str) -> bool {
    let is_document = DOCUMENTS.iter().any(|ending| name.ends_with(ending));
    kind.starts_with(XBRL)
        || name.ends_with(EXTRACTED)
        || (is_document
            && kind
                .strip_prefix(ANNUAL)
                .is_some_and(|rest| !rest.starts_with(|next: char| next.is_ascii_digit())))
}

/// Removes the script that the network of the SEC adds at the end of a page. It changes with each answer, and the
/// company did not send it.
fn remove_added_script(content: &mut Vec<u8>) {
    const START: &[u8] = b"<script type=\"text/javascript\"";
    const END: &[u8] = b"></script>";
    const PAGE_END: &[u8] = b"</body>";
    /// The added script only has an address.
    const LONGEST: usize = 512;
    let is_at = |place: usize, text: &[u8]| {
        content
            .get(place..place + text.len())
            .is_some_and(|part| part.eq_ignore_ascii_case(text))
    };
    let Some(end) = (0..content.len())
        .rev()
        .find(|&place| content[place] == b'<' && is_at(place, PAGE_END))
    else {
        return;
    };
    let from = end.saturating_sub(LONGEST);
    let Some(start) = (from..end).rev().find(|&place| is_at(place, START)) else {
        return;
    };
    let added = content[start + START.len()..end].to_ascii_lowercase();
    let source = added
        .trim_ascii_start()
        .strip_prefix(b"src=\"/")
        .and_then(|rest| rest.strip_suffix(END))
        .and_then(|rest| rest.strip_suffix(b"\""));
    if source.is_some_and(|source| !source.iter().any(|byte| b"\"<>".contains(byte))) {
        content.drain(start..end);
    }
}

#[cfg(test)]
mod tests;
