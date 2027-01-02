//! The script of CNBV: it gets the quarterly reports of Mexican companies from the search page of STIV.
//!
//! The page has no interface for programs, so the script sends the same forms as the page. Each answer must be what
//! the next step needs. Anything else stops the run before another request.

pub(crate) mod extract;
mod listing;
pub mod names;
pub mod report;

use std::collections::HashMap;

use jiff::Span;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use scriptorium_protocol::{Find, Quarter, StepKind, StopReason};

use self::names::List;
use crate::definitions::Definition;
use crate::engine::{Call, Evidence, Found, Inside, Problem, Reaction, Script};
use crate::html::{decode, fields, tags, words};
use crate::http::{Client, Fields, origin};
use crate::plan::{Group, Job};
use crate::records::Listing;
use crate::xbrl::Instance;
use crate::{Error, Result};

/// Short name of the source.
pub const SOURCE: &str = "cnbv";

/// Public certificate of GlobalSign that the server does not send with its own. Only this script trusts it.
const CERTIFICATE: &[u8] = include_bytes!("../../../sources/cnbv/intermediate.pem");

/// Part of a page that is searched for a test for people.
const START_OF_PAGE: usize = 200_000;
/// Word of a test for people.
const TEST_FOR_PEOPLE: &str = "captcha";
/// Field that every form of the site has.
const STATE: &str = "__VIEWSTATE";
/// Start of the names of the fields of the search.
const FORM: &str = "ctl00$DefaultPlaceholder$";
/// Number of the financial reports in the list of kinds.
const FINANCIAL: &str = "4";
/// Kind of report that this script gets, in the words of its page.
/// Field with the identifiers of the rows of a search.
const ROWS: &str = "ctl00$DefaultPlaceholder$GridViewResultados$DXKVInput";
/// Most reports in one answer of a search. The site gives no more, whatever the search asks for.
const MOST_ROWS: usize = 20;
/// Start of the link of a row, before the identifier of its report.
const OPENS: &str = "PerformCallback(";
const KIND: &str = "Financiera Trimestral XBRL";
/// Labels around the kind of a document, in its page.
const KIND_START: &str = "Documento:";
const KIND_END: &str = "Tipo de Información:";
/// Longest name of a kind, in bytes.
const LONGEST_KIND: usize = 200;
/// Button of the page of a report that sends the file.
const DOWNLOAD: &str = "DataViewContenido$DescargaArchivo";
/// Start of the address of a report.
const REPORT_PAGE: &str = "Detalle.aspx?enc=";
/// First bytes of a ZIP.
const ZIP: &[u8] = b"PK";
/// Facts of the report that say its quarter.
const NUMBER_FACT: &str = "NumeroDeTrimestre";
const END_FACT: &str = "DateOfEndOfReportingPeriod2013";

/// A company in the list of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Issuer {
    number: String,
    name: String,
}

/// The script, with what the last answers gave.
#[derive(Debug)]
pub struct CnbvScript {
    page: String,
    origin: String,
    program: String,
    client: Option<Client>,
    names: List,
    /// The companies, by ticker. A ticker that is there twice has none.
    issuers: HashMap<String, Option<Issuer>>,
    /// Fields of the last page with the search.
    search: Fields,
    /// Address of the report.
    link: Option<String>,
    /// Fields of the page of the report.
    report: Option<Fields>,
    /// Form of the last request, if it had one.
    sent: Option<Fields>,
    /// The last page that gave a form.
    before: Vec<u8>,
    /// Reports of the last search for the reports of a company, until the engine takes them.
    listed: Vec<Listing>,
    /// Result of that search, until the engine takes it.
    found: Option<Found>,
}

impl CnbvScript {
    /// Makes the script.
    ///
    /// # Errors
    ///
    /// Fails if the file of the source has no safe address, or no name for the program.
    pub fn new(definition: &Definition) -> Result<Self> {
        Ok(Self {
            page: definition.site.clone(),
            origin: origin(&definition.site)?,
            program: definition
                .client
                .clone()
                .ok_or_else(|| Error::form("the source")("it does not name the program"))?,
            client: None,
            names: List::tracked()?,
            issuers: HashMap::new(),
            search: Fields::default(),
            link: None,
            report: None,
            sent: None,
            before: Vec::new(),
            listed: Vec::new(),
            found: None,
        })
    }

    /// Sends one request, and remembers its form.
    fn send(&mut self, address: &str, form: Option<Fields>) -> Reaction {
        self.sent = form;
        match &self.client {
            Some(client) => client.ask(address, self.sent.as_ref()),
            None => stop(
                Reaction::default(),
                "there is no session, so nothing was sent",
            ),
        }
    }

    /// Sends one request to the page of the search.
    fn send_to_page(&mut self, form: Option<Fields>) -> Reaction {
        let page = self.page.clone();
        self.send(&page, form)
    }

    /// Reads the answer of a page. A test for people wins over any other problem, because only a person can pass it:
    /// the run must not try again by itself. After it, the first problem wins.
    fn read<T>(
        mut reaction: Reaction,
        read: impl FnOnce(&str) -> std::result::Result<T, String>,
    ) -> (Reaction, Option<T>) {
        let start = &reaction.content[..reaction.content.len().min(START_OF_PAGE)];
        if String::from_utf8_lossy(start)
            .to_lowercase()
            .contains(TEST_FOR_PEOPLE)
        {
            reaction.passes = false;
            reaction.problem = Some(Problem {
                reason: StopReason::Refused,
                detail: "the site shows a test for people".to_owned(),
            });
            return (reaction, None);
        }
        if reaction.problem.is_some() {
            return (reaction, None);
        }
        match read(&String::from_utf8_lossy(&reaction.content)) {
            Ok(value) => (reaction, Some(value)),
            Err(detail) => (stop(reaction, &detail), None),
        }
    }

    fn open(&mut self) -> Reaction {
        // A new client has no cookies, as a new visit.
        self.before.clear();
        self.client = match Client::new(&self.origin, &self.program, Some(CERTIFICATE)) {
            Ok(client) => Some(client),
            Err(error) => return stop(Reaction::default(), &error.to_string()),
        };
        let (reaction, page) = Self::read(self.send_to_page(None), |page| {
            Ok((form_of(page)?, issuers(page)?))
        });
        if let Some((form, issuers)) = page {
            self.search = form;
            self.before.clone_from(&reaction.content);
            self.issuers = issuers;
        }
        reaction
    }

    fn search(&mut self, group: &Group) -> Reaction {
        let form = match self.search_form(group) {
            Ok(form) => form,
            Err(detail) => return stop(Reaction::default(), &detail),
        };
        let (reaction, form) = Self::read(self.send_to_page(Some(form)), |page| {
            let form = form_of(page)?;
            let rows = rows(page);
            for job in &group.jobs {
                match rows.iter().find(|row| row.report == job.report) {
                    Some(row) if row.ticker == group.company => {}
                    Some(row) => {
                        return Err(format!(
                            "the report {} is of {:?} and not of {}",
                            job.report, row.ticker, group.company
                        ));
                    }
                    None => {
                        return Err(format!(
                            "the report {} is not one of the {} reports of the search",
                            job.report,
                            rows.len()
                        ));
                    }
                }
            }
            Ok(form)
        });
        if let Some(form) = form {
            self.search = form;
            self.before.clone_from(&reaction.content);
        }
        reaction
    }

    /// Searches for all the reports that the site got from a company in some days, and keeps them for the records.
    /// The script saves nothing of an answer with a row that it does not understand.
    fn find(&mut self, group: &Group, find: &Find) -> Reaction {
        let form = match self.search_form(group) {
            Ok(form) => form,
            Err(detail) => return stop(Reaction::default(), &detail),
        };
        let (reaction, read) = Self::read(self.send_to_page(Some(form)), |page| {
            let form = form_of(page)?;
            let named = keys(page).ok_or("the answer has no table of reports")?;
            let rows = rows(page);
            // A row that the field does not name is not among `rows`, so the table is counted apart.
            let shown = row_count(page);
            if rows.len() != named.len() || shown != named.len() {
                return Err(format!(
                    "the answer names {} reports and its table has {} rows",
                    named.len(),
                    shown
                ));
            }
            Ok((form, listings(find, &rows)?))
        });
        if let Some((form, listings)) = read {
            self.search = form;
            self.before.clone_from(&reaction.content);
            self.found = Some(Found {
                reports: u32::try_from(listings.len()).unwrap_or(u32::MAX),
                cut: listings.len() >= MOST_ROWS,
            });
            self.listed = listings;
        }
        reaction
    }

    fn search_form(&self, group: &Group) -> std::result::Result<Fields, String> {
        let issuer = self
            .issuers
            .get(&group.company)
            .ok_or_else(|| format!("the site does not list {}", group.company))?
            .as_ref()
            .ok_or_else(|| format!("the site lists {} twice", group.company))?;
        let (from, to) = match &group.find {
            Some(find) => around(find.from, find.to)?,
            None => days(&group.jobs)?,
        };
        let mut form = self.search.clone();
        for (name, value) in [
            ("ctl00_DefaultPlaceholder_ComboEmisoras_VI", &*issuer.number),
            ("ctl00$DefaultPlaceholder$ComboEmisoras", &issuer.name),
            (
                "ctl00$DefaultPlaceholder$ComboEmisoras$DDD$L",
                &issuer.number,
            ),
            ("ctl00$DefaultPlaceholder$ComboPeriodo", "0"),
            ("ctl00$DefaultPlaceholder$ComboTipoInformacion", FINANCIAL),
            ("ctl00_DefaultPlaceholder_ComboFiltroPersonalizado_VI", "0"),
            (
                "ctl00$DefaultPlaceholder$ComboFiltroPersonalizado",
                "Ver todos",
            ),
            (
                "ctl00$DefaultPlaceholder$ComboFiltroPersonalizado$DDD$L",
                "0",
            ),
        ] {
            form.set(name, value);
        }
        for (name, day) in [("DateDesde", from), ("DateHasta", to)] {
            let start = day
                .to_zoned(TimeZone::UTC)
                .map_err(|error| error.to_string())?;
            form.set(
                format!("{FORM}{name}"),
                day.strftime("%d/%m/%Y").to_string(),
            );
            form.set(
                format!("DefaultPlaceholder_{name}_Raw"),
                start.timestamp().as_millisecond().to_string(),
            );
        }
        form.set(format!("{FORM}BotonBuscar"), "");
        Ok(form)
    }

    fn find_link(&mut self, job: &Job) -> Reaction {
        (self.link, self.report) = (None, None);
        let mut form = self.search.clone();
        form.set("__CALLBACKID", format!("{FORM}callbackPanel"));
        form.set("__CALLBACKPARAM", format!("c0:{}", job.report));
        let (reaction, link) = Self::read(self.send_to_page(Some(form)), |page| {
            link(&decode(page)).ok_or_else(|| "the answer has no address of a report".to_owned())
        });
        self.link = link.map(|link| format!("{}/{link}", self.origin));
        reaction
    }

    fn open_report(&mut self, address: &str) -> Reaction {
        let reaction = self.send(address, None);
        if reaction.problem.is_none()
            && let Some(kind) = other_kind(&String::from_utf8_lossy(&reaction.content))
        {
            return Reaction {
                other: Some(kind),
                ..reaction
            };
        }
        let (reaction, form) = Self::read(reaction, |page| {
            if !words(page).contains(KIND) {
                return Err("it is not a quarterly report in XBRL".to_owned());
            }
            if !decode(page).contains(DOWNLOAD) {
                return Err("the report has no file".to_owned());
            }
            form_of(page)
        });
        if form.is_some() {
            self.before.clone_from(&reaction.content);
        }
        self.report = form;
        reaction
    }

    fn download(&mut self, address: &str) -> Reaction {
        let Some(mut form) = self.report.take() else {
            return stop(
                Reaction::default(),
                "the page of the report is not open, so nothing was sent",
            );
        };
        form.set("__EVENTTARGET", DOWNLOAD);
        form.set("__EVENTARGUMENT", "");
        let reaction = self.send(address, Some(form));
        if reaction.problem.is_none() && reaction.content.starts_with(ZIP) {
            return reaction;
        }
        Self::read(reaction, |_| {
            Err::<(), _>("the file is not a ZIP".to_owned())
        })
        .0
    }
}

impl Script for CnbvScript {
    fn address(&mut self, call: &Call<'_>) -> Result<Option<String>> {
        if call.sent > 0 {
            return Ok(None);
        }
        match call.step {
            StepKind::Page | StepKind::File => self
                .link
                .clone()
                .map(Some)
                .ok_or_else(|| Error::form("the script")("it has no address of the report")),
            _ => Ok(Some(self.page.clone())),
        }
    }

    fn ask(&mut self, call: &Call<'_>, address: &str) -> Reaction {
        match (call.step, call.job) {
            (StepKind::Open, _) => self.open(),
            (StepKind::Search, _) => match &call.group.find {
                Some(find) => self.find(call.group, find),
                None => self.search(call.group),
            },
            (StepKind::Link, Some(job)) => self.find_link(job),
            (StepKind::Page, _) => self.open_report(address),
            (StepKind::File, _) => self.download(address),
            _ => stop(
                Reaction::default(),
                "the script does not know this step, so nothing was sent",
            ),
        }
    }

    fn found(&mut self) -> Option<Found> {
        self.found.take()
    }

    fn listed(&mut self) -> Vec<Listing> {
        std::mem::take(&mut self.listed)
    }

    fn check(&mut self, job: &Job, content: &[u8]) -> std::result::Result<Inside, Problem> {
        let report = Instance::from_zip(content).map_err(|error| Problem {
            reason: StopReason::Unexpected,
            detail: format!("{error}. The file stays"),
        })?;
        if let Some(kind) = self.names.other_document(&report.schema) {
            return Ok(Inside::Other(kind.to_owned()));
        }
        let wanted = job.target.quarter;
        Ok(match quarter(&report) {
            Ok(found) if found == wanted => Inside::Report,
            Ok(found) => Inside::Other(format!("a report of {found} and not of {wanted}")),
            Err(detail) => Inside::Unknown(format!(
                "{detail}, and its taxonomy is {}. The file stays",
                report.schema
            )),
        })
    }

    fn evidence(&mut self) -> Vec<Evidence> {
        let mut files = Vec::new();
        if let Some(form) = &self.sent {
            let fields: Vec<(&str, &str)> = form.iter().collect();
            files.push(Evidence {
                name: "request.json",
                content: serde_json::to_vec_pretty(&fields)
                    .unwrap_or_else(|error| error.to_string().into_bytes()),
            });
        }
        if !self.before.is_empty() {
            files.push(Evidence {
                name: "before",
                content: self.before.clone(),
            });
        }
        files
    }
}

fn stop(reaction: Reaction, detail: &str) -> Reaction {
    Reaction {
        problem: Some(Problem {
            reason: StopReason::Unexpected,
            detail: detail.to_owned(),
        }),
        ..reaction
    }
}

fn form_of(page: &str) -> std::result::Result<Fields, String> {
    let form = fields(page);
    if form.has(STATE) {
        Ok(form)
    } else {
        Err("the page has no form".to_owned())
    }
}

/// Reads the list of companies. Their names are in the page, and their numbers are in one of its scripts, in the same
/// order.
fn issuers(page: &str) -> std::result::Result<HashMap<String, Option<Issuer>>, String> {
    let names: Vec<String> = tags(page, "td")
        .filter(|tag| tag.attribute("class").as_deref() == Some("dxeListBoxItem"))
        .map(|tag| words(tag.content("td")))
        .filter(|name| name.starts_with('['))
        .collect();
    let numbers: Vec<&str> = page
        .split_once("DDD_L');")
        .and_then(|(_, after)| after.split_once("dxo.itemsValue=["))
        .and_then(|(_, after)| after.split_once("];"))
        .map(|(list, _)| {
            list.split(',')
                .map(|number| number.trim().trim_matches(['\'', '"']))
                .collect()
        })
        .unwrap_or_default();
    if names.is_empty() || names.len() != numbers.len() {
        return Err(format!(
            "the list of companies has {} names and {} numbers",
            names.len(),
            numbers.len()
        ));
    }
    let mut issuers = HashMap::new();
    for (name, number) in names.into_iter().zip(numbers) {
        let Some((ticker, _)) = name[1..].split_once(']') else {
            continue;
        };
        issuers
            .entry(ticker.trim().to_owned())
            .and_modify(|issuer| *issuer = None)
            .or_insert_with(|| {
                Some(Issuer {
                    number: number.to_owned(),
                    name: name.clone(),
                })
            });
    }
    Ok(issuers)
}

/// One report in the answer of a search.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    report: String,
    ticker: String,
    /// Time of reception, as the page writes it.
    received: String,
    /// Title that the company wrote.
    title: String,
    /// The report that the link of the title opens, if the row has this link.
    opens: Option<String>,
}

/// Returns the identifiers of the rows of a search, or none if the page has no table of reports.
fn keys(page: &str) -> Option<Vec<String>> {
    let form = fields(page);
    let reports = form.get(ROWS)?;
    Some(
        reports
            .trim_matches(['[', ']'])
            .split(',')
            .map(|report| report.trim().trim_matches('\'').to_owned())
            .filter(|report| !report.is_empty())
            .collect(),
    )
}

/// Counts the rows in the table of a search, also the ones that the field of the identifiers does not name.
fn row_count(page: &str) -> usize {
    tags(page, "tr")
        .filter(|tag| {
            tag.attribute("id")
                .is_some_and(|id| id.contains("DXDataRow"))
        })
        .count()
}

/// Reads the table of a search. The identifiers of its rows are together in one field.
fn rows(page: &str) -> Vec<Row> {
    let reports = keys(page).unwrap_or_default();
    tags(page, "tr")
        .filter_map(|tag| {
            let id = tag.attribute("id")?;
            let (_, place) = id.rsplit_once("DXDataRow")?;
            let report = reports.get(place.parse::<usize>().ok()?)?;
            let mut cells = tags(tag.content("tr"), "td").map(|cell| cell.content("td"));
            let received = words(cells.next()?);
            let ticker = words(cells.next()?);
            let title = cells.next().unwrap_or_default();
            let opens = title.split_once(OPENS).map(|(_, rest)| {
                rest.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
            });
            Some(Row {
                report: report.clone(),
                ticker,
                received,
                title: words(title),
                opens,
            })
        })
        .collect()
}

/// Turns the rows of a search for the reports of a company into reports for the records, in the order that the
/// records keep inside a quarter: first the rows that look like the report, then the time of reception.
///
/// Every row must be of the company and of the days of the search. A row that is not means that the site did not
/// do the search that the script sent, so none of its rows counts.
fn listings(find: &Find, rows: &[Row]) -> std::result::Result<Vec<Listing>, String> {
    let (from, to) = around(find.from, find.to)?;
    let mut found: Vec<(bool, DateTime, u64, Listing)> = Vec::new();
    for row in rows {
        if row.ticker != find.company {
            return Err(format!(
                "the report {} is of {:?} and not of {}",
                row.report, row.ticker, find.company
            ));
        }
        if let Some(opens) = row.opens.as_ref().filter(|opens| **opens != row.report) {
            return Err(format!(
                "the row of the report {} opens the report {opens}",
                row.report
            ));
        }
        let number = row
            .report
            .parse::<u64>()
            .map_err(|_| format!("the report {:?} has no number", row.report))?;
        let received = listing::received(&row.received)
            .ok_or_else(|| format!("the report {} has the time {:?}", row.report, row.received))?;
        if !(from..=to).contains(&received.date()) {
            return Err(format!(
                "the report {} is of {}, which is not a day of the search",
                row.report,
                received.date()
            ));
        }
        let quarter = listing::quarter(received.date(), &row.title)
            .ok_or_else(|| format!("the report {} has no quarter", row.report))?;
        found.push((
            listing::is_likely_other(&row.title),
            received,
            number,
            Listing {
                report: row.report.clone(),
                company: find.company.clone(),
                quarter,
                received: listing::text(received),
                title: row.title.clone(),
                address: None,
                rank: 0,
            },
        ));
    }
    found.sort_by_key(|(other, received, number, _)| (*other, *received, *number));
    Ok(found.into_iter().map(|(.., listing)| listing).collect())
}

/// Returns what the page of a document says that it is, if it is not a report in XBRL. A company sometimes sends its
/// press release or a certificate with the title of its report.
fn other_kind(page: &str) -> Option<String> {
    let text = words(page);
    let (_, rest) = text.split_once(KIND_START)?;
    let (kind, _) = rest.split_once(KIND_END)?;
    let kind = kind.trim();
    // A kind of XBRL with another name is a change of the site, and a person must see it.
    (!kind.is_empty() && kind.len() <= LONGEST_KIND && !kind.contains("XBRL"))
        .then(|| kind.to_owned())
}

/// Finds the address of a report in an answer. It can only be a page of the same site.
fn link(answer: &str) -> Option<String> {
    let start = answer.find(REPORT_PAGE)?;
    let link: String = answer[start..]
        .chars()
        .take_while(|next| next.is_ascii_graphic() && !"\"'\\&<>".contains(*next))
        .collect();
    (link.len() > REPORT_PAGE.len()).then_some(link)
}

/// Returns the days of a search: the ones of the reports, with one more at each side. An answer has at most 20
/// reports, so a whole year can be too much.
fn days(jobs: &[Job]) -> std::result::Result<(Date, Date), String> {
    let days = jobs
        .iter()
        .map(|job| {
            job.received
                .get(..10)
                .and_then(|day| day.parse::<Date>().ok())
                .ok_or_else(|| format!("the report {} has no day", job.report))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let (Some(first), Some(last)) = (days.iter().min(), days.iter().max()) else {
        return Err("the group has no reports".to_owned());
    };
    around(*first, *last)
}

/// Returns the days that a search sends for some days: one more at each side. The site can leave out a report of
/// the first or the last day, because it compares with a time.
fn around(first: Date, last: Date) -> std::result::Result<(Date, Date), String> {
    let one = Span::new().days(1);
    match (first.checked_sub(one), last.checked_add(one)) {
        (Ok(from), Ok(to)) => Ok((from, to)),
        _ => Err("the days of the search are wrong".to_owned()),
    }
}

/// Returns the quarter that a report says it has. Both of its facts must agree.
fn quarter(report: &Instance) -> std::result::Result<Quarter, String> {
    let fact = |name| {
        report
            .first(name)
            .ok_or_else(|| format!("the report does not have the fact {name}"))
    };
    let (number, end) = (fact(NUMBER_FACT)?, fact(END_FACT)?);
    // `4D` is the fourth quarter after the audit.
    let digits = number.trim_end_matches(['D', 'd']);
    end.parse::<Date>()
        .ok()
        .and_then(Quarter::of_period_end)
        .filter(|quarter| digits == quarter.number().to_string())
        .ok_or_else(|| format!("the report says quarter {number:?} and the last day {end:?}"))
}

#[cfg(test)]
mod tests;
