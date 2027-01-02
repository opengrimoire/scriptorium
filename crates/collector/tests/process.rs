//! The real program: an app asks over pipes, a run lives longer than its connection, and the power goes off.

// The helpers of a test stop it like the test itself does.
#![allow(clippy::expect_used)]

use std::io::{BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use scriptorium_protocol::{
    Ask, Blocked, FailureKind, Find, Greeting, Line, Order, Plan, Practice, Problem, Question,
    Reply, ReportKey, Run, RunState, Seconds, StopReason, Target, VERSION, Wait, read_line,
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
        finds: Vec::new(),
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

/// Runs a command of the collector to its end, and returns whether it worked with what it printed.
fn command(folder: &Path, arguments: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_scriptorium-collector"))
        .args(arguments)
        .env("SCRIPTORIUM_DATA", folder)
        .env("SCRIPTORIUM_CONFIG", folder)
        .output()
        .expect("the collector");
    let printed = String::from_utf8(output.stdout).expect("text");
    (output.status.success(), printed)
}

#[test]
fn an_order_in_a_file_starts_the_same_run_as_the_app() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut order = order(Practice::Good);
    order.targets.pop();
    order.finds = vec![Find {
        company: "GAMA".to_owned(),
        from: "2025-01-01".parse().expect("a day"),
        to: "2025-12-31".parse().expect("a day"),
    }];
    let file = folder.path().join("order.json");
    let file = file.to_str().expect("a path of text");
    std::fs::write(file, serde_json::to_vec(&order).expect("JSON")).expect("a file");

    let (worked, printed) = command(folder.path(), &["plan", "--practice", file]);
    assert!(worked, "{printed}");
    let lines: Vec<_> = printed.lines().collect();
    // One session, the search for reports, the search of the report, its page and its file.
    assert_eq!(
        lines.get(..4),
        Some(
            &[
                "source: practice",
                "searches for reports: 1",
                "reports to get: 1, and 0 that are already here",
                "requests: 5, with 0 long rests",
            ][..]
        ),
        "{printed}"
    );
    let fingerprint = lines
        .iter()
        .find_map(|line| line.strip_prefix("fingerprint: "))
        .expect("a fingerprint");

    let (worked, printed) = command(folder.path(), &["start", "--practice", file, "another"]);
    assert!(!worked, "{printed}");
    let (worked, printed) = command(folder.path(), &["start", "--practice", file, fingerprint]);
    assert_eq!((worked, printed.as_str()), (true, "run 1\n"));
    // The source is busy, so the same order cannot start again.
    let (worked, printed) = command(folder.path(), &["start", "--practice", file, fingerprint]);
    assert!(!worked, "{printed}");

    let mut app = App::start(folder.path());
    let run = app.wait_for_end();
    assert_eq!(
        (run.state, run.saved, run.requests),
        (RunState::Finished, 1, 5)
    );
    // The records have the answer of the search, so the same order asks the source for nothing more.
    let (worked, printed) = command(folder.path(), &["plan", "--practice", file]);
    assert!(worked, "{printed}");
    assert!(printed.contains("searches for reports: 0"), "{printed}");
    assert!(printed.contains("NothingToGet"), "{printed}");
}

#[test]
fn an_order_in_a_file_cannot_continue_a_run() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut order = order(Practice::Good);
    order.continues = Some(1);
    let file = folder.path().join("order.json");
    let file = file.to_str().expect("a path of text");
    std::fs::write(file, serde_json::to_vec(&order).expect("JSON")).expect("a file");
    let (worked, printed) = command(folder.path(), &["plan", "--practice", file]);
    assert!(!worked, "{printed}");
}

/// Writes an order in a file of a folder, and returns its path.
fn written(folder: &Path, name: &str, order: &Order) -> String {
    let file = folder.join(name);
    std::fs::write(&file, serde_json::to_vec(order).expect("JSON")).expect("a file");
    file.to_str().expect("a path of text").to_owned()
}

/// Returns the fingerprint that the command `plan` prints for an order in a file.
fn printed_fingerprint(folder: &Path, file: &str) -> String {
    let (worked, printed) = command(folder, &["plan", "--practice", file]);
    assert!(worked, "{printed}");
    printed
        .lines()
        .find_map(|line| line.strip_prefix("fingerprint: "))
        .unwrap_or_else(|| panic!("{printed}"))
        .to_owned()
}

#[test]
fn an_order_in_a_file_does_not_start_after_a_run_that_stopped() {
    let folder = tempfile::tempdir().expect("a folder");
    let cut = written(folder.path(), "cut.json", &order(Practice::PowerCut));
    let fingerprint = printed_fingerprint(folder.path(), &cut);
    let (worked, printed) = command(folder.path(), &["start", "--practice", &cut, &fingerprint]);
    assert_eq!((worked, printed.as_str()), (true, "run 1\n"));
    let mut app = App::start(folder.path());
    let run = app.wait_for_end();
    let reason = StopReason::Interrupted;
    assert_eq!(run.state, RunState::Stopped { reason });

    // The app can start another order. The command cannot, because a person did not look at the run that stopped.
    let mut other = order(Practice::Good);
    other.targets.pop();
    let plan = app.plan(other.clone());
    assert_eq!(plan.blocked, None);
    let other = written(folder.path(), "other.json", &other);
    for file in [&cut, &other] {
        let (worked, printed) = command(folder.path(), &["plan", "--practice", file]);
        assert!(worked, "{printed}");
        assert!(
            printed.contains("it cannot start: the run 1 of this source stopped"),
            "{printed}"
        );
        assert!(!printed.contains("fingerprint"), "{printed}");
    }
    let (worked, printed) = command(
        folder.path(),
        &["start", "--practice", &other, &plan.fingerprint],
    );
    assert!(!worked, "{printed}");
    assert_eq!(app.newest().id, run.id, "no run started");
}

#[test]
fn an_order_in_a_file_starts_one_time() {
    let folder = tempfile::tempdir().expect("a folder");
    // The last day of the search is today, so a later search of the same days could find more reports.
    let today = jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::UTC)
        .date();
    let mut order = order(Practice::Good);
    order.targets.clear();
    order.finds = vec![Find {
        company: "GAMA".to_owned(),
        from: today.checked_sub(jiff::Span::new().days(5)).expect("a day"),
        to: today,
    }];
    let file = written(folder.path(), "order.json", &order);
    let fingerprint = printed_fingerprint(folder.path(), &file);
    let (worked, printed) = command(folder.path(), &["start", "--practice", &file, &fingerprint]);
    assert_eq!((worked, printed.as_str()), (true, "run 1\n"));
    let mut app = App::start(folder.path());
    let run = app.wait_for_end();
    assert_eq!(run.state, RunState::Finished);

    let plan = app.plan(order);
    assert_eq!(
        (plan.blocked, plan.fingerprint.as_str()),
        (None, fingerprint.as_str())
    );
    let (worked, printed) = command(folder.path(), &["plan", "--practice", &file]);
    assert!(worked, "{printed}");
    assert!(
        printed.contains("it cannot start: the run 1 had this plan"),
        "{printed}"
    );
    let (worked, printed) = command(folder.path(), &["start", "--practice", &file, &fingerprint]);
    assert!(!worked, "{printed}");
    assert_eq!(app.newest().id, run.id, "no run started");
}
