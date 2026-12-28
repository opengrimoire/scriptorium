//! Answers one app over a pair of pipes, and tells it when something changes.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::Timestamp;
use scriptorium_protocol::{
    Ask, Chunk, Failure, FailureKind, Finding, GREETING, Greeting, HEARTBEAT_SECONDS, Line, Plan,
    Question, Reply, ReportKey, Section, Sections, Table, Text, VERSION, read_line,
};

use crate::config::Settings;
use crate::definitions::sources;
use crate::folders::Folders;
use crate::grimoire::{Grimoire, Stored};
use crate::plan::{full_path, prepare};
use crate::records::Records;
use crate::work::failure;
use crate::xbrl::Instance;
use crate::{Error, Result, catalog, check, cnbv, numbers, practice, recovery, sec, text};

/// Longest time between two looks at the records.
const LOOK: Duration = Duration::from_millis(500);
/// Time between two searches for interrupted runs.
const RECOVERY: Duration = Duration::from_secs(5);
/// Signs of life that the app can miss.
const MISSED: u64 = 4;
/// Size of a part of a document.
const CHUNK: u64 = 1024 * 1024;
/// Answers questions until the app goes away.
///
/// # Errors
///
/// Fails if the records cannot be opened, or if the app cannot be reached.
pub fn serve(
    folders: Folders,
    input: impl Read + Send + 'static,
    mut output: impl Write,
) -> Result<()> {
    say(
        &mut output,
        &Greeting {
            program: GREETING.to_owned(),
            protocol: VERSION,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            practice: folders.is_practice(),
        },
    )?;
    let mut server = Server::new(folders.clone())?;
    thread::spawn(move || {
        if let Err(error) = check_all(&folders) {
            eprintln!("{} {error}", Timestamp::now());
        }
    });
    let (send, questions) = mpsc::channel();
    thread::spawn(move || {
        let mut input = BufReader::new(input);
        // An error means that the app is gone, or that it does not speak this language.
        while let Ok(Some(line)) = read_line(&mut input) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let silence = Duration::from_secs(HEARTBEAT_SECONDS * MISSED);
    let mut heard = Instant::now();
    let mut looked = Instant::now();
    loop {
        match questions.recv_timeout(LOOK) {
            Ok(line) => {
                heard = Instant::now();
                let answer = server.answer(&line);
                say(&mut output, &answer)?;
            }
            Err(RecvTimeoutError::Timeout) if heard.elapsed() < silence => {}
            Err(_) => return Ok(()),
        }
        if looked.elapsed() >= LOOK {
            looked = Instant::now();
            if server.changed()? {
                say(&mut output, &Line::Changed)?;
            }
        }
    }
}

fn say(output: &mut impl Write, line: &impl serde::Serialize) -> Result<()> {
    let mut text = serde_json::to_vec(line).map_err(Error::form("an answer"))?;
    text.push(b'\n');
    output
        .write_all(&text)
        .and_then(|()| output.flush())
        .map_err(Error::form("the connection"))
}

/// Checks the saved reports that have no result of the current rules, for example after an update of this program.
fn check_all(folders: &Folders) -> Result<()> {
    let mut records = Records::open(&folders.records())?;
    for definition in sources(folders.is_practice())? {
        check::renew(folders, &mut records, &definition, None)?;
    }
    Ok(())
}

struct Server {
    folders: Folders,
    settings: Settings,
    records: Records,
    /// Number of the records when the server last looked.
    version: i64,
    recovered: Instant,
    /// The numbers of the last report, because a person looks at several of its sections.
    numbers: Option<(ReportKey, Vec<(Section, Table)>)>,
    /// Runs that this process started. The system forgets them only after someone asks how they ended.
    children: Vec<Child>,
}

impl Server {
    fn new(folders: Folders) -> Result<Self> {
        let settings = Settings::read(&folders.settings())?;
        let mut records = Records::open(&folders.records())?;
        if folders.is_practice() {
            practice::seed(&mut records)?;
        }
        recovery::recover(&folders, &mut records, Timestamp::now())?;
        Ok(Self {
            version: records.version()?,
            folders,
            settings,
            records,
            recovered: Instant::now(),
            numbers: None,
            children: Vec::new(),
        })
    }

    /// Looks for interrupted runs and for changes of other processes.
    fn changed(&mut self) -> Result<bool> {
        let mut changed = false;
        if self.recovered.elapsed() >= RECOVERY {
            self.recovered = Instant::now();
            self.children
                .retain_mut(|child| matches!(child.try_wait(), Ok(None)));
            changed = recovery::recover(&self.folders, &mut self.records, Timestamp::now())? > 0;
        }
        let version = self.records.version()?;
        changed |= version != self.version;
        self.version = version;
        Ok(changed)
    }

    fn answer(&mut self, line: &str) -> Line {
        let (id, reply) = match serde_json::from_str::<Question>(line) {
            Ok(question) => (
                question.id,
                self.reply(question.ask)
                    .unwrap_or_else(|error| Reply::Failed(failure(&error))),
            ),
            Err(error) => (
                0,
                Reply::Failed(Failure {
                    kind: FailureKind::Unknown,
                    detail: error.to_string(),
                }),
            ),
        };
        Line::Answer {
            id,
            reply: Box::new(reply),
        }
    }

    fn reply(&mut self, ask: Ask) -> Result<Reply> {
        let now = Timestamp::now();
        Ok(match ask {
            Ask::Ping => Reply::Done,
            Ask::Catalog => Reply::Catalog(catalog::build(
                &self.folders,
                &self.settings,
                &self.records,
                now,
            )?),
            Ask::Sections { report } => Reply::Sections(self.sections(report)?),
            Ask::Table { report, role } => Reply::Table(
                self.numbers(report)?
                    .iter()
                    .find(|(section, _)| section.role == role)
                    .map(|(_, table)| table.clone())
                    .ok_or_else(|| Error::NotFound(format!("the section {role}")))?,
            ),
            Ask::Text { report, fact } => Reply::Text(self.text(&report, fact)?),
            Ask::Original { report, offset } => {
                Reply::Original(chunk(&self.stored(&report)?, offset)?)
            }
            Ask::Plan { order } => {
                Reply::Plan(prepare(&self.folders, &self.settings, &self.records, order, now)?.plan)
            }
            Ask::Start { plan } => self.start(&plan)?,
            Ask::Tell { run, command } => {
                self.records.tell(run, command, now)?;
                Reply::Done
            }
            Ask::Runs => Reply::Runs(self.records.runs()?),
            Ask::Log { run, after } => Reply::Log(self.records.log(run, after)?),
        })
    }

    fn grimoire(&self) -> Result<Grimoire> {
        self.settings
            .finance_grimoire
            .clone()
            .map(Grimoire::new)
            .ok_or_else(|| Error::NotFound("the folder of Finance Grimoire".to_owned()))
    }

    /// Returns the sections of a report, and where its findings are.
    fn sections(&mut self, report: ReportKey) -> Result<Sections> {
        let found: Vec<Finding> = self
            .records
            .checks(&report.source)?
            .into_iter()
            .find(|checked| checked.report == report.report)
            .map(|checked| checked.findings)
            .unwrap_or_default();
        let tables = self.numbers(report)?;
        Ok(Sections {
            sections: tables.iter().map(|(section, _)| section.clone()).collect(),
            findings: found
                .into_iter()
                .map(|finding| numbers::place(finding, tables))
                .collect(),
        })
    }

    fn numbers(&mut self, report: ReportKey) -> Result<&[(Section, Table)]> {
        if self
            .numbers
            .as_ref()
            .is_none_or(|(known, _)| *known != report)
        {
            let files = self.records.files(&report.source, &report.report)?;
            let tables = if report.source == sec::SOURCE && !files.is_empty() {
                let paths: Vec<_> = files
                    .iter()
                    .map(|file| full_path(&self.folders, &file.path))
                    .collect();
                sec::report::read(&paths)?
            } else if report.source == sec::SOURCE {
                let grimoire = self.grimoire()?;
                // The name comes from outside, so it must be one of the known reports.
                grimoire.stored(&report.company, &report.report)?;
                match grimoire.rows(&report.report) {
                    Ok((facts, lines)) => numbers::read_report(&facts, &lines)?,
                    // The filing is here, but nothing was extracted from it.
                    Err(Error::NotFound(_)) => Vec::new(),
                    Err(error) => return Err(error),
                }
            } else if report.source == cnbv::SOURCE {
                let path = self.stored(&report)?.path;
                let content = fs::read(&path).map_err(Error::at(&path))?;
                cnbv::report::read(&self.folders, &content)?
            } else if report.source == practice::SOURCE {
                let path = self.stored(&report)?.path;
                practice::tables(&fs::read(&path).map_err(Error::at(&path))?)?
            } else {
                Vec::new()
            };
            self.numbers = Some((report, tables));
        }
        Ok(self
            .numbers
            .as_ref()
            .map_or(&[], |(_, tables)| tables.as_slice()))
    }

    /// Reads a whole text from the saved file.
    fn text(&self, report: &ReportKey, fact: usize) -> Result<Text> {
        let content = || -> Result<Vec<u8>> {
            let path = self.stored(report)?.path;
            fs::read(&path).map_err(Error::at(&path))
        };
        let instance = if report.source == sec::SOURCE {
            let files: Vec<_> = self
                .records
                .files(&report.source, &report.report)?
                .iter()
                .map(|file| full_path(&self.folders, &file.path))
                .collect();
            sec::report::instance(&files)?
        } else if report.source == cnbv::SOURCE {
            Some(Instance::from_zip(&content()?)?)
        } else if report.source == practice::SOURCE {
            Some(practice::read(&content()?)?)
        } else {
            None
        };
        instance
            .and_then(|instance| instance.facts.into_iter().nth(fact)?.value)
            .map(|value| text::read(&value))
            .ok_or_else(|| Error::NotFound(format!("the text {fact}")))
    }

    fn stored(&self, key: &ReportKey) -> Result<Stored> {
        let original = self
            .records
            .originals(&key.source)?
            .into_iter()
            .find(|original| original.report == key.report);
        let original = match original {
            Some(original) => original,
            // Finance Grimoire has the other reports of this source.
            None if key.source == sec::SOURCE => {
                return self.grimoire()?.stored(&key.company, &key.report);
            }
            None => return Err(Error::NotFound(format!("the report {}", key.report))),
        };
        Ok(Stored {
            name: original
                .path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned(),
            path: full_path(&self.folders, &original.path),
            checksum: original.checksum,
        })
    }

    /// Starts the process of a run, and passes on its first line. That process checks the plan again.
    fn start(&mut self, plan: &Plan) -> Result<Reply> {
        let program = std::env::current_exe().map_err(Error::form("this program"))?;
        let errors = self.folders.worker_errors();
        if let Some(folder) = errors.parent() {
            fs::create_dir_all(folder).map_err(Error::at(folder))?;
        }
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&errors)
            .map_err(Error::at(&errors))?;
        let mut process = Process::new(&program);
        process
            .arg("work")
            .args(self.folders.is_practice().then_some("--practice"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log);
        detach(&mut process);
        let mut child = process.spawn().map_err(Error::at(&program))?;
        let text = serde_json::to_vec(plan).map_err(Error::form("the plan"))?;
        if let Some(mut input) = child.stdin.take() {
            input.write_all(&text).map_err(Error::form("the run"))?;
        }
        let mut line = String::new();
        if let Some(output) = child.stdout.take() {
            BufReader::new(output)
                .read_line(&mut line)
                .map_err(Error::form("the run"))?;
        }
        self.children.push(child);
        serde_json::from_str(&line).map_err(Error::form("the run"))
    }
}

/// Lets the run live when the connection ends.
#[cfg(unix)]
fn detach(process: &mut Process) {
    use std::os::unix::process::CommandExt;
    process.process_group(0);
}

/// Lets the run live when the app ends, without a window of its own.
#[cfg(windows)]
fn detach(process: &mut Process) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    process.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

fn chunk(stored: &Stored, offset: u64) -> Result<Chunk> {
    let path = &stored.path;
    let mut file = File::open(path).map_err(Error::at(path))?;
    let size = file.metadata().map_err(Error::at(path))?.len();
    file.seek(SeekFrom::Start(offset.min(size)))
        .map_err(Error::at(path))?;
    let mut bytes = Vec::new();
    file.take(CHUNK)
        .read_to_end(&mut bytes)
        .map_err(Error::at(path))?;
    Ok(Chunk {
        name: stored.name.clone(),
        offset,
        size,
        checksum: stored.checksum.clone(),
        data: STANDARD.encode(bytes),
    })
}
