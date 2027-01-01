//! Quarters that the person chose: their reports, and the plan to get the missing ones.

use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, IntoElement, ParentElement, Render, Role,
    ScrollHandle, SharedString, Styled, Subscription, UniformListScrollHandle, Window, div,
    prelude::*, uniform_list,
};
use scriptorium_protocol::{
    Catalog, CellState, Order, Quarter, Report, ReportState, RunId, ScriptState, SourceId, Target,
};

use crate::assets::Icon;
use crate::cells::sample;
use crate::language::{QUARTERS, language, texts};
use crate::map::STATES;
use crate::plan::{PlanEvent, PlanView};
use crate::scroll::{Area, Scroll, Scrollbar};
use crate::steps::{Spot, Ways, heading};
use crate::store::Store;
use crate::theme::{ROOT, theme, u};
use crate::ui::{
    Button, CLOSE_SPACE, CONTROL, Look, ROW, TOOLTIP_DELAY, TextStyles, icon, in_the_middle,
    open_page, tooltip,
};

/// Width of the plan.
const PLAN: f32 = 368.0;
/// Without this width, only the plan is visible.
const WIDE: f32 = 760.0;
/// Width of the mark of a report that the run would get.
const MARK: f32 = 16.0;
/// Width of a quarter.
const QUARTER: f32 = 72.0;
/// Width of the name of a state.
const STATE: f32 = 88.0;
/// Width of a day.
const DAY: f32 = 96.0;
/// Width of the button to the official page.
const PAGE: f32 = 32.0;

/// What the person chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// Source of the reports.
    pub source: SourceId,
    /// The quarters.
    pub targets: Vec<Target>,
}

/// A line of the list. A quarter with several reports has one for each.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    company_id: String,
    company: SharedString,
    quarter: Quarter,
    state: CellState,
    report: Option<Report>,
    /// Probable day of a report that did not arrive yet.
    expected: Option<jiff::civil::Date>,
}

/// The lines of some quarters, in the order of the choice.
fn lines(catalog: &Catalog, choice: &Choice) -> Vec<Line> {
    choice
        .targets
        .iter()
        .filter_map(|target| {
            let region = catalog
                .regions
                .iter()
                .find(|region| region.source == choice.source)?;
            let company = catalog.company(&choice.source, &target.company)?;
            let state = catalog.state(region, company, target.quarter)?;
            let line = |state, report| Line {
                company_id: company.id.clone(),
                company: company.name.clone().into(),
                quarter: target.quarter,
                state,
                report,
                expected: company
                    .next
                    .as_ref()
                    .filter(|_| state == CellState::Expected)
                    .map(|next| next.day),
            };
            let mut lines: Vec<_> = company
                .reports_of(target.quarter)
                .map(|report| line(report.cell(), Some(report.clone())))
                .collect();
            if lines.is_empty() {
                lines.push(line(state, None));
            }
            Some(lines)
        })
        .flatten()
        .collect()
}

/// The view.
pub struct ChoiceView {
    store: Entity<Store>,
    choice: Choice,
    /// It is the rest of a run that stopped.
    continues: bool,
    lines: Rc<Vec<Line>>,
    plan: Entity<PlanView>,
    list: UniformListScrollHandle,
    /// The place of a plan that is longer than the window.
    plan_scroll: ScrollHandle,
    _changes: [Subscription; 3],
}

impl EventEmitter<PlanEvent> for ChoiceView {}

impl ChoiceView {
    /// Shows some quarters.
    pub fn new(store: Entity<Store>, choice: Choice, cx: &mut Context<Self>) -> Self {
        let mut view = Self::empty(store, choice, false, cx);
        view.read_catalog(cx);
        view
    }

    /// Shows the rest of a run that stopped.
    pub fn to_continue(
        store: Entity<Store>,
        run: RunId,
        order: &Order,
        cx: &mut Context<Self>,
    ) -> Self {
        let choice = Choice {
            source: order.source.clone(),
            targets: order.targets.clone(),
        };
        let mut view = Self::empty(store, choice, true, cx);
        view.plan
            .update(cx, |plan, cx| plan.continue_run(run, order, cx));
        view.read_catalog(cx);
        view
    }

    fn empty(
        store: Entity<Store>,
        choice: Choice,
        continues: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let plan = cx.new(|cx| PlanView::new(store.clone(), cx));
        let changes = [
            cx.observe(&store, |this, _, cx| this.read_catalog(cx)),
            cx.subscribe(&plan, |_, _, event: &PlanEvent, cx| cx.emit(*event)),
            // The list marks what the plan gets.
            cx.observe(&plan, |_, _, cx| cx.notify()),
        ];
        Self {
            store,
            choice,
            continues,
            lines: Rc::default(),
            plan,
            list: UniformListScrollHandle::new(),
            plan_scroll: ScrollHandle::new(),
            _changes: changes,
        }
    }

    fn read_catalog(&mut self, cx: &mut Context<Self>) {
        let catalog = self.store.read(cx).catalog().cloned();
        let lines = catalog
            .map(|catalog| lines(&catalog, &self.choice))
            .unwrap_or_default();
        if *self.lines != lines {
            self.lines = Rc::new(lines);
        }
        if !self.continues {
            // Another program gets the reports of some sources, so there is nothing to plan here.
            let is_elsewhere = self.store.read(cx).catalog().is_some_and(|catalog| {
                catalog.sources.iter().any(|source| {
                    source.id == self.choice.source && source.script == ScriptState::Elsewhere
                })
            });
            let has_work = !is_elsewhere
                && self
                    .lines
                    .iter()
                    .any(|line| line.state == CellState::Report(ReportState::Available));
            let source = has_work.then(|| self.choice.source.clone());
            let targets = self
                .choice
                .targets
                .iter()
                .filter(|target| {
                    self.lines.iter().any(|line| {
                        line.report.is_some()
                            && line.quarter == target.quarter
                            && line.company_id == target.company
                    })
                })
                .cloned()
                .collect();
            self.plan
                .update(cx, |plan, cx| plan.set_targets(source, targets, None, cx));
        }
        cx.notify();
    }

    /// Closes the question before a start. Returns false if there was none.
    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.plan.update(cx, |plan, cx| plan.go_back(window, cx))
    }

    /// The quarter, if it is only one and the person does not decide about its plan.
    pub fn spot(&self, cx: &App) -> Option<Spot> {
        match self.choice.targets.as_slice() {
            [target] if !self.continues && !self.plan.read(cx).is_deciding() => {
                Some(Spot::Quarter(self.choice.source.clone(), target.clone()))
            }
            _ => None,
        }
    }

    /// Shows another choice, with the same decisions about the wait and the review.
    pub fn go_to(&mut self, choice: Choice, cx: &mut Context<Self>) {
        self.choice = choice;
        self.read_catalog(cx);
    }

    /// What scrolls with the keys.
    pub fn areas(&self) -> Vec<Area> {
        vec![
            Area::of_list(&self.list),
            Area::Handle(self.plan_scroll.clone()),
        ]
    }

    /// The name of what the person chose.
    pub fn title(&self, cx: &App) -> SharedString {
        if self.continues {
            return texts(cx).continue_rest.into();
        }
        match (self.choice.targets.as_slice(), self.lines.first()) {
            ([target], Some(line)) => format!("{} {}", line.company, target.quarter).into(),
            (targets, _) => {
                let count = u64::try_from(targets.len()).unwrap_or(u64::MAX);
                language(cx).count(count, &QUARTERS).into()
            }
        }
    }
}

impl Render for ChoiceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme(cx);
        if self.lines.is_empty() {
            return in_the_middle([div()
                .text_color(colors.text_2)
                .child(texts(cx).not_found)
                .into_any_element()]);
        }
        let has_plan = !self.plan.read(cx).is_empty();
        let is_wide = window.viewport_size().width / window.rem_size() * ROOT >= WIDE;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(is_wide || !has_plan, |body| body.child(self.reports(cx)))
                    .when(has_plan, |body| {
                        let plan = div().id("plan").p(u(20.0)).child(self.plan.clone());
                        body.child(
                            Scroll::new("plan-scroll", plan)
                                .track(&self.plan_scroll)
                                .h_full()
                                .map(|plan| {
                                    if is_wide {
                                        plan.w(u(PLAN))
                                            .flex_none()
                                            .border_l_1()
                                            .border_color(colors.rule)
                                    } else {
                                        plan.flex_1()
                                    }
                                }),
                        )
                    }),
            )
    }
}

/// Parts of the view.
impl ChoiceView {
    fn header(&self, cx: &App) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let count = |state: CellState| self.lines.iter().filter(|line| line.state == state).count();
        let several = self.lines.len() > 1;
        let states = STATES
            .into_iter()
            .map(|state| (state, count(state)))
            .filter(|(_, count)| *count > 0)
            .enumerate()
            .map(|(index, (state, count))| {
                let (name, meaning) = texts.cell(state);
                div()
                    .id(("choice-state", index))
                    .flex()
                    .items_center()
                    .gap(u(6.0))
                    .child(sample(state, colors))
                    .child(name)
                    .when(several, |item| item.child(count.to_string()))
                    .tooltip(move |_, cx| tooltip(meaning, cx))
                    .tooltip_show_delay(TOOLTIP_DELAY)
            });
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(u(4.0))
            .px(u(20.0))
            .py(u(12.0))
            .border_b_1()
            .border_color(colors.rule)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(u(CONTROL))
                    .pr(u(CLOSE_SPACE))
                    .child(self.name(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(u(16.0))
                    .note()
                    .numbers()
                    .text_color(colors.text_2)
                    .children(states),
            )
    }

    fn name(&self, cx: &App) -> AnyElement {
        if !self.continues
            && let ([target], Some(line), Some(catalog)) = (
                self.choice.targets.as_slice(),
                self.lines.first(),
                self.store.read(cx).catalog(),
            )
        {
            // The buttons keep their place while the person decides, and do nothing.
            let ways = self
                .spot(cx)
                .map(|spot| Ways::of(&spot, catalog))
                .unwrap_or_default();
            return heading(line.company.clone(), target.quarter, ways, cx).into_any_element();
        }
        div()
            .title()
            .min_w_0()
            .truncate()
            .child(self.title(cx))
            .into_any_element()
    }

    fn reports(&self, cx: &App) -> impl IntoElement + use<> {
        let lines = self.lines.clone();
        let plan = self.plan.read(cx);
        // Without a plan, there is nothing to mark.
        let marks: Option<Rc<HashSet<String>>> =
            (!plan.is_empty()).then(|| Rc::new(plan.reports().iter().cloned().collect()));
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(u(20.0))
            .py(u(12.0))
            .child(
                uniform_list("choice-list", lines.len(), move |range, _, cx| {
                    range
                        .filter_map(|index| {
                            Some(row(index, lines.get(index)?, marks.as_deref(), cx))
                        })
                        .collect::<Vec<_>>()
                })
                .size_full()
                .text_color(theme(cx).text)
                .track_scroll(&self.list),
            )
            .child(Scrollbar::of_list("choice-bar", &self.list))
    }
}

fn row(
    index: usize,
    line: &Line,
    marks: Option<&HashSet<String>>,
    cx: &App,
) -> impl IntoElement + use<> {
    let colors = theme(cx);
    let texts = texts(cx);
    let report = line.report.as_ref();
    let day = report.map(|report| report.sent).or(line.expected);
    let name: SharedString = report
        .and_then(|report| report.form.clone().or_else(|| report.title.clone()))
        .unwrap_or_default()
        .into();
    let address = report.and_then(|report| report.address.clone());
    let is_wanted =
        report.is_some_and(|report| marks.is_some_and(|marks| marks.contains(&report.id)));
    div()
        .id(("chosen", index))
        .role(Role::ListItem)
        .flex()
        .items_center()
        .gap(u(12.0))
        .w_full()
        .h(u(ROW))
        .body()
        .numbers()
        .children(marks.map(|_| {
            div()
                .id(("to-download", index))
                .w(u(MARK))
                .flex_none()
                .when(is_wanted, |mark| {
                    let meaning = texts.to_download;
                    mark.child(icon(Icon::File).text_color(colors.accent))
                        .tooltip(move |_, cx| tooltip(meaning, cx))
                        .tooltip_show_delay(TOOLTIP_DELAY)
                })
        }))
        .child(sample(line.state, colors))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(line.company.clone()),
        )
        .child(
            div()
                .w(u(QUARTER))
                .flex_none()
                .child(line.quarter.to_string()),
        )
        .child(
            div()
                .w(u(STATE))
                .flex_none()
                .text_color(colors.text_2)
                .child(texts.cell(line.state).0),
        )
        .child(
            div()
                .id(("title", index))
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(colors.text_2)
                .child(name.clone())
                .when(!name.is_empty(), |title| {
                    title
                        .tooltip(move |_, cx| tooltip(name.clone(), cx))
                        .tooltip_show_delay(TOOLTIP_DELAY)
                }),
        )
        .child(
            div()
                .w(u(DAY))
                .flex_none()
                .text_right()
                .text_color(colors.text_2)
                .children(day.map(|day| language(cx).day(day))),
        )
        .child(
            div()
                .w(u(PAGE))
                .flex_none()
                .children(address.map(|address| {
                    Button::icon(("page", index), Icon::Open, texts.official)
                        .look(Look::Small)
                        .on_press(move |_, _, cx| open_page(&address, cx))
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::catalog;

    fn target(company: &str, quarter: &str) -> Target {
        Target {
            company: company.to_owned(),
            quarter: quarter.parse().expect("a quarter"),
        }
    }

    #[test]
    fn the_list_has_what_the_catalog_knows() {
        let choice = Choice {
            source: "first".to_owned(),
            targets: vec![
                target("alfa", "2024-Q4"),
                target("alfa", "2025-Q1"),
                target("alfa", "2025-Q3"),
                target("alfa", "2020-Q1"),
                target("gama", "2024-Q4"),
            ],
        };
        let shown: Vec<_> = lines(&catalog(), &choice)
            .into_iter()
            .map(|line| (line.state, line.report.is_some(), line.expected.is_some()))
            .collect();
        assert_eq!(
            shown,
            [
                (CellState::Report(ReportState::Checked), true, false),
                (CellState::Absent, false, false),
                (CellState::Expected, false, true),
            ]
        );
    }
}
