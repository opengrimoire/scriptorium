//! Calendar quarters, the columns of the map.

use std::fmt;
use std::str::FromStr;

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

/// Quarters in a year.
const QUARTERS: i32 = 4;
/// Months in a quarter.
const MONTHS: i8 = 3;
/// Days from the middle of a quarter to its end. Fiscal quarters end some weeks before or after the calendar ones, so
/// the middle decides.
const HALF_QUARTER_DAYS: i64 = 45;

/// A calendar quarter, written as `2016-Q1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Quarter {
    year: i16,
    number: i8,
}

/// The text is not a quarter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotAQuarter(String);

impl fmt::Display for NotAQuarter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is not a quarter such as 2016-Q1", self.0)
    }
}

impl std::error::Error for NotAQuarter {}

impl Quarter {
    /// Returns a quarter, or none if the number is not from 1 to 4 or the year does not have four digits.
    #[must_use]
    pub fn new(year: i16, number: i8) -> Option<Self> {
        ((1..=4).contains(&number) && (1000..=9999).contains(&year))
            .then_some(Self { year, number })
    }

    /// Returns the calendar quarter that a reported quarter mostly covers.
    #[must_use]
    pub fn of_period_end(end: Date) -> Option<Self> {
        let middle = end
            .checked_sub(jiff::Span::new().days(HALF_QUARTER_DAYS))
            .ok()?;
        Self::new(middle.year(), (middle.month() - 1) / MONTHS + 1)
    }

    /// The year.
    #[must_use]
    pub fn year(self) -> i16 {
        self.year
    }

    /// The number, from 1 to 4.
    #[must_use]
    pub fn number(self) -> i8 {
        self.number
    }

    /// Returns the quarter that is `steps` later, or earlier if it is negative.
    #[must_use]
    pub fn plus(self, steps: i32) -> Option<Self> {
        let index = self.index().checked_add(steps)?;
        Self::new(
            i16::try_from(index.div_euclid(QUARTERS)).ok()?,
            i8::try_from(index.rem_euclid(QUARTERS)).ok()? + 1,
        )
    }

    /// Returns how many quarters go from `other` to this one.
    #[must_use]
    pub fn since(self, other: Self) -> i32 {
        self.index() - other.index()
    }

    fn index(self) -> i32 {
        i32::from(self.year) * QUARTERS + i32::from(self.number) - 1
    }
}

impl fmt::Display for Quarter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-Q{}", self.year, self.number)
    }
}

impl From<Quarter> for String {
    fn from(quarter: Quarter) -> Self {
        quarter.to_string()
    }
}

impl TryFrom<String> for Quarter {
    type Error = NotAQuarter;

    fn try_from(text: String) -> Result<Self, NotAQuarter> {
        text.parse()
    }
}

impl FromStr for Quarter {
    type Err = NotAQuarter;

    fn from_str(text: &str) -> Result<Self, NotAQuarter> {
        text.split_once("-Q")
            .and_then(|(year, number)| Self::new(year.parse().ok()?, number.parse().ok()?))
            .filter(|quarter| quarter.to_string() == text)
            .ok_or_else(|| NotAQuarter(text.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn quarter(text: &str) -> Quarter {
        text.parse().expect("a quarter")
    }

    #[test]
    fn a_fiscal_quarter_goes_to_the_calendar_quarter_that_it_covers() {
        for (end, expected) in [
            (date(2016, 3, 31), "2016-Q1"),
            (date(2015, 12, 26), "2015-Q4"),
            (date(2026, 1, 31), "2025-Q4"),
            (date(2026, 9, 26), "2026-Q3"),
        ] {
            assert_eq!(Quarter::of_period_end(end), Some(quarter(expected)));
        }
    }

    #[test]
    fn steps_cross_the_years() {
        assert_eq!(quarter("2016-Q4").plus(1), Some(quarter("2017-Q1")));
        assert_eq!(quarter("2016-Q1").plus(-1), Some(quarter("2015-Q4")));
        assert_eq!(quarter("2026-Q3").since(quarter("2016-Q1")), 42);
    }

    #[test]
    fn only_the_exact_form_is_a_quarter() {
        for text in [
            "2016-Q0", "2016-Q5", "2016Q1", "16-Q1", "2016-Q01", "2016-Q+1", "",
        ] {
            assert!(text.parse::<Quarter>().is_err(), "{text}");
        }
    }
}
