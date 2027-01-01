# Extracted data

**Proposed.** This is the form of the files that other programs read, for example Finance Grimoire. The maintainer can still change it. Where the published files are, and which project signs them, is open. These files are not published and not signed.

`scriptorium-collector extract <source> [company]` writes the files. It reads only the saved files and their records. It sends no request. The same saved files and records give the same result.

The only source with a reader is `cnbv`.

## Where the files are

Each company has one folder: `<data>/extracted/<source>/<company>/`.

| File | Content |
| --- | --- |
| `facts.parquet` | Every fact of every report: numbers and short texts |
| `lines.parquet` | The lines of the sections of every report, in the order of the form |
| `filings.json` | One entry for each report, in the order in which the reports became public |
| `left-out.json` | Each saved file that is not in the other files, with its reason |
| `second-reading.parquet` | The numbers that the SEC read from the annual reports of the company. Only some companies have it. |

A run of the command replaces the files of a company. A file is complete before it takes its name.

## Identity of a report

The first columns of `facts.parquet` and `lines.parquet` say which report has the row.

| Column | Type | Content |
| --- | --- | --- |
| `source` | text | The source, for example `cnbv` |
| `accession` | text | The identifier of the report at the source |
| `form` | text | The kind of report, as the report says it. For CNBV it is the quarter: `1`, `2`, `3`, `4`, or `4D` for the fourth quarter with audited numbers. |
| `filed` | date | The day on which the source listed the report |

A company can send a quarter again. Each report is one more entry with its own `accession` and `filed`. Nothing replaces an earlier report, so a reader can know what was public on each day.

## Facts

`facts.parquet` has the identity columns and these ones.

| Column | Type | Content |
| --- | --- | --- |
| `standard` | text | The accounting standard, for example `ifrs` |
| `namespace` | text | The address of the taxonomy of the tag, for example `http://xbrl.ifrs.org/taxonomy/2017-03-09/ifrs-full` |
| `tag` | text | The name of the concept |
| `dimensions` | text | The part of the company, as `axis=member` pairs in order, with `\|` between them. It is empty for the whole company. |
| `unit` | text, optional | For example `MXN`, `USD`, `shares` or `MXN/shares`. A text has none. |
| `period_start` | date, optional | The first day of the period. A number of one day has none. |
| `period_end` | date | The last day of the period, or the day of the number |
| `value` | decimal(38, 8), optional | The number |
| `text` | text, optional | A text of at most 300 characters. A longer text, or a text with a page inside, is only in the original. |
| `written` | text, optional | The number as the report writes it. It is here only if `value` is not exactly this number. |
| `decimals` | integer, optional | How many decimals of the number are exact, as the report says. Negative values are places before the point. Empty means that every digit is exact. |
| `scale` | integer | Always 0: the number is whole as written, and nothing multiplies it |
| `statement` | text, optional | `income`, `balance` or `cash_flow`, if the fact is of the whole company and its tag is on that statement |
| `place_kind` | text | `inline` if the fact has its own name in the original. `statement` if only the file is known. |
| `place_accession` | text | The report that has the original |
| `place_document` | text | The name of the file inside the saved ZIP |
| `place_anchor` | text, optional | The `id` of the fact in that file |

Rules:

- The file has every fact of the report, also the zeros of the form and the parts with dimensions.
- The currency is in each number. A company of Mexico can report in USD.
- A number is never rounded in silence. If a number has more than 8 decimals, and the report says that at most 8 of them are exact, `value` has 8 decimals and `written` has the whole number. If the report says that every decimal is exact, `value` is empty and `written` has the number.
- A fact with a unit that is not a number stays as `text`.

## Lines

`lines.parquet` has the identity columns and these ones.

| Column | Type | Content |
| --- | --- | --- |
| `role` | text | The address of the section in the taxonomy |
| `title` | text | The title of the section, in the language of the source |
| `statement` | text, optional | `income`, `balance` or `cash_flow` for a main statement |
| `position` | integer | The order of the line in the report, from 0 |
| `depth` | integer | How far the line is under the title |
| `namespace` | text | The address of the taxonomy of the tag, the same value as in the facts of the report |
| `tag` | text | The name of the concept |
| `label` | text | The name of the line, in the language of the source |
| `heading` | boolean | The report has no fact for the line |
| `negated` | boolean | The form shows the number with the other sign |
| `total` | boolean | The line is a total |

Rules:

- The lines come from the files of the taxonomy, not from the report.
- The form of CNBV has two versions of each main statement, and a company uses one. The version with more numbers of the whole company stays. The other one is left out.
- The first line of a section that only repeats the title is left out.
- If the files of the taxonomy of a report are not saved, the lines come from another saved version, and `filings.json` says so. If no version is saved, the report has no lines.

## Filings

Each entry of `filings.json`:

| Field | Content |
| --- | --- |
| `source`, `accession`, `form`, `filed` | The identity of the report |
| `period` | The last day of the period, as the report says it |
| `standard` | The accounting standard |
| `documents` | The file inside the ZIP: `name`, `type` (`XBRL`), `url` (the address that gave the original), `sha256` and `size` |
| `original` | The saved file: `path` under the folder of the originals, `sha256` and `size` |
| `schema` | The address of the taxonomy that the report names |
| `lines_of` | The saved version of the taxonomy that gave the lines, or nothing |
| `borrowed_lines` | `true` if that version is not the one of the report |
| `check` | The result of the checks of the report, or nothing if it has none |

`form` and `period` come from the report, not from the list of the source. So a report that the source lists in another quarter has its real period here.

## Second reading

Some companies of Mexico also send annual reports to the SEC. The SEC reads the numbers of those reports and publishes them in one file for each company. `second-reading.parquet` has these numbers, so that another program can compare them with the numbers of `facts.parquet`.

| Column | Type | Content |
| --- | --- | --- |
| `source` | text | The source of the reading: `sec` |
| `accession` | text | The identifier of the report at the SEC |
| `form` | text | The kind of report, for example `20-F` or `20-F/A` |
| `filed` | date | The day on which the SEC received the report |
| `taxonomy` | text | The short name of the taxonomy of the tag, for example `ifrs-full` or `dei` |
| `tag` | text | The name of the concept |
| `unit` | text | The unit, as the SEC writes it, for example `MXN`, `USD` or `shares` |
| `period_start` | date, optional | The first day of the period. A number of one day has none. |
| `period_end` | date | The last day of the period, or the day of the number |
| `value` | decimal(38, 8) | The number |

Rules:

- The file has every form and every taxonomy of the file of the SEC. Nothing is chosen and nothing is compared.
- A number that several reports state has one row for each report.
- No number is rounded. A number that does not fit in `value`, or a value that is not a number, is left out. The command says how many are left out, and why. They are not in `left-out.json`, which is only for files.
- `sources/sec/readings.toml` names the companies. `scriptorium-collector readings-sec` gets their files. A company without a saved file of the SEC has no `second-reading.parquet`.

## Files that are left out

Each entry of `left-out.json` has `report`, `quarter`, `path` and `reason`. The reasons are:

- The file is another document, for example a press release.
- The file cannot be read, or it does not say its quarter or the last day of its period.
- The file changed after it was saved. Its checksum is not the one of the records.
- The records do not say when the report became public.

## Example

`crates/collector/tests/example/cnbv/ALFA` has the files of one invented report and of one invented second reading. Tests of the collector read them. Another program can copy them to test how it reads this form.

After a change of the columns, write the example again: `UPDATE_FIXTURES=1 cargo test -p scriptorium-collector the_file`. The two tests that write it have names that start this way.

## What is not here yet

- The names of the lines of the taxonomy of 2014. The reports of 2016 to 2019 borrow the lines of the version of 2019.
- The exact place of a fact without an `id`. Some older reports do not give one.
- Share prices.
- A reader for the SEC. Finance Grimoire still builds the data of the United States.
