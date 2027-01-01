//! Writes the rows of the numbers and of the lines as Parquet files, in the form that Finance Grimoire reads.

use std::sync::Arc;

use jiff::Unit;
use jiff::civil::Date;
use parquet::basic::{Compression, ZstdLevel};
use parquet::data_type::{
    BoolType, ByteArray, ByteArrayType, DataType, FixedLenByteArray, FixedLenByteArrayType,
    Int32Type,
};
use parquet::file::properties::WriterProperties;
use parquet::file::writer::{SerializedFileWriter, SerializedRowGroupWriter};
use parquet::schema::parser::parse_message_type;
use scriptorium_protocol::Statement;

use super::{FactRow, Filed, funds, second};
use crate::numbers::Line;
use crate::rows::Exact;
use crate::{Error, Result};

/// Decimals of a value in the file.
pub(super) const VALUE_DECIMALS: u32 = 8;
/// Digits of a value in the file, with its decimals.
const VALUE_DIGITS: u32 = 38;
/// Bytes of a value in the file.
const VALUE_BYTES: usize = 16;

/// The columns of a number. The first four say which filing has it.
const FACTS: &str = "message facts {
    REQUIRED BYTE_ARRAY source (UTF8);
    REQUIRED BYTE_ARRAY accession (UTF8);
    REQUIRED BYTE_ARRAY form (UTF8);
    REQUIRED INT32 filed (DATE);
    REQUIRED BYTE_ARRAY standard (UTF8);
    REQUIRED BYTE_ARRAY namespace (UTF8);
    REQUIRED BYTE_ARRAY tag (UTF8);
    REQUIRED BYTE_ARRAY dimensions (UTF8);
    OPTIONAL BYTE_ARRAY unit (UTF8);
    OPTIONAL INT32 period_start (DATE);
    REQUIRED INT32 period_end (DATE);
    OPTIONAL FIXED_LEN_BYTE_ARRAY(16) value (DECIMAL(38,8));
    OPTIONAL BYTE_ARRAY text (UTF8);
    OPTIONAL BYTE_ARRAY written (UTF8);
    OPTIONAL INT32 decimals;
    REQUIRED INT32 scale;
    OPTIONAL BYTE_ARRAY statement (UTF8);
    REQUIRED BYTE_ARRAY place_kind (UTF8);
    REQUIRED BYTE_ARRAY place_accession (UTF8);
    REQUIRED BYTE_ARRAY place_document (UTF8);
    OPTIONAL BYTE_ARRAY place_anchor (UTF8);
}";

/// The columns of a line of a section. The first four say which filing has it.
const LINES: &str = "message lines {
    REQUIRED BYTE_ARRAY source (UTF8);
    REQUIRED BYTE_ARRAY accession (UTF8);
    REQUIRED BYTE_ARRAY form (UTF8);
    REQUIRED INT32 filed (DATE);
    REQUIRED BYTE_ARRAY role (UTF8);
    REQUIRED BYTE_ARRAY title (UTF8);
    OPTIONAL BYTE_ARRAY statement (UTF8);
    REQUIRED INT32 position;
    REQUIRED INT32 depth;
    REQUIRED BYTE_ARRAY namespace (UTF8);
    REQUIRED BYTE_ARRAY tag (UTF8);
    REQUIRED BYTE_ARRAY label (UTF8);
    REQUIRED BOOLEAN heading;
    REQUIRED BOOLEAN negated;
    REQUIRED BOOLEAN total;
}";

/// The columns of a number that the SEC read from a report.
const SECOND_READING: &str = "message second_reading {
    REQUIRED BYTE_ARRAY source (UTF8);
    REQUIRED BYTE_ARRAY accession (UTF8);
    REQUIRED BYTE_ARRAY form (UTF8);
    REQUIRED INT32 filed (DATE);
    REQUIRED BYTE_ARRAY taxonomy (UTF8);
    REQUIRED BYTE_ARRAY tag (UTF8);
    REQUIRED BYTE_ARRAY unit (UTF8);
    OPTIONAL INT32 period_start (DATE);
    REQUIRED INT32 period_end (DATE);
    REQUIRED FIXED_LEN_BYTE_ARRAY(16) value (DECIMAL(38,8));
}";

/// The columns of what one fund held of a share on one day. The numbers are texts, as the fund wrote them.
const FUND_HOLDINGS: &str = "message fund_holdings {
    REQUIRED BYTE_ARRAY source (UTF8);
    REQUIRED BYTE_ARRAY data_set (UTF8);
    REQUIRED BYTE_ARRAY accession (UTF8);
    OPTIONAL BYTE_ARRAY form (UTF8);
    REQUIRED INT32 filed (DATE);
    REQUIRED INT32 reported (DATE);
    REQUIRED BYTE_ARRAY holding (UTF8);
    REQUIRED BYTE_ARRAY isin (UTF8);
    OPTIONAL BYTE_ARRAY issuer (UTF8);
    OPTIONAL BYTE_ARRAY title (UTF8);
    REQUIRED BYTE_ARRAY kind (UTF8);
    OPTIONAL BYTE_ARRAY balance (UTF8);
    OPTIONAL BYTE_ARRAY unit (UTF8);
    OPTIONAL BYTE_ARRAY currency (UTF8);
    OPTIONAL BYTE_ARRAY value (UTF8);
    OPTIONAL BYTE_ARRAY exchange_rate (UTF8);
    OPTIONAL BYTE_ARRAY fund (UTF8);
    OPTIONAL BYTE_ARRAY series (UTF8);
    OPTIONAL BYTE_ARRAY registrant (UTF8);
    OPTIONAL BYTE_ARRAY registrant_cik (UTF8);
}";

/// The file marks the number itself, and its own name there finds it.
const MARKED: &str = "inline";
/// Only the file is known.
const IN_THE_FILE: &str = "statement";

/// Returns the file of the numbers of some filings.
///
/// # Errors
///
/// Fails if a number does not fit in the file without rounding.
pub(super) fn facts(rows: &[(&Filed, &FactRow)]) -> Result<Vec<u8>> {
    let mut table = Table::new(FACTS)?;
    table.filing(rows.iter().map(|(filed, _)| *filed))?;
    let facts = || rows.iter().map(|(_, fact)| *fact);
    let of_filing = |name: fn(&Filed) -> &str| rows.iter().map(move |(filed, _)| some(name(filed)));
    table.texts(of_filing(|filed| &filed.standard));
    table.texts(facts().map(|fact| some(&fact.namespace)));
    table.texts(facts().map(|fact| some(&fact.tag)));
    table.texts(facts().map(|fact| some(&fact.dimensions)));
    table.texts(facts().map(|fact| fact.unit.as_deref()));
    table.days(facts().map(|fact| fact.period.start))?;
    table.days(facts().map(|fact| Some(fact.period.end)))?;
    table.values(facts().map(|fact| fact.value))?;
    table.texts(facts().map(|fact| fact.text.as_deref()));
    table.texts(facts().map(|fact| fact.written.as_deref()));
    table.numbers(facts().map(|fact| fact.decimals));
    // A plain instance has the whole number, so nothing multiplies it.
    table.numbers(facts().map(|_| Some(0)));
    table.texts(facts().map(|fact| fact.statement.map(name)));
    table.texts(facts().map(|fact| Some(fact.anchor.as_ref().map_or(IN_THE_FILE, |_| MARKED))));
    table.texts(of_filing(|filed| &filed.accession));
    table.texts(of_filing(|filed| &filed.document));
    table.texts(facts().map(|fact| fact.anchor.as_deref()));
    table.end()
}

/// Returns the file of the lines of some filings.
///
/// # Errors
///
/// Fails if the file cannot be made.
pub(super) fn lines(rows: &[(&Filed, &Line)]) -> Result<Vec<u8>> {
    let mut table = Table::new(LINES)?;
    table.filing(rows.iter().map(|(filed, _)| *filed))?;
    let lines = || rows.iter().map(|(_, line)| *line);
    table.texts(lines().map(|line| some(&line.role)));
    table.texts(lines().map(|line| some(&line.title)));
    table.texts(lines().map(|line| line.statement.map(name)));
    table.numbers(lines().map(|line| Some(line.position)));
    table.numbers(lines().map(|line| Some(line.depth)));
    table.texts(lines().map(|line| some(&line.namespace)));
    table.texts(lines().map(|line| some(&line.tag)));
    table.texts(lines().map(|line| some(&line.label)));
    table.flags(lines().map(|line| line.heading));
    table.flags(lines().map(|line| line.negated));
    table.flags(lines().map(|line| line.total));
    table.end()
}

/// Returns the file of the numbers that the SEC read.
///
/// # Errors
///
/// Fails if a number does not fit in the file without rounding.
pub(super) fn second_reading(rows: &[second::Row<'_>]) -> Result<Vec<u8>> {
    let mut table = Table::new(SECOND_READING)?;
    table.texts(rows.iter().map(|_| some(crate::sec::SOURCE)));
    table.texts(rows.iter().map(|row| some(row.accession)));
    table.texts(rows.iter().map(|row| some(row.form)));
    table.days(rows.iter().map(|row| Some(row.filed)))?;
    table.texts(rows.iter().map(|row| some(row.taxonomy)));
    table.texts(rows.iter().map(|row| some(row.tag)));
    table.texts(rows.iter().map(|row| some(row.unit)));
    table.days(rows.iter().map(|row| row.start))?;
    table.days(rows.iter().map(|row| Some(row.end)))?;
    table.values(rows.iter().map(|row| Some(row.value)))?;
    table.end()
}

/// Returns the file of what funds held of the shares of a company.
///
/// # Errors
///
/// Fails if a day does not fit in the file.
pub(super) fn fund_holdings(rows: &[funds::Row<'_>]) -> Result<Vec<u8>> {
    // An empty text of the data set says that the fund gave nothing.
    let given = |text: for<'a, 'b> fn(&'a funds::Row<'b>) -> &'a str| {
        rows.iter()
            .map(move |row| Some(text(row)).filter(|text| !text.is_empty()))
    };
    let mut table = Table::new(FUND_HOLDINGS)?;
    table.texts(rows.iter().map(|_| some(crate::sec::SOURCE)));
    table.texts(rows.iter().map(|row| some(&row.data_set)));
    table.texts(rows.iter().map(|row| some(row.accession)));
    table.texts(given(|row| row.form));
    table.days(rows.iter().map(|row| Some(row.filed)))?;
    table.days(rows.iter().map(|row| Some(row.reported)))?;
    table.texts(rows.iter().map(|row| some(row.holding)));
    table.texts(rows.iter().map(|row| some(row.isin)));
    table.texts(given(|row| row.issuer));
    table.texts(given(|row| row.title));
    table.texts(rows.iter().map(|row| some(row.kind)));
    table.texts(given(|row| row.balance));
    table.texts(given(|row| row.unit));
    table.texts(given(|row| row.currency));
    table.texts(given(|row| row.value));
    table.texts(given(|row| row.exchange_rate));
    table.texts(given(|row| row.fund));
    table.texts(given(|row| row.series));
    table.texts(given(|row| row.registrant));
    table.texts(given(|row| row.registrant_cik));
    table.end()
}

/// Returns the name of a statement in the files.
pub(super) fn name(statement: Statement) -> &'static str {
    match statement {
        Statement::Income => "income",
        Statement::Balance => "balance",
        Statement::CashFlow => "cash_flow",
    }
}

#[allow(clippy::unnecessary_wraps)]
fn some(text: &str) -> Option<&str> {
    Some(text)
}

/// One Parquet file with one group of rows. Each call writes the next column of the schema.
struct Table {
    writer: SerializedFileWriter<Vec<u8>>,
    /// The columns, in the order of the schema.
    columns: Vec<Column>,
}

/// The values of one column, and which rows have one.
enum Column {
    Texts(Vec<Option<ByteArray>>),
    Numbers(Vec<Option<i32>>),
    Values(Vec<Option<FixedLenByteArray>>),
    Flags(Vec<Option<bool>>),
}

impl Table {
    fn new(schema: &str) -> Result<Self> {
        let schema = parse_message_type(schema).map_err(wrong)?;
        let properties = WriterProperties::builder()
            .set_compression(Compression::ZSTD(ZstdLevel::default()))
            .build();
        let writer = SerializedFileWriter::new(Vec::new(), Arc::new(schema), Arc::new(properties))
            .map_err(wrong)?;
        Ok(Self {
            writer,
            columns: Vec::new(),
        })
    }

    /// Adds the columns that say which filing has a row.
    fn filing<'a>(&mut self, filed: impl Iterator<Item = &'a Filed> + Clone) -> Result<()> {
        self.texts(filed.clone().map(|filed| some(&filed.source)));
        self.texts(filed.clone().map(|filed| some(&filed.accession)));
        self.texts(filed.clone().map(|filed| some(&filed.form)));
        self.days(filed.map(|filed| Some(filed.filed)))
    }

    fn texts<'a>(&mut self, values: impl Iterator<Item = Option<&'a str>>) {
        self.columns.push(Column::Texts(
            values.map(|text| text.map(ByteArray::from)).collect(),
        ));
    }

    fn numbers(&mut self, values: impl Iterator<Item = Option<i32>>) {
        self.columns.push(Column::Numbers(values.collect()));
    }

    fn flags(&mut self, values: impl Iterator<Item = bool>) {
        self.columns.push(Column::Flags(values.map(Some).collect()));
    }

    fn days(&mut self, values: impl Iterator<Item = Option<Date>>) -> Result<()> {
        let days = values
            .map(|day| day.map(days_of).transpose())
            .collect::<Result<_>>()?;
        self.columns.push(Column::Numbers(days));
        Ok(())
    }

    fn values(&mut self, values: impl Iterator<Item = Option<Exact>>) -> Result<()> {
        let values = values
            .map(|value| value.map(bytes_of).transpose())
            .collect::<Result<_>>()?;
        self.columns.push(Column::Values(values));
        Ok(())
    }

    /// Writes the columns and returns the bytes of the file.
    fn end(mut self) -> Result<Vec<u8>> {
        let mut group = self.writer.next_row_group().map_err(wrong)?;
        for column in self.columns {
            match column {
                Column::Texts(values) => write::<ByteArrayType>(&mut group, values),
                Column::Numbers(values) => write::<Int32Type>(&mut group, values),
                Column::Values(values) => write::<FixedLenByteArrayType>(&mut group, values),
                Column::Flags(values) => write::<BoolType>(&mut group, values),
            }?;
        }
        if group.next_column().map_err(wrong)?.is_some() {
            return Err(wrong("a column of the schema has no values"));
        }
        group.close().map_err(wrong)?;
        self.writer.into_inner().map_err(wrong)
    }
}

/// Writes the next column of the schema. A column that must have a value in every row refuses an empty one.
fn write<T: DataType>(
    group: &mut SerializedRowGroupWriter<'_, Vec<u8>>,
    values: Vec<Option<T::T>>,
) -> Result<()> {
    let mut column = group
        .next_column()
        .map_err(wrong)?
        .ok_or_else(|| wrong("the schema has fewer columns"))?;
    let has: Vec<i16> = values
        .iter()
        .map(|value| i16::from(value.is_some()))
        .collect();
    let present: Vec<T::T> = values.into_iter().flatten().collect();
    let typed = column.typed::<T>();
    let name = typed.get_descriptor().name().to_owned();
    let can_be_empty = typed.get_descriptor().max_def_level() > 0;
    if !can_be_empty && present.len() != has.len() {
        return Err(wrong(format!(
            "the column {name} has a row without a value"
        )));
    }
    typed
        .write_batch(&present, can_be_empty.then_some(has.as_slice()), None)
        .map_err(wrong)?;
    column.close().map_err(wrong)
}

/// Returns the days of a date since the start of 1970, as the file counts them.
fn days_of(day: Date) -> Result<i32> {
    let span = Date::constant(1970, 1, 1)
        .until((Unit::Day, day))
        .map_err(wrong)?;
    Ok(span.get_days())
}

/// Tells whether the file can have a number without rounding.
pub(super) fn fits(value: Exact) -> bool {
    digits_of(value).is_some()
}

/// Returns the digits of a number with the decimals of the file.
fn digits_of(value: Exact) -> Option<i128> {
    let limit = 10_i128.pow(VALUE_DIGITS);
    value
        .digits_with(VALUE_DECIMALS)
        .filter(|digits| -limit < *digits && *digits < limit)
}

/// Returns a number as the file has it, or fails if it does not fit without rounding.
fn bytes_of(value: Exact) -> Result<FixedLenByteArray> {
    let digits = digits_of(value).ok_or_else(|| {
        wrong(format!(
            "the number {value} does not fit with {VALUE_DECIMALS} decimals"
        ))
    })?;
    let bytes: [u8; VALUE_BYTES] = digits.to_be_bytes();
    Ok(FixedLenByteArray::from(bytes.to_vec()))
}

fn wrong<E: std::fmt::Display>(detail: E) -> Error {
    Error::form("the files of the numbers")(detail)
}
