//! Invented data for the tests of the app.

use jiff::Timestamp;
use jiff::civil::date;
use scriptorium_protocol::{
    Catalog, Company, Disk, Each, Expected, GroupBy, Localized, Order, Pipeline, Plan, Quarter,
    Region, Report, ReportState, Run, RunId, RunState, ScriptState, Seconds, Source, Step,
    StepKind, Target, Wait, Work,
};

fn text(text: &str) -> Localized {
    Localized {
        en: text.to_owned(),
        es: text.to_owned(),
    }
}

fn quarter(text: &str) -> Quarter {
    text.parse().expect("a quarter")
}

/// A wait from 1 to 3 seconds.
pub const WAIT: Wait = Wait {
    from: Seconds::whole(1),
    to: Seconds::whole(3),
};

fn company(name: &str, reports: &[(&str, ReportState)], next: &str) -> Company {
    Company {
        id: name.to_lowercase(),
        name: name.to_owned(),
        ticker: name.to_uppercase(),
        reports: reports
            .iter()
            .map(|(name, state)| Report {
                id: (*name).to_owned(),
                quarter: quarter(name),
                state: *state,
                form: Some("10-Q".to_owned()),
                title: None,
                period_end: None,
                sent: date(2025, 5, 1),
                address: None,
                size: Some(1000),
                checksum: None,
                script: None,
                check: None,
            })
            .collect(),
        next: Some(Expected {
            quarter: quarter(next),
            day: date(2026, 2, 1),
            basis: date(2025, 2, 1),
        }),
    }
}

/// Two regions: one with two companies and one with a single company.
pub fn catalog() -> Catalog {
    use ReportState::{Available, Checked, Saved};
    let source = |id: &str| Source {
        id: id.to_owned(),
        name: text(id),
        site: "Invented".to_owned(),
        first_quarter: None,
        script: ScriptState::Working,
        pipeline: Pipeline {
            group: text("Company"),
            group_by: GroupBy::Company,
            steps: vec![Step {
                kind: StepKind::File,
                each: Each::Report,
                requests: 1,
                wait_times: 1,
                name: text("File"),
                detail: text("The file"),
                elsewhere: false,
            }],
            shortest_wait: Seconds::whole(1),
            after_refusal: Seconds::whole(20),
            try_again: Wait {
                from: Seconds::whole(20),
                to: Seconds::whole(30),
            },
            wait: WAIT,
            rest: None,
            session: None,
        },
        last_request: None,
        refusals: vec![],
        since_rest: 0,
    };
    let region = |id: &str, source: &str, companies| Region {
        id: id.to_owned(),
        name: text(id),
        source: source.to_owned(),
        companies,
    };
    Catalog {
        regions: vec![
            region(
                "one",
                "first",
                vec![
                    company(
                        "Alfa",
                        &[
                            ("2024-Q3", Checked),
                            ("2024-Q4", Checked),
                            ("2025-Q2", Checked),
                        ],
                        "2025-Q3",
                    ),
                    company(
                        "Beta",
                        &[("2025-Q1", Saved), ("2025-Q2", Checked)],
                        "2025-Q3",
                    ),
                ],
            ),
            region(
                "two",
                "second",
                vec![company(
                    "Gama",
                    &[
                        ("2024-Q4", Available),
                        ("2025-Q1", Available),
                        ("2025-Q2", Saved),
                    ],
                    "2025-Q3",
                )],
            ),
        ],
        sources: vec![source("first"), source("second")],
        datasets: vec![],
        disk: Some(Disk {
            free: 20_000_000_000,
            total: 200_000_000_000,
        }),
        problems: vec![],
    }
}

/// A run of three reports.
pub fn run(id: RunId, state: RunState) -> Run {
    Run {
        id,
        plan: Plan {
            order: Order {
                source: "second".to_owned(),
                targets: vec![Target {
                    company: "gama".to_owned(),
                    quarter: quarter("2024-Q4"),
                }],
                wait: WAIT,
                review: true,
                later_versions: false,
                finds: Vec::new(),
                continues: None,
                practice: None,
            },
            work: Work {
                groups: 1,
                reports: 3,
            },
            groups: vec![3],
            reports: Vec::new(),
            earlier: 0,
            since_rest: 0,
            already_here: 0,
            size: None,
            fingerprint: String::new(),
            blocked: None,
        },
        started: Timestamp::UNIX_EPOCH,
        ended: None,
        state,
        requests: 0,
        saved: 0,
        bytes: 0,
        current: None,
    }
}
