//! Gets and keeps what funds of the United States hold of the companies of other sources.
//!
//! Each fund tells the SEC what it holds at the end of each month, with the number of shares and their value (Form
//! N-PORT). The SEC publishes all the reports of a quarter as one large file, a data set. A person names the
//! quarters, and each data set is asked for once. The same waits, lock and pause as for the reports apply, because it
//! is one source.
//!
//! A data set stays as it arrived. The rows of the shares of the listed countries are cut out of it into a small
//! file beside it, and the files for other programs come from these rows.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use scriptorium_protocol::Quarter;
use serde::{Deserialize, Serialize};

use super::SOURCE;
use super::data_set::{self, COLUMNS, Wanted};
use super::readings::Record;
use crate::config::Settings;
use crate::definitions::Definition;
use crate::engine::{World, script_name};
use crate::files::{Part, sha256_of, write_again};
use crate::folders::Folders;
use crate::visit::{self, Limits, Visit};
use crate::{Error, Result};

/// Folder of the data sets, below the originals of the SEC. The reports have folders with the names of companies.
const FOLDER: &str = "nport";
/// Ending of a data set.
const DATA_SET: &str = "zip";
/// Ending of the record of a data set.
const RECORD: &str = "record.json";
/// Ending of the rows that were cut out of a data set.
const ROWS: &str = "rows.tsv";
/// Ending of the record of the rows.
const ROWS_RECORD: &str = "rows.record.json";

const BYTES_OF_MEGABYTE: u64 = 1024 * 1024;

/// The tracked list of the shares whose holders are kept.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// Address of the folder of the data sets.
    pub(crate) site: String,
    /// The first quarter with a data set.
    pub(crate) first: Quarter,
    /// Largest data set that is accepted.
    pub(crate) largest_megabytes: u64,
    /// Longest time for one data set.
    pub(crate) longest_seconds: u64,
    /// A holding is kept if its ISIN starts with one of these.
    pub(crate) countries: Vec<String>,
    /// And if its kind, as the funds name it, is one of these.
    pub(crate) kinds: Vec<String>,
    /// The shares of the companies.
    pub(crate) share: Vec<Share>,
}

/// The shares of a company of another source.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Share {
    /// Short name of the other source.
    pub source: String,
    /// The company, as the other source names it.
    pub id: String,
    /// The ISIN of its share. A share that changed its ISIN has the old ones too.
    pub isin: Vec<String>,
}

/// The data set of one quarter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DataSet(Quarter);

/// How the rows of a data set were cut out. It is beside the rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CutRecord {
    /// Name and version of the script.
    pub script: String,
    /// The SHA-256 of the data set.
    pub sha256: String,
    /// The starts of the ISIN that were kept.
    pub countries: Vec<String>,
    /// The kinds that were kept.
    pub kinds: Vec<String>,
    /// Rows in the file.
    pub rows: u64,
    /// The reason for each table with names that the data set does not have in the known form. The rows have no
    /// names from it.
    pub without: Vec<String>,
    /// Lines of the data set that could not be read. Nothing is known about them.
    pub unread_lines: u64,
}

impl List {
    /// Reads the tracked list.
    ///
    /// # Errors
    ///
    /// Fails if the list has a wrong form.
    pub fn tracked() -> Result<Self> {
        toml::from_str(include_str!("../../../../sources/sec/holdings.toml"))
            .map_err(Error::form("sources/sec/holdings.toml"))
    }

    /// Returns the data sets of some quarters, each one once and the oldest first.
    ///
    /// # Errors
    ///
    /// Fails if a quarter is before the first data set.
    pub fn data_sets(&self, quarters: &[Quarter]) -> Result<Vec<DataSet>> {
        if let Some(early) = quarters.iter().find(|quarter| **quarter < self.first) {
            return Err(Error::form("the quarters")(format!(
                "{early} is before the first data set, {}",
                self.first
            )));
        }
        let mut sets: Vec<DataSet> = quarters.iter().copied().map(DataSet).collect();
        sets.sort_unstable();
        sets.dedup();
        Ok(sets)
    }

    /// Returns the data sets that are not here. A data set whose rows are here is here, also if a person moved the
    /// large file to another place.
    ///
    /// # Errors
    ///
    /// Fails if the system does not say whether a file is here.
    pub fn missing(&self, folders: &Folders, sets: &[DataSet]) -> Result<Vec<DataSet>> {
        let mut missing = Vec::new();
        for set in sets {
            if !is_here(&set.place(folders))? && !is_here(&set.rows_place(folders))? {
                missing.push(*set);
            }
        }
        Ok(missing)
    }

    /// Returns the data sets with a file here, the oldest first.
    ///
    /// # Errors
    ///
    /// Fails if the folder cannot be read.
    pub fn saved(folders: &Folders) -> Result<Vec<DataSet>> {
        let folder = folder(folders);
        if !is_here(&folder)? {
            return Ok(Vec::new());
        }
        let mut sets = Vec::new();
        for entry in fs::read_dir(&folder).map_err(Error::at(&folder))? {
            let name = entry.map_err(Error::at(&folder))?.file_name();
            let set = name.to_str().and_then(|name| {
                let (set, ending) = name.split_once('.')?;
                [DATA_SET, ROWS]
                    .contains(&ending)
                    .then(|| DataSet::named(set))?
            });
            sets.extend(set);
        }
        sets.sort_unstable();
        sets.dedup();
        Ok(sets)
    }

    /// Cuts the rows of the listed countries out of each data set here that has no rows of this list, and returns
    /// what was cut. It asks no source.
    ///
    /// # Errors
    ///
    /// Fails if a data set changed after it was saved, or if the rows of a data set are of another list and the
    /// data set is not here.
    pub fn cut_missing(&self, folders: &Folders) -> Result<Vec<(DataSet, CutRecord)>> {
        let mut cuts = Vec::new();
        for set in Self::saved(folders)? {
            if self.is_cut(folders, set)? {
                continue;
            }
            cuts.push((set, self.cut(folders, set)?));
        }
        Ok(cuts)
    }

    /// Returns the rows that were cut out of the data sets here, with the name of each data set.
    ///
    /// # Errors
    ///
    /// Fails if the rows of a data set are not here or have a wrong form.
    pub(crate) fn rows(&self, folders: &Folders) -> Result<Vec<(DataSet, Vec<Vec<String>>)>> {
        let mut all = Vec::new();
        for set in Self::saved(folders)? {
            let path = set.rows_place(folders);
            let content = fs::read_to_string(&path).map_err(Error::at(&path))?;
            let wrong = |what: &str| Error::form(path.display().to_string())(what.to_owned());
            let mut lines = content.lines();
            if lines.next() != Some(COLUMNS.join("\t").as_str()) {
                return Err(wrong("the first line does not name the columns"));
            }
            let rows: Vec<Vec<String>> = lines
                .map(|line| line.split('\t').map(str::to_owned).collect())
                .collect();
            if rows
                .iter()
                .any(|row: &Vec<String>| row.len() != COLUMNS.len())
            {
                return Err(wrong("a row has another number of columns"));
            }
            all.push((set, rows));
        }
        Ok(all)
    }

    /// Returns the size of the largest data set that is accepted, in megabytes.
    #[must_use]
    pub const fn largest_megabytes(&self) -> u64 {
        self.largest_megabytes
    }

    fn address(&self, set: DataSet) -> String {
        format!("{}{}_nport.{DATA_SET}", self.site, set.name())
    }

    fn limits(&self) -> Limits {
        Limits {
            largest: self.largest_megabytes.saturating_mul(BYTES_OF_MEGABYTE),
            longest: Duration::from_secs(self.longest_seconds),
        }
    }

    fn wanted(&self) -> Wanted<'_> {
        Wanted {
            countries: &self.countries,
            kinds: &self.kinds,
        }
    }

    /// Tells whether the rows of a data set are here and were cut with this list.
    fn is_cut(&self, folders: &Folders, set: DataSet) -> Result<bool> {
        let path = set.place(folders).with_extension(ROWS_RECORD);
        if !is_here(&path)? || !is_here(&set.rows_place(folders))? {
            return Ok(false);
        }
        let record = fs::read(&path).map_err(Error::at(&path))?;
        let record: CutRecord =
            serde_json::from_slice(&record).map_err(Error::form(path.display().to_string()))?;
        Ok(record.countries == self.countries && record.kinds == self.kinds)
    }

    /// Cuts the rows out of one data set and writes them with their record.
    fn cut(&self, folders: &Folders, set: DataSet) -> Result<CutRecord> {
        let path = set.place(folders);
        if !is_here(&path)? {
            return Err(Error::form(set.rows_place(folders).display().to_string())(
                "the rows were cut with another list, and the data set is not here",
            ));
        }
        let sha256 = set.checked(folders)?;
        let cut = data_set::cut(&path, self.wanted())?;
        let mut content = COLUMNS.join("\t");
        content.push('\n');
        for row in &cut.rows {
            content.push_str(&row.join("\t"));
            content.push('\n');
        }
        let record = CutRecord {
            script: script_name(SOURCE),
            sha256,
            countries: self.countries.clone(),
            kinds: self.kinds.clone(),
            rows: cut.rows.len() as u64,
            unread_lines: cut.unread_lines,
            without: cut.without,
        };
        write_again(&set.rows_place(folders), content.as_bytes())?;
        write_again(&path.with_extension(ROWS_RECORD), &pretty(&record)?)?;
        Ok(record)
    }
}

impl DataSet {
    /// Name of the data set: the year and the quarter, as the SEC writes them.
    #[must_use]
    pub fn name(self) -> String {
        format!("{}q{}", self.0.year(), self.0.number())
    }

    /// Returns the data set with a name, if it is one.
    fn named(name: &str) -> Option<Self> {
        let (year, number) = name.split_once('q')?;
        let set = Self(Quarter::new(year.parse().ok()?, number.parse().ok()?)?);
        (set.name() == name).then_some(set)
    }

    /// The saved data set.
    pub(crate) fn place(self, folders: &Folders) -> PathBuf {
        folder(folders).join(format!("{}.{DATA_SET}", self.name()))
    }

    /// The rows that were cut out of it.
    pub(crate) fn rows_place(self, folders: &Folders) -> PathBuf {
        self.place(folders).with_extension(ROWS)
    }

    /// Gives the part that arrived its name, with its record. The record is written first, so a data set with its
    /// name always has a record.
    fn save(self, folders: &Folders, address: &str, part: Part, now: Timestamp) -> Result<()> {
        let (sha256, size) = sha256_of(part.path())?;
        let record = Record {
            source: SOURCE.to_owned(),
            address: address.to_owned(),
            saved: now,
            script: script_name(SOURCE),
            sha256,
            size,
        };
        let text = pretty(&record)?;
        let place = self.place(folders).with_extension(RECORD);
        part.finish(|| write_again(&place, &text))
    }

    /// Returns the SHA-256 of the saved data set.
    ///
    /// # Errors
    ///
    /// Fails if the data set has no record, or if it changed after it was saved.
    fn checked(self, folders: &Folders) -> Result<String> {
        let path = self.place(folders);
        let record_path = path.with_extension(RECORD);
        let record = fs::read(&record_path).map_err(Error::at(&record_path))?;
        let record: Record = serde_json::from_slice(&record)
            .map_err(Error::form(record_path.display().to_string()))?;
        let (sha256, _) = sha256_of(&path)?;
        if sha256 != record.sha256 {
            return Err(Error::form(path.display().to_string())(
                "the file changed after it was saved",
            ));
        }
        Ok(sha256)
    }
}

fn folder(folders: &Folders) -> PathBuf {
    folders.originals().join(SOURCE).join(FOLDER)
}

/// Returns a record as the text of its file.
fn pretty(record: &impl Serialize) -> Result<Vec<u8>> {
    let mut text =
        serde_json::to_vec_pretty(record).map_err(Error::form("the record of a file"))?;
    text.push(b'\n');
    Ok(text)
}

/// Tells whether a file is here. An error is not a no, because a no costs a request.
fn is_here(path: &Path) -> Result<bool> {
    path.try_exists().map_err(Error::at(path))
}

impl<W: World> Visit<'_, W> {
    /// Gets the data sets that are not here, one at a time, cuts the rows out of each one and tells what arrived.
    ///
    /// It never asks twice for a data set. The ones that arrived stay if it stops. A complete file that an earlier
    /// run left without its name gets its name, and is not asked for.
    ///
    /// # Errors
    ///
    /// Fails during the pause after a refusal, or if the disk has no room for the largest data set. Stops at the
    /// first answer that is not a complete ZIP, and keeps what arrived. Fails without a request if an earlier run
    /// left a part that is not complete.
    pub fn get_holdings(
        &mut self,
        list: &List,
        sets: &[DataSet],
        mut tell: impl FnMut(DataSet, &CutRecord),
    ) -> Result<()> {
        let client = self.client(&list.site, None)?;
        for set in list.missing(self.folders, sets)? {
            let address = list.address(set);
            let target = set.place(self.folders);
            let part = match left_whole(&target)? {
                Some(part) => part,
                None => {
                    let (reaction, part) = self.fetch(&client, &address, &target, list.limits())?;
                    let problem = reaction.problem.as_ref().map_or_else(
                        || data_set::broken(part.path()),
                        |problem| Some(problem.detail.clone()),
                    );
                    if let Some(detail) = problem {
                        // A problem with the part must not hide the problem with the answer.
                        let kept = match part.leave() {
                            Ok(Some(path)) => {
                                format!(". What arrived of the file is in {}", path.display())
                            }
                            Ok(None) => String::new(),
                            Err(error) => {
                                format!(". What arrived of the file could not be kept: {error}")
                            }
                        };
                        let name = format!("{FOLDER}-{}", set.name());
                        return Err(self.stop(
                            &name,
                            &address,
                            &reaction,
                            &format!("{detail}{kept}"),
                        ));
                    }
                    part
                }
            };
            let arrived = part.path().display().to_string();
            set.save(self.folders, &address, part, self.world.now())
                .map_err(|error| {
                    Error::form(arrived)(format!(
                        "the file is complete, but it did not get its name: {error}. The next run uses this part \
                         and does not ask again"
                    ))
                })?;
            let cut = list.cut(self.folders, set).map_err(|error| {
                Error::form(target.display().to_string())(format!(
                    "the data set is saved, but its rows were not cut: {error}. Nothing else was asked"
                ))
            })?;
            tell(set, &cut);
        }
        Ok(())
    }
}

/// Returns the complete part of a data set that an earlier run left, if it left one. A run that ended between the
/// last piece and the name leaves such a part, and a second request for it would be a waste.
///
/// # Errors
///
/// Fails if earlier runs left only parts that are not complete. A person decides what happens to them.
fn left_whole(target: &Path) -> Result<Option<Part>> {
    let mut reasons = Vec::new();
    for part in Part::left(target)? {
        match data_set::broken(part.path()) {
            None => return Ok(Some(part)),
            Some(reason) => reasons.push(format!("{}: {reason}", part.path().display())),
        }
    }
    if reasons.is_empty() {
        return Ok(None);
    }
    Err(Error::form(target.display().to_string())(format!(
        "an earlier run left a part of this file that is not complete, so nothing was asked. To ask again, move the \
         part to another place. {}",
        reasons.join("; ")
    )))
}

/// Gets the missing data sets of some quarters from the SEC.
///
/// # Errors
///
/// Fails if another process uses the source, or at the first answer that is not a data set.
pub fn get(
    folders: &Folders,
    settings: &Settings,
    definition: &Definition,
    world: &mut impl World,
    list: &List,
    sets: &[DataSet],
    tell: impl FnMut(DataSet, &CutRecord),
) -> Result<()> {
    visit::start(folders, settings, definition, world, |visit| {
        visit.get_holdings(list, sets, tell)
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::catalog::disk;
    use crate::definitions::sources;
    use crate::fake::{Clock, Site, answer};
    use crate::plan::find_source;
    use crate::records::Records;
    use crate::sec::data_set::example::{self, ALFA, BETA, data_set};

    /// The list of three invented companies at a site.
    pub(crate) fn list(site: &str) -> List {
        let share = |id: &str, isin: &[&str]| Share {
            source: "cnbv".to_owned(),
            id: id.to_owned(),
            isin: isin.iter().map(|isin| (*isin).to_owned()).collect(),
        };
        List {
            site: format!("{site}/sets/"),
            first: quarter("2019-Q4"),
            largest_megabytes: 1,
            longest_seconds: 30,
            countries: vec!["MX".to_owned()],
            kinds: vec!["EC".to_owned(), "EP".to_owned()],
            share: vec![
                share("ALFA", &[ALFA, "MXP000000001"]),
                share("BETA", &[BETA]),
                share("GAMA", &["MX01GA000003"]),
            ],
        }
    }

    fn quarter(text: &str) -> Quarter {
        text.parse().unwrap()
    }

    fn set(text: &str) -> DataSet {
        DataSet(quarter(text))
    }

    /// Puts a data set in its place with its record, as a visit does.
    pub(crate) fn save(folders: &Folders, quarter: &str, content: &[u8]) {
        let set = set(quarter);
        let mut part = Part::new(&set.place(folders)).unwrap();
        std::io::Write::write_all(part.file(), content).unwrap();
        set.save(folders, "an address", part, Timestamp::UNIX_EPOCH)
            .unwrap();
    }

    type Told = Vec<(String, u64)>;

    fn visit(folders: &Folders, list: &List, quarters: &[&str]) -> (Result<()>, Clock, Told) {
        visit_with(folders, &Settings::default(), list, quarters)
    }

    fn visit_with(
        folders: &Folders,
        settings: &Settings,
        list: &List,
        quarters: &[&str],
    ) -> (Result<()>, Clock, Told) {
        let definition = find_source(false, SOURCE).unwrap();
        let mut clock = Clock::new();
        let mut told = Vec::new();
        let quarters: Vec<Quarter> = quarters.iter().map(|text| quarter(text)).collect();
        let sets = list.data_sets(&quarters).unwrap();
        let result = get(
            folders,
            settings,
            &definition,
            &mut clock,
            list,
            &sets,
            |set, cut| told.push((set.name(), cut.rows)),
        );
        (result, clock, told)
    }

    /// Returns the files of the folder of the data sets, by name.
    fn files(folders: &Folders) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder(folders))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_tracked_list_names_shares_of_companies_of_their_source_once() {
        let list = List::tracked().unwrap();
        assert!(list.site.starts_with("https://") && list.site.ends_with('/'));
        assert!(!list.share.is_empty() && !list.countries.is_empty() && !list.kinds.is_empty());
        assert!(list.largest_megabytes > 0 && list.longest_seconds > 0);
        let sources = sources(false).unwrap();
        let (mut companies, mut shares) = (HashSet::new(), HashSet::new());
        for share in &list.share {
            let source = sources.iter().find(|source| source.id == share.source);
            let known = source
                .unwrap()
                .companies
                .iter()
                .any(|company| company.id == share.id);
            assert!(known, "{}", share.id);
            assert!(companies.insert((&share.source, &share.id)));
            assert!(!share.isin.is_empty());
            for isin in &share.isin {
                assert!(shares.insert(isin), "{isin}");
                assert!(isin.len() == 12 && isin.bytes().all(|byte| byte.is_ascii_alphanumeric()));
                let kept = list
                    .countries
                    .iter()
                    .any(|country| isin.starts_with(country));
                assert!(kept, "{isin} is not of a country that is kept");
            }
        }
        assert_eq!(
            list.address(set("2026-Q3")),
            "https://www.sec.gov/files/dera/data/form-n-port-data-sets/2026q3_nport.zip"
        );
    }

    #[test]
    fn a_person_names_the_quarters_and_none_is_before_the_first_data_set() {
        let list = list("http://localhost");
        let quarters = ["2026-Q3", "2019-Q4", "2026-Q3"].map(quarter);
        let sets = list.data_sets(&quarters).unwrap();
        assert_eq!(sets, [set("2019-Q4"), set("2026-Q3")]);
        assert_eq!(sets[0].name(), "2019q4");
        assert_eq!(DataSet::named("2019q4"), Some(sets[0]));
        for wrong in ["2019q5", "2019Q4", "19q4", "q4", "2019q04", "notes"] {
            assert_eq!(DataSet::named(wrong), None, "{wrong}");
        }
        let error = list
            .data_sets(&[quarter("2019-Q3")])
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("2019-Q3 is before the first data set, 2019-Q4"),
            "{error}"
        );
    }

    #[test]
    fn it_asks_once_for_each_missing_data_set_and_saves_it_unchanged_with_its_rows() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let site = Site::new(|_| answer(200, "", &data_set()));
        let list = list(&site.origin);

        let (result, clock, told) = visit(&folders, &list, &["2026-Q3", "2026-Q2"]);
        result.unwrap();
        assert_eq!(told, [("2026q2".to_owned(), 4), ("2026q3".to_owned(), 4)]);
        let heard = site.heard();
        let paths: Vec<&str> = heard.iter().map(|heard| heard.path.as_str()).collect();
        assert_eq!(paths, ["/sets/2026q2_nport.zip", "/sets/2026q3_nport.zip"]);
        let definition = find_source(false, SOURCE).unwrap();
        assert_eq!(heard[0].header("user-agent"), definition.client.as_deref());
        assert_eq!(clock.waits.len(), 2);

        let place = set("2026-Q3").place(&folders);
        assert_eq!(fs::read(&place).unwrap(), data_set());
        let record: Record =
            serde_json::from_slice(&fs::read(place.with_extension(RECORD)).unwrap()).unwrap();
        assert_eq!(record.address, list.address(set("2026-Q3")));
        assert_eq!(record.size, data_set().len() as u64);
        assert_eq!(record.sha256, crate::files::sha256(&data_set()));
        let cut: CutRecord =
            serde_json::from_slice(&fs::read(place.with_extension(ROWS_RECORD)).unwrap()).unwrap();
        assert_eq!((cut.rows, cut.unread_lines), (4, 1));
        assert_eq!(cut.sha256, record.sha256);
        assert_eq!(
            list.rows(&folders).unwrap()[1],
            (set("2026-Q3"), example::rows())
        );
        assert_eq!(
            files(&folders),
            [
                "2026q2.record.json",
                "2026q2.rows.record.json",
                "2026q2.rows.tsv",
                "2026q2.zip",
                "2026q3.record.json",
                "2026q3.rows.record.json",
                "2026q3.rows.tsv",
                "2026q3.zip",
            ]
        );

        // A person moved a data set to another disk. Its rows say that it was here.
        fs::rename(&place, home.path().join("moved.zip")).unwrap();
        let (again, clock, told) = visit(&folders, &list, &["2026-Q2", "2026-Q3"]);
        again.unwrap();
        assert!(told.is_empty() && clock.waits.is_empty());
        assert_eq!(site.heard().len(), 2, "nothing is asked twice");
        assert_eq!(
            List::saved(&folders).unwrap(),
            [set("2026-Q2"), set("2026-Q3")]
        );
        assert_eq!(list.rows(&folders).unwrap().len(), 2);
    }

    #[test]
    fn it_stops_at_the_first_answer_that_is_not_a_data_set() {
        let mut cut = answer(200, "", &data_set());
        cut.truncate(cut.len() - 100);
        let page = b"<html>a page</html>".to_vec();
        for (content, megabytes, said, refusals, stays) in [
            (answer(404, "", b"no"), 1, "the status is 404", 0, false),
            (answer(403, "", b"no"), 1, "the status is 403", 1, false),
            (
                answer(200, "", &page),
                1,
                "expected a ZIP with the tables",
                0,
                true,
            ),
            (
                answer(200, "", &data_set()),
                0,
                "the answer is too large",
                0,
                false,
            ),
            (cut, 1, "the answer is not complete", 0, true),
        ] {
            let home = tempfile::tempdir().unwrap();
            let folders = Folders::new(home.path(), home.path(), false);
            let site = Site::new(move |heard| {
                if heard.path.contains("2026q2") {
                    answer(200, "", &data_set())
                } else {
                    content.clone()
                }
            });
            let list = List {
                largest_megabytes: megabytes,
                ..list(&site.origin)
            };
            if megabytes == 0 {
                save(&folders, "2026-Q2", &data_set());
            }
            let quarters = ["2026-Q2", "2026-Q3", "2026-Q4"];
            let (result, _, told) = visit(&folders, &list, &quarters);
            let error = result.unwrap_err().to_string();
            assert!(error.contains(said), "{error}");
            assert!(error.contains(&list.address(set("2026-Q3"))), "{error}");
            assert!(error.contains("Nothing else was asked"), "{error}");
            assert_eq!(told.len(), usize::from(megabytes > 0));
            assert_eq!(site.heard().len(), 1 + told.len(), "nothing else is asked");

            let sets = list.data_sets(&quarters.map(quarter)).unwrap();
            let missing = list.missing(&folders, &sets).unwrap();
            assert_eq!(
                missing,
                [set("2026-Q3"), set("2026-Q4")],
                "what arrived stays"
            );
            let parts: Vec<String> = files(&folders)
                .into_iter()
                .filter(|name| name.ends_with(".part"))
                .collect();
            if stays {
                assert_eq!(parts, ["2026q3.zip.1.part"], "{said}");
                let part = folder(&folders).join(&parts[0]);
                assert!(error.contains(&part.display().to_string()), "{error}");
                assert!(fs::metadata(part).unwrap().len() > 0);

                // The next run asks nothing while the part that is not complete is here.
                let heard = site.heard().len();
                let (again, _, _) = visit(&folders, &list, &["2026-Q3"]);
                let again = again.unwrap_err().to_string();
                assert!(again.contains("so nothing was asked"), "{again}");
                assert!(again.contains(&parts[0]), "{again}");
                assert_eq!(site.heard().len(), heard);
            } else {
                assert!(parts.is_empty(), "{said}: {parts:?}");
            }
            assert!(
                fs::read_dir(folders.unexpected().join(SOURCE))
                    .unwrap()
                    .count()
                    == 1
            );

            let records = Records::open(&folders.records()).unwrap();
            assert_eq!(records.refusals(SOURCE).unwrap().len(), refusals);
        }
    }

    #[test]
    fn it_asks_nothing_if_the_disk_has_no_room_for_the_largest_data_set() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        if disk(home.path()).is_none() {
            // This system does not say how much room a disk has, so the check has nothing to read.
            return;
        }
        let site = Site::new(|_| answer(200, "", &data_set()));
        let list = List {
            largest_megabytes: u64::MAX / BYTES_OF_MEGABYTE / 2,
            ..list(&site.origin)
        };
        let settings = Settings {
            keep_free_megabytes: 0,
            ..Settings::default()
        };
        let (result, _, told) = visit_with(&folders, &settings, &list, &["2026-Q3"]);
        let error = result.unwrap_err().to_string();
        assert!(error.contains("enough free space"), "{error}");
        assert!(told.is_empty() && site.heard().is_empty());
        assert!(!folder(&folders).exists() || files(&folders).is_empty());
    }

    #[test]
    fn the_rows_are_cut_again_if_the_list_changes_and_the_data_set_is_here() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let list = list("http://localhost");
        assert!(List::saved(&folders).unwrap().is_empty());
        assert!(list.cut_missing(&folders).unwrap().is_empty());

        save(&folders, "2026-Q3", &data_set());
        let cuts = list.cut_missing(&folders).unwrap();
        assert_eq!(cuts.len(), 1);
        assert_eq!((cuts[0].0, cuts[0].1.rows), (set("2026-Q3"), 4));
        assert!(list.cut_missing(&folders).unwrap().is_empty());

        let debts = List {
            kinds: vec!["DBT".to_owned()],
            ..list.clone()
        };
        let cuts = debts.cut_missing(&folders).unwrap();
        assert_eq!(cuts[0].1.rows, 1);
        assert_eq!(debts.rows(&folders).unwrap()[0].1[0][2], "ALFA 5.25 2030");

        // The large file is in another place, so the rows of the other list cannot be made again.
        let place = set("2026-Q3").place(&folders);
        let content = fs::read(&place).unwrap();
        fs::remove_file(&place).unwrap();
        assert!(debts.cut_missing(&folders).unwrap().is_empty());
        let error = list.cut_missing(&folders).unwrap_err().to_string();
        assert!(error.contains("the data set is not here"), "{error}");

        // A data set that is not the saved one is not read.
        let mut other = content;
        other.push(b' ');
        fs::write(&place, other).unwrap();
        let error = list.cut_missing(&folders).unwrap_err().to_string();
        assert!(
            error.contains("the file changed after it was saved"),
            "{error}"
        );
    }

    #[test]
    fn a_complete_zip_that_cannot_be_read_is_saved_and_not_asked_for_again() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let other = example::zip(&[("readme.htm", b"another form")]);
        let content = other.clone();
        let site = Site::new(move |_| answer(200, "", &content));
        let list = list(&site.origin);

        let (result, _, told) = visit(&folders, &list, &["2026-Q3", "2026-Q4"]);
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("the data set is saved, but its rows were not cut"),
            "{error}"
        );
        assert!(error.contains("no table"), "{error}");
        assert!(told.is_empty());
        assert_eq!(site.heard().len(), 1, "nothing else is asked");
        assert_eq!(fs::read(set("2026-Q3").place(&folders)).unwrap(), other);
        assert!(files(&folders).contains(&"2026q3.record.json".to_owned()));

        let sets = list.data_sets(&[quarter("2026-Q3")]).unwrap();
        assert!(list.missing(&folders, &sets).unwrap().is_empty());
        let (again, _, _) = visit(&folders, &list, &["2026-Q3"]);
        again.unwrap();
        assert_eq!(
            site.heard().len(),
            1,
            "the saved file is not asked for again"
        );
    }

    #[test]
    fn a_complete_part_of_an_earlier_run_gets_its_name_without_a_request() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let site = Site::new(|_| answer(404, "", b"no"));
        let list = list(&site.origin);
        fs::create_dir_all(folder(&folders)).unwrap();
        let mut cut = data_set();
        cut.truncate(cut.len() - 100);
        fs::write(folder(&folders).join("2026q3.zip.1.part"), cut).unwrap();
        fs::write(folder(&folders).join("2026q3.zip.2.part"), data_set()).unwrap();

        let (result, clock, told) = visit(&folders, &list, &["2026-Q3"]);
        result.unwrap();
        assert!(
            site.heard().is_empty(),
            "the file is here, so nothing is asked"
        );
        assert!(clock.waits.is_empty());
        assert_eq!(told, [("2026q3".to_owned(), example::rows().len() as u64)]);
        assert_eq!(
            fs::read(set("2026-Q3").place(&folders)).unwrap(),
            data_set()
        );
        assert_eq!(
            files(&folders),
            [
                "2026q3.record.json",
                "2026q3.rows.record.json",
                "2026q3.rows.tsv",
                "2026q3.zip",
                "2026q3.zip.1.part",
            ],
            "the part that is not complete stays"
        );
        assert_eq!(set("2026-Q3").checked(&folders).unwrap().len(), 64);
    }
}
