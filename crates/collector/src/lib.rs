//! The collector: scripts, limits, original files and their records.
//!
//! It has two kinds of process. `serve` answers one app. `work` follows one confirmed plan. They only meet in the
//! records, so a run lives longer than the connection that started it.

pub mod catalog;
pub mod check;
pub mod cnbv;
pub mod config;
pub mod definitions;
pub mod edgar;
pub mod engine;
pub mod extract;
#[cfg(test)]
mod fake;
pub mod files;
pub mod folders;
pub mod grimoire;
pub mod html;
pub mod http;
pub mod import;
pub mod numbers;
pub mod order;
pub mod plan;
pub mod practice;
pub mod records;
pub mod recovery;
pub mod report;
mod rows;
pub mod sec;
pub mod serve;
pub mod taxonomy;
pub mod text;
pub mod visit;
pub mod work;
pub mod xbrl;

use std::path::PathBuf;

use thiserror::Error;

/// Why the collector could not do something.
#[derive(Debug, Error)]
pub enum Error {
    /// A file or folder cannot be used.
    #[error("{path}: {source}")]
    File {
        /// The file or folder.
        path: PathBuf,
        /// The reason of the system.
        source: std::io::Error,
    },
    /// The records cannot be used.
    #[error("the records: {0}")]
    Records(#[from] rusqlite::Error),
    /// A file or a message does not have the expected form.
    #[error("{what}: {detail}")]
    Form {
        /// The file or the message.
        what: String,
        /// What is wrong.
        detail: String,
    },
    /// The question is about something that does not exist.
    #[error("{0} does not exist")]
    NotFound(String),
    /// Another run uses the source.
    #[error("another run uses the source {0}")]
    Busy(String),
    /// The source refused a request a short time ago.
    #[error("the source {name} refused a request, so nothing is asked before {until}")]
    Paused {
        /// The source.
        name: String,
        /// When the pause ends.
        until: jiff::Timestamp,
    },
}

impl Error {
    /// Returns a function that adds the path to an error of the system.
    pub fn at(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::File { path, source }
    }

    /// Returns a function that says what has a wrong form.
    pub fn form<E: std::fmt::Display>(what: impl Into<String>) -> impl FnOnce(E) -> Self {
        let what = what.into();
        move |detail| Self::Form {
            what,
            detail: detail.to_string(),
        }
    }
}

/// Result of the collector.
pub type Result<T> = std::result::Result<T, Error>;
