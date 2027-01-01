//! Reads the numbers of saved reports, and compares them with each other. It never contacts a source.
//!
//! A source that has no second place with the same numbers can only agree with itself. A check that fails is a mark for a
//! person, not an error: companies correct their numbers, and the original always stays as it came.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;

use jiff::{Timestamp, ToSpan};
use scriptorium_protocol::{Check, Finding, Period, Quarter, Rule};
use serde::Deserialize;

use crate::definitions::{Definition, parse};
use crate::files::sha256;
use crate::folders::Folders;
use crate::plan::full_path;
use crate::records::{Checked, Original, Records};
use crate::rows::Exact;
use crate::xbrl::{Instance, RawFact};
use crate::{Error, Result, cnbv, practice};

/// Version of this code and of the code that reads the files. A new one checks all the reports again.
const CODE: u32 = 1;

/// Earlier quarters that can have the same numbers. A report repeats those of one year before.
const QUARTERS: i32 = 4;

/// Most findings of one report that the records keep. The count has all of them.
const MOST_FINDINGS: usize = 50;

/// The relations between the numbers of a source, from its tracked file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    balance: Balance,
    #[serde(default)]
    sums: Vec<Sum>,
    #[serde(default)]
    changes: Vec<Change>,
    /// Checksum of the tracked file.
    #[serde(skip)]
    checksum: String,
}

/// The two sides of the balance sheet.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Balance {
    assets: String,
    /// What the company owes and what belongs to its owners.
    others: String,
}

/// A total and its lines.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sum {
    total: String,
    add: Vec<String>,
    #[serde(default)]
    subtract: Vec<String>,
}

/// A balance and what changes it in a period.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    balance: String,
    change: String,
}

impl Rules {
    /// Reads the tracked file of a source.
    ///
    /// # Errors
    ///
    /// Fails if it has a wrong form.
    pub fn read(source: &str, text: &str) -> Result<Self> {
        let rules: Self = parse(source, text)?;
        Ok(Self {
            checksum: sha256(text.as_bytes()),
            ..rules
        })
    }
}

/// What a number is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Key {
    tag: String,
    period: Period,
    unit: String,
}

impl Key {
    fn of(&self, tag: &str) -> Self {
        Self {
            tag: tag.to_owned(),
            ..self.clone()
        }
    }

    fn at(&self, tag: &str, period: Period) -> Self {
        Self {
            period,
            ..self.of(tag)
        }
    }

    fn finding(&self, rule: Rule, stated: String, expected: Option<Exact>) -> Finding {
        Finding {
            rule,
            tag: self.tag.clone(),
            period: self.period,
            unit: self.unit.clone(),
            stated,
            expected: expected.map(|number| number.to_string()),
            earlier: None,
        }
    }
}

/// A number, and how far from it the exact one can be.
#[derive(Clone, Copy, Debug)]
struct Amount {
    value: Exact,
    margin: Exact,
}

impl Amount {
    /// Reads a fact, or gives none if its text is not a number.
    fn read(text: &str, decimals: Option<i32>) -> Option<Self> {
        Some(Self {
            value: text.trim().parse().ok()?,
            margin: decimals.map_or(Some(Exact::ZERO), Exact::half_unit)?,
        })
    }

    fn plus(self, other: Self) -> Option<Self> {
        Some(Self {
            value: self.value.plus(other.value)?,
            // A line without an amount has nothing to round.
            margin: if other.value == Exact::ZERO {
                self.margin
            } else {
                self.margin.plus(other.margin)?
            },
        })
    }

    fn minus(self, other: Self) -> Option<Self> {
        self.plus(Self {
            value: other.value.negated(),
            ..other
        })
    }

    /// Tells whether two numbers agree, or gives none if they are too large to compare.
    fn agrees(self, other: Self) -> Option<bool> {
        let distance = self.value.plus(other.value.negated())?;
        distance.is_within(self.margin.plus(other.margin)?)
    }
}

/// The numbers of one report.
#[derive(Debug, Default)]
struct Numbers {
    /// The numbers of the whole company.
    amounts: BTreeMap<Key, Amount>,
    /// Names that the report uses for the whole company, in any period.
    tags: HashSet<String>,
    /// Lines that the report leaves empty on purpose.
    empty: HashSet<Key>,
    /// What is already wrong before any comparison between lines.
    findings: Vec<Finding>,
}

impl Numbers {
    fn new(facts: Vec<RawFact>) -> Self {
        let mut numbers = Self::default();
        let mut stated: HashMap<Key, Amount> = HashMap::new();
        let mut repeated = Vec::new();
        for fact in facts {
            let Some(unit) = fact.unit else {
                continue;
            };
            let key = Key {
                tag: fact.tag,
                period: fact.period,
                unit,
            };
            let is_whole = fact.dimensions.is_empty();
            if is_whole {
                numbers.tags.insert(key.tag.clone());
            }
            let Some(text) = fact.value else {
                if is_whole {
                    numbers.empty.insert(key);
                }
                continue;
            };
            let Some(amount) = Amount::read(&text, fact.decimals) else {
                numbers
                    .findings
                    .push(key.finding(Rule::Number, text.trim().to_owned(), None));
                continue;
            };
            if !is_whole {
                continue;
            }
            match stated.entry(key) {
                Entry::Vacant(place) => {
                    place.insert(amount);
                }
                Entry::Occupied(mut place) => {
                    let first = *place.get();
                    if first.agrees(amount) == Some(false) {
                        repeated.push(place.key().finding(
                            Rule::Repeated,
                            first.value.to_string(),
                            Some(amount.value),
                        ));
                    } else if first.margin.is_within(amount.margin) == Some(false) {
                        place.insert(amount);
                    }
                }
            }
        }
        numbers.findings.extend(repeated);
        numbers.amounts = stated.into_iter().collect();
        numbers
    }

    fn named<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = (&'a Key, Amount)> {
        self.amounts
            .iter()
            .filter(move |(key, _)| key.tag == tag)
            .map(|(key, amount)| (key, *amount))
    }

    /// Adds the lines of a total. It gives none if the report does not state all of them for this period, because a
    /// short summary of other periods can leave some out.
    fn sum(&self, key: &Key, rule: &Sum) -> Option<Amount> {
        let mut sum = Amount {
            value: Exact::ZERO,
            margin: Exact::ZERO,
        };
        let mut has_lines = false;
        let added = rule.add.iter().map(|tag| (tag, true));
        let subtracted = rule.subtract.iter().map(|tag| (tag, false));
        for (tag, is_added) in added.chain(subtracted) {
            let line = key.of(tag);
            if let Some(amount) = self.amounts.get(&line) {
                has_lines = true;
                sum = if is_added {
                    sum.plus(*amount)?
                } else {
                    sum.minus(*amount)?
                };
            } else if self.tags.contains(tag) && !self.empty.contains(&line) {
                return None;
            }
        }
        has_lines.then_some(sum)
    }

    /// Returns the balance that a change should give at its end, and the place of the balance that the report states.
    fn after(&self, key: &Key, change: Amount, rule: &Change) -> Option<(Key, Amount)> {
        let before = key.period.start?.checked_sub(1.day()).ok()?;
        let on = |end| key.at(&rule.balance, Period { end, start: None });
        let start = self.amounts.get(&on(before))?;
        Some((on(key.period.end), start.plus(change)?))
    }
}

/// A report that is compared with later ones.
struct Earlier<'a> {
    report: &'a str,
    numbers: &'a Numbers,
}

/// The comparisons of one report.
#[derive(Default)]
struct Tally {
    passed: u32,
    failed: u32,
    changed: u32,
    findings: Vec<Finding>,
}

impl Tally {
    /// Counts one comparison. One that is not possible does not count. A difference with an earlier report is a
    /// change, and any other one is a failure.
    fn compare(&mut self, rule: Rule, key: &Key, stated: Amount, expected: Option<Amount>) {
        self.compare_with(rule, key, stated, expected, None);
    }

    fn compare_with(
        &mut self,
        rule: Rule,
        key: &Key,
        stated: Amount,
        expected: Option<Amount>,
        earlier: Option<&str>,
    ) {
        let Some(expected) = expected else {
            return;
        };
        match stated.agrees(expected) {
            Some(true) => self.passed += 1,
            Some(false) => self.fail(Finding {
                earlier: earlier.map(str::to_owned),
                ..key.finding(rule, stated.value.to_string(), Some(expected.value))
            }),
            None => {}
        }
    }

    fn fail(&mut self, finding: Finding) {
        if finding.rule == Rule::Earlier {
            self.changed += 1;
        } else {
            self.failed += 1;
        }
        if self.findings.len() < MOST_FINDINGS {
            self.findings.push(finding);
        }
    }
}

/// Compares the numbers of a report with each other and with those of earlier ones, which come with the newest first.
fn compare(rules: &Rules, numbers: &Numbers, earlier: &[Earlier<'_>]) -> Tally {
    let mut tally = Tally::default();
    for finding in &numbers.findings {
        tally.fail(finding.clone());
    }
    for (key, amount) in numbers.named(&rules.balance.assets) {
        let others = numbers.amounts.get(&key.of(&rules.balance.others)).copied();
        tally.compare(Rule::Balance, key, amount, others);
    }
    for rule in &rules.sums {
        for (key, amount) in numbers.named(&rule.total) {
            tally.compare(Rule::Sum, key, amount, numbers.sum(key, rule));
        }
    }
    for rule in &rules.changes {
        for (key, change) in numbers.named(&rule.change) {
            let Some((end, expected)) = numbers.after(key, change, rule) else {
                continue;
            };
            if let Some(stated) = numbers.amounts.get(&end) {
                tally.compare(Rule::Change, &end, *stated, Some(expected));
            }
        }
    }
    // The earlier reports come last, so the list of findings has the failures first.
    for (key, amount) in &numbers.amounts {
        let known = earlier.iter().find_map(|other| {
            other
                .numbers
                .amounts
                .get(key)
                .map(|known| (other.report, *known))
        });
        if let Some((report, known)) = known {
            tally.compare_with(Rule::Earlier, key, *amount, Some(known), Some(report));
        }
    }
    tally
}

/// One saved report of a company, with the day on which it became public.
struct Saved {
    original: Original,
    received: String,
}

impl Saved {
    fn quarter(&self) -> Quarter {
        self.original.target.quarter
    }

    /// Tells whether a later report can repeat the numbers of this one.
    fn is_before(&self, later: &Self) -> bool {
        self.quarter() <= later.quarter()
            && later
                .quarter()
                .plus(-QUARTERS)
                .is_none_or(|first| first <= self.quarter())
    }
}

/// What the program knows about the content of a file.
enum Content {
    Numbers(Numbers),
    /// It is not a report that the program can read.
    Unread(String),
    /// The file is not here now, so there is nothing to say about it.
    Missing,
}

/// Checks the reports of a company that have no result, or whose result is old. Without a company, it checks all of them.
///
/// A result is old when the rules changed, or when an earlier report arrived after it.
///
/// # Errors
///
/// Fails if the records cannot be used. A file that cannot be read is a result, not an error.
pub fn renew(
    folders: &Folders,
    records: &mut Records,
    definition: &Definition,
    company: Option<&str>,
) -> Result<()> {
    let Some(rules) = &definition.rules else {
        return Ok(());
    };
    let known: HashMap<String, String> = records
        .checks(definition.id)?
        .into_iter()
        .map(|checked| (checked.report, checked.basis))
        .collect();
    for reports in by_company(records, definition.id, company)?.values() {
        let mut contents = HashMap::new();
        let mut results = Vec::new();
        for (index, report) in reports.iter().enumerate() {
            let earlier: Vec<&Saved> = reports[..index]
                .iter()
                .rev()
                .filter(|other| other.is_before(report))
                .collect();
            let basis = basis(rules, report, &earlier);
            if known.get(&report.original.report) == Some(&basis) {
                continue;
            }
            for needed in earlier.iter().copied().chain([report]) {
                contents
                    .entry(needed.original.report.as_str())
                    .or_insert_with(|| content(folders, definition.id, &needed.original));
            }
            let (check, findings) = match contents.get(report.original.report.as_str()) {
                Some(Content::Numbers(numbers)) => {
                    let earlier: Vec<Earlier<'_>> = earlier
                        .iter()
                        .filter_map(|other| {
                            let report = other.original.report.as_str();
                            match contents.get(report) {
                                Some(Content::Numbers(numbers)) => {
                                    Some(Earlier { report, numbers })
                                }
                                _ => None,
                            }
                        })
                        .collect();
                    let tally = compare(rules, numbers, &earlier);
                    let check = Check::Done {
                        passed: tally.passed,
                        failed: tally.failed,
                        changed: tally.changed,
                    };
                    (check, tally.findings)
                }
                Some(Content::Unread(reason)) => {
                    let reason = reason.clone();
                    (Check::Unread { reason }, Vec::new())
                }
                Some(Content::Missing) | None => continue,
            };
            results.push(Checked {
                report: report.original.report.clone(),
                basis,
                check,
                findings,
            });
        }
        if !results.is_empty() {
            records.set_checks(definition.id, Timestamp::now(), &results)?;
        }
    }
    Ok(())
}

/// Returns the saved reports of each company, in the order in which they became public.
fn by_company(
    records: &Records,
    source: &str,
    company: Option<&str>,
) -> Result<BTreeMap<String, Vec<Saved>>> {
    let mut received: HashMap<String, String> = records
        .listings(source)?
        .into_iter()
        .map(|listing| (listing.report, listing.received))
        .collect();
    let mut all: BTreeMap<String, Vec<Saved>> = BTreeMap::new();
    for original in records.originals(source)? {
        if company.is_some_and(|company| company != original.target.company) {
            continue;
        }
        if let Some(received) = received.remove(&original.report) {
            all.entry(original.target.company.clone())
                .or_default()
                .push(Saved { original, received });
        }
    }
    for reports in all.values_mut() {
        reports.sort_by(|a, b| {
            (&a.received, a.quarter(), &a.original.report).cmp(&(
                &b.received,
                b.quarter(),
                &b.original.report,
            ))
        });
    }
    Ok(all)
}

/// Returns a text that changes when a result can change.
fn basis(rules: &Rules, report: &Saved, earlier: &[&Saved]) -> String {
    let mut text = format!("{CODE}\n{}\n", rules.checksum);
    for used in [report].into_iter().chain(earlier.iter().copied()) {
        text.push_str(&used.original.report);
        text.push(' ');
        text.push_str(&used.original.checksum);
        text.push('\n');
    }
    sha256(text.as_bytes())
}

fn content(folders: &Folders, source: &str, original: &Original) -> Content {
    let path = full_path(folders, &original.path);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("{} {}", Timestamp::now(), Error::at(&path)(error));
            return Content::Missing;
        }
    };
    let instance = match source {
        cnbv::SOURCE => Instance::from_zip(&bytes),
        practice::SOURCE => practice::read(&bytes),
        _ => Err(Error::NotFound(format!("a reader for {source}"))),
    };
    match instance {
        Ok(instance) => Content::Numbers(Numbers::new(instance.facts)),
        Err(error) => Content::Unread(error.to_string()),
    }
}

#[cfg(test)]
mod tests;
