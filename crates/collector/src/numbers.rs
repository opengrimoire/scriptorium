//! Builds the sections of a report from its extracted rows: the lines of the company, in its order.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use scriptorium_protocol::{
    CellPlace, Finding, Period, PlacedFinding, Row, Section, Statement, Table, Value,
};

use crate::Result;
use crate::rows::{Exact, NamedRow, read};

/// Endings of tags that only describe how a section is built. They are not lines of the document.
const STRUCTURE: [&str; 9] = [
    "Table",
    "Axis",
    "Domain",
    "Member",
    "LineItems",
    "Tabla",
    "Eje",
    "Miembro",
    "PartidasDeLineas",
];
/// The taxonomy adds this to the label of a heading that the document does not name.
const ABSTRACT_LABEL: &str = "[Abstract]";
/// A column has at least one of this many of the numbers of the fullest column.
const COLUMN_SHARE: usize = 10;
/// Words of the unit that a company adds to a label, for example "(in dollars per share)".
const UNIT_WORDS: [&str; 9] = [
    "in",
    "per",
    "share",
    "shares",
    "dollars",
    "usd",
    "$",
    "thousands",
    "millions",
];
/// Kinds of element that a taxonomy writes at the end of its own labels, for example "Service [Member]".
const KINDS: [&str; 13] = [
    "Abstract",
    "Axis",
    "Domain",
    "Line Items",
    "Member",
    "Table",
    "Text Block",
    "bloque de texto",
    "eje",
    "miembro",
    "partidas",
    "sinopsis",
    "tabla",
];

const FACT: [&str; 10] = [
    "namespace",
    "tag",
    "dimensions",
    "unit",
    "period_start",
    "period_end",
    "value",
    "text",
    "decimals",
    "statement",
];
const LINE: [&str; 11] = [
    "role",
    "title",
    "statement",
    "position",
    "depth",
    "namespace",
    "tag",
    "label",
    "heading",
    "negated",
    "total",
];

/// A value of a report, with its period and its part of the company.
#[derive(Clone, Debug)]
pub(crate) struct Fact {
    pub namespace: String,
    pub tag: String,
    pub dimensions: String,
    pub unit: Option<String>,
    pub period: Period,
    pub content: Content,
    /// Decimals that the company says are exact. More is better.
    pub decimals: Option<i32>,
    pub statement: Option<Statement>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Content {
    Number(Exact),
    /// Words, which can be only the start of a text. Then the number of the fact finds the rest.
    Words {
        text: String,
        whole: Option<usize>,
    },
}

impl Content {
    /// Tells whether the company left the text empty.
    pub(crate) fn is_empty(&self) -> bool {
        matches!(self, Self::Words { text, whole: None } if text.is_empty())
    }
}

/// A line of a section.
#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub role: String,
    pub title: String,
    pub statement: Option<Statement>,
    pub position: i32,
    pub depth: i32,
    pub namespace: String,
    pub tag: String,
    pub label: String,
    pub heading: bool,
    pub negated: bool,
    pub total: bool,
}

/// Reads the numbers of a report. The main statements go first, and a section without values is left out.
///
/// # Errors
///
/// Fails if a file is damaged or has an unknown form.
pub fn read_report(facts: &Path, lines: &Path) -> Result<Vec<(Section, Table)>> {
    Ok(build(&read_facts(facts)?, read_lines(lines)?))
}

fn read_facts(path: &Path) -> Result<Vec<Fact>> {
    let facts = read(path, &FACT, |row| {
        let number = row.optional_decimal("value")?.map(Content::Number);
        let content = match number {
            Some(number) => Some(number),
            None => row
                .optional_text("text")?
                .map(|text| Content::Words { text, whole: None }),
        };
        Ok(match content {
            Some(content) => Some(Fact {
                namespace: row.text("namespace")?,
                tag: row.text("tag")?,
                dimensions: row.text("dimensions")?,
                unit: row.optional_text("unit")?,
                period: Period {
                    start: row.optional_date("period_start")?,
                    end: row.date("period_end")?,
                },
                content,
                decimals: row.optional_int("decimals")?,
                statement: statement(row)?,
            }),
            // The company says that there is nothing here.
            None => None,
        })
    })?;
    Ok(facts.into_iter().flatten().collect())
}

fn read_lines(path: &Path) -> Result<Vec<Line>> {
    read(path, &LINE, |row| {
        Ok(Line {
            role: row.text("role")?,
            title: row.text("title")?,
            statement: statement(row)?,
            position: row.int("position")?,
            depth: row.int("depth")?,
            namespace: row.text("namespace")?,
            tag: row.text("tag")?,
            label: row.text("label")?,
            heading: row.flag("heading")?,
            negated: row.flag("negated")?,
            total: row.flag("total")?,
        })
    })
}

fn statement(row: &NamedRow<'_>) -> Result<Option<Statement>> {
    Ok(match row.optional_text("statement")?.as_deref() {
        Some("income") => Some(Statement::Income),
        Some("balance") => Some(Statement::Balance),
        Some("cash_flow") => Some(Statement::CashFlow),
        _ => None,
    })
}

/// Builds the sections of a report from its facts and its lines. A section without values is left out.
pub(crate) fn build(facts: &[Fact], lines: Vec<Line>) -> Vec<(Section, Table)> {
    let mut by_tag: HashMap<(&str, &str), Vec<&Fact>> = HashMap::new();
    for fact in facts {
        by_tag
            .entry((&fact.namespace, &fact.tag))
            .or_default()
            .push(fact);
    }
    let mut roles: Vec<(String, Vec<Line>)> = Vec::new();
    let mut places: HashMap<String, usize> = HashMap::new();
    for line in lines {
        let place = *places.entry(line.role.clone()).or_insert_with(|| {
            roles.push((line.role.clone(), Vec::new()));
            roles.len() - 1
        });
        roles[place].1.push(line);
    }
    let mut sections: Vec<(Section, Table)> = roles
        .into_iter()
        .filter_map(|(role, mut lines)| {
            lines.sort_by_key(|line| line.position);
            let first = lines.first()?;
            let section = Section {
                role: role.clone(),
                title: title(&first.title).to_owned(),
                statement: first.statement,
            };
            let table = table(role, &lines, &by_tag)?;
            Some((section, table))
        })
        .collect();
    // The order of the report stays inside each of the two groups.
    sections.sort_by_key(|(section, _)| (section.statement.is_none(), section.statement));
    sections
}

/// Builds the table of one section, or none if the report gives no value for it.
fn table(
    role: String,
    lines: &[Line],
    by_tag: &HashMap<(&str, &str), Vec<&Fact>>,
) -> Option<Table> {
    let statement = lines.first()?.statement;
    let tags: BTreeSet<(&str, &str)> = lines
        .iter()
        .filter(|line| !line.heading)
        .map(Line::key)
        .collect();
    let mut facts: Vec<&Fact> = tags
        .iter()
        .filter_map(|tag| by_tag.get(tag))
        .flatten()
        .copied()
        .collect();
    // A note can repeat a number of the statement, sometimes rounded. The one in the statement goes first.
    facts.sort_by_key(|fact| {
        (
            fact.content.is_empty(),
            statement.is_some() && fact.statement != statement,
            Reverse(fact.decimals),
        )
    });
    let members: Vec<&Line> = lines
        .iter()
        .filter(|line| line.tag.ends_with("Member"))
        .collect();
    let sheet = Sheet {
        periods: columns(&facts, &members, statement),
        members,
        facts,
    };
    let mut rows = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.is_structure() || line.is_root() || !sheet.has(line, &lines[index + 1..]) {
            continue;
        }
        let turn = if lines[index + 1..]
            .iter()
            .any(|later| later.key() == line.key())
        {
            Turn::Opening
        } else if lines[..index]
            .iter()
            .any(|earlier| earlier.key() == line.key())
        {
            Turn::Closing
        } else {
            Turn::Only
        };
        sheet.add(line, turn, &mut rows);
    }
    if rows
        .iter()
        .all(|row| row.values.iter().flatten().all(Value::is_empty))
    {
        return None;
    }
    let margin = rows.iter().map(|row| row.depth).min().unwrap_or(0);
    for row in &mut rows {
        row.depth -= margin;
    }
    Some(Table {
        role,
        periods: sheet.periods,
        rows,
    })
}

/// Place of a line among the lines with the same tag.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// No other line has the tag.
    Only,
    /// Another one comes later, as for the cash at the start of a year.
    Opening,
    /// The last one.
    Closing,
}

impl Line {
    fn key(&self) -> (&str, &str) {
        (&self.namespace, &self.tag)
    }

    fn is_structure(&self) -> bool {
        self.heading && STRUCTURE.iter().any(|ending| self.tag.ends_with(ending))
    }

    /// Tells whether a line is only the name of the section in the taxonomy.
    fn is_root(&self) -> bool {
        self.heading && self.depth == 0 && self.label.ends_with(ABSTRACT_LABEL)
    }

    fn row(&self, label: &str, depth: i32, values: Vec<Option<Value>>) -> Row {
        Row {
            label: clean(label),
            tag: self.tag.clone(),
            depth: u16::try_from(depth).unwrap_or(0),
            heading: values.is_empty(),
            total: self.total && !values.is_empty(),
            part: false,
            values,
        }
    }
}

/// The values of a section, which its lines are matched with.
struct Sheet<'a> {
    facts: Vec<&'a Fact>,
    periods: Vec<Period>,
    members: Vec<&'a Line>,
}

impl Sheet<'_> {
    /// Tells whether the document has a line. A company can leave a line of an earlier report in its list. A heading
    /// needs one line below it.
    fn has(&self, line: &Line, next: &[Line]) -> bool {
        if line.heading {
            return next
                .iter()
                .take_while(|other| other.depth > line.depth)
                .any(|other| !other.heading && self.has(other, &[]));
        }
        self.facts
            .iter()
            .filter(|fact| fact.is_of(line))
            .any(|fact| {
                fact.dimensions.is_empty()
                    || self
                        .members
                        .iter()
                        .any(|member| is_part(fact, Some(member)))
            })
    }

    /// Adds the rows of one line. A line that the section divides, for example sales by products and services, gets one
    /// row for each part before its total.
    fn add(&self, line: &Line, turn: Turn, rows: &mut Vec<Row>) {
        if line.heading {
            rows.push(line.row(&line.label, line.depth, Vec::new()));
            return;
        }
        let parts: Vec<Row> = self
            .members
            .iter()
            .filter_map(|member| {
                let values = self.values(line, Some(member), turn);
                values
                    .iter()
                    .any(Option::is_some)
                    .then(|| line.row(&member.label, line.depth + 1, values))
            })
            .map(|part| Row {
                total: false,
                part: true,
                ..part
            })
            .collect();
        let whole = line.row(&line.label, line.depth, self.values(line, None, turn));
        let has_whole = whole.values.iter().any(Option::is_some);
        if parts.is_empty() {
            if has_whole {
                rows.push(whole);
            }
            return;
        }
        rows.push(line.row(&line.label, line.depth, Vec::new()));
        rows.extend(parts);
        if has_whole {
            rows.push(whole);
        }
    }

    /// Finds the value of a line for each period. When a line repeats, as cash does at the start and at the end of a
    /// cash flow statement, all but the last one show the opening balance.
    fn values(&self, line: &Line, part: Option<&Line>, turn: Turn) -> Vec<Option<Value>> {
        self.periods
            .iter()
            .map(|&period| {
                let moment = moment(period, turn == Turn::Opening);
                self.facts
                    .iter()
                    .filter(|fact| fact.is_of(line) && is_part(fact, part))
                    .find(|fact| [Some(period), moment].contains(&Some(fact.period)))
                    .map(|fact| fact.value(line.negated))
            })
            .collect()
    }
}

impl Fact {
    fn is_of(&self, line: &Line) -> bool {
        self.tag == line.tag && self.namespace == line.namespace
    }

    /// Returns the value with the sign that the document shows.
    fn value(&self, negated: bool) -> Value {
        match &self.content {
            Content::Number(number) => Value {
                text: if negated { number.negated() } else { *number }.to_string(),
                numeric: true,
                whole: None,
                unit: self.unit.clone(),
            },
            Content::Words { text, whole } => Value {
                text: text.clone(),
                numeric: false,
                whole: *whole,
                unit: None,
            },
        }
    }
}

/// Returns the day whose balance a column shows: the last day, or the one before the first for an opening balance.
fn moment(period: Period, opens: bool) -> Option<Period> {
    if opens {
        return opening(period);
    }
    Some(Period {
        start: None,
        end: period.end,
    })
}

/// Returns the day before a range, whose closing balance opens the range.
fn opening(period: Period) -> Option<Period> {
    Some(Period {
        start: None,
        end: period.start?.yesterday().ok()?,
    })
}

/// Lists the periods of a section, with the newest first. A range wins over a moment, because a cash flow statement
/// also has balances.
fn columns(facts: &[&Fact], members: &[&Line], statement: Option<Statement>) -> Vec<Period> {
    let shown_facts: Vec<&&Fact> = facts
        .iter()
        .filter(|fact| {
            !fact.content.is_empty()
                && (fact.dimensions.is_empty()
                    || members.iter().any(|member| is_part(fact, Some(member))))
        })
        .collect();
    let ranges = shown_facts.iter().any(|fact| fact.period.start.is_some());
    let mut tags: BTreeMap<Period, BTreeSet<(&str, &str)>> = BTreeMap::new();
    let mut marked: BTreeMap<Period, usize> = BTreeMap::new();
    for fact in shown_facts {
        if fact.period.start.is_some() == ranges {
            tags.entry(fact.period)
                .or_default()
                .insert((&fact.tag, &fact.dimensions));
            if statement.is_some() && fact.statement == statement {
                *marked.entry(fact.period).or_default() += 1;
            }
        }
    }
    // A section that knows its place says which periods it shows. One number with a wrong period is not a column.
    let fullest = marked.values().copied().max().unwrap_or(0);
    marked.retain(|_, count| *count * COLUMN_SHARE >= fullest);
    // In a statement without places, a period of a note has only a few of the lines.
    let most = tags.values().map(BTreeSet::len).max().unwrap_or(0);
    tags.into_iter()
        .rev()
        .filter(|(period, tags)| {
            if statement.is_none() {
                true
            } else if marked.is_empty() {
                tags.len() * 2 >= most
            } else {
                marked.contains_key(period)
            }
        })
        .map(|(period, _)| period)
        .collect()
}

/// Tells whether a fact is about one member and nothing narrower, or about the whole company.
fn is_part(fact: &Fact, part: Option<&Line>) -> bool {
    match part {
        None => fact.dimensions.is_empty(),
        Some(line) => member(&fact.dimensions) == Some(line.tag.as_str()),
    }
}

/// Returns the name of the only member of the dimensions, without its taxonomy.
fn member(dimensions: &str) -> Option<&str> {
    if dimensions.contains('|') {
        return None;
    }
    let (_, name) = dimensions.split_once('=')?;
    Some(name.rsplit_once(':').map_or(name, |(_, local)| local))
}

/// Removes the unit and the kind of element at the end of a label. The table already shows the unit, and the kind is
/// not a word of the company.
fn clean(label: &str) -> String {
    let label = without_kind(label);
    let text = label
        .strip_suffix(')')
        .and_then(|open| open.rsplit_once('('))
        .filter(|(text, unit)| {
            !text.trim().is_empty()
                && unit
                    .split_whitespace()
                    .all(|word| UNIT_WORDS.contains(&word.to_lowercase().as_str()))
        })
        .map_or(label, |(text, _)| text);
    text.trim_end().to_owned()
}

pub(crate) fn without_kind(label: &str) -> &str {
    let label = label.trim_end();
    label
        .strip_suffix(']')
        .and_then(|open| open.rsplit_once('['))
        .filter(|(text, kind)| {
            !text.trim().is_empty() && KINDS.iter().any(|known| known.eq_ignore_ascii_case(kind))
        })
        .map_or(label, |(text, _)| text.trim_end())
}

/// Returns the title of a section without the number and the kind of page that go before it, for example
/// "0000002 - Statement - ".
fn title(text: &str) -> &str {
    let mut parts = text.splitn(3, " - ");
    match (parts.next(), parts.next(), parts.next()) {
        (Some(number), Some(_), Some(title))
            if !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            title.trim()
        }
        _ => text.trim(),
    }
}

/// Finds the cells that show the number of a finding.
#[must_use]
pub fn place(finding: Finding, tables: &[(Section, Table)]) -> PlacedFinding {
    let mut label = None;
    let mut cells = Vec::new();
    for (section, table) in tables {
        for (number, row) in table.rows.iter().enumerate() {
            if row.part || row.heading || row.tag != finding.tag {
                continue;
            }
            let opens = table.rows[number + 1..]
                .iter()
                .any(|later| !later.part && !later.heading && later.tag == row.tag);
            for (column, (value, &period)) in row.values.iter().zip(&table.periods).enumerate() {
                let is_shown = value
                    .as_ref()
                    .is_some_and(|value| value.unit.as_deref() == Some(finding.unit.as_str()));
                if is_shown && [Some(period), moment(period, opens)].contains(&Some(finding.period))
                {
                    label.get_or_insert_with(|| row.label.clone());
                    cells.push(CellPlace {
                        role: section.role.clone(),
                        row: number,
                        column,
                    });
                }
            }
        }
    }
    PlacedFinding {
        finding,
        label,
        cells,
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::{Date, date};
    use scriptorium_protocol::Rule;

    use super::*;

    fn fact(tag: &str, start: Option<Date>, end: Date, value: i128, dimensions: &str) -> Fact {
        Fact {
            namespace: "us-gaap".to_owned(),
            tag: tag.to_owned(),
            dimensions: dimensions.to_owned(),
            unit: Some("USD".to_owned()),
            period: Period { end, start },
            content: Content::Number(Exact::new(value, 0)),
            decimals: Some(-6),
            statement: Some(Statement::CashFlow),
        }
    }

    fn line(position: i32, depth: i32, tag: &str, label: &str, heading: bool) -> Line {
        Line {
            role: "cash".to_owned(),
            title: "0005 - Statement - Cash flows".to_owned(),
            statement: Some(Statement::CashFlow),
            position,
            depth,
            namespace: "us-gaap".to_owned(),
            tag: tag.to_owned(),
            label: label.to_owned(),
            heading,
            negated: false,
            total: false,
        }
    }

    fn shown(table: &Table) -> Vec<(&str, u16, Vec<Option<&str>>)> {
        table
            .rows
            .iter()
            .map(|row| {
                let values = row
                    .values
                    .iter()
                    .map(|value| value.as_ref().map(|value| value.text.as_str()))
                    .collect();
                (row.label.as_str(), row.depth, values)
            })
            .collect()
    }

    #[test]
    fn balances_open_and_close_a_period() {
        let year = |year| (Some(date(year, 1, 1)), date(year, 12, 31));
        let facts = [
            fact("Cash", None, date(2023, 12, 31), 5, ""),
            fact("Cash", None, date(2024, 12, 31), 7, ""),
            fact("Cash", None, date(2025, 12, 31), 4, ""),
            fact("Change", year(2024).0, year(2024).1, 2, ""),
            fact("Change", year(2025).0, year(2025).1, -3, ""),
        ];
        let mut change = line(3, 1, "Change", "Decrease (in dollars)", false);
        change.negated = true;
        let lines = vec![
            line(4, 1, "Cash", "End", false),
            change,
            line(2, 1, "Cash", "Beginning", false),
            line(1, 0, "CashAbstract", "Cash [Abstract]", true),
        ];
        let sections = build(&facts, lines);
        let (section, table) = &sections[0];
        assert_eq!(section.title, "Cash flows");
        assert_eq!(
            shown(table),
            [
                ("Beginning", 0, vec![Some("7"), Some("5")]),
                ("Decrease", 0, vec![Some("3"), Some("-2")]),
                ("End", 0, vec![Some("4"), Some("7")]),
            ]
        );
    }

    #[test]
    fn a_line_shows_its_parts_before_its_total() {
        let (start, end) = (Some(date(2025, 1, 1)), date(2025, 12, 31));
        let facts = [
            fact("Sales", start, end, 10, ""),
            fact("Sales", start, end, 6, "srt:Axis=us-gaap:ProductMember"),
            fact("Sales", start, end, 4, "srt:Axis=us-gaap:ServiceMember"),
            fact(
                "Sales",
                start,
                end,
                1,
                "a:X=b:ProductMember|c:Y=d:OtherMember",
            ),
        ];
        let lines = vec![
            line(1, 0, "ProductMember", "Product [Member]", true),
            line(2, 0, "ServiceMember", "Service [Member]", true),
            line(3, 0, "Sales", "Net sales", false),
            line(4, 0, "Old", "A line without a number", false),
        ];
        let sections = build(&facts, lines);
        assert_eq!(
            shown(&sections[0].1),
            [
                ("Net sales", 0, vec![]),
                ("Product", 1, vec![Some("6")]),
                ("Service", 1, vec![Some("4")]),
                ("Net sales", 0, vec![Some("10")]),
            ]
        );
    }

    #[test]
    fn a_finding_is_in_the_cells_that_show_its_day() {
        let (first, end) = (date(2025, 1, 1), date(2025, 3, 31));
        let before = date(2024, 12, 31);
        let facts = [
            fact("Change", Some(first), end, 1, ""),
            fact("Cash", None, before, 4, ""),
            fact("Cash", None, end, 5, ""),
        ];
        let lines = vec![
            line(1, 0, "Cash", "Cash at the start", false),
            line(2, 0, "Change", "Change", false),
            line(3, 0, "Cash", "Cash at the end", false),
        ];
        let tables = build(&facts, lines);
        let placed = |day: Date| {
            let finding = Finding {
                rule: Rule::Sum,
                tag: "Cash".to_owned(),
                period: Period {
                    start: None,
                    end: day,
                },
                unit: "USD".to_owned(),
                stated: "0".to_owned(),
                expected: None,
                earlier: None,
            };
            let placed = place(finding, &tables);
            let cells: Vec<_> = placed.cells.iter().map(|at| (at.row, at.column)).collect();
            (placed.label, cells)
        };
        let shown = |label: &str, row| (Some(label.to_owned()), vec![(row, 0)]);
        assert_eq!(placed(before), shown("Cash at the start", 0));
        assert_eq!(placed(end), shown("Cash at the end", 2));
        assert_eq!(placed(date(2023, 12, 31)), (None, Vec::new()));
    }

    #[test]
    fn a_section_without_values_is_left_out_and_the_statements_go_first() {
        let mut note = line(1, 0, "Cash", "Cash", false);
        note.role = "note".to_owned();
        note.statement = None;
        let mut empty = line(1, 0, "Nothing", "Nothing", false);
        empty.role = "empty".to_owned();
        let lines = vec![note, empty, line(1, 0, "Cash", "Cash", false)];
        let facts = [fact("Cash", None, date(2025, 12, 31), 4, "")];
        let sections = build(&facts, lines);
        let roles: Vec<_> = sections
            .iter()
            .map(|(section, _)| section.role.as_str())
            .collect();
        assert_eq!(roles, ["cash", "note"]);
    }

    #[test]
    fn a_label_has_no_unit_and_no_kind_of_element() {
        for (label, words) in [
            ("Service [Member]", "Service"),
            ("Diluted (in dollars per share)", "Diluted"),
            ("[Member]", "[Member]"),
            ("Net income (loss)", "Net income (loss)"),
        ] {
            assert_eq!(clean(label), words);
        }
    }
}
