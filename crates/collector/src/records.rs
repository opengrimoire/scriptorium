//! The records of the collector: what a source listed, what is saved, and what each run did.
//!
//! A write returns only when it is on the disk, so a power cut cannot hide a request that went out.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use scriptorium_protocol::{
    Check, Command, Entry, Event, Find, Finding, Plan, Quarter, Run, RunId, RunState, StopReason,
    Target,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::plan::Job;
use crate::{Error, Result};

/// Time that a process waits for another one that writes.
const BUSY: Duration = Duration::from_secs(10);

/// The changes of the form of the records, in order. An old file gets the ones that it does not have.
const FORMS: [&str; 5] = ["
CREATE TABLE listings (
    source TEXT NOT NULL,
    report TEXT NOT NULL,
    company TEXT NOT NULL,
    quarter TEXT NOT NULL,
    received TEXT NOT NULL,
    title TEXT NOT NULL,
    address TEXT,
    -- The first report of a quarter has 1. A corrected version comes later.
    rank INTEGER NOT NULL,
    PRIMARY KEY (source, report)
) STRICT;
CREATE TABLE originals (
    source TEXT NOT NULL,
    report TEXT NOT NULL,
    company TEXT NOT NULL,
    quarter TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    bytes INTEGER NOT NULL,
    checksum TEXT NOT NULL,
    address TEXT NOT NULL,
    saved TEXT NOT NULL,
    script TEXT NOT NULL,
    run INTEGER NOT NULL REFERENCES runs (id),
    PRIMARY KEY (source, report)
) STRICT;
CREATE TABLE runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source TEXT NOT NULL,
    plan TEXT NOT NULL,
    started TEXT NOT NULL,
    ended TEXT,
    state TEXT NOT NULL,
    requests INTEGER NOT NULL DEFAULT 0,
    saved INTEGER NOT NULL DEFAULT 0,
    bytes INTEGER NOT NULL DEFAULT 0,
    current TEXT
) STRICT;
CREATE TABLE entries (
    run INTEGER NOT NULL REFERENCES runs (id),
    number INTEGER NOT NULL,
    at TEXT NOT NULL,
    target TEXT,
    event TEXT NOT NULL,
    PRIMARY KEY (run, number)
) STRICT;
CREATE TABLE commands (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run INTEGER NOT NULL REFERENCES runs (id),
    command TEXT NOT NULL,
    sent TEXT NOT NULL,
    taken TEXT
) STRICT;
CREATE TABLE pace (
    source TEXT PRIMARY KEY,
    last_request TEXT NOT NULL,
    since_rest INTEGER NOT NULL
) STRICT;
CREATE TABLE refusals (
    source TEXT NOT NULL,
    at TEXT NOT NULL,
    detail TEXT NOT NULL,
    PRIMARY KEY (source, at)
) STRICT;
", "
-- The files of a report that has more than one. The report is an original when all of them are here.
CREATE TABLE files (
    source TEXT NOT NULL,
    report TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    bytes INTEGER NOT NULL,
    checksum TEXT NOT NULL,
    address TEXT NOT NULL,
    saved TEXT NOT NULL,
    run INTEGER NOT NULL REFERENCES runs (id)
) STRICT;
CREATE INDEX files_of_reports ON files (source, report);
-- Listed documents that are not reports, with what the source calls them.
CREATE TABLE others (
    source TEXT NOT NULL,
    report TEXT NOT NULL,
    kind TEXT NOT NULL,
    found TEXT NOT NULL,
    run INTEGER NOT NULL REFERENCES runs (id),
    PRIMARY KEY (source, report)
) STRICT;
", "
-- What the checks of an original gave. The program can always make it again from the files.
CREATE TABLE checks (
    source TEXT NOT NULL,
    report TEXT NOT NULL,
    at TEXT NOT NULL,
    -- It changes when the rules or the compared reports change, so an old result is not used.
    basis TEXT NOT NULL,
    result TEXT NOT NULL,
    findings TEXT NOT NULL,
    PRIMARY KEY (source, report)
) STRICT;
", "
-- A number that an earlier report states with another value has its own count. In the older forms it counted as a
-- failure, and the logs of that time have no failure of another kind. The results are made again from the files.
UPDATE entries
SET event = json_set(event, '$.check.changed', json_extract(event, '$.check.failed'), '$.check.failed', 0)
WHERE json_extract(event, '$.event') = 'checked' AND json_extract(event, '$.check.result') = 'done';
DELETE FROM checks;
", "
-- Searches for the reports of a company. A search of the same days replaces the earlier one.
CREATE TABLE searches (
    source TEXT NOT NULL,
    company TEXT NOT NULL,
    first TEXT NOT NULL,
    last TEXT NOT NULL,
    -- Reports in the answer.
    found INTEGER NOT NULL,
    -- 1 if the answer had as many reports as one answer can have, so the source can have more.
    cut INTEGER NOT NULL,
    searched TEXT NOT NULL,
    run INTEGER NOT NULL REFERENCES runs (id),
    PRIMARY KEY (source, company, first, last)
) STRICT;
"];

/// A report that a source listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    /// Identifier at the source.
    pub report: String,
    /// The company.
    pub company: String,
    /// Quarter on the map.
    pub quarter: Quarter,
    /// Day and time at the source, as ISO 8601 text.
    pub received: String,
    /// Title at the source.
    pub title: String,
    /// Address, if it is known.
    pub address: Option<String>,
    /// Order among the reports of the quarter, from 1.
    pub rank: u32,
}

/// A search for the reports of a company that a run did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Search {
    /// The company and the days.
    pub find: Find,
    /// Reports in the answer.
    pub found: u32,
    /// Whether the answer had as many reports as one answer can have, so the source can have more.
    pub cut: bool,
    /// When the source answered.
    pub searched: Timestamp,
    /// The run that searched.
    pub run: RunId,
}

/// An original that is on the disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Original {
    /// Identifier at the source.
    pub report: String,
    /// The company and its quarter.
    pub target: Target,
    /// Path below the folder of the originals, with `/`.
    pub path: String,
    /// Size of the file.
    pub bytes: u64,
    /// SHA-256 of the file.
    pub checksum: String,
    /// Address that gave the file.
    pub address: String,
    /// When it was saved.
    pub saved: Timestamp,
    /// Name and version of the script.
    pub script: String,
}

/// One of the files of a report that has more than one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// Path below the folder of the originals, with `/`.
    pub path: String,
    /// Size of the file.
    pub bytes: u64,
    /// SHA-256 of the file.
    pub checksum: String,
    /// Address that gave the file.
    pub address: String,
    /// When it was saved.
    pub saved: Timestamp,
}

impl File {
    /// Name of the file, without its folder.
    #[must_use]
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }
}

/// What the checks of an original gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// Identifier at the source.
    pub report: String,
    /// Text of the rules and the reports that gave the result.
    pub basis: String,
    /// The result.
    pub check: Check,
    /// The first numbers that do not agree.
    pub findings: Vec<Finding>,
}

/// When a source got its last request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pace {
    /// The last request, or its answer.
    pub last_request: Timestamp,
    /// Requests since the last rest.
    pub since_rest: u32,
}

/// The open records.
#[derive(Debug)]
pub struct Records {
    connection: Connection,
}

/// A value that the records keep as JSON.
struct Json<T>(T);

impl<T: DeserializeOwned> FromSql for Json<T> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(value.as_str()?)
            .map(Self)
            .map_err(|error| FromSqlError::Other(Box::new(error)))
    }
}

/// A value that the records keep as its usual text.
struct Text<T>(T);

impl<T> FromSql for Text<T>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()?
            .parse()
            .map(Self)
            .map_err(|error| FromSqlError::Other(Box::new(error)))
    }
}

fn json(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(Error::form("a record"))
}

impl Records {
    /// Opens the records, and makes them if they do not exist.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be used, or if a newer program made it.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(Error::at(folder))?;
        }
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(BUSY)?;
        connection.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        connection.pragma_update(None, "foreign_keys", true)?;
        renew(&mut connection)?;
        Ok(Self { connection })
    }

    fn change<T>(&mut self, work: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = work(&transaction)?;
        transaction.commit()?;
        Ok(result)
    }

    /// Returns a number that changes when another process writes.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn version(&self) -> Result<i64> {
        Ok(self
            .connection
            .pragma_query_value(None, "data_version", |row| row.get(0))?)
    }

    /// Adds what a source listed. A report that is already there gets the new words.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn add_listings(&mut self, source: &str, listings: &[Listing]) -> Result<()> {
        self.change(|transaction| {
            let mut statement = transaction.prepare(
                "INSERT INTO listings (source, report, company, quarter, received, title, address, rank)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (source, report) DO UPDATE SET
                 company = ?3, quarter = ?4, received = ?5, title = ?6,
                 address = coalesce(?7, address), rank = ?8",
            )?;
            for listing in listings {
                statement.execute(params![
                    source,
                    listing.report,
                    listing.company,
                    listing.quarter.to_string(),
                    listing.received,
                    listing.title,
                    listing.address,
                    listing.rank,
                ])?;
            }
            Ok(())
        })
    }

    /// Adds the reports that the records do not have yet, after the others of their quarter. Returns how many.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn add_new_listings(&mut self, source: &str, listings: &[Listing]) -> Result<usize> {
        self.change(|transaction| {
            let mut statement = transaction.prepare(
                "INSERT INTO listings (source, report, company, quarter, received, title, address, rank)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, 1 + coalesce(max(rank), 0) FROM listings
                 WHERE source = ?1 AND company = ?3 AND quarter = ?4
                 ON CONFLICT (source, report) DO NOTHING",
            )?;
            let mut added = 0;
            for listing in listings {
                added += statement.execute(params![
                    source,
                    listing.report,
                    listing.company,
                    listing.quarter.to_string(),
                    listing.received,
                    listing.title,
                    listing.address,
                ])?;
            }
            Ok(added)
        })
    }

    /// Returns the reports that a source listed. In each quarter, the first report goes first.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn listings(&self, source: &str) -> Result<Vec<Listing>> {
        let mut statement = self.connection.prepare(
            "SELECT report, company, quarter, received, title, address, rank FROM listings
             WHERE source = ?1 AND report NOT IN (SELECT report FROM others WHERE source = ?1)
             ORDER BY company, quarter, rank, received, report",
        )?;
        let rows = statement.query_map([source], |row| {
            Ok(Listing {
                report: row.get(0)?,
                company: row.get(1)?,
                quarter: row.get::<_, Text<Quarter>>(2)?.0,
                received: row.get(3)?,
                title: row.get(4)?,
                address: row.get(5)?,
                rank: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Returns when each report of a source became public. A report that is another document is here too.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn received(&self, source: &str) -> Result<HashMap<String, String>> {
        let mut statement = self
            .connection
            .prepare("SELECT report, received FROM listings WHERE source = ?1")?;
        let rows = statement.query_map([source], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Returns the originals of a source.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn originals(&self, source: &str) -> Result<Vec<Original>> {
        let mut statement = self.connection.prepare(
            "SELECT report, company, quarter, path, bytes, checksum, address, saved, script
             FROM originals WHERE source = ?1 ORDER BY report",
        )?;
        let rows = statement.query_map([source], |row| {
            Ok(Original {
                report: row.get(0)?,
                target: Target {
                    company: row.get(1)?,
                    quarter: row.get::<_, Text<Quarter>>(2)?.0,
                },
                path: row.get(3)?,
                bytes: row.get(4)?,
                checksum: row.get(5)?,
                address: row.get(6)?,
                saved: row.get::<_, Text<Timestamp>>(7)?.0,
                script: row.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Returns the files of a report that has more than one, in the order in which they came.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn files(&self, source: &str, report: &str) -> Result<Vec<File>> {
        let mut statement = self.connection.prepare(
            "SELECT path, bytes, checksum, address, saved FROM files
             WHERE source = ?1 AND report = ?2 ORDER BY rowid",
        )?;
        let rows = statement.query_map([source, report], |row| {
            Ok(File {
                path: row.get(0)?,
                bytes: row.get(1)?,
                checksum: row.get(2)?,
                address: row.get(3)?,
                saved: row.get::<_, Text<Timestamp>>(4)?.0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Returns what the checks of a source gave.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn checks(&self, source: &str) -> Result<Vec<Checked>> {
        let mut statement = self
            .connection
            .prepare("SELECT report, basis, result, findings FROM checks WHERE source = ?1")?;
        let rows = statement.query_map([source], |row| {
            Ok(Checked {
                report: row.get(0)?,
                basis: row.get(1)?,
                check: row.get::<_, Json<Check>>(2)?.0,
                findings: row.get::<_, Json<Vec<Finding>>>(3)?.0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keeps what the checks of some originals gave, instead of their earlier results.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn set_checks(&mut self, source: &str, at: Timestamp, results: &[Checked]) -> Result<()> {
        self.change(|transaction| {
            let mut statement = transaction.prepare(
                "INSERT INTO checks (source, report, at, basis, result, findings)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (source, report) DO UPDATE SET
                 at = ?3, basis = ?4, result = ?5, findings = ?6",
            )?;
            for result in results {
                statement.execute(params![
                    source,
                    result.report,
                    at.to_string(),
                    result.basis,
                    json(&result.check)?,
                    json(&result.findings)?,
                ])?;
            }
            Ok(())
        })
    }

    /// Returns when a source got its last request, if it got any.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn pace(&self, source: &str) -> Result<Option<Pace>> {
        Ok(self
            .connection
            .query_row(
                "SELECT last_request, since_rest FROM pace WHERE source = ?1",
                [source],
                |row| {
                    Ok(Pace {
                        last_request: row.get::<_, Text<Timestamp>>(0)?.0,
                        since_rest: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// Adds a refusal that happened outside a run, and counts it as a request.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn add_refusal(&mut self, source: &str, at: Timestamp, detail: &str) -> Result<()> {
        self.change(|transaction| {
            transaction.execute(
                "INSERT INTO refusals (source, at, detail) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
                params![source, at.to_string(), detail],
            )?;
            let known = transaction
                .query_row(
                    "SELECT last_request FROM pace WHERE source = ?1",
                    [source],
                    |row| row.get::<_, Text<Timestamp>>(0),
                )
                .optional()?;
            if known.is_none_or(|known| known.0 < at) {
                set_pace(transaction, source, at, 0)?;
            }
            Ok(())
        })
    }

    /// Returns when a source refused us, with the newest first.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn refusals(&self, source: &str) -> Result<Vec<Timestamp>> {
        let mut statement = self
            .connection
            .prepare("SELECT at FROM refusals WHERE source = ?1")?;
        let rows = statement.query_map([source], |row| row.get::<_, Text<Timestamp>>(0))?;
        let mut times: Vec<Timestamp> = rows
            .map(|time| time.map(|time| time.0))
            .collect::<rusqlite::Result<_>>()?;
        times.sort_by(|a, b| b.cmp(a));
        Ok(times)
    }

    /// Returns all runs, with the newest first.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn runs(&self) -> Result<Vec<Run>> {
        let mut statement = self
            .connection
            .prepare(&format!("{SELECT_RUN} ORDER BY id DESC"))?;
        let rows = statement.query_map([], read_run)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Returns one run.
    ///
    /// # Errors
    ///
    /// Fails if the run does not exist.
    pub fn run(&self, id: RunId) -> Result<Run> {
        self.connection
            .query_row(&format!("{SELECT_RUN} WHERE id = ?1"), [id], read_run)
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("the run {id}")))
    }

    /// Returns how many reports a run saved or left out.
    ///
    /// # Errors
    ///
    /// Fails if the run does not exist.
    pub fn ended_reports(&self, id: RunId) -> Result<u32> {
        self.connection
            .query_row(
                "SELECT saved + (SELECT count(*) FROM entries
                                 WHERE run = ?1 AND json_extract(event, '$.event') = 'skipped')
                 FROM runs WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("the run {id}")))
    }

    /// Returns the log of a run, after an entry.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn log(&self, run: RunId, after: u32) -> Result<Vec<Entry>> {
        let mut statement = self.connection.prepare(
            "SELECT number, at, target, event FROM entries WHERE run = ?1 AND number > ?2 ORDER BY number",
        )?;
        let rows = statement.query_map(params![run, after], |row| {
            Ok(Entry {
                number: row.get(0)?,
                at: row.get::<_, Text<Timestamp>>(1)?.0,
                target: row
                    .get::<_, Option<Json<Target>>>(2)?
                    .map(|target| target.0),
                event: row.get::<_, Json<Event>>(3)?.0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Writes a command of a person. The run reads it before its next step.
    ///
    /// # Errors
    ///
    /// Fails if the run does not exist or is over.
    pub fn tell(&mut self, run: RunId, command: Command, now: Timestamp) -> Result<()> {
        if self.run(run)?.state.is_over() {
            return Err(Error::NotFound(format!("a run {run} that still works")));
        }
        self.change(|transaction| {
            transaction.execute(
                "INSERT INTO commands (run, command, sent) VALUES (?1, ?2, ?3)",
                params![run, json(&command)?, now.to_string()],
            )?;
            Ok(())
        })
    }
}

/// The writes of a run. Only the process that holds the lock of the source uses them.
impl Records {
    /// Adds a run that starts now.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn start_run(&mut self, plan: &Plan, now: Timestamp) -> Result<RunId> {
        self.change(|transaction| {
            transaction.execute(
                "INSERT INTO runs (source, plan, started, state) VALUES (?1, ?2, ?3, ?4)",
                params![
                    plan.order.source,
                    json(plan)?,
                    now.to_string(),
                    json(&RunState::Requesting)?
                ],
            )?;
            let run = transaction.last_insert_rowid();
            add_entry(transaction, run, now, None, &Event::Started)?;
            Ok(run)
        })
    }

    /// Starts a stopped run again, with the plan of the work that was left. The run keeps its number, its log and
    /// its counts.
    ///
    /// # Errors
    ///
    /// Fails if the run is not a stopped run of the source of the plan, or if the records cannot be written.
    pub fn continue_run(&mut self, id: RunId, plan: &Plan, now: Timestamp) -> Result<()> {
        let old = self.run(id)?;
        if old.plan.order.source != plan.order.source
            || !matches!(old.state, RunState::Stopped { .. })
        {
            return Err(Error::NotFound(format!(
                "a stopped run {id} of {}",
                plan.order.source
            )));
        }
        self.change(|transaction| {
            transaction.execute(
                "UPDATE runs SET plan = ?2, state = ?3, ended = NULL WHERE id = ?1",
                params![id, json(plan)?, json(&RunState::Requesting)?],
            )?;
            add_entry(transaction, id, now, None, &Event::Continued)
        })
    }

    /// Writes the state of a run and what happened, together.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn note(
        &mut self,
        run: RunId,
        now: Timestamp,
        target: Option<&Target>,
        state: &RunState,
        event: Option<&Event>,
    ) -> Result<()> {
        self.change(|transaction| {
            transaction.execute(
                "UPDATE runs SET state = ?2, ended = ?3, current = coalesce(?4, current) WHERE id = ?1",
                params![
                    run,
                    json(state)?,
                    state.is_over().then(|| now.to_string()),
                    target.map(json).transpose()?,
                ],
            )?;
            if let Some(event) = event {
                add_entry(transaction, run, now, target, event)?;
            }
            if let Some(Event::Stopped {
                reason: StopReason::Refused,
                detail,
            }) = event
            {
                transaction.execute(
                    "INSERT INTO refusals (source, at, detail)
                     SELECT source, ?2, ?3 FROM runs WHERE id = ?1 ON CONFLICT DO NOTHING",
                    params![run, now.to_string(), detail.as_deref().unwrap_or_default()],
                )?;
            }
            Ok(())
        })
    }

    /// Writes that the source refused a request of a run, and the long wait before the run tries one time more,
    /// together. The refusal counts for the pause of the source, as one that stops a run does.
    ///
    /// # Errors
    ///
    /// Fails if the end of the wait cannot be counted, or if the records cannot be written.
    pub fn note_refusal(
        &mut self,
        run: RunId,
        now: Timestamp,
        target: Option<&Target>,
        detail: &str,
        millis: u64,
        step: Option<u16>,
    ) -> Result<()> {
        let until = now
            .checked_add(std::time::Duration::from_millis(millis))
            .map_err(Error::form("the end of a wait"))?;
        let refused = Event::Refused {
            detail: (!detail.is_empty()).then(|| detail.to_owned()),
        };
        let waited = Event::Waited {
            millis,
            rest: true,
            step,
        };
        self.change(|transaction| {
            transaction.execute(
                "UPDATE runs SET state = ?2, current = coalesce(?3, current) WHERE id = ?1",
                params![
                    run,
                    json(&RunState::Refused { until })?,
                    target.map(json).transpose()?,
                ],
            )?;
            add_entry(transaction, run, now, target, &refused)?;
            add_entry(transaction, run, now, target, &waited)?;
            transaction.execute(
                "INSERT INTO refusals (source, at, detail)
                 SELECT source, ?2, ?3 FROM runs WHERE id = ?1 ON CONFLICT DO NOTHING",
                params![run, now.to_string(), detail],
            )?;
            Ok(())
        })
    }

    /// Writes that a request goes out now. This must return before the request leaves.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written. Then the request must not go out.
    pub fn note_request(
        &mut self,
        run: RunId,
        source: &str,
        now: Timestamp,
        since_rest: u32,
        target: Option<&Target>,
        event: &Event,
    ) -> Result<()> {
        self.change(|transaction| {
            set_pace(transaction, source, now, since_rest)?;
            transaction.execute(
                "UPDATE runs SET state = ?2, requests = requests + 1, current = coalesce(?3, current)
                 WHERE id = ?1",
                params![
                    run,
                    json(&RunState::Requesting)?,
                    target.map(json).transpose()?
                ],
            )?;
            add_entry(transaction, run, now, target, event)
        })
    }

    /// Writes that a source got a request, or that its answer came, outside of a run.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written. Then the request must not go out.
    pub fn note_pace(&mut self, source: &str, now: Timestamp, since_rest: u32) -> Result<()> {
        self.change(|transaction| set_pace(transaction, source, now, since_rest))
    }

    /// Writes the answer of a source. The next wait counts from it.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn note_answer(
        &mut self,
        run: RunId,
        source: &str,
        now: Timestamp,
        target: Option<&Target>,
        event: &Event,
    ) -> Result<()> {
        self.change(|transaction| {
            transaction.execute(
                "UPDATE pace SET last_request = ?2 WHERE source = ?1",
                params![source, now.to_string()],
            )?;
            add_entry(transaction, run, now, target, event)
        })
    }

    /// Adds one of the files of a report that has more than one.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn add_file(
        &mut self,
        run: RunId,
        source: &str,
        report: &str,
        target: &Target,
        file: &File,
    ) -> Result<()> {
        self.change(|transaction| {
            transaction.execute(
                "INSERT INTO files (source, report, path, bytes, checksum, address, saved, run)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    source,
                    report,
                    file.path,
                    file.bytes,
                    file.checksum,
                    file.address,
                    file.saved.to_string(),
                    run,
                ],
            )?;
            add_bytes(transaction, run, file.bytes)?;
            let event = Event::Saved {
                path: file.path.clone(),
                bytes: file.bytes,
                checksum: file.checksum.clone(),
            };
            add_entry(transaction, run, file.saved, Some(target), &event)
        })
    }

    /// Adds a report whose files are all in the records. `original` has its main file, and the size of all.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn complete(&mut self, run: RunId, source: &str, original: &Original) -> Result<()> {
        self.change(|transaction| insert_original(transaction, run, source, original))
    }

    /// Returns the quarters that have a listed document that is not a report.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn targets_of_others(&self, source: &str) -> Result<HashSet<Target>> {
        let mut statement = self.connection.prepare(
            "SELECT company, quarter FROM listings JOIN others USING (source, report) WHERE source = ?1",
        )?;
        let rows = statement.query_map([source], |row| {
            Ok(Target {
                company: row.get(0)?,
                quarter: row.get::<_, Text<Quarter>>(1)?.0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Records a search for the reports of a company, in the place of an earlier one of the same days.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn add_search(&mut self, source: &str, search: &Search) -> Result<()> {
        self.change(|transaction| {
            transaction.execute(
                "INSERT INTO searches (source, company, first, last, found, cut, searched, run)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (source, company, first, last) DO UPDATE
                 SET found = excluded.found, cut = excluded.cut, searched = excluded.searched, run = excluded.run",
                params![
                    source,
                    search.find.company,
                    search.find.from.to_string(),
                    search.find.to.to_string(),
                    search.found,
                    search.cut,
                    search.searched.to_string(),
                    search.run,
                ],
            )?;
            Ok(())
        })
    }

    /// Returns the searches for reports that the runs of a source did.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be read.
    pub fn searches(&self, source: &str) -> Result<Vec<Search>> {
        let mut statement = self.connection.prepare(
            "SELECT company, first, last, found, cut, searched, run FROM searches
             WHERE source = ?1 ORDER BY company, first, last",
        )?;
        let rows = statement.query_map([source], |row| {
            Ok(Search {
                find: Find {
                    company: row.get(0)?,
                    from: row.get::<_, Text<Date>>(1)?.0,
                    to: row.get::<_, Text<Date>>(2)?.0,
                },
                found: row.get(3)?,
                cut: row.get(4)?,
                searched: row.get::<_, Text<Timestamp>>(5)?.0,
                run: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Records that a document of a list is not a report. The lists do not show it again.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn add_other(
        &mut self,
        run: RunId,
        source: &str,
        job: &Job,
        kind: String,
        now: Timestamp,
    ) -> Result<()> {
        self.change(|transaction| {
            transaction.execute(
                "INSERT INTO others (source, report, kind, found, run) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (source, report) DO NOTHING",
                params![source, job.report, kind, now.to_string(), run],
            )?;
            add_entry(
                transaction,
                run,
                now,
                Some(&job.target),
                &Event::Skipped { kind },
            )
        })
    }

    /// Adds an original that is on the disk.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be written.
    pub fn add_original(&mut self, run: RunId, source: &str, original: &Original) -> Result<()> {
        self.change(|transaction| {
            insert_original(transaction, run, source, original)?;
            add_bytes(transaction, run, original.bytes)?;
            add_entry(
                transaction,
                run,
                original.saved,
                Some(&original.target),
                &Event::Saved {
                    path: original.path.clone(),
                    bytes: original.bytes,
                    checksum: original.checksum.clone(),
                },
            )
        })
    }

    /// Takes the oldest command that the run did not read.
    ///
    /// # Errors
    ///
    /// Fails if the records cannot be used.
    pub fn take_command(&mut self, run: RunId, now: Timestamp) -> Result<Option<Command>> {
        let next = self
            .connection
            .query_row(
                "SELECT id, command FROM commands WHERE run = ?1 AND taken IS NULL ORDER BY id LIMIT 1",
                [run],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Json<Command>>(1)?.0)),
            )
            .optional()?;
        let Some((id, command)) = next else {
            return Ok(None);
        };
        self.change(|transaction| {
            transaction.execute(
                "UPDATE commands SET taken = ?2 WHERE id = ?1",
                params![id, now.to_string()],
            )?;
            Ok(Some(command))
        })
    }
}

const SELECT_RUN: &str =
    "SELECT id, plan, started, ended, state, requests, saved, bytes, current FROM runs";

fn read_run(row: &Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        id: row.get(0)?,
        plan: row.get::<_, Json<Plan>>(1)?.0,
        started: row.get::<_, Text<Timestamp>>(2)?.0,
        ended: row.get::<_, Option<Text<Timestamp>>>(3)?.map(|time| time.0),
        state: row.get::<_, Json<RunState>>(4)?.0,
        requests: row.get(5)?,
        saved: row.get(6)?,
        bytes: row.get(7)?,
        current: row
            .get::<_, Option<Json<Target>>>(8)?
            .map(|target| target.0),
    })
}

fn add_entry(
    transaction: &Transaction<'_>,
    run: RunId,
    at: Timestamp,
    target: Option<&Target>,
    event: &Event,
) -> Result<()> {
    transaction.execute(
        "INSERT INTO entries (run, number, at, target, event)
         SELECT ?1, coalesce(max(number), 0) + 1, ?2, ?3, ?4 FROM entries WHERE run = ?1",
        params![
            run,
            at.to_string(),
            target.map(json).transpose()?,
            json(event)?
        ],
    )?;
    Ok(())
}

fn set_pace(
    transaction: &Transaction<'_>,
    source: &str,
    at: Timestamp,
    since_rest: u32,
) -> Result<()> {
    transaction.execute(
        "INSERT INTO pace (source, last_request, since_rest) VALUES (?1, ?2, ?3)
         ON CONFLICT (source) DO UPDATE SET last_request = ?2, since_rest = ?3",
        params![source, at.to_string(), since_rest],
    )?;
    Ok(())
}

/// Brings an old file to the current form, and refuses a newer one.
fn renew(connection: &mut Connection) -> Result<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let form: usize = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if form > FORMS.len() {
        return Err(Error::Form {
            what: "the records".to_owned(),
            detail: "a newer version of the program made them".to_owned(),
        });
    }
    for change in &FORMS[form..] {
        transaction.execute_batch(change)?;
    }
    transaction.pragma_update(None, "user_version", FORMS.len())?;
    transaction.commit()?;
    Ok(())
}

fn insert_original(
    transaction: &Transaction<'_>,
    run: RunId,
    source: &str,
    original: &Original,
) -> Result<()> {
    transaction.execute(
        "INSERT INTO originals
         (source, report, company, quarter, path, bytes, checksum, address, saved, script, run)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            source,
            original.report,
            original.target.company,
            original.target.quarter.to_string(),
            original.path,
            original.bytes,
            original.checksum,
            original.address,
            original.saved.to_string(),
            original.script,
            run,
        ],
    )?;
    transaction.execute("UPDATE runs SET saved = saved + 1 WHERE id = ?1", [run])?;
    Ok(())
}

fn add_bytes(transaction: &Transaction<'_>, run: RunId, bytes: u64) -> Result<()> {
    transaction.execute(
        "UPDATE runs SET bytes = bytes + ?2 WHERE id = ?1",
        params![run, bytes],
    )?;
    Ok(())
}

#[cfg(test)]
impl Records {
    /// Forgets all results, as in the records of a version without checks.
    pub fn forget_checks(&mut self) -> Result<()> {
        self.change(|transaction| Ok(transaction.execute_batch("DELETE FROM checks")?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_log_counts_the_changes_since_earlier_reports_apart() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("records.db");
        let old = Connection::open(&path).unwrap();
        for form in &FORMS[..3] {
            old.execute_batch(form).unwrap();
        }
        old.pragma_update(None, "user_version", 3).unwrap();
        old.execute_batch(
            r#"INSERT INTO runs (id, source, plan, started, state) VALUES (1, 'cnbv', '{}', '', '{}');
            INSERT INTO entries (run, number, at, event) VALUES
                (1, 1, '2026-12-28T19:00:00Z', '{"event":"checked","check":{"result":"done","passed":260,"failed":8}}'),
                (1, 2, '2026-12-28T19:00:01Z', '{"event":"checked","check":{"result":"unread","reason":"a"}}'),
                (1, 3, '2026-12-28T19:00:02Z', '{"event":"finished"}');
            INSERT INTO checks (source, report, at, basis, result, findings)
                VALUES ('cnbv', '1', '', '', '{"result":"done","passed":260,"failed":8}', '[]');"#,
        )
        .unwrap();
        drop(old);

        let records = Records::open(&path).unwrap();
        let events: Vec<Event> = records
            .log(1, 0)
            .unwrap()
            .into_iter()
            .map(|entry| entry.event)
            .collect();
        let check = Check::Done {
            passed: 260,
            failed: 0,
            changed: 8,
        };
        let reason = "a".to_owned();
        assert_eq!(
            events,
            [
                Event::Checked { check },
                Event::Checked {
                    check: Check::Unread { reason }
                },
                Event::Finished,
            ]
        );
        assert!(records.checks("cnbv").unwrap().is_empty());
    }

    #[test]
    fn an_old_file_keeps_its_content() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("records.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(FORMS[0]).unwrap();
        old.pragma_update(None, "user_version", 1).unwrap();
        old.execute(
            "INSERT INTO listings (source, report, company, quarter, received, title, rank)
             VALUES ('sec', '1', 'alfa', '2011-Q2', '2011-08-01', '10-Q', 1)",
            [],
        )
        .unwrap();
        drop(old);

        let mut records = Records::open(&path).unwrap();
        let mut listing = records.listings("sec").unwrap().pop().unwrap();
        assert_eq!(listing.report, "1");
        assert!(records.files("sec", "1").unwrap().is_empty());
        let known = listing.clone();
        listing.report = "2".to_owned();
        let news = [known, listing];
        assert_eq!(records.add_new_listings("sec", &news).unwrap(), 1);
        assert_eq!(records.add_new_listings("sec", &news).unwrap(), 0);
        let ranks: Vec<_> = records
            .listings("sec")
            .unwrap()
            .into_iter()
            .map(|listing| (listing.report, listing.rank))
            .collect();
        assert_eq!(ranks, [("1".to_owned(), 1), ("2".to_owned(), 2)]);
    }
}
