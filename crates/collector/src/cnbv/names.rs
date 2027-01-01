//! Gets and keeps the files of the taxonomies of CNBV, which give a report the names and the order of its lines.
//!
//! Each file is asked for once. The same waits, rests and lock as for the reports apply, because it is one source.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use jiff::Timestamp;
use scriptorium_protocol::{Seconds, Statement, StopReason};
use serde::Deserialize;

use super::{CERTIFICATE, SOURCE};
use crate::config::Settings;
use crate::definitions::Definition;
use crate::engine::{Reaction, World};
use crate::files::{sha256, write_new};
use crate::folders::Folders;
use crate::http::Client;
use crate::plan::{is_full, left_to_wait, since_rest};
use crate::records::Records;
use crate::taxonomy::Taxonomy;
use crate::{Error, Result};

/// The tracked list of files.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// Address of the folder of all versions.
    site: String,
    /// Language of the names.
    pub language: String,
    /// The main statements, by the last part of the role of their section.
    pub statements: HashMap<String, Statement>,
    /// The accounting standard of the numbers.
    pub standard: String,
    /// The facts of a report about itself.
    pub cover: Cover,
    /// What a document that is not a report is, by the start of the name of its taxonomy.
    other_documents: HashMap<String, String>,
    versions: Vec<Version>,
}

/// The names of the facts that a report has about itself.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cover {
    /// The last day of the period of the report.
    pub period_end: String,
    /// The quarter, and whether the numbers are audited.
    pub form: String,
}

/// A version of the taxonomy.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Version {
    id: String,
    files: Vec<Needed>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Needed {
    path: String,
    sha256: String,
}

impl List {
    /// Reads the tracked list.
    ///
    /// # Errors
    ///
    /// Fails if the list has a wrong form.
    pub fn tracked() -> Result<Self> {
        toml::from_str(include_str!("../../../../sources/cnbv/taxonomy.toml"))
            .map_err(Error::form("the list of the taxonomy"))
    }

    /// Reads the taxonomy that the address of a schema names. Without its files, another version is better than
    /// nothing, because most of the names are the same. Returns none if no version is complete.
    ///
    /// # Errors
    ///
    /// Fails if a file changed after it was saved.
    pub fn read(&self, folders: &Folders, schema: &str) -> Result<Option<Taxonomy>> {
        Ok(self
            .read_named(folders, schema)?
            .map(|(_, taxonomy)| taxonomy))
    }

    /// Reads a taxonomy as [`List::read`] does, and also returns the version that the files are of.
    ///
    /// # Errors
    ///
    /// Fails if a file changed after it was saved.
    pub fn read_named(&self, folders: &Folders, schema: &str) -> Result<Option<(&str, Taxonomy)>> {
        let mut versions: Vec<&Version> = self.versions.iter().collect();
        versions.sort_by_key(|version| !schema.split('/').any(|part| part == version.id));
        for version in versions {
            if version.missing(folders).next().is_some() {
                continue;
            }
            let mut taxonomy = Taxonomy::default();
            for file in &version.files {
                let path = version.place(folders, file);
                let content = fs::read(&path).map_err(Error::at(&path))?;
                if sha256(&content) != file.sha256 {
                    return Err(Error::form("a file of the taxonomy")(format!(
                        "{} changed after it was saved",
                        path.display()
                    )));
                }
                let text = String::from_utf8(content)
                    .map_err(Error::form("the text of a file of the taxonomy"))?;
                taxonomy.add(&text, &self.language)?;
            }
            return Ok(Some((version.id.as_str(), taxonomy)));
        }
        Ok(None)
    }

    /// Returns what a document is, if the address of its schema says that it is not a report.
    #[must_use]
    pub fn other_document(&self, schema: &str) -> Option<&str> {
        self.other_documents
            .iter()
            .find(|(start, _)| {
                schema
                    .split('/')
                    .any(|part| part.starts_with(start.as_str()))
            })
            .map(|(_, kind)| kind.as_str())
    }

    fn version(&self, id: &str) -> Result<&Version> {
        self.versions
            .iter()
            .find(|version| version.id == id)
            .ok_or_else(|| {
                let known: Vec<&str> = self
                    .versions
                    .iter()
                    .map(|known| known.id.as_str())
                    .collect();
                Error::NotFound(format!("the version {id} (known: {})", known.join(", ")))
            })
    }

    /// Returns how many files of a version are not here.
    ///
    /// # Errors
    ///
    /// Fails if the list does not have the version.
    pub fn count_missing(&self, folders: &Folders, version: &str) -> Result<usize> {
        Ok(self.version(version)?.missing(folders).count())
    }
}

impl Version {
    fn place(&self, folders: &Folders, file: &Needed) -> PathBuf {
        folders
            .taxonomies()
            .join(SOURCE)
            .join(&self.id)
            .join(&file.path)
    }

    fn missing<'a>(&'a self, folders: &'a Folders) -> impl Iterator<Item = &'a Needed> {
        self.files
            .iter()
            .filter(|file| !self.place(folders, file).exists())
    }
}

/// What a visit to the site needs. The caller holds the lock of the source.
pub struct Visit<'a, W> {
    /// The clock and the chance.
    pub world: &'a mut W,
    /// The folders.
    pub folders: &'a Folders,
    /// The settings.
    pub settings: &'a Settings,
    /// The records, which know when the source got its last request.
    pub records: &'a mut Records,
    /// The source, with its waits.
    pub definition: &'a Definition,
}

impl<W: World> Visit<'_, W> {
    /// Gets the files of a version that are not here, one at a time, and tells each one that arrives.
    ///
    /// It never asks twice for a file. The files that arrived stay if it stops.
    ///
    /// # Errors
    ///
    /// Fails during the pause after a refusal. Stops at the first answer that is not the expected file, and keeps
    /// that answer.
    pub fn get(&mut self, list: &List, version: &str, mut tell: impl FnMut(&str)) -> Result<()> {
        let version = list.version(version)?;
        let program = self
            .definition
            .client
            .as_deref()
            .ok_or_else(|| Error::form("the source")("it does not name the program"))?;
        let refusals = self.records.refusals(SOURCE)?;
        if let Some(until) = self
            .definition
            .pipeline
            .paused_until(&refusals, self.world.now())
        {
            return Err(Error::Paused {
                name: SOURCE.to_owned(),
                until,
            });
        }
        let client = Client::new(&list.site, program, Some(CERTIFICATE))?;
        let missing: Vec<&Needed> = version.missing(self.folders).collect();
        for file in missing {
            let since = self.wait()?;
            if is_full(self.folders, self.settings) {
                return Err(Error::NotFound("enough free space".to_owned()));
            }
            let address = format!("{}{}/{}", list.site, version.id, file.path);
            self.records
                .note_pace(SOURCE, self.world.now(), since + 1)?;
            let reaction = client.ask(&address, None);
            // The next wait counts from the answer.
            self.records
                .note_pace(SOURCE, self.world.now(), since + 1)?;
            if let Some(detail) = self.problem(file, &reaction)? {
                self.keep(&address, &reaction)?;
                return Err(Error::form("an answer of the site")(format!(
                    "{address}: {detail}. Nothing else was asked"
                )));
            }
            write_new(
                &version.place(self.folders, file),
                &reaction.content,
                || Ok::<(), Error>(()),
            )?;
            tell(&file.path);
        }
        Ok(())
    }

    fn problem(&mut self, file: &Needed, reaction: &Reaction) -> Result<Option<String>> {
        if let Some(problem) = &reaction.problem {
            if problem.reason == StopReason::Refused {
                self.records
                    .add_refusal(SOURCE, self.world.now(), &problem.detail)?;
            }
            return Ok(Some(problem.detail.clone()));
        }
        let checksum = sha256(&reaction.content);
        Ok((checksum != file.sha256).then(|| format!("the file has the checksum {checksum}")))
    }

    /// Saves an answer that is not the file, so that a person can see it without another request.
    fn keep(&self, address: &str, reaction: &Reaction) -> Result<()> {
        let Some(status) = reaction.status else {
            return Ok(());
        };
        let folder = self
            .folders
            .unexpected()
            .join(SOURCE)
            .join(format!("taxonomy-{}", self.world.now().as_millisecond()));
        let head = format!("{address}\n{status}\n{}", reaction.headers);
        write_new(&folder.join("answer"), &reaction.content, || {
            Ok::<(), Error>(())
        })?;
        write_new(&folder.join("headers.txt"), head.as_bytes(), || Ok(()))
    }

    /// Waits until the next request can go out. Returns the requests since the last rest.
    fn wait(&mut self) -> Result<u32> {
        let pipeline = &self.definition.pipeline;
        let pace = self.records.pace(SOURCE)?;
        let mut since = since_rest(pipeline, pace, self.world.now());
        if let Some(rest) = pipeline.rest.filter(|_| pipeline.rests_before(since, 1)) {
            let millis = self.world.random(rest.wait)?;
            self.world.sleep(Duration::from_millis(u64::from(millis)));
            since = 0;
        }
        let wait = Seconds::millis(self.world.random(pipeline.allowed(pipeline.wait))?);
        let left = left_to_wait(pace, wait, 1, self.world.now());
        self.world.sleep(Duration::from_millis(left));
        Ok(since)
    }
}

/// Gets the missing files of a version from the site of CNBV.
///
/// # Errors
///
/// Fails if another process uses the source, or at the first answer that is not the expected file.
pub fn get(
    folders: &Folders,
    settings: &Settings,
    definition: &Definition,
    world: &mut impl World,
    version: &str,
    tell: impl FnMut(&str),
) -> Result<()> {
    let lock =
        crate::recovery::lock(folders, SOURCE)?.ok_or_else(|| Error::Busy(SOURCE.to_owned()))?;
    let mut records = Records::open(&folders.records())?;
    crate::recovery::recover_source(folders, &mut records, SOURCE, &lock, Timestamp::now())?;
    Visit {
        world,
        folders,
        settings,
        records: &mut records,
        definition,
    }
    .get(&List::tracked()?, version, tell)
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use scriptorium_protocol::Wait;

    use super::*;
    use crate::definitions::sources;
    use crate::fake::{Site, answer};

    /// A clock that only moves when somebody waits.
    struct Clock {
        now: Timestamp,
        waits: Vec<u64>,
    }

    impl World for Clock {
        fn now(&self) -> Timestamp {
            self.now
        }

        fn sleep(&mut self, time: Duration) {
            self.waits.push(u64::try_from(time.as_millis()).unwrap());
            self.now = self.now.checked_add(time).unwrap();
        }

        fn random(&mut self, wait: Wait) -> Result<u32> {
            Ok(wait.from.as_millis())
        }
    }

    fn list(site: &str, files: &[(&str, &str)]) -> List {
        List {
            site: format!("{site}/taxonomy/"),
            language: "es".to_owned(),
            statements: HashMap::new(),
            other_documents: HashMap::new(),
            standard: "ifrs".to_owned(),
            cover: Cover {
                period_end: "End".to_owned(),
                form: "Form".to_owned(),
            },
            versions: vec![Version {
                id: "v1".to_owned(),
                files: files
                    .iter()
                    .map(|(path, content)| Needed {
                        path: (*path).to_owned(),
                        sha256: sha256(content.as_bytes()),
                    })
                    .collect(),
            }],
        }
    }

    fn visit(folders: &Folders, list: &List) -> (Result<()>, Vec<u64>, Records) {
        let definition = sources(false)
            .unwrap()
            .into_iter()
            .find(|source| source.id == SOURCE)
            .unwrap();
        let mut records = Records::open(&folders.records()).unwrap();
        let mut clock = Clock {
            now: Timestamp::now(),
            waits: Vec::new(),
        };
        let result = Visit {
            world: &mut clock,
            folders,
            settings: &Settings::default(),
            records: &mut records,
            definition: &definition,
        }
        .get(list, "v1", |_| {});
        (result, clock.waits, records)
    }

    #[test]
    fn the_tracked_list_is_safe() {
        let list = List::tracked().unwrap();
        assert!(list.site.starts_with("https://") && list.site.ends_with('/'));
        for version in &list.versions {
            assert_eq!(version.files.len(), 23);
            for file in &version.files {
                assert!(
                    file.path
                        .split('/')
                        .all(|part| !part.is_empty() && !part.starts_with('.'))
                );
                assert_eq!(file.sha256.len(), 64);
            }
        }
    }

    #[test]
    fn it_asks_once_for_each_file_with_the_waits_of_the_source() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let site = Site::new(|heard| answer(200, "", heard.path.as_bytes()));
        let list = list(
            &site.origin,
            &[
                ("a/1.xml", "/taxonomy/v1/a/1.xml"),
                ("2.xsd", "/taxonomy/v1/2.xsd"),
            ],
        );
        let (result, waits, records) = visit(&folders, &list);
        result.unwrap();
        assert_eq!(waits.len(), 2);
        assert!(waits[1] >= 30_000, "{waits:?}");
        assert_eq!(records.pace(SOURCE).unwrap().unwrap().since_rest, 2);
        assert_eq!(list.count_missing(&folders, "v1").unwrap(), 0);
        let (again, waits, _) = visit(&folders, &list);
        again.unwrap();
        assert!(waits.is_empty());
        assert_eq!(site.heard().len(), 2);
    }

    #[test]
    fn it_stops_at_the_first_wrong_answer_and_keeps_it() {
        for (status, body, refusals) in [(200, "a page", 0), (403, "no", 1)] {
            let home = tempfile::tempdir().unwrap();
            let folders = Folders::new(home.path(), home.path(), false);
            let count = AtomicU32::new(0);
            let site = Site::new(move |_| match count.fetch_add(1, Ordering::SeqCst) {
                0 => answer(200, "", b"one"),
                _ => answer(status, "", body.as_bytes()),
            });
            let list = list(&site.origin, &[("1", "one"), ("2", "two"), ("3", "three")]);
            let (result, _, records) = visit(&folders, &list);
            assert!(result.is_err());
            assert_eq!(site.heard().len(), 2);
            assert_eq!(list.count_missing(&folders, "v1").unwrap(), 2);
            assert_eq!(records.refusals(SOURCE).unwrap().len(), refusals);
            if refusals > 0 {
                let (again, _, _) = visit(&folders, &list);
                assert!(matches!(again, Err(Error::Paused { .. })));
                assert_eq!(site.heard().len(), 2, "nothing goes out in the pause");
            }
            let kept = fs::read_dir(folders.unexpected().join(SOURCE))
                .unwrap()
                .next()
                .unwrap()
                .unwrap();
            assert_eq!(
                fs::read_to_string(kept.path().join("answer")).unwrap(),
                body
            );
        }
    }

    #[test]
    fn a_taxonomy_is_read_only_if_it_is_complete_and_did_not_change() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), home.path(), false);
        let title = crate::taxonomy::tests::title("r", "One");
        let list = list("https://example.invalid", &[("1", &title)]);
        assert!(list.read(&folders, "x/v1/a.xsd").unwrap().is_none());
        let place = folders.taxonomies().join(SOURCE).join("v1").join("1");
        write_new(&place, title.as_bytes(), || Ok::<(), Error>(())).unwrap();
        assert!(list.read(&folders, "x/v1/a.xsd").unwrap().is_some());
        fs::write(&place, "other").unwrap();
        assert!(list.read(&folders, "x/v1/a.xsd").is_err());
    }
}
