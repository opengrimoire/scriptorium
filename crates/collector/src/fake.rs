//! A site on this computer and a clock for the tests, because a test never contacts a source and never waits.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use jiff::Timestamp;
use scriptorium_protocol::Wait;

use crate::Result;
use crate::engine::World;

/// A clock that only moves when somebody waits.
pub struct Clock {
    pub now: Timestamp,
    /// Each wait, in milliseconds.
    pub waits: Vec<u64>,
}

impl Clock {
    pub fn new() -> Self {
        Self {
            now: Timestamp::now(),
            waits: Vec::new(),
        }
    }
}

impl World for Clock {
    fn now(&self) -> Timestamp {
        self.now
    }

    fn sleep(&mut self, time: Duration) {
        self.waits.push(u64::try_from(time.as_millis()).unwrap());
        self.now = self.now.checked_add(time).unwrap();
    }

    fn random(&mut self, wait: Wait) -> Result<u32> {
        Ok(wait.from.as_millis())
    }
}

/// One request, as the site heard it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    pub method: String,
    pub path: String,
    /// Names in small letters.
    pub headers: Vec<(String, String)>,
    pub form: Vec<(String, String)>,
}

impl Heard {
    pub fn header(&self, name: &str) -> Option<&str> {
        find(&self.headers, name)
    }

    pub fn field(&self, name: &str) -> Option<&str> {
        find(&self.form, name)
    }

    fn read(stream: &TcpStream) -> Option<Self> {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let mut first = line.split_whitespace();
        let mut heard = Self {
            method: first.next()?.to_owned(),
            path: first.next()?.to_owned(),
            ..Self::default()
        };
        loop {
            line.clear();
            reader.read_line(&mut line).ok()?;
            let Some((name, value)) = line.trim_end().split_once(':') else {
                break;
            };
            heard
                .headers
                .push((name.to_lowercase(), value.trim().to_owned()));
        }
        let length = heard.header("content-length").unwrap_or("0").parse().ok()?;
        let mut body = vec![0; length];
        reader.read_exact(&mut body).ok()?;
        heard.form = String::from_utf8(body)
            .ok()?
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .map(|(name, value)| (plain(name), plain(value)))
            .collect();
        Some(heard)
    }
}

fn find<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(known, _)| known == name)
        .map(|(_, value)| value.as_str())
}

/// Decodes a part of a form.
fn plain(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'+' => b' ',
            b'%' => {
                let digits = [rest.next().unwrap(), rest.next().unwrap()];
                u8::from_str_radix(str::from_utf8(&digits).unwrap(), 16).unwrap()
            }
            other => other,
        });
    }
    String::from_utf8(bytes).unwrap()
}

/// A site that remembers what it heard.
pub struct Site {
    pub origin: String,
    heard: Arc<Mutex<Vec<Heard>>>,
}

impl Site {
    /// Starts a site. The function gives the whole answer, with its headers.
    pub fn new(mut answer: impl FnMut(&Heard) -> Vec<u8> + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let heard = Arc::new(Mutex::new(Vec::new()));
        let all = heard.clone();
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                if let Some(request) = Heard::read(&stream) {
                    let content = answer(&request);
                    all.lock().unwrap().push(request);
                    // A client can leave before the end.
                    let _ = stream.write_all(&content);
                }
            }
        });
        Self { origin, heard }
    }

    pub fn heard(&self) -> Vec<Heard> {
        self.heard.lock().unwrap().clone()
    }
}

/// Makes a whole answer.
pub fn answer(status: u16, headers: &str, content: &[u8]) -> Vec<u8> {
    let mut all = format!(
        "HTTP/1.1 {status} Any\r\nContent-Length: {}\r\n{headers}\r\n",
        content.len()
    )
    .into_bytes();
    all.extend_from_slice(content);
    all
}
