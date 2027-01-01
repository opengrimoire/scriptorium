//! A visit to a source for files that are not reports, such as a taxonomy.
//!
//! A person starts a visit with a command. The same lock, waits, rests and pause as for the reports apply, because it
//! is one source. A visit never sends a request again.

use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use scriptorium_protocol::{Seconds, StopReason};

use crate::config::Settings;
use crate::definitions::Definition;
use crate::engine::{Reaction, World};
use crate::files::{Part, write_new};
use crate::folders::Folders;
use crate::http::Client;
use crate::plan::{lacks_room, left_to_wait, since_rest};
use crate::records::Records;
use crate::{Error, Result};

/// What a visit to a source needs. The caller holds the lock of the source.
pub struct Visit<'a, W> {
    /// The clock and the chance.
    pub world: &'a mut W,
    /// The folders.
    pub folders: &'a Folders,
    /// The settings.
    pub settings: &'a Settings,
    /// The records, which know when the source got its last request.
    pub records: &'a mut Records,
    /// The source, with its waits.
    pub definition: &'a Definition,
}

/// The limits of one large file.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Largest file, in bytes.
    pub largest: u64,
    /// Longest time for the request with its answer.
    pub longest: Duration,
}

/// Takes the lock of a source, records the runs that ended without a word, and follows a visit.
///
/// # Errors
///
/// Fails if another process uses the source, or if the visit fails.
pub fn start<W: World>(
    folders: &Folders,
    settings: &Settings,
    definition: &Definition,
    world: &mut W,
    follow: impl FnOnce(&mut Visit<'_, W>) -> Result<()>,
) -> Result<()> {
    let source = definition.id;
    let lock =
        crate::recovery::lock(folders, source)?.ok_or_else(|| Error::Busy(source.to_owned()))?;
    let mut records = Records::open(&folders.records())?;
    crate::recovery::recover_source(folders, &mut records, source, &lock, Timestamp::now())?;
    follow(&mut Visit {
        world,
        folders,
        settings,
        records: &mut records,
        definition,
    })
}

impl<W: World> Visit<'_, W> {
    /// Makes the connection to a site of the source. Nothing is sent yet.
    ///
    /// # Errors
    ///
    /// Fails during the pause after a refusal, or if the source does not name the program.
    pub(crate) fn client(&self, site: &str, certificate: Option<&[u8]>) -> Result<Client> {
        let program = self
            .definition
            .client
            .as_deref()
            .ok_or_else(|| Error::form("the source")("it does not name the program"))?;
        let refusals = self.records.refusals(self.definition.id)?;
        if let Some(until) = self
            .definition
            .pipeline
            .paused_until(&refusals, self.world.now())
        {
            return Err(Error::Paused {
                name: self.definition.id.to_owned(),
                until,
            });
        }
        Client::new(site, program, certificate)
    }

    /// Waits as the source needs, sends one request and records its pace. A refusal is recorded too.
    ///
    /// # Errors
    ///
    /// Fails if the disk is full, before the request, or if the records cannot be used.
    pub(crate) fn ask(&mut self, client: &Client, address: &str) -> Result<Reaction> {
        let (reaction, ()) = self.send(0, || Ok((client.ask(address, None), ())))?;
        Ok(reaction)
    }

    /// Does the same as [`Self::ask`] for a large file, which goes to the disk in pieces. Returns the part of the
    /// file, which gets the name `target` when the caller finishes it.
    ///
    /// # Errors
    ///
    /// Fails before the request if the disk has no room for the largest file, or if `target` exists.
    pub(crate) fn fetch(
        &mut self,
        client: &Client,
        address: &str,
        target: &Path,
        limits: Limits,
    ) -> Result<(Reaction, Part)> {
        self.send(limits.largest, || {
            let mut part = Part::new(target)?;
            let reaction = client.fetch(address, part.file(), limits.largest, limits.longest);
            Ok((reaction, part))
        })
    }

    /// Waits, checks that the disk has room for some bytes, and records the pace around one request.
    fn send<T>(
        &mut self,
        room: u64,
        request: impl FnOnce() -> Result<(Reaction, T)>,
    ) -> Result<(Reaction, T)> {
        let source = self.definition.id;
        let since = self.wait()?;
        if lacks_room(self.folders, self.settings, room) {
            return Err(Error::NotFound("enough free space".to_owned()));
        }
        self.records
            .note_pace(source, self.world.now(), since + 1)?;
        let (reaction, other) = request()?;
        // The next wait counts from the answer.
        self.records
            .note_pace(source, self.world.now(), since + 1)?;
        if let Some(problem) = &reaction.problem
            && problem.reason == StopReason::Refused
        {
            self.records
                .add_refusal(source, self.world.now(), &problem.detail)?;
        }
        Ok((reaction, other))
    }

    /// Keeps an answer that is not the expected file, and returns the error that ends the visit.
    ///
    /// `name` starts the name of the folder of the answer. `detail` says what is wrong.
    pub(crate) fn stop(
        &self,
        name: &str,
        address: &str,
        reaction: &Reaction,
        detail: &str,
    ) -> Error {
        let kept = match self.keep(name, address, reaction) {
            Ok(Some(folder)) => format!("The answer is in {}", folder.display()),
            Ok(None) => "No answer arrived".to_owned(),
            Err(error) => format!("The answer could not be saved: {error}"),
        };
        Error::form("an answer of the site")(format!(
            "{address}: {detail}. {kept}. Nothing else was asked"
        ))
    }

    /// Saves an answer that is not the file, so that a person can see it without another request. Returns its folder.
    fn keep(&self, name: &str, address: &str, reaction: &Reaction) -> Result<Option<PathBuf>> {
        let Some(status) = reaction.status else {
            return Ok(None);
        };
        let folder = self
            .folders
            .unexpected()
            .join(self.definition.id)
            .join(format!("{name}-{}", self.world.now().as_millisecond()));
        let head = format!("{address}\n{status}\n{}", reaction.headers);
        write_new(&folder.join("answer"), &reaction.content, || {
            Ok::<(), Error>(())
        })?;
        write_new(&folder.join("headers.txt"), head.as_bytes(), || {
            Ok::<(), Error>(())
        })?;
        Ok(Some(folder))
    }

    /// Waits until the next request can go out. Returns the requests since the last rest.
    fn wait(&mut self) -> Result<u32> {
        let pipeline = &self.definition.pipeline;
        let pace = self.records.pace(self.definition.id)?;
        let mut since = since_rest(pipeline, pace, self.world.now());
        if let Some(rest) = pipeline.rest.filter(|_| pipeline.rests_before(since, 1)) {
            let millis = self.world.random(rest.wait)?;
            self.world.sleep(Duration::from_millis(u64::from(millis)));
            since = 0;
        }
        let wait = Seconds::millis(self.world.random(pipeline.allowed(pipeline.wait))?);
        let left = left_to_wait(pace, wait, 1, self.world.now());
        self.world.sleep(Duration::from_millis(left));
        Ok(since)
    }
}
