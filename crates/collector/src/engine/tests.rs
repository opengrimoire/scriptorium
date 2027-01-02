//! Runs with an invented source, an invented clock and an invented power cut.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs;
use std::rc::Rc;

use jiff::ToSpan;
use scriptorium_protocol::{Check, Order, Practice, Run};

use super::*;
use crate::files::count_parts;
use crate::numbers::place;
use crate::plan::{find_source, prepare};
use crate::practice::{self, PracticeScript, SOURCE};
use crate::records::Listing;
use crate::recovery::recover;

/// A clock that only moves when the run waits.
type Clock = Rc<Cell<Timestamp>>;

struct TestWorld {
    clock: Clock,
    /// Lasting changes until the power goes off.
    power: Option<u32>,
    /// What a person does while the run waits.
    person: Box<dyn FnMut()>,
}

impl World for TestWorld {
    fn now(&self) -> Timestamp {
        self.clock.get()
    }

    fn sleep(&mut self, time: Duration) {
        self.clock.set(self.clock.get().checked_add(time).unwrap());
        (self.person)();
    }

    fn random(&mut self, wait: Wait) -> Result<u32> {
        Ok(wait.from.as_millis())
    }

    fn has_power(&mut self) -> bool {
        match &mut self.power {
            None => true,
            Some(0) => false,
            Some(left) => {
                *left -= 1;
                true
            }
        }
    }
}

/// Remembers when each request went out, and refuses the requests that a test chooses.
struct Spy {
    script: PracticeScript,
    clock: Clock,
    sent: Rc<Cell<Vec<Timestamp>>>,
    refused: Vec<u32>,
    passes: bool,
    /// The seconds of wait that a refusal asks for.
    later: Option<u64>,
    /// Requests for the page of a report.
    pages: u32,
}

impl Script for Spy {
    fn address(&mut self, call: &Call<'_>) -> Result<Option<String>> {
        self.script.address(call)
    }

    fn ask(&mut self, call: &Call<'_>, address: &str) -> Reaction {
        let mut sent = self.sent.take();
        sent.push(self.clock.get());
        self.sent.set(sent);
        if call.step == StepKind::Page {
            self.pages += 1;
            if self.refused.contains(&self.pages) {
                return Reaction {
                    status: Some(403),
                    content: b"No.".to_vec(),
                    passes: self.passes,
                    later: self.later,
                    problem: Some(Problem {
                        reason: StopReason::Refused,
                        detail: "the source refused".to_owned(),
                    }),
                    ..Reaction::default()
                };
            }
        }
        self.script.ask(call, address)
    }
}

struct Setup {
    _folder: tempfile::TempDir,
    folders: Folders,
    settings: Settings,
    clock: Clock,
    sent: Rc<Cell<Vec<Timestamp>>>,
    /// Requests for the page of a report that the source refuses, from 1.
    refused: Vec<u32>,
    /// Whether these refusals can end by themselves.
    passes: bool,
    /// The seconds of wait that a refusal asks for.
    later: Option<u64>,
}

impl Setup {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let folders = Folders::new(folder.path(), folder.path(), true);
        practice::seed(&mut Records::open(&folders.records()).unwrap()).unwrap();
        Self {
            _folder: folder,
            folders,
            settings: Settings {
                keep_free_megabytes: 0,
                ..Settings::default()
            },
            clock: Rc::new(Cell::new("2026-12-25T12:00:00Z".parse().unwrap())),
            sent: Rc::default(),
            refused: Vec::new(),
            passes: true,
            later: None,
        }
    }

    fn records(&self) -> Records {
        Records::open(&self.folders.records()).unwrap()
    }

    fn order(&self, quarters: &[&str], practice: Practice) -> Order {
        Order {
            source: SOURCE.to_owned(),
            targets: ["ALFA", "BETA"]
                .into_iter()
                .flat_map(|company| {
                    quarters.iter().map(move |quarter| Target {
                        company: company.to_owned(),
                        quarter: quarter.parse().unwrap(),
                    })
                })
                .collect(),
            wait: find_source(true, SOURCE).unwrap().pipeline.wait,
            review: false,
            later_versions: false,
            finds: Vec::new(),
            continues: None,
            practice: Some(practice),
        }
    }

    /// Adds a report that a company sent again. Returns its identifier.
    fn add_later_version(&self, company: &str, quarter: &str) -> String {
        let mut records = self.records();
        let first = records
            .listings(SOURCE)
            .unwrap()
            .into_iter()
            .find(|listing| listing.report == format!("{company}-{quarter}"))
            .unwrap();
        let report = format!("{}-again", first.report);
        let later = Listing {
            report: report.clone(),
            rank: 2,
            ..first
        };
        records.add_listings(SOURCE, &[later]).unwrap();
        report
    }

    fn run(&self, order: Order, power: Option<u32>, person: Box<dyn FnMut()>) -> Run {
        let mut records = self.records();
        let now = self.clock.get();
        let prepared = prepare(&self.folders, &self.settings, &records, order, now).unwrap();
        assert_eq!(prepared.plan.blocked, None);
        let run = records.start_run(&prepared.plan, now).unwrap();
        let practice = prepared.plan.order.practice.unwrap();
        let script = PracticeScript::new(practice, prepared.plan.work.reports).without_delay();
        Engine {
            world: &mut TestWorld {
                clock: self.clock.clone(),
                power,
                person,
            },
            script: &mut Spy {
                script,
                refused: self.refused.clone(),
                passes: self.passes,
                later: self.later,
                pages: 0,
                clock: self.clock.clone(),
                sent: self.sent.clone(),
            },
            records: &mut records,
            folders: &self.folders,
            settings: &self.settings,
            prepared: &prepared,
            run,
            memory: Memory::default(),
        }
        .work()
        .unwrap();
        records.run(run).unwrap()
    }

    /// Tells something to the newest run each time that it is in review.
    fn person(&self, commands: &'static [Command]) -> Box<dyn FnMut()> {
        let mut records = self.records();
        let mut commands = commands.iter();
        Box::new(move || {
            let run = records.runs().unwrap().remove(0);
            if run.state == RunState::Review
                && let Some(command) = commands.next()
            {
                records.tell(run.id, *command, run.started).unwrap();
            }
        })
    }
}

const ALWAYS: Option<u32> = None;
const THREADS: usize = 4;

fn nobody() -> Box<dyn FnMut()> {
    Box::new(|| ())
}

#[test]
fn a_run_takes_the_time_that_its_plan_says() {
    let setup = Setup::new();
    let start = setup.clock.get();
    let order = setup.order(
        &[
            "2023-Q1", "2023-Q2", "2024-Q1", "2024-Q2", "2025-Q1", "2025-Q2",
        ],
        Practice::Good,
    );
    let pipeline = find_source(true, SOURCE).unwrap().pipeline;
    let run = setup.run(order, ALWAYS, nobody());
    assert_eq!(run.state, RunState::Finished);
    assert_eq!((run.plan.work.groups, run.plan.work.reports), (6, 12));
    let estimate = run.plan.estimate(&pipeline);
    assert_eq!(run.requests, estimate.requests);
    assert_eq!(run.saved, 12);
    assert!(estimate.rests > 0);
    let sent = setup.sent.take();
    // Two sessions, six searches, and two requests for each report.
    assert_eq!(sent.len(), 32);
    // Nothing went out before the first request, so it does not wait.
    let first_wait = 1.0;
    let took = setup.clock.get().duration_since(start).as_secs_f64();
    assert!((took - (estimate.shortest - first_wait)).abs() < 1e-6);
    for pair in sent.windows(2) {
        assert!(pair[1].duration_since(pair[0]).as_secs() >= 1);
    }
}

#[test]
fn a_problem_stops_the_run_and_what_is_saved_stays() {
    for (practice, reason) in [
        (Practice::Refusal, StopReason::Refused),
        (Practice::Unexpected, StopReason::Unexpected),
    ] {
        let setup = Setup::new();
        let run = setup.run(
            setup.order(&["2025-Q1", "2025-Q2"], practice),
            ALWAYS,
            nobody(),
        );
        assert_eq!(run.state, RunState::Stopped { reason });
        // After the first refusal, the run opens the site, searches and asks for the page one time more.
        let (requests, refusals) = match reason {
            StopReason::Refused => (8, 2),
            _ => (5, 0),
        };
        assert_eq!(
            (run.saved, run.requests),
            (1, requests),
            "no request after it"
        );
        for stop in ["1", "1-2"].into_iter().take(refusals.max(1)) {
            let kept = setup.folders.unexpected().join(SOURCE).join(stop);
            assert!(
                std::fs::metadata(kept.join("answer")).unwrap().len() > 0,
                "each answer stays"
            );
        }
        let records = setup.records();
        assert_eq!(records.refusals(SOURCE).unwrap().len(), refusals);
        assert_eq!(records.originals(SOURCE).unwrap().len(), 1);
        let last = records.log(run.id, 0).unwrap().pop().unwrap();
        assert!(matches!(
            last.event,
            Event::Stopped {
                detail: Some(_),
                ..
            }
        ));
    }
}

#[test]
fn a_run_with_reviews_waits_for_a_person() {
    let setup = Setup::new();
    let mut order = setup.order(&["2025-Q1", "2025-Q2"], Practice::Good);
    order.review = true;
    let person = setup.person(&[Command::Accept, Command::Stop]);
    let run = setup.run(order.clone(), ALWAYS, person);
    let reason = StopReason::Person;
    assert_eq!(run.state, RunState::Stopped { reason });
    assert_eq!(run.saved, 2);
    order.continues = Some(run.id);
    let person = setup.person(&[Command::Accept]);
    let run = setup.run(order, ALWAYS, person);
    assert_eq!(run.state, RunState::Finished);
    assert_eq!((run.saved, run.plan.already_here), (2, 2));
}

/// The kinds of the requests of a run in their order, with an R for each rest.
fn story(setup: &Setup, run: &Run) -> String {
    let steps = find_source(true, SOURCE).unwrap().pipeline.steps;
    let log = setup.records().log(run.id, 0).unwrap();
    log.into_iter()
        .filter_map(|entry| match entry.event {
            Event::Request { step, .. } => Some(match steps[usize::from(step)].kind {
                StepKind::Open => 'O',
                StepKind::Search => 'S',
                StepKind::Page => 'p',
                StepKind::File => 'f',
                other => panic!("{other:?} is not a request"),
            }),
            Event::Waited { rest: true, .. } => Some('R'),
            _ => None,
        })
        .collect()
}

#[test]
fn a_rest_comes_before_a_group_and_the_session_starts_again() {
    let setup = Setup::new();
    let quarters = [
        "2023-Q1", "2023-Q2", "2024-Q1", "2024-Q2", "2025-Q1", "2025-Q2",
    ];
    let run = setup.run(setup.order(&quarters, Practice::Good), ALWAYS, nobody());
    // The limit is 20 requests. The fourth group would end with 21.
    assert_eq!(story(&setup, &run), "OSpfpfSpfpfSpfpfROSpfpfSpfpfSpfpf");
}

#[test]
fn a_wait_says_the_step_that_comes_after_it() {
    let setup = Setup::new();
    let quarters = [
        "2023-Q1", "2023-Q2", "2024-Q1", "2024-Q2", "2025-Q1", "2025-Q2",
    ];
    let run = setup.run(setup.order(&quarters, Practice::Good), ALWAYS, nobody());
    let mut expected = None;
    let mut waits = 0;
    for entry in setup.records().log(run.id, 0).unwrap() {
        match entry.event {
            Event::Waited { step, .. } => {
                assert!(step.is_some());
                // The usual wait comes after a rest, and both are for the same step.
                assert!(expected.is_none() || expected == step);
                expected = step;
                waits += 1;
            }
            Event::Request { step, .. } => {
                assert!(expected.is_none() || expected == Some(step));
                expected = None;
            }
            _ => {}
        }
    }
    assert!(waits > 0);
}

#[test]
fn a_long_review_starts_the_session_and_the_search_again() {
    for (seconds, expected) in [(30, "OSpfpf"), (90, "OSpfOSpf")] {
        let setup = Setup::new();
        let mut order = setup.order(&["2025-Q1", "2025-Q2"], Practice::Good);
        order.targets.truncate(2);
        order.review = true;
        let mut accept = setup.person(&[Command::Accept]);
        let records = setup.records();
        let clock = setup.clock.clone();
        let person = Box::new(move || {
            let run = records.runs().unwrap().remove(0);
            let asked = records.log(run.id, 0).unwrap().pop().unwrap().at;
            if clock.get().duration_since(asked).as_secs() >= seconds {
                accept();
            }
        });
        let run = setup.run(order, ALWAYS, person);
        assert_eq!(run.state, RunState::Finished);
        assert_eq!(story(&setup, &run), expected);
    }
}

#[test]
fn a_power_cut_at_any_moment_loses_nothing() {
    // The moments do not depend on each other, so several threads share them.
    let moments: u32 = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS)
            .map(|first| {
                scope.spawn(move || {
                    (first..)
                        .step_by(THREADS)
                        .map(|cut| u32::try_from(cut).unwrap())
                        .take_while(|cut| cut_power(*cut))
                        .count()
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| u32::try_from(thread.join().unwrap()).unwrap())
            .sum()
    });
    assert!(moments > 40, "only {moments} moments");
}

/// Cuts the power after a number of lasting changes. Returns false if the run ended before.
fn cut_power(cuts: u32) -> bool {
    const REPORTS: u32 = 5;
    let setup = Setup::new();
    let later = setup.add_later_version("ALFA", "2025-Q1");
    let order = Order {
        later_versions: true,
        finds: Vec::new(),
        ..setup.order(&["2025-Q1", "2025-Q2"], Practice::Good)
    };
    let run = setup.run(order.clone(), Some(cuts), nobody());
    if run.state == RunState::Finished {
        return false;
    }
    let mut records = setup.records();
    assert_eq!(
        recover(&setup.folders, &mut records, setup.clock.get()).unwrap(),
        1
    );
    assert_eq!(
        recover(&setup.folders, &mut records, setup.clock.get()).unwrap(),
        0
    );
    let run = records.run(run.id).unwrap();
    let reason = StopReason::Interrupted;
    assert_eq!(run.state, RunState::Stopped { reason });
    let sent = setup.sent.take();
    assert!(
        run.requests as usize >= sent.len(),
        "the log knows each request"
    );
    assert!(run.requests as usize <= sent.len() + 1);
    setup.sent.set(sent);

    let next = Order {
        continues: Some(run.id),
        ..order
    };
    // After the last file, only the end of the run was lost.
    let saved = if run.saved == REPORTS {
        0
    } else {
        let next = setup.run(next, ALWAYS, nobody());
        assert_eq!(next.state, RunState::Finished, "cut {cuts}");
        next.saved
    };
    assert_eq!(run.saved + saved, REPORTS, "no report twice, and none lost");
    let originals = records.originals(SOURCE).unwrap();
    let reports: BTreeSet<_> = originals.iter().map(|original| &original.report).collect();
    assert_eq!(reports.len(), REPORTS as usize);
    assert!(reports.contains(&later));
    for original in &originals {
        let path = full_path(&setup.folders, &original.path);
        assert_eq!(
            crate::files::sha256_of(&path).unwrap(),
            (original.checksum.clone(), original.bytes)
        );
    }
    assert!(count_parts(&setup.folders.originals()).unwrap() <= 1);
    for pair in setup.sent.take().windows(2) {
        let apart = pair[1].duration_since(pair[0]).as_secs();
        assert!(apart >= 1, "the wait also counts after a power cut");
    }
    true
}

#[test]
fn a_run_that_works_is_not_interrupted() {
    let setup = Setup::new();
    let mut records = setup.records();
    let order = setup.order(&["2025-Q1"], Practice::Good);
    let now = setup.clock.get();
    let plan = prepare(&setup.folders, &setup.settings, &records, order, now)
        .unwrap()
        .plan;
    records.start_run(&plan, now).unwrap();
    let lock = crate::recovery::lock(&setup.folders, SOURCE).unwrap();
    assert!(lock.is_some());
    let later = now.checked_add(1.hour()).unwrap();
    assert_eq!(recover(&setup.folders, &mut records, later).unwrap(), 0);
    drop(lock);
    assert_eq!(recover(&setup.folders, &mut records, later).unwrap(), 1);
}

/// Returns the check of each report of a company that the log of the newest run has.
fn checked(setup: &Setup, company: &str) -> Vec<(String, u32, u32)> {
    let records = setup.records();
    let run = records.runs().unwrap().remove(0).id;
    records
        .log(run, 0)
        .unwrap()
        .into_iter()
        .filter_map(|entry| match (entry.event, entry.target) {
            (
                Event::Checked {
                    check: Check::Done { passed, failed, .. },
                },
                Some(target),
            ) if target.company == company => Some((target.quarter.to_string(), passed, failed)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_run_checks_each_report_and_goes_on_when_one_fails() {
    let setup = Setup::new();
    let order = setup.order(&["2024-Q4", "2025-Q1", "2025-Q2"], Practice::Good);
    let run = setup.run(order, ALWAYS, nobody());
    assert_eq!(run.state, RunState::Finished);
    // The newest report comes first, so each one has nothing to be compared with yet. One has the invented mistake.
    let found = |quarter: &str, passed, failed| (quarter.to_owned(), passed, failed);
    assert_eq!(
        checked(&setup, "ALFA"),
        [
            found("2025-Q2", 5, 0),
            found("2025-Q1", 4, 1),
            found("2024-Q4", 5, 0)
        ]
    );
    // At the end, all are compared. The report after the mistake has the right number, which is a change.
    let results: Vec<_> = setup
        .records()
        .checks(SOURCE)
        .unwrap()
        .into_iter()
        .filter(|checked| checked.report.starts_with("ALFA"))
        .map(|checked| (checked.report, checked.check))
        .collect();
    let done = |report: &str, passed, failed, changed| {
        let check = Check::Done {
            passed,
            failed,
            changed,
        };
        (report.to_owned(), check)
    };
    assert_eq!(
        results,
        [
            done("ALFA-2024-Q4", 5, 0, 0),
            done("ALFA-2025-Q1", 8, 1, 0),
            done("ALFA-2025-Q2", 8, 0, 1)
        ]
    );
    // The tables show where the mistake is.
    let mistake = setup.records().checks(SOURCE).unwrap();
    let mistake = mistake
        .iter()
        .find(|of| of.report == "ALFA-2025-Q1")
        .unwrap();
    let originals = setup.records().originals(SOURCE).unwrap();
    let original = originals.iter().find(|of| of.report == mistake.report);
    let content = fs::read(full_path(&setup.folders, &original.unwrap().path)).unwrap();
    let placed = place(
        mistake.findings[0].clone(),
        &practice::tables(&content).unwrap(),
    );
    assert_eq!(placed.cells.len(), 1);
}

#[test]
fn an_earlier_report_that_arrives_later_changes_the_result() {
    let setup = Setup::new();
    setup.run(setup.order(&["2025-Q2"], Practice::Good), ALWAYS, nobody());
    assert_eq!(checked(&setup, "ALFA"), [("2025-Q2".to_owned(), 5, 0)]);
    setup.run(setup.order(&["2025-Q1"], Practice::Good), ALWAYS, nobody());
    let mut records = setup.records();
    let results = records.checks(SOURCE).unwrap();
    let later = results
        .iter()
        .find(|checked| checked.report == "ALFA-2025-Q2")
        .unwrap();
    assert_eq!(
        later.check,
        Check::Done {
            passed: 8,
            failed: 0,
            changed: 1,
        }
    );
    assert_eq!(later.findings[0].tag, "Liabilities");
    assert_eq!(later.findings[0].earlier.as_deref(), Some("ALFA-2025-Q1"));

    // Nothing is old now, so nothing is read or written again. A missing file keeps its result.
    let definition = find_source(true, SOURCE).unwrap();
    fs::remove_dir_all(setup.folders.originals()).unwrap();
    check::renew(&setup.folders, &mut records, &definition, None).unwrap();
    assert_eq!(records.checks(SOURCE).unwrap(), results);
}

#[test]
fn a_file_that_cannot_be_read_does_not_stop_anything() {
    let setup = Setup::new();
    let order = setup.order(&["2024-Q3", "2024-Q4"], Practice::Good);
    setup.run(order, ALWAYS, nobody());
    let mut records = setup.records();
    let original = records.originals(SOURCE).unwrap().remove(0);
    fs::write(full_path(&setup.folders, &original.path), "{}").unwrap();
    // Without results, as in the records of an older version, all of them are read.
    records.forget_checks().unwrap();
    let definition = find_source(true, SOURCE).unwrap();
    check::renew(&setup.folders, &mut records, &definition, None).unwrap();
    let results = records.checks(SOURCE).unwrap();
    assert_eq!(results.len(), 4);
    let unread = results
        .iter()
        .filter(|checked| matches!(checked.check, Check::Unread { .. }))
        .map(|checked| checked.report.as_str());
    assert_eq!(unread.collect::<Vec<_>>(), [original.report]);
}

#[test]
fn only_a_stopped_run_continues_and_it_keeps_its_number_and_its_log() {
    let setup = Setup::new();
    let mut records = setup.records();
    let order = setup.order(&["2025-Q1"], Practice::Good);
    let now = setup.clock.get();
    let plan = prepare(&setup.folders, &setup.settings, &records, order, now)
        .unwrap()
        .plan;
    let run = records.start_run(&plan, now).unwrap();
    assert!(
        records.continue_run(run, &plan, now).is_err(),
        "the run still works"
    );
    let reason = StopReason::Interrupted;
    let stopped = Event::Stopped {
        reason,
        detail: None,
    };
    let state = RunState::Stopped { reason };
    records
        .note(run, now, None, &state, Some(&stopped))
        .unwrap();
    assert_eq!(records.ended_reports(run).unwrap(), 0);
    records.continue_run(run, &plan, now).unwrap();
    let continued = records.run(run).unwrap();
    assert_eq!(
        (continued.state, continued.ended),
        (RunState::Requesting, None)
    );
    let log: Vec<_> = records
        .log(run, 0)
        .unwrap()
        .into_iter()
        .map(|entry| entry.event)
        .collect();
    assert_eq!(log, [Event::Started, stopped, Event::Continued]);
    assert_eq!(records.runs().unwrap().len(), 1);
}

/// Returns the longest time between two requests, in milliseconds.
fn longest_quiet(setup: &Setup) -> i128 {
    let sent = setup.sent.take();
    sent.windows(2)
        .map(|pair| pair[1].duration_since(pair[0]).as_millis())
        .max()
        .unwrap()
}

#[test]
fn a_refusal_waits_a_long_time_and_the_run_asks_one_time_more() {
    let mut setup = Setup::new();
    setup.refused = vec![2];
    let order = setup.order(&["2025-Q1", "2025-Q2"], Practice::Good);
    let run = setup.run(order, ALWAYS, nobody());
    assert_eq!((&run.state, run.saved), (&RunState::Finished, 4));
    // After the wait, the session and the search start again, and the same report comes.
    assert_eq!(story(&setup, &run), "OSpfpROSpfSpfpf");
    let records = setup.records();
    assert_eq!(records.refusals(SOURCE).unwrap().len(), 1);
    let log = records.log(run.id, 0).unwrap();
    let refused = log
        .iter()
        .position(|entry| matches!(entry.event, Event::Refused { detail: Some(_) }))
        .unwrap();
    let wait = find_source(true, SOURCE).unwrap().pipeline.try_again;
    assert_eq!(
        log[refused + 1].event,
        Event::Waited {
            millis: u64::from(wait.from.as_millis()),
            rest: true,
            step: Some(0),
        }
    );
    assert!(longest_quiet(&setup) >= i128::from(wait.from.as_millis()));
}

#[test]
fn each_refusal_after_a_report_ended_has_its_wait() {
    let mut setup = Setup::new();
    // The second report, and the third one after the second try of the second one.
    setup.refused = vec![2, 4];
    let order = setup.order(&["2025-Q1", "2025-Q2"], Practice::Good);
    let run = setup.run(order, ALWAYS, nobody());
    assert_eq!((&run.state, run.saved), (&RunState::Finished, 4));
    assert_eq!(story(&setup, &run), "OSpfpROSpfSpROSpfpf");
    assert_eq!(setup.records().refusals(SOURCE).unwrap().len(), 2);
}

#[test]
fn a_refusal_that_does_not_pass_stops_the_run_at_once() {
    let mut setup = Setup::new();
    setup.refused = vec![2];
    setup.passes = false;
    let order = setup.order(&["2025-Q1", "2025-Q2"], Practice::Good);
    let run = setup.run(order, ALWAYS, nobody());
    let reason = StopReason::Refused;
    assert_eq!(run.state, RunState::Stopped { reason });
    assert_eq!((run.saved, run.requests), (1, 5), "no request after it");
    let wait = find_source(true, SOURCE).unwrap().pipeline.try_again;
    assert!(longest_quiet(&setup) < i128::from(wait.from.as_millis()));
}

#[test]
fn the_wait_after_a_refusal_is_not_shorter_than_the_one_that_the_source_asks_for() {
    let wait = find_source(true, SOURCE).unwrap().pipeline.try_again;
    let asked = u64::from(wait.to.as_millis()) / 1000;
    assert!(asked > u64::from(wait.from.as_millis()) / 1000);
    let mut setup = Setup::new();
    setup.refused = vec![2];
    setup.later = Some(asked);
    let order = setup.order(&["2025-Q1", "2025-Q2"], Practice::Good);
    let run = setup.run(order, ALWAYS, nobody());
    assert_eq!((&run.state, run.saved), (&RunState::Finished, 4));
    assert!(longest_quiet(&setup) >= i128::from(wait.to.as_millis()));
}

#[test]
fn a_refusal_that_asks_for_more_than_the_longest_wait_stops_the_run_at_once() {
    let wait = find_source(true, SOURCE).unwrap().pipeline.try_again;
    let mut setup = Setup::new();
    setup.refused = vec![2];
    setup.later = Some(u64::from(wait.to.as_millis()) / 1000 + 1);
    let order = setup.order(&["2025-Q1", "2025-Q2"], Practice::Good);
    let run = setup.run(order, ALWAYS, nobody());
    let reason = StopReason::Refused;
    assert_eq!(run.state, RunState::Stopped { reason });
    assert_eq!((run.saved, run.requests), (1, 5), "no request after it");
    assert!(longest_quiet(&setup) < i128::from(wait.from.as_millis()));
}

#[test]
fn a_person_can_stop_the_run_during_the_wait_after_a_refusal() {
    let mut setup = Setup::new();
    setup.refused = vec![2];
    let mut records = setup.records();
    let clock = setup.clock.clone();
    let mut seen = None;
    let person = Box::new(move || {
        let run = records.runs().unwrap().remove(0);
        if let RunState::Refused { until } = run.state
            && seen.is_none()
        {
            assert!(until > clock.get());
            seen = Some(until);
            records.tell(run.id, Command::Stop, run.started).unwrap();
        }
    });
    let order = setup.order(&["2025-Q1", "2025-Q2"], Practice::Good);
    let run = setup.run(order, ALWAYS, person);
    let reason = StopReason::Person;
    assert_eq!(run.state, RunState::Stopped { reason });
    assert_eq!((run.saved, run.requests), (1, 5), "no request after it");
    // The refusal stays in the records, so that no run starts too early.
    assert_eq!(setup.records().refusals(SOURCE).unwrap().len(), 1);
}
