//! Reads the Parquet files of Finance Grimoire, by the name of each column.

use std::fs::File;
use std::path::Path;

use jiff::Span;
use jiff::civil::Date;
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::{Field, Row};

use crate::{Error, Result};

/// A row whose fields are read by name.
pub struct NamedRow<'a> {
    columns: &'a [(&'static str, usize)],
    row: &'a Row,
    path: &'a Path,
}

/// Reads all rows of a file, in its order. It never skips a row.
///
/// # Errors
///
/// Fails if the file is not valid, or does not have a column.
pub fn read<T>(
    path: &Path,
    names: &[&'static str],
    convert: impl Fn(&NamedRow<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    let what = || path.display().to_string();
    let file = File::open(path).map_err(Error::at(path))?;
    let reader = SerializedFileReader::new(file).map_err(Error::form(what()))?;
    let schema = reader.metadata().file_metadata().schema_descr();
    let columns = names
        .iter()
        .map(|name| {
            schema
                .columns()
                .iter()
                .position(|column| column.name() == *name)
                .map(|position| (*name, position))
                .ok_or_else(|| Error::form(what())(format!("the column {name} is missing")))
        })
        .collect::<Result<Vec<_>>>()?;
    reader
        .get_row_iter(None)
        .map_err(Error::form(what()))?
        .map(|row| {
            convert(&NamedRow {
                columns: &columns,
                row: &row.map_err(Error::form(what()))?,
                path,
            })
        })
        .collect()
}

impl NamedRow<'_> {
    /// Reads a field that can be empty, and refuses a value that `convert` does not accept.
    fn optional<T>(
        &self,
        name: &'static str,
        convert: impl Fn(&Field) -> Option<T>,
    ) -> Result<Option<T>> {
        let field = self
            .columns
            .iter()
            .find(|(column, _)| *column == name)
            .and_then(|(_, position)| self.row.get_column_iter().nth(*position))
            .map(|(_, field)| field);
        match field {
            Some(Field::Null) => Ok(None),
            Some(field) => convert(field)
                .map(Some)
                .ok_or_else(|| self.wrong(name, &field.to_string())),
            None => Err(self.wrong(name, "no column")),
        }
    }

    fn wrong(&self, name: &str, value: &str) -> Error {
        Error::form(self.path.display().to_string())(format!("{name} has the value {value}"))
    }

    fn required<T>(&self, name: &'static str, convert: impl Fn(&Field) -> Option<T>) -> Result<T> {
        self.optional(name, convert)?
            .ok_or_else(|| self.wrong(name, "null"))
    }

    /// Reads a text.
    pub fn text(&self, name: &'static str) -> Result<String> {
        self.required(name, as_text)
    }

    /// Reads a text that can be empty.
    pub fn optional_text(&self, name: &'static str) -> Result<Option<String>> {
        self.optional(name, as_text)
    }

    /// Reads a whole number.
    pub fn int(&self, name: &'static str) -> Result<i32> {
        self.required(name, as_int)
    }

    /// Reads a whole number that can be empty.
    pub fn optional_int(&self, name: &'static str) -> Result<Option<i32>> {
        self.optional(name, as_int)
    }

    /// Reads a date.
    pub fn date(&self, name: &'static str) -> Result<Date> {
        self.required(name, as_date)
    }

    /// Reads a date that can be empty.
    pub fn optional_date(&self, name: &'static str) -> Result<Option<Date>> {
        self.optional(name, as_date)
    }

    /// Reads an exact number that can be empty.
    pub fn optional_decimal(&self, name: &'static str) -> Result<Option<Exact>> {
        self.optional(name, as_exact)
    }

    /// Reads a yes or no.
    pub fn flag(&self, name: &'static str) -> Result<bool> {
        self.required(name, |field| match field {
            Field::Bool(value) => Some(*value),
            _ => None,
        })
    }
}

fn as_text(field: &Field) -> Option<String> {
    match field {
        Field::Str(text) => Some(text.clone()),
        _ => None,
    }
}

fn as_int(field: &Field) -> Option<i32> {
    match field {
        Field::Int(value) => Some(*value),
        _ => None,
    }
}

fn as_date(field: &Field) -> Option<Date> {
    match field {
        Field::Date(days) => Date::constant(1970, 1, 1)
            .checked_add(Span::new().try_days(*days).ok()?)
            .ok(),
        _ => None,
    }
}

fn as_exact(field: &Field) -> Option<Exact> {
    let Field::Decimal(decimal) = field else {
        return None;
    };
    let bytes = decimal.data();
    let negative = bytes.first().is_some_and(|byte| byte & 0x80 != 0);
    let mut wide = if negative { [0xff; 16] } else { [0; 16] };
    let start = wide.len().checked_sub(bytes.len())?;
    wide[start..].copy_from_slice(bytes);
    Some(Exact::new(
        i128::from_be_bytes(wide),
        u32::try_from(decimal.scale()).ok()?,
    ))
}

/// An exact decimal number: its digits, and how many of them are after the point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exact {
    digits: i128,
    scale: u32,
}

impl Exact {
    /// Makes a number without zeros at its end.
    #[must_use]
    pub fn new(mut digits: i128, mut scale: u32) -> Self {
        while scale > 0 && digits % 10 == 0 {
            digits /= 10;
            scale -= 1;
        }
        Self { digits, scale }
    }

    /// Returns the number with the other sign.
    #[must_use]
    pub fn negated(self) -> Self {
        Self {
            digits: -self.digits,
            ..self
        }
    }
}

impl std::str::FromStr for Exact {
    type Err = Error;

    /// Reads a number such as `-12.50`. It has no exponent.
    fn from_str(text: &str) -> Result<Self> {
        let wrong = || Error::form("a number")(format!("{text:?} is not one"));
        let (sign, number) = match text.strip_prefix('-') {
            Some(rest) => ("-", rest),
            None => ("", text.strip_prefix('+').unwrap_or(text)),
        };
        let (whole, part) = number.split_once('.').unwrap_or((number, ""));
        let digits = format!("{whole}{part}");
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(wrong());
        }
        Ok(Self::new(
            format!("{sign}{digits}").parse().map_err(|_| wrong())?,
            u32::try_from(part.len()).map_err(|_| wrong())?,
        ))
    }
}

impl std::fmt::Display for Exact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let scale = self.scale as usize;
        let digits = format!("{:0>width$}", self.digits.unsigned_abs(), width = scale + 1);
        let (whole, part) = digits.split_at(digits.len() - scale);
        let sign = if self.digits < 0 { "-" } else { "" };
        write!(f, "{sign}{whole}")?;
        if part.is_empty() {
            Ok(())
        } else {
            write!(f, ".{part}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_keeps_all_its_digits() {
        for (digits, scale, text) in [
            (35_553_300_000_000_000_000, 8, "355533000000"),
            (-714_000_000, 8, "-7.14"),
            (5, 2, "0.05"),
            (-5, 1, "-0.5"),
            (0, 8, "0"),
        ] {
            assert_eq!(Exact::new(digits, scale).to_string(), text);
        }
        for (text, same) in [
            ("-7.140", "-7.14"),
            ("+3", "3"),
            (".5", "0.5"),
            ("0.00", "0"),
        ] {
            assert_eq!(text.parse::<Exact>().unwrap().to_string(), same);
        }
        for text in ["", "-", ".", "1e3", "--1", "1.2.3", "9".repeat(60).as_str()] {
            assert!(text.parse::<Exact>().is_err(), "{text}");
        }
        assert_eq!(Exact::new(714, 2).negated().to_string(), "-7.14");
        assert_eq!(Exact::new(0, 0).negated().to_string(), "0");
    }
}
