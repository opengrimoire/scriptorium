//! The steps of a script, its waits and its expected time.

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
    /// Usual wait between two requests.
    pub wait: Wait,
    /// The long pauses, if there are any.
    pub rest: Option<Rest>,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Short name.
    pub name: Localized,
    /// What it asks and what it accepts as an answer.
    pub detail: Localized,
}

/// What a step is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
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
        matches!(self, Self::Search | Self::Link | Self::Page | Self::File)
    }
}

/// How often a step happens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Each {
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

    /// Estimates some work.
    ///
    /// `since_rest` is the number of requests since the last rest, which also counts earlier runs. The time counts the
    /// waits. The answers of the source take little time compared with them.
    #[must_use]
    pub fn estimate(&self, work: Work, wait: Wait, since_rest: u32) -> Estimate {
        let wait = self.allowed(wait);
        let mut requests = 0_u32;
        // The usual waits that all the steps together need.
        let mut waits = 0_u32;
        for step in self.requests() {
            let times = match step.each {
                Each::Group => work.groups,
                Each::Report => work.reports,
            };
            let times = times.saturating_mul(step.requests);
            requests = requests.saturating_add(times);
            waits = waits.saturating_add(times.saturating_mul(step.wait_times));
        }
        let rests = self
            .rest
            .filter(|rest| rest.every > 0 && requests > 0)
            .map_or(0, |rest| {
                (since_rest.min(rest.every).saturating_add(requests) - 1) / rest.every
            });
        let time = |of_wait: fn(Wait) -> f64| {
            f64::from(waits) * of_wait(wait)
                + self
                    .rest
                    .map_or(0.0, |rest| f64::from(rests) * of_wait(rest.wait))
        };
        Estimate {
            requests,
            rests,
            shortest: time(|wait| wait.from.as_f64()),
            usual: time(|wait| f64::midpoint(wait.from.as_f64(), wait.to.as_f64())),
            longest: time(|wait| wait.to.as_f64()),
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
                step(StepKind::Search, Each::Group, 2),
                step(StepKind::Link, Each::Report, 1),
                step(StepKind::Page, Each::Report, 1),
                step(StepKind::File, Each::Report, 1),
                step(StepKind::Save, Each::Report, 0),
            ],
            shortest_wait: Seconds::whole(30),
            wait: wait(30, 60),
            rest: Some(Rest {
                every: 100,
                wait: wait(720, 1080),
            }),
        }
    }

    #[test]
    fn all_of_mexico_needs_about_22_hours() {
        let work = Work {
            groups: 110,
            reports: 428,
        };
        let estimate = pipeline().estimate(work, wait(30, 60), 0);
        assert_eq!((estimate.requests, estimate.rests), (1394, 13));
        let hours = |seconds: f64| (seconds / 360.0).round() / 10.0;
        assert_eq!(hours(estimate.usual), 22.1);
        assert!(estimate.shortest < estimate.usual && estimate.usual < estimate.longest);
    }

    #[test]
    fn nothing_makes_a_wait_shorter_than_the_limit() {
        let pipeline = pipeline();
        assert_eq!(pipeline.allowed(wait(1, 2)), wait(30, 30));
        assert_eq!(pipeline.allowed(wait(40, 20)), wait(40, 40));
        let work = Work {
            groups: 0,
            reports: 1,
        };
        assert!((pipeline.estimate(work, wait(0, 0), 0).usual - 90.0).abs() < 1e-9);
    }

    #[test]
    fn earlier_requests_bring_the_rest_closer() {
        let work = Work {
            groups: 1,
            reports: 3,
        };
        let rests = |since| pipeline().estimate(work, wait(30, 60), since).rests;
        assert_eq!([0, 90, 91, 100].map(rests), [0, 0, 1, 1]);
        assert_eq!(
            pipeline()
                .estimate(Work::default(), wait(30, 60), 100)
                .rests,
            0
        );
    }
}
