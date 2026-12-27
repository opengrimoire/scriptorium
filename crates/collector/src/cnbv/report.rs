//! Turns a saved report of CNBV into the sections and tables that the app shows.

use std::collections::{BTreeMap, HashMap, HashSet};

use scriptorium_protocol::{Section, Statement, Table};

use super::names::List;
use crate::Result;
use crate::folders::Folders;
use crate::html::words;
use crate::numbers::{Content, Fact, Line, build};
use crate::rows::Exact;
use crate::taxonomy::{Element, Taxonomy, spaced};
use crate::xbrl::{Instance, RawFact};

/// Role of the section with the facts that no other section shows. Its title is empty, and the app names it.
const OTHER: &str = "other";
/// Longest text in a table, in characters. The rest is in the original.
const LONGEST_TEXT: usize = 300;
/// Between the names of the parts of a row, for example a product and a country.
const BETWEEN: &str = " · ";
/// Ending of the name of a part, as the tables know it.
const PART: &str = "Member";

/// Reads the sections of a report.
///
/// Without the files of the taxonomy, all facts are in one section with the names of the taxonomy itself.
///
/// # Errors
///
/// Fails if the report or a file of the taxonomy is damaged.
pub fn read(folders: &Folders, content: &[u8]) -> Result<Vec<(Section, Table)>> {
    let list = List::tracked()?;
    let instance = Instance::from_zip(content)?;
    let taxonomy = list.read(folders, &instance.schema)?.unwrap_or_default();
    sections(&instance, &taxonomy, &list.statements)
}

fn sections(
    instance: &Instance,
    taxonomy: &Taxonomy,
    statements: &HashMap<String, Statement>,
) -> Result<Vec<(Section, Table)>> {
    let mut parts = Parts::default();
    let mut facts = Vec::new();
    let mut elements: Vec<Element> = Vec::new();
    let mut known: HashSet<Element> = HashSet::new();
    for raw in &instance.facts {
        let Some(value) = raw.value.as_deref().filter(|value| !value.is_empty()) else {
            continue;
        };
        let element = Element {
            namespace: raw.namespace.clone(),
            tag: raw.tag.clone(),
        };
        if known.insert(element.clone()) {
            elements.push(element);
        }
        let dimensions = parts.name(&raw.dimensions);
        facts.push(fact(raw, value, dimensions));
    }
    let used = Parts::used(&facts);
    facts.retain(|fact| fact.dimensions.is_empty() || Parts::has(&used, fact));
    let mut lines = Vec::new();
    let mut shown: HashSet<Element> = HashSet::new();
    for part in taxonomy.parts()? {
        let statement = part
            .role
            .rsplit('/')
            .next()
            .and_then(|number| statements.get(number))
            .copied();
        let section = Place {
            role: &part.role,
            title: without_number(&part.title),
            statement,
        };
        let inside: HashSet<&Element> = part.places.iter().map(|place| &place.element).collect();
        section.add_parts(&mut lines, &parts, &used, &inside, taxonomy);
        for place in &part.places {
            let has_facts = known.contains(&place.element);
            // The first line only repeats the title.
            if place.depth == 0 && !has_facts {
                continue;
            }
            shown.insert(place.element.clone());
            lines.push(Line {
                depth: place.depth,
                label: place.name.clone(),
                heading: !has_facts,
                negated: place.negated,
                total: place.total,
                ..section.line(&place.element, lines.len())
            });
        }
    }
    let rest: Vec<&Element> = elements
        .iter()
        .filter(|element| !shown.contains(element))
        .collect();
    let section = Place {
        role: OTHER,
        title: "",
        statement: None,
    };
    section.add_parts(
        &mut lines,
        &parts,
        &used,
        &rest.iter().copied().collect(),
        taxonomy,
    );
    for element in rest {
        lines.push(Line {
            label: name(taxonomy, element),
            ..section.line(element, lines.len())
        });
    }
    Ok(build(&facts, lines))
}

/// The section that a line is in.
struct Place<'a> {
    role: &'a str,
    title: &'a str,
    statement: Option<Statement>,
}

impl Place<'_> {
    fn line(&self, element: &Element, position: usize) -> Line {
        Line {
            role: self.role.to_owned(),
            title: self.title.to_owned(),
            statement: self.statement,
            position: i32::try_from(position).unwrap_or(i32::MAX),
            depth: 0,
            namespace: element.namespace.clone(),
            tag: element.tag.clone(),
            label: String::new(),
            heading: false,
            negated: false,
            total: false,
        }
    }

    /// Adds the parts of the company that the section divides its lines in. The table does not show them as lines.
    fn add_parts(
        &self,
        lines: &mut Vec<Line>,
        parts: &Parts,
        used: &BTreeMap<usize, HashSet<Element>>,
        inside: &HashSet<&Element>,
        taxonomy: &Taxonomy,
    ) {
        for (&number, elements) in used {
            if elements.iter().any(|element| inside.contains(element)) {
                let element = Element {
                    namespace: String::new(),
                    tag: part_tag(number),
                };
                lines.push(Line {
                    label: parts.label(number, taxonomy),
                    heading: true,
                    ..self.line(&element, lines.len())
                });
            }
        }
    }
}

/// The parts of the company that the facts are about, for example one bank and one currency, in the order of the
/// report. The tables only know parts with one name, so each group of members gets a short one.
#[derive(Default)]
struct Parts {
    dimensions: Vec<String>,
    numbers: HashMap<String, usize>,
}

impl Parts {
    /// Returns the dimensions in the form that the tables know. The whole company has none.
    fn name(&mut self, dimensions: &str) -> String {
        if dimensions.is_empty() {
            return String::new();
        }
        let number = match self.numbers.get(dimensions) {
            Some(number) => *number,
            None => {
                self.dimensions.push(dimensions.to_owned());
                self.numbers
                    .insert(dimensions.to_owned(), self.dimensions.len() - 1);
                self.dimensions.len() - 1
            }
        };
        format!("={}", part_tag(number))
    }

    /// Lists the elements that each part has. The form of CNBV fills all its parts with zeros, so a line with only
    /// zeros in a part says nothing. The whole company keeps its zeros.
    fn used(facts: &[Fact]) -> BTreeMap<usize, HashSet<Element>> {
        let mut used: BTreeMap<usize, HashSet<Element>> = BTreeMap::new();
        for fact in facts {
            let says_something = match &fact.content {
                Content::Number(number) => *number != Exact::new(0, 0),
                Content::Words(_) => true,
            };
            if let (true, Some(number)) = (says_something, part_number(&fact.dimensions)) {
                used.entry(number).or_default().insert(Element {
                    namespace: fact.namespace.clone(),
                    tag: fact.tag.clone(),
                });
            }
        }
        used
    }

    fn has(used: &BTreeMap<usize, HashSet<Element>>, fact: &Fact) -> bool {
        let element = Element {
            namespace: fact.namespace.clone(),
            tag: fact.tag.clone(),
        };
        part_number(&fact.dimensions)
            .and_then(|number| used.get(&number))
            .is_some_and(|elements| elements.contains(&element))
    }

    fn label(&self, number: usize, taxonomy: &Taxonomy) -> String {
        self.dimensions[number]
            .split('|')
            .map(|dimension| {
                let member = dimension
                    .split_once('=')
                    .map_or(dimension, |(_, name)| name);
                match member.split_once(':') {
                    Some((namespace, tag)) if !tag.contains(char::is_whitespace) => {
                        let element = Element {
                            namespace: namespace.to_owned(),
                            tag: tag.to_owned(),
                        };
                        crate::numbers::without_kind(&name(taxonomy, &element)).to_owned()
                    }
                    // The company wrote this name.
                    _ => member.to_owned(),
                }
            })
            .collect::<Vec<_>>()
            .join(BETWEEN)
    }
}

fn part_tag(number: usize) -> String {
    format!("{number}{PART}")
}

/// Returns the number of a part from the dimensions of a fact.
fn part_number(dimensions: &str) -> Option<usize> {
    dimensions
        .strip_prefix('=')?
        .strip_suffix(PART)?
        .parse()
        .ok()
}

fn name(taxonomy: &Taxonomy, element: &Element) -> String {
    taxonomy
        .name(element)
        .map_or_else(|| spaced(&element.tag), str::to_owned)
}

fn fact(raw: &RawFact, value: &str, dimensions: String) -> Fact {
    // Only a number has a unit.
    let number = raw.unit.as_ref().and_then(|_| value.parse::<Exact>().ok());
    Fact {
        namespace: raw.namespace.clone(),
        tag: raw.tag.clone(),
        dimensions,
        unit: raw.unit.clone(),
        period: raw.period,
        content: number.map_or_else(|| Content::Words(short(&words(value))), Content::Number),
        decimals: raw.decimals,
        statement: None,
    }
}

/// Cuts a text that is too long for a table.
fn short(text: &str) -> String {
    match text.char_indices().nth(LONGEST_TEXT) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

/// Removes the number of the form, for example "[210000] ".
fn without_number(title: &str) -> &str {
    title
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        .filter(|(number, rest)| {
            number.bytes().all(|byte| byte.is_ascii_digit()) && !rest.trim().is_empty()
        })
        .map_or(title, |(_, rest)| rest.trim())
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use scriptorium_protocol::Period;

    use super::*;
    use crate::taxonomy::tests::{names, section, title};

    fn raw(tag: &str, dimensions: &str, value: &str) -> RawFact {
        RawFact {
            namespace: "full".to_owned(),
            tag: tag.to_owned(),
            dimensions: dimensions.to_owned(),
            unit: value
                .starts_with(|c: char| c.is_ascii_digit())
                .then(|| "MXN".to_owned()),
            period: Period {
                start: None,
                end: date(2026, 6, 30),
            },
            value: Some(value.to_owned()),
            decimals: Some(-3),
        }
    }

    fn instance() -> Instance {
        Instance {
            schema: String::new(),
            company: "ALFA".to_owned(),
            facts: vec![
                raw("Debt", "a=full:OldMember", "0"),
                raw("Debt", "a=full:PesosMember|b=Bank: One", "7"),
                raw("Debt", "", "7"),
                raw("Assets", "", "0"),
                raw("Note", "", "<p>Some &amp; words</p>"),
            ],
        }
    }

    fn shown(table: &Table) -> Vec<(&str, Option<&str>)> {
        table
            .rows
            .iter()
            .map(|row| {
                let value = row.values.first().and_then(Option::as_ref);
                (row.label.as_str(), value.map(|value| value.text.as_str()))
            })
            .collect()
    }

    #[test]
    fn a_report_has_the_sections_of_its_taxonomy_and_the_rest() {
        let mut taxonomy = Taxonomy::default();
        for text in [
            section(
                "http://x/role-1",
                &[
                    ("full_Top", "full_Assets", 1, ""),
                    ("full_Top", "full_Debt", 2, ""),
                ],
            ),
            title("http://x/role-1", "[210000] Balance"),
            names(&[
                ("full_Assets", "label", "es", "Activos"),
                ("full_Debt", "label", "es", "Deuda"),
                ("full_PesosMember", "label", "es", "Pesos [miembro]"),
            ]),
        ] {
            taxonomy.add(&text, "es").unwrap();
        }
        let statements = HashMap::from([("role-1".to_owned(), Statement::Balance)]);
        let sections = sections(&instance(), &taxonomy, &statements).unwrap();
        let titles: Vec<_> = sections
            .iter()
            .map(|(section, _)| (section.title.as_str(), section.statement))
            .collect();
        assert_eq!(titles, [("Balance", Some(Statement::Balance)), ("", None)]);
        assert_eq!(
            shown(&sections[0].1),
            [
                ("Activos", Some("0")),
                ("Deuda", None),
                ("Pesos · Bank: One", Some("7")),
                ("Deuda", Some("7")),
            ]
        );
        assert_eq!(shown(&sections[1].1), [("Note", Some("Some & words"))]);
    }

    #[test]
    fn without_a_taxonomy_all_the_facts_are_there() {
        let sections = sections(&instance(), &Taxonomy::default(), &HashMap::new()).unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].0.role, OTHER);
        let labels: Vec<_> = shown(&sections[0].1).iter().map(|row| row.0).collect();
        assert_eq!(
            labels,
            ["Debt", "Pesos member · Bank: One", "Debt", "Assets", "Note"]
        );
    }
}
