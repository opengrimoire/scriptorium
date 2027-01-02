//! Turns an order into the exact work of a run. It never talks to a source.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use jiff::Timestamp;
use scriptorium_protocol::{
    Blocked, Find, GroupBy, Order, Pipeline, Plan, PlanSize, RunId, ScriptState, Seconds, Target,
    Work,
};

use crate::catalog::disk;
use crate::config::Settings;
use crate::definitions::{Definition, sources};
use crate::files::sha256;
use crate::folders::Folders;
use crate::grimoire::Grimoire;
use crate::records::{Listing, Pace, Records, Search};
use crate::{Error, Result};

/// The work of a run, in its order.
#[derive(Clone, Debug)]
pub struct Prepared {
    /// What the person sees and confirms.
    pub plan: Plan,
    /// The source.
    pub definition: Definition,
    /// The groups, with the newest year first.
    pub groups: Vec<Group>,
}

/// Reports that one search finds together, or a search for the reports that the source has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// The company.
    pub company: String,
    /// Year in which the source got the reports, if the source searches by year.
    pub year: Option<String>,
    /// The days of a search for the reports that the source has. Such a group has no reports to get.
    pub find: Option<Find>,
    /// The reports, with the newest first.
    pub jobs: Vec<Job>,
}

/// One report to get.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    /// The company and its quarter.
    pub target: Target,
    /// Identifier at the source.
    pub report: String,
    /// Day and time at the source, as ISO 8601 text.
    pub received: String,
    /// Address of the report, if the source lists it.
    pub address: Option<String>,
}

impl Job {
    /// Makes the work for a listed report.
    #[must_use]
    pub fn new(listing: &Listing) -> Self {
        Self {
            target: Target {
                company: listing.company.clone(),
                quarter: listing.quarter,
            },
            report: listing.report.clone(),
            received: listing.received.clone(),
            address: listing.address.clone(),
        }
    }
}

/// Finds a source of a mode.
///
/// # Errors
///
/// Fails if the source does not exist.
pub fn find_source(practice: bool, id: &str) -> Result<Definition> {
    sources(practice)?
        .into_iter()
        .find(|source| source.id == id)
        .ok_or_else(|| Error::NotFound(format!("the source {id}")))
}

/// Prepares an order.
///
/// # Errors
///
/// Fails if the order names a report that the source did not list.
pub fn prepare(
    folders: &Folders,
    settings: &Settings,
    records: &Records,
    mut order: Order,
    now: Timestamp,
) -> Result<Prepared> {
    let definition = find_source(folders.is_practice(), &order.source)?;
    order.wait = definition.pipeline.allowed(order.wait);
    order.practice = folders
        .is_practice()
        .then(|| order.practice.unwrap_or_default());
    order.targets.sort();
    order.targets.dedup();
    let finds = finds(records, &definition, &mut order)?;
    let listings = by_target(records, definition.id)?;
    // A stopped run can name a quarter that had only another document. There is nothing to get for it.
    let empty = records.targets_of_others(definition.id)?;
    order
        .targets
        .retain(|target| listings.contains_key(target) || !empty.contains(target));
    let mut here: HashMap<String, Option<u64>> = records
        .originals(definition.id)?
        .into_iter()
        .map(|original| (original.report, Some(original.bytes)))
        .collect();
    if let (true, Some(folder)) = (definition.companies.is_empty(), &settings.finance_grimoire) {
        let companies = Grimoire::new(folder.clone()).companies()?;
        here.extend(
            companies
                .into_iter()
                .flat_map(|company| company.reports)
                .map(|report| (report.id, report.size)),
        );
    }
    let versions = if order.later_versions { usize::MAX } else { 1 };
    let mut wanted = Vec::new();
    let mut already_here = 0;
    for target in &order.targets {
        let listings = listings.get(target).ok_or_else(|| {
            Error::NotFound(format!(
                "a report of {} in {}",
                target.company, target.quarter
            ))
        })?;
        for listing in listings.iter().take(versions) {
            if here.contains_key(&listing.report) {
                already_here += 1;
            } else {
                wanted.push((target, listing));
            }
        }
    }
    // The searches go first, because they are few and their answers say what a later run can get.
    let mut groups = finds;
    groups.extend(group(&definition, &wanted));
    let reports: Vec<_> = groups
        .iter()
        .flat_map(|group| &group.jobs)
        .map(|job| job.report.clone())
        .collect();
    let work = Work {
        groups: count(groups.len()),
        reports: count(wanted.len()),
    };
    let room = disk(folders.data()).map(|disk| disk.free.saturating_sub(settings.keep_free()));
    let known: Vec<_> = here.into_values().flatten().collect();
    let sizes = groups.iter().map(|group| count(group.jobs.len())).collect();
    let blocked = blocked(folders, settings, records, &definition, work, now)?;
    let plan = Plan {
        fingerprint: fingerprint(&order, work, &reports, already_here)?,
        earlier: order
            .continues
            .map(|run| records.ended_reports(run))
            .transpose()?
            .unwrap_or_default(),
        since_rest: since_rest(&definition.pipeline, records.pace(definition.id)?, now),
        order,
        work,
        groups: sizes,
        reports,
        already_here,
        size: size(&known, work.reports, room),
        blocked,
    };
    Ok(Prepared {
        plan,
        definition,
        groups,
    })
}

/// Checks the searches of an order, and returns a group for each one that the run must do.
///
/// The order loses the searches that the records already answer, so a run that continues does not send them again:
/// a search of the same days that the same run did or whose answer was cut, because it would be cut again, and a
/// search of days that an earlier search had whole. An earlier search that had its last days near the day of the
/// search can miss reports that came later, so it does not count.
fn finds(records: &Records, definition: &Definition, order: &mut Order) -> Result<Vec<Group>> {
    if order.finds.is_empty() {
        return Ok(Vec::new());
    }
    if !definition.finds {
        return Err(Error::NotFound(format!(
            "a search for reports in the source {}",
            definition.id
        )));
    }
    for find in &order.finds {
        if !definition
            .companies
            .iter()
            .any(|company| company.id == find.company)
        {
            return Err(Error::NotFound(format!("the company {}", find.company)));
        }
        if find.from > find.to {
            return Err(Error::form("a search")(format!(
                "the days of {} go from {} to {}",
                find.company, find.from, find.to
            )));
        }
    }
    let done = records.searches(definition.id)?;
    let continues = order.continues;
    order.finds.sort();
    order.finds.dedup();
    // A search inside another one of the same order asks for reports that the other one gives.
    let all = order.finds.clone();
    order.finds.retain(|find| {
        !all.iter().any(|other| {
            other != find
                && other.company == find.company
                && other.from <= find.from
                && find.to <= other.to
        })
    });
    order
        .finds
        .retain(|find| !done.iter().any(|search| answers(search, find, continues)));
    Ok(order
        .finds
        .iter()
        .map(|find| Group {
            company: find.company.clone(),
            year: None,
            find: Some(find.clone()),
            jobs: Vec::new(),
        })
        .collect())
}

/// Tells whether a search that a run did makes another one useless.
fn answers(search: &Search, find: &Find, continues: Option<RunId>) -> bool {
    if search.find.company != find.company {
        return false;
    }
    // The run that continues already has the answer of its own searches.
    if search.cut || continues == Some(search.run) {
        return search.find == *find;
    }
    // The source writes its times in the time of Mexico, which is behind the time of the records. Two days are
    // more than that difference.
    let settled = search
        .searched
        .to_zoned(jiff::tz::TimeZone::UTC)
        .date()
        .checked_sub(jiff::Span::new().days(2))
        .is_ok_and(|day| search.find.to <= day);
    settled && search.find.from <= find.from && find.to <= search.find.to
}

/// Returns the reports of each quarter. The first one is the one that the map shows, and the others are later versions.
fn by_target(records: &Records, source: &str) -> Result<HashMap<Target, Vec<Listing>>> {
    let mut all: HashMap<_, Vec<_>> = HashMap::new();
    for listing in records.listings(source)? {
        let target = Target {
            company: listing.company.clone(),
            quarter: listing.quarter,
        };
        all.entry(target).or_default().push(listing);
    }
    Ok(all)
}

/// Fewer reports than this say too little about the size of the others.
const FEWEST_KNOWN: usize = 5;

/// Half of the range of the size, in standard deviations. The real size is inside about 19 of 20 times.
const DEVIATIONS: f64 = 2.0;

/// Estimates the size of `reports` from the sizes of the reports that are here.
///
/// The range has two causes: the new reports differ from each other, and the average of a few known reports is not
/// the real one. The second cause is the larger one in a long run.
// The sizes are far below the limit of exact numbers, and the result is an estimate.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn size(known: &[u64], reports: u32, room: Option<u64>) -> Option<PlanSize> {
    if known.len() < FEWEST_KNOWN {
        return None;
    }
    let smallest = known.iter().min()?;
    let amount = known.len() as f64;
    let average = known.iter().map(|bytes| *bytes as f64).sum::<f64>() / amount;
    let squares: f64 = known
        .iter()
        .map(|bytes| (*bytes as f64 - average).powi(2))
        .sum();
    let deviation = (squares / (amount - 1.0)).sqrt();
    let new = f64::from(reports);
    let half = DEVIATIONS * deviation * (new + new * new / amount).sqrt();
    let usual = average * new;
    Some(PlanSize {
        least: ((usual - half) as u64).max(smallest * u64::from(reports)),
        usual: usual as u64,
        most: (usual + half) as u64,
        room,
    })
}

fn blocked(
    folders: &Folders,
    settings: &Settings,
    records: &Records,
    definition: &Definition,
    work: Work,
    now: Timestamp,
) -> Result<Option<Blocked>> {
    let busy = records
        .runs()?
        .iter()
        .any(|run| run.plan.order.source == definition.id && !run.state.is_over());
    let paused = definition
        .pipeline
        .paused_until(&records.refusals(definition.id)?, now);
    Ok(match definition.script {
        ScriptState::Elsewhere => Some(Blocked::Elsewhere),
        ScriptState::Planned | ScriptState::Broken | ScriptState::Retired => {
            Some(Blocked::NoScript)
        }
        ScriptState::Working if busy => Some(Blocked::Busy),
        ScriptState::Working if work.groups == 0 => Some(Blocked::NothingToGet),
        ScriptState::Working => paused
            .map(|until| Blocked::Refused { until })
            .or_else(|| is_full(folders, settings).then_some(Blocked::DiskFull)),
    })
}

/// Tells whether the disk has less free space than the settings keep.
#[must_use]
pub fn is_full(folders: &Folders, settings: &Settings) -> bool {
    lacks_room(folders, settings, 0)
}

/// Tells whether the disk has no room for some more bytes above the space that stays free.
#[must_use]
pub fn lacks_room(folders: &Folders, settings: &Settings, bytes: u64) -> bool {
    disk(folders.data()).is_some_and(|disk| disk.free < settings.keep_free().saturating_add(bytes))
}

/// Puts the reports that one search finds together. The newest year goes first, because the first tries should give
/// the most useful reports.
fn group(definition: &Definition, wanted: &[(&Target, &Listing)]) -> Vec<Group> {
    let place = |company: &str| {
        definition
            .companies
            .iter()
            .position(|known| known.id == company)
    };
    let mut groups: BTreeMap<_, Vec<(&Target, &Listing)>> = BTreeMap::new();
    for (target, listing) in wanted {
        let year = match definition.pipeline.group_by {
            GroupBy::Company => None,
            GroupBy::CompanyYear => listing.received.get(..4),
        };
        groups
            .entry((
                std::cmp::Reverse(year),
                place(&target.company),
                &target.company,
            ))
            .or_default()
            .push((target, listing));
    }
    groups
        .into_iter()
        .map(|((year, _, company), mut reports)| {
            reports.sort_by_key(|(target, _)| std::cmp::Reverse(target.quarter));
            Group {
                company: company.clone(),
                year: year.0.map(str::to_owned),
                find: None,
                jobs: reports
                    .into_iter()
                    .map(|(_, listing)| Job::new(listing))
                    .collect(),
            }
        })
        .collect()
}

fn fingerprint(order: &Order, work: Work, reports: &[String], already_here: u32) -> Result<String> {
    let text =
        serde_json::to_vec(&(order, work, reports, already_here)).map_err(Error::form("a plan"))?;
    Ok(sha256(&text))
}

/// Returns the requests since the last rest. A quiet time as long as a rest counts as one.
#[must_use]
pub fn since_rest(pipeline: &Pipeline, pace: Option<Pace>, now: Timestamp) -> u32 {
    let (Some(pace), Some(rest)) = (pace, pipeline.rest) else {
        return 0;
    };
    let quiet = now.as_millisecond() - pace.last_request.as_millisecond();
    if quiet >= i64::from(rest.wait.to.as_millis()) {
        0
    } else {
        pace.since_rest
    }
}

/// Returns how long to wait before a request. A clock that went back gives the whole wait.
#[must_use]
pub fn left_to_wait(pace: Option<Pace>, wait: Seconds, times: u32, now: Timestamp) -> u64 {
    let wait = u64::from(wait.as_millis()) * u64::from(times);
    let Some(pace) = pace else {
        return 0;
    };
    match u64::try_from(now.as_millisecond() - pace.last_request.as_millisecond()) {
        Ok(passed) => wait.saturating_sub(passed),
        Err(_) => wait,
    }
}

/// Returns the path of an original below the folder of the originals.
///
/// # Errors
///
/// Fails if a name could leave the folder. The source gives the names, so they can have any text.
pub fn original_path(definition: &Definition, job: &Job) -> Result<String> {
    let quarter = job.target.quarter.to_string();
    let ending = definition
        .file_ending
        .as_deref()
        .ok_or_else(|| Error::form(definition.id)("the ending of its files is missing"))?;
    let file = format!("{}.{ending}", job.report);
    join(&[definition.id, &job.target.company, &quarter, &file])
}

/// Returns the path of one of the files of a report that has a folder. The end of its address is its name.
///
/// # Errors
///
/// Fails if a name could leave the folder.
pub fn file_path(definition: &Definition, job: &Job, address: &str) -> Result<String> {
    let quarter = job.target.quarter.to_string();
    let name = address.rsplit('/').next().unwrap_or_default();
    join(&[
        definition.id,
        &job.target.company,
        &quarter,
        &job.report,
        name,
    ])
}

fn join(parts: &[&str]) -> Result<String> {
    for part in parts {
        let safe = !part.starts_with('.')
            && !part.is_empty()
            && part.len() <= 128
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte));
        if !safe {
            return Err(Error::form("a name")(format!("{part:?} is not safe")));
        }
    }
    Ok(parts.join("/"))
}

/// Returns the full path of an original.
#[must_use]
pub fn full_path(folders: &Folders, path: &str) -> PathBuf {
    path.split('/')
        .fold(folders.originals(), |folder, part| folder.join(part))
}

fn count(length: usize) -> u32 {
    u32::try_from(length).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;
    use scriptorium_protocol::Wait;

    use super::*;
    use crate::records::Original;

    fn target(company: &str, quarter: &str) -> Target {
        Target {
            company: company.to_owned(),
            quarter: quarter.parse().unwrap(),
        }
    }

    fn listing(company: &str, quarter: &str, received: &str, rank: u32) -> Listing {
        Listing {
            report: format!("{company}-{quarter}-{rank}"),
            company: company.to_owned(),
            quarter: quarter.parse().unwrap(),
            received: received.to_owned(),
            title: "Report".to_owned(),
            address: None,
            rank,
        }
    }

    fn setup() -> (tempfile::TempDir, Folders, Records) {
        let folder = tempfile::tempdir().unwrap();
        let folders = Folders::new(folder.path(), folder.path(), false);
        let mut records = Records::open(&folders.records()).unwrap();
        records
            .add_listings(
                "cnbv",
                &[
                    listing("WALMEX", "2024-Q4", "2025-02-13T10:00", 1),
                    listing("WALMEX", "2024-Q4", "2025-01-13T10:00", 2),
                    listing("WALMEX", "2025-Q1", "2025-04-24T10:00", 1),
                    listing("WALMEX", "2024-Q3", "2024-10-24T10:00", 1),
                    listing("AMX", "2025-Q1", "2025-04-24T10:00", 1),
                ],
            )
            .unwrap();
        (folder, folders, records)
    }

    fn order(targets: &[(&str, &str)]) -> Order {
        Order {
            source: "cnbv".to_owned(),
            targets: targets.iter().map(|(a, b)| target(a, b)).collect(),
            wait: Wait {
                from: Seconds::whole(1),
                to: Seconds::whole(2),
            },
            review: true,
            later_versions: false,
            finds: Vec::new(),
            continues: None,
            practice: Some(scriptorium_protocol::Practice::Good),
        }
    }

    #[test]
    fn a_plan_groups_the_reports_and_respects_the_limit() {
        let (_folder, folders, records) = setup();
        let now = Timestamp::now();
        let settings = Settings::default();
        let all = order(&[
            ("WALMEX", "2024-Q3"),
            ("AMX", "2025-Q1"),
            ("WALMEX", "2024-Q4"),
            ("WALMEX", "2025-Q1"),
            ("WALMEX", "2025-Q1"),
        ]);
        let prepared = prepare(&folders, &settings, &records, all, now).unwrap();
        let shown: Vec<_> = prepared
            .groups
            .iter()
            .map(|group| {
                let jobs: Vec<_> = group.jobs.iter().map(|job| job.report.as_str()).collect();
                (group.company.as_str(), group.year.as_deref(), jobs)
            })
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "WALMEX",
                    Some("2025"),
                    vec!["WALMEX-2025-Q1-1", "WALMEX-2024-Q4-1"]
                ),
                ("AMX", Some("2025"), vec!["AMX-2025-Q1-1"]),
                ("WALMEX", Some("2024"), vec!["WALMEX-2024-Q3-1"]),
            ]
        );
        let plan = prepared.plan;
        assert_eq!((plan.work.groups, plan.work.reports), (3, 4));
        assert_eq!(plan.order.wait.from, Seconds::whole(30));
        assert_eq!(plan.order.practice, None, "a real source has no practice");
        assert_eq!(plan.blocked, None);
        let again = prepare(&folders, &settings, &records, plan.order.clone(), now).unwrap();
        assert_eq!(again.plan.fingerprint, plan.fingerprint);
        let unknown = order(&[("WALMEX", "2019-Q1")]);
        assert!(prepare(&folders, &settings, &records, unknown, now).is_err());
    }

    #[test]
    fn the_size_comes_from_the_reports_that_are_here() {
        const MEGABYTE: u64 = 1_000_000;
        let even = [MEGABYTE; 5];
        assert_eq!(size(&even[1..], 10, None), None, "too few to know");
        let exact = size(&even, 10, None).unwrap();
        assert_eq!(
            [exact.least, exact.usual, exact.most],
            [10 * MEGABYTE; 3],
            "equal reports have no range"
        );
        assert!(!exact.may_not_fit(), "the free space is not known");

        // The average is 2 MB, and the deviation is the square root of 2.5 MB.
        let mixed = [0, MEGABYTE, 2 * MEGABYTE, 3 * MEGABYTE, 4 * MEGABYTE];
        let range = |reports, room| size(&mixed, reports, Some(room)).unwrap();
        let long = range(400, 1200 * MEGABYTE);
        assert_eq!(long.usual, 800 * MEGABYTE);
        assert_eq!(long.most / MEGABYTE, 1369);
        assert_eq!(long.least / MEGABYTE, 230);
        assert!(long.may_not_fit(), "the high end is over the space");
        assert!(!range(400, 1400 * MEGABYTE).may_not_fit());
        assert_eq!(range(1, 0).least, 0, "a size is never below zero");
        assert_eq!(range(0, 0).most, 0);
        assert!(!range(0, 0).may_not_fit());
    }

    #[test]
    fn a_plan_says_the_space_that_a_run_can_use() {
        let (_folder, folders, mut records) = setup();
        let now = Timestamp::now();
        let plan = |records: &Records, keep_free_megabytes| {
            let settings = Settings {
                keep_free_megabytes,
                ..Settings::default()
            };
            prepare(
                &folders,
                &settings,
                records,
                order(&[("AMX", "2025-Q1")]),
                now,
            )
            .unwrap()
            .plan
        };
        let first = plan(&records, 0);
        assert_eq!(first.size, None, "no report is here");
        let run = records.start_run(&first, now).unwrap();
        for number in 0..FEWEST_KNOWN {
            let original = Original {
                report: format!("known-{number}"),
                target: target("WALMEX", "2024-Q4"),
                path: format!("cnbv/{number}.zip"),
                bytes: 3000,
                checksum: String::new(),
                address: String::new(),
                saved: now,
                script: String::new(),
            };
            records.add_original(run, "cnbv", &original).unwrap();
        }
        let size = plan(&records, 0).size.unwrap();
        assert_eq!(size.usual, 3000);
        assert!(!size.may_not_fit());
        let full = plan(&records, u64::MAX).size.unwrap();
        // A system without a measure of its disk knows no room, so it gives no warning.
        let measured = disk(folders.data()).is_some();
        assert_eq!(
            full.room,
            measured.then_some(0),
            "the settings keep all the space"
        );
        assert_eq!(full.may_not_fit(), measured);
    }

    #[test]
    fn a_plan_gets_the_later_versions_only_if_the_order_says_it() {
        let (_folder, folders, records) = setup();
        let plan = |later_versions| {
            let order = Order {
                later_versions,
                ..order(&[("WALMEX", "2024-Q4"), ("AMX", "2025-Q1")])
            };
            prepare(
                &folders,
                &Settings::default(),
                &records,
                order,
                Timestamp::now(),
            )
            .unwrap()
            .plan
        };
        let (first, all) = (plan(false), plan(true));
        assert_eq!(first.reports, ["WALMEX-2024-Q4-1", "AMX-2025-Q1-1"]);
        assert_eq!(
            all.reports,
            ["WALMEX-2024-Q4-1", "WALMEX-2024-Q4-2", "AMX-2025-Q1-1"]
        );
        assert_eq!((all.work.groups, all.work.reports), (2, 3));
        assert_ne!(first.fingerprint, all.fingerprint);
    }

    #[test]
    fn a_wait_counts_from_the_last_request_of_any_run() {
        let last: Timestamp = "2026-12-25T12:00:00Z".parse().unwrap();
        let pace = Some(Pace {
            last_request: last,
            since_rest: 40,
        });
        let left = |seconds: i64| {
            left_to_wait(
                pace,
                Seconds::whole(30),
                2,
                last.checked_add(seconds.seconds()).unwrap(),
            )
        };
        assert_eq!([0, 45, 60, 90].map(left), [60_000, 15_000, 0, 0]);
        assert_eq!(left(-5000), 60_000, "a clock that went back");
        assert_eq!(left_to_wait(None, Seconds::whole(30), 1, last), 0);
        let pipeline = find_source(false, "cnbv").unwrap().pipeline;
        let since = |seconds: i64| {
            since_rest(
                &pipeline,
                pace,
                last.checked_add(seconds.seconds()).unwrap(),
            )
        };
        assert_eq!([0, 1079, 1080, -9].map(since), [40, 40, 0, 40]);
    }

    #[test]
    fn a_refusal_blocks_the_next_run_for_a_time() {
        let (_folder, folders, mut records) = setup();
        let refusal: Timestamp = "2026-12-28T17:56:00Z".parse().unwrap();
        let blocked = |records: &Records, minutes: i64| {
            prepare(
                &folders,
                &Settings::default(),
                records,
                order(&[("AMX", "2025-Q1")]),
                refusal.checked_add(minutes.minutes()).unwrap(),
            )
            .unwrap()
            .plan
            .blocked
        };
        assert_eq!(blocked(&records, 0), None);
        records.add_refusal("cnbv", refusal, "403").unwrap();
        let until = refusal.checked_add(30.minutes()).unwrap();
        let paused = Some(Blocked::Refused { until });
        assert_eq!([0, 29].map(|at| blocked(&records, at)), [paused, paused]);
        assert_eq!(blocked(&records, 30), None);
    }

    #[test]
    fn a_name_of_the_source_cannot_leave_the_folder() {
        let definition = find_source(false, "cnbv").unwrap();
        let path = |report: &str| {
            original_path(
                &definition,
                &Job {
                    target: target("AMX", "2025-Q1"),
                    report: report.to_owned(),
                    received: String::new(),
                    address: None,
                },
            )
        };
        assert_eq!(path("477523").unwrap(), "cnbv/AMX/2025-Q1/477523.zip");
        for name in ["../a", "a/b", "", ".a", "a\\b", "a b", "a:b", "é"] {
            assert!(path(name).is_err(), "{name}");
        }
    }

    fn find(company: &str, from: &str, to: &str) -> Find {
        Find {
            company: company.to_owned(),
            from: from.parse().unwrap(),
            to: to.parse().unwrap(),
        }
    }

    #[test]
    fn a_search_is_a_group_without_reports_that_goes_first() {
        let (_folder, folders, records) = setup();
        let now: Timestamp = "2026-12-27T12:00:00Z".parse().unwrap();
        let settings = Settings::default();
        let mut wanted = order(&[("WALMEX", "2025-Q1")]);
        wanted.finds = vec![
            find("WALMEX", "2026-07-01", "2026-12-20"),
            find("AMX", "2026-01-01", "2026-06-30"),
            find("AMX", "2026-01-01", "2026-06-30"),
            // The days of this one are inside another search of the order.
            find("WALMEX", "2026-08-01", "2026-09-30"),
        ];
        let prepared = prepare(&folders, &settings, &records, wanted.clone(), now).unwrap();
        assert_eq!(prepared.plan.blocked, None);
        assert_eq!(prepared.plan.groups, [0, 0, 1]);
        assert_eq!(
            prepared.plan.work,
            Work {
                groups: 3,
                reports: 1
            }
        );
        assert_eq!(
            prepared.plan.order.finds,
            [
                find("AMX", "2026-01-01", "2026-06-30"),
                find("WALMEX", "2026-07-01", "2026-12-20"),
            ]
        );
        assert_eq!(
            prepared.groups[0].find,
            prepared.plan.order.finds.first().cloned()
        );
        assert!(prepared.groups[0].jobs.is_empty());

        // The searches are a part of what the person confirms.
        wanted.finds.pop();
        wanted.finds.pop();
        wanted.finds.pop();
        let other = prepare(&folders, &settings, &records, wanted.clone(), now).unwrap();
        assert_ne!(other.plan.fingerprint, prepared.plan.fingerprint);

        // A run can have only searches.
        wanted.targets.clear();
        let only = prepare(&folders, &settings, &records, wanted, now).unwrap();
        assert_eq!((only.plan.blocked, only.plan.groups), (None, vec![0]));
    }

    #[test]
    fn a_search_that_the_records_answer_is_not_sent_again() {
        let (_folder, folders, mut records) = setup();
        let now: Timestamp = "2026-12-27T12:00:00Z".parse().unwrap();
        let settings = Settings::default();
        let mut first = order(&[]);
        first.finds = vec![find("WALMEX", "2025-07-01", "2026-06-30")];
        let prepared = prepare(&folders, &settings, &records, first, now).unwrap();
        let run = records.start_run(&prepared.plan, now).unwrap();
        let mut add = |find: Find, cut: bool| {
            let search = Search {
                find,
                found: 2,
                cut,
                searched: now,
                run,
            };
            records.add_search("cnbv", &search).unwrap();
        };
        add(find("WALMEX", "2025-07-01", "2026-06-30"), false);
        add(find("AMX", "2026-07-01", "2026-12-31"), false);
        add(find("AMX", "2026-01-01", "2026-06-30"), true);
        // A search of the same days takes the place of the earlier one.
        add(find("AMX", "2026-01-01", "2026-06-30"), true);
        assert_eq!(records.searches("cnbv").unwrap().len(), 3);

        let kept = |finds: Vec<Find>, continues: Option<RunId>| {
            let mut wanted = order(&[]);
            wanted.finds = finds;
            wanted.continues = continues;
            prepare(&folders, &settings, &records, wanted, now)
                .unwrap()
                .plan
                .order
                .finds
        };
        // Days inside an earlier search that ended long before it was sent.
        assert_eq!(
            kept(vec![find("WALMEX", "2026-01-01", "2026-03-31")], None),
            []
        );
        // Days that the earlier search did not have.
        let wider = find("WALMEX", "2025-01-01", "2026-03-31");
        assert_eq!(kept(vec![wider.clone()], None), [wider]);
        // The earlier search had days after the day when it was sent, so a report can have come later.
        let late = find("AMX", "2026-07-01", "2026-12-31");
        assert_eq!(kept(vec![late.clone()], None), std::slice::from_ref(&late));
        // The run that did this search has its answer.
        assert_eq!(kept(vec![late], Some(run)), []);
        // An answer that was cut does not say what the days inside it have. The same days would be cut again.
        let inside = find("AMX", "2026-01-01", "2026-03-31");
        assert_eq!(kept(vec![inside.clone()], None), [inside]);
        assert_eq!(
            kept(vec![find("AMX", "2026-01-01", "2026-06-30")], None),
            []
        );
    }

    #[test]
    fn a_search_needs_a_source_that_has_it_and_a_known_company() {
        let (_folder, folders, records) = setup();
        let now = Timestamp::now();
        let settings = Settings::default();
        let plan = |source: &str, find: Find| {
            let mut wanted = order(&[]);
            source.clone_into(&mut wanted.source);
            wanted.finds = vec![find];
            prepare(&folders, &settings, &records, wanted, now).map(|prepared| prepared.plan)
        };
        let days = ("2026-01-01", "2026-06-30");
        assert!(matches!(
            plan("sec", find("WALMEX", days.0, days.1)),
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            plan("cnbv", find("OTHER", days.0, days.1)),
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            plan("cnbv", find("WALMEX", days.1, days.0)),
            Err(Error::Form { .. })
        ));
        assert!(plan("cnbv", find("WALMEX", days.0, days.1)).is_ok());
    }
}
