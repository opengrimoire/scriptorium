//! The process of one run. It starts from a confirmed plan, and lives longer than the connection that started it.

use std::io::{Read, Write};
use std::thread;
use std::time::Duration;

use jiff::Timestamp;
use scriptorium_protocol::{Failure, FailureKind, Plan, Reply, RunId};

use crate::cnbv::{self, CnbvScript};
use crate::config::Settings;
use crate::engine::{Engine, Memory, RealWorld, Script};
use crate::folders::Folders;
use crate::grimoire::Grimoire;
use crate::plan::{Prepared, prepare};
use crate::practice::{self, PracticeScript};
use crate::records::Records;
use crate::recovery::{SourceLock, lock, recover_source};
use crate::sec::{self, SecScript};
use crate::{Error, Result};

/// A process that looks for interrupted runs holds the lock for a moment, so one more try can work.
const TRIES: u32 = 10;
const BETWEEN_TRIES: Duration = Duration::from_millis(200);

/// Reads a plan, says in one line whether it starts, and follows it to its end.
///
/// # Errors
///
/// Fails if the end of the run cannot be recorded.
pub fn work(folders: &Folders, mut input: impl Read, mut output: impl Write) -> Result<()> {
    let mut text = Vec::new();
    let plan = input
        .read_to_end(&mut text)
        .map_err(Error::form("the plan"))
        .and_then(|_| serde_json::from_slice(&text).map_err(Error::form("the plan")));
    let started = plan.and_then(|plan| start(folders, plan));
    let (reply, run) = match started {
        Ok(Ok(run)) => (Reply::Started(run.id), Some(run)),
        Ok(Err(failure)) => (Reply::Failed(failure), None),
        Err(error) => (Reply::Failed(failure(&error)), None),
    };
    let line = serde_json::to_string(&reply).map_err(Error::form("an answer"))?;
    // The run is in the records now, so it goes on even if nobody hears this line.
    let _ = writeln!(output, "{line}").and_then(|()| output.flush());
    drop(output);
    run.map_or(Ok(()), |run| follow(folders, run))
}

/// A run that is in the records and did not send a request yet.
struct Started {
    id: RunId,
    prepared: Prepared,
    settings: Settings,
    records: Records,
    /// The source is locked until the process ends.
    _lock: SourceLock,
}

fn start(folders: &Folders, plan: Plan) -> Result<std::result::Result<Started, Failure>> {
    let settings = Settings::read(&folders.settings())?;
    let source = plan.order.source.clone();
    let lock = take(folders, &source)?;
    let mut records = Records::open(&folders.records())?;
    recover_source(folders, &mut records, &source, &lock, Timestamp::now())?;
    // The person confirmed what they saw, so the work must still be the same.
    let prepared = prepare(folders, &settings, &records, plan.order, Timestamp::now())?;
    if let Some(blocked) = prepared.plan.blocked {
        return Ok(Err(Failure {
            kind: FailureKind::Blocked,
            detail: format!("{blocked:?}"),
        }));
    }
    if prepared.plan.fingerprint != plan.fingerprint {
        return Ok(Err(Failure {
            kind: FailureKind::PlanChanged,
            detail: String::new(),
        }));
    }
    let id = match prepared.plan.order.continues {
        Some(id) => {
            records.continue_run(id, &prepared.plan, Timestamp::now())?;
            id
        }
        None => records.start_run(&prepared.plan, Timestamp::now())?,
    };
    Ok(Ok(Started {
        id,
        prepared,
        settings,
        records,
        _lock: lock,
    }))
}

fn take(folders: &Folders, source: &str) -> Result<SourceLock> {
    for _ in 0..TRIES {
        if let Some(lock) = lock(folders, source)? {
            return Ok(lock);
        }
        thread::sleep(BETWEEN_TRIES);
    }
    Err(Error::Busy(source.to_owned()))
}

fn follow(folders: &Folders, mut run: Started) -> Result<()> {
    let plan = &run.prepared.plan;
    let definition = &run.prepared.definition;
    let mut script: Box<dyn Script> = match definition.id {
        practice::SOURCE => Box::new(PracticeScript::new(
            plan.order.practice.unwrap_or_default(),
            plan.work.reports,
        )),
        cnbv::SOURCE => Box::new(CnbvScript::new(definition)?),
        sec::SOURCE => {
            let folder = run
                .settings
                .finance_grimoire
                .clone()
                .ok_or_else(|| Error::NotFound("the folder of Finance Grimoire".to_owned()))?;
            Box::new(SecScript::new(definition, Grimoire::new(folder).filers()?)?)
        }
        other => return Err(Error::NotFound(format!("the script of {other}"))),
    };
    Engine {
        world: &mut RealWorld,
        script: &mut *script,
        records: &mut run.records,
        folders,
        settings: &run.settings,
        prepared: &run.prepared,
        run: run.id,
        memory: Memory::default(),
    }
    .work()
}

/// Puts an error in the words of the messages.
#[must_use]
pub fn failure(error: &Error) -> Failure {
    Failure {
        kind: match error {
            Error::NotFound(_) => FailureKind::NotFound,
            Error::Form { .. } => FailureKind::Damaged,
            Error::Busy(_) | Error::Paused { .. } => FailureKind::Blocked,
            Error::File { .. } | Error::Records(_) => FailureKind::Internal,
        },
        detail: error.to_string(),
    }
}
