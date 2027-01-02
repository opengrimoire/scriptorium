//! The tracked files that describe each source, and the limits that no file can change.

use serde::Deserialize;
use serde::de::DeserializeOwned;

use scriptorium_protocol::{Each, Localized, Pipeline, Quarter, ScriptState, Seconds, Wait};

use crate::check::Rules;
use crate::{Error, Result};

/// The limit of a source, below what we know or believe that its server accepts.
///
/// These values are in the code on purpose. A file can make a run slower, never faster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limit {
    /// Shortest time between a refusal and the start of a run.
    after_refusal: Seconds,
    /// Longest wait of a run after a refusal, before it tries one time more. The shortest is `after_refusal`.
    longest_after_refusal: Seconds,
    /// Shortest wait between two requests.
    shortest_wait: Seconds,
    /// Rests that the source needs.
    rest: Option<LimitRest>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LimitRest {
    /// Most requests between two rests.
    every: u32,
    /// Shortest rest.
    shortest: Seconds,
}

/// CNBV does not publish a limit. It refused us after 651 requests at about 3 seconds each. After a refusal, it
/// answered again 27 minutes later one time, and some hours later another time. With 2 to 5 minutes between requests,
/// it refused 3 of 1453, with no relation to the pace or the count, and the same request passed 30 minutes later or more.
const CNBV: Limit = Limit {
    after_refusal: Seconds::whole(30 * 60),
    longest_after_refusal: Seconds::whole(45 * 60),
    shortest_wait: Seconds::whole(30),
    rest: Some(LimitRest {
        every: 100,
        shortest: Seconds::whole(720),
    }),
};

/// The SEC publishes its limit, 10 requests per second. This is 8, to stay clearly below it. It also says that it
/// answers again when the requests stay below the limit for 10 minutes. The pause is twice that.
const SEC: Limit = Limit {
    after_refusal: Seconds::whole(20 * 60),
    longest_after_refusal: Seconds::whole(30 * 60),
    shortest_wait: Seconds::millis(125),
    rest: None,
};

/// The invented source uses no network. Its short waits and its short pause only show how a run works.
const PRACTICE: Limit = Limit {
    after_refusal: Seconds::whole(20),
    longest_after_refusal: Seconds::whole(30),
    shortest_wait: Seconds::whole(1),
    rest: None,
};

/// A source, as its tracked files describe it.
#[derive(Clone, Debug)]
pub struct Definition {
    /// Short name.
    pub id: &'static str,
    /// Name for people.
    pub name: Localized,
    /// Page of the source for people.
    pub site: String,
    /// Region of its companies.
    pub region: String,
    /// First quarter that the source can have, if its lists are not here from the start.
    pub first_quarter: Option<Quarter>,
    /// Whether a run can search for the reports that the source has of a company.
    pub finds: bool,
    /// What the script can do now.
    pub script: ScriptState,
    /// The steps, with the limit of the code.
    pub pipeline: Pipeline,
    /// Data that is not a report.
    pub datasets: Vec<DatasetFile>,
    /// Ending of the names of its original files, if each report has one file.
    pub file_ending: Option<String>,
    /// Name that the program tells the source, if this program sends the requests.
    pub client: Option<String>,
    /// The companies, if the file of the source lists them.
    pub companies: Vec<CompanyFile>,
    /// How its numbers relate to each other, if this program checks them.
    pub rules: Option<Rules>,
}

impl Definition {
    /// Tells whether each report has a folder with several files, and not one file.
    #[must_use]
    pub const fn has_folders(&self) -> bool {
        self.file_ending.is_none()
    }
}

/// Data that is not a report, in the folder of another program.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatasetFile {
    /// Name for people.
    pub name: Localized,
    /// Folder of the files.
    pub folder: String,
    /// Name of the file in each folder below it. Without it, all the files of the folder count.
    pub file: Option<String>,
}

/// A company of a tracked file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanyFile {
    /// Identifier at the source.
    pub id: String,
    /// Common name.
    pub name: String,
}

/// A region of the map.
#[derive(Clone, Debug)]
pub struct RegionName {
    /// Short name.
    pub id: String,
    /// Name for people.
    pub name: Localized,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceFile {
    name: Localized,
    site: String,
    region: String,
    first_quarter: Option<Quarter>,
    script: ScriptState,
    #[serde(default)]
    finds: bool,
    file_ending: Option<String>,
    client: Option<String>,
    pipeline: Pipeline,
    #[serde(default)]
    datasets: Vec<DatasetFile>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompaniesFile {
    company: Vec<CompanyFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegionsFile {
    region: Vec<RegionEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegionEntry {
    id: String,
    en: String,
    es: String,
}

/// Returns the sources of a mode.
///
/// # Errors
///
/// Fails if a tracked file has a wrong form, or is faster than the limit of its source.
pub fn sources(practice: bool) -> Result<Vec<Definition>> {
    if practice {
        return Ok(vec![definition(
            "practice",
            include_str!("../../../sources/practice/source.toml"),
            Some(include_str!("../../../sources/practice/companies.toml")),
            Some(include_str!("../../../sources/practice/checks.toml")),
            PRACTICE,
        )?]);
    }
    Ok(vec![
        definition(
            "sec",
            include_str!("../../../sources/sec/source.toml"),
            None,
            None,
            SEC,
        )?,
        definition(
            "cnbv",
            include_str!("../../../sources/cnbv/source.toml"),
            Some(include_str!("../../../sources/cnbv/companies.toml")),
            Some(include_str!("../../../sources/cnbv/checks.toml")),
            CNBV,
        )?,
    ])
}

/// Returns the names of all regions, in the order of the map.
///
/// # Errors
///
/// Fails if the tracked file has a wrong form.
pub fn regions() -> Result<Vec<RegionName>> {
    let file: RegionsFile = parse(
        "regions.toml",
        include_str!("../../../sources/regions.toml"),
    )?;
    Ok(file
        .region
        .into_iter()
        .map(|entry| RegionName {
            id: entry.id,
            name: Localized {
                en: entry.en,
                es: entry.es,
            },
        })
        .collect())
}

fn definition(
    id: &'static str,
    source: &str,
    companies: Option<&str>,
    rules: Option<&str>,
    limit: Limit,
) -> Result<Definition> {
    let file: SourceFile = parse(id, source)?;
    let companies: CompaniesFile = companies
        .map(|text| parse(id, text))
        .transpose()?
        .unwrap_or_default();
    let pipeline = within(limit, file.pipeline).map_err(Error::form(id))?;
    Ok(Definition {
        id,
        name: file.name,
        site: file.site,
        region: file.region,
        first_quarter: file.first_quarter,
        script: file.script,
        finds: file.finds,
        pipeline,
        file_ending: file.file_ending,
        client: file.client,
        datasets: file.datasets,
        companies: companies.company,
        rules: rules.map(|text| Rules::read(id, text)).transpose()?,
    })
}

/// Puts the limit in a pipeline, and refuses one that is faster.
fn within(limit: Limit, mut pipeline: Pipeline) -> std::result::Result<Pipeline, &'static str> {
    if pipeline.wait.from < limit.shortest_wait || pipeline.wait.to < pipeline.wait.from {
        return Err("the wait is shorter than the limit in the code");
    }
    if let Some(limit) = limit.rest {
        let enough = pipeline.rest.is_some_and(|rest| {
            (1..=limit.every).contains(&rest.every) && rest.wait.from >= limit.shortest
        });
        if !enough {
            return Err("the rests are shorter than the limit in the code");
        }
    }
    if pipeline
        .rest
        .is_some_and(|rest| rest.every == 0 || rest.wait.to < rest.wait.from)
    {
        return Err("the rests have no sense");
    }
    let session = pipeline.cost(Each::Session).requests;
    if pipeline.session.is_some() != (session > 0) {
        return Err("a session needs its step, and the step needs a session");
    }
    let shortest_unit = session.saturating_add(pipeline.together(u32::MAX));
    if pipeline.session.is_some() && pipeline.rest.is_some_and(|rest| shortest_unit > rest.every) {
        return Err("a session with one report must fit between two rests");
    }
    if pipeline
        .steps
        .iter()
        .any(|step| step.kind.is_request() != (step.requests > 0 && step.wait_times > 0))
    {
        return Err("a request needs a wait, and another step has none");
    }
    pipeline.shortest_wait = limit.shortest_wait;
    pipeline.after_refusal = limit.after_refusal;
    pipeline.try_again = Wait {
        from: limit.after_refusal,
        to: limit.longest_after_refusal.max(limit.after_refusal),
    };
    Ok(pipeline)
}

/// Reads a tracked file.
pub(crate) fn parse<T: DeserializeOwned>(what: &str, text: &str) -> Result<T> {
    toml::from_str(text).map_err(Error::form(what))
}

#[cfg(test)]
mod tests {
    use scriptorium_protocol::{Wait, Work};

    use super::*;

    fn find(id: &str) -> Definition {
        let mut all = sources(false).unwrap();
        all.extend(sources(true).unwrap());
        all.into_iter().find(|source| source.id == id).unwrap()
    }

    #[test]
    fn all_tracked_files_respect_the_limits() {
        let regions = regions().unwrap();
        for id in ["sec", "cnbv", "practice"] {
            let source = find(id);
            assert!(regions.iter().any(|region| region.id == source.region));
            assert!(source.pipeline.wait.from >= source.pipeline.shortest_wait);
            // The try after a refusal never comes before a person could continue, and its moment is random.
            let again = source.pipeline.try_again;
            assert!(again.from >= source.pipeline.after_refusal && again.is_random());
            assert_eq!(source.script, ScriptState::Working);
            assert!(source.client.is_some() || id == "practice");
            if source.file_ending.is_some() {
                assert!(source.pipeline.requests().all(|step| step.requests == 1));
            }
        }
    }

    #[test]
    fn all_of_mexico_needs_1410_requests_and_about_22_hours() {
        let pipeline = find("cnbv").pipeline;
        let work = Work {
            groups: 110,
            reports: 428,
        };
        let estimate = pipeline.estimate(&work.even(), pipeline.wait, 0);
        assert_eq!(estimate.requests, 1410);
        assert!((22.0..23.0).contains(&(estimate.usual / 3600.0)));
    }

    #[test]
    fn the_sec_stays_below_its_public_limit_with_a_fixed_wait() {
        let mut pipeline = find("sec").pipeline;
        assert!(!pipeline.wait.is_random());
        pipeline.wait.from = Seconds::millis(100);
        assert!(within(SEC, pipeline).is_err());
    }

    #[test]
    fn a_file_cannot_be_faster_than_the_limit() {
        let good = find("cnbv").pipeline;
        assert!(within(CNBV, good.clone()).is_ok());
        let mut fast = good.clone();
        fast.wait = Wait {
            from: Seconds::whole(29),
            to: Seconds::whole(60),
        };
        assert!(within(CNBV, fast).is_err());
        let mut restless = good.clone();
        restless.rest = None;
        assert!(within(CNBV, restless).is_err());
        let mut long = good;
        if let Some(rest) = &mut long.rest {
            rest.every = 101;
        }
        assert!(within(CNBV, long).is_err());
    }
}
