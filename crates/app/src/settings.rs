//! What the app remembers: how it looks, where the data is, and which runs the person knows about.

use std::collections::BTreeMap;
use std::env;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use scriptorium_protocol::RunId;
use serde::{Deserialize, Serialize};

use crate::language::Language;
use crate::theme::{Appearance, Percent, TEXT_SIZES, Typeface, ZOOMS};

/// Variable that replaces the folder of the configuration. The collector uses the same one.
const CONFIG_VARIABLE: &str = "SCRIPTORIUM_CONFIG";

/// Path of the collector on another computer, from the home folder of the person.
const REMOTE_COLLECTOR: &str = ".local/bin/scriptorium-collector";

/// Everything that the app remembers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    /// None is the language of the system.
    pub language: Option<Language>,
    pub zoom: Percent,
    pub text_size: Percent,
    pub font: Typeface,
    pub place: Place,
    /// Computers that have a collector, with its path there.
    pub hosts: BTreeMap<String, String>,
    /// By [`Place::key`].
    pub seen: BTreeMap<String, Seen>,
}

/// Where the data is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// Name of another computer for SSH. None is this one.
    pub host: Option<String>,
    /// The invented source, with its own data.
    pub practice: bool,
}

impl Place {
    /// A name for this place in the settings.
    pub fn key(&self) -> String {
        format!(
            "{}{}",
            self.host.as_deref().unwrap_or("here"),
            if self.practice { "/practice" } else { "" }
        )
    }
}

/// The runs that the person already knows about.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// The newest one.
    pub last: RunId,
    /// Those that had not ended.
    pub open: Vec<RunId>,
}

impl Settings {
    /// Adds a computer, with the usual path of its collector.
    pub fn add_host(&mut self, host: &str) {
        self.hosts
            .entry(host.to_owned())
            .or_insert_with(|| REMOTE_COLLECTOR.to_owned());
    }
}

/// The file with the settings.
#[derive(Clone, Debug)]
pub struct SettingsFile(PathBuf);

impl SettingsFile {
    /// Finds the file of the person.
    pub fn of_person() -> Option<Self> {
        env::var_os(CONFIG_VARIABLE)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| dirs::config_dir().map(|folder| folder.join("scriptorium")))
            .map(|folder| Self(folder.join("app.toml")))
    }

    /// Uses a given file.
    #[cfg(test)]
    pub fn at(path: PathBuf) -> Self {
        Self(path)
    }

    /// Reads the settings. A file that cannot be read stays next to the new one, with another name.
    pub fn load(&self) -> Settings {
        let text = match std::fs::read_to_string(&self.0) {
            Ok(text) => text,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    eprintln!("The settings cannot be read: {error}");
                }
                return Settings::default();
            }
        };
        let mut settings: Settings = toml::from_str(&text).unwrap_or_else(|error| {
            eprintln!("The settings are damaged: {error}");
            if let Err(error) = std::fs::rename(&self.0, self.0.with_extension("damaged.toml")) {
                eprintln!("The damaged settings cannot be moved: {error}");
            }
            Settings::default()
        });
        settings.zoom = settings.zoom.nearest(ZOOMS);
        settings.text_size = settings.text_size.nearest(TEXT_SIZES);
        settings
    }

    /// Writes the settings. The old file stays until the new one is complete.
    pub fn save(&self, settings: &Settings) -> io::Result<()> {
        let text = toml::to_string(settings).map_err(io::Error::other)?;
        let folder = self.0.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder)?;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(text.as_bytes())?;
        file.persist(&self.0).map_err(|error| error.error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_come_back_equal() {
        let folder = tempfile::tempdir().unwrap();
        let file = SettingsFile::at(folder.path().join("a/app.toml"));
        assert_eq!(file.load(), Settings::default());
        let mut settings = Settings {
            appearance: Appearance::Dark,
            language: Some(Language::Es),
            zoom: Percent(125),
            text_size: Percent(110),
            font: Typeface::Serif,
            place: Place {
                host: Some("mini".to_owned()),
                practice: true,
            },
            ..Settings::default()
        };
        settings.add_host("mini");
        settings.seen.insert(
            settings.place.key(),
            Seen {
                last: 4,
                open: vec![4],
            },
        );
        file.save(&settings).unwrap();
        assert_eq!(file.load(), settings);
    }

    #[test]
    fn a_file_of_another_version_keeps_its_computers() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("app.toml");
        let hosts = "[hosts]\nmini = \"collector\"\n";
        std::fs::write(&path, format!("appearance = \"dark\"\n{hosts}")).unwrap();
        let old = SettingsFile::at(path.clone()).load();
        assert_eq!(old.zoom, Percent(100));
        assert_eq!(old.text_size, Percent(100));
        assert_eq!(old.font, Typeface::Own);
        assert!(old.hosts.contains_key("mini"));
        let odd = format!("zoom = 0\ntext_size = 900\nfont = \"other\"\n{hosts}");
        std::fs::write(&path, odd).unwrap();
        let odd = SettingsFile::at(path).load();
        assert_eq!(odd.zoom, Percent(25));
        assert_eq!(odd.text_size, Percent(130));
        assert_eq!(odd.font, Typeface::Own);
        assert!(odd.hosts.contains_key("mini"));
    }

    #[test]
    fn a_damaged_file_is_kept_and_does_not_stop_the_app() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("app.toml");
        std::fs::write(&path, "place = 3").unwrap();
        assert_eq!(SettingsFile::at(path.clone()).load(), Settings::default());
        assert!(folder.path().join("app.damaged.toml").exists());
        assert!(!path.exists());
    }
}
