//! Whole runs against a site on this computer that behaves as EDGAR does.

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use jiff::Timestamp;
use scriptorium_protocol::{Order, Run, RunState, Target, Wait};

use super::*;
use crate::config::Settings;
use crate::engine::{Engine, Memory, World};
use crate::fake::{Heard, Site, answer};
use crate::folders::Folders;
use crate::plan::{find_source, full_path, prepare};
use crate::records::{File, Records};
use crate::recovery::recover;

/// Threads of the test of the power cuts.
const THREADS: usize = 8;
const PROGRAM: &str = "Finance Grimoire contact@opengrimoire.org";
const NEW: &str = "0000000007-11-000002";
const OLD: &str = "0000000007-97-000001";
const FOLDER: &str = "/Archives/edgar/data/7/000000000711000002/";
const OLD_FILE: &str = "/Archives/edgar/data/7/0000000007-97-000001.txt";
const ADDED: &str =
    "<script type=\"text/javascript\"  src=\"/abc/def?x=1\"></script></body></html>";

/// What goes wrong at the site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    Refusal,
    OtherCompany,
    OtherFolder,
    NoDocument,
    Empty,
}

const INDEX: &str = r#"<table class="tableFile" summary="Document Format Files">
 <tr><th scope="col">Seq</th><th scope="col">Description</th></tr>
 <tr><td scope="row">1</td><td scope="row">FORM 10-Q</td>
  <td scope="row"><a href="/ix?doc=/Archives/edgar/data/7/000000000711000002/q2.htm">q2.htm</a> &nbsp;<span>iXBRL</span></td>
  <td scope="row">10-Q</td><td scope="row">760057</td></tr>
 <tr><td scope="row">2</td><td scope="row">CERTIFICATION</td>
  <td scope="row"><a href="/Archives/edgar/data/7/000000000711000002/ex31.htm">ex31.htm</a></td>
  <td scope="row">EX-31.1</td><td scope="row">9818</td></tr>
 <tr><td scope="row">3</td><td scope="row">ANNUAL REPORT</td>
  <td scope="row"><a href="/Archives/edgar/data/7/000000000711000002/ex13.htm">ex13.htm</a></td>
  <td scope="row">EX-13.1</td><td scope="row">9818</td></tr>
 <tr><td scope="row">4</td><td scope="row">PICTURE</td>
  <td scope="row"><a href="/Archives/edgar/data/7/000000000711000002/g1.jpg">g1.jpg</a></td>
  <td scope="row">GRAPHIC</td><td scope="row">9818</td></tr>
</table>
<table class="tableFile" summary="Data Files">
 <tr><td scope="row">5</td><td scope="row">XBRL INSTANCE DOCUMENT</td>
  <td scope="row"><a href="/Archives/edgar/data/7/000000000711000002/alfa.xml">alfa.xml</a></td>
  <td scope="row">EX-101.INS</td><td scope="row">1</td></tr>
 <tr><td scope="row">6</td><td scope="row">XBRL TAXONOMY EXTENSION SCHEMA</td>
  <td scope="row"><a href="/Archives/edgar/data/7/000000000711000002/alfa.xsd">alfa.xsd</a></td>
  <td scope="row">EX-101.SCH</td><td scope="row">1</td></tr>
</table>"#;

const INSTANCE: &str = r#"<?xml version="1.0"?>
<xbrli:xbrl xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:alfa="http://example.invalid/alfa" xmlns:iso4217="http://www.xbrl.org/2003/iso4217">
<xbrli:context id="c"><xbrli:entity><xbrli:identifier scheme="s">7</xbrli:identifier></xbrli:entity><xbrli:period><xbrli:instant>2011-06-30</xbrli:instant></xbrli:period></xbrli:context>
<xbrli:unit id="u"><xbrli:measure>iso4217:USD</xbrli:measure></xbrli:unit>
<link:schemaRef xmlns:link="http://www.xbrl.org/2003/linkbase" xmlns:xlink="http://www.w3.org/1999/xlink" xlink:type="simple" xlink:href="alfa.xsd"/>
<alfa:Assets contextRef="c" unitRef="u" decimals="0">1200</alfa:Assets></xbrli:xbrl>"#;

/// The list has one more report than the records.
fn list(cik: u64) -> String {
    serde_json::json!({
        "cik": format!("{cik:010}"),
        "filings": {
            "recent": {
                "accessionNumber": ["0000000007-11-000009", NEW, OLD],
                "filingDate": ["2011-11-01", "2011-08-01", "1997-05-10"],
                "reportDate": ["2011-09-30", "2011-06-30", "1997-03-31"],
                "form": ["10-Q", "10-Q", "10-Q"],
                "primaryDocument": ["q3.htm", "q2.htm", ""],
            },
            "files": [],
        }
    })
    .to_string()
}

fn behave(heard: &Heard, fault: Fault) -> Vec<u8> {
    if heard.header("user-agent") != Some(PROGRAM) || heard.method != "GET" {
        return answer(403, "", b"Undeclared automated tool");
    }
    let good = |text: &str| answer(200, "", text.as_bytes());
    if heard.path == "/submissions/CIK0000000007.json" {
        return good(&list(if fault == Fault::OtherCompany { 8 } else { 7 }));
    }
    if heard.path == OLD_FILE {
        return good("<TYPE>10-Q");
    }
    match heard.path.strip_prefix(FOLDER) {
        Some("0000000007-11-000002-index.htm") => good(&match fault {
            Fault::OtherFolder => {
                INDEX.replace("data/7/000000000711000002/alfa.xsd", "data/8/1/alfa.xsd")
            }
            Fault::NoDocument => INDEX.replace("q2.htm", "q9.htm"),
            _ => INDEX.to_owned(),
        }),
        Some("q2.htm") => good(&format!("<html><body>Report{ADDED}")),
        Some("ex13.htm") if fault == Fault::Empty => good(""),
        Some("ex13.htm") => good("<html>Annual</html>"),
        Some("alfa.xml") if fault == Fault::Refusal => answer(429, "", b"Too many"),
        Some("alfa.xml") => good(INSTANCE),
        Some("alfa.xsd") => good("<schema xmlns=\"http://www.w3.org/2001/XMLSchema\"/>"),
        _ => answer(404, "", b""),
    }
}

/// The number of lasting changes before the power goes off.
struct TestWorld(Rc<Cell<Timestamp>>, u32);

impl World for TestWorld {
    fn now(&self) -> Timestamp {
        self.0.get()
    }

    fn sleep(&mut self, time: Duration) {
        self.0.set(self.0.get().checked_add(time).unwrap());
    }

    fn random(&mut self, wait: Wait) -> Result<u32> {
        Ok(wait.from.as_millis())
    }

    fn has_power(&mut self) -> bool {
        self.1 = self.1.saturating_sub(1);
        self.1 > 0
    }
}

struct Setup {
    clock: Rc<Cell<Timestamp>>,
    folder: tempfile::TempDir,
}

impl Setup {
    fn new() -> Self {
        Self {
            clock: Rc::new(Cell::new("2026-12-27T12:00:00Z".parse().unwrap())),
            folder: tempfile::tempdir().unwrap(),
        }
    }

    fn folders(&self) -> Folders {
        Folders::new(self.folder.path(), self.folder.path(), false)
    }

    fn records(&self) -> Records {
        Records::open(&self.folders().records()).unwrap()
    }

    /// Gets the two reports from a site with a fault, and returns the run with the paths that the site heard.
    fn run(&self, fault: Fault) -> (Run, Vec<String>) {
        self.run_until(fault, u32::MAX)
    }

    /// Does the same, and the power goes off after a number of lasting changes.
    fn run_until(&self, fault: Fault, cut: u32) -> (Run, Vec<String>) {
        let site = Site::new(move |heard| behave(heard, fault));
        let folders = self.folders();
        let mut records = self.records();
        let listing = |report: &str, quarter: &str, path: &str| Listing {
            report: report.to_owned(),
            company: "alfa".to_owned(),
            quarter: quarter.parse().unwrap(),
            received: "2011-08-01".to_owned(),
            title: "10-Q".to_owned(),
            address: Some(format!("{}{path}", site.origin)),
            rank: 1,
        };
        let listings = [
            listing(NEW, "2011-Q2", &format!("{FOLDER}q2.htm")),
            listing(OLD, "1997-Q1", OLD_FILE),
        ];
        if records.listings(SOURCE).unwrap().is_empty() {
            records.add_listings(SOURCE, &listings).unwrap();
        }
        let settings = Settings {
            keep_free_megabytes: 0,
            ..Settings::default()
        };
        let order = Order {
            source: SOURCE.to_owned(),
            targets: listings
                .iter()
                .map(|listing| Target {
                    company: listing.company.clone(),
                    quarter: listing.quarter,
                })
                .collect(),
            wait: find_source(false, SOURCE).unwrap().pipeline.wait,
            review: false,
            later_versions: false,
            finds: Vec::new(),
            continues: None,
            practice: None,
        };
        let start = self.clock.get();
        let mut prepared = prepare(&folders, &settings, &records, order, start).unwrap();
        assert_eq!(prepared.plan.blocked, None);
        prepared.definition.site.clone_from(&site.origin);
        // Each test site has its own address.
        for job in prepared.groups.iter_mut().flat_map(|group| &mut group.jobs) {
            let path = listings
                .iter()
                .find(|listing| listing.report == job.report)
                .unwrap();
            job.address.clone_from(&path.address);
        }
        let filers = vec![(
            "alfa".to_owned(),
            vec![Filer {
                cik: 7,
                from: None,
                until: None,
            }],
        )];
        let id = records.start_run(&prepared.plan, start).unwrap();
        Engine {
            world: &mut TestWorld(self.clock.clone(), cut),
            script: &mut SecScript::with_lists(&prepared.definition, filers, &site.origin).unwrap(),
            records: &mut records,
            folders: &folders,
            settings: &settings,
            prepared: &prepared,
            run: id,
            memory: Memory::default(),
        }
        .work()
        .unwrap();
        let heard = site.heard().into_iter().map(|heard| heard.path).collect();
        (records.run(id).unwrap(), heard)
    }
}

fn in_folder(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| format!("{FOLDER}{name}")).collect()
}

fn read(folder: &Path, path: &str) -> String {
    fs::read_to_string(folder.join(path)).unwrap()
}

#[test]
fn a_run_gets_the_files_that_the_page_names() {
    let setup = Setup::new();
    let start = setup.clock.get();
    let (run, heard) = setup.run(Fault::None);
    assert_eq!(run.state, RunState::Finished);
    assert_eq!(run.saved, 2);
    let mut expected = vec!["/submissions/CIK0000000007.json".to_owned()];
    expected.extend(in_folder(&[
        "0000000007-11-000002-index.htm",
        "q2.htm",
        "ex13.htm",
        "alfa.xml",
        "alfa.xsd",
    ]));
    expected.push(OLD_FILE.to_owned());
    assert_eq!(heard, expected);
    assert!(setup.clock.get().duration_since(start).as_millis() >= 6 * 125);

    let (folders, records) = (setup.folders(), setup.records());
    let files = records.files(SOURCE, NEW).unwrap();
    let names: Vec<_> = files.iter().map(File::name).collect();
    assert_eq!(names, ["q2.htm", "ex13.htm", "alfa.xml", "alfa.xsd"]);
    let main = full_path(&folders, &files[0].path);
    assert_eq!(
        read(main.parent().unwrap(), "q2.htm"),
        "<html><body>Report</body></html>"
    );
    let paths = |files: &[File]| -> Vec<_> {
        files
            .iter()
            .map(|file| full_path(&folders, &file.path))
            .collect()
    };
    let found = report::read(&paths(&files)).unwrap();
    assert!(!found.is_empty(), "the numbers of the report");
    let old = records.files(SOURCE, OLD).unwrap();
    assert_eq!(old.len(), 1);
    assert!(report::read(&paths(&old)).unwrap().is_empty());

    let listings = records.listings(SOURCE).unwrap();
    assert_eq!(listings.len(), 3, "the list had a new report");
    assert!(
        listings
            .iter()
            .any(|listing| listing.report == "0000000007-11-000009")
    );
}

#[test]
fn the_next_run_asks_only_for_what_is_missing() {
    let setup = Setup::new();
    let (run, heard) = setup.run(Fault::Refusal);
    let reason = StopReason::Refused;
    assert_eq!(run.state, RunState::Stopped { reason });
    // After the wait, the run asks one time more for the list of the files and for the refused file.
    assert_eq!(heard.len(), 7, "no saved file is asked again");
    assert_eq!(setup.records().refusals(SOURCE).unwrap().len(), 2);
    assert!(setup.records().originals(SOURCE).unwrap().is_empty());
    assert_eq!(setup.records().files(SOURCE, NEW).unwrap().len(), 2);

    setup.clock.set(
        setup
            .clock
            .get()
            .checked_add(Duration::from_hours(48))
            .unwrap(),
    );
    recover(&setup.folders(), &mut setup.records(), setup.clock.get()).unwrap();
    let (run, heard) = setup.run(Fault::None);
    assert_eq!(run.state, RunState::Finished);
    for name in ["q2.htm", "ex13.htm"] {
        assert!(!heard.contains(&format!("{FOLDER}{name}")), "{name}");
    }
    assert_eq!(setup.records().originals(SOURCE).unwrap().len(), 2);
    assert_eq!(setup.records().files(SOURCE, NEW).unwrap().len(), 4);
}

#[test]
fn a_power_cut_loses_no_file() {
    // The moments do not depend on each other, so several threads share them.
    let moments: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS)
            .map(|first| {
                scope.spawn(move || {
                    (first..)
                        .step_by(THREADS)
                        .take_while(|cut| cut_power(u32::try_from(*cut).unwrap() + 1))
                        .count()
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .sum()
    });
    assert!(moments > 20, "only {moments} moments");
}

/// Cuts the power after a number of lasting changes. Returns false if the run ended before.
fn cut_power(cut: u32) -> bool {
    let setup = Setup::new();
    let (run, heard) = setup.run_until(Fault::None, cut);
    if run.state == RunState::Finished {
        return false;
    }
    let ended = recover(&setup.folders(), &mut setup.records(), setup.clock.get()).unwrap();
    assert_eq!(ended, 1, "cut {cut}");
    for file in setup.records().files(SOURCE, NEW).unwrap() {
        let path = full_path(&setup.folders(), &file.path);
        let found = crate::files::sha256_of(&path).unwrap();
        assert_eq!(found, (file.checksum, file.bytes), "cut {cut}");
    }
    let missing = 2 - setup.records().originals(SOURCE).unwrap().len();
    let again = if missing == 0 {
        Vec::new()
    } else {
        let (run, heard) = setup.run(Fault::None);
        assert_eq!(run.state, RunState::Finished, "cut {cut}");
        heard
    };
    assert_eq!(setup.records().originals(SOURCE).unwrap().len(), 2);
    assert_eq!(setup.records().files(SOURCE, NEW).unwrap().len(), 4);
    let twice = heard
        .iter()
        .filter(|path| !path.contains("CIK") && !path.contains("-index"))
        .filter(|path| again.contains(path))
        .count();
    assert!(twice <= 1, "only the answer that was on its way, cut {cut}");
    true
}

#[test]
fn an_unexpected_answer_stops_the_run() {
    for (fault, requests) in [
        (Fault::OtherCompany, 1),
        (Fault::OtherFolder, 2),
        (Fault::NoDocument, 2),
        (Fault::Empty, 4),
    ] {
        let setup = Setup::new();
        let (run, heard) = setup.run(fault);
        let reason = StopReason::Unexpected;
        assert_eq!(run.state, RunState::Stopped { reason }, "{fault:?}");
        assert_eq!(heard.len(), requests, "{fault:?}");
        assert_eq!(run.saved, 0, "{fault:?}");
    }
}

#[test]
fn only_the_script_of_the_network_goes_away() {
    let clean = |text: &str| {
        let mut content = text.as_bytes().to_vec();
        remove_added_script(&mut content);
        String::from_utf8(content).unwrap()
    };
    assert_eq!(clean(&format!("a{ADDED}")), "a</body></html>");
    assert_eq!(
        clean(&format!("a{}", ADDED.to_uppercase())),
        "a</BODY></HTML>"
    );
    for text in [
        "",
        "</body>",
        "<script type=\"text/javascript\">a()</script></body>",
        "<script type=\"text/javascript\" src=\"/a\"></script> text</body>",
        "<script type=\"text/javascript\" src=\"/a\"></script>",
    ] {
        assert_eq!(clean(text), text);
    }
}
