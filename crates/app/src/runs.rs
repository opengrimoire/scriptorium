//! The runs: the one of now, the old ones, and the log of each.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Context, Entity, EventEmitter, Hsla, IntoElement, ParentElement, Render, Role,
    SharedString, Styled, Subscription, Task, UniformListScrollHandle, Window, div, prelude::*,
    relative, uniform_list,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use scriptorium_protocol::{
    Ask, Catalog, Command, Entry, Event, FailureKind, Reply, ReportKey, Run, RunId, RunState,
    Source, StopReason, Target,
};

use crate::assets::Icon;
use crate::language::{Language, REQUESTS, Texts, group, language, size, texts};
use crate::plan::{PlanEvent, PlanView};
use crate::scroll::{Scroll, Scrollbar};
use crate::store::Store;
use crate::theme::{Theme, theme, u};
use crate::ui::{Button, Look, PANEL, ROW, TOOLTIP_DELAY, TextStyles, in_the_middle, warning};

/// Width of the list of runs.
const LIST: f32 = 248.0;
/// Width of the time of an entry.
const CLOCK: f32 = 72.0;
/// Width of the report of an entry.
const TARGET: f32 = 150.0;
/// Time between two looks at the clock while a run waits.
const TICK: Duration = Duration::from_secs(1);

/// Where the view wants to go.
pub enum RunsEvent {
    /// The person wants to see a report.
    Open(ReportKey),
}

/// The view.
pub struct RunsView {
    store: Entity<Store>,
    plan: Entity<PlanView>,
    /// The run that the person reads. Without a choice, it is the newest one.
    chosen: Option<RunId>,
    /// The log of that run, with the oldest entry first.
    log: Rc<Vec<Entry>>,
    /// Whose log it is.
    log_of: Option<RunId>,
    log_task: Option<Task<()>>,
    log_failure: Option<FailureKind>,
    /// The person wants to continue the run.
    continues: bool,
    telling: Option<Task<()>>,
    tick: Option<Task<()>>,
    list: UniformListScrollHandle,
    rows: UniformListScrollHandle,
    _changes: [Subscription; 2],
}

impl EventEmitter<RunsEvent> for RunsView {}

impl RunsView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let plan = cx.new(|cx| PlanView::new(store.clone(), cx));
        let changes = [
            cx.observe(&store, |this, _, cx| {
                this.read_log(cx);
                cx.notify();
            }),
            cx.subscribe(&plan, |this, _, event, cx| match event {
                PlanEvent::Started(run) => this.choose(*run, cx),
            }),
        ];
        let mut view = Self {
            store,
            plan,
            chosen: None,
            log: Rc::default(),
            log_of: None,
            log_task: None,
            log_failure: None,
            continues: false,
            telling: None,
            tick: None,
            list: UniformListScrollHandle::new(),
            rows: UniformListScrollHandle::new(),
            _changes: changes,
        };
        view.read_log(cx);
        view
    }

    /// Shows a run.
    pub fn choose(&mut self, run: RunId, cx: &mut Context<Self>) {
        self.chosen = Some(run);
        self.continues = false;
        self.read_log(cx);
        cx.notify();
    }

    /// Closes the plan. Returns false if there was none.
    pub fn go_back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.plan.update(cx, PlanView::go_back) {
            return true;
        }
        let had = std::mem::take(&mut self.continues);
        cx.notify();
        had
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

    /// Looks at the clock again soon, because a countdown is visible.
    fn keep_time(&mut self, cx: &mut Context<Self>) {
        if self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TICK).await;
                // The view can be closed already.
                let _ = this.update(cx, |this, cx| {
                    this.tick = None;
                    cx.notify();
                });
            }));
        }
    }
}

/// The report of a target, if it is here.
fn report_of(catalog: &Catalog, source: &str, target: &Target) -> Option<ReportKey> {
    let company = catalog
        .regions
        .iter()
        .filter(|region| region.source == source)
        .flat_map(|region| &region.companies)
        .find(|company| company.id == target.company)?;
    let report = company.reports_of(target.quarter).next()?;
    Some(ReportKey {
        source: source.to_owned(),
        company: company.id.clone(),
        report: report.id.clone(),
    })
}

/// The name of a target, such as `Walmex 2024-Q3`.
fn name_of(catalog: Option<&Catalog>, source: &str, target: &Target) -> String {
    let name = catalog
        .into_iter()
        .flat_map(|catalog| &catalog.regions)
        .filter(|region| region.source == source)
        .flat_map(|region| &region.companies)
        .find(|company| company.id == target.company)
        .map_or(target.company.as_str(), |company| company.name.as_str());
    format!("{name} {}", target.quarter)
}

/// The color of a state.
fn tone(state: &RunState, colors: Theme) -> Hsla {
    match state {
        RunState::Requesting | RunState::Waiting { .. } | RunState::Resting { .. } => colors.select,
        RunState::Review => colors.caution,
        RunState::Finished => colors.positive,
        RunState::Stopped {
            reason: StopReason::Person,
        } => colors.text_2,
        RunState::Stopped { .. } => colors.negative,
    }
}

/// When the run asks again.
fn until(state: &RunState) -> Option<Timestamp> {
    match state {
        RunState::Waiting { until } | RunState::Resting { until } => Some(*until),
        RunState::Requesting | RunState::Review | RunState::Stopped { .. } | RunState::Finished => {
            None
        }
    }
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
        if until(&run.state).is_some() {
            self.keep_time(cx);
        }
        div()
            .size_full()
            .flex()
            .child(self.list(run.id, cx))
            .child(self.detail(&run, cx))
            .when(self.continues, |view| {
                view.child(
                    Scroll::new(
                        "continue-scroll",
                        div()
                            .id("continue-panel")
                            .px(u(20.0))
                            .py(u(12.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .pb(u(8.0))
                                    .child(div().section().child(texts.continue_rest))
                                    .child(
                                        Button::icon("close-continue", Icon::Close, texts.close)
                                            .on_press(cx.listener(|this, _, _, cx| {
                                                this.go_back(cx);
                                            })),
                                    ),
                            )
                            .child(self.plan.clone()),
                    )
                    .w(u(PANEL))
                    .flex_none()
                    .h_full()
                    .border_l_1()
                    .border_color(colors.rule),
                )
            })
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

    fn detail(&self, run: &Run, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let language = language(cx);
        let id = run.id;
        let catalog = self.store.read(cx).catalog().cloned();
        let source = run.plan.order.source.clone();
        let current = run.current.as_ref().filter(|_| !run.state.is_over());
        let review = current
            .filter(|_| run.state == RunState::Review)
            .and_then(|target| report_of(catalog.as_deref()?, &source, target));
        let detail = self.log.iter().rev().find_map(|entry| match &entry.event {
            Event::Stopped { detail, .. } => detail.clone(),
            _ => None,
        });
        let interrupted = run.state
            == RunState::Stopped {
                reason: StopReason::Interrupted,
            };
        let can_continue = matches!(run.state, RunState::Stopped { .. });
        let countdown = until(&run.state)
            .map(|until| language.duration(seconds_between(Timestamp::now(), until)));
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
                            .children(countdown.map(|time| div().title().numbers().child(time)))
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
                            .when(can_continue && !self.continues, |bar| {
                                let order = run.plan.order.clone();
                                bar.child(
                                    Button::new("continue", texts.continue_rest)
                                        .with_icon(Icon::Start)
                                        .on_press(cx.listener(move |this, _, _, cx| {
                                            this.continues = true;
                                            this.plan.update(cx, |plan, cx| {
                                                plan.continue_run(id, &order, cx);
                                            });
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .child(bar(run, texts, colors))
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
                                current.map(|target| name_of(catalog.as_deref(), &source, target)),
                            )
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
                    .children(
                        self.log_failure
                            .map(|kind| warning(texts.failure(kind), cx)),
                    ),
            )
            .child(self.log(run, cx))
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

/// How many reports the run saved.
fn bar(run: &Run, texts: &Texts, colors: Theme) -> impl IntoElement + use<> {
    let total = run.plan.work.reports.max(1);
    // The numbers are small.
    #[allow(clippy::cast_precision_loss)]
    let part = (run.saved as f32 / total as f32).min(1.0);
    div()
        .flex()
        .items_center()
        .gap(u(12.0))
        .body()
        .child(
            div()
                .id("progress")
                .role(Role::ProgressIndicator)
                .aria_label(texts.saved)
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(f64::from(total))
                .aria_numeric_value(f64::from(run.saved))
                .flex_1()
                .h(u(6.0))
                .rounded(u(3.0))
                .bg(colors.rule)
                .child(
                    div()
                        .h_full()
                        .w(relative(part))
                        .rounded(u(3.0))
                        .bg(colors.ink),
                ),
        )
        .child(div().flex_none().numbers().child(progress(run, texts)))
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
        Event::Waited { millis, rest } => {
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
        Event::ReviewAsked => (texts.review_asked.to_owned(), None),
        Event::Accepted => (texts.accepted.to_owned(), None),
        Event::Stopped { reason, detail } => {
            (texts.stop_reason(*reason).to_owned(), detail.clone())
        }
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
        Event::Stopped { .. } => colors.negative,
        Event::Waited { .. } => colors.text_2,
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
