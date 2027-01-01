//! The steps of a script, its waits and its expected time.

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::Localized;

/// How a script works: its steps in order, its waits and its rests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pipeline {
    /// What a group of reports is, for example one company in one year.
    pub group: Localized,
    /// What puts two reports in the same group.
    pub group_by: GroupBy,
    /// The steps, in order.
    pub steps: Vec<Step>,
    /// Shortest wait that the code allows, in seconds. The file of the source cannot set it.
    #[serde(default)]
    pub shortest_wait: Seconds,
    /// Shortest time between a refusal of the source and the start of a run. The file of the source cannot set it.
    #[serde(default)]
    pub after_refusal: Seconds,
    /// How long a run waits after a refusal before it tries one time more. It is never shorter than `after_refusal`.
    /// The file of the source cannot set it.
    #[serde(default)]
    pub try_again: Wait,
    /// Usual wait between two requests.
    pub wait: Wait,
    /// The long pauses, if there are any.
    pub rest: Option<Rest>,
    /// How long the source remembers us between two requests, if it does. After a longer pause, the run starts a new
    /// session and searches again.
    pub session: Option<Seconds>,
}

/// What puts two reports in the same group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupBy {
    /// The same company.
    Company,
    /// The same company, sent in the same year.
    CompanyYear,
}

/// A time in seconds. Some sources wait less than one second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Seconds(u32);

/// Milliseconds in a second.
const MILLIS: u32 = 1000;

impl Seconds {
    /// Returns a time of whole seconds.
    #[must_use]
    pub const fn whole(seconds: u32) -> Self {
        Self(seconds.saturating_mul(MILLIS))
    }

    /// Returns a time of milliseconds.
    #[must_use]
    pub const fn millis(millis: u32) -> Self {
        Self(millis)
    }

    /// The time in milliseconds.
    #[must_use]
    pub const fn as_millis(self) -> u32 {
        self.0
    }

    /// The time in seconds.
    #[must_use]
    pub fn as_f64(self) -> f64 {
        f64::from(self.0) / f64::from(MILLIS)
    }
}

impl From<Seconds> for f64 {
    fn from(seconds: Seconds) -> Self {
        seconds.as_f64()
    }
}

impl TryFrom<f64> for Seconds {
    type Error = &'static str;

    fn try_from(seconds: f64) -> Result<Self, Self::Error> {
        let millis = (seconds * f64::from(MILLIS)).round();
        if (0.0..=f64::from(u32::MAX)).contains(&millis) {
            // The range was checked, and the number is whole.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Ok(Self(millis as u32))
        } else {
            Err("a wait is from 0 to about 49 days")
        }
    }
}

/// A random wait, evenly from the shortest to the longest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wait {
    /// Shortest wait.
    pub from: Seconds,
    /// Longest wait.
    pub to: Seconds,
}

impl Wait {
    /// Whether the wait changes from one request to the next.
    #[must_use]
    pub fn is_random(self) -> bool {
        self.from != self.to
    }
}

/// A long pause after a number of requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rest {
    /// Requests between two rests.
    pub every: u32,
    /// Random length of a rest.
    pub wait: Wait,
}

/// One step of a script.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// What the step is.
    pub kind: StepKind,
    /// How often it happens.
    pub each: Each,
    /// Usual number of requests each time. A step that does not ask the source has none.
    #[serde(default)]
    pub requests: u32,
    /// The wait before each request, compared with the usual one.
    #[serde(default)]
    pub wait_times: u32,
    /// Tells whether another program does the step later, and not the run.
    #[serde(default)]
    pub elsewhere: bool,
    /// Short name.
    pub name: Localized,
    /// What it asks and what it accepts as an answer.
    pub detail: Localized,
}

/// What a step is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// Opens the first page of the source, as a session needs.
    Open,
    /// Asks the source which reports it has.
    Search,
    /// Asks for the address of a report.
    Link,
    /// Opens the page of a report.
    Page,
    /// Downloads the file.
    File,
    /// Writes the file on the disk, unchanged.
    Save,
    /// Reads the numbers of the file.
    Read,
    /// Compares the numbers.
    Check,
}

impl StepKind {
    /// Tells whether the step sends a request to the source.
    #[must_use]
    pub fn is_request(self) -> bool {
        matches!(
            self,
            Self::Open | Self::Search | Self::Link | Self::Page | Self::File
        )
    }
}

/// How often a step happens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Each {
    /// Once at the start, and again after a long pause.
    Session,
    /// Once for a group of reports.
    Group,
    /// Once for each report.
    Report,
}

/// An amount of work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    /// Groups of reports, for example companies in a year.
    pub groups: u32,
    /// Reports.
    pub reports: u32,
}

impl Work {
    /// Returns the reports of each group, as if all the groups had the same number.
    #[must_use]
    pub fn even(self) -> Vec<u32> {
        let up_to = |group: u32| {
            let reports =
                u64::from(self.reports) * u64::from(group) / u64::from(self.groups.max(1));
            u32::try_from(reports).unwrap_or(u32::MAX)
        };
        (0..self.groups)
            .map(|group| up_to(group + 1) - up_to(group))
            .collect()
    }
}

/// The requests and the time that some work needs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    /// Requests to the source.
    pub requests: u32,
    /// Rests between them.
    pub rests: u32,
    /// Time if each random wait is the shortest one, in seconds.
    pub shortest: f64,
    /// Time with average waits, in seconds.
    pub usual: f64,
    /// Time if each random wait is the longest one, in seconds.
    pub longest: f64,
}

impl Pipeline {
    /// Returns the steps that send a request.
    pub fn requests(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|step| step.kind.is_request())
    }

    /// Returns a wait that respects the limit of the code, whatever a person or a file asks for.
    #[must_use]
    pub fn allowed(&self, wait: Wait) -> Wait {
        let from = wait.from.max(self.shortest_wait);
        Wait {
            from,
            to: wait.to.max(from),
        }
    }

    /// Returns the moment until which no run starts because the source refused us, if it is after `now`. The newest
    /// refusal counts. A person starts the next run: nothing starts alone when the pause ends.
    #[must_use]
    pub fn paused_until(&self, refusals: &[Timestamp], now: Timestamp) -> Option<Timestamp> {
        let pause = SignedDuration::from_millis(i64::from(self.after_refusal.as_millis()));
        let newest = refusals.iter().max()?;
        // A moment that cannot be counted keeps the pause.
        let until = newest.checked_add(pause).unwrap_or(Timestamp::MAX);
        (until > now).then_some(until)
    }

    /// Returns what all the steps of one kind need, each time that they happen.
    #[must_use]
    pub fn cost(&self, each: Each) -> Cost {
        self.requests()
            .filter(|step| step.each == each)
            .fold(Cost::default(), |cost, step| Cost {
                requests: cost.requests.saturating_add(step.requests),
                waits: cost
                    .waits
                    .saturating_add(step.requests.saturating_mul(step.wait_times)),
            })
    }

    /// Returns the requests of a group that no rest should divide. The source forgets a search during a rest, so the
    /// whole group stays together. A group that is too large for that keeps its search and one report together.
    #[must_use]
    pub fn together(&self, reports: u32) -> u32 {
        let [session, group, report] =
            [Each::Session, Each::Group, Each::Report].map(|each| self.cost(each).requests);
        let all = group.saturating_add(report.saturating_mul(reports));
        let fits = self
            .rest
            .is_none_or(|rest| session.saturating_add(all) <= rest.every);
        if fits {
            all
        } else {
            group.saturating_add(report)
        }
    }

    /// Tells whether a rest must come before requests that belong together. It can only make a rest earlier.
    #[must_use]
    pub fn rests_before(&self, since_rest: u32, requests: u32) -> bool {
        self.rest
            .is_some_and(|rest| since_rest > 0 && since_rest.saturating_add(requests) > rest.every)
    }

    /// Estimates the work of some groups, from the number of reports of each one.
    ///
    /// `since_rest` is the number of requests since the last rest, which also counts earlier runs. The time counts the
    /// waits. The answers of the source take little time compared with them. A long review can need one more session,
    /// and the estimate cannot know it.
    #[must_use]
    pub fn estimate(&self, groups: &[u32], wait: Wait, since_rest: u32) -> Estimate {
        let wait = self.allowed(wait);
        let mut tally = Tally {
            pipeline: self,
            since_rest,
            is_open: self.session.is_none(),
            cost: Cost::default(),
            rests: 0,
        };
        for reports in groups {
            tally.group(*reports);
        }
        let Tally { cost, rests, .. } = tally;
        let time = |of_wait: fn(Wait) -> f64| {
            f64::from(cost.waits) * of_wait(wait)
                + self
                    .rest
                    .map_or(0.0, |rest| f64::from(rests) * of_wait(rest.wait))
        };
        Estimate {
            requests: cost.requests,
            rests,
            shortest: time(|wait| wait.from.as_f64()),
            usual: time(|wait| f64::midpoint(wait.from.as_f64(), wait.to.as_f64())),
            longest: time(|wait| wait.to.as_f64()),
        }
    }
}

/// Requests, and the usual waits before them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    /// Requests to the source.
    pub requests: u32,
    /// The usual waits that all of them need.
    pub waits: u32,
}

/// Counts what a run sends, in the order of the run.
struct Tally<'a> {
    pipeline: &'a Pipeline,
    since_rest: u32,
    /// Whether the source knows us. A source without sessions always does.
    is_open: bool,
    cost: Cost,
    rests: u32,
}

impl Tally<'_> {
    fn group(&mut self, reports: u32) {
        self.start(self.pipeline.together(reports));
        self.send(Each::Group);
        for _ in 0..reports {
            let next = self.pipeline.cost(Each::Report).requests;
            if self.pipeline.session.is_some() && self.pipeline.rests_before(self.since_rest, next)
            {
                self.start(next);
                self.send(Each::Group);
            }
            self.send(Each::Report);
        }
    }

    /// Rests if the next requests need it, and opens a session if there is none.
    fn start(&mut self, next: u32) {
        if self.pipeline.session.is_none() {
            return;
        }
        let session = if self.is_open {
            0
        } else {
            self.pipeline.cost(Each::Session).requests
        };
        if self
            .pipeline
            .rests_before(self.since_rest, next.saturating_add(session))
        {
            self.rest();
        }
        if !self.is_open {
            self.send(Each::Session);
            self.is_open = true;
        }
    }

    fn rest(&mut self) {
        self.rests = self.rests.saturating_add(1);
        self.since_rest = 0;
        self.is_open = self.pipeline.session.is_none();
    }

    fn send(&mut self, each: Each) {
        let cost = self.pipeline.cost(each);
        self.cost.requests = self.cost.requests.saturating_add(cost.requests);
        self.cost.waits = self.cost.waits.saturating_add(cost.waits);
        for _ in 0..cost.requests {
            if self.pipeline.rests_before(self.since_rest, 1) {
                self.rest();
            }
            self.since_rest = self.since_rest.saturating_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(kind: StepKind, each: Each, wait_times: u32) -> Step {
        let text = Localized {
            en: String::new(),
            es: String::new(),
        };
        Step {
            kind,
            each,
            requests: u32::from(kind.is_request()),
            wait_times,
            elsewhere: false,
            name: text.clone(),
            detail: text,
        }
    }

    fn wait(from: u32, to: u32) -> Wait {
        Wait {
            from: Seconds::whole(from),
            to: Seconds::whole(to),
        }
    }

    fn pipeline() -> Pipeline {
        Pipeline {
            group: Localized {
                en: String::new(),
                es: String::new(),
            },
            group_by: GroupBy::CompanyYear,
            steps: vec![
                step(StepKind::Open, Each::Session, 1),
                step(StepKind::Search, Each::Group, 2),
                step(StepKind::Link, Each::Report, 1),
                step(StepKind::Page, Each::Report, 1),
                step(StepKind::File, Each::Report, 1),
                step(StepKind::Save, Each::Report, 0),
            ],
            shortest_wait: Seconds::whole(30),
            after_refusal: Seconds::whole(1800),
            try_again: wait(1800, 2700),
            wait: wait(30, 60),
            rest: Some(Rest {
                every: 100,
                wait: wait(720, 1080),
            }),
            session: Some(Seconds::whole(600)),
        }
    }

    #[test]
    fn all_of_mexico_needs_about_22_hours() {
        let work = Work {
            groups: 110,
            reports: 428,
        };
        let groups = work.even();
        assert_eq!((groups.len(), groups.iter().sum::<u32>()), (110, 428));
        let estimate = pipeline().estimate(&groups, wait(30, 60), 0);
        // 110 searches, 428 times 3, and one session at the start and after each rest.
        assert_eq!(estimate.requests, 110 + 1284 + 1 + estimate.rests);
        assert_eq!(estimate.rests, 15);
        let hours = estimate.usual / 3600.0;
        assert!((22.0..23.0).contains(&hours), "{hours}");
        assert!(estimate.shortest < estimate.usual && estimate.usual < estimate.longest);
    }

    #[test]
    fn nothing_makes_a_wait_shorter_than_the_limit() {
        let pipeline = pipeline();
        assert_eq!(pipeline.allowed(wait(1, 2)), wait(30, 30));
        assert_eq!(pipeline.allowed(wait(40, 20)), wait(40, 40));
        // The first page, the search with its double wait, and the three requests of the report.
        assert!((pipeline.estimate(&[1], wait(0, 0), 0).usual - 180.0).abs() < 1e-9);
    }

    #[test]
    fn a_rest_never_divides_a_group() {
        let pipeline = pipeline();
        let of = |groups: &[u32], since| {
            let estimate = pipeline.estimate(groups, wait(30, 60), since);
            (estimate.requests, estimate.rests)
        };
        // One session, one search and nine requests.
        assert_eq!([0, 89].map(|since| of(&[3], since)), [(11, 0), (11, 0)]);
        assert_eq!([90, 100].map(|since| of(&[3], since)), [(11, 1), (11, 1)]);
        // The second group opens a session again after the rest.
        assert_eq!(of(&[3, 3], 80), (22, 1));
        assert_eq!(of(&[], 100), (0, 0));
        // 40 reports do not fit between two rests, so the rests come between reports, with a new search.
        assert_eq!(of(&[40], 0), (2 + 120 + 2, 1));
    }

    #[test]
    fn a_source_without_sessions_rests_after_any_request() {
        let mut pipeline = pipeline();
        pipeline.session = None;
        pipeline.steps.remove(0);
        let rests = |since| pipeline.estimate(&[3], wait(30, 60), since).rests;
        assert_eq!([0, 90, 91, 100].map(rests), [0, 0, 1, 1]);
    }

    #[test]
    fn a_refusal_pauses_the_source_for_a_time() {
        let pipeline = pipeline();
        let at = |seconds: i64| Timestamp::UNIX_EPOCH + SignedDuration::from_secs(seconds);
        // The newest refusal counts, wherever it is in the list.
        let refusals = [at(100), at(1000), at(500)];
        assert_eq!(pipeline.paused_until(&[], at(0)), None);
        assert_eq!(pipeline.paused_until(&refusals, at(1000)), Some(at(2800)));
        assert_eq!(pipeline.paused_until(&refusals, at(2799)), Some(at(2800)));
        assert_eq!(pipeline.paused_until(&refusals, at(2800)), None);
    }
}
