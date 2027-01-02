//! An invented source. It answers from this program and never uses the network.

use std::thread;
use std::time::Duration;

use jiff::ToSpan;
use jiff::civil::Date;
use scriptorium_protocol::{Find, Practice, Quarter, Section, StepKind, StopReason, Table};

use crate::engine::{Call, Found, Problem, Reaction, Script};
use crate::plan::{Job, find_source};
use crate::records::{Listing, Records};
use crate::report::{Zeros, sections};
use crate::taxonomy::Taxonomy;
use crate::xbrl::Instance;
use crate::{Error, Result};

/// Short name of the source.
pub const SOURCE: &str = "practice";

/// The quarters that the invented source has.
const FIRST: &str = "2023-Q1";
const QUARTERS: i32 = 15;
/// The invented companies make a mistake in this quarter, so that the checks find something.
const MISTAKE: &str = "2025-Q1";
/// Time that the invented source needs for an answer.
const ANSWER: Duration = Duration::from_millis(150);
/// The report that meets the trouble, so one good report comes before it.
const TROUBLE_AT: u32 = 2;
/// Times in a row that the invented source refuses. A run waits after the first one and tries one time more, so the
/// second one stops it.
const REFUSALS: u32 = 2;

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
    first_day_after(quarter)?
        .checked_add(24.days())
        .map_err(Error::form("the practice"))
}

fn first_day_after(quarter: Quarter) -> Result<Date> {
    let next = quarter
        .plus(1)
        .ok_or_else(|| Error::form("the practice")("a quarter"))?;
    Date::new(next.year(), (next.number() - 1) * 3 + 1, 1).map_err(Error::form("the practice"))
}

/// Counts the reports that the invented source got from a company in the days of a search. They are all in its
/// list from the start, so the search adds none.
fn invented(find: &Find) -> Result<u32> {
    let first: Quarter = FIRST.parse().map_err(Error::form("the practice"))?;
    let mut reports = 0;
    for step in 0..QUARTERS {
        let quarter = first
            .plus(step)
            .ok_or_else(|| Error::form("the practice")("a quarter"))?;
        if (find.from..=find.to).contains(&sent(quarter)?) {
            reports += 1;
        }
    }
    Ok(reports)
}

/// The script of the invented source.
#[derive(Debug)]
pub struct PracticeScript {
    practice: Practice,
    /// Report that meets the trouble, from 1.
    trouble_at: u32,
    /// Times in a row that the trouble comes.
    times: u32,
    /// Requests for the page of a report.
    pages: u32,
    /// Result of the last search for the reports of a company, until the engine takes it.
    found: Option<Found>,
    answer: Duration,
}

impl PracticeScript {
    /// Makes the script for a number of reports.
    #[must_use]
    pub fn new(practice: Practice, reports: u32) -> Self {
        Self {
            practice,
            trouble_at: TROUBLE_AT.min(reports),
            times: if practice == Practice::Refusal {
                REFUSALS
            } else {
                1
            },
            pages: 0,
            found: None,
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
        (self.trouble_at..self.trouble_at + self.times).contains(&self.pages)
    }
}

impl Script for PracticeScript {
    fn address(&mut self, call: &Call<'_>) -> Result<Option<String>> {
        let site = "https://example.invalid";
        Ok((call.sent == 0).then(|| match (call.step, call.job) {
            (StepKind::File, Some(job)) => format!("{site}/files/{}.xbrl", job.report),
            (_, Some(job)) => format!("{site}/reports/{}", job.report),
            (StepKind::Open, None) => site.to_owned(),
            (_, None) if call.group.find.is_some() => {
                let days = call.group.find.as_ref().map_or_else(String::new, |find| {
                    format!("&from={}&to={}", find.from, find.to)
                });
                format!("{site}/search?company={}{days}", call.group.company)
            }
            (_, None) => format!(
                "{site}/search?company={}&year={}",
                call.group.company,
                call.group.year.as_deref().unwrap_or_default()
            ),
        }))
    }

    fn ask(&mut self, call: &Call<'_>, address: &str) -> Reaction {
        thread::sleep(self.answer);
        if let (StepKind::Search, Some(find)) = (call.step, &call.group.find) {
            match invented(find) {
                Ok(reports) => {
                    self.found = Some(Found {
                        reports,
                        cut: false,
                    });
                }
                Err(error) => {
                    return Reaction {
                        problem: Some(Problem {
                            reason: StopReason::Unexpected,
                            detail: error.to_string(),
                        }),
                        ..Reaction::default()
                    };
                }
            }
        }
        if call.step == StepKind::Page {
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
                    content: detail.as_bytes().to_vec(),
                    passes: reason == StopReason::Refused,
                    problem: Some(Problem {
                        reason,
                        detail: detail.to_owned(),
                    }),
                    ..Reaction::default()
                };
            }
        }
        Reaction {
            status: Some(200),
            content: match (call.step, call.job) {
                (StepKind::File, Some(job)) => match content(job) {
                    Ok(content) => content,
                    Err(error) => {
                        return Reaction {
                            problem: Some(Problem {
                                reason: StopReason::Unexpected,
                                detail: error.to_string(),
                            }),
                            ..Reaction::default()
                        };
                    }
                },
                _ => format!("The page {address}\n").into_bytes(),
            },
            ..Reaction::default()
        }
    }

    fn found(&mut self) -> Option<Found> {
        self.found.take()
    }

    fn naming_file(&mut self) {
        if self.practice == Practice::PowerCut && self.in_trouble() {
            // A real power cut gives no time to write anything.
            std::process::abort();
        }
    }
}

/// Reads an invented report.
///
/// # Errors
///
/// Fails if the file has another form.
pub fn read(content: &[u8]) -> Result<Instance> {
    Instance::read(std::str::from_utf8(content).map_err(Error::form("a practice report"))?)
}

/// Reads the numbers of an invented report. It has no taxonomy, so they are all in one section.
///
/// # Errors
///
/// Fails if the file has another form.
pub fn tables(content: &[u8]) -> Result<Vec<(Section, Table)>> {
    sections(
        &read(content)?,
        &Taxonomy::default(),
        Zeros::OfTheCompany,
        |part| (part.title.clone(), None),
    )
}

/// Writes the invented texts of a report: one of a line, a long one, and one that the company left empty.
fn texts(company: &str, quarter: Quarter) -> String {
    let long = format!(
        "<h1>Results of {quarter}</h1>\
         <p>{company} does not exist, and neither do its results. This text shows how the app presents what a company \
         writes: its paragraphs, its lists and its tables, without the design of the page.</p>\
         <p>The company sold more in the quarter, for two reasons:</p>\
         <ol><li>It opened stores.</li><li>It sold more in each store.</li></ol>\
         <table><tr><td></td><td colspan=\"2\"><b>Sales</b></td></tr>\
         <tr><td><b>Region</b></td><td><b>Quarter</b></td><td><b>Before</b></td></tr>\
         <tr><td>North</td><td>1,250</td><td>1,100</td></tr>\
         <tr><td>South</td><td>870</td><td>(35)</td></tr></table>\
         <img src=\"stores.png\"/>\
         <p>The picture is only in the original.</p>"
    );
    let escaped = long
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "  <p:NameOfCompany contextRef=\"quarter\">{company}, S.A. (invented)</p:NameOfCompany>\n  \
         <p:ExplanationOfResults contextRef=\"quarter\">{escaped}</p:ExplanationOfResults>\n  \
         <p:ExplanationOfDebt contextRef=\"quarter\"/>\n"
    )
}

/// Writes an invented report with the balance of a quarter and the one before it.
fn content(job: &Job) -> Result<Vec<u8>> {
    let (company, quarter) = (&job.target.company, job.target.quarter);
    let wrong = || Error::form("the practice")("a quarter");
    let before = quarter.plus(-1).ok_or_else(wrong)?;
    let first = first_day_after(before)?;
    let day_before = |day: Date| day.yesterday().map_err(Error::form("the practice"));
    let (start, end) = (day_before(first)?, day_before(first_day_after(quarter)?)?);
    let size = company.bytes().map(i64::from).sum::<i64>() * 1_000_000;
    let mut facts = String::new();
    let balances = [(before, "before"), (quarter, "now")].map(|(quarter, context)| {
        let age = i64::from(quarter.year()) * 4 + i64::from(quarter.number());
        let (equity, liabilities) = (size + age * 5_000, 2 * size + age * 10_000);
        (context, equity, liabilities)
    });
    let mut state = |tag: &str, context: &str, value: i64| {
        facts.push_str(&format!(
            "  <p:{tag} contextRef=\"{context}\" unitRef=\"money\" decimals=\"0\">{value}</p:{tag}>\n"
        ));
    };
    for (context, equity, liabilities) in balances {
        let mistake = if context == "now" && quarter.to_string() == MISTAKE {
            3_000
        } else {
            0
        };
        state("Assets", context, equity + liabilities);
        state("Equity", context, equity);
        state("Liabilities", context, liabilities + mistake);
        state("EquityAndLiabilities", context, equity + liabilities);
    }
    let [(_, equity_before, _), (_, equity, _)] = balances;
    state("ChangesInEquity", "quarter", equity - equity_before);
    facts.push_str(&texts(company, quarter));
    let entity = format!(
        "<entity><identifier scheme=\"https://example.invalid/\">{company}</identifier></entity>"
    );
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- Invented numbers. -->
<xbrl xmlns="http://www.xbrl.org/2003/instance" xmlns:link="http://www.xbrl.org/2003/linkbase"
  xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:p="https://example.invalid/practice">
  <link:schemaRef xlink:type="simple" xlink:href="https://example.invalid/practice.xsd"/>
  <context id="before">{entity}<period><instant>{start}</instant></period></context>
  <context id="now">{entity}<period><instant>{end}</instant></period></context>
  <context id="quarter">{entity}<period><startDate>{first}</startDate><endDate>{end}</endDate></period></context>
  <unit id="money"><measure>iso4217:MXN</measure></unit>
{facts}</xbrl>
"#
    )
    .into_bytes())
}
