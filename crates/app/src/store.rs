//! What the app knows now: the connection, the catalog and the runs. Only this module changes them.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt;
use futures::channel::oneshot;
use gpui::{Context, EventEmitter, Task};
use scriptorium_protocol::{
    Ask, Catalog, Failure, FailureKind, Line, Question, Reply, Run, RunId, Source,
};

use crate::client::{Arrival, Connection, LinkProblem};
use crate::notices::{Notice, notices};
use crate::settings::{Place, Settings, SettingsFile};

/// Waits before the app looks for a collector again, in seconds. The last one repeats.
const RETRY_SECONDS: [u64; 4] = [2, 5, 15, 30];

/// State of the connection.
#[derive(Clone, Debug)]
pub enum Link {
    /// The app looks for the collector.
    Connecting,
    /// It answers.
    Ready,
    /// It does not. The app looks for it again by itself.
    Lost,
}

/// Something that the person must know.
pub enum StoreEvent {
    /// A run ended, or it waits for the person.
    Notice(Notice),
}

/// The data of the app.
pub struct Store {
    settings: Settings,
    file: Option<SettingsFile>,
    link: Link,
    /// Why the last connection ended or did not start.
    trouble: Option<LinkProblem>,
    connection: Option<Connection>,
    /// Failed connections in a row.
    failures: usize,
    questions: u64,
    waiting: HashMap<u64, oneshot::Sender<Reply>>,
    catalog: Option<Rc<Catalog>>,
    runs: Rc<Vec<Run>>,
    /// Reads what arrives, or waits to connect again.
    link_task: Option<Task<()>>,
    refresh_task: Option<Task<()>>,
    /// Something changed while a refresh was on its way.
    stale: bool,
}

impl EventEmitter<StoreEvent> for Store {}

/// The answer to a question, or why there is none.
pub type Answer = Result<Reply, Failure>;

impl Store {
    /// Starts to connect.
    pub fn new(settings: Settings, file: Option<SettingsFile>, cx: &mut Context<Self>) -> Self {
        let mut store = Self {
            settings,
            file,
            link: Link::Connecting,
            trouble: None,
            connection: None,
            failures: 0,
            questions: 0,
            waiting: HashMap::new(),
            catalog: None,
            runs: Rc::default(),
            link_task: None,
            refresh_task: None,
            stale: false,
        };
        store.connect(cx);
        store
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn link(&self) -> &Link {
        &self.link
    }

    pub fn catalog(&self) -> Option<&Rc<Catalog>> {
        self.catalog.as_ref()
    }

    /// Why there is no connection. It stays while the app tries again, until the collector answers.
    pub fn trouble(&self) -> Option<&LinkProblem> {
        self.trouble.as_ref()
    }

    pub fn source(&self, id: &str) -> Option<&Source> {
        self.catalog
            .as_ref()?
            .sources
            .iter()
            .find(|source| source.id == id)
    }

    pub fn runs(&self) -> &Rc<Vec<Run>> {
        &self.runs
    }

    pub fn run(&self, id: RunId) -> Option<&Run> {
        self.runs.iter().find(|run| run.id == id)
    }

    /// Changes the settings and writes them.
    pub fn change_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let old = self.settings.clone();
        change(&mut self.settings);
        if old == self.settings {
            return;
        }
        if let Some(file) = &self.file
            && let Err(error) = file.save(&self.settings)
        {
            eprintln!("The settings were not saved: {error}");
        }
        cx.notify();
    }

    /// Goes to the data of another place.
    pub fn go_to(&mut self, place: Place, cx: &mut Context<Self>) {
        if self.settings.place == place {
            return;
        }
        self.change_settings(|settings| settings.place = place, cx);
        self.catalog = None;
        self.trouble = None;
        self.runs = Rc::default();
        self.failures = 0;
        self.connect(cx);
    }

    /// Asks the collector. The answer is a failure if the connection ends before it.
    pub fn ask(&mut self, ask: Ask) -> impl Future<Output = Answer> + use<> {
        let (sender, answer) = oneshot::channel();
        if let (Link::Ready, Some(connection)) = (&self.link, &self.connection) {
            self.questions += 1;
            self.waiting.insert(self.questions, sender);
            connection.send(Question {
                id: self.questions,
                ask,
            });
        }
        async move {
            match answer.await {
                Ok(Reply::Failed(failure)) => Err(failure),
                Ok(reply) => Ok(reply),
                Err(oneshot::Canceled) => Err(Failure {
                    kind: FailureKind::Internal,
                    detail: String::new(),
                }),
            }
        }
    }

    /// Looks for the collector now.
    pub fn connect(&mut self, cx: &mut Context<Self>) {
        self.link = Link::Connecting;
        self.waiting.clear();
        self.refresh_task = None;
        self.stale = false;
        self.connection = None;
        match Connection::open(&self.settings.place, &self.settings) {
            Ok((connection, mut arrived)) => {
                self.connection = Some(connection);
                self.link_task = Some(cx.spawn(async move |this, cx| {
                    while let Some(arrival) = arrived.next().await {
                        if this
                            .update(cx, |this, cx| this.arrive(arrival, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                }));
            }
            Err(problem) => self.lose(problem, cx),
        }
        cx.notify();
    }

    fn arrive(&mut self, arrival: Arrival, cx: &mut Context<Self>) {
        match arrival {
            Arrival::Ready => {
                self.link = Link::Ready;
                self.trouble = None;
                self.failures = 0;
                self.refresh(cx);
                cx.notify();
            }
            Arrival::Line(Line::Changed) => self.refresh(cx),
            Arrival::Line(Line::Answer { id, reply }) => {
                if let Some(waiting) = self.waiting.remove(&id) {
                    // Nobody waits for it when the person left the view.
                    let _ = waiting.send(*reply);
                }
            }
            Arrival::Lost(problem) => self.lose(problem, cx),
        }
    }

    fn lose(&mut self, problem: LinkProblem, cx: &mut Context<Self>) {
        // The questions without an answer end here, and each view shows it.
        self.waiting.clear();
        self.connection = None;
        self.refresh_task = None;
        self.trouble = Some(problem);
        self.link = Link::Lost;
        let wait = RETRY_SECONDS[self.failures.min(RETRY_SECONDS.len() - 1)];
        self.failures += 1;
        self.link_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(wait))
                .await;
            // The app can be closed already.
            let _ = this.update(cx, |this, cx| this.connect(cx));
        }));
        cx.notify();
    }

    /// Asks for the catalog and the runs again. Changes in the meantime need only one more time.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refresh_task.is_some() {
            self.stale = true;
            return;
        }
        let runs = self.ask(Ask::Runs);
        let catalog = self.ask(Ask::Catalog);
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let answers = (runs.await, catalog.await);
            // The app can be closed already.
            let _ = this.update(cx, |this, cx| {
                this.refresh_task = None;
                for answer in [answers.0, answers.1] {
                    match answer {
                        Ok(Reply::Runs(runs)) => this.set_runs(runs, cx),
                        Ok(Reply::Catalog(catalog)) => {
                            if this.catalog.as_deref() != Some(&catalog) {
                                this.catalog = Some(Rc::new(catalog));
                            }
                        }
                        Ok(_) => eprintln!("The collector answered something else."),
                        Err(failure) => eprintln!("No answer: {}", failure.detail),
                    }
                }
                cx.notify();
                if std::mem::take(&mut this.stale) {
                    this.refresh(cx);
                }
            });
        }));
    }

    fn set_runs(&mut self, runs: Vec<Run>, cx: &mut Context<Self>) {
        let key = self.settings.place.key();
        let (found, seen) = notices(self.settings.seen.get(&key), &self.runs, &runs);
        self.runs = Rc::new(runs);
        self.change_settings(
            |settings| {
                settings.seen.insert(key, seen);
            },
            cx,
        );
        for notice in found {
            cx.emit(StoreEvent::Notice(notice));
        }
    }
}
