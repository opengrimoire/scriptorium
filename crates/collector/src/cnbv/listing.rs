//! Reads the rows of a search of CNBV, and puts each one in a quarter.
//!
//! A row has the time of reception and a title that the company wrote. The title has no fixed form, so it only helps:
//! a row is never left out for its title. The file of a report says its real quarter after the download.

use jiff::civil::{Date, DateTime};
use scriptorium_protocol::Quarter;

/// A company sends the report of the fourth quarter until the end of February, and the other ones in the month after
/// the quarter. Some reports come late, so the fourth quarter counts until this day of April.
const LAST_DAY_OF_FOURTH: i8 = 10;

/// Parts of words of documents that companies send with the title of a report: certificates, letters, notes about
/// derivatives and other attachments. A row with one of them goes after the other rows of its quarter.
const OTHER_DOCUMENTS: [&str; 8] = [
    "const",
    "cosnt",
    "derivad",
    "instrumentos financieros",
    "certific",
    "carta",
    "complement",
    "anexo",
];

/// The fourth quarter after the audit, in the words of the titles. The code is `4D`, which stands alone.
const AUDITED_CODE: [Part<'static>; 2] = [Part::Digits("4"), Part::Letters("d")];
const AUDITED: &str = "dictam";
const NOT_AUDITED: &str = "no dictam";

/// The years that a title can name.
const YEARS: std::ops::RangeInclusive<i16> = 2000..=2100;

/// Words of a title that say a quarter.
const ORDINALS: [(&str, i8); 4] = [("primer", 1), ("segundo", 2), ("tercer", 3), ("cuarto", 4)];
const ROMANS: [(&str, i8); 4] = [("iv", 4), ("iii", 3), ("ii", 2), ("i", 1)];
/// Endings of a number that is a quarter, for example `3er`.
const ENDINGS: [&str; 4] = ["o", "er", "do", "to"];

/// Reads the time of a row, for example `27/10/2026 03:21:00 p. m.`. The site writes it in the time of Mexico.
pub(super) fn received(text: &str) -> Option<DateTime> {
    let mut parts = text.split_whitespace();
    let mut day = parts.next()?.split('/');
    let mut time = parts.next()?.split(':');
    let half: String = parts
        .flat_map(str::chars)
        .filter(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_lowercase();
    let number = |part: Option<&str>| part?.parse::<i16>().ok();
    let (date, month, year) = (
        number(day.next())?,
        number(day.next())?,
        number(day.next())?,
    );
    let (hour, minute) = (number(time.next())?, number(time.next())?);
    let hour = match half.as_str() {
        "" => hour,
        "am" if (1..=12).contains(&hour) => hour % 12,
        "pm" if (1..=12).contains(&hour) => hour % 12 + 12,
        _ => return None,
    };
    let narrow = |value: i16| i8::try_from(value).ok();
    DateTime::new(
        year,
        narrow(month)?,
        narrow(date)?,
        narrow(hour)?,
        narrow(minute)?,
        0,
        0,
    )
    .ok()
}

/// Writes the time of a row as the records keep it.
pub(super) fn text(received: DateTime) -> String {
    received.strftime("%Y-%m-%dT%H:%M").to_string()
}

/// Returns the likely quarter of a row: the one that its title names, in the year that the title names or, without
/// a year, the last time that this quarter ended before the reception. Without a quarter in the title, it is the
/// last quarter whose report a company can send on that day.
pub(super) fn quarter(received: Date, title: &str) -> Option<Quarter> {
    let title = plain(title);
    let parts = parts(&title);
    let Some(number) = named(&title, &parts) else {
        let (year, last) = last_due(received);
        return Quarter::new(year, last);
    };
    let (year, ended) = last_ended(received);
    // A year that the title names counts only if that quarter had ended.
    match year_of(&parts).filter(|written| (*written, number) <= (year, ended)) {
        Some(written) => Quarter::new(written, number),
        None if number > ended => Quarter::new(year - 1, number),
        None => Quarter::new(year, number),
    }
}

/// Tells whether a title looks like a document that is not the report. Such a row goes last in its quarter.
pub(super) fn is_likely_other(title: &str) -> bool {
    let title = plain(title);
    OTHER_DOCUMENTS.iter().any(|word| title.contains(word))
}

/// Returns the year and the number of the last quarter whose report a company can send on a day.
fn last_due(received: Date) -> (i16, i8) {
    if received.month() == 4 && received.day() <= LAST_DAY_OF_FOURTH {
        (received.year() - 1, 4)
    } else {
        last_ended(received)
    }
}

/// Returns the year and the number of the last quarter that ended before a day.
fn last_ended(received: Date) -> (i16, i8) {
    match received.month() {
        ..=3 => (received.year() - 1, 4),
        month => (received.year(), (month - 1) / 3),
    }
}

/// Returns the year that a title names with four digits, if it names one year only.
fn year_of(parts: &[Part<'_>]) -> Option<i16> {
    let mut years = parts.iter().filter_map(|part| match part {
        Part::Digits(digits) if digits.len() == 4 => digits
            .parse::<i16>()
            .ok()
            .filter(|year| YEARS.contains(year)),
        _ => None,
    });
    let year = years.next()?;
    years.all(|other| other == year).then_some(year)
}

/// Returns the number of the quarter that a title names. The title is in plain letters, with its parts.
fn named(title: &str, parts: &[Part<'_>]) -> Option<i8> {
    let code = parts.windows(2).any(|pair| pair == AUDITED_CODE);
    if code || (title.contains(AUDITED) && !title.contains(NOT_AUDITED)) {
        return Some(4);
    }
    number_first(parts)
        .or_else(|| number_last(parts))
        .or_else(|| roman(parts))
        .or_else(|| {
            ORDINALS
                .iter()
                .find(|(word, _)| title.contains(word))
                .map(|(_, number)| *number)
        })
}

/// A run of letters, a run of digits or another character of a title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part<'a> {
    Letters(&'a str),
    Digits(&'a str),
    Space,
    Dot,
    Other,
}

fn parts(title: &str) -> Vec<Part<'_>> {
    let mut parts = Vec::new();
    let mut rest = title;
    while let Some(first) = rest.chars().next() {
        let kind = |letter: char| {
            if letter.is_ascii_lowercase() {
                1
            } else if letter.is_ascii_digit() {
                2
            } else {
                0
            }
        };
        let length = match kind(first) {
            0 => first.len_utf8(),
            same => rest
                .find(|letter: char| kind(letter) != same)
                .unwrap_or(rest.len()),
        };
        let (part, after) = rest.split_at(length);
        parts.push(match kind(first) {
            1 => Part::Letters(part),
            2 => Part::Digits(part),
            _ if first.is_whitespace() => Part::Space,
            _ if first == '.' => Part::Dot,
            _ => Part::Other,
        });
        rest = after;
    }
    parts
}

/// Tells whether a word means "quarter": `t`, `q`, or a word that starts as `trimestre` does.
fn is_quarter_word(word: &str, shortest: &str) -> bool {
    word == "t" || word == "q" || word.starts_with(shortest)
}

/// Reads one digit from 1 to 4 that stands alone.
fn one_to_four(digits: &str) -> Option<i8> {
    digits
        .parse::<i8>()
        .ok()
        .filter(|number| digits.len() == 1 && (1..=4).contains(number))
}

fn after_spaces<'a>(parts: &[Part<'a>], mut place: usize) -> Option<(usize, Part<'a>)> {
    while parts.get(place) == Some(&Part::Space) {
        place += 1;
    }
    parts.get(place).map(|part| (place, *part))
}

/// Finds a number before its word, for example `1T`, `2 trim` or `3er`.
fn number_first(parts: &[Part<'_>]) -> Option<i8> {
    parts.iter().enumerate().find_map(|(place, part)| {
        let Part::Digits(digits) = part else {
            return None;
        };
        if place > 0 && matches!(parts[place - 1], Part::Letters(_)) {
            return None;
        }
        let number = one_to_four(digits)?;
        match after_spaces(parts, place + 1)? {
            (_, Part::Letters(word)) if is_quarter_word(word, "tri") || ENDINGS.contains(&word) => {
                Some(number)
            }
            _ => None,
        }
    })
}

/// Finds a number after its word, for example `T1`, `Trimestre 3` or `trim. 2`.
fn number_last(parts: &[Part<'_>]) -> Option<i8> {
    parts.iter().enumerate().find_map(|(place, part)| {
        let Part::Letters(word) = part else {
            return None;
        };
        if !is_quarter_word(word, "trim") {
            return None;
        }
        let (place, next) = after_spaces(parts, place + 1)?;
        let number = if next == Part::Dot {
            after_spaces(parts, place + 1)?.1
        } else {
            next
        };
        // In `T42024` the number has more than one digit, so it names no quarter.
        match number {
            Part::Digits(digits) => one_to_four(digits),
            _ => None,
        }
    })
}

/// Finds a Roman number before its word, for example `IV Trimestre` or `IIT`.
fn roman(parts: &[Part<'_>]) -> Option<i8> {
    parts.iter().enumerate().find_map(|(place, part)| {
        let Part::Letters(word) = part else {
            return None;
        };
        ROMANS.iter().find_map(|(roman, number)| {
            let rest = word.strip_prefix(roman)?;
            let names_quarter = if rest.is_empty() {
                matches!(
                    after_spaces(parts, place + 1),
                    Some((_, Part::Letters(next))) if is_quarter_word(next, "tri")
                )
            } else {
                is_quarter_word(rest, "tri")
            };
            names_quarter.then_some(*number)
        })
    })
}

/// Writes a title in small letters without accents.
fn plain(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .map(|letter| match letter {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn named(title: &str) -> Option<i8> {
        let title = plain(title);
        super::named(&title, &parts(&title))
    }

    fn likely(received: &str, title: &str) -> String {
        quarter(day(received), title).unwrap().to_string()
    }

    #[test]
    fn the_time_of_a_row_is_read_with_its_half_of_the_day() {
        let read = |text: &str| received(text).map(super::text);
        assert_eq!(
            read("27/10/2026 03:21:00 p. m.").as_deref(),
            Some("2026-10-27T15:21")
        );
        assert_eq!(
            read("12/02/2025 10:15:00 p.\u{a0}m.").as_deref(),
            Some("2025-02-12T22:15")
        );
        assert_eq!(
            read("01/05/2024 12:05:00 a. m.").as_deref(),
            Some("2024-05-01T00:05")
        );
        assert_eq!(
            read("01/05/2024 12:05:00 p. m.").as_deref(),
            Some("2024-05-01T12:05")
        );
        assert_eq!(
            read("01/05/2024 17:05:00").as_deref(),
            Some("2024-05-01T17:05")
        );
        assert_eq!(read("31/02/2024 10:05:00 a. m."), None);
        assert_eq!(read("01/05/2024 13:05:00 p. m."), None);
        assert_eq!(read("Fecha"), None);
    }

    #[test]
    fn a_title_names_its_quarter_in_many_forms() {
        // Titles that companies wrote at the source.
        for (received, title, quarter) in [
            (
                "2025-02-12",
                "INFORMACIÓN FINANCIERA TRIMESTRAL 4TD''24",
                "2024-Q4",
            ),
            (
                "2025-04-24",
                "INFORMACIÓN FINANCIERA TRIMESTRAL 1T''25",
                "2025-Q1",
            ),
            ("2024-07-19", "Reporte 2T24", "2024-Q2"),
            ("2023-10-26", "Tercer trimestre 2023", "2023-Q3"),
            ("2022-04-28", "Información del 1er. trimestre", "2022-Q1"),
            ("2021-07-27", "Trimestre 2 2021", "2021-Q2"),
            ("2020-10-22", "III TRIMESTRE 2020", "2020-Q3"),
            ("2019-02-20", "Reporte trimestral", "2018-Q4"),
            ("2019-07-22", "Reporte trimestral", "2019-Q2"),
        ] {
            assert_eq!(likely(received, title), quarter, "{title}");
        }
    }

    #[test]
    fn a_report_that_comes_late_stays_in_the_quarter_of_its_title() {
        // The audited fourth quarter comes with the annual report, after the first days of April.
        assert_eq!(likely("2024-04-29", "4D 2023"), "2023-Q4");
        assert_eq!(
            likely("2024-05-02", "Cuarto trimestre dictaminado"),
            "2023-Q4"
        );
        assert_eq!(
            likely("2024-05-02", "Información no dictaminada"),
            "2024-Q1"
        );
        // A correction of the second quarter that comes in November.
        assert_eq!(likely("2024-11-05", "Reenvío 2T 2024"), "2024-Q2");
        // A title cannot name a quarter that did not end yet.
        assert_eq!(likely("2024-05-02", "3T"), "2023-Q3");
        assert_eq!(likely("2024-04-10", "Reporte"), "2023-Q4");
        assert_eq!(likely("2024-04-11", "Reporte"), "2024-Q1");
        // A title that names its quarter needs no such days.
        assert_eq!(likely("2024-04-05", "1T24"), "2024-Q1");
        assert_eq!(likely("2024-04-05", "4T"), "2023-Q4");
        assert_eq!(likely("2024-02-20", "Trimestre 1"), "2023-Q1");
        // The year of a title decides, if that quarter had ended.
        assert_eq!(likely("2024-11-20", "1T 2023"), "2023-Q1");
        assert_eq!(likely("2024-05-02", "4D 2023"), "2023-Q4");
        assert_eq!(likely("2024-05-02", "2T 2024"), "2023-Q2");
        assert_eq!(likely("2024-08-02", "2T 2024 y 2023"), "2024-Q2");
    }

    #[test]
    fn a_number_that_is_not_a_quarter_names_none() {
        assert_eq!(named("Reporte 2024"), None);
        assert_eq!(named("T42024"), None);
        assert_eq!(named("Anexo 3 de 4"), None);
        assert_eq!(named("Serie A1"), None);
        assert_eq!(named("1T25"), Some(1));
        assert_eq!(named("4to trimestre"), Some(4));
        assert_eq!(named("trim. 2"), Some(2));
        assert_eq!(named("IIT 2020"), Some(2));
        // The code of the audited report stands alone.
        assert_eq!(named("4D 2024"), Some(4));
        assert_eq!(named("2T24Derivados"), Some(2));
        assert_eq!(named("Reporte 24Dic"), None);
    }

    #[test]
    fn a_title_of_another_document_is_known() {
        assert!(is_likely_other("Constancia trimestral 2T24"));
        assert!(is_likely_other("INSTRUMENTOS FINANCIEROS DERIVADOS"));
        assert!(is_likely_other("Información complementaria"));
        assert!(!is_likely_other("Reporte 2T24"));
    }
}
