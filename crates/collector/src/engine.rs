//! Follows one confirmed plan: waits, asks, saves and records, in that order, and stops at the first problem.
//!
//! This is the only code that changes the state of a run that works. Its caller holds the lock of the source.

use std::time::{Duration, Instant};

use jiff::Timestamp;
use scriptorium_protocol::{
    Command, Each, Event, RunId, RunState, Seconds, StepKind, StopReason, Target, Wait,
};

use crate::config::Settings;
use crate::files::{sha256, write_new};
use crate::folders::Folders;
use crate::plan::{
    Group, Job, Prepared, full_path, is_full, left_to_wait, original_path, since_rest,
};
use crate::records::{Original, Pace, Records};
use crate::{Error, Result};

/// Longest time between two looks at the commands of the person.
const LOOK: Duration = Duration::from_secs(1);

/// The part of a run that knows one source.
///
/// The engine sends one request for each step of the pipeline that is a request.
pub trait Script {
    /// Returns the address of the next request.
    ///
    /// # Errors
    ///
    /// Fails if an earlier answer did not give it.
    fn address(&self, step: StepKind, group: &Group, job: Option<&Job>) -> Result<String>;

    /// Sends one request, and checks its answer.
    fn ask(&mut self, step: StepKind, group: &Group, job: Option<&Job>) -> Reaction;

    /// Runs when a file is complete and does not have its final name yet.
    fn naming_file(&mut self) {}
}

/// What came back from a source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reaction {
    /// Status, if there was an answer.
    pub status: Option<u16>,
    /// Size of the answer.
    pub bytes: u64,
    /// The content, if it is what the script expects.
    pub result: std::result::Result<Vec<u8>, Problem>,
}

/// Why a run must stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The kind.
    pub reason: StopReason,
    /// The technical detail.
    pub detail: String,
}

/// The clock, the chance and the power of the computer. Tests replace it.
pub trait World {
    /// The time.
    fn now(&self) -> Timestamp;

    /// Waits.
    fn sleep(&mut self, time: Duration);

    /// Returns a random number of milliseconds, evenly in a range.
    ///
    /// # Errors
    ///
    /// Fails if the system gives no random numbers.
    fn random(&mut self, wait: Wait) -> Result<u32>;

    /// Tells whether the computer still has power. A test says no after any lasting change.
    fn has_power(&mut self) -> bool {
        true
    }
}

/// The real clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct RealWorld;

impl World for RealWorld {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }

    fn sleep(&mut self, time: Duration) {
        std::thread::sleep(time);
    }

    fn random(&mut self, wait: Wait) -> Result<u32> {
        let (from, to) = (wait.from.as_millis(), wait.to.as_millis());
        let size = u64::from(to.saturating_sub(from)) + 1;
        let number = getrandom::u64().map_err(Error::form("a random number"))? % size;
        Ok(from.saturating_add(u32::try_from(number).unwrap_or(0)))
    }
}

/// Why the work ended early.
#[derive(Debug)]
enum Halt {
    /// The run stops, and the records say why.
    Stop(Problem),
    /// Nothing more can happen.
    NoPower,
}

impl From<Error> for Halt {
    fn from(error: Error) -> Self {
        let reason = match error {
            Error::File { .. } | Error::Records(_) => StopReason::Disk,
            Error::Form { .. } | Error::NotFound(_) | Error::Busy(_) => StopReason::Unexpected,
        };
        Self::Stop(Problem {
            reason,
            detail: error.to_string(),
        })
    }
}

type Step<T> = std::result::Result<T, Halt>;

/// A run that works.
pub struct Engine<'a, W, S> {
    /// The clock and the chance.
    pub world: &'a mut W,
    /// The script of the source.
    pub script: &'a mut S,
    /// The records.
    pub records: &'a mut Records,
    /// The folders.
    pub folders: &'a Folders,
    /// The settings.
    pub settings: &'a Settings,
    /// The confirmed work.
    pub prepared: &'a Prepared,
    /// Number of the run.
    pub run: RunId,
}

impl<W: World, S: Script> Engine<'_, W, S> {
    /// Does the work, and records how it ended.
    ///
    /// # Errors
    ///
    /// Fails if the end cannot be recorded. Then the next process records that the run was interrupted.
    pub fn work(mut self) -> Result<()> {
        let (state, event) = match self.follow() {
            Ok(()) => (RunState::Finished, Event::Finished),
            Err(Halt::Stop(problem)) => (
                RunState::Stopped {
                    reason: problem.reason,
                },
                Event::Stopped {
                    reason: problem.reason,
                    detail: (!problem.detail.is_empty()).then_some(problem.detail),
                },
            ),
            Err(Halt::NoPower) => return Ok(()),
        };
        self.records
            .note(self.run, self.world.now(), None, &state, Some(&event))
    }

    fn follow(&mut self) -> Step<()> {
        let prepared = self.prepared;
        let steps = &prepared.definition.pipeline.steps;
        let mut left = prepared.plan.work.reports;
        for group in &prepared.groups {
            for (number, step) in (0_u16..).zip(steps) {
                if step.each == Each::Group && step.kind.is_request() {
                    self.request(number, group, None)?;
                }
            }
            for job in &group.jobs {
                self.report(group, job)?;
                left = left.saturating_sub(1);
                if prepared.plan.order.review && left > 0 {
                    self.review(&job.target)?;
                }
            }
        }
        Ok(())
    }

    fn report(&mut self, group: &Group, job: &Job) -> Step<()> {
        let prepared = self.prepared;
        let mut file = None;
        for (number, step) in (0_u16..).zip(&prepared.definition.pipeline.steps) {
            if step.each == Each::Group {
                continue;
            }
            if step.kind.is_request() {
                let (address, content) = self.request(number, group, Some(job))?;
                if step.kind == StepKind::File {
                    file = Some((address, content));
                }
            } else if step.kind == StepKind::Save {
                let (address, content) = file
                    .take()
                    .ok_or_else(|| Error::form("the pipeline")("it saves before it has a file"))?;
                self.save(job, address, &content)?;
            }
        }
        Ok(())
    }

    /// Waits, records a request, sends it, and records its answer.
    fn request(
        &mut self,
        number: u16,
        group: &Group,
        job: Option<&Job>,
    ) -> Step<(String, Vec<u8>)> {
        let definition = &self.prepared.definition;
        let step = &definition.pipeline.steps[usize::from(number)];
        let target = job.map(|job| &job.target);
        self.look(false)?;
        let rested = self.wait(step.wait_times, target)?;
        if is_full(self.folders, self.settings) {
            return Err(Halt::Stop(Problem {
                reason: StopReason::Disk,
                detail: "there is too little free space".to_owned(),
            }));
        }
        let address = self.script.address(step.kind, group, job)?;
        let event = Event::Request {
            step: number,
            address: address.clone(),
        };
        self.records.note_request(
            self.run,
            definition.id,
            self.world.now(),
            rested + 1,
            target,
            &event,
        )?;
        self.power()?;
        let start = Instant::now();
        let reaction = self.script.ask(step.kind, group, job);
        let millis = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.power()?;
        if let Some(status) = reaction.status {
            let event = Event::Answer {
                status,
                bytes: reaction.bytes,
                millis,
            };
            self.records
                .note_answer(self.run, definition.id, self.world.now(), target, &event)?;
            self.power()?;
        }
        match reaction.result {
            Ok(content) => Ok((address, content)),
            Err(problem) => Err(Halt::Stop(problem)),
        }
    }

    /// Waits until the next request can go out. Returns the requests since the last rest.
    fn wait(&mut self, times: u32, target: Option<&Target>) -> Step<u32> {
        let definition = &self.prepared.definition;
        let mut pace = self.records.pace(definition.id)?;
        let mut since = since_rest(&definition.pipeline, pace, self.world.now());
        if let Some(rest) = definition.pipeline.rest
            && since >= rest.every
        {
            let millis = u64::from(self.world.random(rest.wait)?);
            self.pause(millis, true, target)?;
            since = 0;
            // The usual wait comes after the rest.
            pace = Some(Pace {
                last_request: self.world.now(),
                since_rest: 0,
            });
        }
        let wait = definition.pipeline.allowed(self.prepared.plan.order.wait);
        let wait = Seconds::millis(self.world.random(wait)?);
        let left = left_to_wait(pace, wait, times, self.world.now());
        if left > 0 {
            self.pause(left, false, target)?;
        }
        Ok(since)
    }

    fn pause(&mut self, millis: u64, rest: bool, target: Option<&Target>) -> Step<()> {
        let now = self.world.now();
        let mut left = Duration::from_millis(millis);
        let until = now
            .checked_add(left)
            .map_err(Error::form("the end of a wait"))?;
        let state = if rest {
            RunState::Resting { until }
        } else {
            RunState::Waiting { until }
        };
        self.records.note(
            self.run,
            now,
            target,
            &state,
            Some(&Event::Waited { millis, rest }),
        )?;
        self.power()?;
        // It counts the time that passed, not the clock, because the system can correct the clock.
        while !left.is_zero() {
            self.look(false)?;
            let part = left.min(LOOK);
            self.world.sleep(part);
            left -= part;
        }
        self.look(false)?;
        Ok(())
    }

    fn save(&mut self, job: &Job, address: String, content: &[u8]) -> Step<()> {
        let definition = &self.prepared.definition;
        let path = original_path(definition, job)?;
        let (script, world) = (&mut self.script, &mut self.world);
        write_new(&full_path(self.folders, &path), content, || {
            script.naming_file();
            if world.has_power() {
                Ok(())
            } else {
                Err(Halt::NoPower)
            }
        })?;
        self.power()?;
        let original = Original {
            report: job.report.clone(),
            target: job.target.clone(),
            path,
            bytes: content.len() as u64,
            checksum: sha256(content),
            address,
            saved: self.world.now(),
            script: script_name(definition.id),
        };
        self.records
            .add_original(self.run, definition.id, &original)?;
        self.power()
    }

    /// Waits for a person, for as long as they need.
    fn review(&mut self, target: &Target) -> Step<()> {
        self.records.note(
            self.run,
            self.world.now(),
            Some(target),
            &RunState::Review,
            Some(&Event::ReviewAsked),
        )?;
        self.power()?;
        while !self.look(true)? {
            self.world.sleep(LOOK);
        }
        self.records.note(
            self.run,
            self.world.now(),
            Some(target),
            &RunState::Requesting,
            Some(&Event::Accepted),
        )?;
        self.power()
    }

    /// Reads the commands of the person. Returns whether they accepted the last report.
    fn look(&mut self, in_review: bool) -> Step<bool> {
        while let Some(command) = self.records.take_command(self.run, self.world.now())? {
            match command {
                Command::Stop => {
                    return Err(Halt::Stop(Problem {
                        reason: StopReason::Person,
                        detail: String::new(),
                    }));
                }
                Command::Accept if in_review => return Ok(true),
                // It came twice, or too late.
                Command::Accept => {}
            }
        }
        Ok(false)
    }

    fn power(&mut self) -> Step<()> {
        if self.world.has_power() {
            Ok(())
        } else {
            Err(Halt::NoPower)
        }
    }
}

/// Returns the name and the version of a script, for the records of its files.
#[must_use]
pub fn script_name(source: &str) -> String {
    format!("{source} {}", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests;
