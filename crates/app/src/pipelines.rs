//! What each script does: its requests, its waits, when it stops, and how long some work takes.

use std::collections::HashSet;

use gpui::{
    App, Bounds, Context, Div, Entity, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder,
    Pixels, Point, Render, Role, ScrollHandle, Styled, Window, canvas, div, point, prelude::*, px,
    relative,
};
use jiff::civil::Date;
use scriptorium_protocol::{
    Catalog, Each, GroupBy, Pipeline, ReportState, ScriptState, Source, Step, StepKind, Work,
};

use crate::assets::Icon;
use crate::language::{REQUESTS, group, language, texts};
use crate::scenes::{SceneTooltip, scene_of};
use crate::scroll::{Area, Scroll};
use crate::store::Store;
use crate::theme::{Theme, theme, u};
use crate::ui::{
    Button, ROW, TOOLTIP_DELAY, TextStyles, fact, help, icon, open_page, tooltip_with_title,
};

/// Size of a step.
const STEP: (f32, f32) = (104.0, 56.0);
/// Widest space before a step, which has its wait.
const GAP: f32 = 96.0;
/// Where the steps start, below the line of the stops.
const TOP: f32 = 52.0;
/// Middle of the line of the stops.
const RAIL: f32 = 14.0;
/// Space between a step and the way back of the reports, and between the two ways back.
const LOOP: f32 = 28.0;
/// Where a way back joins the line, after the step before it.
const JOIN: f32 = 12.0;
/// Radius of the corners of a line.
const CORNER: f32 = 6.0;
/// Size of an arrow.
const ARROW: f32 = 5.0;
/// Amounts of reports in the table of times, before all of them.
const AMOUNTS: [usize; 3] = [1, 10, 100];

/// The view.
pub struct PipelinesView {
    store: Entity<Store>,
    /// The source that the person reads. Without a choice, it is the first one.
    chosen: Option<String>,
    scroll: ScrollHandle,
}

impl PipelinesView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            chosen: None,
            scroll: ScrollHandle::new(),
        }
    }

    /// What scrolls with the keys.
    pub fn areas(&self) -> Vec<Area> {
        vec![Area::Handle(self.scroll.clone())]
    }

    /// The choice of a source, its state and its page.
    fn sources(
        catalog: &Catalog,
        source: &Source,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let language = language(cx);
        let choices = catalog.sources.iter().enumerate().map(|(index, one)| {
            let id = one.id.clone();
            Button::new(("source", index), language.of(&one.name))
                .selected(one.id == source.id)
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.chosen = Some(id.clone());
                    cx.notify();
                }))
        });
        let choices: Vec<_> = choices.collect();
        let site = source.site.clone();
        div()
            .flex()
            .items_center()
            .gap(u(4.0))
            .children(choices)
            .child(
                div()
                    .pl(u(12.0))
                    .body()
                    .text_color(script_color(source.script, colors))
                    .child(texts.script(source.script)),
            )
            .child(div().flex_1())
            .child(
                Button::new("site", texts.official)
                    .with_icon(Icon::Open)
                    .on_press(move |_, _, cx| open_page(&site, cx)),
            )
    }
}

/// The color of the state of a script.
pub fn script_color(state: ScriptState, colors: Theme) -> Hsla {
    match state {
        ScriptState::Working => colors.positive,
        ScriptState::Broken => colors.negative,
        ScriptState::Planned | ScriptState::Elsewhere | ScriptState::Retired => colors.text_2,
    }
}

impl Render for PipelinesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = div().id("pipelines").px(u(20.0)).pt(u(12.0)).pb(u(24.0));
        let Some(catalog) = self.store.read(cx).catalog().cloned() else {
            return Scroll::new("pipelines-scroll", view)
                .track(&self.scroll)
                .size_full();
        };
        let source = catalog
            .sources
            .iter()
            .find(|source| Some(&source.id) == self.chosen.as_ref())
            .or(catalog.sources.first());
        let Some(source) = source else {
            return Scroll::new("pipelines-scroll", view)
                .track(&self.scroll)
                .size_full();
        };
        let view = view
            .child(Self::sources(&catalog, source, cx))
            .child(diagram(source, cx).mt(u(28.0)))
            .child(
                div()
                    .mt(u(36.0))
                    .flex()
                    .items_start()
                    .gap(u(48.0))
                    .child(limits(&source.pipeline, cx).flex_none().w(relative(0.36)))
                    .child(times(&catalog, source, cx).flex_1().min_w_0()),
            );
        Scroll::new("pipelines-scroll", view)
            .track(&self.scroll)
            .size_full()
    }
}

/// The picture of a kind of step.
fn picture(kind: StepKind) -> Icon {
    match kind {
        StepKind::Search => Icon::Search,
        StepKind::Link => Icon::Link,
        StepKind::Page => Icon::Page,
        StepKind::File => Icon::File,
        StepKind::Save => Icon::Save,
        StepKind::Read => Icon::Read,
        StepKind::Check => Icon::Checked,
    }
}

/// The steps with their waits, the two ways back, and the way out.
fn diagram(source: &Source, cx: &App) -> Div {
    let pipeline = &source.pipeline;
    let colors = theme(cx);
    let texts = texts(cx);
    let language = language(cx);
    let steps = &pipeline.steps;
    let shape = Shape::of(pipeline);
    let row = steps.iter().enumerate().map(|(index, step)| {
        let wait = (step.kind.is_request() && step.wait_times > 0)
            .then(|| language.range(pipeline.wait, step.wait_times));
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .child(
                // The line passes below the wait.
                div()
                    .flex_1()
                    .min_w_0()
                    .h(u(STEP.1 / 2.0 - 2.0))
                    .flex()
                    .items_end()
                    .justify_center()
                    .note()
                    .whitespace_nowrap()
                    .text_color(colors.text_2)
                    .children(wait),
            )
            .child(step_box(&source.id, index, step, cx))
    });
    let way_back = |loop_: Option<Loop>, label: String| {
        loop_.map(|loop_| {
            // The label sits on the middle of its line.
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(u(loop_.y - 8.0))
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(u(8.0))
                        .bg(colors.surface)
                        .note()
                        .text_color(colors.text_2)
                        .child(label),
                )
        })
    };
    let group_name = format!("{} {}", texts.each, language.of(&pipeline.group));
    let lines = shape.clone();
    div()
        .relative()
        .w_full()
        .max_w(u(shape.count * (STEP.0 + GAP)))
        .h(u(shape.height()))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| lines.paint(bounds, colors, window),
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .top(u(TOP))
                .left_0()
                .right_0()
                .flex()
                .children(row),
        )
        .children(way_back(shape.reports, texts.each_report.to_owned()))
        .children(way_back(shape.groups, group_name))
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .h(u(RAIL * 2.0))
                .pl(u(8.0))
                .flex()
                .items_center()
                .gap(u(6.0))
                .bg(colors.surface)
                .body()
                .text_color(colors.negative)
                .child(icon(Icon::Stop))
                .child(texts.stop)
                .child(help("stop-help", texts.stop_help, cx)),
        )
}

/// A step. The ones that ask the source have an edge.
fn step_box(source: &str, index: usize, step: &Step, cx: &App) -> impl IntoElement + use<> {
    let colors = theme(cx);
    let texts = texts(cx);
    let language = language(cx);
    let name = language.of(&step.name);
    let mut detail = language.of(&step.detail);
    if !step.kind.is_request() {
        detail = format!("{}. {detail}", texts.this_computer_step);
    }
    let title = if step.requests > 1 {
        format!("{name} ×{}", step.requests)
    } else {
        name
    };
    let shown = title.clone();
    let scene = scene_of(source, step.kind);
    div()
        .id(("step", index))
        .role(Role::Group)
        .aria_label(title.clone())
        .aria_description(detail.clone())
        .flex_none()
        .w(u(STEP.0))
        .h(u(STEP.1))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(u(2.0))
        .rounded(u(8.0))
        .border_1()
        .map(|step_box| {
            if step.kind.is_request() {
                step_box.border_color(colors.rule_strong).bg(colors.surface)
            } else {
                step_box.border_color(colors.hover).bg(colors.hover)
            }
        })
        .hover(move |style| style.border_color(colors.text))
        .body()
        .child(icon(picture(step.kind)).text_color(colors.text_2))
        .child(title)
        .tooltip(move |_, cx| {
            let (title, detail) = (shown.clone(), detail.clone());
            match scene {
                Some(scene) => cx
                    .new(|_| SceneTooltip::new(title.into(), detail.into(), scene))
                    .into(),
                None => tooltip_with_title(title, detail, cx),
            }
        })
        .tooltip_show_delay(TOOLTIP_DELAY)
}

/// A way back to an earlier step.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Loop {
    /// The step where it goes.
    to: f32,
    /// Its lowest place.
    y: f32,
    /// How far from the middle of the last step it starts.
    offset: f32,
}

/// Where the lines go. All the lengths are at the usual text size.
#[derive(Clone, Debug, PartialEq)]
struct Shape {
    /// Number of steps.
    count: f32,
    /// The steps that can stop the run.
    requests: Vec<f32>,
    /// The way back for the next report.
    reports: Option<Loop>,
    /// The way back for the next group.
    groups: Option<Loop>,
}

impl Shape {
    fn of(pipeline: &Pipeline) -> Self {
        // There are only a few steps.
        #[allow(clippy::cast_precision_loss)]
        let place = |index: usize| index as f32;
        let first = |each: Each| {
            pipeline
                .steps
                .iter()
                .position(|step| step.each == each)
                .map(place)
        };
        let below = TOP + STEP.1;
        let reports = first(Each::Report).map(|to| Loop {
            to,
            y: below + LOOP,
            offset: 0.0,
        });
        let groups = first(Each::Group).map(|to| Loop {
            to,
            y: below + LOOP * if reports.is_some() { 2.0 } else { 1.0 },
            offset: 12.0,
        });
        Self {
            count: place(pipeline.steps.len()),
            requests: pipeline
                .steps
                .iter()
                .enumerate()
                .filter(|(_, step)| step.kind.is_request())
                .map(|(index, _)| place(index))
                .collect(),
            reports,
            groups,
        }
    }

    fn height(&self) -> f32 {
        let lowest = [self.reports, self.groups]
            .into_iter()
            .flatten()
            .map(|way| way.y)
            .fold(TOP + STEP.1, f32::max);
        lowest + 12.0
    }

    fn paint(&self, bounds: Bounds<Pixels>, colors: Theme, window: &mut Window) {
        if self.count < 1.0 {
            return;
        }
        let scale = window.rem_size() / px(16.0);
        let width = bounds.size.width / px(scale);
        let part = width / self.count;
        let at = |x: f32, y: f32| bounds.origin + point(px(x * scale), px(y * scale));
        let middle = TOP + STEP.1 / 2.0;
        let mut pen = Pen {
            scale,
            color: colors.rule_strong,
            window,
        };
        // Each step has its space before it.
        let mut step = 0.0;
        while step < self.count {
            let end = part * (step + 1.0) - STEP.0;
            pen.line(&[at(part * step, middle), at(end - 1.0, middle)], false);
            pen.arrow(at(end - 1.0, middle), Direction::Right);
            step += 1.0;
        }
        for way in [self.reports, self.groups].into_iter().flatten() {
            let from = width - STEP.0 / 2.0 + way.offset;
            let to = part * way.to + if way.to > 0.0 { JOIN } else { 1.0 };
            pen.line(
                &[
                    at(from, TOP + STEP.1),
                    at(from, way.y),
                    at(to, way.y),
                    at(to, middle + 1.0),
                ],
                false,
            );
            pen.arrow(at(to, middle + 1.0), Direction::Up);
        }
        pen.color = colors.negative;
        for (index, request) in self.requests.iter().enumerate() {
            let x = part * (request + 1.0) - STEP.0 / 2.0;
            let up = [at(x, TOP), at(x, RAIL), at(width, RAIL)];
            // The first line goes on to the end, and the other ones meet it.
            pen.line(if index == 0 { &up } else { &up[..2] }, true);
        }
    }
}

/// Where an arrow points.
#[derive(Clone, Copy)]
enum Direction {
    Right,
    Up,
}

/// Draws the lines.
struct Pen<'a> {
    scale: f32,
    color: Hsla,
    window: &'a mut Window,
}

impl Pen<'_> {
    /// Draws a line with round corners. All its parts are horizontal or vertical.
    fn line(&mut self, places: &[Point<Pixels>], dashed: bool) {
        let [first, rest @ ..] = places else {
            return;
        };
        let mut path = PathBuilder::stroke(px(1.25 * self.scale));
        if dashed {
            path = path.dash_array(&[px(3.0 * self.scale), px(3.0 * self.scale)]);
        }
        path.move_to(*first);
        let mut before = *first;
        for (index, place) in rest.iter().enumerate() {
            if let Some(next) = rest.get(index + 1) {
                let corner = px(CORNER * self.scale);
                path.line_to(toward(*place, before, corner));
                path.curve_to(toward(*place, *next, corner), *place);
            } else {
                path.line_to(*place);
            }
            before = *place;
        }
        // A line without a length has no path, and there is nothing to draw.
        if let Ok(path) = path.build() {
            self.window.paint_path(path, self.color);
        }
    }

    fn arrow(&mut self, tip: Point<Pixels>, direction: Direction) {
        let size = px(ARROW * self.scale);
        let half = size * 0.8;
        let (one, other) = match direction {
            Direction::Right => (point(-size, -half), point(-size, half)),
            Direction::Up => (point(-half, size), point(half, size)),
        };
        let mut path = PathBuilder::fill();
        path.move_to(tip);
        path.line_to(tip + one);
        path.line_to(tip + other);
        path.close();
        if let Ok(path) = path.build() {
            self.window.paint_path(path, self.color);
        }
    }
}

/// The place at a distance from one place in the direction of another one.
fn toward(from: Point<Pixels>, to: Point<Pixels>, distance: Pixels) -> Point<Pixels> {
    let part = |from: Pixels, to: Pixels| from + (to - from).clamp(-distance, distance);
    point(part(from.x, to.x), part(from.y, to.y))
}

/// The title of a table, with its explanation.
fn title(name: &'static str, help: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(4.0))
        .pb(u(4.0))
        .child(div().section().child(name))
        .child(help)
}

/// The waits and what stops the script.
fn limits(pipeline: &Pipeline, cx: &App) -> Div {
    let colors = theme(cx);
    let texts = texts(cx);
    let language = language(cx);
    let reasons = [
        texts.stop_refused,
        texts.stop_unexpected,
        texts.stop_connection,
        texts.stop_disk,
    ];
    let wait_help = if pipeline.wait.is_random() {
        texts.wait_help
    } else {
        texts.fixed_wait_help
    };
    div()
        .child(title(texts.waits, help("wait-help", wait_help, cx)))
        .child(
            fact(texts.before_request, language.range(pipeline.wait, 1), cx)
                .border_b_1()
                .border_color(colors.rule),
        )
        .children(pipeline.rest.map(|rest| {
            fact(
                format!(
                    "{} {}",
                    texts.rest_every,
                    language.count(u64::from(rest.every), &REQUESTS)
                ),
                language.range(rest.wait, 1),
                cx,
            )
            .border_b_1()
            .border_color(colors.rule)
        }))
        .child(div().pt(u(20.0)).pb(u(4.0)).section().child(texts.stops_if))
        .children(reasons.map(|reason| {
            div()
                .flex()
                .gap(u(8.0))
                .py(u(4.0))
                .body()
                .child(icon(Icon::Stop).mt(u(2.0)).text_color(colors.negative))
                .child(div().flex_1().min_w_0().child(reason))
        }))
}

/// How long some amounts of work take.
fn times(catalog: &Catalog, source: &Source, cx: &App) -> Div {
    let colors = theme(cx);
    let texts = texts(cx);
    let language = language(cx);
    let pool = pool(catalog, source);
    let random = source.pipeline.wait.is_random();
    let cells = |row: Div, texts: [String; 4]| {
        let last = texts.len() - 1;
        row.flex()
            .items_center()
            .h(u(ROW))
            .border_b_1()
            .border_color(colors.rule)
            .numbers()
            .children(
                texts
                    .into_iter()
                    .take(if random { last + 1 } else { last })
                    .enumerate()
                    .map(|(index, text)| {
                        div()
                            .min_w_0()
                            .text_right()
                            .whitespace_nowrap()
                            .map(|cell| {
                                if index == last {
                                    cell.flex_basis(relative(0.4)).flex_grow(1.0)
                                } else {
                                    cell.flex_basis(relative(0.2)).flex_grow(1.0)
                                }
                            })
                            .child(text)
                    }),
            )
    };
    let rows = amounts(pool.reports.len()).into_iter().map(|amount| {
        let estimate = source.pipeline.estimate(
            pool.first(amount, source.pipeline.group_by),
            source.pipeline.wait,
            source.since_rest,
        );
        let range = format!(
            "{} – {}",
            language.duration(estimate.shortest),
            language.duration(estimate.longest)
        );
        cells(
            div().body(),
            [
                group(u64::try_from(amount).unwrap_or(u64::MAX)),
                group(u64::from(estimate.requests)),
                language.duration(estimate.usual),
                range,
            ],
        )
    });
    div()
        .child(title(
            texts.workload,
            help("time-help", texts.time_help, cx),
        ))
        .child(
            cells(
                div().note().text_color(colors.text_2),
                [
                    if pool.available {
                        texts.reports_available
                    } else {
                        texts.reports
                    }
                    .to_owned(),
                    texts.requests.to_owned(),
                    texts.usual.to_owned(),
                    texts.range.to_owned(),
                ],
            )
            .font_weight(FontWeight::NORMAL),
        )
        .children(rows)
}

/// The amounts of the table: the usual ones that are smaller than everything, and everything.
fn amounts(all: usize) -> Vec<usize> {
    AMOUNTS
        .into_iter()
        .filter(|amount| *amount < all)
        .chain((all > 0).then_some(all))
        .collect()
}

/// The reports for the table of times, in the order of a run.
struct Pool {
    /// The position of the company, and the day when the source got the report.
    reports: Vec<(usize, Date)>,
    /// Only the ones that are not here yet. Without any, the table has all the reports.
    available: bool,
}

impl Pool {
    /// The work for the first reports.
    fn first(&self, amount: usize, group_by: GroupBy) -> Work {
        let reports = &self.reports[..amount.min(self.reports.len())];
        let groups: HashSet<_> = reports
            .iter()
            .map(|(company, sent)| {
                let year = match group_by {
                    GroupBy::Company => None,
                    GroupBy::CompanyYear => Some(sent.year()),
                };
                (company, year)
            })
            .collect();
        let count = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
        Work {
            groups: count(groups.len()),
            reports: count(reports.len()),
        }
    }
}

fn pool(catalog: &Catalog, source: &Source) -> Pool {
    let all: Vec<_> = catalog
        .regions
        .iter()
        .filter(|region| region.source == source.id)
        .flat_map(|region| &region.companies)
        .enumerate()
        .flat_map(|(index, company)| company.reports.iter().map(move |report| (index, report)))
        .collect();
    let available = all
        .iter()
        .any(|(_, report)| report.state == ReportState::Available);
    let mut reports: Vec<_> = all
        .into_iter()
        .filter(|(_, report)| !available || report.state == ReportState::Available)
        .map(|(company, report)| (company, report.sent))
        .collect();
    reports.sort_by_key(|(company, sent)| {
        let year = match source.pipeline.group_by {
            GroupBy::Company => 0,
            GroupBy::CompanyYear => -sent.year(),
        };
        (year, *company, std::cmp::Reverse(*sent))
    });
    Pool { reports, available }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples;

    #[test]
    fn the_table_ends_with_everything() {
        assert_eq!(amounts(0), Vec::<usize>::new());
        assert_eq!(amounts(1), [1]);
        assert_eq!(amounts(44), [1, 10, 44]);
        assert_eq!(amounts(605), [1, 10, 100, 605]);
    }

    #[test]
    fn the_work_counts_the_real_groups_of_the_reports_that_are_missing() {
        let catalog = samples::catalog();
        let missing = pool(&catalog, &catalog.sources[1]);
        assert!(missing.available);
        assert_eq!(
            missing.first(2, GroupBy::Company),
            Work {
                groups: 1,
                reports: 2
            }
        );
        let all = pool(&catalog, &catalog.sources[0]);
        assert!(!all.available);
        assert_eq!(
            all.first(5, GroupBy::Company),
            Work {
                groups: 2,
                reports: 5
            }
        );
    }

    #[test]
    fn the_ways_back_go_to_the_first_step_of_their_kind() {
        let catalog = samples::catalog();
        let mut pipeline = catalog.sources[0].pipeline.clone();
        let mut search = pipeline.steps[0].clone();
        search.kind = StepKind::Search;
        search.each = Each::Group;
        let mut save = pipeline.steps[0].clone();
        save.kind = StepKind::Save;
        pipeline.steps.insert(0, search);
        pipeline.steps.push(save);
        let shape = Shape::of(&pipeline);
        assert_eq!(shape.groups.map(|way| way.to), Some(0.0));
        assert_eq!(shape.reports.map(|way| way.to), Some(1.0));
        assert_eq!(shape.requests, [0.0, 1.0]);
        assert!(shape.groups.map(|way| way.y) > shape.reports.map(|way| way.y));
    }
}
