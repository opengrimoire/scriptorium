//! An invented source. It answers from this program and never uses the network.

use std::thread;
use std::time::Duration;

use jiff::civil::Date;
use scriptorium_protocol::{Practice, Quarter, StepKind, StopReason};

use crate::engine::{Problem, Reaction, Script};
use crate::plan::{Group, Job, find_source};
use crate::records::{Listing, Records};
use crate::{Error, Result};

/// Short name of the source.
pub const SOURCE: &str = "practice";

/// The quarters that the invented source has.
const FIRST: &str = "2023-Q1";
const QUARTERS: i32 = 15;
/// Time that the invented source needs for an answer.
const ANSWER: Duration = Duration::from_millis(150);
/// The report that meets the trouble, so one good report comes before it.
const TROUBLE_AT: u32 = 2;

/// Fills the list of the invented source, the first time.
///
/// # Errors
///
/// Fails if the records cannot be used.
pub fn seed(records: &mut Records) -> Result<()> {
    if !records.listings(SOURCE)?.is_empty() {
        return Ok(());
    }
    let first: Quarter = FIRST.parse().map_err(Error::form("the practice"))?;
    let mut listings = Vec::new();
    for company in find_source(true, SOURCE)?.companies {
        for step in 0..QUARTERS {
            let quarter = first
                .plus(step)
                .ok_or_else(|| Error::form("the practice")("a quarter"))?;
            listings.push(Listing {
                report: format!("{}-{quarter}", company.id),
                company: company.id.clone(),
                quarter,
                received: format!("{}T10:00", sent(quarter)?),
                title: format!("{} {quarter}", company.name),
                address: None,
                rank: 1,
            });
        }
    }
    records.add_listings(SOURCE, &listings)
}

/// An invented company sends its report 25 days after the quarter.
fn sent(quarter: Quarter) -> Result<Date> {
    let next = quarter
        .plus(1)
        .ok_or_else(|| Error::form("the practice")("a quarter"))?;
    Date::new(next.year(), (next.number() - 1) * 3 + 1, 25).map_err(Error::form("the practice"))
}

/// The script of the invented source.
#[derive(Debug)]
pub struct PracticeScript {
    practice: Practice,
    /// Report that meets the trouble, from 1.
    trouble_at: u32,
    /// Reports whose page was asked for.
    pages: u32,
    answer: Duration,
}

impl PracticeScript {
    /// Makes the script for a number of reports.
    #[must_use]
    pub fn new(practice: Practice, reports: u32) -> Self {
        Self {
            practice,
            trouble_at: TROUBLE_AT.min(reports),
            pages: 0,
            answer: ANSWER,
        }
    }

    /// Answers at once, for tests.
    #[must_use]
    pub fn without_delay(self) -> Self {
        Self {
            answer: Duration::ZERO,
            ..self
        }
    }

    fn in_trouble(&self) -> bool {
        self.pages == self.trouble_at
    }
}

impl Script for PracticeScript {
    fn address(&self, step: StepKind, group: &Group, job: Option<&Job>) -> Result<String> {
        let site = "https://example.invalid";
        Ok(match (step, job) {
            (StepKind::File, Some(job)) => format!("{site}/files/{}.json", job.report),
            (_, Some(job)) => format!("{site}/reports/{}", job.report),
            (_, None) => format!(
                "{site}/search?company={}&year={}",
                group.company,
                group.year.as_deref().unwrap_or_default()
            ),
        })
    }

    fn ask(&mut self, step: StepKind, group: &Group, job: Option<&Job>) -> Reaction {
        thread::sleep(self.answer);
        if step == StepKind::Page {
            self.pages += 1;
            let trouble = match self.practice {
                Practice::Refusal => Some((403, StopReason::Refused, "The request is blocked.")),
                Practice::Unexpected => {
                    Some((200, StopReason::Unexpected, "This is not a report."))
                }
                Practice::Good | Practice::PowerCut => None,
            };
            if let Some((status, reason, detail)) = trouble
                && self.in_trouble()
            {
                return Reaction {
                    status: Some(status),
                    bytes: detail.len() as u64,
                    result: Err(Problem {
                        reason,
                        detail: detail.to_owned(),
                    }),
                };
            }
        }
        let content = match (step, job) {
            (StepKind::File, Some(job)) => content(job),
            (_, Some(job)) => format!("page of {}", job.report).into_bytes(),
            (_, None) => {
                let reports: Vec<_> = group.jobs.iter().map(|job| job.report.as_str()).collect();
                reports.join("\n").into_bytes()
            }
        };
        Reaction {
            status: Some(200),
            bytes: content.len() as u64,
            result: Ok(content),
        }
    }

    fn naming_file(&mut self) {
        if self.practice == Practice::PowerCut && self.in_trouble() {
            // A real power cut gives no time to write anything.
            std::process::abort();
        }
    }
}

fn content(job: &Job) -> Vec<u8> {
    format!(
        "{{\n  \"invented\": true,\n  \"company\": \"{}\",\n  \"quarter\": \"{}\"\n}}\n",
        job.target.company, job.target.quarter
    )
    .into_bytes()
}
