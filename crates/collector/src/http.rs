//! Sends one request to one site, and returns what came back.
//!
//! One call is one request: it follows no redirect, uses no proxy, keeps no connection for later and never sends
//! anything again. It can only ask its own site.

use std::io::{self, Read, Write};
use std::time::Duration;

use scriptorium_protocol::StopReason;
use ureq::Agent;
use ureq::config::AutoHeaderValue;
use ureq::http::Uri;
use ureq::tls::{Certificate, RootCerts, TlsConfig};
use webpki_root_certs::TLS_SERVER_ROOT_CERTS;

use crate::engine::{Problem, Reaction};
use crate::{Error, Result};

/// Longest time for one request with its answer.
const LONGEST: Duration = Duration::from_secs(180);
/// Longest time to reach the site.
const LONGEST_CONNECTION: Duration = Duration::from_secs(30);
/// Largest answer that is held in memory.
const LARGEST: u64 = 100_000_000;
/// Size of the pieces of a large file.
const PIECE: usize = 64 * 1024;
/// Status of an answer that has what the request wanted.
const GOOD: u16 = 200;
/// Statuses of a site that does not want the request.
const REFUSALS: [u16; 4] = [401, 403, 429, 503];
/// Refusals that can end by themselves: the site blocks us, or it is busy. A site that asks for a login does not
/// change its answer.
const PASSING: [u16; 3] = [403, 429, 503];

/// Header with the wait that a site asks for before the next request.
const ASKED_WAIT: &str = "retry-after";

/// Headers that identify a session. They are never saved.
const PRIVATE_HEADERS: [&str; 2] = ["set-cookie", "set-cookie2"];

/// Reads the seconds of the wait that a site asks for. The other form of this header, a date, is not read.
fn asked_seconds(value: &ureq::http::HeaderValue) -> Option<u64> {
    value.to_str().ok()?.trim().parse().ok()
}

/// Tells whether a status is a refusal that can end by itself, so that one later try has sense.
fn can_pass_later(status: u16) -> bool {
    PASSING.contains(&status)
}

/// The fields of a form, in their order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fields(Vec<(String, String)>);

impl Fields {
    /// Sets a field. A field that exists keeps its place.
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let (name, value) = (name.into(), value.into());
        match self.0.iter_mut().find(|(known, _)| *known == name) {
            Some((_, old)) => *old = value,
            None => self.0.push((name, value)),
        }
    }

    /// Tells whether the form has a field.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// Returns the value of a field.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    /// Returns the fields.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }
}

/// A connection to one site, with the cookies of one session.
#[derive(Debug)]
pub struct Client {
    agent: Agent,
    origin: String,
}

impl Client {
    /// Starts a session without cookies.
    ///
    /// `name` tells the site which program asks. `certificate` is trusted in addition to the usual ones, for a site
    /// that does not send its whole chain.
    ///
    /// # Errors
    ///
    /// Fails if the address of the site is not a safe one, or if the certificate cannot be read.
    pub fn new(site: &str, name: &str, certificate: Option<&[u8]>) -> Result<Self> {
        let origin = origin(site)?;
        let mut trusted: Vec<_> = TLS_SERVER_ROOT_CERTS
            .iter()
            .map(|root| Certificate::from_der(root))
            .collect();
        if let Some(pem) = certificate {
            trusted.push(Certificate::from_pem(pem).map_err(Error::form("a certificate"))?);
        }
        let agent = Agent::config_builder()
            .https_only(!cfg!(test))
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::from(trusted))
                    .build(),
            )
            .proxy(None)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .max_idle_connections(0)
            .max_idle_connections_per_host(0)
            .user_agent(name)
            .accept_encoding(AutoHeaderValue::None)
            .timeout_connect(Some(LONGEST_CONNECTION))
            .timeout_global(Some(LONGEST))
            .build()
            .new_agent();
        Ok(Self { agent, origin })
    }

    /// Sends one request: a form if there is one, or a question without content.
    ///
    /// The answer has a problem if its status is not the usual one. The content that arrived is always there.
    #[must_use]
    pub fn ask(&self, address: &str, form: Option<&Fields>) -> Reaction {
        if let Some(reaction) = self.other_site(address) {
            return reaction;
        }
        let answer = match form {
            Some(form) => self.agent.post(address).send_form(form.iter()),
            None => self.agent.get(address).call(),
        };
        match answer {
            Ok(answer) => receive(answer, None),
            Err(error) => Reaction {
                problem: Some(broken(&error)),
                ..Reaction::default()
            },
        }
    }

    /// Sends one question for a large file. A good answer goes to `file` in pieces, and the reaction has no content.
    ///
    /// `largest` is the largest file in bytes, and `longest` is the longest time for the request with its answer.
    /// The pieces that arrive before a problem stay in `file`.
    #[must_use]
    pub fn fetch(
        &self,
        address: &str,
        file: &mut dyn Write,
        largest: u64,
        longest: Duration,
    ) -> Reaction {
        if let Some(reaction) = self.other_site(address) {
            return reaction;
        }
        let answer = self
            .agent
            .get(address)
            .config()
            .timeout_global(Some(longest))
            .build()
            .call();
        match answer {
            Ok(answer) => receive(answer, Some((file, largest))),
            Err(error) => Reaction {
                problem: Some(broken(&error)),
                ..Reaction::default()
            },
        }
    }

    /// Returns the reaction to an address of another site, to which nothing is sent.
    fn other_site(&self, address: &str) -> Option<Reaction> {
        let is_ours = address
            .strip_prefix(&self.origin)
            .is_some_and(|rest| rest.starts_with('/'));
        (!is_ours).then(|| Reaction {
            problem: Some(Problem {
                reason: StopReason::Unexpected,
                detail: "the address is of another site, so nothing was sent".to_owned(),
            }),
            ..Reaction::default()
        })
    }
}

/// How the content of an answer ended.
enum End {
    Whole,
    /// The connection ended first.
    Cut(io::Error),
    TooLarge,
    /// The file did not take a piece.
    NotWritten(io::Error),
}

/// Reads an answer. The content of a good answer goes to the file, if there is one, and to the reaction if not.
fn receive(
    answer: ureq::http::Response<ureq::Body>,
    file: Option<(&mut dyn Write, u64)>,
) -> Reaction {
    let status = answer.status().as_u16();
    let headers = answer
        .headers()
        .iter()
        .filter(|(name, _)| !PRIVATE_HEADERS.contains(&name.as_str()))
        .map(|(name, value)| format!("{name}: {}\n", String::from_utf8_lossy(value.as_bytes())))
        .collect();
    let asked = answer.headers().get(ASKED_WAIT).map(asked_seconds);
    let mut content = Vec::new();
    let body = answer.into_body().into_reader();
    // What arrives before a cut stays, because it cost a request.
    let end = match file {
        Some((file, largest)) if status == GOOD => pour(body, file, largest),
        _ => match body.take(LARGEST + 1).read_to_end(&mut content) {
            Err(error) => End::Cut(error),
            Ok(_) if content.len() as u64 > LARGEST => End::TooLarge,
            Ok(_) => End::Whole,
        },
    };
    let problem = if REFUSALS.contains(&status) {
        let wait = match asked {
            Some(Some(seconds)) => format!(" and the site asks for a wait of {seconds} seconds"),
            Some(None) => " and the site asks for a wait that is not in seconds".to_owned(),
            None => String::new(),
        };
        Some((StopReason::Refused, format!("the status is {status}{wait}")))
    } else if status != GOOD {
        Some((StopReason::Unexpected, format!("the status is {status}")))
    } else {
        match end {
            End::Whole => None,
            End::Cut(error) => Some((
                StopReason::Connection,
                format!("the answer is not complete: {error}"),
            )),
            End::TooLarge => Some((StopReason::Unexpected, "the answer is too large".to_owned())),
            End::NotWritten(error) => Some((
                StopReason::Disk,
                format!("the answer could not be written: {error}"),
            )),
        }
    };
    Reaction {
        status: Some(status),
        headers,
        content,
        // A wait that cannot be read could be longer than ours, so a person decides.
        passes: matches!(problem, Some((StopReason::Refused, _)))
            && can_pass_later(status)
            && asked != Some(None),
        later: asked.flatten(),
        problem: problem.map(|(reason, detail)| Problem { reason, detail }),
        other: None,
    }
}

/// Moves the content of an answer to a file in pieces, and stops after the largest size.
fn pour(mut body: impl Read, file: &mut dyn Write, largest: u64) -> End {
    let mut piece = vec![0; PIECE];
    let mut size = 0_u64;
    loop {
        let read = match body.read(&mut piece) {
            Ok(0) => return End::Whole,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return End::Cut(error),
        };
        size += read as u64;
        if size > largest {
            return End::TooLarge;
        }
        if let Err(error) = file.write_all(&piece[..read]) {
            return End::NotWritten(error);
        }
    }
}

fn broken(error: &ureq::Error) -> Problem {
    Problem {
        reason: StopReason::Connection,
        detail: error.to_string(),
    }
}

/// Returns the scheme and the host of an address. Tests can only use this computer.
///
/// # Errors
///
/// Fails if the address is not safe.
pub fn origin(site: &str) -> Result<String> {
    let wrong = || Error::form("the address of a site")(format!("{site:?} is not safe"));
    let address: Uri = site.parse().map_err(|_| wrong())?;
    let (Some(scheme), Some(authority)) = (address.scheme_str(), address.authority()) else {
        return Err(wrong());
    };
    let is_safe = if cfg!(test) {
        scheme == "http" && authority.host() == "127.0.0.1"
    } else {
        scheme == "https"
    };
    if !is_safe || authority.as_str().contains('@') {
        return Err(wrong());
    }
    Ok(format!("{scheme}://{authority}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Site, answer};

    fn client(site: &Site) -> Client {
        Client::new(&format!("{}/start", site.origin), "test/1", None).unwrap()
    }

    fn reason(reaction: &Reaction) -> Option<StopReason> {
        reaction.problem.as_ref().map(|problem| problem.reason)
    }

    #[test]
    fn a_request_says_who_asks_and_keeps_the_session() {
        let site = Site::new(|_| answer(200, "Set-Cookie: a=1\r\nX-Kind: b\r\n", b"good"));
        let client = client(&site);
        let page = format!("{}/page", site.origin);
        let mut form = Fields::default();
        form.set("a$b", "1 &é");
        form.set("last", "");
        form.set("a$b", "2 &é");
        let first = client.ask(&page, None);
        assert_eq!((first.status, reason(&first)), (Some(200), None));
        assert_eq!(first.content, b"good");
        assert!(first.headers.contains("x-kind: b\n"), "{}", first.headers);
        assert!(!first.headers.contains("a=1"), "a cookie is not saved");
        assert_eq!(reason(&client.ask(&page, Some(&form))), None);
        let heard = site.heard();
        assert_eq!(heard.len(), 2);
        assert_eq!(
            [&*heard[0].method, heard[0].header("user-agent").unwrap()],
            ["GET", "test/1"]
        );
        assert_eq!(heard[0].header("cookie"), None);
        assert_eq!(heard[0].header("accept-encoding"), None);
        assert_eq!(
            [&*heard[1].method, heard[1].header("cookie").unwrap()],
            ["POST", "a=1"]
        );
        let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        assert_eq!(heard[1].form, [pair("a$b", "2 &é"), pair("last", "")]);
    }

    #[test]
    fn a_bad_answer_is_kept_and_nothing_is_sent_again() {
        let cut = b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhalf".to_vec();
        let elsewhere = answer(302, "Location: /other\r\n", b"half");
        for (content, status, expected) in [
            (answer(403, "", b"half"), 403, StopReason::Refused),
            (answer(429, "", b"half"), 429, StopReason::Refused),
            (answer(503, "", b"half"), 503, StopReason::Refused),
            (answer(500, "", b"half"), 500, StopReason::Unexpected),
            (elsewhere, 302, StopReason::Unexpected),
            (cut, 200, StopReason::Connection),
        ] {
            let site = Site::new(move |_| content.clone());
            let reaction = client(&site).ask(&format!("{}/", site.origin), None);
            assert_eq!(reaction.status, Some(status));
            assert_eq!(reason(&reaction), Some(expected), "{status}");
            assert_eq!(reaction.content, b"half", "{status}");
            assert_eq!(site.heard().len(), 1, "{status}");
        }
        let site = Site::new(|_| Vec::new());
        let reaction = client(&site).ask(&format!("{}/", site.origin), None);
        assert_eq!(reaction.status, None);
        assert_eq!(reason(&reaction), Some(StopReason::Connection));
        assert_eq!(site.heard().len(), 1);
    }

    #[test]
    fn a_refusal_says_if_a_later_try_has_sense_and_the_wait_that_the_site_asks_for() {
        for (status, headers, passes, later) in [
            (403, "", true, None),
            (401, "", false, None),
            (429, "Retry-After: 120\r\n", true, Some(120)),
            // A date could be far away, and the program does not read it.
            (
                503,
                "Retry-After: Fri, 01 Jan 2027 10:00:00 GMT\r\n",
                false,
                None,
            ),
        ] {
            let site = Site::new(move |_| answer(status, headers, b"no"));
            let reaction = client(&site).ask(&format!("{}/", site.origin), None);
            assert_eq!(reason(&reaction), Some(StopReason::Refused), "{status}");
            assert_eq!(
                (reaction.passes, reaction.later),
                (passes, later),
                "{status}"
            );
            let detail = reaction.problem.map(|problem| problem.detail).unwrap();
            assert_eq!(detail.contains("wait"), !headers.is_empty(), "{detail}");
        }
    }

    #[test]
    fn only_its_own_site_gets_a_request() {
        let site = Site::new(|_| answer(200, "", b""));
        let client = client(&site);
        let port = site.origin.rsplit(':').next().unwrap();
        for address in [
            format!("http://localhost:{port}/"),
            format!("{}0/", site.origin),
            format!("{}@example.invalid/", site.origin),
            site.origin.clone(),
            String::new(),
        ] {
            let reaction = client.ask(&address, None);
            assert_eq!(reason(&reaction), Some(StopReason::Unexpected), "{address}");
        }
        assert!(site.heard().is_empty());
        for site in [
            "https://example.com/",
            "ftp://127.0.0.1/",
            "127.0.0.1",
            "http://a@127.0.0.1/",
            "",
        ] {
            assert!(origin(site).is_err(), "{site}");
        }
    }
}
