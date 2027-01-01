//! Where a run is in its pipeline, from its log.

use jiff::{SignedDuration, Timestamp};
use scriptorium_protocol::{
    Each, Entry, Event, Pipeline, Run, RunState, Source, StepKind, StopReason,
};

use crate::ui::Status;

/// Shortest wait with a countdown. A shorter one ends before a person can read it.
const READABLE: SignedDuration = SignedDuration::from_secs(1);

/// What a run does now, or what it did last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    /// It has not asked for anything yet.
    Start,
    /// It does a step.
    Working,
    /// It waits before a step.
    Waiting {
        /// When the wait started.
        from: Timestamp,
        /// When it ends.
        until: Timestamp,
    },
    /// It waits for a person, after a report.
    Review,
    /// It stopped at a step.
    Stopped,
    /// It did everything.
    Finished,
}

/// A place in a pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// What happens there.
    pub moment: Moment,
    /// The step of now. In a wait, it is the next one.
    pub step: Option<usize>,
    /// The way back that a wait follows to its step.
    pub back: Option<Each>,
}

impl Place {
    /// Finds the place after the last entry of a log.
    pub fn of(log: &[Entry], pipeline: &Pipeline) -> Self {
        let log = since_continued(log);
        let place = |moment, step| Self {
            moment,
            step,
            back: None,
        };
        let Some((last, before)) = log.split_last() else {
            return place(Moment::Start, None);
        };
        match &last.event {
            Event::Started | Event::Continued => place(Moment::Start, None),
            Event::Waited { millis, step, .. } => {
                let asked = last_request(before);
                // The log of an older collector does not say the step.
                let step = step.map(usize::from).or(asked);
                let length = SignedDuration::from_millis(i64::try_from(*millis).unwrap_or(0));
                Self {
                    moment: Moment::Waiting {
                        from: last.at,
                        until: last.at.checked_add(length).unwrap_or(last.at),
                    },
                    step,
                    back: step.and_then(|step| way_back(before, step, pipeline)),
                }
            }
            Event::Request { step, .. } => place(Moment::Working, Some(usize::from(*step))),
            Event::Answer { .. } | Event::Skipped { .. } | Event::Refused { .. } => {
                place(Moment::Working, last_request(before))
            }
            Event::Saved { .. } | Event::Accepted => {
                let save = pipeline
                    .steps
                    .iter()
                    .position(|step| step.kind == StepKind::Save);
                place(Moment::Working, save)
            }
            Event::Checked { .. } => {
                let check = pipeline
                    .steps
                    .iter()
                    .position(|step| step.kind == StepKind::Check);
                place(Moment::Working, check)
            }
            Event::ReviewAsked => place(Moment::Review, None),
            Event::Stopped { .. } => Self {
                moment: Moment::Stopped,
                back: None,
                ..Self::of(before, pipeline)
            },
            Event::Finished => place(Moment::Finished, None),
        }
    }

    /// Tells whether the run did a step already, since the last time that it went back.
    pub fn has_passed(self, step: usize) -> bool {
        match self.moment {
            Moment::Start => false,
            Moment::Review | Moment::Finished => true,
            Moment::Waiting { .. } if self.back.is_some() => true,
            Moment::Working | Moment::Waiting { .. } | Moment::Stopped => {
                self.step.is_some_and(|now| step < now)
            }
        }
    }

    /// The part of the wait that is over, from 0 to 1.
    pub fn waited(self, now: Timestamp) -> Option<f32> {
        let Moment::Waiting { from, until } = self.moment else {
            return None;
        };
        let all = until.duration_since(from).as_secs_f32();
        if all <= 0.0 {
            return Some(1.0);
        }
        Some((now.duration_since(from).as_secs_f32() / all).clamp(0.0, 1.0))
    }

    /// The time until the end of a wait, such as `0:42`.
    pub fn countdown(self, now: Timestamp) -> Option<String> {
        let Moment::Waiting { from, until } = self.moment else {
            return None;
        };
        (until.duration_since(from) >= READABLE).then(|| clock(until.duration_since(now)))
    }
}

/// The step of the last request.
fn last_request(log: &[Entry]) -> Option<usize> {
    log.iter().rev().find_map(|entry| match entry.event {
        Event::Request { step, .. } => Some(usize::from(step)),
        _ => None,
    })
}

/// The way back that leads to a step, if the run comes from a later one.
fn way_back(before: &[Entry], step: usize, pipeline: &Pipeline) -> Option<Each> {
    let each = pipeline.steps.get(step)?.each;
    let first = pipeline.steps.iter().position(|step| step.each == each)?;
    // Nothing repeats a session on purpose, so it has no way back.
    if each == Each::Session || step != first {
        return None;
    }
    let asked = last_request(before)?;
    let report_ended = before
        .iter()
        .rev()
        .take_while(|entry| !matches!(entry.event, Event::Request { .. }))
        .any(|entry| matches!(entry.event, Event::Saved { .. } | Event::Skipped { .. }));
    (asked > step || (asked == step && report_ended)).then_some(each)
}

/// A time that goes down, in minutes and seconds.
fn clock(left: SignedDuration) -> String {
    // It shows zero only at the end.
    let left = (left.as_millis().max(0) + 999) / 1000;
    format!("{}:{:02}", left / 60, left % 60)
}

/// The pause of a source after it refused us, as a button shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pause {
    /// The time that is left, such as `19:42`.
    pub left: String,
    /// The part that is over, from 0 to 1.
    pub passed: f32,
}

impl Pause {
    /// The pause of now, if there is one.
    pub fn of(source: &Source, now: Timestamp) -> Option<Self> {
        let until = source.pipeline.paused_until(&source.refusals, now)?;
        Self::until(&source.pipeline, until, now)
    }

    /// The pause that ends at `until`, if it is not over.
    pub fn until(pipeline: &Pipeline, until: Timestamp, now: Timestamp) -> Option<Self> {
        let left = until.duration_since(now);
        let all = pipeline.after_refusal.as_f64();
        (left > SignedDuration::ZERO && all > 0.0).then(|| Self {
            left: clock(left),
            // The numbers are small, and the result is a part of a drawing.
            #[allow(clippy::cast_possible_truncation)]
            passed: (1.0 - left.as_secs_f64() / all).clamp(0.0, 1.0) as f32,
        })
    }

    /// What the button shows. `why` is its tooltip.
    pub fn status(self, why: &'static str) -> Status {
        Status::Paused {
            left: self.left.into(),
            passed: self.passed,
            why,
        }
    }
}

/// A position in some repeated work, such as the second of four.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lap {
    pub number: u32,
    pub of: u32,
}

/// The reports of a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Count {
    /// The ones that the run ended before a person continued it. The groups of the plan do not have them.
    pub earlier: u32,
    /// All of them.
    pub all: u32,
    /// The saved ones.
    pub saved: u32,
    /// The documents that were not a report.
    pub skipped: u32,
    /// The last one waits for a review, so the run is still at it.
    pub in_review: bool,
}

impl Count {
    pub fn of(run: &Run, log: &[Entry]) -> Self {
        let skipped = log
            .iter()
            .filter(|entry| matches!(entry.event, Event::Skipped { .. }))
            .count();
        Self {
            earlier: run.plan.earlier,
            all: run.plan.all(),
            saved: run.saved,
            skipped: u32::try_from(skipped).unwrap_or(u32::MAX),
            in_review: run.state == RunState::Review,
        }
    }

    /// The ones that the run does not need to ask for again.
    pub fn ended(&self) -> u32 {
        self.saved.saturating_add(self.skipped).min(self.all)
    }

    /// The position of the report of now, from zero. After the last one, it is the number of reports.
    pub fn now(&self) -> u32 {
        self.ended().saturating_sub(u32::from(self.in_review))
    }

    pub fn left(&self) -> u32 {
        self.all - self.ended()
    }

    /// The report of its group, and the group, where the run is now. A plan of an older collector has no groups.
    pub fn laps(&self, groups: &[u32]) -> Option<(Lap, Lap)> {
        let mut ended = self.now().saturating_sub(self.earlier);
        let mut number = 0;
        let mut reports = None;
        for size in groups.iter().copied().filter(|size| *size > 0) {
            number += 1;
            reports = Some(Lap {
                number: (ended + 1).min(size),
                of: size,
            });
            if ended < size {
                break;
            }
            ended -= size;
        }
        let all = groups.iter().filter(|size| **size > 0).count();
        let groups = Lap {
            number,
            of: u32::try_from(all).unwrap_or(u32::MAX),
        };
        reports.map(|reports| (reports, groups))
    }

    /// The reports that are left in each group. The first one is the group of now.
    pub fn groups_left(&self, groups: &[u32]) -> Vec<u32> {
        let mut ended = self.ended().saturating_sub(self.earlier);
        groups
            .iter()
            .filter_map(|size| {
                let here = ended.min(*size);
                ended -= here;
                (here < *size).then(|| size - here)
            })
            .collect()
    }
}

/// Returns the entries since a person continued the run the last time, or all of them.
fn since_continued(log: &[Entry]) -> &[Entry] {
    let from = log
        .iter()
        .rposition(|entry| entry.event == Event::Continued)
        .unwrap_or(0);
    &log[from..]
}

/// Returns the seconds from a moment to a later one.
#[allow(clippy::cast_precision_loss)]
pub fn seconds_between(from: Timestamp, to: Timestamp) -> f64 {
    (to.as_second() - from.as_second()).max(0) as f64
}

/// Returns the seconds that a run worked. The time between a stop and its continuation does not count. Without the
/// log, it is the time from the start to the end.
pub fn worked(run: &Run, log: &[Entry], now: Timestamp) -> f64 {
    let end = run.ended.unwrap_or(now);
    if log.is_empty() {
        return seconds_between(run.started, end);
    }
    let mut seconds = 0.0;
    let mut begun = None;
    for entry in log {
        match entry.event {
            Event::Started | Event::Continued => begun = Some(entry.at),
            Event::Stopped { .. } | Event::Finished => {
                if let Some(from) = begun.take() {
                    seconds += seconds_between(from, entry.at);
                }
            }
            _ => {}
        }
    }
    seconds + begun.map_or(0.0, |from| seconds_between(from, end))
}

/// How far a run is with one report, as its mark in the progress shows it. The parts go from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Advance {
    /// The position of the report, from zero.
    pub report: u32,
    /// The part that is done.
    pub done: f32,
    /// Where the step that stopped the run ends. It starts at `done`.
    pub stopped: Option<f32>,
}

impl Advance {
    /// Finds how far the run is with the report of now. `pipeline` has only the steps of a run. A finished run has
    /// no report of now, and neither has one that a person stopped between two reports.
    pub fn of(
        run: &Run,
        count: &Count,
        log: &[Entry],
        pipeline: &Pipeline,
        now: Timestamp,
    ) -> Option<Self> {
        let at = |report, done, stopped| {
            Some(Self {
                report,
                done,
                stopped,
            })
        };
        let stop = match run.state {
            RunState::Finished => return None,
            RunState::Review => return at(count.now(), 1.0, None),
            RunState::Stopped { reason } => Some(reason),
            RunState::Requesting
            | RunState::Waiting { .. }
            | RunState::Resting { .. }
            | RunState::Refused { .. } => None,
        };
        let begun = log
            .iter()
            .rposition(|entry| {
                matches!(
                    entry.event,
                    Event::Saved { .. }
                        | Event::Skipped { .. }
                        | Event::Continued
                        | Event::Refused { .. }
                )
            })
            .map_or(0, |ended| ended + 1);
        let first = log[begun..].iter().find_map(|entry| match entry.event {
            Event::Request { step, .. } => Some(usize::from(step)),
            Event::Waited { step, .. } => step.map(usize::from),
            _ => None,
        });
        let place = Place::of(log, pipeline);
        let (first, step) = match (first, place.step, stop) {
            (Some(first), Some(step), _) => (first, step),
            (_, _, None) => return at(count.now(), 0.0, None),
            (_, _, Some(StopReason::Person)) => return None,
            // The run could not even start with the next report.
            (_, _, Some(_)) => (0, 0),
        };
        if count.now() >= count.all {
            return None;
        }
        // The steps on this computer take no time, so only the requests count, with their waits.
        let length = |until: usize| {
            pipeline
                .steps
                .iter()
                .take(until)
                .skip(first)
                .filter(|step| step.kind.is_request())
                .map(|step| f64::from(step.wait_times.max(1)))
                .sum::<f64>()
        };
        let all = length(pipeline.steps.len());
        // The result is a part of a drawing.
        #[allow(clippy::cast_possible_truncation)]
        let part = |length: f64| {
            if all > 0.0 {
                (length / all).clamp(0.0, 1.0) as f32
            } else {
                0.0
            }
        };
        let (before, after) = (part(length(step)), part(length(step + 1)));
        if stop.is_some() {
            return at(count.now(), before, Some(after));
        }
        // The wait of a step is before it.
        let waited = place.waited(now).unwrap_or(1.0);
        at(count.now(), before + (after - before) * waited, None)
    }
}

/// The pipeline with only the steps that a run does. Another program does the other ones, after it.
pub fn of_a_run(pipeline: &Pipeline) -> Pipeline {
    let mut pipeline = pipeline.clone();
    pipeline.steps.retain(|step| !step.elsewhere);
    pipeline
}

#[cfg(test)]
mod tests {
    use scriptorium_protocol::Check;

    use super::*;
    use crate::samples;

    /// Open, search, page, file and save.
    fn pipeline() -> Pipeline {
        let mut pipeline = samples::catalog().sources[0].pipeline.clone();
        let step = pipeline.steps[0].clone();
        pipeline.steps = [
            (StepKind::Open, Each::Session),
            (StepKind::Search, Each::Group),
            (StepKind::Page, Each::Report),
            (StepKind::File, Each::Report),
            (StepKind::Save, Each::Report),
        ]
        .map(|(kind, each)| {
            let mut step = step.clone();
            step.kind = kind;
            step.each = each;
            step
        })
        .into();
        pipeline
    }

    fn log(events: &[Event]) -> Vec<Entry> {
        (1..)
            .zip(events)
            .map(|(number, event)| Entry {
                number,
                at: Timestamp::UNIX_EPOCH,
                target: None,
                event: event.clone(),
            })
            .collect()
    }

    fn place(events: &[Event]) -> Place {
        Place::of(&log(events), &pipeline())
    }

    #[test]
    fn a_run_checks_a_report_and_goes_back_for_the_next_one() {
        let mut pipeline = pipeline();
        let mut step = pipeline.steps[0].clone();
        step.kind = StepKind::Check;
        step.each = Each::Report;
        pipeline.steps.push(step.clone());
        step.elsewhere = true;
        pipeline.steps.push(step);
        // Another program does the last one, so it is not in the diagram of a run.
        let of_run = of_a_run(&pipeline);
        assert_eq!(of_run.steps.len(), 6);
        let saved = Event::Saved {
            path: String::new(),
            bytes: 1,
            checksum: String::new(),
        };
        let checked = Event::Checked {
            check: Check::Done {
                passed: 3,
                failed: 1,
                changed: 0,
            },
        };
        let wait = Event::Waited {
            millis: 1000,
            rest: false,
            step: Some(2),
        };
        let place = |events: &[Event]| Place::of(&log(events), &of_run);
        let now = place(&[ask(3), saved.clone(), checked.clone()]);
        assert_eq!((now.moment, now.step), (Moment::Working, Some(5)));
        assert_eq!(
            place(&[ask(3), saved, checked, wait]).back,
            Some(Each::Report)
        );
    }

    fn ask(step: u16) -> Event {
        Event::Request {
            step,
            address: String::new(),
        }
    }

    fn wait(step: impl Into<Option<u16>>) -> Event {
        Event::Waited {
            millis: 40_000,
            rest: false,
            step: step.into(),
        }
    }

    fn saved() -> Event {
        Event::Saved {
            path: String::new(),
            bytes: 1,
            checksum: String::new(),
        }
    }

    #[test]
    fn a_wait_goes_forward_or_back_to_its_step() {
        let next = place(&[Event::Started, ask(1), wait(2)]);
        assert_eq!((next.step, next.back), (Some(2), None));
        assert!(next.has_passed(1) && !next.has_passed(2));
        let report = place(&[ask(3), saved(), wait(2)]);
        assert_eq!((report.step, report.back), (Some(2), Some(Each::Report)));
        assert!(report.has_passed(4));
        let group = place(&[ask(3), saved(), wait(1)]);
        assert_eq!((group.step, group.back), (Some(1), Some(Each::Group)));
        // A new session starts at the first step, and no line goes back there.
        let session = place(&[ask(3), saved(), wait(0)]);
        assert_eq!((session.step, session.back), (Some(0), None));
        // The first wait of a run comes from nowhere.
        assert_eq!(place(&[Event::Started, wait(1)]).back, None);
    }

    #[test]
    fn a_document_that_is_not_a_report_also_goes_back() {
        let skipped = Event::Skipped {
            kind: String::new(),
        };
        assert_eq!(place(&[ask(2), skipped, wait(2)]).back, Some(Each::Report));
        // A step with several requests stays where it is.
        assert_eq!(place(&[ask(2), wait(2)]).back, None);
        assert_eq!(place(&[ask(3), saved(), wait(3)]).back, None);
    }

    #[test]
    fn a_stop_stays_at_its_step() {
        let stopped = Event::Stopped {
            reason: StopReason::Refused,
            detail: None,
        };
        let asked = place(&[ask(2), stopped.clone()]);
        assert_eq!((asked.moment, asked.step), (Moment::Stopped, Some(2)));
        let waited = place(&[ask(2), wait(3), stopped.clone()]);
        assert_eq!((waited.moment, waited.step), (Moment::Stopped, Some(3)));
        // An older log does not say the next step.
        assert_eq!(place(&[ask(2), wait(None), stopped]).step, Some(2));
    }

    #[test]
    fn a_wait_counts_down() {
        let place = place(&[ask(1), wait(2)]);
        let at = |seconds| Timestamp::from_second(seconds).unwrap();
        assert_eq!(place.waited(at(10)), Some(0.25));
        assert_eq!(place.waited(at(50)), Some(1.0));
        assert_eq!(place.countdown(at(10)).as_deref(), Some("0:30"));
        assert_eq!(place.countdown(at(50)).as_deref(), Some("0:00"));
        assert_eq!(clock(SignedDuration::from_millis(754_001)), "12:35");
    }

    #[test]
    fn the_count_knows_the_report_and_the_group_of_now() {
        let count = |saved, skipped| Count {
            earlier: 0,
            all: 5,
            saved,
            skipped,
            in_review: false,
        };
        let laps = |count: Count| {
            let (report, group) = count.laps(&[2, 3]).unwrap();
            ((report.number, report.of), (group.number, group.of))
        };
        assert_eq!(laps(count(0, 0)), ((1, 2), (1, 2)));
        assert_eq!(laps(count(1, 1)), ((1, 3), (2, 2)));
        assert_eq!(laps(count(5, 0)), ((3, 3), (2, 2)));
        let in_review = Count {
            in_review: true,
            ..count(2, 0)
        };
        assert_eq!((in_review.now(), in_review.left()), (1, 3));
        assert_eq!(laps(in_review), ((2, 2), (1, 2)));
        assert_eq!(count(1, 1).left(), 3);
        assert_eq!(count(3, 0).groups_left(&[2, 3]), [2]);
        assert_eq!(count(1, 0).laps(&[]), None);
    }

    #[test]
    fn a_continued_run_counts_what_it_ended_before() {
        // Four reports ended before the person continued. The plan has the groups of the six that were left.
        let count = Count {
            earlier: 4,
            all: 10,
            saved: 5,
            skipped: 0,
            in_review: false,
        };
        let (report, group) = count.laps(&[2, 4]).unwrap();
        assert_eq!((report.number, report.of), (2, 2));
        assert_eq!((group.number, group.of), (1, 2));
        assert_eq!((count.left(), count.groups_left(&[2, 4])), (5, vec![1, 4]));
    }

    #[test]
    fn the_time_of_a_run_has_no_time_between_a_stop_and_its_continuation() {
        let at = |second| Timestamp::from_second(second).unwrap();
        let mut entries = log(&[
            Event::Started,
            Event::Stopped {
                reason: scriptorium_protocol::StopReason::Interrupted,
                detail: None,
            },
            Event::Continued,
        ]);
        for (entry, second) in entries.iter_mut().zip([0, 100, 5000]) {
            entry.at = at(second);
        }
        let run = samples::run(1, RunState::Requesting);
        assert!((worked(&run, &entries, at(5050)) - 150.0).abs() < f64::EPSILON);
        // The place in the pipeline starts again where the person continued.
        assert_eq!(since_continued(&entries).len(), 1);
    }

    #[test]
    fn the_mark_of_a_report_grows_with_its_steps() {
        let mut pipeline = pipeline();
        for step in &mut pipeline.steps {
            step.wait_times = 1;
        }
        let at = |state: RunState, saved: u32, events: &[Event], seconds: i64| {
            let run = Run {
                saved,
                ..samples::run(1, state)
            };
            let log = log(events);
            let now = Timestamp::from_second(seconds).unwrap();
            Advance::of(&run, &Count::of(&run, &log), &log, &pipeline, now)
                .map(|advance| (advance.report, advance.done, advance.stopped))
        };
        let works = RunState::Requesting;
        assert_eq!(
            at(works.clone(), 0, &[Event::Started], 0),
            Some((0, 0.0, None))
        );
        // Four requests, and half of the wait for the second one is over.
        let waits = [ask(0), wait(1)];
        assert_eq!(at(works.clone(), 0, &waits, 20), Some((0, 0.375, None)));
        assert_eq!(
            at(works.clone(), 0, &[ask(0), wait(1), ask(1)], 0),
            Some((0, 0.5, None))
        );
        // After a refusal, the report starts again at the first step of a session, and its mark starts empty.
        let again = [
            ask(0),
            wait(1),
            ask(1),
            Event::Refused { detail: None },
            wait(0),
        ];
        let refused = RunState::Refused {
            until: Timestamp::from_second(40).unwrap(),
        };
        assert_eq!(at(refused, 0, &again, 0), Some((0, 0.0, None)));
        // The next report of a group starts at its page, and its mark starts empty.
        let next = [ask(3), saved(), wait(2)];
        assert_eq!(at(works.clone(), 1, &next, 0), Some((1, 0.0, None)));
        assert_eq!(at(works, 1, &next, 20), Some((1, 0.25, None)));
        assert_eq!(at(RunState::Review, 1, &next[..2], 0), Some((0, 1.0, None)));
        assert_eq!(at(RunState::Finished, 3, &next[..2], 0), None);
    }

    #[test]
    fn a_stop_marks_only_its_step() {
        let mut pipeline = pipeline();
        for step in &mut pipeline.steps {
            step.wait_times = 1;
        }
        let at = |reason, events: &[Event]| {
            let run = samples::run(1, RunState::Stopped { reason });
            let mut events = events.to_vec();
            events.push(Event::Stopped {
                reason,
                detail: None,
            });
            let log = log(&events);
            let now = Timestamp::UNIX_EPOCH;
            Advance::of(&run, &Count::of(&run, &log), &log, &pipeline, now)
                .map(|advance| (advance.done, advance.stopped))
        };
        let refused = at(StopReason::Refused, &[ask(0), wait(1), ask(1)]);
        assert_eq!(refused, Some((0.25, Some(0.5))));
        // Between two reports, only a problem has a mark.
        assert_eq!(at(StopReason::Person, &[ask(3), saved()]), None);
        assert_eq!(
            at(StopReason::Disk, &[ask(3), saved()]),
            Some((0.0, Some(0.25)))
        );
    }

    #[test]
    fn a_pause_counts_down_from_the_newest_refusal() {
        let at = |seconds: i64| Timestamp::UNIX_EPOCH + SignedDuration::from_secs(seconds);
        let mut source = samples::catalog().sources[0].clone();
        assert_eq!(Pause::of(&source, at(0)), None);
        // The pause of the samples is 20 seconds.
        source.refusals = vec![at(100), at(40)];
        let pause =
            |seconds| Pause::of(&source, at(seconds)).map(|pause| (pause.left, pause.passed));
        assert_eq!(pause(100), Some(("0:20".to_owned(), 0.0)));
        assert_eq!(pause(115), Some(("0:05".to_owned(), 0.75)));
        assert_eq!(pause(120), None);
    }
}
