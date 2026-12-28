//! The runs: the one of now, the old ones, and the log of each.

use std::cmp::Reverse;
use std::rc::Rc;

use gpui::{
    App, Context, Entity, EventEmitter, Hsla, IntoElement, ParentElement, Render, Role,
    SharedString, Styled, Subscription, Task, UniformListScrollHandle, Window, div, prelude::*,
    relative, uniform_list,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use scriptorium_protocol::{
    Ask, Catalog, Check, Command, Entry, Event, FailureKind, Order, Reply, Report, ReportKey, Run,
    RunId, RunState, Source, StopReason, Target,
};

use crate::assets::Icon;
use crate::language::{Language, REPORTS, REQUESTS, Texts, group, language, size, texts};
use crate::live::{Advance, Count, Pause, Place, of_a_run};
use crate::pipelines::{Live, diagram};
use crate::scroll::{Area, Scrollbar};
use crate::store::Store;
use crate::theme::{Theme, theme, u};
use crate::ui::{
    Button, Look, ROW, TOOLTIP_DELAY, TextStyles, in_the_middle, keep_time, sentence, warning,
};

/// Width of the list of runs.
const LIST: f32 = 248.0;
/// Width of the time of an entry.
const CLOCK: f32 = 72.0;
/// Width of the report of an entry.
const TARGET: f32 = 150.0;
/// Most reports that have a mark of their own in the progress. More of them share one bar.
const MARKS: u32 = 40;
/// Shortest mark of the step that stopped a run.
const STOP_MARK: f32 = 4.0;

/// Where the view wants to go.
pub enum RunsEvent {
    /// The person wants to see a report.
    Open(ReportKey),
    /// The person wants to continue a run that stopped.
    Continue(RunId, Order),
}

/// The view.
pub struct RunsView {
    store: Entity<Store>,
    /// The run that the person reads. Without a choice, it is the newest one.
    chosen: Option<RunId>,
    /// The log of that run, with the oldest entry first.
    log: Rc<Vec<Entry>>,
    /// Whose log it is.
    log_of: Option<RunId>,
    log_task: Option<Task<()>>,
    log_failure: Option<FailureKind>,
    telling: Option<Task<()>>,
    tick: Option<Task<()>>,
    list: UniformListScrollHandle,
    rows: UniformListScrollHandle,
    _changes: Subscription,
}

impl EventEmitter<RunsEvent> for RunsView {}

impl RunsView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let changes = cx.observe(&store, |this, _, cx| {
            this.read_log(cx);
            cx.notify();
        });
        let mut view = Self {
            store,
            chosen: None,
            log: Rc::default(),
            log_of: None,
            log_task: None,
            log_failure: None,
            telling: None,
            tick: None,
            list: UniformListScrollHandle::new(),
            rows: UniformListScrollHandle::new(),
            _changes: changes,
        };
        view.read_log(cx);
        view
    }

    /// What scrolls with the keys.
    pub fn areas(&self) -> Vec<Area> {
        vec![Area::of_list(&self.rows), Area::of_list(&self.list)]
    }

    /// Shows a run.
    pub fn choose(&mut self, run: RunId, cx: &mut Context<Self>) {
        self.chosen = Some(run);
        self.read_log(cx);
        cx.notify();
    }

    fn run<'a>(&self, cx: &'a App) -> Option<&'a Run> {
        let store = self.store.read(cx);
        match self.chosen {
            Some(id) => store.run(id),
            None => store.runs().first(),
        }
    }

    /// Asks for the entries that are not here yet.
    fn read_log(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.run(cx).map(|run| run.id) else {
            self.log = Rc::default();
            self.log_of = None;
            return;
        };
        if self.log_of != Some(id) {
            self.log = Rc::default();
            self.log_of = Some(id);
            self.log_failure = None;
            self.rows = UniformListScrollHandle::new();
        }
        let after = self.log.last().map_or(0, |entry| entry.number);
        let answer = self
            .store
            .update(cx, |store, _| store.ask(Ask::Log { run: id, after }));
        self.log_task = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            // The view can be closed already.
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(Reply::Log(new)) => {
                        this.log_failure = None;
                        if !new.is_empty() {
                            Rc::make_mut(&mut this.log).extend(new);
                        }
                    }
                    Ok(_) => this.log_failure = Some(FailureKind::Unknown),
                    Err(failure) => this.log_failure = Some(failure.kind),
                }
                cx.notify();
            });
        }));
    }

    fn tell(&mut self, run: RunId, command: Command, cx: &mut Context<Self>) {
        let answer = self
            .store
            .update(cx, |store, _| store.ask(Ask::Tell { run, command }));
        self.telling = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            // The view can be closed already.
            let _ = this.update(cx, |this, cx| {
                this.telling = None;
                if let Err(failure) = answer {
                    this.log_failure = Some(failure.kind);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// The report of a target that a run saved last. Without it, the first one of the quarter.
fn report_of(catalog: &Catalog, source: &str, target: &Target, log: &[Entry]) -> Option<ReportKey> {
    let place = |report: &Report| {
        log.iter().rposition(|entry| {
            matches!(&entry.event, Event::Saved { checksum, .. }
                if report.checksum.as_ref() == Some(checksum))
        })
    };
    let company = catalog.company(source, &target.company)?;
    let report = company
        .reports_of(target.quarter)
        .min_by_key(|report| Reverse(place(report)))?;
    Some(ReportKey {
        source: source.to_owned(),
        company: company.id.clone(),
        report: report.id.clone(),
    })
}

/// The name of a target, such as `Walmex 2024-Q3`.
fn name_of(catalog: Option<&Catalog>, source: &str, target: &Target) -> String {
    let name = catalog
        .and_then(|catalog| catalog.company(source, &target.company))
        .map_or(target.company.as_str(), |company| company.name.as_str());
    format!("{name} {}", target.quarter)
}

/// The color of a state.
fn tone(state: &RunState, colors: Theme) -> Hsla {
    match state {
        RunState::Requesting | RunState::Waiting { .. } | RunState::Resting { .. } => colors.select,
        RunState::Review => colors.caution,
        RunState::Finished => colors.positive,
        RunState::Stopped { reason } => stop_tone(*reason, colors),
    }
}

/// The color of a stop. An unexpected answer only asks a person to look at it.
fn stop_tone(reason: StopReason, colors: Theme) -> Hsla {
    match reason {
        StopReason::Person => colors.text_2,
        StopReason::Unexpected => colors.caution,
        StopReason::Refused
        | StopReason::Connection
        | StopReason::Disk
        | StopReason::Interrupted => colors.negative,
    }
}

/// Tells whether the run waits before a request.
fn is_waiting(state: &RunState) -> bool {
    matches!(state, RunState::Waiting { .. } | RunState::Resting { .. })
}

fn seconds_between(from: Timestamp, to: Timestamp) -> f64 {
    (to.as_second() - from.as_second()).max(0) as f64
}

impl Render for RunsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme(cx);
        let texts = texts(cx);
        let Some(run) = self.run(cx).cloned() else {
            return in_the_middle([div()
                .text_color(colors.text_2)
                .child(texts.no_runs)
                .into_any_element()]);
        };
        // A stopped run can continue, but not while the source has its pause after a refusal.
        let pause = matches!(run.state, RunState::Stopped { .. })
            .then(|| self.source(&run, cx))
            .flatten()
            .and_then(|source| Pause::of(source, Timestamp::now()));
        if is_waiting(&run.state) || pause.is_some() {
            keep_time(self, |this| &mut this.tick, cx);
        }
        div()
            .size_full()
            .flex()
            .child(self.list(run.id, cx))
            .child(self.detail(&run, pause, cx))
    }
}

/// Parts of the view.
impl RunsView {
    fn list(&self, chosen: RunId, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let runs = self.store.read(cx).runs().clone();
        div()
            .relative()
            .w(u(LIST))
            .flex_none()
            .h_full()
            .border_r_1()
            .border_color(colors.rule)
            .p(u(12.0))
            .child(
                uniform_list(
                    "runs",
                    runs.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|index| Some(this.list_item(runs.get(index)?, chosen, cx)))
                            .collect::<Vec<_>>()
                    }),
                )
                .size_full()
                .track_scroll(&self.list),
            )
            .child(Scrollbar::of_list("runs-bar", &self.list))
    }

    fn list_item(
        &self,
        run: &Run,
        chosen: RunId,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let language = language(cx);
        let id = run.id;
        let selected = id == chosen;
        let source = self.source_name(run, cx);
        div().h(u(56.0)).w_full().child(
            div()
                .id(("run", usize::try_from(id).unwrap_or(0)))
                .role(Role::Tab)
                .aria_label(format!("{source}, {}", texts.run(&run.state)))
                .aria_selected(selected)
                .tab_index(0)
                .h(u(52.0))
                .px(u(8.0))
                .flex()
                .flex_col()
                .justify_center()
                .rounded(u(6.0))
                .border_1()
                .border_color(gpui::transparent_black())
                .when(selected, |item| item.bg(colors.hover))
                .hover(move |style| style.bg(colors.hover))
                .focus_visible(move |style| style.border_color(colors.select))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(id, cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(u(8.0))
                        .body()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(tone(&run.state, colors))
                                .child(texts.run(&run.state)),
                        )
                        .child(div().flex_none().numbers().child(progress(run, texts))),
                )
                .child(
                    div()
                        .note()
                        .numbers()
                        .text_color(colors.text_2)
                        .truncate()
                        .child(language.moment(run.started)),
                ),
        )
    }

    fn source<'a>(&self, run: &Run, cx: &'a App) -> Option<&'a Source> {
        self.store.read(cx).source(&run.plan.order.source)
    }

    fn source_name(&self, run: &Run, cx: &App) -> String {
        self.source(run, cx).map_or_else(
            || run.plan.order.source.clone(),
            |source| language(cx).of(&source.name),
        )
    }

    fn detail(
        &self,
        run: &Run,
        pause: Option<Pause>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let language = language(cx);
        let id = run.id;
        let catalog = self.store.read(cx).catalog().cloned();
        let source = run.plan.order.source.clone();
        let current = run.current.as_ref().filter(|_| !run.state.is_over());
        let review = current
            .filter(|_| run.state == RunState::Review)
            .and_then(|target| report_of(catalog.as_deref()?, &source, target, &self.log));
        let detail = self.log.iter().rev().find_map(|entry| match &entry.event {
            Event::Stopped { detail, .. } => detail.as_deref().map(sentence),
            _ => None,
        });
        let interrupted = run.state
            == RunState::Stopped {
                reason: StopReason::Interrupted,
            };
        let can_continue = matches!(run.state, RunState::Stopped { .. });
        // The detail comes with the log. Its line keeps the place until then, so that the log does not jump.
        let detail_is_late = self.log.is_empty()
            && self.log_failure.is_none()
            && matches!(run.state, RunState::Stopped { reason } if reason != StopReason::Person);
        let count = Count::of(run, &self.log);
        let left = self.time_left(run, &count, cx);
        let current = self.source(run, cx).and_then(|source| {
            let pipeline = of_a_run(&source.pipeline);
            Advance::of(run, &count, &self.log, &pipeline, Timestamp::now())
        });
        let live = self.source(run, cx).map(|source| {
            let live = Live {
                place: Place::of(&self.log, &source.pipeline),
                tone: tone(&run.state, colors),
                laps: count.laps(&run.plan.groups),
            };
            diagram(source, Some(live), cx)
        });
        // A search is for several reports, so its entries have no name.
        let now = self
            .log
            .last()
            .filter(|_| !run.state.is_over())
            .and_then(|entry| entry.target.as_ref())
            .map(|target| name_of(catalog.as_deref(), &source, target));
        let ended = run.ended.unwrap_or_else(Timestamp::now);
        let facts = [
            self.source_name(run, cx),
            language.duration(seconds_between(run.started, ended)),
            language.count(u64::from(run.requests), &REQUESTS),
            size(run.bytes),
        ];
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(8.0))
                    .px(u(20.0))
                    .py(u(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(12.0))
                            .child(
                                div()
                                    .title()
                                    .text_color(tone(&run.state, colors))
                                    .child(texts.run(&run.state)),
                            )
                            .child(div().flex_1())
                            .children(review.map(|key| {
                                Button::new("see", texts.report)
                                    .with_icon(Icon::Page)
                                    .on_press(cx.listener(move |_, _, _, cx| {
                                        cx.emit(RunsEvent::Open(key.clone()));
                                    }))
                            }))
                            .when(run.state == RunState::Review, |bar| {
                                bar.child(
                                    Button::new("accept", texts.accept)
                                        .with_icon(Icon::Check)
                                        .look(Look::Main)
                                        .disabled(self.telling.is_some())
                                        .on_press(cx.listener(move |this, _, _, cx| {
                                            this.tell(id, Command::Accept, cx);
                                        })),
                                )
                            })
                            .when(!run.state.is_over(), |bar| {
                                bar.child(
                                    Button::new("stop", texts.stop)
                                        .with_icon(Icon::Stop)
                                        .disabled(self.telling.is_some())
                                        .on_press(cx.listener(move |this, _, _, cx| {
                                            this.tell(id, Command::Stop, cx);
                                        })),
                                )
                            })
                            .when(can_continue, |bar| {
                                let order = run.plan.order.clone();
                                bar.child(
                                    Button::new("continue", texts.continue_rest)
                                        .with_icon(Icon::Start)
                                        .status(pause.map(|pause| pause.status(texts.paused)))
                                        .on_press(cx.listener(move |_, _, _, cx| {
                                            cx.emit(RunsEvent::Continue(id, order.clone()));
                                        })),
                                )
                            }),
                    )
                    .child(reports(run, &count, current, now, left, language, colors))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(u(16.0))
                            .note()
                            .numbers()
                            .text_color(colors.text_2)
                            .children(facts)
                            .children(
                                run.plan
                                    .order
                                    .continues
                                    .map(|old| format!("{} {old}", texts.continues)),
                            ),
                    )
                    .when(interrupted, |top| {
                        top.child(warning(texts.interrupted_help, cx))
                    })
                    .children(
                        detail
                            .filter(|_| can_continue && !interrupted)
                            .map(|detail| warning(detail, cx)),
                    )
                    .when(detail_is_late && !interrupted, |top| {
                        top.child(warning(" ", cx).invisible())
                    })
                    .children(
                        self.log_failure
                            .map(|kind| warning(texts.failure(kind), cx)),
                    ),
            )
            .children(live.map(|live| div().flex_none().px(u(20.0)).pb(u(8.0)).child(live)))
            .child(self.log(run, cx))
    }

    /// The usual time for the reports that are left, in seconds. A run that is over has none.
    fn time_left(&self, run: &Run, count: &Count, cx: &App) -> Option<f64> {
        let source = self.source(run, cx).filter(|_| !run.state.is_over())?;
        let groups = count.groups_left(&run.plan.groups);
        let estimate = source
            .pipeline
            .estimate(&groups, run.plan.order.wait, source.since_rest);
        (!groups.is_empty()).then_some(estimate.usual)
    }

    /// The log, with the newest entry first.
    fn log(&self, run: &Run, cx: &App) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let entries = self.log.clone();
        let catalog = self.store.read(cx).catalog().cloned();
        let source = self.source(run, cx).cloned();
        let source_id = run.plan.order.source.clone();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .border_t_1()
            .border_color(colors.rule)
            .px(u(20.0))
            .py(u(8.0))
            .child(
                uniform_list("log", entries.len(), move |range, _, cx| {
                    range
                        .filter_map(|index| {
                            let entry = entries.get(entries.len() - 1 - index)?;
                            let target = entry
                                .target
                                .as_ref()
                                .map(|target| name_of(catalog.as_deref(), &source_id, target));
                            Some(line(index, entry, target, source.as_ref(), cx))
                        })
                        .collect::<Vec<_>>()
                })
                .size_full()
                .track_scroll(&self.rows),
            )
            .child(Scrollbar::of_list("log-bar", &self.rows))
    }
}

fn progress(run: &Run, texts: &Texts) -> String {
    format!(
        "{} {} {}",
        group(u64::from(run.saved)),
        texts.of,
        group(u64::from(run.plan.work.reports))
    )
}

/// How many reports the run saved, the one of now, how many are left, and a mark for each one.
fn reports(
    run: &Run,
    count: &Count,
    current: Option<Advance>,
    name: Option<String>,
    time_left: Option<f64>,
    language: Language,
    colors: Theme,
) -> impl IntoElement + use<> {
    let texts = language.texts();
    let ended = count.ended();
    let saved = format!(
        "{} {} {}",
        group(u64::from(count.saved)),
        texts.of,
        language.count(u64::from(count.all), &REPORTS)
    );
    let left = (count.left() > 0).then(|| language.left(u64::from(count.left())));
    let time = time_left.map(|time| format!("≈ {}", language.duration(time)));
    let skipped = (count.skipped > 0)
        .then(|| format!("{}: {}", texts.skipped, group(u64::from(count.skipped))));
    // The numbers are small.
    #[allow(clippy::cast_precision_loss)]
    let one = 1.0 / count.all.max(1) as f32;
    let now = tone(&run.state, colors);
    let filled = |part: f32, color: Hsla| {
        div()
            .flex_none()
            .h_full()
            .w(relative(part))
            .rounded(u(3.0))
            .bg(color)
    };
    // The report of now. What was done before a stop keeps the color of the saved ones.
    let advance = |advance: Advance, of: f32| match advance.stopped {
        None => vec![filled(advance.done * of, now)],
        Some(end) => vec![
            filled(advance.done * of, colors.ink),
            filled((end - advance.done) * of, now).min_w(u(STOP_MARK)),
        ],
    };
    let mark = || {
        div()
            .flex_1()
            .h_full()
            .flex()
            .overflow_hidden()
            .rounded(u(3.0))
            .bg(colors.rule)
    };
    let marks = if count.all <= MARKS {
        (0..count.all)
            .map(|index| match current {
                Some(current) if current.report == index => mark().children(advance(current, 1.0)),
                _ if index < ended => mark().bg(colors.ink),
                _ => mark(),
            })
            .collect()
    } else {
        // In a review, the report of now is one of the saved ones.
        let before = current.map_or(ended, |current| current.report);
        vec![
            mark()
                .child(filled(before as f32 * one, colors.ink))
                .children(
                    current
                        .into_iter()
                        .flat_map(|current| advance(current, one)),
                ),
        ]
    };
    div()
        .flex()
        .flex_col()
        .gap(u(6.0))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(u(16.0))
                .numbers()
                .child(div().flex_none().section().child(saved))
                .children(name.map(|name| div().min_w_0().truncate().body().child(name)))
                .children(skipped.map(|text| div().body().text_color(colors.text_2).child(text)))
                .child(div().flex_1())
                .children(left.map(|text| div().section().child(text)))
                .children(time.map(|text| div().body().text_color(colors.text_2).child(text))),
        )
        .child(
            div()
                .id("progress")
                .role(Role::ProgressIndicator)
                .aria_label(texts.saved)
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(f64::from(count.all))
                .aria_numeric_value(f64::from(count.saved))
                .h(u(6.0))
                .flex()
                .gap(u(3.0))
                .children(marks),
        )
}

/// What an entry says, and its detail.
fn describe(
    entry: &Entry,
    source: Option<&Source>,
    language: Language,
) -> (String, Option<String>) {
    let texts = language.texts();
    let seconds = |millis: u64| {
        // A wait is shorter than what a float can count.
        #[allow(clippy::cast_precision_loss)]
        let millis = millis as f64;
        language.duration(millis / 1000.0)
    };
    match &entry.event {
        Event::Started => (texts.started.to_owned(), None),
        Event::Waited { millis, rest, .. } => {
            let verb = if *rest { texts.rested } else { texts.waited };
            (format!("{verb} {}", seconds(*millis)), None)
        }
        Event::Request { step, address } => {
            let name = source
                .and_then(|source| source.pipeline.steps.get(usize::from(*step)))
                .map_or_else(String::new, |step| language.of(&step.name));
            (format!("{}: {name}", texts.asked), Some(address.clone()))
        }
        Event::Answer {
            status,
            bytes,
            millis,
        } => (
            format!("{} {status}", texts.answered),
            Some(format!("{}, {}", size(*bytes), seconds(*millis))),
        ),
        Event::Saved {
            path,
            bytes,
            checksum: _,
        } => (
            format!("{} {}", texts.saved, size(*bytes)),
            Some(path.clone()),
        ),
        Event::Checked { check } => match check {
            Check::Unread { reason } => (texts.unread.to_owned(), Some(sentence(reason))),
            Check::Done { passed, failed } => (language.checks(*passed, *failed), None),
        },
        Event::Skipped { kind } => (texts.skipped.to_owned(), Some(kind.clone())),
        Event::ReviewAsked => (texts.review_asked.to_owned(), None),
        Event::Accepted => (texts.accepted.to_owned(), None),
        Event::Stopped { reason, detail } => (
            texts.stop_reason(*reason).to_owned(),
            detail.as_deref().map(sentence),
        ),
        Event::Finished => (texts.finished.to_owned(), None),
    }
}

fn line(
    index: usize,
    entry: &Entry,
    target: Option<String>,
    source: Option<&Source>,
    cx: &App,
) -> impl IntoElement + use<> {
    let colors = theme(cx);
    let (text, detail) = describe(entry, source, language(cx));
    let clock = entry
        .at
        .to_zoned(TimeZone::system())
        .strftime("%H:%M:%S")
        .to_string();
    let color = match &entry.event {
        Event::Stopped {
            reason: StopReason::Person,
            ..
        } => colors.text,
        Event::Stopped { reason, .. } => stop_tone(*reason, colors),
        Event::Waited { .. } => colors.text_2,
        Event::Checked {
            check: Check::Unread { .. } | Check::Done { failed: 1.., .. },
        } => colors.caution,
        _ => colors.text,
    };
    let detail = detail.map(SharedString::from);
    let shown = detail.clone();
    div()
        .id(("entry", index))
        .flex()
        .items_center()
        .gap(u(12.0))
        .w_full()
        .h(u(ROW))
        .body()
        .numbers()
        .child(
            div()
                .w(u(CLOCK))
                .flex_none()
                .text_color(colors.text_3)
                .child(clock),
        )
        .child(
            div()
                .w(u(TARGET))
                .flex_none()
                .truncate()
                .text_color(colors.text_2)
                .children(target),
        )
        .child(div().flex_none().text_color(color).child(text))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(colors.text_3)
                .children(detail),
        )
        .when_some(shown, |line, detail| {
            line.tooltip(move |_, cx| crate::ui::tooltip(detail.clone(), cx))
                .tooltip_show_delay(TOOLTIP_DELAY)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::catalog;

    #[test]
    fn the_review_shows_the_version_that_the_run_saved() {
        let mut catalog = catalog();
        let company = &mut catalog.regions[0].companies[0];
        let first = company.reports[1].clone();
        let mut second = first.clone();
        second.id = "second".to_owned();
        second.checksum = Some("of the second".to_owned());
        company.reports.insert(2, second);
        let target = Target {
            company: company.id.clone(),
            quarter: first.quarter,
        };
        let saved = Entry {
            number: 1,
            at: Timestamp::UNIX_EPOCH,
            target: Some(target.clone()),
            event: Event::Saved {
                path: String::new(),
                bytes: 0,
                checksum: "of the second".to_owned(),
            },
        };
        let report = |log: &[Entry]| {
            report_of(&catalog, "first", &target, log)
                .expect("a report")
                .report
        };
        assert_eq!(report(&[saved]), "second");
        assert_eq!(report(&[]), first.id);
    }
}
