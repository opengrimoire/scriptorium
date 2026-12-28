//! Reads the data of Finance Grimoire, which has the United States. Nothing here writes to its folder.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use scriptorium_protocol::{Company, Dataset, Quarter, Report, ReportState};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::catalog::expected;
use crate::definitions::DatasetFile;
use crate::edgar::Filer;
use crate::files::measure;
use crate::{Error, Result};

/// Name of the program, for the records of its files.
const SCRIPT: &str = "Finance Grimoire";
/// List of the documents in the folder of a report. It is not a file of the source.
const MANIFEST: &str = "manifest.json";

/// The data folder of Finance Grimoire.
#[derive(Clone, Debug)]
pub struct Grimoire {
    folder: PathBuf,
}

/// Where an original is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    /// Name for a copy.
    pub name: String,
    /// The file.
    pub path: PathBuf,
    /// SHA-256 from the records.
    pub checksum: String,
}

#[derive(Deserialize)]
struct Filing {
    cik: u64,
    accession: String,
    form: String,
    filed: Date,
    period: Date,
    /// Name of the main document.
    primary: String,
    documents: Vec<Document>,
}

impl Filing {
    fn main(&self) -> Option<&Document> {
        self.documents
            .iter()
            .find(|document| document.name == self.primary)
    }
}

#[derive(Deserialize)]
struct Document {
    name: String,
    url: String,
    sha256: String,
}

#[derive(Deserialize)]
struct CompanyList {
    company: Vec<ListedCompany>,
}

#[derive(Deserialize)]
struct ListedCompany {
    id: String,
    name: String,
    ciks: Vec<Filer>,
    shares: Vec<Share>,
}

#[derive(Deserialize)]
struct Share {
    ticker: Option<String>,
}

#[derive(Deserialize)]
struct Published {
    companies: BTreeMap<String, Vec<Batch>>,
}

#[derive(Deserialize)]
struct Batch {
    filings: Vec<Packed>,
}

#[derive(Deserialize)]
struct Packed {
    accession: String,
}

impl Grimoire {
    /// Uses a data folder.
    #[must_use]
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// Returns the companies and all their reports.
    ///
    /// # Errors
    ///
    /// Fails if a file is missing or has an unknown form.
    pub fn companies(&self) -> Result<Vec<Company>> {
        let published: Published = read_json(&self.folder.join("published/list/catalog.json"))?;
        let packed: BTreeSet<&str> = published
            .companies
            .values()
            .flatten()
            .flat_map(|batch| &batch.filings)
            .map(|filing| filing.accession.as_str())
            .collect();
        self.list()?
            .into_iter()
            .map(|company| {
                let mut reports = Vec::new();
                for filing in self.filings(&company.id)? {
                    reports.push(self.report(filing, &packed)?);
                }
                reports.sort_by(|a, b| (a.quarter, a.sent, &a.id).cmp(&(b.quarter, b.sent, &b.id)));
                Ok(Company {
                    next: expected(&reports),
                    ticker: company
                        .shares
                        .into_iter()
                        .find_map(|share| share.ticker)
                        .unwrap_or_default(),
                    id: company.id,
                    name: company.name,
                    reports,
                })
            })
            .collect()
    }

    /// Returns the companies with their numbers at the SEC.
    ///
    /// # Errors
    ///
    /// Fails if the list is missing or has an unknown form.
    pub fn filers(&self) -> Result<Vec<(String, Vec<Filer>)>> {
        Ok(self
            .list()?
            .into_iter()
            .map(|company| (company.id, company.ciks))
            .collect())
    }

    /// The folder with what came from the SEC, by the number of the company there.
    #[must_use]
    pub fn from_sec(&self) -> PathBuf {
        self.folder.join("sec")
    }

    fn list(&self) -> Result<Vec<ListedCompany>> {
        let path = self.folder.join("published/list/companies.toml");
        let text = fs::read_to_string(&path).map_err(Error::at(&path))?;
        let list: CompanyList =
            toml::from_str(&text).map_err(Error::form(path.display().to_string()))?;
        Ok(list.company)
    }

    fn filings(&self, company: &str) -> Result<Vec<Filing>> {
        read_json(
            &self
                .folder
                .join("companies")
                .join(company)
                .join("filings.json"),
        )
    }

    fn report(&self, filing: Filing, packed: &BTreeSet<&str>) -> Result<Report> {
        let quarter = Quarter::of_period_end(filing.period)
            .ok_or_else(|| Error::form("a period")(filing.period))?;
        let state = if packed.contains(filing.accession.as_str()) {
            ReportState::Checked
        } else if self.rows(&filing.accession).is_ok() {
            ReportState::Read
        } else {
            ReportState::Saved
        };
        let main = filing.main();
        Ok(Report {
            quarter,
            state,
            form: Some(filing.form.clone()),
            title: None,
            period_end: Some(filing.period),
            sent: filing.filed,
            address: main.map(|document| document.url.clone()),
            size: Some(self.size(&filing)?),
            checksum: main.map(|document| document.sha256.clone()),
            script: Some(SCRIPT.to_owned()),
            check: None,
            id: filing.accession,
        })
    }

    fn originals(&self, filing: &Filing) -> PathBuf {
        self.from_sec()
            .join(filing.cik.to_string())
            .join(&filing.accession)
    }

    fn size(&self, filing: &Filing) -> Result<u64> {
        let folder = self.originals(filing);
        let (_, all) = measure(&folder)?;
        let own = fs::metadata(folder.join(MANIFEST)).map_or(0, |file| file.len());
        Ok(all.saturating_sub(own))
    }

    /// Returns the files with the extracted facts and lines of a report, from the newest extraction.
    ///
    /// # Errors
    ///
    /// Fails if the report has no extracted rows.
    pub fn rows(&self, accession: &str) -> Result<(PathBuf, PathBuf)> {
        let folder = self.folder.join("reports");
        let versions = match fs::read_dir(&folder) {
            Ok(versions) => versions,
            Err(error) => return Err(Error::at(folder)(error)),
        };
        versions
            .filter_map(|version| version.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .map(|version| (version, folder.join(version.to_string()).join(accession)))
            .filter(|(_, path)| path.is_dir())
            .max()
            .map(|(_, path)| (path.join("facts.parquet"), path.join("lines.parquet")))
            .ok_or_else(|| Error::NotFound(format!("the extracted rows of {accession}")))
    }

    /// Finds a report of a company. The question can have any text, so it only selects from the known reports.
    ///
    /// # Errors
    ///
    /// Fails if the company does not have the report.
    pub fn stored(&self, company: &str, accession: &str) -> Result<Stored> {
        let missing = || Error::NotFound(format!("the report {accession}"));
        if !self.list()?.iter().any(|known| known.id == company) {
            return Err(missing());
        }
        let filing = self
            .filings(company)?
            .into_iter()
            .find(|filing| filing.accession == accession)
            .ok_or_else(missing)?;
        let folder = self.originals(&filing);
        let document = filing.main().ok_or_else(missing)?;
        if Path::new(&document.name).file_name() != Some(document.name.as_ref()) {
            return Err(Error::form("a document")("its name is a path"));
        }
        Ok(Stored {
            path: folder.join(&document.name),
            name: document.name.clone(),
            checksum: document.sha256.clone(),
        })
    }

    /// Measures data that is not a report.
    ///
    /// # Errors
    ///
    /// Fails if its folder cannot be read.
    pub fn dataset(&self, region: &str, dataset: &DatasetFile) -> Result<Dataset> {
        let folder = self.folder.join(&dataset.folder);
        let (files, size) = match &dataset.file {
            None => measure(&folder)?,
            Some(name) => fs::read_dir(&folder)
                .map_err(Error::at(&folder))?
                .filter_map(|below| fs::metadata(below.ok()?.path().join(name)).ok())
                .fold((0, 0), |(files, size), file| (files + 1, size + file.len())),
        };
        Ok(Dataset {
            name: dataset.name.clone(),
            region: region.to_owned(),
            files,
            size,
        })
    }

    /// The folder.
    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text = fs::read(path).map_err(Error::at(path))?;
    serde_json::from_slice(&text).map_err(Error::form(path.display().to_string()))
}
