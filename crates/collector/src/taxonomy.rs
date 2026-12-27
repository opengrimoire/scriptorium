//! Reads the linkbases of an XBRL taxonomy: the sections of a report, the order of their lines, and their names.
//!
//! The files come from outside, so their size, their elements and the lines that they give have limits.

use std::collections::{BTreeMap, HashMap, HashSet};

use roxmltree::{Document, Node, ParsingOptions};

use crate::{Error, Result};

/// Most elements, attributes and texts of a file.
const MOST_NODES: u32 = 2_000_000;
/// Most lines of a section. A damaged file can repeat a part of itself without end.
const MOST_LINES: usize = 20_000;

const LINKBASE: &str = "http://www.xbrl.org/2003/linkbase";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
/// The usual name of an element.
const STANDARD: &str = "http://www.xbrl.org/2003/role/label";

/// The parts of a taxonomy that a reader needs.
#[derive(Clone, Debug, Default)]
pub struct Taxonomy {
    /// The title of each section, by its role.
    titles: HashMap<String, String>,
    /// The lines of each section, by its role.
    sections: BTreeMap<String, Vec<Branch>>,
    /// The names of each element, by the kind of name.
    names: HashMap<Element, HashMap<String, String>>,
}

/// An element, with the prefix of its taxonomy and its name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Element {
    /// Prefix, for example `ifrs-full`.
    pub namespace: String,
    /// Name in the taxonomy.
    pub tag: String,
}

/// A link from a line to one below it.
#[derive(Clone, Debug)]
struct Branch {
    parent: Element,
    child: Element,
    order: f64,
    /// The kind of name that this place shows, for example the one of a total.
    name: Option<String>,
}

/// A line in its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The element.
    pub element: Element,
    /// How far it is from the start of the section.
    pub depth: i32,
    /// Its name there.
    pub name: String,
    /// Whether it shows the opposite sign.
    pub negated: bool,
    /// Whether it is a total.
    pub total: bool,
}

/// A section of a report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// Its role.
    pub role: String,
    /// Its title.
    pub title: String,
    /// Its lines, in their order.
    pub places: Vec<Place>,
}

impl Taxonomy {
    /// Adds a file: a linkbase, or a schema with the titles of sections.
    ///
    /// # Errors
    ///
    /// Fails if it is not correct XML.
    pub fn add(&mut self, text: &str, language: &str) -> Result<()> {
        let options = ParsingOptions {
            nodes_limit: MOST_NODES,
            ..ParsingOptions::default()
        };
        let document = Document::parse_with_options(text, options).map_err(wrong)?;
        for node in document.descendants().filter(|node| is(*node, LINKBASE)) {
            match node.tag_name().name() {
                "roleType" => self.add_title(node),
                "presentationLink" => self.add_section(node)?,
                "labelLink" => self.add_names(node, language)?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Returns the sections, in the order of their titles, which start with their number.
    ///
    /// # Errors
    ///
    /// Fails if a section has too many lines.
    pub fn parts(&self) -> Result<Vec<Part>> {
        let mut parts = Vec::new();
        for (role, branches) in &self.sections {
            parts.push(Part {
                role: role.clone(),
                title: self
                    .titles
                    .get(role)
                    .cloned()
                    .unwrap_or_else(|| last_part(role).to_owned()),
                places: self.places(branches)?,
            });
        }
        parts.sort_by(|a, b| (&a.title, &a.role).cmp(&(&b.title, &b.role)));
        Ok(parts)
    }

    /// Returns the usual name of an element, if the taxonomy has it.
    #[must_use]
    pub fn name(&self, element: &Element) -> Option<&str> {
        self.names
            .get(element)
            .and_then(|names| names.get(STANDARD))
            .map(String::as_str)
    }

    fn add_title(&mut self, node: Node<'_, '_>) {
        let title = node
            .children()
            .find(|node| node.has_tag_name((LINKBASE, "definition")))
            .and_then(|node| node.text())
            .map(one_line);
        if let (Some(role), Some(title)) = (node.attribute("roleURI"), title) {
            self.titles.insert(role.to_owned(), title);
        }
    }

    fn add_section(&mut self, link: Node<'_, '_>) -> Result<()> {
        let role = xlink(link, "role")
            .ok_or_else(|| wrong("a section has no role"))?
            .to_owned();
        let elements = elements(link);
        let mut branches = Vec::new();
        for arc in children(link, "presentationArc") {
            let end = |name| xlink(arc, name).and_then(|label| elements.get(label));
            let (Some(parent), Some(child)) = (end("from"), end("to")) else {
                return Err(wrong("a line is missing"));
            };
            branches.push(Branch {
                parent: parent.clone(),
                child: child.clone(),
                order: arc
                    .attribute("order")
                    .and_then(|order| order.parse().ok())
                    .unwrap_or(1.0),
                name: arc.attribute("preferredLabel").map(str::to_owned),
            });
        }
        self.sections.entry(role).or_default().extend(branches);
        Ok(())
    }

    fn add_names(&mut self, link: Node<'_, '_>, language: &str) -> Result<()> {
        let elements = elements(link);
        let mut texts: HashMap<&str, Vec<(&str, String)>> = HashMap::new();
        for node in children(link, "label") {
            let is_ours = node
                .attribute((XML, "lang"))
                .is_some_and(|other| other.split('-').next() == Some(language));
            if let (true, Some(label), Some(text)) = (is_ours, xlink(node, "label"), node.text()) {
                texts
                    .entry(label)
                    .or_default()
                    .push((xlink(node, "role").unwrap_or(STANDARD), one_line(text)));
            }
        }
        for arc in children(link, "labelArc") {
            let element = xlink(arc, "from").and_then(|label| elements.get(label));
            let (Some(element), Some(to)) = (element, xlink(arc, "to")) else {
                return Err(wrong("a name is for no element"));
            };
            for (kind, text) in texts.get(to).into_iter().flatten() {
                self.names
                    .entry(element.clone())
                    .or_default()
                    .insert((*kind).to_owned(), text.clone());
            }
        }
        Ok(())
    }

    /// Follows the links of a section from its first lines to the last ones.
    fn places(&self, branches: &[Branch]) -> Result<Vec<Place>> {
        let mut below: HashMap<&Element, Vec<&Branch>> = HashMap::new();
        for branch in branches {
            below.entry(&branch.parent).or_default().push(branch);
        }
        for next in below.values_mut() {
            next.sort_by(|a, b| a.order.total_cmp(&b.order));
        }
        let children: HashSet<&Element> = branches.iter().map(|branch| &branch.child).collect();
        let mut starts: Vec<&Element> = Vec::new();
        for branch in branches {
            if !children.contains(&branch.parent) && !starts.contains(&&branch.parent) {
                starts.push(&branch.parent);
            }
        }
        let mut places = Vec::new();
        let mut open: Vec<(&Element, Option<&str>, i32)> = starts
            .into_iter()
            .rev()
            .map(|element| (element, None, 0))
            .collect();
        while let Some((element, kind, depth)) = open.pop() {
            // A circle never ends, so it also gets here.
            if places.len() >= MOST_LINES {
                return Err(wrong("a section has too many lines"));
            }
            places.push(self.place(element, kind, depth));
            for branch in below.get(element).into_iter().flatten().rev() {
                open.push((&branch.child, branch.name.as_deref(), depth + 1));
            }
        }
        Ok(places)
    }

    fn place(&self, element: &Element, kind: Option<&str>, depth: i32) -> Place {
        let names = self.names.get(element);
        let kind = kind.unwrap_or(STANDARD);
        let short = last_part(kind).to_lowercase();
        let name = names
            .and_then(|names| names.get(kind).or_else(|| names.get(STANDARD)))
            .cloned()
            .unwrap_or_else(|| spaced(&element.tag));
        Place {
            element: element.clone(),
            depth,
            name,
            negated: short.starts_with("negated"),
            total: short.contains("total"),
        }
    }
}

/// Puts spaces in the name of an element, for example "Profit loss" for `ProfitLoss`.
#[must_use]
pub fn spaced(tag: &str) -> String {
    let letters: Vec<char> = tag.chars().collect();
    let mut text = String::with_capacity(tag.len() + 8);
    for (index, &letter) in letters.iter().enumerate() {
        let before = index.checked_sub(1).map(|index| letters[index]);
        let after = letters.get(index + 1);
        let starts_word = letter.is_uppercase()
            && before.is_some_and(|before| {
                !before.is_uppercase() || after.is_some_and(|after| after.is_lowercase())
            });
        if starts_word {
            text.push(' ');
        }
        let is_short = after.is_some_and(|after| after.is_uppercase());
        if starts_word && !is_short {
            text.extend(letter.to_lowercase());
        } else {
            text.push(letter);
        }
    }
    text
}

/// Finds the element of each locator of a link, by its label.
fn elements<'a>(link: Node<'a, '_>) -> HashMap<&'a str, Element> {
    children(link, "loc")
        .filter_map(|node| {
            // The identifier of an element is its prefix, a line and its name. The prefix can have lines too.
            let (_, id) = xlink(node, "href")?.rsplit_once('#')?;
            let (namespace, tag) = id.rsplit_once('_')?;
            Some((
                xlink(node, "label")?,
                Element {
                    namespace: namespace.to_owned(),
                    tag: tag.to_owned(),
                },
            ))
        })
        .collect()
}

fn children<'a, 'input>(
    node: Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(move |node| node.has_tag_name((LINKBASE, name)))
}

fn xlink<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attribute((XLINK, name))
}

fn is(node: Node<'_, '_>, space: &str) -> bool {
    node.is_element() && node.tag_name().namespace() == Some(space)
}

fn last_part(role: &str) -> &str {
    role.rsplit('/').next().unwrap_or(role)
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn wrong(detail: impl std::fmt::Display) -> Error {
    Error::form("a file of a taxonomy")(detail)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const HEAD: &str = r#"xmlns:link="http://www.xbrl.org/2003/linkbase" xmlns:xlink="http://www.w3.org/1999/xlink""#;

    /// Writes a section. Each link has the line above, the line, its order and the kind of its name.
    pub fn section(role: &str, links: &[(&str, &str, u32, &str)]) -> String {
        let mut ids: Vec<&str> = links.iter().flat_map(|link| [link.0, link.1]).collect();
        ids.sort_unstable();
        ids.dedup();
        let locs: String = ids
            .iter()
            .map(|id| format!(r#"<link:loc xlink:href="../a.xsd#{id}" xlink:label="loc_{id}"/>"#))
            .collect();
        let arcs: String = links
            .iter()
            .map(|(from, to, order, kind)| {
                let kind = if kind.is_empty() {
                    String::new()
                } else {
                    format!(r#" preferredLabel="http://www.xbrl.org/2003/role/{kind}""#)
                };
                format!(
                    r#"<link:presentationArc xlink:from="loc_{from}" xlink:to="loc_{to}" order="{order}.0"{kind}/>"#
                )
            })
            .collect();
        format!(
            r#"<link:linkbase {HEAD}><link:presentationLink xlink:role="{role}">{locs}{arcs}</link:presentationLink></link:linkbase>"#
        )
    }

    /// Writes names. Each one has its element, its kind, its language and its text.
    pub fn names(names: &[(&str, &str, &str, &str)]) -> String {
        let body: String = names
            .iter()
            .enumerate()
            .map(|(number, (id, kind, language, text))| {
                format!(
                    r#"<link:loc xlink:href="../a.xsd#{id}" xlink:label="l{number}"/><link:label xlink:label="r{number}" xlink:role="http://www.xbrl.org/2003/role/{kind}" xml:lang="{language}">{text}</link:label><link:labelArc xlink:from="l{number}" xlink:to="r{number}"/>"#
                )
            })
            .collect();
        format!("<link:linkbase {HEAD}><link:labelLink>{body}</link:labelLink></link:linkbase>")
    }

    /// Writes the title of a section.
    pub fn title(role: &str, title: &str) -> String {
        format!(
            r#"<schema {HEAD}><link:roleType roleURI="{role}"><link:definition>{title}</link:definition></link:roleType></schema>"#
        )
    }

    #[test]
    fn a_section_has_its_lines_in_order_with_their_names() {
        let mut taxonomy = Taxonomy::default();
        for text in [
            section(
                "http://x/role-2",
                &[
                    ("full_Start", "full_Assets", 20, "totalLabel"),
                    ("full_Start", "mx-cor_2014_Cash", 10, ""),
                    ("mx-cor_2014_Cash", "full_NoName", 1, "negatedLabel"),
                ],
            ),
            title("http://x/role-2", "[2] Situación\n financiera"),
            names(&[
                ("full_Assets", "label", "es", "Activos"),
                ("full_Assets", "totalLabel", "es", "Total de  activos"),
                ("full_Assets", "totalLabel", "en", "Total assets"),
                ("mx-cor_2014_Cash", "label", "es-MX", "Efectivo"),
            ]),
        ] {
            taxonomy.add(&text, "es").unwrap();
        }
        let parts = taxonomy.parts().unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].title, "[2] Situación financiera");
        let shown: Vec<_> = parts[0]
            .places
            .iter()
            .map(|place| {
                (
                    place.element.namespace.as_str(),
                    place.name.as_str(),
                    place.depth,
                    place.negated,
                    place.total,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("full", "Start", 0, false, false),
                ("mx-cor_2014", "Efectivo", 1, false, false),
                ("full", "No name", 2, true, false),
                ("full", "Total de activos", 1, false, true),
            ]
        );
    }

    #[test]
    fn a_circle_is_not_a_section() {
        let mut taxonomy = Taxonomy::default();
        let links = [
            ("a_One", "a_Two", 1, ""),
            ("a_Two", "a_Three", 1, ""),
            ("a_Three", "a_Two", 1, ""),
        ];
        taxonomy.add(&section("r", &links), "es").unwrap();
        assert!(taxonomy.parts().is_err());
    }

    #[test]
    fn a_name_without_a_label_is_still_readable() {
        assert_eq!(spaced("ProfitLoss"), "Profit loss");
        assert_eq!(
            spaced("DisclosureOfIFRSStandards"),
            "Disclosure of IFRS standards"
        );
        assert_eq!(spaced("NumeroDeTrimestre"), "Numero de trimestre");
    }
}
