//! Prepares and starts a run from an order in a file, for a person who works without the app.
//!
//! The order passes through the same plan and the same process as an order of the app, so it has the same limits:
//! the waits, the rests, the pause after a refusal and the lock of the source. This code adds no way around them.

use std::fs;
use std::path::Path;

use jiff::Timestamp;
use scriptorium_protocol::{Order, Plan, Reply, RunId, RunState};

use crate::config::Settings;
use crate::folders::Folders;
use crate::plan::{Prepared, prepare};
use crate::records::Records;
use crate::work::spawn;
use crate::{Error, Result, practice, recovery};

/// The plan of the order of a file.
pub struct Planned {
    /// The plan, as the app gets it.
    pub prepared: Prepared,
    /// Why this command does not start the plan, when only a person can decide in the app.
    pub held: Option<String>,
}

/// Reads the order of a file, and prepares its run. It asks no source.
///
/// # Errors
///
/// Fails if the file has no order, if the order continues a run, or if the order names something that the records
/// do not have.
pub fn plan(folders: &Folders, file: &Path) -> Result<Planned> {
    let settings = Settings::read(&folders.settings())?;
    let mut records = Records::open(&folders.records())?;
    if folders.is_practice() {
        practice::seed(&mut records)?;
    }
    recovery::recover(folders, &mut records, Timestamp::now())?;
    let text = fs::read(file).map_err(Error::at(file))?;
    let order: Order = serde_json::from_slice(&text).map_err(Error::form("the order"))?;
    if order.continues.is_some() {
        // A run that stopped has a cause that a person must see first.
        return Err(Error::form("the order")(
            "it continues a run, and only a person continues a run, in the app",
        ));
    }
    let prepared = prepare(folders, &settings, &records, order, Timestamp::now())?;
    let held = held(&records, &prepared.plan)?;
    Ok(Planned { prepared, held })
}

/// Says why a person must decide before this plan starts, if the earlier runs give a reason.
///
/// A run that stopped has a cause that a person looks at, so nothing starts after it from here. A plan also starts
/// one time from here, because a second start would send requests that the source already answered.
fn held(records: &Records, plan: &Plan) -> Result<Option<String>> {
    let runs = records.runs()?;
    let last = runs
        .iter()
        .filter(|run| run.plan.order.source == plan.order.source)
        .max_by_key(|run| run.id);
    if let Some(run) = last.filter(|run| matches!(run.state, RunState::Stopped { .. })) {
        return Ok(Some(format!(
            "the run {} of this source stopped. A person looks at it and continues it in the app",
            run.id
        )));
    }
    let same = runs
        .iter()
        .find(|run| run.plan.fingerprint == plan.fingerprint);
    Ok(same.map(|run| {
        format!(
            "the run {} had this plan, and a plan starts one time from here",
            run.id
        )
    }))
}

/// Starts the run of the order of a file, if its plan still has the fingerprint that a person saw.
///
/// # Errors
///
/// Fails if the plan changed or is blocked, or if the process of the run does not start.
pub fn start(folders: &Folders, file: &Path, fingerprint: &str) -> Result<RunId> {
    let Planned { prepared, held } = plan(folders, file)?;
    if prepared.plan.fingerprint != fingerprint {
        return Err(Error::form("the plan")(
            "it is not the one of this fingerprint. Look at the plan again",
        ));
    }
    if let Some(held) = held {
        return Err(Error::form("the plan")(format!("it cannot start: {held}")));
    }
    if let Some(blocked) = prepared.plan.blocked {
        return Err(Error::form("the plan")(format!(
            "it cannot start: {blocked:?}"
        )));
    }
    // The run has its own process group, so it goes on when this command ends.
    let (_, reply) = spawn(folders, &prepared.plan)?;
    match reply {
        Reply::Started(run) => Ok(run),
        Reply::Failed(failure) => Err(Error::form("the run")(format!(
            "it did not start: {:?} {}",
            failure.kind, failure.detail
        ))),
        _ => Err(Error::form("the run")("it gave an answer of another kind")),
    }
}

/// Says in lines what a person must know before the run of an order starts.
#[must_use]
pub fn lines(planned: &Planned) -> Vec<String> {
    let prepared = &planned.prepared;
    let plan = &prepared.plan;
    let searches = prepared
        .groups
        .iter()
        .filter(|group| group.find.is_some())
        .count();
    let estimate =
        prepared
            .definition
            .pipeline
            .estimate(&plan.groups, plan.order.wait, plan.since_rest);
    let minutes = |seconds: f64| (seconds / 60.0).ceil();
    let mut lines = vec![
        format!("source: {}", prepared.definition.id),
        format!("searches for reports: {searches}"),
        format!(
            "reports to get: {}, and {} that are already here",
            plan.work.reports, plan.already_here
        ),
        format!(
            "requests: {}, with {} long rests",
            estimate.requests, estimate.rests
        ),
        format!(
            "minutes: {} with average waits, from {} to {}",
            minutes(estimate.usual),
            minutes(estimate.shortest),
            minutes(estimate.longest)
        ),
    ];
    match (&planned.held, plan.blocked) {
        (Some(held), _) => lines.push(format!("it cannot start: {held}")),
        (None, Some(blocked)) => lines.push(format!("it cannot start: {blocked:?}")),
        (None, None) => lines.push(format!("fingerprint: {}", plan.fingerprint)),
    }
    lines
}
