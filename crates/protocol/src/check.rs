//! What the automatic checks of a report gave.

use serde::{Deserialize, Serialize};

use crate::Period;

/// The result of the checks of one report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Check {
    /// The file could not be read. It stays as it came.
    Unread {
        /// Technical detail.
        reason: String,
    },
    /// The numbers were read and compared.
    Done {
        /// Comparisons that agree.
        passed: u32,
        /// Comparisons inside the report that do not agree.
        failed: u32,
        /// Numbers that an earlier report of the company states with another value. A company can state a past
        /// period again, so this is not a failure.
        changed: u32,
    },
}

/// What a check compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// A value with a unit must be a number.
    Number,
    /// A number that the report states twice must be the same.
    Repeated,
    /// Assets must be what the company owes and what belongs to its owners.
    Balance,
    /// A total must be the sum of its lines.
    Sum,
    /// A balance at the start of a period and its change must give the balance at the end.
    Change,
    /// An earlier report of the company has the same number. A difference is a change, not a failure.
    Earlier,
}

/// A number that does not agree with another one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The check.
    pub rule: Rule,
    /// Name of the number in the taxonomy.
    pub tag: String,
    /// Its days.
    pub period: Period,
    /// Its unit.
    pub unit: String,
    /// What the report states, as decimal text.
    pub stated: String,
    /// What the check gives, or none if there is nothing to compare.
    pub expected: Option<String>,
    /// The earlier report that has another number.
    pub earlier: Option<String>,
}

/// The place of a value in the tables of a report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellPlace {
    /// Name of the section.
    pub role: String,
    /// Its row, from 0.
    pub row: usize,
    /// Its column, from 0.
    pub column: usize,
}

/// A finding and the places that show it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedFinding {
    /// The finding.
    pub finding: Finding,
    /// Words of the report for the number, if a section shows it.
    pub label: Option<String>,
    /// The cells that show it.
    pub cells: Vec<CellPlace>,
}
