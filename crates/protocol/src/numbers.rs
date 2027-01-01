//! The numbers that a program read from a report.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::PlacedFinding;

/// The sections of a report, without their numbers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sections {
    /// The sections, in the order of the report.
    pub sections: Vec<Section>,
    /// The first numbers that do not agree with others, if a check found any.
    pub findings: Vec<PlacedFinding>,
}

/// A section of a report, for example its balance sheet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    /// Name of the section in the file.
    pub role: String,
    /// Title for people, in the language of the report.
    pub title: String,
    /// Which main statement it is, if it is one.
    pub statement: Option<Statement>,
}

/// The three main statements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Statement {
    /// Income statement.
    Income,
    /// Balance sheet.
    Balance,
    /// Cash flow statement.
    CashFlow,
}

/// The numbers of one section, as the company reported them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    /// Name of the section in the file.
    pub role: String,
    /// The columns, with the newest first.
    pub periods: Vec<Period>,
    /// The rows, in the order of the report.
    pub rows: Vec<Row>,
}

/// A range of days, or one day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Period {
    /// Last day.
    pub end: Date,
    /// First day, or none for the balance of one day.
    pub start: Option<Date>,
}

/// One row of a section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// Words of the company.
    pub label: String,
    /// Name in the taxonomy.
    pub tag: String,
    /// Level under other rows.
    pub depth: u16,
    /// Tells whether the row has no values of its own.
    pub heading: bool,
    /// Tells whether the company shows the row as a total.
    pub total: bool,
    /// Tells whether the numbers are of a part of the company, and not of the whole company.
    pub part: bool,
    /// One value for each period. An empty one means that the section does not report it.
    pub values: Vec<Option<Value>>,
}

/// A value of a report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Value {
    /// The exact number as decimal text, or words.
    pub text: String,
    /// Tells whether the text is a number.
    pub numeric: bool,
    /// Number of the fact, if its text is too long for a table. Then the words are only its start.
    pub whole: Option<usize>,
    /// Unit in the file, for example `USD`.
    pub unit: Option<String>,
}

impl Value {
    /// Tells whether the company has a place for a text and left it empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.whole.is_none()
    }
}
