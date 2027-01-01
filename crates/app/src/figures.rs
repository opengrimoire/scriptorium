//! How a table of numbers looks. The shown number is always exact, never rounded.

use scriptorium_protocol::{Period, Table, Value};

use crate::language::{Language, MONTHS, group_digits};

/// What stands for a number that the report does not have.
pub const MISSING: &str = "–";

/// Average days of a month.
const MONTH: f64 = 30.44;

/// Zeros that all the amounts of a table share, so that the table can leave them out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scale {
    #[default]
    One,
    Thousands,
    Millions,
}

impl Scale {
    fn zeros(self) -> usize {
        match self {
            Self::One => 0,
            Self::Thousands => 3,
            Self::Millions => 6,
        }
    }

    /// The largest scale that changes no amount.
    pub fn of(table: &Table) -> Self {
        let zeros = table
            .rows
            .iter()
            .flat_map(|row| &row.values)
            .flatten()
            .filter(|value| is_amount(value))
            .filter_map(|value| zeros_of(&value.text))
            .min();
        match zeros {
            Some(6..) => Self::Millions,
            Some(3..) => Self::Thousands,
            _ => Self::One,
        }
    }
}

/// Tells whether a value is money, and not a number of shares or a ratio.
fn is_amount(value: &Value) -> bool {
    value.numeric
        && value
            .unit
            .as_deref()
            .is_some_and(|unit| unit.len() == 3 && unit.chars().all(|c| c.is_ascii_uppercase()))
}

/// Zeros at the end of a whole number. A zero has any scale, so it says nothing.
fn zeros_of(text: &str) -> Option<usize> {
    let digits = text.trim_start_matches('-');
    if digits.contains('.') {
        return Some(0);
    }
    let rest = digits.trim_end_matches('0');
    (!rest.is_empty()).then_some(digits.len() - rest.len())
}

/// The currency of the amounts, if all have the same one.
pub fn currency(table: &Table) -> Option<&str> {
    let mut units = table
        .rows
        .iter()
        .flat_map(|row| &row.values)
        .flatten()
        .filter(|value| is_amount(value))
        .filter_map(|value| value.unit.as_deref());
    let first = units.next()?;
    units.all(|unit| unit == first).then_some(first)
}

/// A value as the table shows it.
pub fn shown(value: &Value, scale: Scale) -> String {
    if !value.numeric {
        return value.text.clone();
    }
    let zeros = if is_amount(value) { scale.zeros() } else { 0 };
    let (sign, digits) = match value.text.strip_prefix('-') {
        Some(digits) => ("\u{2212}", digits),
        None => ("", value.text.as_str()),
    };
    let (whole, decimals) = match digits.split_once('.') {
        Some((whole, decimals)) => (whole, Some(decimals)),
        None => (digits, None),
    };
    let whole = if zeros > 0 && whole.len() > zeros {
        &whole[..whole.len() - zeros]
    } else {
        whole
    };
    let whole = group_digits(whole);
    match decimals {
        Some(decimals) => format!("{sign}{whole}.{decimals}"),
        None => format!("{sign}{whole}"),
    }
}

/// A whole number with its unit, such as `1,234.5 MXN`.
pub fn amount(text: &str, unit: Option<&str>) -> String {
    let number = shown(
        &Value {
            text: text.to_owned(),
            numeric: true,
            whole: None,
            unit: None,
        },
        Scale::One,
    );
    match unit {
        Some(unit) => format!("{number} {unit}"),
        None => number,
    }
}

/// The length of a period and its last day. A balance has only the day.
pub fn period(period: &Period, language: Language) -> (Option<String>, String) {
    let length = period.start.map(|start| {
        let days = (period.end - start).get_days() + 1;
        // A period has a small number of months.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let months = (f64::from(days) / MONTH).round().max(0.0) as u64;
        language.count(months, &MONTHS)
    });
    (length, language.day(period.end))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use scriptorium_protocol::Row;

    use super::*;

    fn value(text: &str, unit: &str) -> Value {
        Value {
            text: text.to_owned(),
            numeric: true,
            whole: None,
            unit: Some(unit.to_owned()),
        }
    }

    fn table(values: &[Value]) -> Table {
        Table {
            role: String::new(),
            periods: vec![],
            rows: values
                .iter()
                .map(|value| Row {
                    label: String::new(),
                    tag: String::new(),
                    depth: 0,
                    heading: false,
                    total: false,
                    part: false,
                    values: vec![Some(value.clone())],
                })
                .collect(),
        }
    }

    #[test]
    fn a_scale_never_hides_a_digit() {
        let scale = |values: &[&str]| {
            let values: Vec<_> = values.iter().map(|text| value(text, "USD")).collect();
            Scale::of(&table(&values))
        };
        assert_eq!(scale(&["1000000", "-25000000", "0"]), Scale::Millions);
        assert_eq!(scale(&["1000000", "25500"]), Scale::One);
        assert_eq!(scale(&["1000000", "255000"]), Scale::Thousands);
        assert_eq!(scale(&["1000000", "1.5"]), Scale::One);
        assert_eq!(scale(&["0"]), Scale::One);
    }

    #[test]
    fn shares_do_not_follow_the_scale_of_the_money() {
        let values = [value("94930000000", "USD"), value("0.97", "USD/shares")];
        let table = table(&values);
        let scale = Scale::of(&table);
        assert_eq!(scale, Scale::Millions);
        assert_eq!(currency(&table), Some("USD"));
        assert_eq!(shown(&values[0], scale), "94,930");
        assert_eq!(shown(&values[1], scale), "0.97");
        assert_eq!(
            shown(&value("15115823000", "shares"), scale),
            "15,115,823,000"
        );
        assert_eq!(shown(&value("0", "USD"), scale), "0");
        assert_eq!(shown(&value("-1234000000", "USD"), scale), "\u{2212}1,234");
    }

    #[test]
    fn a_period_says_its_months() {
        let quarter = Period {
            start: Some(date(2024, 9, 29)),
            end: date(2024, 12, 28),
        };
        let text = period(&quarter, Language::En);
        assert_eq!(
            text,
            (Some("3 months".to_owned()), "28 Dec 2024".to_owned())
        );
    }
}
