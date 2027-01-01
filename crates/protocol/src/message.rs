//! Messages between the app and the collector: one JSON object in each line.

use std::io::{self, BufRead, Read};

use serde::{Deserialize, Serialize};

use crate::{Catalog, Command, Entry, Order, Plan, Run, RunId, Sections, SourceId, Table, Text};

/// Version of the messages. Both programs must have the same one.
pub const VERSION: u32 = 10;

/// Word at the start of the greeting. The app skips lines before it, because the shell of a server can print its own.
pub const GREETING: &str = "scriptorium-collector";

/// Longest line that a program accepts, in bytes.
pub const LONGEST_LINE: usize = 32 * 1024 * 1024;

/// Seconds between two signs of life of the app. A collector that hears nothing for some of them ends.
pub const HEARTBEAT_SECONDS: u64 = 15;

/// First line of the collector.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Greeting {
    /// Always [`GREETING`].
    pub program: String,
    /// Version of the messages.
    pub protocol: u32,
    /// Version of the collector.
    pub version: String,
    /// Tells whether it uses invented data.
    pub practice: bool,
}

/// A question of the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Question {
    /// Number that the answer repeats.
    pub id: u64,
    /// What the app asks.
    pub ask: Ask,
}

/// What the app asks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
    /// Sign of life.
    Ping,
    /// All companies and sources.
    Catalog,
    /// Sections of a report.
    Sections {
        /// The report.
        report: ReportKey,
    },
    /// Numbers of one section.
    Table {
        /// The report.
        report: ReportKey,
        /// Name of the section.
        role: String,
    },
    /// The whole text of a value that is too long for a table.
    Text {
        /// The report.
        report: ReportKey,
        /// The number in [`crate::Value::whole`].
        fact: usize,
    },
    /// A part of the original document, unchanged.
    Original {
        /// The report.
        report: ReportKey,
        /// First byte of the part.
        offset: u64,
    },
    /// The plan of some work. It sends nothing to the source.
    Plan {
        /// The work.
        order: Order,
    },
    /// Start a confirmed plan.
    Start {
        /// The plan that the person confirmed.
        plan: Box<Plan>,
    },
    /// Tell something to a run.
    Tell {
        /// The run.
        run: RunId,
        /// What to tell.
        command: Command,
    },
    /// All runs, with the newest first.
    Runs,
    /// The log of a run, after an entry.
    Log {
        /// The run.
        run: RunId,
        /// Number of the last entry that the app has, or 0.
        after: u32,
    },
}

/// Which report a question is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ReportKey {
    /// The source.
    pub source: SourceId,
    /// The company, by its short name.
    pub company: String,
    /// Identifier of the report at the source.
    pub report: String,
}

/// A line of the collector after the greeting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "line", rename_all = "snake_case")]
pub enum Line {
    /// The answer to a question.
    Answer {
        /// Number of the question.
        id: u64,
        /// The answer.
        reply: Box<Reply>,
    },
    /// The runs or the data changed. The app asks again for what it shows.
    Changed,
}

/// An answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", content = "with", rename_all = "snake_case")]
pub enum Reply {
    /// Answer to a sign of life, or to a command that worked.
    Done,
    /// All companies and sources.
    Catalog(Catalog),
    /// Sections of a report.
    Sections(Sections),
    /// Numbers of one section.
    Table(Table),
    /// A whole text.
    Text(Text),
    /// A part of a document.
    Original(Chunk),
    /// A plan.
    Plan(Plan),
    /// Number of the run that started.
    Started(RunId),
    /// All runs.
    Runs(Vec<Run>),
    /// A part of a log.
    Log(Vec<Entry>),
    /// It did not work.
    Failed(Failure),
}

/// A part of a document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    /// Name of the file.
    pub name: String,
    /// First byte of the part.
    pub offset: u64,
    /// Size of the whole file.
    pub size: u64,
    /// SHA-256 of the whole file.
    pub checksum: String,
    /// The bytes, in Base64.
    pub data: String,
}

/// Why a question has no answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// Kind of problem, which the app explains in the language of the person.
    pub kind: FailureKind,
    /// Technical detail.
    pub detail: String,
}

/// Kinds of problem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// The question is about something that does not exist.
    NotFound,
    /// A stored file is damaged or has an unknown form.
    Damaged,
    /// The run cannot start now.
    Blocked,
    /// The plan changed after the person saw it.
    PlanChanged,
    /// The collector does not understand the question.
    Unknown,
    /// Another problem.
    Internal,
}

/// Reads one line, or none at the end. A longer line than [`LONGEST_LINE`] is an error, so the other side cannot fill
/// the memory.
///
/// # Errors
///
/// Fails if the line cannot be read, is too long, or is not text.
pub fn read_line(input: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    let limit = LONGEST_LINE as u64 + 1;
    input.by_ref().take(limit).read_until(b'\n', &mut line)?;
    match line.pop() {
        None => Ok(None),
        Some(b'\n') => String::from_utf8(line)
            .map(Some)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Some(_) if line.len() >= LONGEST_LINE => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a line is too long",
        )),
        // The other side ended in the middle of a line.
        Some(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_fits_in_one_line_and_comes_back_equal() {
        let question = Question {
            id: 7,
            ask: Ask::Table {
                report: ReportKey {
                    source: "sec".to_owned(),
                    company: "aapl".to_owned(),
                    report: "1".to_owned(),
                },
                role: "a\nb".to_owned(),
            },
        };
        let text = serde_json::to_string(&question).expect("JSON");
        assert!(!text.contains('\n'));
        assert_eq!(
            serde_json::from_str::<Question>(&text).expect("a question"),
            question
        );
        let line = Line::Answer {
            id: 7,
            reply: Box::new(Reply::Runs(Vec::new())),
        };
        let text = serde_json::to_string(&line).expect("JSON");
        assert_eq!(serde_json::from_str::<Line>(&text).expect("a line"), line);
    }
}
