//! Follows one confirmed plan: waits, asks, saves and records, in that order, and stops at the first problem.
//!
//! This is the only code that changes the state of a run that works. Its caller holds the lock of the source.

use std::time::{Duration, Instant};

use jiff::Timestamp;
use scriptorium_protocol::{
    Command, Each, Event, Find, RunId, RunState, Seconds, StepKind, StopReason, Target, Wait,
};

use crate::config::Settings;
use crate::files::{sha256, write_new};
use crate::folders::Folders;
use crate::plan::{
    Group, Job, Prepared, file_path, full_path, is_full, left_to_wait, original_path, since_rest,
};
use crate::records::{File, Listing, Original, Pace, Records, Search};
use crate::{Error, Result, check};

/// Longest time between two looks at the commands of the person.
const LOOK: Duration = Duration::from_secs(1);

/// Most requests of one step for one report. A script that asks for more has an error.
const MOST_OF_A_STEP: u32 = 100;

/// The place of a request in the work.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    /// The step.
    pub step: StepKind,
    /// The group of reports.
    pub group: &'a Group,
    /// The report, if the step is about one.
    pub job: Option<&'a Job>,
    /// Requests that this step already sent for the same thing.
    pub sent: u32,
    /// Files of the report that are already here, if a report of the source has more than one.
    pub here: &'a [File],
}

/// The part of a run that knows one source.
///
/// The engine waits before each request, records it, and only then lets the script send it. A script never sends two
/// requests for one call, and never sends one again.
pub trait Script {
    /// Returns the address of the next request of a step, or none if the step has all that it needs.
    ///
    /// # Errors
    ///
    /// Fails if an earlier answer did not give it.
    fn address(&mut self, call: &Call<'_>) -> Result<Option<String>>;

    /// Sends one request to that address, and checks its answer.
    fn ask(&mut self, call: &Call<'_>, address: &str) -> Reaction;

    /// Looks inside a file that is already saved. The file always stays.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read.
    fn check(&mut self, _job: &Job, _content: &[u8]) -> std::result::Result<Inside, Problem> {
        Ok(Inside::Report)
    }

    /// Gives the result of the last search for the reports that the source has, one time.
    fn found(&mut self) -> Option<Found> {
        None
    }

    /// Gives the reports that the last answer listed. The records keep those that they do not know.
    fn listed(&mut self) -> Vec<Listing> {
        Vec::new()
    }

    /// Runs when a file is complete and does not have its final name yet.
    fn naming_file(&mut self) {}

    /// Gives what led to the last request, for example the form that it sent and the page that had this form. The engine
    /// saves these files next to an answer that stops the run, so that a person can see the cause without another
    /// request. They must not have anything that identifies a session.
    fn evidence(&mut self) -> Vec<Evidence> {
        Vec::new()
    }
}

/// The result of a search for the reports that a source has of a company.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    /// Reports in the answer.
    pub reports: u32,
    /// Whether the answer had as many reports as one answer can have, so the source can have more.
    pub cut: bool,
}

/// A file that helps a person to see why a request failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    /// Name of the file.
    pub name: &'static str,
    /// Its content.
    pub content: Vec<u8>,
}

/// What came back from a source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reaction {
    /// Status, if there was an answer.
    pub status: Option<u16>,
    /// The headers of the answer, one in each line.
    pub headers: String,
    /// The content, also if it is not what the script expects.
    pub content: Vec<u8>,
    /// What is wrong, if something is.
    pub problem: Option<Problem>,
    /// Tells whether a refusal can end by itself, so that one later try has sense. A site that asks for a login or
    /// for a test for people does not change its answer.
    pub passes: bool,
    /// The seconds that the source asks us to wait before the next request, if the answer says it.
    pub later: Option<u64>,
    /// What the source calls the document, if it is not a report that the script gets. The run goes on without it.
    pub other: Option<String>,
}

/// What a saved file is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inside {
    /// The report that the run wanted.
    Report,
    /// A known document that is not the wanted report: another kind of document, or a report of another quarter.
    /// The run goes on, and the person sees it in the log.
    Other(String),
    /// Something else that could be read. A person must see it, so the run stops. If the run continues later, it does
    /// not count as the report of the quarter.
    Unknown(String),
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
    /// The source refused a request, and the refusal can end by itself. The run tries one time more after a long
    /// wait, if it did not already.
    Refused {
        /// What the source answered.
        problem: Problem,
        /// The wait that the source asked for, in milliseconds.
        asked: Option<u64>,
    },
    /// The run stops, and the records say why.
    Stop(Problem),
    /// The document is not a report, so the run goes on with the next one.
    Skip,
    /// Nothing more can happen.
    NoPower,
}

impl From<Error> for Halt {
    fn from(error: Error) -> Self {
        let reason = match error {
            Error::File { .. } | Error::Records(_) => StopReason::Disk,
            Error::Form { .. } | Error::NotFound(_) | Error::Busy(_) | Error::Paused { .. } => {
                StopReason::Unexpected
            }
        };
        Self::Stop(Problem {
            reason,
            detail: error.to_string(),
        })
    }
}

type Step<T> = std::result::Result<T, Halt>;

/// What a run remembers between two requests.
#[derive(Clone, Copy, Debug, Default)]
pub struct Memory {
    /// Whether the source has an open session of this run.
    is_open: bool,
    /// When the last rest of this run ended.
    rested: Option<Timestamp>,
    /// Whether the run waited after a refusal and no report ended since then. Another refusal stops it.
    tried_again: bool,
}

/// A run that works.
pub struct Engine<'a, W, S: ?Sized> {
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
    /// What the engine knows about the source. A run starts with nothing.
    pub memory: Memory,
}

impl<W: World, S: Script + ?Sized> Engine<'_, W, S> {
    /// Does the work, and records how it ended.
    ///
    /// # Errors
    ///
    /// Fails if the end cannot be recorded. Then the next process records that the run was interrupted.
    pub fn work(mut self) -> Result<()> {
        let (state, event) = match self.follow() {
            Ok(()) => (RunState::Finished, Event::Finished),
            Err(Halt::Stop(problem) | Halt::Refused { problem, .. }) => (
                RunState::Stopped {
                    reason: problem.reason,
                },
                Event::Stopped {
                    reason: problem.reason,
                    detail: (!problem.detail.is_empty()).then_some(problem.detail),
                },
            ),
            // Only a step of a report can skip, and the run goes on after it.
            Err(Halt::NoPower | Halt::Skip) => return Ok(()),
        };
        self.records
            .note(self.run, self.world.now(), None, &state, Some(&event))
    }

    fn follow(&mut self) -> Step<()> {
        let prepared = self.prepared;
        let mut left = prepared.plan.work.reports;
        for group in &prepared.groups {
            if let Some(find) = &group.find {
                self.find(group, find)?;
                continue;
            }
            let mut searched = false;
            for (done, job) in group.jobs.iter().enumerate() {
                let is_here = loop {
                    let ended = match self.make_ready(group, searched, group.jobs.len() - done) {
                        Ok(()) => {
                            searched = true;
                            self.report(group, job)
                        }
                        Err(halt) => Err(halt),
                    };
                    match ended {
                        Ok(()) => break true,
                        Err(Halt::Skip) => break false,
                        Err(Halt::Refused { problem, asked }) if !self.memory.tried_again => {
                            self.try_later(&problem, asked, Some(&job.target))?;
                        }
                        Err(halt) => return Err(halt),
                    }
                };
                // A report ended, so the source answers us. The next refusal can wait again.
                self.memory.tried_again = false;
                left = left.saturating_sub(1);
                if is_here && prepared.plan.order.review && left > 0 {
                    self.review(&job.target)?;
                }
            }
        }
        Ok(())
    }

    /// Searches for the reports that the source has of a company in some days, and records the answer. A refusal
    /// has the same wait and the same single try as the one of a report. An answer that was cut stops the run: the
    /// reports of the answer stay, and a person orders searches of fewer days for the others.
    fn find(&mut self, group: &Group, find: &Find) -> Step<()> {
        loop {
            match self.make_ready(group, false, 0) {
                Ok(()) => break,
                Err(Halt::Refused { problem, asked }) if !self.memory.tried_again => {
                    self.try_later(&problem, asked, None)?;
                }
                Err(halt) => return Err(halt),
            }
        }
        // The source answered the search. The next refusal can wait again.
        self.memory.tried_again = false;
        let found = self.script.found().ok_or_else(|| {
            Error::form("the script")("it searched for reports and it does not say what it found")
        })?;
        self.records.add_search(
            self.prepared.definition.id,
            &Search {
                find: find.clone(),
                found: found.reports,
                cut: found.cut,
                searched: self.world.now(),
                run: self.run,
            },
        )?;
        if found.cut {
            return Err(Halt::Stop(Problem {
                reason: StopReason::Unexpected,
                detail: format!(
                    "the search of {} from {} to {} gave {} reports, and the source gives no more in one answer. \
                     These reports are saved. Search fewer days for the others",
                    find.company, find.from, find.to, found.reports
                ),
            }));
        }
        Ok(())
    }

    /// Waits a long time after a refusal that can end by itself, and records both. The run then asks again for the
    /// report or the search that it was on, from its first step. It does this one time: a refusal that comes before
    /// a report or a search ends stops the run. The wait is never shorter than the one that the source asked for.
    fn try_later(
        &mut self,
        problem: &Problem,
        asked: Option<u64>,
        target: Option<&Target>,
    ) -> Step<()> {
        let chosen = self
            .world
            .random(self.prepared.definition.pipeline.try_again)?;
        let millis = u64::from(chosen).max(asked.unwrap_or_default());
        let step = self.first_after_pause();
        self.records.note_refusal(
            self.run,
            self.world.now(),
            target,
            &problem.detail,
            millis,
            step,
        )?;
        self.power()?;
        self.memory.tried_again = true;
        self.sleep(millis)?;
        self.memory.rested = Some(self.world.now());
        self.memory.is_open = false;
        Ok(())
    }

    /// The step that comes after a pause that ends the session: the first one of a session, or the first one of a
    /// report if the source has no session.
    fn first_after_pause(&self) -> Option<u16> {
        let steps = &self.prepared.definition.pipeline.steps;
        [Each::Session, Each::Report]
            .into_iter()
            .find_map(|each| steps.iter().position(|step| step.each == each))
            .and_then(|step| u16::try_from(step).ok())
    }

    /// Makes sure that the source knows the search of a group. After a long pause, it opens a session and searches
    /// again, because the source could have forgotten both.
    fn make_ready(&mut self, group: &Group, searched: bool, reports: usize) -> Step<()> {
        let pipeline = &self.prepared.definition.pipeline;
        let mut searched = searched;
        if let Some(session) = pipeline.session {
            let quiet = self.pace()?.map_or(i64::MAX, |pace| {
                self.world.now().as_millisecond() - pace.last_request.as_millisecond()
            });
            // A clock that went back tells nothing, so the session counts as forgotten.
            self.memory.is_open &= (0..=i64::from(session.as_millis())).contains(&quiet);
            let reports = u32::try_from(reports).unwrap_or(u32::MAX);
            let next = if self.memory.is_open && searched {
                pipeline.cost(Each::Report).requests
            } else if self.memory.is_open {
                pipeline.together(reports)
            } else {
                pipeline
                    .together(reports)
                    .saturating_add(pipeline.cost(Each::Session).requests)
            };
            let since = since_rest(pipeline, self.pace()?, self.world.now());
            if pipeline.rests_before(since, next) {
                // The rest ends the session, so its first step comes next.
                self.rest(self.first_after_pause(), None)?;
            }
            if !self.memory.is_open {
                self.steps(Each::Session, group, None)?;
                self.memory.is_open = true;
                searched = false;
            }
        }
        if !searched {
            self.steps(Each::Group, group, None)?;
        }
        Ok(())
    }

    fn report(&mut self, group: &Group, job: &Job) -> Step<()> {
        self.steps(Each::Report, group, Some(job))
    }

    /// Does all the steps of one kind, in their order.
    fn steps(&mut self, each: Each, group: &Group, job: Option<&Job>) -> Step<()> {
        let prepared = self.prepared;
        let definition = &prepared.definition;
        let mut file = None;
        let mut here = match job {
            Some(job) if definition.has_folders() => {
                self.records.files(definition.id, &job.report)?
            }
            _ => Vec::new(),
        };
        for (number, step) in (0_u16..).zip(&prepared.definition.pipeline.steps) {
            if step.each != each {
                continue;
            }
            if step.kind.is_request() {
                let mut sent = 0;
                loop {
                    let call = Call {
                        step: step.kind,
                        group,
                        job,
                        sent,
                        here: &here,
                    };
                    let Some((address, content)) = self.request(number, &call)? else {
                        break;
                    };
                    sent += 1;
                    match job {
                        Some(job) if step.kind == StepKind::File && definition.has_folders() => {
                            here.push(self.save_file(job, address, &content)?);
                        }
                        _ if step.kind == StepKind::File => file = Some((address, content)),
                        _ => {}
                    }
                }
            } else if step.kind == StepKind::Save && definition.has_folders() {
                let Some(job) = job else {
                    return Err(Error::form("the pipeline")("it saves without a report").into());
                };
                self.complete(job, &here)?;
            } else if step.kind == StepKind::Save {
                let (Some(job), Some((address, content))) = (job, file.take()) else {
                    return Err(Error::form("the pipeline")("it saves before it has a file").into());
                };
                self.save(job, address, &content)?;
                match self.script.check(job, &content).map_err(Halt::Stop)? {
                    Inside::Report => {}
                    Inside::Other(kind) => return Err(self.leave_out(job, kind)?),
                    Inside::Unknown(detail) => {
                        self.leave_out(job, detail.clone())?;
                        return Err(Halt::Stop(Problem {
                            reason: StopReason::Unexpected,
                            detail,
                        }));
                    }
                }
            } else if step.kind == StepKind::Check
                && !step.elsewhere
                && let Some(job) = job
            {
                self.check(job)?;
            }
        }
        Ok(())
    }

    /// Compares the numbers of a report that was just saved. The report also becomes the earlier one of others.
    fn check(&mut self, job: &Job) -> Step<()> {
        let definition = &self.prepared.definition;
        check::renew(
            self.folders,
            self.records,
            definition,
            Some(&job.target.company),
        )?;
        self.power()?;
        let checks = self.records.checks(definition.id)?;
        if let Some(checked) = checks
            .into_iter()
            .find(|checked| checked.report == job.report)
        {
            let event = Event::Checked {
                check: checked.check,
            };
            self.records.note(
                self.run,
                self.world.now(),
                Some(&job.target),
                &RunState::Requesting,
                Some(&event),
            )?;
            self.power()?;
        }
        Ok(())
    }

    /// Waits, records a request, sends it, and records its answer. Returns none if the step needs no other request.
    fn request(&mut self, number: u16, call: &Call<'_>) -> Step<Option<(String, Vec<u8>)>> {
        let definition = &self.prepared.definition;
        let step = &definition.pipeline.steps[usize::from(number)];
        let target = call.job.map(|job| &job.target);
        let Some(address) = self.script.address(call)? else {
            return Ok(None);
        };
        if call.sent >= MOST_OF_A_STEP {
            return Err(Error::form("the script")("a step asks for too much").into());
        }
        self.look(false)?;
        let since = self.wait(number, step.wait_times, target)?;
        if is_full(self.folders, self.settings) {
            return Err(Halt::Stop(Problem {
                reason: StopReason::Disk,
                detail: "there is too little free space".to_owned(),
            }));
        }
        let event = Event::Request {
            step: number,
            address: address.clone(),
        };
        self.records.note_request(
            self.run,
            definition.id,
            self.world.now(),
            since + 1,
            target,
            &event,
        )?;
        self.power()?;
        let start = Instant::now();
        let mut reaction = self.script.ask(call, &address);
        let millis = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.power()?;
        if let Some(status) = reaction.status {
            let event = Event::Answer {
                status,
                bytes: reaction.content.len() as u64,
                millis,
            };
            self.records
                .note_answer(self.run, definition.id, self.world.now(), target, &event)?;
            self.power()?;
        }
        if let Some(problem) = reaction.problem.take() {
            let problem = self.keep(problem, &address, &reaction);
            let asked = reaction.later.map(|seconds| seconds.saturating_mul(1000));
            let longest = u64::from(definition.pipeline.try_again.to.as_millis());
            // A source that asks for more than our longest wait gets no try from the run.
            let can_wait = asked.is_none_or(|millis| millis <= longest);
            return Err(
                if reaction.passes && can_wait && problem.reason == StopReason::Refused {
                    Halt::Refused { problem, asked }
                } else {
                    Halt::Stop(problem)
                },
            );
        }
        if let (Some(kind), Some(job)) = (reaction.other.take(), call.job) {
            return Err(self.leave_out(job, kind)?);
        }
        let listed = self.script.listed();
        if !listed.is_empty() {
            self.records.add_new_listings(definition.id, &listed)?;
        }
        Ok(Some((address, reaction.content)))
    }

    /// Records that a document is not the report of its quarter. Returns the end of its steps.
    fn leave_out(&mut self, job: &Job, kind: String) -> Step<Halt> {
        let source = self.prepared.definition.id;
        self.records
            .add_other(self.run, source, job, kind, self.world.now())?;
        self.power()?;
        Ok(Halt::Skip)
    }

    /// Saves an answer that the script does not accept, with what led to it, so that a person can see it without
    /// another request.
    fn keep(&mut self, mut problem: Problem, address: &str, reaction: &Reaction) -> Problem {
        let Some(status) = reaction.status else {
            return problem;
        };
        // A run can meet more than one problem: it tries again after a refusal, and a person can continue it. Each
        // problem has its own folder, so nothing is written twice.
        let source = self.folders.unexpected().join(self.prepared.definition.id);
        let folder = (1_u32..)
            .map(|stop| match stop {
                1 => source.join(self.run.to_string()),
                _ => source.join(format!("{}-{stop}", self.run)),
            })
            .find(|folder| !folder.exists())
            .unwrap_or_else(|| source.join(self.run.to_string()));
        let head = format!("{address}\n{status}\n{}", reaction.headers);
        let evidence = self.script.evidence();
        let kept = write_new(&folder.join("answer"), &reaction.content, || Ok(()))
            .and_then(|()| write_new(&folder.join("headers.txt"), head.as_bytes(), || Ok(())))
            .and_then(|()| {
                evidence.iter().try_for_each(|file| {
                    write_new(&folder.join(file.name), &file.content, || Ok(()))
                })
            });
        if let Err::<(), Error>(error) = kept {
            problem.detail = format!("{} ({error})", problem.detail);
        }
        problem
    }

    /// Returns when the source got its last request. A rest of this run also counts.
    fn pace(&self) -> Result<Option<Pace>> {
        let pace = self.records.pace(self.prepared.definition.id)?;
        Ok(match (pace, self.memory.rested) {
            (Some(pace), Some(rested)) if rested >= pace.last_request => Some(Pace {
                last_request: rested,
                since_rest: 0,
            }),
            _ => pace,
        })
    }

    /// Takes a long pause. The usual wait comes after it.
    fn rest(&mut self, step: Option<u16>, target: Option<&Target>) -> Step<()> {
        if let Some(rest) = self.prepared.definition.pipeline.rest {
            let millis = u64::from(self.world.random(rest.wait)?);
            self.pause(millis, true, step, target)?;
            self.memory.rested = Some(self.world.now());
            self.memory.is_open = false;
        }
        Ok(())
    }

    /// Waits until the next request can go out. Returns the requests since the last rest.
    fn wait(&mut self, step: u16, times: u32, target: Option<&Target>) -> Step<u32> {
        let pipeline = &self.prepared.definition.pipeline;
        if pipeline.rests_before(since_rest(pipeline, self.pace()?, self.world.now()), 1) {
            self.rest(Some(step), target)?;
        }
        let pace = self.pace()?;
        let since = since_rest(pipeline, pace, self.world.now());
        let wait = pipeline.allowed(self.prepared.plan.order.wait);
        let wait = Seconds::millis(self.world.random(wait)?);
        let left = left_to_wait(pace, wait, times, self.world.now());
        if left > 0 {
            self.pause(left, false, Some(step), target)?;
        }
        Ok(since)
    }

    fn pause(
        &mut self,
        millis: u64,
        rest: bool,
        step: Option<u16>,
        target: Option<&Target>,
    ) -> Step<()> {
        let now = self.world.now();
        let until = now
            .checked_add(Duration::from_millis(millis))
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
            Some(&Event::Waited { millis, rest, step }),
        )?;
        self.power()?;
        self.sleep(millis)
    }

    /// Lets a time pass, and looks at the commands of the person during it.
    fn sleep(&mut self, millis: u64) -> Step<()> {
        let mut left = Duration::from_millis(millis);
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

    fn write(&mut self, path: &str, content: &[u8]) -> Step<()> {
        let (script, world) = (&mut self.script, &mut self.world);
        write_new(&full_path(self.folders, path), content, || {
            script.naming_file();
            if world.has_power() {
                Ok(())
            } else {
                Err(Halt::NoPower)
            }
        })?;
        self.power()
    }

    /// Saves one of the files of a report as soon as it arrives.
    fn save_file(&mut self, job: &Job, address: String, content: &[u8]) -> Step<File> {
        let definition = &self.prepared.definition;
        let path = file_path(definition, job, &address)?;
        self.write(&path, content)?;
        let file = File {
            path,
            bytes: content.len() as u64,
            checksum: sha256(content),
            address,
            saved: self.world.now(),
        };
        self.records
            .add_file(self.run, definition.id, &job.report, &job.target, &file)?;
        self.power()?;
        Ok(file)
    }

    /// Records a report whose files are all here. The first file is its main document.
    fn complete(&mut self, job: &Job, files: &[File]) -> Step<()> {
        let definition = &self.prepared.definition;
        let main = files
            .first()
            .ok_or_else(|| Error::form("the pipeline")("it saves before it has a file"))?;
        let original = Original {
            report: job.report.clone(),
            target: job.target.clone(),
            path: main.path.clone(),
            bytes: files.iter().map(|file| file.bytes).sum(),
            checksum: main.checksum.clone(),
            address: main.address.clone(),
            saved: self.world.now(),
            script: script_name(definition.id),
        };
        self.records.complete(self.run, definition.id, &original)?;
        self.power()
    }

    fn save(&mut self, job: &Job, address: String, content: &[u8]) -> Step<()> {
        let definition = &self.prepared.definition;
        let path = original_path(definition, job)?;
        self.write(&path, content)?;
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
