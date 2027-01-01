//! Gets and keeps the numbers that the SEC read from the reports of companies of other sources.
//!
//! The SEC has one file for each filer, and each file is asked for once. The same waits, lock and pause as for the
//! reports apply, because it is one source.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

use super::SOURCE;
use crate::config::Settings;
use crate::definitions::Definition;
use crate::engine::{World, script_name};
use crate::files::{sha256, write_again, write_new};
use crate::folders::Folders;
use crate::visit::{self, Visit};
use crate::{Error, Result};

/// Folder of the files, below the originals of the SEC. The reports have folders with the names of companies.
const FOLDER: &str = "companyfacts";

/// The tracked list of the companies with a second reading.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// Address of the folder of the files.
    pub(crate) site: String,
    /// The companies.
    pub(crate) reading: Vec<Reading>,
}

/// A company of another source that also reports to the SEC.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    /// Short name of the other source.
    pub source: String,
    /// The company, as the other source names it.
    pub id: String,
    /// Its number at the SEC.
    pub cik: u64,
}

/// Where a saved file came from. It is beside the file, because the records only have files of reports and runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub source: String,
    pub address: String,
    /// When the file was saved.
    pub saved: Timestamp,
    /// Name and version of the script.
    pub script: String,
    pub sha256: String,
    pub size: u64,
}

/// The parts of a file that say whether it is the expected one.
#[derive(Deserialize)]
struct Head {
    cik: Number,
    /// The facts, by taxonomy.
    #[serde(rename = "facts")]
    _facts: HashMap<String, IgnoredAny>,
}

/// The number of a filer. Other services of the SEC write it as a text with zeros at the start.
#[derive(Deserialize)]
#[serde(untagged)]
enum Number {
    Whole(u64),
    Text(String),
}

impl List {
    /// Reads the tracked list.
    ///
    /// # Errors
    ///
    /// Fails if the list has a wrong form.
    pub fn tracked() -> Result<Self> {
        toml::from_str(include_str!("../../../../sources/sec/readings.toml"))
            .map_err(Error::form("sources/sec/readings.toml"))
    }

    /// Returns the companies whose file is not here.
    ///
    /// # Errors
    ///
    /// Fails if the system does not say whether a file is here.
    pub fn missing(&self, folders: &Folders) -> Result<Vec<&Reading>> {
        let mut missing = Vec::new();
        for reading in &self.reading {
            if !is_here(&reading.place(folders))? {
                missing.push(reading);
            }
        }
        Ok(missing)
    }

    fn address(&self, reading: &Reading) -> String {
        format!("{}{}.json", self.site, reading.name())
    }
}

impl Reading {
    /// Name of its file at the SEC, without the ending.
    fn name(&self) -> String {
        format!("CIK{:010}", self.cik)
    }

    /// The saved file.
    pub(crate) fn place(&self, folders: &Folders) -> PathBuf {
        folders
            .originals()
            .join(SOURCE)
            .join(FOLDER)
            .join(format!("{}.json", self.name()))
    }

    /// The record of the saved file.
    fn record_place(&self, folders: &Folders) -> PathBuf {
        self.place(folders).with_extension("record.json")
    }

    /// Says what is wrong with an answer, or nothing if it is the file of this company.
    fn problem(&self, content: &[u8]) -> Option<String> {
        let expected = format!(
            "expected a JSON object with the facts of the number {}",
            self.cik
        );
        let head: Head = match serde_json::from_slice(content) {
            Ok(head) => head,
            Err(error) => return Some(format!("{expected}, and the answer is not one: {error}")),
        };
        let (is_same, found) = match head.cik {
            Number::Whole(cik) => (cik == self.cik, cik.to_string()),
            Number::Text(cik) => (cik.parse() == Ok(self.cik), format!("{cik:?}")),
        };
        (!is_same).then(|| format!("{expected}, and the answer is of the number {found}"))
    }

    /// Saves the file unchanged, with its record. The content goes to the disk first, and the file gets its name
    /// last, so a file with its name always has a record.
    pub(crate) fn save(
        &self,
        folders: &Folders,
        address: &str,
        content: &[u8],
        now: Timestamp,
    ) -> Result<()> {
        let record = Record {
            source: SOURCE.to_owned(),
            address: address.to_owned(),
            saved: now,
            script: script_name(SOURCE),
            sha256: sha256(content),
            size: content.len() as u64,
        };
        let mut text =
            serde_json::to_vec_pretty(&record).map_err(Error::form("the record of a file"))?;
        text.push(b'\n');
        write_new(&self.place(folders), content, || {
            write_again(&self.record_place(folders), &text)
        })
    }

    /// Reads the saved file, or returns none if it is not here.
    ///
    /// # Errors
    ///
    /// Fails if the file has no record, or if it changed after it was saved.
    pub(crate) fn read(&self, folders: &Folders) -> Result<Option<Vec<u8>>> {
        let path = self.place(folders);
        if !is_here(&path)? {
            return Ok(None);
        }
        let record_path = self.record_place(folders);
        let record = fs::read(&record_path).map_err(Error::at(&record_path))?;
        let record: Record = serde_json::from_slice(&record)
            .map_err(Error::form(record_path.display().to_string()))?;
        let content = fs::read(&path).map_err(Error::at(&path))?;
        if sha256(&content) != record.sha256 {
            return Err(Error::form(path.display().to_string())(
                "the file changed after it was saved",
            ));
        }
        Ok(Some(content))
    }
}

/// Tells whether a file is here. An error is not a no, because a no costs a request.
fn is_here(path: &Path) -> Result<bool> {
    path.try_exists().map_err(Error::at(path))
}

impl<W: World> Visit<'_, W> {
    /// Gets the files that are not here, one at a time, and tells each one that arrives.
    ///
    /// It never asks twice for a file. The files that arrived stay if it stops.
    ///
    /// # Errors
    ///
    /// Fails during the pause after a refusal. Stops at the first answer that is not the expected file, and keeps
    /// that answer.
    pub fn get_readings(&mut self, list: &List, mut tell: impl FnMut(&Reading)) -> Result<()> {
        let client = self.client(&list.site, None)?;
        for reading in list.missing(self.folders)? {
            let address = list.address(reading);
            let reaction = self.ask(&client, &address)?;
            let problem = reaction.problem.as_ref().map_or_else(
                || reading.problem(&reaction.content),
                |problem| Some(problem.detail.clone()),
            );
            if let Some(detail) = problem {
                let name = format!("{FOLDER}-{}", reading.name());
                return Err(self.stop(&name, &address, &reaction, &detail));
            }
            reading.save(self.folders, &address, &reaction.content, self.world.now())?;
            tell(reading);
        }
        Ok(())
    }
}

/// Gets the missing files of a list from the SEC.
///
/// # Errors
///
/// Fails if another process uses the source, or at the first answer that is not the expected file.
pub fn get(
    folders: &Folders,
    settings: &Settings,
    definition: &Definition,
    world: &mut impl World,
    list: &List,
    tell: impl FnMut(&Reading),
) -> Result<()> {
    visit::start(folders, settings, definition, world, |visit| {
        visit.get_readings(list, tell)
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::definitions::sources;
    use crate::fake::{Clock, Site, answer};
    use crate::plan::find_source;
    use crate::records::Records;

    /// The list of two invented companies at a site.
    fn list(site: &str) -> List {
        let reading = |id: &str, cik| Reading {
            source: "cnbv".to_owned(),
            id: id.to_owned(),
            cik,
        };
        List {
            site: format!("{site}/facts/"),
            reading: vec![reading("ALFA", 7), reading("BETA", 8), reading("GAMA", 9)],
        }
    }

    fn file(cik: &str) -> String {
        format!("{{\"cik\": {cik},  \"entityName\": \"Alfa\", \"facts\": {{\"dei\": {{}}}}}}\n")
    }

    /// Returns the number that an address asks for.
    fn asked(path: &str) -> String {
        path.trim_start_matches("/facts/CIK")
            .trim_end_matches(".json")
            .trim_start_matches('0')
            .to_owned()
    }

    fn visit(folders: &Folders, list: &List) -> (Result<()>, Clock, Vec<String>) {
        let definition = find_source(false, SOURCE).unwrap();
        let mut clock = Clock::new();
        let mut told = Vec::new();
        let result = get(
            folders,
            &Settings::default(),
            &definition,
            &mut clock,
            list,
            |reading| told.push(reading.id.clone()),
        );
        (result, clock, told)
    }

    #[test]
    fn the_tracked_list_names_companies_of_their_source_once() {
        let list = List::tracked().unwrap();
        assert!(list.site.starts_with("https://") && list.site.ends_with('/'));
        assert!(!list.reading.is_empty());
        let sources = sources(false).unwrap();
        let (mut companies, mut numbers) = (HashSet::new(), HashSet::new());
        for reading in &list.reading {
            let source = sources.iter().find(|source| source.id == reading.source);
            let known = source
                .unwrap()
                .companies
                .iter()
                .any(|company| company.id == reading.id);
            assert!(known, "{}", reading.id);
            assert!(companies.insert((&reading.source, &reading.id)));
            assert!(numbers.insert(reading.cik), "{}", reading.cik);
        }
        assert_eq!(
            list.address(&list.reading[0]),
            "https://data.sec.gov/api/xbrl/companyfacts/CIK0001129137.json"
        );
    }

    #[test]
    fn it_asks_once_for_each_missing_file_and_saves_it_unchanged() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let site = Site::new(|heard| answer(200, "", file(&asked(&heard.path)).as_bytes()));
        let list = list(&site.origin);
        // One file is here before the visit.
        list.reading[1]
            .save(&folders, "before", b"saved", Timestamp::UNIX_EPOCH)
            .unwrap();
        let (result, clock, told) = visit(&folders, &list);
        result.unwrap();
        assert_eq!(told, ["ALFA", "GAMA"]);
        assert_eq!(clock.waits.len(), 2);
        assert!(clock.waits[1] >= 125, "{:?}", clock.waits);
        let heard = site.heard();
        let paths: Vec<&str> = heard.iter().map(|heard| heard.path.as_str()).collect();
        assert_eq!(
            paths,
            ["/facts/CIK0000000007.json", "/facts/CIK0000000009.json"]
        );
        let program = find_source(false, SOURCE).unwrap().client;
        assert_eq!(heard[0].header("user-agent"), program.as_deref());

        let saved = &list.reading[0];
        assert_eq!(
            fs::read(saved.place(&folders)).unwrap(),
            file("7").as_bytes()
        );
        let record: Record =
            serde_json::from_slice(&fs::read(saved.record_place(&folders)).unwrap()).unwrap();
        assert_eq!(record.address, list.address(saved));
        assert_eq!(record.sha256, sha256(file("7").as_bytes()));
        assert_eq!(record.size, file("7").len() as u64);
        assert_eq!(
            list.reading[1].read(&folders).unwrap().unwrap(),
            b"saved",
            "a saved file stays as it was"
        );

        let (again, clock, told) = visit(&folders, &list);
        again.unwrap();
        assert!(clock.waits.is_empty() && told.is_empty());
        assert_eq!(site.heard().len(), 2, "a saved file is not asked again");
    }

    #[test]
    fn it_stops_at_the_first_wrong_answer_and_keeps_it() {
        for (status, body, said, refusals) in [
            (200, file("10"), "the number 10", 0),
            (200, "<html>a page</html>".to_owned(), "expected a JSON", 0),
            (200, "{\"cik\": 8}".to_owned(), "missing field `facts`", 0),
            (200, "[]".to_owned(), "expected a JSON", 0),
            (404, file("8"), "the status is 404", 0),
            (403, "no".to_owned(), "the status is 403", 1),
        ] {
            let home = tempfile::tempdir().unwrap();
            let folders = Folders::new(home.path(), home.path(), false);
            let content = body.clone();
            let site = Site::new(move |heard| match asked(&heard.path).as_str() {
                "7" => answer(200, "", file("7").as_bytes()),
                _ => answer(status, "", content.as_bytes()),
            });
            let list = list(&site.origin);
            let (result, _, told) = visit(&folders, &list);
            let error = result.unwrap_err().to_string();
            assert!(error.contains(said), "{error}");
            assert!(error.contains(&list.address(&list.reading[1])), "{error}");
            assert_eq!(told, ["ALFA"]);
            assert_eq!(site.heard().len(), 2, "nothing else is asked");
            assert_eq!(
                list.missing(&folders).unwrap().len(),
                2,
                "what arrived stays"
            );
            let kept = fs::read_dir(folders.unexpected().join(SOURCE))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            assert_eq!(fs::read_to_string(kept.join("answer")).unwrap(), body);
            assert!(error.contains(&kept.display().to_string()), "{error}");

            let records = Records::open(&folders.records()).unwrap();
            assert_eq!(records.refusals(SOURCE).unwrap().len(), refusals);
            if refusals > 0 {
                let (again, _, _) = visit(&folders, &list);
                assert!(matches!(again, Err(Error::Paused { .. })));
                assert_eq!(site.heard().len(), 2, "nothing goes out in the pause");
            }
        }
    }

    #[test]
    fn a_number_with_zeros_at_the_start_is_the_same_number() {
        let reading = &list("").reading[0];
        assert_eq!(reading.problem(file("\"0000000007\"").as_bytes()), None);
        assert!(reading.problem(file("\"0000000070\"").as_bytes()).is_some());
    }

    #[test]
    fn a_file_that_changed_is_not_read() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let reading = &list("").reading[0];
        assert!(reading.read(&folders).unwrap().is_none());
        reading
            .save(&folders, "a", b"one", Timestamp::UNIX_EPOCH)
            .unwrap();
        assert_eq!(reading.read(&folders).unwrap().unwrap(), b"one");
        fs::write(reading.place(&folders), "two").unwrap();
        assert!(reading.read(&folders).is_err());
    }

    #[test]
    fn nothing_is_asked_while_another_process_uses_the_source() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let site = Site::new(|_| answer(200, "", b""));
        let lock = crate::recovery::lock(&folders, SOURCE).unwrap().unwrap();
        let (result, _, _) = visit(&folders, &list(&site.origin));
        assert!(matches!(result, Err(Error::Busy(_))));
        assert!(site.heard().is_empty());
        drop(lock);
    }
}
