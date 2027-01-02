//! Executions of a script: their plan, their state and their log.

use jiff::Timestamp;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::{Check, Estimate, Pipeline, Quarter, SourceId, Wait, Work};

/// Number of an execution. It never changes and is never used again.
pub type RunId = i64;

/// Work that a person asks for. The collector answers with the plan that it would follow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    /// Source to ask.
    pub source: SourceId,
    /// Reports to get.
    pub targets: Vec<Target>,
    /// Usual wait between two requests.
    pub wait: Wait,
    /// Tells whether the run waits for a person after each report.
    pub review: bool,
    /// Tells whether the run also gets the later versions of each quarter. An order of an older version does not say it.
    #[serde(default)]
    pub later_versions: bool,
    /// Searches for the reports that the source lists. The run does them first. An order of an older version has none.
    #[serde(default)]
    pub finds: Vec<Find>,
    /// The stopped run that goes on with this order. It keeps its number and its log.
    pub continues: Option<RunId>,
    /// What a practice run meets. A real run has none.
    pub practice: Option<Practice>,
}

/// A search for the reports that a source got from a company in some days. Its answer tells which reports exist. It
/// gets no report.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Find {
    /// Company, by its short name.
    pub company: String,
    /// First day in which the source got the reports.
    pub from: Date,
    /// Last day in which the source got the reports.
    pub to: Date,
}

/// One report to get.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Target {
    /// Company, by its short name.
    pub company: String,
    /// Quarter on the map.
    pub quarter: Quarter,
}

/// What a practice run meets on its way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Practice {
    /// All answers are good.
    #[default]
    Good,
    /// The source refuses a request.
    Refusal,
    /// The source answers with something else.
    Unexpected,
    /// The computer loses its power.
    PowerCut,
}

/// What a run will do. A person confirms exactly this.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// The order, with the waits that the code allows.
    pub order: Order,
    /// Amount of work.
    pub work: Work,
    /// Reports of each group, in the order of the run. A plan of an older version does not say it.
    #[serde(default)]
    pub groups: Vec<u32>,
    /// Reports that the run gets, by their identifiers at the source. A plan of an older version does not say it.
    #[serde(default)]
    pub reports: Vec<String>,
    /// Reports that the run saved or left out before a person continued it. A plan of an older version does not
    /// say it.
    #[serde(default)]
    pub earlier: u32,
    /// Requests since the last rest, before this run.
    pub since_rest: u32,
    /// Reports that are here already, which the run does not ask for again.
    pub already_here: u32,
    /// Space that the reports need. It is missing if too few reports are here to know it.
    #[serde(default)]
    pub size: Option<PlanSize>,
    /// Fingerprint of the plan. The collector starts only the plan that it made.
    pub fingerprint: String,
    /// Why the run cannot start, if it cannot.
    pub blocked: Option<Blocked>,
}

impl Plan {
    /// Returns all the reports of the run: the ones of before it continued, and the ones of this plan.
    #[must_use]
    pub fn all(&self) -> u32 {
        self.earlier.saturating_add(self.work.reports)
    }

    /// Estimates the plan.
    #[must_use]
    pub fn estimate(&self, pipeline: &Pipeline) -> Estimate {
        let even;
        let groups = if self.groups.is_empty() {
            even = self.work.even();
            &even
        } else {
            &self.groups
        };
        pipeline.estimate(groups, self.order.wait, self.since_rest)
    }

    /// Returns why the work cannot start at `now`. A pause after a refusal ends by itself, so an old plan does not
    /// keep it. The collector checks again when the run starts.
    #[must_use]
    pub fn blocked_at(&self, now: Timestamp) -> Option<Blocked> {
        self.blocked
            .filter(|blocked| !matches!(blocked, Blocked::Refused { until } if *until <= now))
    }
}

/// About how much space the reports of a plan need. It comes from the sizes of the reports that are here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanSize {
    /// The low end of the range, in bytes.
    pub least: u64,
    /// The most likely size, in bytes.
    pub usual: u64,
    /// The high end of the range, in bytes.
    pub most: u64,
    /// Bytes that a run can use before it stops, if the system tells the free space.
    pub room: Option<u64>,
}

impl PlanSize {
    /// Tells whether the disk may not have enough space. It uses the high end, because a warning costs less than a
    /// run that stops.
    #[must_use]
    pub fn may_not_fit(&self) -> bool {
        self.room.is_some_and(|room| self.most > room)
    }
}

/// Why a run cannot start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocked {
    /// The program does not have the script yet.
    NoScript,
    /// Another program runs the script.
    Elsewhere,
    /// Another run uses the source.
    Busy,
    /// All the reports are here.
    NothingToGet,
    /// The source refused us a short time ago. A person can start a run after this moment.
    Refused {
        /// When the pause ends.
        until: Timestamp,
    },
    /// The disk does not have enough free space.
    DiskFull,
}

/// State of a run. Only the program that holds the lock of the source changes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RunState {
    /// A request is on its way.
    Requesting,
    /// The usual wait before a request.
    Waiting {
        /// When the wait ends.
        until: Timestamp,
    },
    /// A long pause.
    Resting {
        /// When the pause ends.
        until: Timestamp,
    },
    /// The source refused a request. The run waits, and then it tries one time more.
    Refused {
        /// When the wait ends.
        until: Timestamp,
    },
    /// A person must look at the last report.
    Review,
    /// It stopped before its plan was complete. A person can continue it.
    Stopped {
        /// Why it ended.
        reason: StopReason,
    },
    /// It completed its plan.
    Finished,
}

impl RunState {
    /// Tells whether the run cannot change any more.
    #[must_use]
    pub fn is_over(&self) -> bool {
        matches!(self, Self::Stopped { .. } | Self::Finished)
    }
}

/// Why a run ended before its plan was complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// A person stopped it.
    Person,
    /// The source refused a request.
    Refused,
    /// The source answered with something that the script does not know.
    Unexpected,
    /// The connection failed.
    Connection,
    /// The disk is full, or it failed.
    Disk,
    /// The program or the computer went off.
    Interrupted,
}

/// A run, without its log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// Its number.
    pub id: RunId,
    /// The confirmed plan.
    pub plan: Plan,
    /// When it started.
    pub started: Timestamp,
    /// When it ended.
    pub ended: Option<Timestamp>,
    /// Its state.
    pub state: RunState,
    /// Requests that went out.
    pub requests: u32,
    /// Reports that it saved.
    pub saved: u32,
    /// Bytes that it saved.
    pub bytes: u64,
    /// The report that it works on, or the last one.
    pub current: Option<Target>,
}

/// One line of the log of a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Position in the log of the run, from 1.
    pub number: u32,
    /// When it happened.
    pub at: Timestamp,
    /// The report that it is about.
    pub target: Option<Target>,
    /// What happened.
    pub event: Event,
}

/// What happened in a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The run started.
    Started,
    /// A person continued the run after a stop. The plan of the run is the work that was left.
    Continued,
    /// A wait started.
    Waited {
        /// Length in milliseconds.
        millis: u64,
        /// Tells whether it is a long pause.
        rest: bool,
        /// Position of the step that comes after it. The log of an older collector does not say it.
        #[serde(default)]
        step: Option<u16>,
    },
    /// The source refused a request. The run does not stop: a long wait comes next, and then it tries one time more.
    /// Only a second refusal, before any report ends, stops the run.
    Refused {
        /// Technical detail, if there is any.
        detail: Option<String>,
    },
    /// A request is about to go out. It is written first, so a power cut cannot hide a request.
    Request {
        /// Position of the step in the pipeline.
        step: u16,
        /// Address that it asks.
        address: String,
    },
    /// The source answered.
    Answer {
        /// Status of the answer, for example 200.
        status: u16,
        /// Size of the answer.
        bytes: u64,
        /// Time that the source needed, in milliseconds.
        millis: u64,
    },
    /// A file is on the disk.
    Saved {
        /// Path in the data folder.
        path: String,
        /// Size of the file.
        bytes: u64,
        /// SHA-256 of the file.
        checksum: String,
    },
    /// The file is not the report that the run wanted, so it does not count as the report of the quarter.
    Skipped {
        /// What the file is.
        kind: String,
    },
    /// The numbers of the report were read and compared. The run goes on, also if some do not agree.
    Checked {
        /// What the checks gave.
        check: Check,
    },
    /// The run waits for a person.
    ReviewAsked,
    /// A person accepted the report.
    Accepted,
    /// The run ended before its plan was complete.
    Stopped {
        /// Why it ended.
        reason: StopReason,
        /// Technical detail, if there is any.
        detail: Option<String>,
    },
    /// The run completed its plan.
    Finished,
}

/// What a person tells a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    /// Stop before the next request.
    Stop,
    /// The last report is good. Continue.
    Accept,
}
