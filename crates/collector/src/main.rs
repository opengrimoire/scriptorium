//! The command of the collector.

use std::io::{stdin, stdout};
use std::process::ExitCode;

use jiff::Timestamp;
use scriptorium_collector::cnbv::names::{self, List};
use scriptorium_collector::config::Settings;
use scriptorium_collector::engine::RealWorld;
use scriptorium_collector::folders::Folders;
use scriptorium_collector::grimoire::Grimoire;
use scriptorium_collector::plan::find_source;
use scriptorium_collector::records::Records;
use scriptorium_collector::sec::{self, holdings, readings};
use scriptorium_collector::{Error, Result, cnbv, extract, import, order, serve, work};

const HELP: &str = "\
Use: scriptorium-collector <command>

  serve [--practice]                      Answer the app over standard input and output.
  work [--practice]                       Follow the plan in standard input. Only `serve` uses it.
  plan [--practice] <order file>          Say what the run of an order needs: its requests, its time and its fingerprint. It asks no source.
  start [--practice] <order file> <fingerprint>  Start the run of an order, with the limits of a run of the app. The fingerprint is the one that `plan` gave.
  import-cnbv <list.tsv> <first quarter>  Add the reports that an earlier search found.
  import-sec <folder>                     Add the reports in the lists of the SEC that are in a folder.
  names-cnbv <version>                    Get the files with the names of the lines of the reports of CNBV.
  readings-sec                            Get the numbers that the SEC read from the reports of companies of Mexico.
  holdings-sec <quarter>...               Get what funds hold of the shares of companies of Mexico, as told to the SEC. A quarter is like 2026-Q3.
  extract <source> [company]              Write the numbers of the saved reports in files for other programs. It asks no source.
  note-refusal <source> <time> <detail>   Add a refusal that happened before this program existed.
";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{} {error}", Timestamp::now());
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: &[&str]) -> Result<()> {
    let records = || Records::open(&Folders::of_person(false)?.records());
    match arguments {
        ["serve"] => serve::serve(Folders::of_person(false)?, stdin(), stdout()),
        ["serve", "--practice"] => serve::serve(Folders::of_person(true)?, stdin(), stdout()),
        ["work"] => work::work(&Folders::of_person(false)?, stdin(), stdout()),
        ["work", "--practice"] => work::work(&Folders::of_person(true)?, stdin(), stdout()),
        ["plan", file] => plan(false, file),
        ["plan", "--practice", file] => plan(true, file),
        ["start", file, fingerprint] => start(false, file, fingerprint),
        ["start", "--practice", file, fingerprint] => start(true, file, fingerprint),
        ["import-cnbv", list, from] => {
            let from = from.parse().map_err(Error::form("the first quarter"))?;
            let count = import::cnbv(&mut records()?, list.as_ref(), from)?;
            println!("{count} reports");
            Ok(())
        }
        ["import-sec", folder] => {
            let settings = Settings::read(&Folders::of_person(false)?.settings())?;
            let grimoire = settings
                .finance_grimoire
                .map(Grimoire::new)
                .ok_or_else(|| Error::NotFound("the setting finance_grimoire".to_owned()))?;
            let added = import::sec(&mut records()?, &grimoire, folder.as_ref())?;
            println!(
                "{} reports, and {} without a period",
                added.reports, added.without_period
            );
            Ok(())
        }
        ["names-cnbv", version] => {
            let folders = Folders::of_person(false)?;
            let settings = Settings::read(&folders.settings())?;
            let definition = find_source(false, cnbv::SOURCE)?;
            let count = List::tracked()?.count_missing(&folders, version)?;
            println!("{count} files, one request for each one");
            names::get(
                &folders,
                &settings,
                &definition,
                &mut RealWorld,
                version,
                |file| println!("{} {file}", Timestamp::now()),
            )
        }
        ["readings-sec"] => {
            let folders = Folders::of_person(false)?;
            let settings = Settings::read(&folders.settings())?;
            let definition = find_source(false, sec::SOURCE)?;
            let list = readings::List::tracked()?;
            let count = list.missing(&folders)?.len();
            println!("{count} files, one request for each one");
            readings::get(
                &folders,
                &settings,
                &definition,
                &mut RealWorld,
                &list,
                |reading| {
                    println!(
                        "{} {} (SEC number {})",
                        Timestamp::now(),
                        reading.id,
                        reading.cik
                    );
                },
            )
        }
        ["holdings-sec", quarters @ ..] if !quarters.is_empty() => {
            let folders = Folders::of_person(false)?;
            let settings = Settings::read(&folders.settings())?;
            let definition = find_source(false, sec::SOURCE)?;
            let list = holdings::List::tracked()?;
            let quarters = quarters
                .iter()
                .map(|quarter| quarter.parse().map_err(Error::form("a quarter")))
                .collect::<Result<Vec<_>>>()?;
            let sets = list.data_sets(&quarters)?;
            let count = list.missing(&folders, &sets)?.len();
            println!(
                "{count} files, one request for each one. Each file can have up to {} MB",
                list.largest_megabytes()
            );
            holdings::get(
                &folders,
                &settings,
                &definition,
                &mut RealWorld,
                &list,
                &sets,
                |set, cut| {
                    println!(
                        "{} {}: {} holdings kept, {} lines not read",
                        Timestamp::now(),
                        set.name(),
                        cut.rows,
                        cut.unread_lines
                    );
                },
            )
        }
        ["extract", source] => extract(source, None),
        ["extract", source, company] => extract(source, Some(company)),
        ["note-refusal", source, time, detail] => {
            let time = time.parse().map_err(Error::form("the time"))?;
            import::refusal(&mut records()?, source, time, detail)
        }
        _ => {
            eprint!("{HELP}");
            Err(Error::NotFound("the command".to_owned()))
        }
    }
}

/// Says what the run of the order of a file needs.
fn plan(practice: bool, file: &str) -> Result<()> {
    let planned = order::plan(&Folders::of_person(practice)?, file.as_ref())?;
    for line in order::lines(&planned) {
        println!("{line}");
    }
    Ok(())
}

/// Starts the run of the order of a file. The run goes on when this command ends.
fn start(practice: bool, file: &str, fingerprint: &str) -> Result<()> {
    let run = order::start(&Folders::of_person(practice)?, file.as_ref(), fingerprint)?;
    println!("run {run}");
    Ok(())
}

/// Writes the files of the numbers of a source, and says what the folder of each company has.
fn extract(source: &str, company: Option<&str>) -> Result<()> {
    let folders = Folders::of_person(false)?;
    let records = Records::open(&folders.records())?;
    for summary in extract::write(&folders, &records, source, company)? {
        println!(
            "{}: {} reports, {} numbers and texts, {} lines, {} files left out",
            summary.company, summary.filings, summary.facts, summary.lines, summary.left_out
        );
    }
    let list = readings::List::tracked()?;
    for summary in extract::second::write(&folders, &list, source, company)? {
        println!(
            "{}: {} numbers in the second reading, {} left out",
            summary.company,
            summary.numbers,
            summary.left_out.values().sum::<usize>()
        );
        for (reason, count) in &summary.left_out {
            println!("  {count}: {reason}");
        }
    }
    let list = holdings::List::tracked()?;
    for (set, cut) in list.cut_missing(&folders)? {
        println!(
            "{}: {} holdings kept, {} lines not read",
            set.name(),
            cut.rows,
            cut.unread_lines
        );
    }
    for summary in extract::funds::write(&folders, &list, source, company)? {
        println!(
            "{}: {} holdings of funds, {} left out",
            summary.company,
            summary.holdings,
            summary.left_out.values().sum::<usize>()
        );
        for (reason, count) in &summary.left_out {
            println!("  {count}: {reason}");
        }
    }
    println!("{}", folders.extracted().join(source).display());
    Ok(())
}
