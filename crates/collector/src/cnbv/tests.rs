//! Whole runs against a site on this computer that behaves as CNBV does.

use std::cell::Cell;
use std::fmt::Write as _;
use std::fs;
use std::io::{Cursor, Write as _};
use std::rc::Rc;
use std::thread;
use std::time::Duration;

use jiff::Timestamp;
use scriptorium_protocol::{Order, Run, RunState, Target, Wait};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::*;
use crate::config::Settings;
use crate::engine::{Engine, Memory, World};
use crate::fake::{Heard, Site, answer};
use crate::files::sha256;
use crate::folders::Folders;
use crate::plan::{find_source, prepare};
use crate::records::{Listing, Records};

const PAGE: &str = "/ConsultaInformacionEmisoras.aspx";
const PROGRAM: &str = "filing-reader/0.1";

/// What goes wrong at the site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    NoForm,
    NoCompany,
    Captcha,
    MissingRow,
    OtherCompany,
    NoLink,
    OtherKind,
    Release,
    ReleaseInXbrl,
    UnknownDocument,
    NotAZip,
    OtherQuarter,
    TwoFiles,
    Refusal,
    RefusalOnce,
    RefusalWithTest,
    Cut,
}

fn page(content: &str, state: &str) -> Vec<u8> {
    let content = format!(
        "<html><title>\n STIV</title><form><input type=\"hidden\" name=\"__VIEWSTATE\" id=\"__VIEWSTATE\" value=\"{state}\" />\n\
         <input name=\"ctl00$DefaultPlaceholder$ComboPeriodo\" type=\"text\" value=\"9\" />{content}</form></html>"
    );
    answer(
        200,
        "Content-Type: text/html; charset=utf-8\r\nSet-Cookie: visit=1; path=/\r\n",
        content.as_bytes(),
    )
}

fn opened(fault: Fault) -> Vec<u8> {
    let walmex = if fault == Fault::NoCompany {
        "OTHER"
    } else {
        "WALMEX"
    };
    let content = format!(
        "<table><tr><td class=\"dxeListBoxItem\">Todos</td></tr></table><script>dxo.itemsValue=['0'];</script>\
         <td id=\"a\" class=\"dxeListBoxItem\">[ &nbsp; * &nbsp; ] Todas</td><td class=\"dxeListBoxItem\">[AMX] Am&#233;rica &amp; M&#243;vil</td>\
         <td class=\"dxeListBoxItem\">[{walmex}] Wal-Mart de M&#233;xico</td><td class=\"dxeListBoxItem\">[TWICE] One</td>\
         <td class=\"dxeListBoxItem\">[TWICE] Two</td>\
         <script>aspxAddHoverItems('ctl00_ComboEmisoras_DDD_L');\nvar dxo = 1;\ndxo.itemsValue=['0','2915','258','7','8'];\n</script>"
    );
    page(&content, "opened")
}

fn found(fault: Fault) -> Vec<u8> {
    let mut rows = String::new();
    let mut ids = Vec::new();
    for (id, name) in [("30", "Otro"), ("20", "ifrsxbrl"), ("10", "ifrsxbrl")] {
        if fault == Fault::MissingRow && id == "10" {
            continue;
        }
        let ticker = if fault == Fault::OtherCompany && id == "10" {
            "AMX"
        } else {
            "WALMEX"
        };
        write!(
            rows,
            "<tr id=\"ctl00_DefaultPlaceholder_GridViewResultados_DXDataRow{}\" class=\"dxgvDataRow\">\n<td class=\"dxgv\"><font>27/10/2026 03:17:00 p. m.</font></td>\
             <td class=\"dxgv\"><font>{ticker} </font></td><td><a onclick=\"callbackPanel.PerformCallback({id})\">\n{name}</a></td></tr>",
            ids.len()
        )
        .unwrap();
        ids.push(format!("&#39;{id}&#39;"));
    }
    let content = format!(
        "<input type=\"hidden\" name=\"ctl00$DefaultPlaceholder$GridViewResultados$DXKVInput\" value=\"[{}]\" /><table>{rows}</table>",
        ids.join(",")
    );
    page(&content, "found")
}

fn instance(number: &str, end: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\n<xbrli:xbrl xmlns:xbrli=\"http://www.xbrl.org/2003/instance\" \
         xmlns:link=\"http://www.xbrl.org/2003/linkbase\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:mx=\"http://example.invalid/mx\">\
         <link:schemaRef xlink:href=\"http://example.invalid/mx.xsd\" xlink:type=\"simple\"/>\
         <xbrli:context id=\"c\"><xbrli:entity><xbrli:identifier scheme=\"s\">WALMEX</xbrli:identifier></xbrli:entity>\
         <xbrli:period><xbrli:instant>{end}</xbrli:instant></xbrli:period></xbrli:context>\
         <mx:NumeroDeTrimestre contextRef=\"c\">{number}</mx:NumeroDeTrimestre>\
         <mx:DateOfEndOfReportingPeriod2013 contextRef=\"c\">{end}</mx:DateOfEndOfReportingPeriod2013></xbrli:xbrl>"
    )
}

fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The report 10 is the first quarter, and 20 is the second one.
fn file(report: &str, fault: Fault) -> Vec<u8> {
    let content = match (report, fault) {
        ("10", Fault::OtherQuarter) => instance("3", "2026-09-30"),
        ("10", Fault::UnknownDocument) => {
            instance("1", "2026-03-31").replace("NumeroDeTrimestre", "Ticker")
        }
        ("10", Fault::ReleaseInXbrl) => instance("1", "2026-03-31")
            .replace(
                "example.invalid/mx.xsd",
                "example.invalid/eventos-relevantes-2017-08-01/a.xsd",
            )
            .replace("NumeroDeTrimestre", "Ticker"),
        ("10", _) => instance("1", "2026-03-31"),
        _ => instance("2", "2026-06-30"),
    };
    match fault {
        Fault::TwoFiles if report == "10" => zip(&[("a.xbrl", &content), ("b.xbrl", "")]),
        _ => zip(&[("ifrsxbrl.xbrl", &content)]),
    }
}

/// Answers as the site does. The trouble is only at the report 10, so the report 20 comes before it.
fn behave(heard: &Heard, fault: Fault) -> Vec<u8> {
    let is = |name: &str, value: &str| heard.field(name) == Some(value);
    let wrong = || answer(500, "", b"The site did not expect this.");
    if heard.header("user-agent") != Some(PROGRAM) {
        return wrong();
    }
    if heard.path == PAGE && heard.method == "GET" {
        return match fault {
            Fault::NoForm => answer(200, "", b"<html>Mantenimiento</html>"),
            _ => opened(fault),
        };
    }
    if heard.header("cookie") != Some("visit=1") {
        return wrong();
    }
    if let Some(report) = heard.path.strip_prefix("/Detalle.aspx?enc=") {
        let report = report.trim_end_matches("%3d%3d");
        let trouble = report == "10";
        if heard.method == "GET" {
            return match fault {
                Fault::Captcha if trouble => page("<div>CAPTCHA</div>", "test"),
                Fault::OtherKind if trouble => page("Instrumentos financieros", "report"),
                Fault::Release if trouble => page(
                    "<td>Documento:</td><td>Reporte de\n Resultados</td>\
                     <td>Tipo de Informaci&#243;n:</td><td>Informaci&#243;n Trimestral</td>",
                    "report",
                ),
                Fault::Refusal if trouble => answer(403, "", b"The request is blocked."),
                Fault::RefusalWithTest if trouble => answer(403, "", b"<div>Captcha</div>"),
                _ => page(
                    "<td>Informaci&#243;n <b>Financiera</b> Trimestral\n XBRL</td>\
                     <a href=\"javascript:__doPostBack(&#39;DataViewContenido$DescargaArchivo&#39;,&#39;&#39;)\">x</a>",
                    &format!("report{report}"),
                ),
            };
        }
        if !is("__VIEWSTATE", &format!("report{report}"))
            || !is("__EVENTTARGET", "DataViewContenido$DescargaArchivo")
            || !is("__EVENTARGUMENT", "")
        {
            return wrong();
        }
        let content = file(report, fault);
        return match fault {
            Fault::NotAZip if trouble => answer(200, "", b"<html>Error</html>"),
            Fault::Cut if trouble => {
                let mut all = answer(200, "", &content);
                all.truncate(all.len() - 20);
                all
            }
            _ => answer(200, "Content-Type: application/zip\r\n", &content),
        };
    }
    if is("__CALLBACKID", "ctl00$DefaultPlaceholder$callbackPanel") {
        let report = heard
            .field("__CALLBACKPARAM")
            .and_then(|text| text.strip_prefix("c0:"))
            .unwrap();
        if !is("__VIEWSTATE", "found") || (fault == Fault::NoLink && report == "10") {
            return answer(200, "", b"0|/*DX*/({'id':0,'result':''})");
        }
        let content = format!(
            "0|/*DX*/({{'result':'dxo.contentUrl=\\'/Detalle.aspx?enc={report}%3d%3d\\';'}})"
        );
        return answer(200, "", content.as_bytes());
    }
    let expected = [
        ("ctl00_DefaultPlaceholder_ComboEmisoras_VI", "258"),
        (
            "ctl00$DefaultPlaceholder$ComboEmisoras",
            "[WALMEX] Wal-Mart de México",
        ),
        ("ctl00$DefaultPlaceholder$ComboEmisoras$DDD$L", "258"),
        ("ctl00$DefaultPlaceholder$ComboPeriodo", "0"),
        ("ctl00$DefaultPlaceholder$ComboTipoInformacion", "4"),
        ("ctl00_DefaultPlaceholder_ComboFiltroPersonalizado_VI", "0"),
        (
            "ctl00$DefaultPlaceholder$ComboFiltroPersonalizado",
            "Ver todos",
        ),
        (
            "ctl00$DefaultPlaceholder$ComboFiltroPersonalizado$DDD$L",
            "0",
        ),
        ("ctl00$DefaultPlaceholder$DateDesde", "27/04/2026"),
        ("DefaultPlaceholder_DateDesde_Raw", "1777248000000"),
        ("ctl00$DefaultPlaceholder$DateHasta", "23/07/2026"),
        ("DefaultPlaceholder_DateHasta_Raw", "1784764800000"),
        ("ctl00$DefaultPlaceholder$BotonBuscar", ""),
    ];
    if heard.path == PAGE && expected.iter().all(|(name, value)| is(name, value)) {
        found(fault)
    } else {
        wrong()
    }
}

struct TestWorld(Rc<Cell<Timestamp>>);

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
        true
    }
}

struct Done {
    run: Run,
    detail: Option<String>,
    saved: Vec<crate::records::Original>,
    heard: Vec<Heard>,
    seconds: i64,
    folder: tempfile::TempDir,
}

/// Gets the reports 20 and 10, in this order, from a site with a fault.
fn run(fault: Fault) -> Done {
    let mut pages = 0_u32;
    let site = Site::new(move |heard| {
        let is_page = heard.method == "GET" && heard.path.starts_with("/Detalle.aspx?enc=10");
        pages += u32::from(is_page);
        match fault {
            Fault::RefusalOnce if pages > 1 => behave(heard, Fault::None),
            Fault::RefusalOnce => behave(heard, Fault::Refusal),
            _ => behave(heard, fault),
        }
    });
    let folder = tempfile::tempdir().unwrap();
    let folders = Folders::new(folder.path(), folder.path(), false);
    let mut records = Records::open(&folders.records()).unwrap();
    let listing = |report: &str, quarter: &str, received: &str| Listing {
        report: report.to_owned(),
        company: "WALMEX".to_owned(),
        quarter: quarter.parse().unwrap(),
        received: received.to_owned(),
        title: "Report".to_owned(),
        address: None,
        rank: 1,
    };
    let listings = [
        listing("10", "2026-Q1", "2026-04-28T15:07"),
        listing("20", "2026-Q2", "2026-07-22T15:07"),
    ];
    records.add_listings(SOURCE, &listings).unwrap();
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
        continues: None,
        practice: None,
    };
    let start: Timestamp = "2026-12-27T12:00:00Z".parse().unwrap();
    let mut prepared = prepare(&folders, &settings, &records, order, start).unwrap();
    assert_eq!(prepared.plan.blocked, None);
    prepared.definition.site = format!("{}{PAGE}", site.origin);
    let id = records.start_run(&prepared.plan, start).unwrap();
    let clock = Rc::new(Cell::new(start));
    Engine {
        world: &mut TestWorld(clock.clone()),
        script: &mut CnbvScript::new(&prepared.definition).unwrap(),
        records: &mut records,
        folders: &folders,
        settings: &settings,
        prepared: &prepared,
        run: id,
        memory: Memory::default(),
    }
    .work()
    .unwrap();
    let last = records.log(id, 0).unwrap().pop().unwrap();
    Done {
        run: records.run(id).unwrap(),
        detail: match last.event {
            scriptorium_protocol::Event::Stopped { detail, .. } => detail,
            _ => None,
        },
        saved: records.originals(SOURCE).unwrap(),
        heard: site.heard(),
        seconds: clock.get().duration_since(start).as_secs(),
        folder,
    }
}

#[test]
fn a_document_that_is_not_a_report_is_not_asked_again() {
    let done = run(Fault::Release);
    assert_eq!(done.run.state, RunState::Finished, "{:?}", done.detail);
    assert_eq!(
        done.heard.len(),
        7,
        "nothing after the page of the document"
    );
    assert_eq!((done.run.saved, done.saved.len()), (1, 1));
    let folders = Folders::new(done.folder.path(), done.folder.path(), false);
    let records = Records::open(&folders.records()).unwrap();
    let skipped: Vec<_> = records
        .log(done.run.id, 0)
        .unwrap()
        .into_iter()
        .filter_map(|entry| match entry.event {
            scriptorium_protocol::Event::Skipped { kind } => Some(kind),
            _ => None,
        })
        .collect();
    assert_eq!(skipped, ["Reporte de Resultados"]);
    let left: Vec<_> = records.listings(SOURCE).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].report, "20");
    // The same order again, as when a run continues, has nothing to get for that quarter.
    let again = prepare(
        &folders,
        &Settings::default(),
        &records,
        done.run.plan.order,
        Timestamp::now(),
    )
    .unwrap();
    assert_eq!(again.plan.order.targets.len(), 1);
    assert_eq!((again.plan.work.reports, again.plan.already_here), (0, 1));
}

#[test]
fn a_document_that_is_not_the_wanted_report_is_not_the_report_of_its_quarter() {
    let stopped = RunState::Stopped {
        reason: StopReason::Unexpected,
    };
    // An unknown document stops the run. A report of another quarter does not.
    let cases = [
        (Fault::UnknownDocument, stopped),
        (Fault::OtherQuarter, RunState::Finished),
    ];
    for (fault, state) in cases {
        let done = run(fault);
        assert_eq!(done.run.state, state, "{fault:?}");
        assert_eq!(done.saved.len(), 2, "the file stays");
        let folders = Folders::new(done.folder.path(), done.folder.path(), false);
        let mut records = Records::open(&folders.records()).unwrap();
        let settings = Settings {
            keep_free_megabytes: 0,
            ..Settings::default()
        };
        let order = done.run.plan.order;
        let again = prepare(
            &folders,
            &settings,
            &records,
            order.clone(),
            Timestamp::now(),
        )
        .unwrap();
        assert_eq!((again.plan.work.reports, again.plan.already_here), (0, 1));
        // With another document of the same quarter, that one is next.
        let next = Listing {
            report: "11".to_owned(),
            company: "WALMEX".to_owned(),
            quarter: "2026-Q1".parse().unwrap(),
            received: "2026-04-28T15:10".to_owned(),
            title: "Report".to_owned(),
            address: None,
            rank: 2,
        };
        records.add_listings(SOURCE, &[next]).unwrap();
        let again = prepare(&folders, &settings, &records, order, Timestamp::now()).unwrap();
        assert_eq!((again.plan.work.reports, again.plan.already_here), (1, 1));
        assert_eq!(again.groups[0].jobs[0].report, "11");
    }
}

#[test]
fn a_known_document_that_is_not_a_report_stays_and_the_run_goes_on() {
    let done = run(Fault::ReleaseInXbrl);
    assert_eq!(done.run.state, RunState::Finished, "{:?}", done.detail);
    assert_eq!((done.heard.len(), done.saved.len()), (8, 2));
    let folders = Folders::new(done.folder.path(), done.folder.path(), false);
    for original in &done.saved {
        assert!(crate::plan::full_path(&folders, &original.path).is_file());
    }
    let records = Records::open(&folders.records()).unwrap();
    let left = records.listings(SOURCE).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].report, "20");
}

#[test]
fn a_run_gets_the_reports_with_all_its_waits() {
    let done = run(Fault::None);
    assert_eq!(done.run.state, RunState::Finished, "{:?}", done.detail);
    // The page, the search, and three requests for each report.
    assert_eq!((done.run.requests, done.heard.len()), (8, 8));
    // Each request waits at least 30 seconds, and the search twice that. The first one has nothing to wait for.
    assert_eq!(done.seconds, 30 * 8);
    let expected = [
        ("cnbv/WALMEX/2026-Q1/10.zip", "10"),
        ("cnbv/WALMEX/2026-Q2/20.zip", "20"),
    ];
    assert_eq!(done.saved.len(), expected.len());
    for (path, report) in expected {
        let original = done.saved.iter().find(|file| file.path == path).unwrap();
        assert_eq!(original.checksum, sha256(&file(report, Fault::None)));
    }
}

#[test]
fn a_problem_stops_before_another_request() {
    // Requests that go out, and reports that are saved.
    let cases = [
        (Fault::NoForm, StopReason::Unexpected, 1, 0, "no form"),
        (
            Fault::NoCompany,
            StopReason::Unexpected,
            1,
            0,
            "does not list WALMEX",
        ),
        (
            Fault::MissingRow,
            StopReason::Unexpected,
            2,
            0,
            "report 10 is not one of the 2",
        ),
        (
            Fault::OtherCompany,
            StopReason::Unexpected,
            2,
            0,
            "is of \"AMX\"",
        ),
        (Fault::NoLink, StopReason::Unexpected, 6, 1, "no address"),
        (Fault::Captcha, StopReason::Refused, 7, 1, "test for people"),
        (
            Fault::OtherKind,
            StopReason::Unexpected,
            7,
            1,
            "not a quarterly report",
        ),
        // The run waits and asks one time more, from the page of the search.
        (Fault::Refusal, StopReason::Refused, 11, 1, "403"),
        // Only a person passes a test, so nothing more goes out.
        (
            Fault::RefusalWithTest,
            StopReason::Refused,
            7,
            1,
            "test for people",
        ),
        (Fault::NotAZip, StopReason::Unexpected, 8, 1, "not a ZIP"),
        (Fault::Cut, StopReason::Connection, 8, 1, "not complete"),
        // This file is saved, because it is what the site has.
        (Fault::TwoFiles, StopReason::Unexpected, 8, 2, "2 files"),
    ];
    thread::scope(|scope| {
        for (fault, reason, requests, saved, words) in cases {
            scope.spawn(move || {
                let done = run(fault);
                let detail = done.detail.unwrap_or_default();
                assert_eq!(
                    done.run.state,
                    RunState::Stopped { reason },
                    "{fault:?} {detail}"
                );
                assert_eq!(done.heard.len(), requests, "{fault:?} {detail}");
                assert_eq!(done.saved.len(), saved, "{fault:?} {detail}");
                assert!(detail.contains(words), "{fault:?} {detail}");
                let kept = Folders::new(done.folder.path(), done.folder.path(), false)
                    .unexpected()
                    .join("cnbv/1/answer");
                let is_kept = saved < 2 && fault != Fault::NoCompany;
                assert_eq!(kept.is_file(), is_kept, "{fault:?}");
            });
        }
    });
}

#[test]
fn a_stop_keeps_the_form_that_was_sent_and_the_page_of_this_form() {
    let done = run(Fault::MissingRow);
    let kept = Folders::new(done.folder.path(), done.folder.path(), false)
        .unexpected()
        .join("cnbv/1");
    let sent: Vec<(String, String)> =
        serde_json::from_slice(&fs::read(kept.join("request.json")).unwrap()).unwrap();
    let value = |name: &str| {
        sent.iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| &**value)
    };
    assert_eq!(value("__VIEWSTATE"), Some("opened"));
    assert_eq!(value("ctl00$DefaultPlaceholder$BotonBuscar"), Some(""));
    let before = String::from_utf8(fs::read(kept.join("before")).unwrap()).unwrap();
    assert!(
        before.contains("value=\"opened\""),
        "it is the page of the first request"
    );
    assert!(
        String::from_utf8(fs::read(kept.join("answer")).unwrap())
            .unwrap()
            .contains("found")
    );
    // The first request has no form, and no page before it.
    let done = run(Fault::NoForm);
    let kept = Folders::new(done.folder.path(), done.folder.path(), false)
        .unexpected()
        .join("cnbv/1");
    assert!(kept.join("answer").is_file());
    assert!(!kept.join("request.json").exists() && !kept.join("before").exists());
}

#[test]
fn a_report_says_its_quarter() {
    let read = |number: &str, end: &str| quarter(&Instance::read(&instance(number, end)).unwrap());
    assert_eq!(read("4D", "2018-12-31").unwrap().to_string(), "2018-Q4");
    for (number, end) in [("1", "2018-12-31"), ("", "2018-12-31"), ("4", "2018-06-30")] {
        assert!(read(number, end).is_err(), "{number} {end}");
    }
}

#[test]
fn a_company_that_is_there_twice_has_no_number() {
    let page = String::from_utf8(opened(Fault::None)).unwrap();
    let issuers = issuers(&page).unwrap();
    assert_eq!(issuers["AMX"].as_ref().unwrap().number, "2915");
    assert_eq!(
        issuers["AMX"].as_ref().unwrap().name,
        "[AMX] América & Móvil"
    );
    assert_eq!(issuers["TWICE"], None);
}

#[test]
fn the_certificate_is_the_one_of_globalsign() {
    let text = str::from_utf8(CERTIFICATE).unwrap();
    assert_eq!(
        sha256(text.replace("\r\n", "\n").as_bytes()),
        "829aa5cdae79bc3e1245d2b3b634be767524b44bc0a403d0afaef97e66985925"
    );
    assert!(Client::new("http://127.0.0.1:1", PROGRAM, Some(CERTIFICATE)).is_ok());
}

/// Reads real answers that are only on the computer of a maintainer, because they are not in the repository. The
/// variable has the folder of the answers of one run, `1-page.body` to `5-file.body`.
#[test]
#[ignore = "it needs real answers"]
fn real_answers_have_what_the_script_needs() {
    let folder = std::env::var_os("SCRIPTORIUM_CNBV_ANSWERS").expect("the folder of the answers");
    let read = |name: &str| std::fs::read(std::path::Path::new(&folder).join(name)).unwrap();
    let text = |name: &str| String::from_utf8(read(name)).unwrap();
    let companies = find_source(false, SOURCE).unwrap().companies;
    assert!(!companies.is_empty());
    let listed = issuers(&text("1-page.body")).unwrap();
    for company in companies {
        let issuer = listed[&company.id].as_ref().unwrap();
        println!("{} {} {}", company.id, issuer.number, issuer.name);
    }
    let search = text("2-search.body");
    for name in ["1-page.body", "2-search.body", "4-report.body"] {
        let form = form_of(&text(name)).unwrap();
        let all: String = form
            .iter()
            .map(|(name, value)| format!("{name}={value}\n"))
            .collect();
        println!("{name} {} {}", form.iter().count(), sha256(all.as_bytes()));
    }
    assert!(!rows(&search).is_empty());
    println!("{}", link(&decode(&text("3-link.body"))).unwrap());
    let page = text("4-report.body");
    assert!(words(&page).contains(KIND) && decode(&page).contains(DOWNLOAD));
    assert_eq!(other_kind(&page), None);
    let release = decode(&page).replace("Información Financiera Trimestral XBRL", "Constancia");
    assert_eq!(other_kind(&release).as_deref(), Some("Constancia"));
    let report = Instance::from_zip(&read("5-file.body")).unwrap();
    println!(
        "{} {} facts, {}",
        report.company,
        report.facts.len(),
        quarter(&report).unwrap()
    );
}

#[test]
fn a_report_of_another_quarter_is_left_out_and_the_run_goes_on() {
    let done = run(Fault::OtherQuarter);
    assert_eq!(done.run.state, RunState::Finished, "{:?}", done.detail);
    assert_eq!(done.heard.len(), 8);
    // The file stays, because it is what the site has.
    assert_eq!(done.saved.len(), 2);
    let records =
        Records::open(&Folders::new(done.folder.path(), done.folder.path(), false).records())
            .unwrap();
    let left_out: Vec<_> = records
        .log(done.run.id, 0)
        .unwrap()
        .into_iter()
        .filter_map(|entry| match entry.event {
            scriptorium_protocol::Event::Skipped { kind } => Some(kind),
            _ => None,
        })
        .collect();
    assert_eq!(left_out.len(), 1);
    assert!(
        left_out[0].contains("of 2026-Q3 and not of 2026-Q1"),
        "{left_out:?}"
    );
}

#[test]
fn a_refusal_that_passes_costs_a_long_wait_and_one_new_session() {
    let done = run(Fault::RefusalOnce);
    assert_eq!(done.run.state, RunState::Finished, "{:?}", done.detail);
    assert_eq!(done.saved.len(), 2);
    // Seven requests until the refusal. Then the page of the search, the search, and three requests for the report.
    assert_eq!((done.run.requests, done.heard.len()), (12, 12));
    let pipeline = find_source(false, SOURCE).unwrap().pipeline;
    assert!(pipeline.try_again.from >= pipeline.after_refusal);
    assert!(done.seconds >= i64::from(pipeline.try_again.from.as_millis() / 1000));
    let kept = Folders::new(done.folder.path(), done.folder.path(), false)
        .unexpected()
        .join("cnbv/1/answer");
    assert!(kept.is_file(), "the refused answer stays");
}
