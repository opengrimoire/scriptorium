//! Reads an XBRL instance: the facts of a report, with their periods, units and parts of the company.
//!
//! The file comes from outside, so its size and its elements have limits.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};

use jiff::civil::Date;
use roxmltree::{Document, Node, ParsingOptions};
use scriptorium_protocol::Period;
use zip::ZipArchive;

use crate::{Error, Result};

/// Largest instance. The largest one that is known has less than a tenth.
const LARGEST: u64 = 100_000_000;
/// Most elements, attributes and texts of an instance.
const MOST_NODES: u32 = 5_000_000;
/// Ending of the name of an instance.
const ENDING: &str = ".xbrl";

const INSTANCE: &str = "http://www.xbrl.org/2003/instance";
const DIMENSIONS: &str = "http://xbrl.org/2006/xbrldi";
const LINKBASE: &str = "http://www.xbrl.org/2003/linkbase";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const SCHEMA: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// The facts of a report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instance {
    /// Address of the schema of its taxonomy.
    pub schema: String,
    /// Name of the company in the file.
    pub company: String,
    /// Name of the file inside the ZIP. It is empty if the text came alone.
    pub file: String,
    /// Address of each taxonomy, by the prefix that the file gives it.
    pub spaces: BTreeMap<String, String>,
    /// The facts, in the order of the file.
    pub facts: Vec<RawFact>,
}

/// One fact, as the file has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawFact {
    /// Prefix of its taxonomy, for example `ifrs-full`.
    pub namespace: String,
    /// Name in the taxonomy.
    pub tag: String,
    /// Parts of the company, each one as `axis=member`, with `|` between them.
    pub dimensions: String,
    /// Unit, for example `MXN`. A text has none.
    pub unit: Option<String>,
    /// Its days.
    pub period: Period,
    /// The value, or none if the file says that there is nothing.
    pub value: Option<String>,
    /// Its own name in the file, which finds it there again.
    pub id: Option<String>,
    /// Decimals that the company says are exact.
    pub decimals: Option<i32>,
}

impl Instance {
    /// Reads the only instance of a ZIP.
    ///
    /// # Errors
    ///
    /// Fails if the ZIP has another content, or if the instance is damaged.
    pub fn from_zip(content: &[u8]) -> Result<Self> {
        let (file, inside) = unpack(content)?;
        Self::from_file(file, &inside)
    }

    /// Reads the bytes of an instance that has a name.
    ///
    /// # Errors
    ///
    /// Fails if it is not a correct instance.
    pub fn from_file(file: String, content: &[u8]) -> Result<Self> {
        Ok(Self {
            file,
            ..Self::read(&text(content)?)?
        })
    }

    /// Reads an instance.
    ///
    /// # Errors
    ///
    /// Fails if it is not a correct instance.
    pub fn read(text: &str) -> Result<Self> {
        let options = ParsingOptions {
            nodes_limit: MOST_NODES,
            ..ParsingOptions::default()
        };
        let document = Document::parse_with_options(text, options).map_err(wrong)?;
        let root = document.root_element();
        if !root.has_tag_name((INSTANCE, "xbrl")) {
            return Err(wrong("it does not start as an instance"));
        }
        let schema = child(root, LINKBASE, "schemaRef")
            .and_then(|node| node.attribute((XLINK, "href")))
            .ok_or_else(|| wrong("it does not name its schema"))?
            .to_owned();
        let mut contexts = HashMap::new();
        let mut units = HashMap::new();
        let mut company = None;
        for node in root.children().filter(|node| is(*node, INSTANCE)) {
            let Some(id) = node.attribute("id") else {
                continue;
            };
            match node.tag_name().name() {
                "context" => {
                    let context = Context::read(node)?;
                    company.get_or_insert_with(|| context.company.clone());
                    contexts.insert(id, context);
                }
                "unit" => {
                    units.insert(id, unit(node)?);
                }
                _ => {}
            }
        }
        let mut facts = Vec::new();
        let mut spaces = BTreeMap::new();
        for node in root.children().filter(Node::is_element) {
            let Some(id) = node.attribute("contextRef") else {
                continue;
            };
            let context = contexts
                .get(id)
                .ok_or_else(|| wrong(format!("the context {id} is missing")))?;
            let unit = match node.attribute("unitRef") {
                Some(id) => Some(
                    units
                        .get(id)
                        .ok_or_else(|| wrong(format!("the unit {id} is missing")))?
                        .clone(),
                ),
                None => None,
            };
            let is_empty = matches!(node.attribute((SCHEMA, "nil")), Some("true" | "1"));
            let (prefix, space) = taxonomy(node)?;
            spaces.entry(prefix.clone()).or_insert(space);
            facts.push(RawFact {
                namespace: prefix,
                tag: node.tag_name().name().to_owned(),
                dimensions: context.dimensions.clone(),
                unit,
                period: context.period,
                id: node.attribute("id").map(str::to_owned),
                value: (!is_empty).then(|| words(node)),
                // `INF` says that all are exact.
                decimals: node
                    .attribute("decimals")
                    .and_then(|text| text.parse().ok()),
            });
        }
        // A section can have a line of a taxonomy that no fact uses.
        for declared in root.namespaces() {
            if let Some(prefix) = declared.name() {
                spaces
                    .entry(prefix.to_owned())
                    .or_insert_with(|| declared.uri().to_owned());
            }
        }
        Ok(Self {
            schema,
            company: company.ok_or_else(|| wrong("it has no context"))?,
            file: String::new(),
            spaces,
            facts,
        })
    }

    /// Returns the value of the first fact with a name.
    #[must_use]
    pub fn first(&self, tag: &str) -> Option<&str> {
        self.facts
            .iter()
            .find(|fact| fact.tag == tag)
            .and_then(|fact| fact.value.as_deref())
            .map(str::trim)
    }
}

struct Context {
    company: String,
    period: Period,
    dimensions: String,
}

impl Context {
    fn read(node: Node<'_, '_>) -> Result<Self> {
        let company = child(node, INSTANCE, "entity")
            .and_then(|entity| child(entity, INSTANCE, "identifier"))
            .map(words)
            .ok_or_else(|| wrong("a context has no company"))?;
        let period =
            child(node, INSTANCE, "period").ok_or_else(|| wrong("a context has no days"))?;
        let day = |name| {
            child(period, INSTANCE, name)
                .map(|node| day(&words(node)))
                .transpose()
        };
        let period = match (day("instant")?, day("startDate")?, day("endDate")?) {
            (Some(end), None, None) => Period { start: None, end },
            (None, Some(start), Some(end)) => Period {
                start: Some(start),
                end,
            },
            _ => return Err(wrong("a context has other days")),
        };
        let mut parts: Vec<String> = node
            .descendants()
            .filter(|node| is(*node, DIMENSIONS))
            .filter_map(|node| Some((node, node.attribute("dimension")?)))
            .map(|(node, axis)| {
                // A typed member has its own element around the value.
                let member: Vec<&str> = node
                    .descendants()
                    .filter(Node::is_text)
                    .filter_map(|part| part.text())
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .collect();
                format!("{axis}={}", member.join(" ").replace('|', " "))
            })
            .collect();
        parts.sort();
        Ok(Self {
            company,
            period,
            dimensions: parts.join("|"),
        })
    }
}

/// Reads a unit. A division is written with a line, for example `MXN/shares`.
fn unit(node: Node<'_, '_>) -> Result<String> {
    let measures = |node: Node<'_, '_>| {
        node.children()
            .filter(|node| node.has_tag_name((INSTANCE, "measure")))
            .map(|node| {
                let name = words(node);
                name.rsplit_once(':')
                    .map_or(name.clone(), |(_, local)| local.to_owned())
            })
            .collect::<Vec<_>>()
            .join("*")
    };
    let text = match child(node, INSTANCE, "divide") {
        Some(divide) => {
            let part = |name| child(divide, INSTANCE, name).map(measures);
            let (Some(above), Some(below)) = (part("unitNumerator"), part("unitDenominator"))
            else {
                return Err(wrong("a unit has only one part"));
            };
            format!("{above}/{below}")
        }
        None => measures(node),
    };
    if text.is_empty() {
        return Err(wrong("a unit is empty"));
    }
    Ok(text)
}

/// Reads a day. Some files add the time, which says nothing here.
fn day(text: &str) -> Result<Date> {
    let text = text.split('T').next().unwrap_or(text).trim();
    text.parse().map_err(Error::form("a day of an instance"))
}

fn child<'a, 'input>(node: Node<'a, 'input>, space: &str, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|node| node.has_tag_name((space, name)))
}

fn is(node: Node<'_, '_>, space: &str) -> bool {
    node.is_element() && node.tag_name().namespace() == Some(space)
}

fn words(node: Node<'_, '_>) -> String {
    node.children()
        .filter(Node::is_text)
        .filter_map(|part| part.text())
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Returns the prefix of the taxonomy of a fact, and the address of that taxonomy.
fn taxonomy(node: Node<'_, '_>) -> Result<(String, String)> {
    node.tag_name()
        .namespace()
        .and_then(|space| Some((node.lookup_prefix(space)?.to_owned(), space.to_owned())))
        .ok_or_else(|| wrong("a fact has no taxonomy"))
}

/// Returns the name and the content of the instance of a ZIP.
///
/// # Errors
///
/// Fails if the ZIP has another content, or if its file is too large.
pub fn unpack(content: &[u8]) -> Result<(String, Vec<u8>)> {
    only_file(content, LARGEST)
}

/// Returns the name and the content of the only file of a ZIP. The real size counts, not the one that the ZIP says.
fn only_file(content: &[u8], largest: u64) -> Result<(String, Vec<u8>)> {
    let mut archive = ZipArchive::new(Cursor::new(content)).map_err(Error::form("a ZIP"))?;
    if archive.len() != 1 {
        return Err(Error::form("a ZIP")(format!(
            "it has {} files",
            archive.len()
        )));
    }
    let file = archive.by_index(0).map_err(Error::form("a ZIP"))?;
    let name = file.name().map_err(Error::form("a ZIP"))?.into_owned();
    if !name.to_lowercase().ends_with(ENDING) {
        return Err(Error::form("a ZIP")(format!(
            "it has {:?} and not an instance",
            name
        )));
    }
    let mut inside = Vec::new();
    file.take(largest + 1)
        .read_to_end(&mut inside)
        .map_err(Error::form("a ZIP"))?;
    if inside.len() as u64 > largest {
        return Err(Error::form("a ZIP")("its file is too large"));
    }
    Ok((name, inside))
}

/// Turns the bytes of a file into text, with the encoding that its first line says.
fn text(content: &[u8]) -> Result<String> {
    let content = content.strip_prefix(b"\xef\xbb\xbf").unwrap_or(content);
    let head = String::from_utf8_lossy(&content[..content.len().min(200)]).to_lowercase();
    let head = head.split("?>").next().unwrap_or_default();
    if head.contains("iso-8859-1") {
        // The first 256 characters of Unicode are the ones of this encoding.
        Ok(content.iter().copied().map(char::from).collect())
    } else if !head.contains("encoding") || head.contains("utf-8") {
        String::from_utf8(content.to_vec()).map_err(Error::form("the text of a report"))
    } else {
        Err(wrong("it has another encoding"))
    }
}

fn wrong(detail: impl std::fmt::Display) -> Error {
    Error::form("an XBRL instance")(detail)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use jiff::civil::date;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    const EXAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbrli:xbrl xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:link="http://www.xbrl.org/2003/linkbase"
  xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
  xmlns:xbrldi="http://xbrl.org/2006/xbrldi" xmlns:full="urn:full" xmlns:mx="urn:mx">
  <link:schemaRef xlink:href="http://example.invalid/a.xsd"/>
  <xbrli:context id="whole"><xbrli:entity><xbrli:identifier scheme="s">ALFA</xbrli:identifier></xbrli:entity>
    <xbrli:period><xbrli:startDate>2026-01-01</xbrli:startDate><xbrli:endDate>2026-09-30T00:00:00</xbrli:endDate></xbrli:period></xbrli:context>
  <xbrli:context id="part"><xbrli:entity><xbrli:identifier scheme="s">ALFA</xbrli:identifier></xbrli:entity>
    <xbrli:period><xbrli:instant>2026-09-30</xbrli:instant></xbrli:period>
    <xbrli:scenario><xbrldi:typedMember dimension="mx:BankAxis"><mx:Bank>One | Two</mx:Bank></xbrldi:typedMember>
      <xbrldi:explicitMember dimension="full:Axis">full:Member</xbrldi:explicitMember></xbrli:scenario></xbrli:context>
  <xbrli:unit id="money"><xbrli:measure>ISO4217:MXN</xbrli:measure></xbrli:unit>
  <xbrli:unit id="each"><xbrli:divide><xbrli:unitNumerator><xbrli:measure>ISO4217:MXN</xbrli:measure></xbrli:unitNumerator>
    <xbrli:unitDenominator><xbrli:measure>xbrli:shares</xbrli:measure></xbrli:unitDenominator></xbrli:divide></xbrli:unit>
  <full:Revenue contextRef="whole" unitRef="money" decimals="-3">1000</full:Revenue>
  <full:Earnings contextRef="whole" unitRef="each" decimals="INF">1.50</full:Earnings>
  <mx:Note contextRef="part">  Más &amp; más </mx:Note>
  <mx:Nothing contextRef="part" unitRef="money" xsi:nil="true"/>
</xbrli:xbrl>"#;

    fn zip(name: &str, content: &[u8]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content).unwrap();
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn a_fact_has_its_days_its_unit_and_its_parts() {
        let instance = Instance::from_zip(&zip("a.XBRL", EXAMPLE.as_bytes())).unwrap();
        assert_eq!(instance.company, "ALFA");
        assert_eq!(instance.schema, "http://example.invalid/a.xsd");
        let shown: Vec<_> = instance
            .facts
            .iter()
            .map(|fact| {
                (
                    format!("{}:{}", fact.namespace, fact.tag),
                    fact.dimensions.as_str(),
                    fact.unit.as_deref(),
                    fact.value.as_deref(),
                    fact.decimals,
                )
            })
            .collect();
        let parts = "full:Axis=full:Member|mx:BankAxis=One   Two";
        assert_eq!(
            shown,
            [
                (
                    "full:Revenue".to_owned(),
                    "",
                    Some("MXN"),
                    Some("1000"),
                    Some(-3)
                ),
                (
                    "full:Earnings".to_owned(),
                    "",
                    Some("MXN/shares"),
                    Some("1.50"),
                    None
                ),
                ("mx:Note".to_owned(), parts, None, Some("Más & más"), None),
                ("mx:Nothing".to_owned(), parts, Some("MXN"), None, None),
            ]
        );
        let end = date(2026, 9, 30);
        let start = Some(date(2026, 1, 1));
        assert_eq!(instance.facts[0].period, Period { start, end });
        assert_eq!(instance.facts[2].period, Period { start: None, end });
    }

    #[test]
    fn the_first_line_says_the_encoding() {
        let latin: Vec<u8> = EXAMPLE
            .replace("UTF-8", "ISO-8859-1")
            .chars()
            .map(|character| u8::try_from(u32::from(character)).unwrap())
            .collect();
        let read = |content: &[u8]| Instance::from_zip(&zip("a.xbrl", content));
        assert_eq!(read(&latin).unwrap(), read(EXAMPLE.as_bytes()).unwrap());
        assert!(read(EXAMPLE.replace("UTF-8", "UTF-16").as_bytes()).is_err());
        let wrong = String::from_utf8_lossy(&latin).replace("ISO-8859-1", "UTF-8");
        assert!(
            read(wrong.as_bytes()).is_ok(),
            "a replaced character is a character"
        );
        let mut damaged = EXAMPLE.as_bytes().to_vec();
        damaged.push(0xff);
        assert!(read(&damaged).is_err());
    }

    #[test]
    fn a_damaged_or_hostile_file_is_an_error() {
        for (from, to) in [
            (r#"contextRef="whole""#, r#"contextRef="other""#),
            (r#"unitRef="each""#, r#"unitRef="other""#),
            ("2026-01-01", "2026-13-01"),
            (
                "<xbrli:instant>2026-09-30</xbrli:instant>",
                "<xbrli:forever/>",
            ),
            ("2003/instance", "2003/other"),
            ("link:schemaRef", "link:other"),
            ("</xbrli:xbrl>", ""),
            ("<xbrli:xbrl", "<!DOCTYPE a [<!ENTITY b \"c\">]><xbrli:xbrl"),
        ] {
            assert!(Instance::read(&EXAMPLE.replace(from, to)).is_err(), "{to}");
        }
        assert!(Instance::from_zip(b"PK").is_err());
        assert!(Instance::from_zip(&zip("a.exe", EXAMPLE.as_bytes())).is_err());
        let deep = "<a>".repeat(200_000) + &"</a>".repeat(200_000);
        assert!(
            Instance::read(&deep).is_err(),
            "depth does not end the program"
        );
    }

    #[test]
    fn the_real_size_of_a_file_has_a_limit() {
        let small = zip("a.xbrl", &[b' '; 5001]);
        assert!(small.len() < 500);
        assert!(only_file(&small, 5001).is_ok());
        let error = only_file(&small, 5000).unwrap_err().to_string();
        assert!(error.contains("too large"), "{error}");
    }
}
