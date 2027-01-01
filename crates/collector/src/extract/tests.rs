use std::fs::File;
use std::io::{Cursor, Write};

use jiff::Timestamp;
use jiff::civil::date;
use parquet::file::reader::{FileReader, SerializedFileReader};
use scriptorium_protocol::Target;
use tempfile::tempdir;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::*;
use crate::numbers::read_report;
use crate::taxonomy::tests::{names, section, title};

/// The schema of a report, and of another document.
const REPORT: &str = "http://example.invalid/taxonomy/mx-ifrs-2019-01-01/a.xsd";
const EVENT: &str = "http://example.invalid/taxonomy/eventos-relevantes-2017-08-01/b.xsd";

/// Writes an instance of the first quarter of 2026 with a schema.
fn instance_text(schema: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<xbrli:xbrl xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:link="http://www.xbrl.org/2003/linkbase"
  xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:xbrldi="http://xbrl.org/2006/xbrldi" xmlns:full="urn:full" xmlns:mx="urn:mx">
  <link:schemaRef xlink:href="{schema}"/>
  <xbrli:context id="now"><xbrli:entity><xbrli:identifier scheme="s">ALFA</xbrli:identifier></xbrli:entity>
    <xbrli:period><xbrli:instant>2026-03-31</xbrli:instant></xbrli:period></xbrli:context>
  <xbrli:context id="quarter"><xbrli:entity><xbrli:identifier scheme="s">ALFA</xbrli:identifier></xbrli:entity>
    <xbrli:period><xbrli:startDate>2026-01-01</xbrli:startDate><xbrli:endDate>2026-03-31</xbrli:endDate></xbrli:period></xbrli:context>
  <xbrli:context id="part"><xbrli:entity><xbrli:identifier scheme="s">ALFA</xbrli:identifier></xbrli:entity>
    <xbrli:period><xbrli:instant>2026-03-31</xbrli:instant></xbrli:period>
    <xbrli:scenario><xbrldi:explicitMember dimension="full:Axis">full:Member</xbrldi:explicitMember></xbrli:scenario></xbrli:context>
  <xbrli:unit id="money"><xbrli:measure>ISO4217:MXN</xbrli:measure></xbrli:unit>
  <xbrli:unit id="each"><xbrli:divide><xbrli:unitNumerator><xbrli:measure>ISO4217:MXN</xbrli:measure></xbrli:unitNumerator>
    <xbrli:unitDenominator><xbrli:measure>xbrli:shares</xbrli:measure></xbrli:unitDenominator></xbrli:divide></xbrli:unit>
  <full:DateOfEndOfReportingPeriod2013 contextRef="quarter">2026-03-31</full:DateOfEndOfReportingPeriod2013>
  <mx:NumeroDeTrimestre contextRef="quarter">1</mx:NumeroDeTrimestre>
  <full:Assets id="a1" contextRef="now" unitRef="money" decimals="-3">9000</full:Assets>
  <full:Cash id="a2" contextRef="now" unitRef="money" decimals="-3">4000</full:Cash>
  <full:Cash id="a3" contextRef="part" unitRef="money" decimals="-3">1000</full:Cash>
  <full:Revenue contextRef="quarter" unitRef="money" decimals="-3">700</full:Revenue>
  <full:EarningsPerShare id="e1" contextRef="quarter" unitRef="each" decimals="4">2.4429866666666666</full:EarningsPerShare>
  <full:Rate id="e2" contextRef="quarter" unitRef="each" decimals="INF">0.123456789</full:Rate>
  <mx:Name id="t1" contextRef="quarter">  Alfa   SAB </mx:Name>
  <mx:Note id="t2" contextRef="quarter">&lt;p&gt;Long&lt;/p&gt;</mx:Note>
</xbrli:xbrl>"#
    )
}

fn instance() -> Instance {
    Instance::from_file("a.xbrl".to_owned(), instance_text(REPORT).as_bytes()).unwrap()
}

/// A taxonomy with two forms of the balance, the income statement and a section that is not a statement.
fn taxonomy() -> Taxonomy {
    let mut taxonomy = Taxonomy::default();
    for text in [
        section(
            "http://x/role-210000",
            &[
                ("full_Start", "full_Cash", 1, ""),
                ("full_Start", "full_Assets", 2, "totalLabel"),
            ],
        ),
        title("http://x/role-210000", "[210000] Balance, by term"),
        section(
            "http://x/role-220000",
            &[("full_Start", "full_Assets", 1, "")],
        ),
        title("http://x/role-220000", "[220000] Balance, by liquidity"),
        section(
            "http://x/role-310000",
            &[
                ("full_Start", "full_Revenue", 1, ""),
                ("full_Start", "full_Group", 2, ""),
                ("full_Group", "full_EarningsPerShare", 1, ""),
            ],
        ),
        title("http://x/role-310000", "[310000] Income"),
        section("http://x/role-800000", &[("mx_Start", "mx_Name", 1, "")]),
        title("http://x/role-800000", "[800000] Notes"),
        names(&[
            ("full_Assets", "totalLabel", "es", "Total de activos"),
            ("full_Cash", "label", "es", "Efectivo"),
        ]),
    ] {
        taxonomy.add(&text, "es").unwrap();
    }
    taxonomy
}

/// Gives the statement of a section by the end of its address.
fn describe(part: &Part) -> (String, Option<Statement>) {
    let statement = match part.role.rsplit('-').next() {
        Some("210000" | "220000") => Some(Statement::Balance),
        Some("310000") => Some(Statement::Income),
        _ => None,
    };
    (part.title.clone(), statement)
}

fn zip(name: &str, content: &str) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(name, SimpleFileOptions::default())
        .unwrap();
    writer.write_all(content.as_bytes()).unwrap();
    writer.finish().unwrap().into_inner()
}

/// The variable that makes a test write the example again. Set it once after a change of the columns.
pub(super) const UPDATE: &str = "UPDATE_FIXTURES";

/// The folder with an example of the files, which other programs use in their tests.
pub(super) fn example_folder() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/example/cnbv/ALFA")
}

fn filed() -> Filed {
    Filed {
        source: "cnbv".to_owned(),
        accession: "1".to_owned(),
        form: "1".to_owned(),
        filed: date(2026, 4, 20),
        standard: "ifrs".to_owned(),
        document: "a.xbrl".to_owned(),
    }
}

#[test]
fn a_statement_keeps_the_form_that_the_company_uses() {
    let (lines, statements) = lines_of(&instance(), &taxonomy(), describe).unwrap();
    let shown: Vec<_> = lines
        .iter()
        .map(|line| {
            (
                line.position,
                line.role.rsplit('-').next().unwrap(),
                line.tag.as_str(),
                line.depth,
                line.heading,
                line.total,
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (0, "210000", "Cash", 1, false, false),
            (1, "210000", "Assets", 1, false, true),
            (2, "310000", "Revenue", 1, false, false),
            (3, "310000", "Group", 1, true, false),
            (4, "310000", "EarningsPerShare", 2, false, false),
            (5, "800000", "Name", 1, false, false),
        ],
        "the other form of the balance and the lines that repeat a title are not here"
    );
    assert_eq!(lines[0].namespace, "urn:full", "a line has the address");
    assert_eq!(lines[1].label, "Total de activos");
    assert_eq!(lines[1].statement, Some(Statement::Balance));
    assert_eq!(lines[5].statement, None);
    let revenue = Element {
        namespace: "full".to_owned(),
        tag: "Revenue".to_owned(),
    };
    assert_eq!(statements.get(&revenue), Some(&Statement::Income));
}

#[test]
fn a_fact_keeps_its_place_and_its_exact_number() {
    let instance = instance();
    let (_, statements) = lines_of(&instance, &taxonomy(), describe).unwrap();
    let facts = facts_of(&instance, &statements);
    let of = |tag: &str| -> Vec<&FactRow> { facts.iter().filter(|fact| fact.tag == tag).collect() };

    let assets = of("Assets")[0];
    assert_eq!(assets.namespace, "urn:full");
    assert_eq!(assets.value, Some("9000".parse().unwrap()));
    assert_eq!(assets.unit.as_deref(), Some("MXN"));
    assert_eq!(assets.decimals, Some(-3));
    assert_eq!(assets.statement, Some(Statement::Balance));
    assert_eq!(assets.anchor.as_deref(), Some("a1"));
    assert_eq!((&assets.text, &assets.written), (&None, &None));

    let cash = of("Cash");
    assert_eq!(cash[0].statement, Some(Statement::Balance));
    assert_eq!(cash[1].dimensions, "full:Axis=full:Member");
    assert_eq!(
        cash[1].statement, None,
        "a part of the company is not on it"
    );
    assert_eq!(of("Revenue")[0].anchor, None);

    let earnings = of("EarningsPerShare")[0];
    assert_eq!(earnings.value, Some("2.44298667".parse().unwrap()));
    assert_eq!(earnings.written.as_deref(), Some("2.4429866666666666"));
    let rate = of("Rate")[0];
    assert_eq!(
        rate.value, None,
        "the report says that every decimal is exact"
    );
    assert_eq!(rate.written.as_deref(), Some("0.123456789"));
    assert_eq!(rate.text, None);

    assert_eq!(of("Name")[0].text.as_deref(), Some("Alfa SAB"));
    assert_eq!(of("Name")[0].namespace, "urn:mx");
    let note = of("Note")[0];
    assert_eq!(
        (&note.text, &note.value),
        (&None, &None),
        "a page is only in the original"
    );
}

#[test]
fn the_files_give_back_the_numbers_and_the_lines() {
    let instance = instance();
    let (lines, statements) = lines_of(&instance, &taxonomy(), describe).unwrap();
    let facts = facts_of(&instance, &statements);
    let filed = filed();
    let facts: Vec<_> = facts.iter().map(|fact| (&filed, fact)).collect();
    let lines: Vec<_> = lines.iter().map(|line| (&filed, line)).collect();
    let folder = example_folder();
    let (facts_path, lines_path) = (folder.join(FACTS), folder.join(LINES));
    if std::env::var_os(UPDATE).is_some() {
        fs::create_dir_all(&folder).unwrap();
        fs::write(&facts_path, table::facts(&facts).unwrap()).unwrap();
        fs::write(&lines_path, table::lines(&lines).unwrap()).unwrap();
        let (text, check) = (
            instance_text(REPORT),
            Check::Done {
                passed: 3,
                failed: 0,
                changed: 0,
            },
        );
        let original = zip(&filed.document, &text);
        let list = [Filing {
            source: &filed.source,
            accession: &filed.accession,
            form: &filed.form,
            filed: filed.filed,
            period: date(2026, 3, 31),
            standard: &filed.standard,
            documents: [Document {
                name: &filed.document,
                r#type: INSTANCE,
                url: "https://example.invalid/1",
                sha256: &sha256(text.as_bytes()),
                size: text.len() as u64,
            }],
            original: Saved {
                path: "cnbv/ALFA/2026-Q1/1.zip",
                sha256: &sha256(&original),
                size: original.len() as u64,
            },
            schema: REPORT,
            lines_of: Some("mx-ifrs-2019-01-01"),
            borrowed_lines: false,
            check: Some(&check),
        }];
        fs::write(folder.join(FILINGS), json(&list).unwrap()).unwrap();
    }

    let sections = read_report(&facts_path, &lines_path).unwrap();
    let mut titles: Vec<_> = sections
        .iter()
        .map(|(section, _)| (section.title.as_str(), section.statement))
        .collect();
    titles.sort_unstable_by_key(|(title, _)| *title);
    assert_eq!(
        titles,
        [
            ("[210000] Balance, by term", Some(Statement::Balance)),
            ("[310000] Income", Some(Statement::Income)),
            ("[800000] Notes", None),
        ]
    );
    let balance = sections
        .iter()
        .find(|(section, _)| section.statement == Some(Statement::Balance))
        .map(|(_, table)| table)
        .unwrap();
    assert_eq!(balance.periods.len(), 1);
    assert_eq!(balance.periods[0].end, date(2026, 3, 31));
    let rows: Vec<_> = balance
        .rows
        .iter()
        .filter(|row| !row.part)
        .map(|row| {
            let value = row.values[0].as_ref().unwrap();
            (row.tag.as_str(), value.text.as_str(), value.numeric)
        })
        .collect();
    assert_eq!(rows, [("Cash", "4000", true), ("Assets", "9000", true)]);
}

#[test]
fn a_number_that_does_not_fit_is_refused() {
    let mut fact = facts_of(&instance(), &HashMap::new()).remove(2);
    fact.value = Some("0.123456789".parse().unwrap());
    let error = table::facts(&[(&filed(), &fact)]).unwrap_err();
    assert!(error.to_string().contains("does not fit"), "{error}");
}

/// The folders of a test, a saved file and its row of the records.
fn original(folders: &Folders, report: &str, content: &[u8]) -> Original {
    let path = format!("cnbv/ALFA/2026-Q1/{report}.zip");
    let full = full_path(folders, &path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(&full, content).unwrap();
    Original {
        report: report.to_owned(),
        target: Target {
            company: "ALFA".to_owned(),
            quarter: "2026-Q1".parse().unwrap(),
        },
        path,
        bytes: content.len() as u64,
        checksum: sha256(content),
        address: format!("https://example.invalid/{report}"),
        saved: Timestamp::UNIX_EPOCH,
        script: String::new(),
    }
}

#[test]
fn each_saved_file_is_a_report_or_has_its_reason() {
    let place = tempdir().unwrap();
    let folders = Folders::new(
        &place.path().join("data"),
        &place.path().join("config"),
        false,
    );
    let reader = Reader::Cnbv(List::tracked().unwrap());
    let report = zip("a.xbrl", &instance_text(REPORT));
    let listed = |day: &str| Some(day.to_owned());
    let mut changed = original(&folders, "2", &report);
    changed.checksum = sha256(b"another content");
    let originals = vec![
        (listed("2026-04-28T09:30"), original(&folders, "5", &report)),
        (listed("2026-04-20T10:00"), original(&folders, "1", &report)),
        (listed("2026-04-21T10:00"), changed),
        (None, original(&folders, "3", &report)),
        (
            listed("2026-04-22T10:00"),
            original(&folders, "4", &zip("b.xbrl", &instance_text(EVENT))),
        ),
        (
            listed("2026-04-23T10:00"),
            original(
                &folders,
                "6",
                &zip(
                    "c.xbrl",
                    &instance_text(REPORT).replace("NumeroDeTrimestre", "Other"),
                ),
            ),
        ),
    ];
    let checks = HashMap::from([(
        "1".to_owned(),
        Check::Done {
            passed: 3,
            failed: 0,
            changed: 1,
        },
    )]);

    let summaries = write_all(&folders, &reader, "cnbv", originals, &checks).unwrap();
    assert_eq!(summaries.len(), 1);
    let summary = &summaries[0];
    assert_eq!((summary.company.as_str(), summary.filings), ("ALFA", 2));
    assert_eq!(summary.facts, 20);
    assert_eq!(summary.lines, 0, "the files of the taxonomy are not here");
    assert_eq!(summary.left_out, 4);

    let folder = folders.extracted().join("cnbv").join("ALFA");
    let read = |name: &str| -> serde_json::Value {
        serde_json::from_slice(&fs::read(folder.join(name)).unwrap()).unwrap()
    };
    let filings = read(FILINGS);
    let first = &filings[0];
    assert_eq!(
        filings[1]["accession"], "5",
        "the order is the one of the days"
    );
    assert_eq!(first["source"], "cnbv");
    assert_eq!(first["accession"], "1");
    assert_eq!(first["form"], "1");
    assert_eq!(first["filed"], "2026-04-20");
    assert_eq!(first["period"], "2026-03-31");
    assert_eq!(first["standard"], "ifrs");
    assert_eq!(first["schema"], REPORT);
    assert_eq!(first["documents"][0]["name"], "a.xbrl");
    assert_eq!(first["documents"][0]["type"], "XBRL");
    assert_eq!(first["documents"][0]["url"], "https://example.invalid/1");
    assert_eq!(
        first["documents"][0]["sha256"],
        sha256(instance_text(REPORT).as_bytes())
    );
    assert_eq!(first["original"]["path"], "cnbv/ALFA/2026-Q1/1.zip");
    assert_eq!(first["original"]["sha256"], sha256(&report));
    assert_eq!(first["lines_of"], serde_json::Value::Null);
    assert_eq!(first["borrowed_lines"], false);
    assert_eq!(first["check"]["result"], "done");
    assert_eq!(first["check"]["changed"], 1);
    assert_eq!(filings[1]["check"], serde_json::Value::Null);

    let left_out = read(LEFT_OUT);
    let without_quarter = left_out[3]["reason"].as_str().unwrap();
    assert!(
        without_quarter.contains("it has no NumeroDeTrimestre"),
        "{without_quarter}"
    );
    let reasons: Vec<_> = left_out
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            (
                file["report"].as_str().unwrap(),
                file["reason"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        reasons[..3],
        [
            ("3", "the records do not say when it became public"),
            ("2", "the file changed after it was saved"),
            ("4", "it is another document: Evento relevante"),
        ]
    );

    let facts = SerializedFileReader::new(File::open(folder.join(FACTS)).unwrap()).unwrap();
    assert_eq!(facts.metadata().file_metadata().num_rows(), 20);
    assert!(!folder.join(format!("{FACTS}.part")).exists());
}

#[test]
fn a_name_cannot_leave_the_folder() {
    let place = tempdir().unwrap();
    let folders = Folders::new(place.path(), place.path(), false);
    assert!(folder_of(&folders, "cnbv", "ALFA").is_ok());
    for company in ["..", "a/b", "", ".hidden", "a\\b"] {
        assert!(folder_of(&folders, "cnbv", company).is_err(), "{company:?}");
    }
}
