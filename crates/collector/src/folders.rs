//! Where the collector keeps its files.

use std::env;
use std::path::{Path, PathBuf};

use crate::{Error, Result};

/// Variable that replaces the data folder.
pub const DATA_VARIABLE: &str = "SCRIPTORIUM_DATA";
/// Variable that replaces the folder of the configuration.
pub const CONFIG_VARIABLE: &str = "SCRIPTORIUM_CONFIG";

/// Name of our folder in the folders of the person.
const NAME: &str = "scriptorium";

/// The data of one mode. Practice has its own, so it can never change the real one.
#[derive(Clone, Debug)]
pub struct Folders {
    data: PathBuf,
    config: PathBuf,
    practice: bool,
}

impl Folders {
    /// Finds the folders of the person.
    ///
    /// # Errors
    ///
    /// Fails if the system does not say where they are.
    pub fn of_person(practice: bool) -> Result<Self> {
        let find = |variable: &str, standard: Option<PathBuf>| {
            env::var_os(variable)
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
                .or_else(|| standard.map(|folder| folder.join(NAME)))
                .ok_or_else(|| Error::NotFound(format!("the folder for {variable}")))
        };
        Ok(Self::new(
            &find(DATA_VARIABLE, dirs::data_dir())?,
            &find(CONFIG_VARIABLE, dirs::config_dir())?,
            practice,
        ))
    }

    /// Uses two given folders.
    #[must_use]
    pub fn new(data: &Path, config: &Path, practice: bool) -> Self {
        Self {
            data: if practice {
                data.join("practice")
            } else {
                data.to_owned()
            },
            config: config.to_owned(),
            practice,
        }
    }

    /// Tells whether this is the data of the practice.
    #[must_use]
    pub fn is_practice(&self) -> bool {
        self.practice
    }

    /// The folder of all the data.
    #[must_use]
    pub fn data(&self) -> &Path {
        &self.data
    }

    /// The database.
    #[must_use]
    pub fn records(&self) -> PathBuf {
        self.data.join("records.db")
    }

    /// The originals of all sources.
    #[must_use]
    pub fn originals(&self) -> PathBuf {
        self.data.join("originals")
    }

    /// Answers that no script understood. They help to find what changed without another request.
    #[must_use]
    pub fn unexpected(&self) -> PathBuf {
        self.data.join("unexpected")
    }

    /// The numbers of the saved reports, in files that other programs read. They can always be made again.
    #[must_use]
    pub fn extracted(&self) -> PathBuf {
        self.data.join("extracted")
    }

    /// Files of taxonomies, which give the numbers of a report their names.
    #[must_use]
    pub fn taxonomies(&self) -> PathBuf {
        self.data.join("taxonomies")
    }

    /// The lock of a source. The process that holds it is the only one that can ask the source.
    #[must_use]
    pub fn lock(&self, source: &str) -> PathBuf {
        self.data.join("locks").join(format!("{source}.lock"))
    }

    /// Errors of the runs that have no place in the records.
    #[must_use]
    pub fn worker_errors(&self) -> PathBuf {
        self.data.join("worker-errors.log")
    }

    /// The settings of the collector.
    #[must_use]
    pub fn settings(&self) -> PathBuf {
        self.config.join("collector.toml")
    }
}
