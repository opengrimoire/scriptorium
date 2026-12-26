//! The settings of the collector on this computer.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::{Error, Result};

/// Settings that a person writes in `collector.toml`. All of them can be absent.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Data folder of Finance Grimoire, which has the United States. It is only read.
    pub finance_grimoire: Option<PathBuf>,
    /// Free space that a run never uses, in megabytes.
    pub keep_free_megabytes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            finance_grimoire: None,
            keep_free_megabytes: 2048,
        }
    }
}

impl Settings {
    /// Reads the settings, or returns the usual ones if there is no file.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read or has an unknown setting.
    pub fn read(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(Error::form(path.display().to_string())),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(Error::at(path)(error)),
        }
    }

    /// Free space that a run never uses, in bytes.
    #[must_use]
    pub fn keep_free(&self) -> u64 {
        self.keep_free_megabytes.saturating_mul(1024 * 1024)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_gives_the_usual_settings_and_a_wrong_name_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("collector.toml");
        assert_eq!(Settings::read(&path).unwrap(), Settings::default());
        fs::write(&path, "finance_grimoire = \"/data\"").unwrap();
        let settings = Settings::read(&path).unwrap();
        assert_eq!(settings.finance_grimoire, Some(PathBuf::from("/data")));
        fs::write(&path, "finance_grimoir = \"/data\"").unwrap();
        assert!(Settings::read(&path).is_err());
    }
}
