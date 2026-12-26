//! The connection to a collector, on this computer or on another one through SSH.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use scriptorium_protocol::{
    Ask, GREETING, Greeting, HEARTBEAT_SECONDS, Line, Question, VERSION, read_line,
};

use crate::settings::{Place, Settings};

/// Variable that replaces the path of the collector on this computer.
const COLLECTOR_VARIABLE: &str = "SCRIPTORIUM_COLLECTOR";

/// Seconds to wait for another computer.
const CONNECT_SECONDS: u32 = 10;
/// Seconds between two signs of life of SSH, and how many can fail.
const ALIVE_SECONDS: u32 = 10;
const ALIVE_TIMES: u32 = 3;
/// Lines before the greeting that the shell of a server can print.
const NOISE_LINES: usize = 200;
/// Last lines of the errors to keep.
const ERROR_LINES: usize = 6;

/// Why there is no connection.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LinkProblem {
    /// A name of a computer or a path that could mean something else for SSH.
    #[error("{0}")]
    Name(String),
    /// The program did not start, or it ended.
    #[error("{0}")]
    Ended(String),
    /// The two programs have different versions.
    #[error("{theirs}, {}", VERSION)]
    Version {
        /// The one of the collector.
        theirs: u32,
    },
}

/// What arrives from a collector.
#[derive(Debug)]
pub enum Arrival {
    /// The connection works.
    Ready,
    /// A line.
    Line(Line),
    /// The connection ended. Nothing arrives after this.
    Lost(LinkProblem),
}

/// A connection. It ends when it is dropped.
pub struct Connection {
    questions: Sender<Question>,
    child: Arc<Mutex<Child>>,
}

impl Connection {
    /// Starts a collector. What it says arrives in the channel.
    pub fn open(
        place: &Place,
        settings: &Settings,
    ) -> Result<(Self, UnboundedReceiver<Arrival>), LinkProblem> {
        let mut command = command(place, settings)?;
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                LinkProblem::Ended(format!(
                    "{}: {error}",
                    command.get_program().to_string_lossy()
                ))
            })?;
        let missing = || LinkProblem::Ended("the collector has no output".to_owned());
        let input = child.stdin.take().ok_or_else(missing)?;
        let output = child.stdout.take().ok_or_else(missing)?;
        let errors = child.stderr.take().ok_or_else(missing)?;

        let (questions, to_send) = channel();
        let (arrivals, arrived) = unbounded();
        let last_errors = Arc::new(Mutex::new(VecDeque::new()));
        let kept = Arc::clone(&last_errors);
        let listener = thread::spawn(move || keep_errors(BufReader::new(errors), &kept));
        thread::spawn(move || send(input, &to_send));
        thread::spawn(move || {
            let ended = receive(BufReader::new(output), &arrivals);
            // The reason is often the last thing that the program or SSH printed.
            if listener.join().is_err() {
                eprintln!("The errors of the collector were lost.");
            }
            let problem = ended.unwrap_or_else(|| {
                let lines = last_errors.lock().unwrap_or_else(PoisonError::into_inner);
                LinkProblem::Ended(lines.iter().cloned().collect::<Vec<_>>().join("\n"))
            });
            // The app can be gone already.
            let _ = arrivals.unbounded_send(Arrival::Lost(problem));
        });
        Ok((
            Self {
                questions,
                child: Arc::new(Mutex::new(child)),
            },
            arrived,
        ))
    }

    /// Sends a question. If the connection just ended, `Lost` arrives soon.
    pub fn send(&self, question: Question) {
        let _ = self.questions.send(question);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let child = Arc::clone(&self.child);
        // The program can need a moment to end, and the interface must not wait.
        thread::spawn(move || {
            let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
            // An error here only says that it ended already.
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

fn command(place: &Place, settings: &Settings) -> Result<Command, LinkProblem> {
    let mut command = if let Some(host) = &place.host {
        let collector = settings
            .hosts
            .get(host)
            .ok_or_else(|| LinkProblem::Name(host.clone()))?;
        if !is_plain(host) || !is_plain(collector) {
            return Err(LinkProblem::Name(format!("{host} {collector}")));
        }
        let mut command = Command::new("ssh");
        for option in [
            "BatchMode=yes".to_owned(),
            format!("ConnectTimeout={CONNECT_SECONDS}"),
            format!("ServerAliveInterval={ALIVE_SECONDS}"),
            format!("ServerAliveCountMax={ALIVE_TIMES}"),
        ] {
            command.args(["-o", &option]);
        }
        command.args(["-T", "--", host, collector]);
        command
    } else {
        Command::new(local_collector())
    };
    command.arg("serve");
    if place.practice {
        command.arg("--practice");
    }
    without_console(&mut command);
    Ok(command)
}

/// Tells whether a word means only itself, for SSH and for the shell of the other computer.
fn is_plain(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with('-')
        && word
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || "._-@:/".contains(letter))
}

/// The collector of this computer is next to the app.
fn local_collector() -> PathBuf {
    let name = format!("scriptorium-collector{}", std::env::consts::EXE_SUFFIX);
    std::env::var_os(COLLECTOR_VARIABLE)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(std::env::current_exe().ok()?.with_file_name(&name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

#[cfg(windows)]
fn without_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn without_console(_: &mut Command) {}

/// Sends the questions, and a sign of life when there are none.
fn send(mut input: ChildStdin, questions: &Receiver<Question>) {
    loop {
        let question = match questions.recv_timeout(Duration::from_secs(HEARTBEAT_SECONDS)) {
            Ok(question) => question,
            Err(RecvTimeoutError::Timeout) => Question {
                id: 0,
                ask: Ask::Ping,
            },
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if let Err(error) = write(&mut input, &question) {
            eprintln!("A question was not sent: {error}");
            return;
        }
    }
}

fn write(input: &mut ChildStdin, question: &Question) -> io::Result<()> {
    let mut line = serde_json::to_vec(question)?;
    line.push(b'\n');
    input.write_all(&line)?;
    input.flush()
}

/// Reads until the end. Gives a problem only if it knows one that is better than the errors of the program.
fn receive(
    mut output: BufReader<ChildStdout>,
    arrivals: &UnboundedSender<Arrival>,
) -> Option<LinkProblem> {
    let problem = |error: &dyn std::fmt::Display| Some(LinkProblem::Ended(error.to_string()));
    match greeting(&mut output) {
        Ok(Some(greeting)) if greeting.protocol == VERSION => {
            arrivals.unbounded_send(Arrival::Ready).ok()?;
        }
        Ok(Some(greeting)) => {
            return Some(LinkProblem::Version {
                theirs: greeting.protocol,
            });
        }
        Ok(None) => return None,
        Err(error) => return problem(&error),
    }
    loop {
        let line = match read_line(&mut output) {
            Ok(Some(line)) => line,
            Ok(None) => return None,
            Err(error) => return problem(&error),
        };
        match serde_json::from_str(&line) {
            Ok(line) => arrivals.unbounded_send(Arrival::Line(line)).ok()?,
            Err(error) => return problem(&error),
        }
    }
}

/// Finds the greeting after the lines that a shell can print.
fn greeting(output: &mut impl BufRead) -> io::Result<Option<Greeting>> {
    for _ in 0..NOISE_LINES {
        let Some(line) = read_line(output)? else {
            return Ok(None);
        };
        if let Ok(greeting) = serde_json::from_str::<Greeting>(&line)
            && greeting.program == GREETING
        {
            return Ok(Some(greeting));
        }
    }
    Ok(None)
}

fn keep_errors(errors: impl BufRead, kept: &Mutex<VecDeque<String>>) {
    for line in errors.lines() {
        let Ok(line) = line else { return };
        let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.len() == ERROR_LINES {
            kept.pop_front();
        }
        kept.push_back(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_be_an_option_or_a_command() {
        for word in [
            "mini",
            "me@mini.local",
            "/opt/a-b/collector",
            "[".trim_start_matches('['),
        ] {
            assert_eq!(is_plain(word), !word.is_empty(), "{word}");
        }
        for word in ["-oProxyCommand=x", "a b", "a;b", "$(a)", "`a`", "a\nb"] {
            assert!(!is_plain(word), "{word}");
        }
    }

    #[test]
    fn the_greeting_comes_after_the_noise_of_a_shell() {
        let greeting_line = serde_json::to_string(&Greeting {
            program: GREETING.to_owned(),
            protocol: VERSION,
            version: "1".to_owned(),
            practice: false,
        })
        .unwrap();
        let mut output = io::Cursor::new(format!("Welcome\n{{}}\n{greeting_line}\nrest\n"));
        assert!(greeting(&mut output).unwrap().is_some());
        assert_eq!(read_line(&mut output).unwrap().unwrap(), "rest");
        assert!(
            greeting(&mut io::Cursor::new("Welcome\n"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn another_computer_gets_only_plain_words() {
        let place = Place {
            host: Some("mini".to_owned()),
            practice: true,
        };
        let mut settings = Settings::default();
        assert!(command(&place, &settings).is_err());
        settings.add_host("mini");
        let command = command(&place, &settings).unwrap();
        let words: Vec<_> = command
            .get_args()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        assert!(words.contains(&"BatchMode=yes".to_owned()));
        assert_eq!(
            words[words.len() - 5..],
            [
                "--",
                "mini",
                ".local/bin/scriptorium-collector",
                "serve",
                "--practice"
            ]
        );
    }
}
