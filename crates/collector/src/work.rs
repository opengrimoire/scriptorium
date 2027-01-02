//! The process of one run. It starts from a confirmed plan, and lives longer than the connection that started it.

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command as Process, Stdio};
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

/// Starts the process of a run, and returns it with its first line. That process checks the plan again, so a plan
/// that changed or that is blocked starts nothing. The app and the command line start a run only here.
///
/// # Errors
///
/// Fails if the process cannot start, or if it says nothing that this program knows.
pub fn spawn(folders: &Folders, plan: &Plan) -> Result<(Child, Reply)> {
    let program = std::env::current_exe().map_err(Error::form("this program"))?;
    let errors = folders.worker_errors();
    if let Some(folder) = errors.parent() {
        fs::create_dir_all(folder).map_err(Error::at(folder))?;
    }
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&errors)
        .map_err(Error::at(&errors))?;
    let mut process = Process::new(&program);
    process
        .arg("work")
        .args(folders.is_practice().then_some("--practice"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(log);
    detach(&mut process);
    let mut child = process.spawn().map_err(Error::at(&program))?;
    let text = serde_json::to_vec(plan).map_err(Error::form("the plan"))?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(&text).map_err(Error::form("the run"))?;
    }
    let mut line = String::new();
    if let Some(output) = child.stdout.take() {
        BufReader::new(output)
            .read_line(&mut line)
            .map_err(Error::form("the run"))?;
    }
    let reply = serde_json::from_str(&line).map_err(Error::form("the run"))?;
    Ok((child, reply))
}

/// Lets the run live when the connection ends.
#[cfg(unix)]
fn detach(process: &mut Process) {
    use std::os::unix::process::CommandExt;
    process.process_group(0);
}

/// Lets the run live when the app ends, without a window of its own.
#[cfg(windows)]
fn detach(process: &mut Process) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    process.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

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
