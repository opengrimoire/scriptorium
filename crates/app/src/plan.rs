//! A plan before it runs: what it gets, how long it takes, and the question before it starts.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, IntoElement, ParentElement, Render, Role,
    Styled, Subscription, Task, Window, div, prelude::*,
};
use jiff::Timestamp;
use scriptorium_protocol::{
    Ask, Blocked, Failure, FailureKind, Order, Plan, Practice, Reply, RunId, ScriptState, Seconds,
    Source, Target, Wait,
};

use crate::assets::Icon;
use crate::language::{group, language, size, texts};
use crate::live::Pause;
use crate::store::Store;
use crate::theme::{theme, u};
use crate::ui::{Button, Look, TextStyles, checkbox, fact, help, icon, keep_time, warning};

/// Seconds that one press of a stepper changes, for a source with long waits.
const LONG_STEP: u32 = 5;
/// The same for a source with short waits.
const SHORT_STEP: u32 = 1;
/// From this shortest wait on, a source has long waits.
const LONG_WAIT: Seconds = Seconds::whole(10);
/// Longest wait that the person can choose.
const LONGEST_WAIT: Seconds = Seconds::whole(600);

/// What happened with the plan.
#[derive(Clone, Copy, Debug)]
pub enum PlanEvent {
    /// The run started.
    Started(RunId),
}

/// Where the plan is on its way to a run.
enum Stage {
    /// There is nothing to plan.
    Empty,
    /// The collector makes the plan. The last one stays visible, so that nothing jumps.
    Asking { last: Option<Plan>, _task: Task<()> },
    /// There is a plan.
    Ready(Plan),
    /// The person decides. `understood` is the mark that a real source needs.
    Confirming { plan: Plan, understood: bool },
    /// The collector starts it.
    Starting { plan: Plan, _task: Task<()> },
    /// It did not work.
    Failed(Failure),
}

/// The view.
pub struct PlanView {
    store: Entity<Store>,
    order: Option<Order>,
    stage: Stage,
    /// Why the last start did not work.
    refused: Option<FailureKind>,
    /// Draws the view again while a countdown is visible.
    tick: Option<Task<()>>,
    /// The keys stay here when a control disappears.
    focus: FocusHandle,
    _changes: Subscription,
}

impl EventEmitter<PlanEvent> for PlanView {}

impl PlanView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        // New data or a new connection can change the plan, but never one that the person reads right now.
        let changes = cx.observe(&store, |this, _, cx| {
            if matches!(this.stage, Stage::Ready(_) | Stage::Failed(_)) {
                this.ask(cx);
            }
        });
        Self {
            store,
            order: None,
            stage: Stage::Empty,
            refused: None,
            tick: None,
            focus: cx.focus_handle(),
            _changes: changes,
        }
    }

    /// Plans other work. Without a source there is nothing to plan.
    pub fn set_targets(
        &mut self,
        source: Option<String>,
        targets: Vec<Target>,
        continues: Option<&Order>,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = source else {
            self.order = None;
            self.stage = Stage::Empty;
            cx.notify();
            return;
        };
        let store = self.store.read(cx);
        let practice = store.settings().place.practice;
        let usual = store.source(&source).map(|source| source.pipeline.wait);
        let old = continues.or_else(|| self.order.as_ref().filter(|order| order.source == source));
        let Some(wait) = old.map(|order| order.wait).or(usual) else {
            self.order = None;
            self.stage = Stage::Empty;
            return;
        };
        let order = Order {
            wait,
            review: old.is_none_or(|order| order.review),
            later_versions: old.is_some_and(|order| order.later_versions),
            // Only a run that continues has searches, because the map cannot ask for one.
            finds: continues
                .map(|order| order.finds.clone())
                .unwrap_or_default(),
            // A practice of a problem continues without it.
            practice: practice.then(|| {
                old.filter(|_| continues.is_none())
                    .and_then(|order| order.practice)
                    .unwrap_or_default()
            }),
            continues: None,
            source,
            targets,
        };
        if self.order.as_ref() == Some(&order) && !matches!(self.stage, Stage::Empty) {
            return;
        }
        self.order = Some(order);
        self.refused = None;
        self.ask(cx);
    }

    /// Marks the plan as the rest of a run that stopped.
    pub fn continue_run(&mut self, run: RunId, order: &Order, cx: &mut Context<Self>) {
        self.set_targets(
            Some(order.source.clone()),
            order.targets.clone(),
            Some(order),
            cx,
        );
        if let Some(order) = &mut self.order {
            order.continues = Some(run);
        }
        self.ask(cx);
    }

    /// Returns true if there is nothing to plan.
    pub fn is_empty(&self) -> bool {
        self.order.is_none()
    }

    /// The identifiers of the reports that a run would get.
    pub fn reports(&self) -> &[String] {
        self.plan().map_or(&[], |plan| &plan.reports)
    }

    /// Returns true if the person decides about a start, or if it is on its way.
    pub fn is_deciding(&self) -> bool {
        matches!(
            self.stage,
            Stage::Confirming { .. } | Stage::Starting { .. }
        )
    }

    /// Closes the question. Returns false if there was none.
    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !matches!(self.stage, Stage::Confirming { .. }) {
            return false;
        }
        if let Stage::Confirming { plan, .. } = std::mem::replace(&mut self.stage, Stage::Empty) {
            self.stage = Stage::Ready(plan);
        }
        window.focus(&self.focus, cx);
        cx.notify();
        true
    }

    /// The last plan, also while a new one is on its way.
    fn plan(&self) -> Option<&Plan> {
        match &self.stage {
            Stage::Ready(plan) | Stage::Confirming { plan, .. } | Stage::Starting { plan, .. } => {
                Some(plan)
            }
            Stage::Asking { last, .. } => last.as_ref(),
            Stage::Empty | Stage::Failed(_) => None,
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Order), cx: &mut Context<Self>) {
        if let Some(order) = &mut self.order {
            change(order);
            self.refused = None;
            self.ask(cx);
        }
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let Some(order) = self.order.clone() else {
            self.stage = Stage::Empty;
            return;
        };
        let last = self.plan().cloned();
        let answer = self
            .store
            .update(cx, |store, _| store.ask(Ask::Plan { order }));
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            // The view can be closed already.
            let _ = this.update(cx, |this, cx| {
                this.stage = match answer {
                    Ok(Reply::Plan(plan)) => Stage::Ready(plan),
                    Ok(_) => Stage::Failed(other_answer()),
                    Err(failure) => Stage::Failed(failure),
                };
                cx.notify();
            });
        });
        self.stage = Stage::Asking { last, _task: task };
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stage = match std::mem::replace(&mut self.stage, Stage::Empty) {
            Stage::Ready(plan) => Stage::Confirming {
                plan,
                understood: false,
            },
            other => other,
        };
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Stage::Confirming { plan, understood } =
            std::mem::replace(&mut self.stage, Stage::Empty)
        else {
            return;
        };
        if !understood && plan.order.practice.is_none() {
            self.stage = Stage::Confirming { plan, understood };
            return;
        }
        let ask = Ask::Start {
            plan: Box::new(plan.clone()),
        };
        let answer = self.store.update(cx, |store, _| store.ask(ask));
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            // The view can be closed already.
            let _ = this.update(cx, |this, cx| {
                let failure = match answer {
                    Ok(Reply::Started(run)) => {
                        this.stage = Stage::Empty;
                        this.order = None;
                        cx.emit(PlanEvent::Started(run));
                        cx.notify();
                        return;
                    }
                    Ok(_) => other_answer(),
                    Err(failure) => failure,
                };
                // The person sees a new plan, and why the old one did not start.
                this.refused = Some(failure.kind);
                this.ask(cx);
            });
        });
        self.stage = Stage::Starting { plan, _task: task };
        window.focus(&self.focus, cx);
        cx.notify();
    }
}

fn other_answer() -> Failure {
    Failure {
        kind: FailureKind::Unknown,
        detail: String::new(),
    }
}

/// The next wait after a press of a stepper, always inside the limits of the source.
fn stepped(wait: Wait, shortest: Seconds, is_from: bool, up: bool) -> Wait {
    let step = Seconds::whole(if shortest >= LONG_WAIT {
        LONG_STEP
    } else {
        SHORT_STEP
    });
    let change = |value: Seconds, lowest: Seconds| {
        let millis = if up {
            value.as_millis().saturating_add(step.as_millis())
        } else {
            value.as_millis().saturating_sub(step.as_millis())
        };
        Seconds::millis(millis).clamp(lowest, LONGEST_WAIT.max(lowest))
    };
    if is_from {
        let from = change(wait.from, shortest);
        Wait {
            from,
            to: wait.to.max(from),
        }
    } else {
        Wait {
            from: wait.from,
            to: change(wait.to, wait.from.max(shortest)),
        }
    }
}

impl Render for PlanView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(u(12.0));
        let Some(order) = self.order.clone() else {
            return view;
        };
        let Some(source) = self.store.read(cx).source(&order.source).cloned() else {
            return view;
        };
        let colors = theme(cx);
        let texts = texts(cx);
        // Without a script there is nothing to choose, so the reason is enough.
        if !matches!(source.script, ScriptState::Working) {
            return match &self.stage {
                Stage::Ready(plan) => view.children(plan.blocked.map(|blocked| {
                    div()
                        .body()
                        .text_color(colors.text_2)
                        .child(texts.blocked(blocked))
                })),
                _ => view,
            };
        }
        if let Stage::Confirming { plan, understood } = &self.stage {
            return view.child(question(plan, *understood, &source, cx));
        }
        let plan = self.plan().cloned();
        let now = Timestamp::now();
        let blocked = plan.as_ref().and_then(|plan| plan.blocked_at(now));
        // The pause after a refusal is in the button, so it has no line of its own.
        let pause = match blocked {
            Some(Blocked::Refused { until }) => Pause::until(&source.pipeline, until, now),
            _ => None,
        };
        if pause.is_some() {
            keep_time(self, |this| &mut this.tick, cx);
        }
        let problem = match &self.stage {
            Stage::Failed(failure) => Some(texts.failure(failure.kind)),
            _ => blocked
                .filter(|_| pause.is_none())
                .map(|blocked| texts.blocked(blocked)),
        };
        let can_start =
            matches!(self.stage, Stage::Ready(_)) && problem.is_none() && pause.is_none();
        let problem = problem.or_else(|| self.refused.map(|kind| texts.failure(kind)));
        let tight = plan
            .as_ref()
            .is_some_and(may_not_fit)
            .then_some(texts.may_not_fit);
        view.child(facts(plan.as_ref(), &source, cx))
            .child(waits(&order, &source, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        option()
                            .child(checkbox(
                                "later-versions",
                                texts.later_versions,
                                order.later_versions,
                                cx.listener(|this, _, _, cx| {
                                    this.change(
                                        |order| order.later_versions = !order.later_versions,
                                        cx,
                                    );
                                }),
                                cx,
                            ))
                            .child(help("later-versions-help", texts.later_versions_help, cx)),
                    )
                    .child(
                        option()
                            .child(checkbox(
                                "review",
                                texts.review,
                                order.review,
                                cx.listener(|this, _, _, cx| {
                                    this.change(|order| order.review = !order.review, cx);
                                }),
                                cx,
                            ))
                            .child(help("review-help", texts.review_help, cx)),
                    ),
            )
            .children(order.practice.map(|practice| results(practice, cx)))
            .child(
                Button::new("start", texts.start)
                    .with_icon(Icon::Start)
                    .look(Look::Main)
                    .disabled(!can_start)
                    .status(pause.map(|pause| pause.status(texts.paused)))
                    .on_press(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
            )
            // It comes with the plan, so it is below the controls and does not move them.
            .children(problem.or(tight).map(|problem| warning(problem, cx)))
    }
}

/// The line of a choice and its help.
fn option() -> gpui::Div {
    div().flex().items_center().justify_between()
}

/// The question before a run starts. It takes the place of the plan.
fn question(
    plan: &Plan,
    understood: bool,
    source: &Source,
    cx: &mut Context<PlanView>,
) -> impl IntoElement + use<> {
    let colors = theme(cx);
    let texts = texts(cx);
    let language = language(cx);
    let practice = plan.order.practice.is_some();
    div()
        .flex()
        .flex_col()
        .gap(u(16.0))
        .child(div().section().child(language.of(&source.name)))
        .child(facts(Some(plan), source, cx))
        .when(may_not_fit(plan), |content| {
            content.child(warning(texts.may_not_fit, cx))
        })
        .child(
            div()
                .flex()
                .gap(u(8.0))
                .body()
                .child(
                    icon(if practice {
                        Icon::Practice
                    } else {
                        Icon::Warning
                    })
                    .mt(u(2.0))
                    .text_color(colors.caution),
                )
                .child(div().flex_1().min_w_0().child(if practice {
                    texts.invented
                } else {
                    texts.warning
                })),
        )
        .when(!practice, |content| {
            content.child(checkbox(
                "understood",
                texts.understood,
                understood,
                cx.listener(|this, _, _, cx| {
                    if let Stage::Confirming { understood, .. } = &mut this.stage {
                        *understood = !*understood;
                        cx.notify();
                    }
                }),
                cx,
            ))
        })
        .child(
            div()
                .flex()
                .justify_end()
                .gap(u(8.0))
                .child(Button::new("cancel", texts.cancel).on_press(cx.listener(
                    |this, _, window, cx| {
                        this.go_back(window, cx);
                    },
                )))
                .child(
                    Button::new("confirm", texts.start)
                        .look(Look::Main)
                        .disabled(!practice && !understood)
                        .on_press(cx.listener(|this, _, window, cx| this.start(window, cx))),
                ),
        )
}

/// Tells whether the plan may need more space than the disk has.
fn may_not_fit(plan: &Plan) -> bool {
    plan.size.is_some_and(|size| size.may_not_fit())
}

/// What the plan gets, how long it takes and its size. The rows are the same with and without a plan, so that nothing
/// jumps.
fn facts(plan: Option<&Plan>, source: &Source, cx: &App) -> impl IntoElement + use<> {
    let texts = texts(cx);
    let language = language(cx);
    let estimate = plan.map(|plan| plan.estimate(&source.pipeline));
    let number = |number: Option<u32>| number.map(|number| group(u64::from(number)));
    let known = |text: Option<String>| text.unwrap_or_default();
    let time = estimate.map(|time| {
        let range = format!(
            "{} – {}. {}",
            language.duration(time.shortest),
            language.duration(time.longest),
            texts.time_help
        );
        div()
            .flex()
            .items_center()
            .gap(u(4.0))
            .child(format!("≈ {}", language.duration(time.usual)))
            .child(help("time-help", range, cx))
    });
    let space = plan.map(|plan| {
        let row = div().flex().items_center().gap(u(4.0));
        let Some(space) = plan.size else {
            return row
                .child("–")
                .child(help("size-help", texts.size_unknown, cx));
        };
        let room = space
            .room
            .map(|room| format!(" {} {}.", texts.size_room, size(room)));
        let range = format!(
            "{} – {}. {}{}",
            size(space.least),
            size(space.most),
            texts.size_help,
            room.unwrap_or_default()
        );
        row.child(format!("≈ {}", size(space.usual)))
            .child(help("size-help", range, cx))
    });
    div()
        .flex()
        .flex_col()
        .child(fact(
            texts.to_download,
            known(number(plan.map(|plan| plan.work.reports))),
            cx,
        ))
        .child(fact(
            texts.already_saved,
            known(number(plan.map(|plan| plan.already_here))),
            cx,
        ))
        .child(fact(
            texts.requests,
            known(number(estimate.map(|estimate| estimate.requests))),
            cx,
        ))
        .child(fact(texts.time, div().children(time), cx))
        .child(fact(texts.size, div().children(space), cx))
}

/// The two ends of the wait.
fn waits(order: &Order, source: &Source, cx: &mut Context<PlanView>) -> impl IntoElement + use<> {
    let colors = theme(cx);
    let texts = texts(cx);
    let shortest = source.pipeline.shortest_wait;
    let wait = order.wait;
    let stepper = |is_from: bool, cx: &mut Context<PlanView>| {
        let value = if is_from { wait.from } else { wait.to };
        let button = |id: &'static str, up: bool, cx: &mut Context<PlanView>| {
            let next = stepped(wait, shortest, is_from, up);
            let (picture, label) = if up {
                (Icon::Plus, texts.longer)
            } else {
                (Icon::Minimize, texts.shorter)
            };
            Button::icon((id, usize::from(is_from)), picture, label)
                .disabled(next == wait)
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.change(|order| order.wait = next, cx);
                }))
        };
        div()
            .flex()
            .items_center()
            .rounded(u(6.0))
            .border_1()
            .border_color(colors.rule_strong)
            .child(button("shorter", false, cx))
            .child(
                div()
                    .w(u(44.0))
                    .text_center()
                    .numbers()
                    .child(language(cx).duration(value.as_f64())),
            )
            .child(button("longer", true, cx))
    };
    div()
        .flex()
        .flex_col()
        .gap(u(4.0))
        .body()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_color(colors.text_2)
                .child(texts.wait)
                .child(help("wait-help", texts.wait_help, cx)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(stepper(true, cx))
                .child("–")
                .child(stepper(false, cx)),
        )
}

/// What the invented source does, to see each problem without a real one.
fn results(now: Practice, cx: &mut Context<PlanView>) -> impl IntoElement + use<> {
    let colors = theme(cx);
    let texts = texts(cx);
    let choices = [
        (Practice::Good, texts.result_good),
        (Practice::Refusal, texts.result_refusal),
        (Practice::Unexpected, texts.result_unexpected),
        (Practice::PowerCut, texts.result_power_cut),
    ];
    div()
        .flex()
        .flex_col()
        .gap(u(4.0))
        .body()
        .child(div().text_color(colors.text_2).child(texts.result))
        .child(
            div()
                .id("problems")
                .role(Role::RadioGroup)
                .aria_label(texts.result)
                .flex()
                .flex_wrap()
                .gap(u(4.0))
                .children(
                    choices
                        .into_iter()
                        .enumerate()
                        .map(|(index, (choice, name))| {
                            Button::new(("result", index), name)
                                .selected(choice == now)
                                .on_press(cx.listener(move |this, _, _, cx| {
                                    this.change(|order| order.practice = Some(choice), cx);
                                }))
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, WindowAppearance};
    use scriptorium_protocol::{PlanSize, RunState};

    use super::*;
    use crate::language::Language;
    use crate::samples;
    use crate::theme::{Appearance, apply};
    use crate::ui::tests::measure;

    #[gpui::test]
    fn the_plan_does_not_move_the_controls_when_it_arrives(cx: &mut TestAppContext) {
        cx.update(|cx| {
            apply(Appearance::Light, WindowAppearance::Light, cx);
            cx.set_global(Language::En);
        });
        let cx = cx.add_empty_window();
        let mut height = |already_here: Option<u32>, size: Option<PlanSize>| {
            let catalog = samples::catalog();
            let plan = already_here.map(|already_here| Plan {
                already_here,
                size,
                ..samples::run(1, RunState::Finished).plan
            });
            measure(cx, move |cx| {
                div().child(facts(plan.as_ref(), &catalog.sources[0], cx))
            })
            .height
        };
        let size = PlanSize {
            least: 160_000_000,
            usual: 320_000_000,
            most: 480_000_000,
            room: Some(400_000_000),
        };
        assert!(size.may_not_fit(), "the warning is not in the rows");
        let waiting = height(None, None);
        assert_eq!(height(Some(0), None), waiting);
        assert_eq!(height(Some(1), Some(size)), waiting);
    }

    const fn wait(from: u32, to: u32) -> Wait {
        Wait {
            from: Seconds::whole(from),
            to: Seconds::whole(to),
        }
    }

    #[test]
    fn a_wait_never_goes_below_the_limit_of_the_source() {
        let shortest = Seconds::whole(30);
        assert_eq!(stepped(wait(30, 60), shortest, true, false), wait(30, 60));
        assert_eq!(stepped(wait(30, 60), shortest, true, true), wait(35, 60));
        assert_eq!(stepped(wait(30, 30), shortest, false, false), wait(30, 30));
        assert_eq!(stepped(wait(60, 60), shortest, true, true), wait(65, 65));
        assert_eq!(stepped(wait(30, 600), shortest, false, true), wait(30, 600));
    }

    #[test]
    fn short_waits_change_in_small_steps() {
        assert_eq!(
            stepped(wait(1, 3), Seconds::whole(1), false, false),
            wait(1, 2)
        );
    }
}
