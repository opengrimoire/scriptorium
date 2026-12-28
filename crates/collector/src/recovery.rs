//! Finds runs that ended without a word, for example after a power cut, and records it.

use std::collections::HashSet;
use std::fs::{self, OpenOptions, TryLockError};

use jiff::Timestamp;
use scriptorium_protocol::{Event, Run, RunState, StopReason};

use crate::definitions::Definition;
use crate::engine::script_name;
use crate::files::sha256_of;
use crate::folders::Folders;
use crate::plan::{Job, file_path, find_source, full_path, original_path};
use crate::records::{File, Original, Records};
use crate::{Error, Result};

/// The lock of a source. The system opens it when the process ends, whatever the reason.
#[derive(Debug)]
pub struct SourceLock {
    _file: fs::File,
}

/// Takes the lock of a source, or returns none if another process has it.
///
/// # Errors
///
/// Fails if the file of the lock cannot be used.
pub fn lock(folders: &Folders, source: &str) -> Result<Option<SourceLock>> {
    let path = folders.lock(source);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(Error::at(folder))?;
    }
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(Error::at(&path))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(SourceLock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(Error::at(path)(error)),
    }
}

/// Records the end of each run that nobody works on. Returns how many there were.
///
/// # Errors
///
/// Fails if the records or the files cannot be used.
pub fn recover(folders: &Folders, records: &mut Records, now: Timestamp) -> Result<u32> {
    let mut sources: Vec<String> = records
        .runs()?
        .into_iter()
        .filter(|run| !run.state.is_over())
        .map(|run| run.plan.order.source)
        .collect();
    sources.dedup();
    let mut ended = 0;
    for source in sources {
        if let Some(lock) = lock(folders, &source)? {
            ended += recover_source(folders, records, &source, &lock, now)?;
        }
    }
    Ok(ended)
}

/// Does the same for one source, whose lock the caller has.
///
/// # Errors
///
/// Fails if the records or the files cannot be used.
pub fn recover_source(
    folders: &Folders,
    records: &mut Records,
    source: &str,
    _lock: &SourceLock,
    now: Timestamp,
) -> Result<u32> {
    let mut ended = 0;
    // The state is read again, because the run could end before this process had the lock.
    for run in records.runs()? {
        if run.plan.order.source != source || run.state.is_over() {
            continue;
        }
        adopt(folders, records, &run)?;
        let reason = StopReason::Interrupted;
        records.note(
            run.id,
            now,
            None,
            &RunState::Stopped { reason },
            Some(&Event::Stopped {
                reason,
                detail: None,
            }),
        )?;
        ended += 1;
    }
    Ok(ended)
}

/// Records the last file of a run, if the power went off after the file was complete and before its record.
fn adopt(folders: &Folders, records: &mut Records, run: &Run) -> Result<()> {
    let Some(target) = &run.current else {
        return Ok(());
    };
    let source = &run.plan.order.source;
    let definition = find_source(folders.is_practice(), source)?;
    // A quarter can have several versions, and only one of them can have a file without a record.
    let versions: Vec<_> = records
        .listings(source)?
        .iter()
        .filter(|listing| listing.company == target.company && listing.quarter == target.quarter)
        .map(Job::new)
        .collect();
    if definition.has_folders() {
        return versions
            .iter()
            .try_for_each(|job| adopt_file(folders, records, run, &definition, job));
    }
    let known: HashSet<_> = records
        .originals(source)?
        .into_iter()
        .map(|original| original.report)
        .collect();
    for job in versions {
        if !known.contains(&job.report) {
            adopt_original(folders, records, run, &definition, job)?;
        }
    }
    Ok(())
}

/// Records the only file of a report.
fn adopt_original(
    folders: &Folders,
    records: &mut Records,
    run: &Run,
    definition: &Definition,
    job: Job,
) -> Result<()> {
    let path = original_path(definition, &job)?;
    let full = full_path(folders, &path);
    if !full.is_file() {
        return Ok(());
    }
    let (address, saved) = last_request(records, run)?
        .ok_or_else(|| Error::NotFound(format!("the request of {path}")))?;
    let (checksum, bytes) = sha256_of(&full)?;
    records.add_original(
        run.id,
        definition.id,
        &Original {
            report: job.report,
            target: job.target,
            path,
            bytes,
            checksum,
            address,
            saved,
            script: script_name(definition.id),
        },
    )
}

/// Records the last file of a report that has more than one. The next run asks for the files that are missing.
fn adopt_file(
    folders: &Folders,
    records: &mut Records,
    run: &Run,
    definition: &Definition,
    job: &Job,
) -> Result<()> {
    let Some((address, saved)) = last_request(records, run)? else {
        return Ok(());
    };
    // An address without a safe name never gave a file.
    let Ok(path) = file_path(definition, job, &address) else {
        return Ok(());
    };
    let full = full_path(folders, &path);
    let known = records
        .files(definition.id, &job.report)?
        .iter()
        .any(|file| file.path == path);
    if known || !full.is_file() {
        return Ok(());
    }
    let (checksum, bytes) = sha256_of(&full)?;
    let file = File {
        path,
        bytes,
        checksum,
        address,
        saved,
    };
    records.add_file(run.id, definition.id, &job.report, &job.target, &file)
}

/// Returns the address and the time of the last request of a run.
fn last_request(records: &Records, run: &Run) -> Result<Option<(String, Timestamp)>> {
    Ok(records
        .log(run.id, 0)?
        .into_iter()
        .rev()
        .find_map(|entry| match entry.event {
            Event::Request { address, .. } => Some((address, entry.at)),
            _ => None,
        }))
}
