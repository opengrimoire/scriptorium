//! The real program: an app asks over pipes, a run lives longer than its connection, and the power goes off.

// The helpers of a test stop it like the test itself does.
#![allow(clippy::expect_used)]

use std::io::{BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use scriptorium_protocol::{
    Ask, Blocked, FailureKind, Greeting, Line, Order, Plan, Practice, Problem, Question, Reply,
    ReportKey, Run, RunState, Seconds, StopReason, Target, VERSION, Wait, read_line,
};

/// Longest time of a run. The practice source waits up to 30 seconds after a refusal.
const PATIENCE: Duration = Duration::from_secs(90);

struct App {
    process: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    asked: u64,
}

impl App {
    fn start(folder: &Path) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_scriptorium-collector"))
            .args(["serve", "--practice"])
            .env("SCRIPTORIUM_DATA", folder)
            .env("SCRIPTORIUM_CONFIG", folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the collector");
        let input = process.stdin.take().expect("its input");
        let mut output = BufReader::new(process.stdout.take().expect("its output"));
        let line = read_line(&mut output).expect("a line").expect("a greeting");
        let greeting: Greeting = serde_json::from_str(&line).expect("a greeting");
        assert_eq!((greeting.protocol, greeting.practice), (VERSION, true));
        Self {
            process,
            input,
            output,
            asked: 0,
        }
    }

    fn ask(&mut self, ask: Ask) -> Reply {
        self.asked += 1;
        let question = Question {
            id: self.asked,
            ask,
        };
        let text = serde_json::to_string(&question).expect("JSON");
        writeln!(self.input, "{text}").expect("the collector listens");
        loop {
            let line = read_line(&mut self.output)
                .expect("a line")
                .expect("a line");
            if let Line::Answer { id, reply } = serde_json::from_str(&line).expect("an answer") {
                assert_eq!(id, self.asked);
                return *reply;
            }
        }
    }

    fn plan(&mut self, order: Order) -> Plan {
        match self.ask(Ask::Plan { order }) {
            Reply::Plan(plan) => plan,
            other => panic!("{other:?}"),
        }
    }

    fn newest(&mut self) -> Run {
        match self.ask(Ask::Runs) {
            Reply::Runs(mut runs) => runs.remove(0),
            other => panic!("{other:?}"),
        }
    }

    fn wait_for_end(&mut self) -> Run {
        let start = Instant::now();
        loop {
            let run = self.newest();
            if run.state.is_over() {
                return run;
            }
            assert!(start.elapsed() < PATIENCE, "{run:?}");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Ends the collector without a word, as a lost connection does.
    fn lose(mut self) {
        self.process.kill().expect("the collector ends");
        self.process.wait().expect("the collector ended");
    }

    /// The number of the first text of a report that its tables do not show whole.
    fn long_text(&mut self, report: &ReportKey) -> Option<usize> {
        let report = report.clone();
        let sections = match self.ask(Ask::Sections {
            report: report.clone(),
        }) {
            Reply::Sections(sections) => sections.sections,
            other => panic!("{other:?}"),
        };
        sections.into_iter().find_map(|section| {
            let ask = Ask::Table {
                report: report.clone(),
                role: section.role,
            };
            match self.ask(ask) {
                Reply::Table(table) => table
                    .rows
                    .into_iter()
                    .flat_map(|row| row.values)
                    .find_map(|value| value?.whole),
                other => panic!("{other:?}"),
            }
        })
    }
}

fn order(practice: Practice) -> Order {
    Order {
        source: "practice".to_owned(),
        targets: ["2025-Q2", "2025-Q3"]
            .map(|quarter| Target {
                company: "GAMA".to_owned(),
                quarter: quarter.parse().expect("a quarter"),
            })
            .to_vec(),
        wait: Wait {
            from: Seconds::whole(1),
            to: Seconds::whole(1),
        },
        review: false,
        later_versions: false,
        continues: None,
        practice: Some(practice),
    }
}

#[test]
fn a_run_lives_longer_than_its_connection() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut app = App::start(folder.path());
    let plan = app.plan(order(Practice::Good));
    assert_eq!(plan.blocked, None);
    let mut changed = plan.clone();
    changed.order.targets.pop();
    match app.ask(Ask::Start {
        plan: Box::new(changed),
    }) {
        Reply::Failed(failure) => assert_eq!(failure.kind, FailureKind::PlanChanged),
        other => panic!("{other:?}"),
    }
    let start = Ask::Start {
        plan: Box::new(plan),
    };
    assert_eq!(app.ask(start), Reply::Started(1));
    assert_eq!(app.plan(order(Practice::Good)).blocked, Some(Blocked::Busy));
    app.lose();

    let mut app = App::start(folder.path());
    assert!(!app.newest().state.is_over(), "nobody interrupted it");
    let run = app.wait_for_end();
    assert_eq!(
        (run.state, run.saved, run.requests),
        (RunState::Finished, 2, 6)
    );
    let report = ReportKey {
        source: "practice".to_owned(),
        company: "GAMA".to_owned(),
        report: "GAMA-2025-Q2".to_owned(),
    };
    match app.ask(Ask::Original {
        report: report.clone(),
        offset: 0,
    }) {
        Reply::Original(chunk) => assert_eq!(chunk.name, "GAMA-2025-Q2.xbrl"),
        other => panic!("{other:?}"),
    }
    let fact = app.long_text(&report).expect("a text that is not a line");
    match app.ask(Ask::Text {
        report: report.clone(),
        fact,
    }) {
        Reply::Text(text) => assert!(text.blocks.len() > 1, "{text:?}"),
        other => panic!("{other:?}"),
    }
    match app.ask(Ask::Text {
        report,
        fact: usize::MAX,
    }) {
        Reply::Failed(failure) => assert_eq!(failure.kind, FailureKind::NotFound),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_power_cut_ends_the_run_and_a_person_continues_it() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut app = App::start(folder.path());
    let plan = app.plan(order(Practice::PowerCut));
    let start = Ask::Start {
        plan: Box::new(plan),
    };
    assert_eq!(app.ask(start), Reply::Started(1));
    let run = app.wait_for_end();
    let reason = StopReason::Interrupted;
    assert_eq!((run.state, run.saved), (RunState::Stopped { reason }, 1));
    match app.ask(Ask::Catalog) {
        Reply::Catalog(catalog) => {
            assert_eq!(catalog.problems, [Problem::HalfWritten { files: 1 }]);
            assert_eq!(catalog.regions.len(), 1, "practice never shows real data");
        }
        other => panic!("{other:?}"),
    }
    let mut next = order(Practice::Good);
    next.continues = Some(run.id);
    let plan = app.plan(next);
    assert_eq!((plan.already_here, plan.earlier, plan.all()), (1, 1, 2));
    let start = Ask::Start {
        plan: Box::new(plan),
    };
    assert_eq!(
        app.ask(start),
        Reply::Started(run.id),
        "the same run goes on"
    );
    let run = app.wait_for_end();
    assert_eq!((run.id, run.state, run.saved), (1, RunState::Finished, 2));
}

#[test]
fn a_refusal_stops_the_run_and_pauses_the_source() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut app = App::start(folder.path());
    let plan = app.plan(order(Practice::Refusal));
    let start = Ask::Start {
        plan: Box::new(plan),
    };
    assert_eq!(app.ask(start), Reply::Started(1));
    let run = app.wait_for_end();
    let reason = StopReason::Refused;
    assert_eq!(run.state, RunState::Stopped { reason });
    let mut next = order(Practice::Good);
    next.continues = Some(run.id);
    let plan = app.plan(next);
    assert!(
        matches!(plan.blocked, Some(Blocked::Refused { until }) if until > jiff::Timestamp::now()),
        "{:?}",
        plan.blocked
    );
    match app.ask(Ask::Start {
        plan: Box::new(plan),
    }) {
        Reply::Failed(failure) => assert_eq!(failure.kind, FailureKind::Blocked),
        other => panic!("{other:?}"),
    }
    assert_eq!(app.newest().id, run.id, "no run started");
}
