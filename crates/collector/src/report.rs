//! Turns the numbers of a saved report, and the taxonomy that orders them, into the sections and tables of the app.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use scriptorium_protocol::{Section, Statement, Table};

use crate::Result;
use crate::numbers::{Content, Fact, Line, build};
use crate::rows::Exact;
use crate::taxonomy::{Element, Part, Taxonomy, spaced};
use crate::text;
use crate::xbrl::{Instance, RawFact};

/// Role of the section with the facts that no other section shows. Its title is empty, and the app names it.
const OTHER: &str = "other";
/// Longest text in a table, in characters. The rest is in the original.
const LONGEST_TEXT: usize = 300;
/// Between the names of the parts of a row, for example a product and a country.
const BETWEEN: &str = " · ";
/// Ending of the name of a part, as the tables know it.
const PART: &str = "Member";

/// What a zero in a part of the company means, for example in one bank and one currency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zeros {
    /// The form fills all its parts with zeros, so a line with only zeros in a part says nothing.
    OfTheForm,
    /// The company wrote it.
    OfTheCompany,
}

/// Puts the facts of a report in the sections of its taxonomy. The facts without a section are together at the end.
///
/// `describe` gives the title of a section and its statement.
///
/// # Errors
///
/// Fails if the taxonomy has an impossible order.
pub fn sections(
    instance: &Instance,
    taxonomy: &Taxonomy,
    zeros: Zeros,
    mut describe: impl FnMut(&Part) -> (String, Option<Statement>),
) -> Result<Vec<(Section, Table)>> {
    let mut parts = Parts::default();
    let mut facts = Vec::new();
    let mut elements: Vec<Element> = Vec::new();
    let mut known: HashSet<Element> = HashSet::new();
    for (number, raw) in instance.facts.iter().enumerate() {
        let content = content(raw, number);
        // An empty text of the whole company stays, because the table says that the company left it empty.
        if content.is_empty() && (raw.unit.is_some() || !raw.dimensions.is_empty()) {
            continue;
        }
        let element = Element {
            namespace: raw.namespace.clone(),
            tag: raw.tag.clone(),
        };
        if known.insert(element.clone()) {
            elements.push(element);
        }
        let dimensions = parts.name(&raw.dimensions);
        facts.push(fact(raw, content, dimensions));
    }
    let used = Parts::used(&facts, zeros);
    facts.retain(|fact| fact.dimensions.is_empty() || Parts::has(&used, fact));
    let mut lines = Vec::new();
    let mut shown: HashSet<Element> = HashSet::new();
    let mut left = used.clone();
    for part in taxonomy.parts()? {
        let (title, statement) = describe(&part);
        let section = Place {
            role: &part.role,
            title: &title,
            statement,
        };
        let inside: HashSet<&Element> = part.places.iter().map(|place| &place.element).collect();
        // A company divides its sales in the notes, and not in its income statement, although both have the same line.
        let here: BTreeSet<usize> = used
            .iter()
            .filter(|(number, elements)| {
                elements.iter().any(|element| inside.contains(element))
                    && parts.axes(**number).all(|axis| inside.contains(&axis))
            })
            .map(|(number, _)| *number)
            .collect();
        for number in &here {
            if let Some(elements) = left.get_mut(number) {
                elements.retain(|element| !inside.contains(element));
            }
        }
        section.add_parts(&mut lines, &parts, &here, taxonomy);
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
    // Also the parts that no section has, because a number must not disappear.
    left.retain(|_, elements| !elements.is_empty());
    let rest: Vec<&Element> = elements
        .iter()
        .filter(|element| {
            !shown.contains(element) || left.values().any(|elements| elements.contains(element))
        })
        .collect();
    let section = Place {
        role: OTHER,
        title: "",
        statement: None,
    };
    section.add_parts(&mut lines, &parts, &left.into_keys().collect(), taxonomy);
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
        here: &BTreeSet<usize>,
        taxonomy: &Taxonomy,
    ) {
        for &number in here {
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

    /// Lists what a part divides the company by, for example banks and currencies.
    fn axes(&self, number: usize) -> impl Iterator<Item = Element> {
        self.dimensions[number].split('|').map(|dimension| {
            let axis = dimension
                .split_once('=')
                .map_or(dimension, |(axis, _)| axis);
            let (namespace, tag) = axis.split_once(':').unwrap_or(("", axis));
            Element {
                namespace: namespace.to_owned(),
                tag: tag.to_owned(),
            }
        })
    }

    /// Lists the elements that each part has. The whole company always keeps its zeros.
    fn used(facts: &[Fact], zeros: Zeros) -> BTreeMap<usize, HashSet<Element>> {
        let mut used: BTreeMap<usize, HashSet<Element>> = BTreeMap::new();
        for fact in facts {
            let says_something = match &fact.content {
                Content::Number(number) => {
                    zeros == Zeros::OfTheCompany || *number != Exact::new(0, 0)
                }
                words @ Content::Words { .. } => !words.is_empty(),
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

/// Reads the value of a fact. The number of the fact in the file finds the rest of a long text.
fn content(raw: &RawFact, number: usize) -> Content {
    let value = raw.value.as_deref().unwrap_or_default();
    // Only a number has a unit.
    if let Some(exact) = raw.unit.as_ref().and_then(|_| value.parse::<Exact>().ok()) {
        return Content::Number(exact);
    }
    let text = text::read(value);
    Content::Words {
        text: short(&text::words(&text)),
        whole: (!text::is_line(&text)).then_some(number),
    }
}

fn fact(raw: &RawFact, content: Content, dimensions: String) -> Fact {
    Fact {
        namespace: raw.namespace.clone(),
        tag: raw.tag.clone(),
        dimensions,
        unit: raw.unit.clone(),
        period: raw.period,
        content,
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
            id: None,
            value: Some(value.to_owned()),
            decimals: Some(-3),
        }
    }

    fn instance() -> Instance {
        Instance {
            schema: String::new(),
            company: "ALFA".to_owned(),
            file: String::new(),
            spaces: BTreeMap::new(),
            facts: vec![
                raw("Debt", "full:CoinAxis=full:OldMember", "0"),
                raw(
                    "Debt",
                    "full:BankAxis=Bank: One|full:CoinAxis=full:PesosMember",
                    "7",
                ),
                raw("Debt", "full:PlaceAxis=full:NorthMember", "3"),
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
                    ("full_Top", "full_BankAxis", 3, ""),
                    ("full_Top", "full_CoinAxis", 4, ""),
                ],
            ),
            title("http://x/role-1", "Balance"),
            names(&[
                ("full_Assets", "label", "es", "Activos"),
                ("full_Debt", "label", "es", "Deuda"),
                ("full_PesosMember", "label", "es", "Pesos [miembro]"),
            ]),
        ] {
            taxonomy.add(&text, "es").unwrap();
        }
        let sections = sections(&instance(), &taxonomy, Zeros::OfTheForm, |part| {
            (part.title.clone(), Some(Statement::Balance))
        })
        .unwrap();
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
                ("Bank: One · Pesos", Some("7")),
                ("Deuda", Some("7")),
            ]
        );
        // No section divides the debt by place, so its number is with the rest.
        assert_eq!(
            shown(&sections[1].1),
            [
                ("Deuda", None),
                ("North member", Some("3")),
                ("Deuda", Some("7")),
                ("Note", Some("Some & words")),
            ]
        );
    }

    #[test]
    fn a_text_says_whether_it_is_long_or_empty() {
        let long = format!("<p>{}</p><p>End</p>", "a ".repeat(LONGEST_TEXT));
        let instance = Instance {
            facts: vec![
                raw("Long", "", &long),
                raw("Left", "", "<p>&nbsp;</p>"),
                raw("Left", "full:PlaceAxis=full:NorthMember", ""),
                RawFact {
                    value: None,
                    ..raw("Nothing", "", "")
                },
            ],
            ..instance()
        };
        let read = |instance: &Instance| {
            let title = |part: &Part| (part.title.clone(), None);
            sections(instance, &Taxonomy::default(), Zeros::OfTheForm, title).unwrap()
        };
        let table = read(&instance).remove(0).1;
        let values: Vec<_> = table
            .rows
            .iter()
            .filter_map(|row| Some((row.label.as_str(), row.values[0].as_ref()?)))
            .map(|(label, value)| (label, value.whole, value.is_empty()))
            .collect();
        assert_eq!(
            values,
            [
                ("Long", Some(0), false),
                ("Left", None, true),
                ("Nothing", None, true),
            ]
        );
        assert!(
            table.rows[0].values[0]
                .as_ref()
                .unwrap()
                .text
                .ends_with('…')
        );

        // A section says something only if the company wrote something.
        let empty = Instance {
            facts: instance.facts[1..].to_vec(),
            ..instance
        };
        assert!(read(&empty).is_empty());
    }

    #[test]
    fn without_a_taxonomy_all_the_facts_are_there() {
        let sections = sections(
            &instance(),
            &Taxonomy::default(),
            Zeros::OfTheForm,
            |part| (part.title.clone(), None),
        )
        .unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].0.role, OTHER);
        let labels: Vec<_> = shown(&sections[0].1).iter().map(|row| row.0).collect();
        assert_eq!(
            labels,
            [
                "Debt",
                "Bank: One · Pesos member",
                "North member",
                "Debt",
                "Assets",
                "Note"
            ]
        );
    }
}
