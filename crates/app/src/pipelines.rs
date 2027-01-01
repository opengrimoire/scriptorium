//! What each script does: its requests, its waits, when it stops, and how long some work takes.

use gpui::{
    App, Bounds, Context, Div, Entity, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder,
    Pixels, Point, Render, Role, ScrollHandle, Stateful, Styled, Window, canvas, div, point,
    prelude::*, px, relative,
};
use jiff::Timestamp;
use jiff::civil::Date;
use scriptorium_protocol::{
    Catalog, Each, GroupBy, Pipeline, ReportState, ScriptState, Source, Step, StepKind,
};

use crate::assets::Icon;
use crate::language::{Language, REQUESTS, group, language, texts};
use crate::live::{Lap, Moment, Place, of_a_run};
use crate::scenes::{SceneTooltip, scene_of};
use crate::scroll::{Area, Scroll};
use crate::store::Store;
use crate::theme::{Theme, theme, u};
use crate::ui::{
    Button, ROW, TOOLTIP_DELAY, TextStyles, fact, help, icon, open_page, tooltip_with_title,
};

/// Size of a step.
const STEP: (f32, f32) = (104.0, 56.0);
/// Width of a step in a run, which has less space.
const NARROW: f32 = 80.0;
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
/// Width of a line, and of the ones that a run follows.
const LINE: (f32, f32) = (1.25, 2.0);
/// Opacity of the color behind the step of now.
const NOW: f32 = 0.14;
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
            .child(diagram(source, None, cx).mt(u(28.0)))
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
        StepKind::Open => Icon::Open,
        StepKind::Search => Icon::Search,
        StepKind::Link => Icon::Link,
        StepKind::Page => Icon::Page,
        StepKind::File => Icon::File,
        StepKind::Save => Icon::Save,
        StepKind::Read => Icon::Read,
        StepKind::Check => Icon::Checked,
    }
}

/// What a run does in its diagram.
#[derive(Clone, Copy)]
pub struct Live {
    /// Where it is.
    pub place: Place,
    /// The color of its state.
    pub tone: Hsla,
    /// The report of its group, and the group.
    pub laps: Option<(Lap, Lap)>,
}

impl Live {
    /// The color of what the run did already.
    fn passed(self, colors: Theme) -> Hsla {
        if self.place.moment == Moment::Finished {
            self.tone
        } else {
            colors.select
        }
    }
}

/// The steps with their waits, the two ways back, and the way out. With a run, it shows where the run is.
pub fn diagram(source: &Source, live: Option<Live>, cx: &App) -> Div {
    let own;
    let pipeline = if live.is_some() {
        own = of_a_run(&source.pipeline);
        &own
    } else {
        &source.pipeline
    };
    let now = Timestamp::now();
    let colors = theme(cx);
    let texts = texts(cx);
    let language = language(cx);
    let steps = &pipeline.steps;
    let shape = Shape::of(pipeline, if live.is_some() { NARROW } else { STEP.0 });
    let countdown = live.and_then(|live| live.place.countdown(now));
    let row = steps.iter().enumerate().map(|(index, step)| {
        let is_now = live.is_some_and(|live| live.place.step == Some(index));
        // A run shows only the wait of now, so that it is easy to find.
        let wait = if live.is_some() {
            countdown.clone().filter(|_| is_now)
        } else {
            (step.kind.is_request() && step.wait_times > 0)
                .then(|| language.range(pipeline.wait, step.wait_times))
        };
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
                    .whitespace_nowrap()
                    .map(|space| match live {
                        Some(live) => space
                            .body()
                            .numbers()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(live.tone),
                        None => space.note().text_color(colors.text_2),
                    })
                    .children(wait),
            )
            .child(step_box(&source.id, index, step, live, cx).w(u(shape.step)))
    });
    let way_back = |loop_: Option<Loop>, label: String, color: Hsla| {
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
                        .numbers()
                        .text_color(color)
                        .child(label),
                )
        })
    };
    let group_name = format!("{} {}", texts.each, language.of(&pipeline.group));
    let laps = live.and_then(|live| live.laps).unzip();
    let in_review = live.filter(|live| live.place.moment == Moment::Review);
    let (report_name, report_color) = match in_review {
        Some(live) => (texts.review_now.to_owned(), live.tone),
        None => (
            with_lap(texts.each_report.to_owned(), laps.0, language),
            colors.text_2,
        ),
    };
    let stop_color = match live {
        None => colors.negative,
        Some(live) if live.place.moment == Moment::Stopped => live.tone,
        Some(_) => colors.text_3,
    };
    let lines = shape.clone();
    div()
        .relative()
        .w_full()
        .max_w(u(shape.count * (shape.step + GAP)))
        .h(u(shape.height()))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| lines.paint(bounds, live, now, colors, window),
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
        .children(way_back(shape.reports, report_name, report_color))
        .children(way_back(
            shape.groups,
            with_lap(group_name, laps.1, language),
            colors.text_2,
        ))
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
                .text_color(stop_color)
                .child(icon(Icon::Stop))
                .child(texts.stop)
                .child(help("stop-help", texts.stop_help, cx)),
        )
}

/// The name of a way back, with the position of the run in its work.
fn with_lap(name: String, lap: Option<Lap>, language: Language) -> String {
    match lap {
        Some(lap) => format!(
            "{name}: {} {} {}",
            group(u64::from(lap.number)),
            language.texts().of,
            group(u64::from(lap.of))
        ),
        None => name,
    }
}

/// A step. The ones that ask the source have an edge.
fn step_box(
    source: &str,
    index: usize,
    step: &Step,
    live: Option<Live>,
    cx: &App,
) -> Stateful<Div> {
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
    // In a wait, the step has only its edge, because it did not start.
    let now = live.filter(|live| live.place.step == Some(index));
    let works = now.filter(|live| !matches!(live.place.moment, Moment::Waiting { .. }));
    let passed = live.filter(|live| live.place.has_passed(index));
    let edge = now
        .map(|live| live.tone)
        .or(passed.map(|live| live.passed(colors)));
    let shown = title.clone();
    let scene = scene_of(source, step.kind);
    div()
        .id(("step", index))
        .role(Role::Group)
        .aria_label(title.clone())
        .aria_description(detail.clone())
        .flex_none()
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
        .when_some(edge, Styled::border_color)
        .when_some(works, |step_box, live| step_box.bg(live.tone.opacity(NOW)))
        .hover(move |style| style.border_color(colors.text))
        .body()
        .child(icon(picture(step.kind)).text_color(edge.unwrap_or(colors.text_2)))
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
    /// Width of a step.
    step: f32,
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
    fn of(pipeline: &Pipeline, step: f32) -> Self {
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
            step,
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

    /// The width of a step with the space before it.
    fn part(&self, width: f32) -> f32 {
        width / self.count
    }

    /// The line to a step from the one before it.
    fn forward(&self, step: f32, width: f32) -> Vec<(f32, f32)> {
        let part = self.part(width);
        let middle = TOP + STEP.1 / 2.0;
        vec![
            (part * step, middle),
            (part * (step + 1.0) - self.step - 1.0, middle),
        ]
    }

    /// The line of a way back, from the last step until it joins the line of its step.
    fn back(&self, way: Loop, width: f32) -> Vec<(f32, f32)> {
        let from = width - self.step / 2.0 + way.offset;
        let to = self.part(width) * way.to + if way.to > 0.0 { JOIN } else { 1.0 };
        vec![
            (from, TOP + STEP.1),
            (from, way.y),
            (to, way.y),
            (to, TOP + STEP.1 / 2.0 + 1.0),
        ]
    }

    /// The line that a run follows to its step.
    fn way_of(&self, place: Place, width: f32) -> Option<Vec<(f32, f32)>> {
        // There are only a few steps.
        #[allow(clippy::cast_precision_loss)]
        let step = place.step? as f32;
        let forward = self.forward(step, width);
        let way = match place.back {
            Some(Each::Report) => self.reports,
            Some(Each::Group) => self.groups,
            Some(Each::Session) | None => None,
        };
        let Some(way) = way else {
            return Some(forward);
        };
        let mut line = self.back(way, width);
        // It turns into the line of the step, instead of touching it from below.
        if let (Some(joint), Some(end)) = (line.last_mut(), forward.last()) {
            joint.1 = end.1;
            line.push(*end);
        }
        Some(line)
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        live: Option<Live>,
        now: Timestamp,
        colors: Theme,
        window: &mut Window,
    ) {
        if self.count < 1.0 {
            return;
        }
        let scale = window.rem_size() / px(16.0);
        let width = bounds.size.width / px(scale);
        let mut pen = Pen {
            scale,
            origin: bounds.origin,
            color: colors.rule_strong,
            width: LINE.0,
            window,
        };
        // Each step has its space before it.
        let mut step = 0.0;
        let mut index = 0;
        while step < self.count {
            let line = self.forward(step, width);
            let passed = live.filter(|live| {
                live.place.has_passed(index)
                    || (live.place.moment == Moment::Working && live.place.step == Some(index))
            });
            pen.color = passed.map_or(colors.rule_strong, |live| live.passed(colors));
            pen.line(&line, false);
            pen.arrow(&line, Direction::Right);
            step += 1.0;
            index += 1;
        }
        pen.color = colors.rule_strong;
        for way in [self.reports, self.groups].into_iter().flatten() {
            let line = self.back(way, width);
            pen.line(&line, false);
            pen.arrow(&line, Direction::Up);
        }
        self.paint_stops(live, width, colors, &mut pen);
        let Some(live) = live else {
            return;
        };
        pen.color = live.tone;
        pen.width = LINE.1;
        if let (Some(waited), Some(line)) = (live.place.waited(now), self.way_of(live.place, width))
        {
            pen.line(&start_of(&line, waited), false);
        }
        if let (Moment::Review, Some(way)) = (live.place.moment, self.reports) {
            pen.line(&self.back(way, width), false);
        }
    }

    /// The lines from the steps to the stop.
    fn paint_stops(&self, live: Option<Live>, width: f32, colors: Theme, pen: &mut Pen<'_>) {
        let up = |step: f32| {
            let x = self.part(width) * (step + 1.0) - self.step / 2.0;
            [(x, TOP), (x, RAIL), (width, RAIL)]
        };
        pen.color = if live.is_some() {
            colors.rule_strong
        } else {
            colors.negative
        };
        for (index, request) in self.requests.iter().enumerate() {
            // The first line goes on to the end, and the other ones meet it.
            let line = up(*request);
            pen.line(if index == 0 { &line } else { &line[..2] }, true);
        }
        let stopped = live.filter(|live| live.place.moment == Moment::Stopped);
        if let Some((live, step)) = stopped.and_then(|live| Some((live, live.place.step?))) {
            // There are only a few steps.
            #[allow(clippy::cast_precision_loss)]
            let line = up(step as f32);
            pen.color = live.tone;
            pen.width = LINE.1;
            pen.line(&line, false);
        }
    }
}

/// Where an arrow points.
#[derive(Clone, Copy)]
enum Direction {
    Right,
    Up,
}

/// The first part of a line. All the parts of the line are horizontal or vertical.
fn start_of(line: &[(f32, f32)], part: f32) -> Vec<(f32, f32)> {
    let length =
        |one: (f32, f32), next: (f32, f32)| (next.0 - one.0).abs() + (next.1 - one.1).abs();
    let all: f32 = line.windows(2).map(|ends| length(ends[0], ends[1])).sum();
    let mut left = all * part.clamp(0.0, 1.0);
    let mut start: Vec<_> = line.first().copied().into_iter().collect();
    for ends in line.windows(2) {
        let (one, next) = (ends[0], ends[1]);
        let here = length(one, next);
        if left < here {
            let part = left / here;
            start.push((
                one.0 + (next.0 - one.0) * part,
                one.1 + (next.1 - one.1) * part,
            ));
            break;
        }
        left -= here;
        start.push(next);
    }
    start
}

/// Draws the lines. All the lengths are at the usual text size.
struct Pen<'a> {
    scale: f32,
    origin: Point<Pixels>,
    width: f32,
    color: Hsla,
    window: &'a mut Window,
}

impl Pen<'_> {
    fn at(&self, (x, y): (f32, f32)) -> Point<Pixels> {
        self.origin + point(px(x * self.scale), px(y * self.scale))
    }

    /// Draws a line with round corners. All its parts are horizontal or vertical.
    fn line(&mut self, places: &[(f32, f32)], dashed: bool) {
        let places: Vec<_> = places.iter().map(|place| self.at(*place)).collect();
        let [first, rest @ ..] = places.as_slice() else {
            return;
        };
        let mut path = PathBuilder::stroke(px(self.width * self.scale));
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

    /// Draws the arrow at the end of a line.
    fn arrow(&mut self, line: &[(f32, f32)], direction: Direction) {
        let Some(tip) = line.last().map(|tip| self.at(*tip)) else {
            return;
        };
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
            &pool.first(amount, source.pipeline.group_by),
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
    /// The number of reports of each group, for the first reports.
    fn first(&self, amount: usize, group_by: GroupBy) -> Vec<u32> {
        let group = |(company, sent): &(usize, Date)| {
            let year = match group_by {
                GroupBy::Company => None,
                GroupBy::CompanyYear => Some(sent.year()),
            };
            (*company, year)
        };
        // The reports of a group are together, because the pool has the order of a run.
        self.reports[..amount.min(self.reports.len())]
            .chunk_by(|one, next| group(one) == group(next))
            .map(|reports| u32::try_from(reports.len()).unwrap_or(u32::MAX))
            .collect()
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
        assert_eq!(missing.first(2, GroupBy::Company), [2]);
        let all = pool(&catalog, &catalog.sources[0]);
        assert!(!all.available);
        assert_eq!(all.first(5, GroupBy::Company), [3, 2]);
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
        let shape = Shape::of(&pipeline, STEP.0);
        assert_eq!(shape.groups.map(|way| way.to), Some(0.0));
        assert_eq!(shape.reports.map(|way| way.to), Some(1.0));
        assert_eq!(shape.requests, [0.0, 1.0]);
        assert!(shape.groups.map(|way| way.y) > shape.reports.map(|way| way.y));
    }

    #[test]
    fn a_wait_fills_its_line_from_the_start() {
        let line = [(100.0, 0.0), (100.0, 20.0), (40.0, 20.0), (40.0, 0.0)];
        assert_eq!(start_of(&line, 0.0), [(100.0, 0.0), (100.0, 0.0)]);
        assert_eq!(
            start_of(&line, 0.5),
            [(100.0, 0.0), (100.0, 20.0), (70.0, 20.0)]
        );
        assert_eq!(start_of(&line, 1.0), line);
    }
}
