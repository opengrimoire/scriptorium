//! Small drawings that move and show what a step of a script does, with the values of one real report.
//!
//! A scene is a function of its time only, so any moment of it can be drawn alone. All its lengths are
//! in the pixels of a stage with a fixed size, and one factor makes it larger or smaller.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, FontWeight, Hsla, IntoElement,
    ParentElement, Pixels, Render, SharedString, Styled, Window, div, prelude::*, px, svg,
};
use jiff::civil::Date;
use scriptorium_protocol::StepKind;
use serde::Deserialize;

use crate::assets::Icon;
use crate::language::{Language, Texts, group_digits, language, size, texts};
use crate::theme::{Theme, t, theme};
use crate::ui::{TextStyles, tooltip_card};

/// The examples of the sources that have one.
const EXAMPLES: [(&str, &str); 1] = [("sec", include_str!("../../../sources/sec/example.toml"))];

/// Size of the drawing, with its frame.
const STAGE: (f32, f32) = (420.0, 270.0);
/// Width of the frame.
const BEZEL: f32 = 6.0;
/// Size of what is inside the frame.
const INSIDE: (f32, f32) = (STAGE.0 - 2.0 * BEZEL, STAGE.1 - 2.0 * BEZEL);
/// Radius of the corners outside and inside of the frame.
const RADIUS: (f32, f32) = (24.0, 16.0);
/// Largest part of the window that the drawing covers, across and down.
const PART: (f32, f32) = (0.9, 0.45);
/// Height of the tabs of a browser.
const TABS: f32 = 28.0;
/// Height of its address.
const ADDRESS: f32 = 32.0;
/// Where its page starts.
const PAGE: f32 = TABS + ADDRESS;
/// Space at the sides of the content.
const SIDE: f32 = 16.0;
/// Height of a row of a table.
const LINE: f32 = 18.0;
/// Sizes of the text.
const SMALL: f32 = 11.0;
const USUAL: f32 = 12.0;
const LARGE: f32 = 15.0;
/// Size of the pointer in a browser.
const POINTER: f32 = 17.0;

// Times, in milliseconds.
/// Before a scene starts.
const START_DELAY: f32 = 350.0;
/// How long the end stays.
const END_HOLD: f32 = 2200.0;
/// How long the scene takes to go away, and to come back.
const FADE: f32 = 600.0;
/// Between both.
const PAUSE: f32 = 250.0;
/// How long the pointer travels.
const TRAVEL: f32 = 520.0;
/// How long the pointer rests before it presses.
const REST: f32 = 260.0;
/// How long a press takes.
const PRESS: f32 = 260.0;
/// How long a part takes to appear.
const APPEAR: f32 = 250.0;
/// Frames per second at most.
const FRAMES: f32 = 60.0;

/// The report that explains the steps of a source.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Example {
    files: Vec<SavedFile>,
    steps: HashMap<StepKind, Scene>,
}

/// A file that the script downloads.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedFile {
    name: String,
    size: u64,
    checksum: String,
}

/// What a step does.
#[derive(Debug, Deserialize)]
#[serde(tag = "scene", rename_all = "snake_case")]
enum Scene {
    List(List),
    Contents(Contents),
    Download(Download),
    Save(Save),
    Read(Read),
    Check(Check),
}

/// A page with all the reports of a company, where a filter leaves only some of them.
#[derive(Debug, Deserialize)]
struct List {
    address: String,
    tab: String,
    title: String,
    filters: [String; 2],
    columns: [String; 3],
    all: Vec<[String; 3]>,
    wanted: Vec<[String; 3]>,
}

/// A page with the files of a report, where the script finds the ones that it needs.
#[derive(Debug, Deserialize)]
struct Contents {
    address: String,
    tab: String,
    title: String,
    columns: [String; 4],
    tables: Vec<Table>,
}

#[derive(Debug, Deserialize)]
struct Table {
    name: String,
    rows: Vec<[String; 4]>,
}

/// The files come from the server, one after another.
#[derive(Debug, Deserialize)]
struct Download {
    server: String,
}

/// The folder with the files and their checksums.
#[derive(Debug, Deserialize)]
struct Save {
    folder: String,
    record: String,
}

/// A number of the document becomes a row of data.
#[derive(Debug, Deserialize)]
struct Read {
    title: String,
    scale_note: String,
    rows: Vec<[String; 2]>,
    scale: usize,
    unit: String,
    context: String,
    from: Date,
    to: Date,
    document: String,
    place: String,
}

/// The number is the same in two places, and a total is the sum of its lines.
#[derive(Debug, Deserialize)]
struct Check {
    label: String,
    source: String,
    theirs: String,
    ours: String,
    total: [String; 2],
    lines: Vec<[String; 2]>,
}

/// The examples, by source. A test reads all of them.
static READ: LazyLock<HashMap<&str, Example>> = LazyLock::new(|| {
    let read = EXAMPLES.iter().filter_map(|(source, text)| {
        toml::from_str(text)
            .inspect_err(|error| eprintln!("The example of {source} has an error: {error}"))
            .ok()
            .map(|example| (*source, example))
    });
    read.collect()
});

/// The scene of one step.
#[derive(Clone, Copy)]
pub struct StepScene {
    source: &'static str,
    kind: StepKind,
    example: &'static Example,
    scene: &'static Scene,
}

/// The scene of a step, if its source has an example.
pub fn scene_of(source: &str, kind: StepKind) -> Option<StepScene> {
    let (source, example) = READ.get_key_value(source)?;
    let scene = example.steps.get(&kind)?;
    Some(StepScene {
        source,
        kind,
        example,
        scene,
    })
}

impl StepScene {
    /// How long it takes until nothing moves.
    fn length(self) -> f32 {
        match self.scene {
            Scene::List(list) => list.lit(list.wanted.len()),
            Scene::Contents(_) => Contents::FOUND + APPEAR,
            Scene::Download(_) => {
                Download::starts(self.example.files.len()) - Download::EACH
                    + Download::ASK
                    + Download::COME
                    + APPEAR
            }
            Scene::Save(_) => Save::starts(self.example.files.len()) + APPEAR,
            Scene::Read(_) => Read::starts(Read::FIELDS),
            Scene::Check(check) => check.summed() + 2.0 * APPEAR,
        }
    }

    /// How long one round takes, until it starts again.
    fn round(self) -> f32 {
        START_DELAY + self.length() + END_HOLD + FADE + PAUSE
    }

    /// The time in the scene, and how much of it shows, at a part of the round.
    fn moment(self, part: f32) -> (f32, f32) {
        let time = part * self.round() - START_DELAY;
        let end = self.length() + END_HOLD;
        let shown = span(time, -START_DELAY, 0.0) * (1.0 - span(time, end, end + FADE));
        (time.clamp(0.0, self.length()), shown)
    }

    fn draw(self, now: f32, pen: Pen) -> Vec<AnyElement> {
        let files = &self.example.files;
        match self.scene {
            Scene::List(list) => list.draw(now, pen),
            Scene::Contents(contents) => contents.draw(files, now, pen),
            Scene::Download(download) => download.draw(files, now, pen),
            Scene::Save(save) => save.draw(files, now, pen),
            Scene::Read(read) => read.draw(now, pen),
            Scene::Check(check) => check.draw(now, pen),
        }
    }
}

/// A tooltip with a scene over its text.
pub struct SceneTooltip {
    title: SharedString,
    detail: SharedString,
    scene: StepScene,
}

impl SceneTooltip {
    /// A tooltip for a step.
    pub fn new(title: SharedString, detail: SharedString, scene: StepScene) -> Self {
        Self {
            title,
            detail,
            scene,
        }
    }
}

impl Render for SceneTooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pen = Pen::new(window, cx);
        let colors = pen.colors;
        let scene = self.scene;
        let content = move |inside: Div, (time, shown): (f32, f32)| {
            inside.child(
                div()
                    .size_full()
                    .opacity(shown)
                    .children(scene.draw(time, pen)),
            )
        };
        let inside = pen
            .at(BEZEL, BEZEL, INSIDE.0, INSIDE.1)
            .rounded(pen.px(RADIUS.1))
            .overflow_hidden()
            .bg(colors.surface)
            .text_color(colors.text);
        // Without movement, only the end of the scene shows.
        let inside = if cx.reduce_motion() {
            content(inside, (scene.length(), 1.0)).into_any_element()
        } else {
            let round = Duration::from_secs_f32(scene.round() / 1000.0);
            inside
                .with_animation(
                    SharedString::from(format!("{}-{:?}", scene.source, scene.kind)),
                    Animation::new(round).repeat().with_max_fps(FRAMES),
                    move |inside, part| content(inside, scene.moment(part)),
                )
                .into_any_element()
        };
        tooltip_card(cx)
            .p(pen.px(10.0))
            .child(
                div()
                    .relative()
                    .w(pen.px(STAGE.0))
                    .h(pen.px(STAGE.1))
                    .rounded(pen.px(RADIUS.0))
                    .bg(colors.text.opacity(0.06))
                    .child(inside),
            )
            .child(
                div()
                    .w(pen.px(STAGE.0))
                    .pt(pen.px(8.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.text)
                            .child(self.title.clone()),
                    )
                    .child(div().text_color(colors.text_2).child(self.detail.clone())),
            )
    }
}

/// How far a time is between two others, from 0 to 1.
fn span(now: f32, from: f32, to: f32) -> f32 {
    ((now - from) / (to - from)).clamp(0.0, 1.0)
}

/// How much of a part that appears at a time shows.
fn appear(now: f32, from: f32) -> f32 {
    span(now, from, from + APPEAR)
}

/// Slow at both ends.
fn ease(part: f32) -> f32 {
    if part < 0.5 {
        4.0 * part.powi(3)
    } else {
        1.0 - (2.0 - 2.0 * part).powi(3) / 2.0
    }
}

/// A place between two others.
fn between(from: f32, to: f32, part: f32) -> f32 {
    from + (to - from) * part
}

/// An index as a length. A scene has only a few items.
#[allow(clippy::cast_precision_loss)]
fn nth(index: usize) -> f32 {
    index as f32
}

/// A number of the document with all its zeros, such as `478,834` in millions.
fn whole(shown: &str, scale: usize) -> String {
    let digits = shown.replace(',', "") + &"0".repeat(scale);
    group_digits(&digits)
}

/// The value of a number of the document.
fn value(shown: &str) -> i64 {
    shown.replace(',', "").parse().unwrap_or_default()
}

/// Draws on the stage.
#[derive(Clone, Copy)]
struct Pen {
    /// Real pixels of one pixel of the stage.
    factor: f32,
    colors: Theme,
    language: Language,
    texts: &'static Texts,
}

impl Pen {
    /// The stage follows the zoom and the size of the text, as long as the window has space for it.
    fn new(window: &Window, cx: &App) -> Self {
        let usual = f32::from(t(1.0).to_pixels(window.rem_size()));
        let space = window.viewport_size();
        let factor = usual
            .min(f32::from(space.width) * PART.0 / STAGE.0)
            .min(f32::from(space.height) * PART.1 / STAGE.1);
        Self {
            factor,
            colors: theme(cx),
            language: language(cx),
            texts: texts(cx),
        }
    }

    fn px(self, length: f32) -> Pixels {
        px(length * self.factor)
    }

    /// A part at a place.
    fn at(self, x: f32, y: f32, width: f32, height: f32) -> Div {
        div()
            .absolute()
            .left(self.px(x))
            .top(self.px(y))
            .w(self.px(width))
            .h(self.px(height))
    }

    /// One line of text. Its height is the one of a row.
    fn text(self, x: f32, y: f32, width: f32, text: impl Into<SharedString>) -> Div {
        self.at(x, y, width, LINE)
            .text_size(self.px(SMALL))
            .line_height(self.px(LINE))
            .truncate()
            .numbers()
            .child(text.into())
    }

    fn icon(self, icon: Icon, x: f32, y: f32, size: f32, color: Hsla) -> AnyElement {
        svg()
            .path(icon.path())
            .absolute()
            .left(self.px(x))
            .top(self.px(y))
            .size(self.px(size))
            .text_color(color)
            .into_any_element()
    }

    /// The mark that something is right.
    fn right(self, x: f32, y: f32, shown: f32) -> AnyElement {
        let color = self.colors.positive.opacity(shown);
        self.icon(Icon::Check, x, y + 3.0, 12.0, color)
    }

    /// The color behind something that the script takes.
    fn light(self, x: f32, y: f32, width: f32, shown: f32) -> AnyElement {
        self.at(x, y + 1.0, width, LINE - 2.0)
            .rounded(self.px(4.0))
            .bg(self.colors.marker.opacity(shown))
            .into_any_element()
    }

    /// A line across the content.
    fn rule(self, x: f32, y: f32, width: f32) -> AnyElement {
        self.at(x, y, width, 1.0)
            .bg(self.colors.rule)
            .into_any_element()
    }

    /// The window of a browser, without its page.
    fn browser(self, tab: &str, address: &str) -> Vec<AnyElement> {
        let colors = self.colors;
        let quiet = colors.text_2;
        let dots = (0..3).map(|index| {
            self.at(INSIDE.0 - 46.0 + 12.0 * nth(index), 10.0, 8.0, 8.0)
                .rounded_full()
                .bg(colors.text.opacity(0.15))
                .into_any_element()
        });
        let middle = TABS + ADDRESS / 2.0;
        let mut parts = vec![
            self.at(0.0, 0.0, INSIDE.0, TABS)
                .rounded_t(self.px(RADIUS.1))
                .bg(colors.text.opacity(0.05))
                .into_any_element(),
            self.at(10.0, 4.0, 124.0, TABS - 4.0)
                .rounded_t(self.px(8.0))
                .bg(colors.surface)
                .into_any_element(),
            self.text(20.0, 7.0, 104.0, tab.to_owned())
                .into_any_element(),
            self.icon(Icon::Plus, 140.0, 9.0, 12.0, quiet),
            self.icon(Icon::ArrowLeft, 10.0, middle - 6.0, 12.0, quiet),
            self.icon(
                Icon::ArrowRight,
                30.0,
                middle - 6.0,
                12.0,
                quiet.opacity(0.5),
            ),
            self.icon(Icon::Reload, 50.0, middle - 5.5, 11.0, quiet),
            self.at(69.0, middle - 10.0, INSIDE.0 - 99.0, 20.0)
                .rounded_full()
                .bg(colors.text.opacity(0.06))
                .into_any_element(),
            self.text(79.0, middle - 9.0, INSIDE.0 - 119.0, address.to_owned())
                .text_color(quiet)
                .into_any_element(),
            self.icon(Icon::Menu, INSIDE.0 - 22.0, middle - 6.0, 12.0, quiet),
            self.rule(0.0, PAGE - 1.0, INSIDE.0),
        ];
        parts.extend(dots);
        parts
    }

    /// The pointer of the mouse at one moment.
    fn pointer(self, stops: &[Stop], now: f32) -> Vec<AnyElement> {
        let Some((first, others)) = stops.split_first() else {
            return Vec::new();
        };
        let mut place = first.at;
        let mut hand = first.hand;
        let mut pressed = 0.0;
        for stop in others {
            // The travel is slow at both ends, as the movement of a hand.
            let travelled = span(now, stop.arrive - TRAVEL, stop.arrive);
            let part = 0.5 - (std::f32::consts::PI * travelled).cos() / 2.0;
            place = (
                between(place.0, stop.at.0, part),
                between(place.1, stop.at.1, part),
            );
            if part > 0.9 {
                hand = stop.hand;
            }
            if let Some(down) = stop.press {
                pressed = (std::f32::consts::PI * span(now, down, down + PRESS)).sin();
            }
        }
        let (tip, shapes) = if hand {
            (
                (9.5, 1.5),
                [
                    (Icon::CursorHand, gpui::white()),
                    (Icon::CursorHandEdge, gpui::black()),
                ],
            )
        } else {
            (
                (5.0, 2.0),
                [
                    (Icon::CursorArrowEdge, gpui::white()),
                    (Icon::CursorArrow, gpui::black()),
                ],
            )
        };
        let size = POINTER * (1.0 - 0.12 * pressed);
        let half = POINTER / 2.0;
        let ring = self
            .at(place.0 - half, place.1 - half, POINTER, POINTER)
            .rounded_full()
            .border_1()
            .border_color(self.colors.text.opacity(0.3))
            .bg(self.colors.text.opacity(0.15))
            .opacity(pressed)
            .into_any_element();
        let shapes = shapes.map(|(icon, color)| {
            self.icon(
                icon,
                place.0 - tip.0 * size / 24.0,
                place.1 - tip.1 * size / 24.0,
                size,
                color,
            )
        });
        std::iter::once(ring).chain(shapes).collect()
    }
}

/// A place where the pointer goes.
struct Stop {
    at: (f32, f32),
    arrive: f32,
    /// When its button goes down.
    press: Option<f32>,
    /// It is over something that can be pressed.
    hand: bool,
}

impl List {
    /// Where the columns start.
    const COLUMNS: [f32; 3] = [SIDE, 130.0, 250.0];
    /// Where each filter starts, and its width.
    const FILTERS: [(f32, f32); 2] = [(SIDE, 36.0), (SIDE + 42.0, 158.0)];
    const FILTERS_TOP: f32 = PAGE + 34.0;
    const TABLE_TOP: f32 = PAGE + 62.0;
    /// When the pointer arrives at the filter.
    const ARRIVE: f32 = 1100.0;
    /// When the filter works.
    const PRESSED: f32 = Self::ARRIVE + REST + PRESS;
    /// When the first row lights up.
    const LIGHT: f32 = Self::PRESSED + 600.0;
    /// Between two rows.
    const EACH: f32 = 180.0;

    /// When some rows are lit.
    fn lit(&self, rows: usize) -> f32 {
        Self::LIGHT + Self::EACH * nth(rows.min(self.wanted.len())) + APPEAR
    }

    fn draw(&self, now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let mut parts = pen.browser(&self.tab, &self.address);
        parts.push(
            pen.text(SIDE, PAGE + 10.0, 300.0, self.title.clone())
                .text_size(pen.px(LARGE))
                .font_weight(FontWeight::SEMIBOLD)
                .into_any_element(),
        );
        let filtered = now >= Self::PRESSED;
        for (index, (name, (x, width))) in self.filters.iter().zip(Self::FILTERS).enumerate() {
            let chosen = (index == 1) == filtered;
            parts.push(
                pen.at(x, Self::FILTERS_TOP, width, 20.0)
                    .rounded(pen.px(4.0))
                    .bg(if chosen {
                        colors.accent
                    } else {
                        colors.text.opacity(0.06)
                    })
                    .into_any_element(),
            );
            parts.push(
                pen.text(x, Self::FILTERS_TOP + 1.0, width, name.clone())
                    .text_center()
                    .text_color(if chosen {
                        colors.on_accent
                    } else {
                        colors.text
                    })
                    .into_any_element(),
            );
        }
        for (name, x) in self.columns.iter().zip(Self::COLUMNS) {
            parts.push(
                pen.text(x, Self::TABLE_TOP, 110.0, name.clone())
                    .text_color(colors.text_2)
                    .into_any_element(),
            );
        }
        parts.push(pen.rule(SIDE, Self::TABLE_TOP + LINE, INSIDE.0 - 2.0 * SIDE));
        let (rows, shown) = if filtered {
            (&self.wanted, appear(now, Self::PRESSED))
        } else {
            (&self.all, 1.0)
        };
        for (index, row) in rows.iter().enumerate() {
            let y = Self::TABLE_TOP + LINE + 2.0 + LINE * nth(index);
            if filtered {
                let lit = appear(now, Self::LIGHT + Self::EACH * nth(index));
                parts.push(pen.light(SIDE - 6.0, y, INSIDE.0 - 2.0 * SIDE + 12.0, lit));
                parts.push(pen.right(INSIDE.0 - SIDE - 12.0, y, lit));
            }
            for (cell, x) in row.iter().zip(Self::COLUMNS) {
                parts.push(
                    pen.text(x, y, 110.0, cell.clone())
                        .opacity(shown)
                        .into_any_element(),
                );
            }
        }
        let filter = Self::FILTERS[1];
        let stops = [
            Stop {
                at: (300.0, PAGE + 130.0),
                arrive: 0.0,
                press: None,
                hand: false,
            },
            Stop {
                at: (filter.0 + filter.1 * 0.93, Self::FILTERS_TOP + 11.0),
                arrive: Self::ARRIVE,
                press: Some(Self::ARRIVE + REST),
                hand: true,
            },
        ];
        parts.extend(pen.pointer(&stops, now));
        parts
    }
}

impl Contents {
    /// Where the columns start.
    const COLUMNS: [f32; 4] = [SIDE, SIDE + 34.0, 236.0, 312.0];
    const WIDTHS: [f32; 4] = [30.0, 180.0, 72.0, 60.0];
    const TABLE_TOP: f32 = PAGE + 36.0;
    /// When the first table shows what the script needs.
    const FIRST: f32 = 700.0;
    /// When the page moves, and when it stops.
    const SCROLL: (f32, f32) = (1500.0, 3100.0);
    /// When the last table shows what the script needs.
    const FOUND: f32 = Self::SCROLL.1 + 1200.0;

    /// The lines over the last table. A table has its name, its columns and its rows.
    fn lines_over(&self) -> usize {
        let over = self.tables.iter().rev().skip(1);
        over.map(|table| table.rows.len() + 2).sum()
    }

    fn draw(&self, files: &[SavedFile], now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let mut parts = pen.browser(&self.tab, &self.address);
        parts.push(
            pen.text(SIDE, PAGE + 10.0, 300.0, self.title.clone())
                .text_size(pen.px(LARGE))
                .font_weight(FontWeight::SEMIBOLD)
                .into_any_element(),
        );
        let space = INSIDE.1 - Self::TABLE_TOP;
        let farthest = LINE * nth(self.lines_over());
        let scrolled = farthest * ease(span(now, Self::SCROLL.0, Self::SCROLL.1));
        let needed = |name: &str| files.iter().any(|file| file.name == name);
        let in_last: Vec<_> = self
            .tables
            .iter()
            .skip(1)
            .flat_map(|table| &table.rows)
            .map(|row| row[1].as_str())
            .filter(|name| needed(name))
            .collect();
        let each = (Self::FOUND - Self::SCROLL.1) / nth(in_last.len().max(1));
        let mut lines = Vec::new();
        let mut y = -scrolled;
        for table in &self.tables {
            lines.push(
                pen.text(SIDE, y, 300.0, table.name.clone())
                    .text_size(pen.px(USUAL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_any_element(),
            );
            lines.extend(Self::row(&self.columns, y + LINE, pen, colors.text_2));
            lines.push(pen.rule(SIDE, y + 2.0 * LINE, INSIDE.0 - 2.0 * SIDE));
            y += 2.0 * LINE;
            for row in &table.rows {
                if needed(&row[1]) {
                    let place = in_last.iter().position(|name| *name == row[1]);
                    let from =
                        place.map_or(Self::FIRST, |place| Self::SCROLL.1 + each * nth(place));
                    let lit = appear(now, from);
                    lines.push(pen.light(SIDE - 6.0, y, INSIDE.0 - 2.0 * SIDE + 12.0, lit));
                    lines.push(pen.right(INSIDE.0 - SIDE - 12.0, y, lit));
                }
                lines.extend(Self::row(row, y, pen, colors.text));
                y += LINE;
            }
        }
        parts.push(
            pen.at(0.0, Self::TABLE_TOP, INSIDE.0, space)
                .overflow_hidden()
                .children(lines)
                .into_any_element(),
        );
        let stops = [Stop {
            at: (214.0, PAGE + 120.0),
            arrive: 0.0,
            press: None,
            hand: false,
        }];
        parts.extend(pen.pointer(&stops, now));
        parts
    }

    fn row(cells: &[String; 4], y: f32, pen: Pen, color: Hsla) -> impl Iterator<Item = AnyElement> {
        let cells = cells.iter().zip(Self::COLUMNS).zip(Self::WIDTHS);
        cells.enumerate().map(move |(index, ((cell, x), width))| {
            let text = pen.text(x, y, width, cell.clone()).text_color(color);
            // Sizes line up at the right.
            let text = if index == 3 { text.text_right() } else { text };
            text.into_any_element()
        })
    }
}

impl Download {
    /// Middle of the two computers.
    const ENDS: (f32, f32) = (44.0, INSIDE.0 - 44.0);
    const ROAD: f32 = 34.0;
    const ROWS_TOP: f32 = 94.0;
    const ROW: f32 = 21.0;
    /// How long the request, the file and the wait before the next one take.
    const ASK: f32 = 260.0;
    const COME: f32 = 420.0;
    const EACH: f32 = 800.0;

    /// When the request of a file goes out.
    fn starts(file: usize) -> f32 {
        300.0 + Self::EACH * nth(file)
    }

    fn draw(&self, files: &[SavedFile], now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let (server, ours) = Self::ENDS;
        let end = |x: f32, icon: Icon, name: String| {
            let width = 2.0 * server;
            [
                pen.icon(icon, x - 13.0, Self::ROAD - 13.0, 26.0, colors.text_2),
                pen.text(x - width / 2.0, Self::ROAD + 18.0, width, name)
                    .text_center()
                    .into_any_element(),
            ]
        };
        let road = (server + 24.0, ours - 24.0);
        let mut parts = vec![pen.rule(road.0, Self::ROAD, road.1 - road.0)];
        parts.extend(end(server, Icon::Server, self.server.clone()));
        // The label is wider than the space around the picture.
        parts.push(pen.icon(
            Icon::Computer,
            ours - 13.0,
            Self::ROAD - 13.0,
            26.0,
            colors.text_2,
        ));
        parts.push(
            pen.text(
                INSIDE.0 - SIDE - 160.0,
                Self::ROAD + 18.0,
                160.0,
                pen.texts.this_computer_step,
            )
            .text_right()
            .into_any_element(),
        );
        for (index, file) in files.iter().enumerate() {
            let asked = Self::starts(index);
            let sent = asked + Self::ASK;
            let saved = sent + Self::COME;
            if (asked..sent).contains(&now) {
                let x = between(road.1, road.0, ease(span(now, asked, sent)));
                parts.push(
                    pen.at(x - 3.0, Self::ROAD - 2.5, 6.0, 6.0)
                        .rounded_full()
                        .bg(colors.select)
                        .into_any_element(),
                );
            }
            if (sent..saved).contains(&now) {
                let x = between(road.0 + 8.0, road.1 - 8.0, ease(span(now, sent, saved)));
                // The road does not cross the file.
                parts.push(
                    pen.at(x - 9.0, Self::ROAD - 10.0, 18.0, 20.0)
                        .bg(colors.surface)
                        .into_any_element(),
                );
                parts.push(pen.icon(Icon::Page, x - 8.0, Self::ROAD - 8.0, 16.0, colors.text));
            }
            let y = Self::ROWS_TOP + Self::ROW * nth(index);
            let here = appear(now, saved);
            let color = colors.text.opacity(between(0.35, 1.0, here));
            parts.push(pen.icon(Icon::Page, SIDE, y + 3.0, 12.0, color));
            parts.push(
                pen.text(SIDE + 20.0, y, 230.0, file.name.clone())
                    .text_color(color)
                    .into_any_element(),
            );
            parts.push(
                pen.text(280.0, y, 80.0, size(file.size))
                    .text_right()
                    .text_color(color)
                    .into_any_element(),
            );
            parts.push(pen.right(INSIDE.0 - SIDE - 12.0, y, here));
        }
        parts
    }
}

impl Save {
    const HEAD: f32 = 34.0;
    const ROWS_TOP: f32 = 66.0;
    const ROW: f32 = 22.0;
    const CHECKSUM: f32 = 214.0;
    /// Characters of a checksum that have space.
    const SHOWN: usize = 20;
    /// How long the program reads a file, and when it goes to the next one.
    const TAKES: f32 = 420.0;
    const EACH: f32 = 520.0;

    /// When the program starts to read a file.
    fn starts(file: usize) -> f32 {
        300.0 + Self::EACH * nth(file)
    }

    fn draw(&self, files: &[SavedFile], now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let mut parts = vec![
            pen.at(0.0, 0.0, INSIDE.0, Self::HEAD)
                .rounded_t(pen.px(RADIUS.1))
                .bg(colors.text.opacity(0.05))
                .into_any_element(),
            pen.icon(Icon::Folder, SIDE, 10.0, 14.0, colors.text_2),
            pen.text(SIDE + 22.0, 8.0, 330.0, self.folder.clone())
                .into_any_element(),
            pen.text(
                Self::CHECKSUM,
                Self::ROWS_TOP - 24.0,
                170.0,
                format!("{} (SHA-256)", pen.texts.checksum),
            )
            .text_color(colors.text_2)
            .into_any_element(),
        ];
        for (index, file) in files.iter().enumerate() {
            let y = Self::ROWS_TOP + Self::ROW * nth(index);
            let from = Self::starts(index);
            let read = span(now, from, from + Self::TAKES);
            let going = read > 0.0 && read < 1.0;
            if going {
                let width = Self::CHECKSUM - SIDE - 14.0;
                parts.push(pen.light(SIDE - 6.0, y, 6.0 + width * read, 1.0));
            }
            parts.push(pen.icon(Icon::Page, SIDE, y + 3.0, 12.0, colors.text));
            parts.push(
                pen.text(SIDE + 20.0, y, 174.0, file.name.clone())
                    .into_any_element(),
            );
            // The number of characters is small.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let count = (nth(Self::SHOWN) * read).round() as usize;
            let mut checksum: String = file.checksum.chars().take(count).collect();
            if read >= 1.0 {
                checksum.push('…');
            }
            parts.push(
                pen.text(Self::CHECKSUM, y, 156.0, checksum)
                    .text_color(colors.text_2)
                    .into_any_element(),
            );
            let done = appear(now, from + Self::TAKES);
            parts.push(pen.right(INSIDE.0 - SIDE - 12.0, y, done));
        }
        let y = Self::ROWS_TOP + Self::ROW * nth(files.len());
        let written = appear(now, Self::starts(files.len()));
        parts.push(pen.light(SIDE - 6.0, y, INSIDE.0 - 2.0 * SIDE + 12.0, written));
        parts.push(pen.icon(
            Icon::Runs,
            SIDE,
            y + 3.0,
            12.0,
            colors.text.opacity(written),
        ));
        parts.push(
            pen.text(SIDE + 20.0, y, 174.0, self.record.clone())
                .opacity(written)
                .into_any_element(),
        );
        parts
    }
}

impl Read {
    const ROWS_TOP: f32 = 36.0;
    /// Right side of the numbers of the document.
    const NUMBERS: f32 = INSIDE.0 - SIDE;
    /// Width of the number that the script takes.
    const NUMBER: f32 = 52.0;
    const FIELDS_TOP: f32 = 116.0;
    const FIELD: f32 = 34.0;
    /// Where the row of data starts.
    const DATA: f32 = 208.0;
    /// Number, unit, period and place.
    const FIELDS: usize = 4;
    /// When the number lights up, leaves and arrives.
    const LIGHT: f32 = 400.0;
    const MOVE: (f32, f32) = (1000.0, 1700.0);
    /// Between two fields.
    const EACH: f32 = 800.0;

    /// When a field starts to move.
    fn starts(field: usize) -> f32 {
        Self::MOVE.1 + 600.0 + Self::EACH * nth(field)
    }

    fn draw(&self, now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let mut parts = vec![
            pen.text(SIDE, 10.0, 280.0, self.title.clone())
                .text_size(pen.px(USUAL))
                .font_weight(FontWeight::SEMIBOLD)
                .into_any_element(),
            pen.text(Self::NUMBERS - 100.0, 10.0, 100.0, self.scale_note.clone())
                .text_right()
                .text_color(colors.text_2)
                .into_any_element(),
        ];
        let last = self.rows.len().saturating_sub(1);
        let last_y = Self::ROWS_TOP + LINE * nth(last);
        parts.push(pen.rule(SIDE, last_y, INSIDE.0 - 2.0 * SIDE));
        let lit = appear(now, Self::LIGHT);
        let number_x = Self::NUMBERS - Self::NUMBER;
        parts.push(pen.light(number_x, last_y + 1.0, Self::NUMBER + 5.0, lit));
        for (index, [label, number]) in self.rows.iter().enumerate() {
            let y = Self::ROWS_TOP + LINE * nth(index) + f32::from(u8::from(index == last));
            let line = [
                pen.text(SIDE, y, 200.0, label.clone()),
                pen.text(Self::NUMBERS - 100.0, y, 100.0, number.clone())
                    .text_right(),
            ];
            parts.extend(line.map(|text| {
                text.when(index == last, |text| text.font_weight(FontWeight::SEMIBOLD))
                    .into_any_element()
            }));
        }
        // What is below is not on the page: it is how the file marks the number.
        parts.push(
            pen.at(
                0.0,
                Self::FIELDS_TOP - 14.0,
                INSIDE.0,
                INSIDE.1 - Self::FIELDS_TOP + 14.0,
            )
            .rounded_b(pen.px(RADIUS.1))
            .bg(colors.text.opacity(0.04))
            .into_any_element(),
        );
        let Some([_, number]) = self.rows.last() else {
            return parts;
        };
        parts.extend(self.fields(number, now, pen));
        // The number goes down to its mark.
        let travel = ease(span(now, Self::MOVE.0, Self::MOVE.1));
        if travel > 0.0 {
            let x = between(number_x, SIDE - 5.0, travel);
            let y = between(last_y + 1.0, Self::FIELDS_TOP + 7.0, travel);
            parts.push(pen.light(x, y, Self::NUMBER + 5.0, 1.0));
            parts.push(
                pen.text(x + 5.0, y, Self::NUMBER, number.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_any_element(),
            );
        }
        parts
    }

    /// The marks of the number in the file, and the row of data that they become.
    fn fields(&self, number: &str, now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let day = |day| pen.language.day(day);
        let fields: [(String, &str, String); Self::FIELDS] = [
            (
                format!("scale=\"{}\"", self.scale),
                pen.texts.number,
                whole(number, self.scale),
            ),
            (
                format!("unitRef=\"{}\"", self.unit),
                pen.texts.unit,
                self.unit.to_uppercase(),
            ),
            (
                format!("contextRef=\"{}\"", self.context),
                pen.texts.period,
                format!("{} – {}", day(self.from), day(self.to)),
            ),
            (
                format!("id=\"{}\"", self.place),
                pen.texts.place,
                format!("{} #{}", self.document, self.place),
            ),
        ];
        let marks = appear(now, Self::MOVE.1);
        let mut parts = Vec::new();
        for (index, (mark, name, data)) in fields.into_iter().enumerate() {
            let y = Self::FIELDS_TOP + Self::FIELD * nth(index);
            let from = Self::starts(index);
            let lit = appear(now, from);
            // The first mark comes after the number.
            let x = if index == 0 {
                SIDE + Self::NUMBER + 10.0
            } else {
                SIDE
            };
            if index > 0 {
                parts.push(pen.light(SIDE - 5.0, y + 7.0, 112.0, lit));
            }
            parts.push(
                pen.text(x, y + 7.0, 120.0, mark)
                    .opacity(marks)
                    .into_any_element(),
            );
            let moved = ease(span(now, from, from + 500.0));
            let quiet = colors.text_2.opacity(lit);
            parts.push(pen.icon(
                Icon::ArrowRight,
                between(162.0, 176.0, moved),
                y + 9.0,
                14.0,
                quiet,
            ));
            let x = between(Self::DATA - 14.0, Self::DATA, moved);
            let width = INSIDE.0 - SIDE - Self::DATA;
            parts.push(
                pen.text(x, y, width, name)
                    .text_color(quiet)
                    .into_any_element(),
            );
            parts.push(
                pen.text(x, y + 14.0, width, data)
                    .font_weight(FontWeight::SEMIBOLD)
                    .opacity(lit)
                    .into_any_element(),
            );
        }
        parts
    }
}

impl Check {
    /// Left side and width of the two numbers.
    const BOXES: [f32; 2] = [SIDE, INSIDE.0 - SIDE - Self::BOX];
    const BOX: f32 = 158.0;
    const BOX_TOP: f32 = 40.0;
    const BOX_HEIGHT: f32 = 54.0;
    /// When the first digits are compared, and the time for each group.
    const COMPARE: f32 = 500.0;
    const EACH: f32 = 350.0;
    const SUM_TOP: f32 = 134.0;
    const ROW: f32 = 26.0;
    /// Right side of the numbers of the sum.
    const NUMBERS: f32 = 262.0;

    /// The groups of three digits of a number.
    fn groups(number: &str) -> Vec<String> {
        group_digits(number)
            .split(',')
            .map(ToOwned::to_owned)
            .collect()
    }

    /// When both numbers are compared.
    fn compared(&self) -> f32 {
        Self::COMPARE + Self::EACH * nth(Self::groups(&self.ours).len())
    }

    /// When a line of the sum lights up.
    fn adds(&self, line: usize) -> f32 {
        self.compared() + 900.0 + 500.0 * nth(line)
    }

    /// When the result of the sum shows.
    fn summed(&self) -> f32 {
        self.adds(self.lines.len()) + 300.0
    }

    fn draw(&self, now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let mut parts = vec![
            pen.text(SIDE, 12.0, 300.0, self.label.clone())
                .text_size(pen.px(USUAL))
                .font_weight(FontWeight::SEMIBOLD)
                .into_any_element(),
        ];
        let same = appear(now, self.compared());
        let numbers = [
            (self.source.as_str(), &self.theirs),
            (pen.texts.ours, &self.ours),
        ];
        for ((name, number), x) in numbers.into_iter().zip(Self::BOXES) {
            parts.push(
                pen.at(x, Self::BOX_TOP, Self::BOX, Self::BOX_HEIGHT)
                    .rounded(pen.px(8.0))
                    .bg(colors.text.opacity(0.05))
                    .into_any_element(),
            );
            parts.push(
                pen.text(x + 12.0, Self::BOX_TOP + 6.0, 120.0, name.to_owned())
                    .text_color(colors.text_2)
                    .into_any_element(),
            );
            let groups = Self::groups(number);
            let last = groups.len().saturating_sub(1);
            let digits = groups.into_iter().enumerate().map(|(index, group)| {
                let lit = appear(now, Self::COMPARE + Self::EACH * nth(index));
                let comma = if index < last { "," } else { "" };
                div()
                    .bg(colors.marker.opacity(lit))
                    .child(format!("{group}{comma}"))
            });
            parts.push(
                pen.at(x + 12.0, Self::BOX_TOP + 27.0, Self::BOX - 24.0, LINE)
                    .flex()
                    .text_size(pen.px(14.0))
                    .line_height(pen.px(LINE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .numbers()
                    .children(digits)
                    .into_any_element(),
            );
        }
        let middle = INSIDE.0 / 2.0;
        parts.push(pen.icon(
            Icon::Equal,
            middle - 9.0,
            Self::BOX_TOP + 18.0,
            18.0,
            colors.positive.opacity(same),
        ));
        parts.push(pen.rule(SIDE, Self::SUM_TOP - 20.0, INSIDE.0 - 2.0 * SIDE));
        parts.extend(self.sum(now, pen));
        parts
    }

    /// The lines of a total, their sum, and the total of the report.
    fn sum(&self, now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let mut parts = Vec::new();
        for (index, [label, number]) in self.lines.iter().enumerate() {
            let y = Self::SUM_TOP + Self::ROW * nth(index);
            let lit = appear(now, self.adds(index));
            parts.push(pen.light(SIDE - 6.0, y, Self::NUMBERS - SIDE + 12.0, lit));
            parts.push(pen.text(SIDE, y, 160.0, label.clone()).into_any_element());
            parts.push(
                pen.text(Self::NUMBERS - 80.0, y, 80.0, number.replace('-', "−"))
                    .text_right()
                    .into_any_element(),
            );
        }
        let y = Self::SUM_TOP + Self::ROW * nth(self.lines.len()) + 6.0;
        parts.push(pen.rule(SIDE, y - 5.0, Self::NUMBERS - SIDE));
        let [label, number] = &self.total;
        let total = [
            pen.text(SIDE, y, 160.0, label.clone()),
            pen.text(Self::NUMBERS - 80.0, y, 80.0, number.clone())
                .text_right(),
        ];
        parts.extend(total.map(|text| text.font_weight(FontWeight::SEMIBOLD).into_any_element()));
        // Our sum comes from the lines and stops beside the total of the report.
        let sum: i64 = self.lines.iter().map(|[_, number]| value(number)).sum();
        let moves = self.adds(self.lines.len()) - 200.0;
        let shown = appear(now, moves);
        let from = y - Self::ROW - 6.0;
        let place = between(from, y, ease(span(now, moves, self.summed())));
        let equal = appear(now, self.summed());
        parts.push(pen.icon(
            Icon::Equal,
            Self::NUMBERS + 16.0,
            y + 2.0,
            14.0,
            colors.positive.opacity(equal),
        ));
        parts.push(
            pen.text(
                Self::NUMBERS + 42.0,
                place,
                70.0,
                group_digits(&sum.to_string()),
            )
            .font_weight(FontWeight::SEMIBOLD)
            .opacity(shown)
            .into_any_element(),
        );
        parts.push(pen.right(INSIDE.0 - SIDE - 12.0, y, equal));
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The steps of the SEC, in the file that the collector reads.
    fn steps() -> Vec<StepKind> {
        #[derive(Deserialize)]
        struct Source {
            pipeline: Steps,
        }
        #[derive(Deserialize)]
        struct Steps {
            steps: Vec<Step>,
        }
        #[derive(Deserialize)]
        struct Step {
            kind: StepKind,
        }
        let text = include_str!("../../../sources/sec/source.toml");
        let source: Source = toml::from_str(text).unwrap();
        source.pipeline.steps.iter().map(|step| step.kind).collect()
    }

    #[test]
    fn every_step_of_the_sec_has_a_scene() {
        for kind in steps() {
            assert!(scene_of("sec", kind).is_some(), "{kind:?}");
        }
        assert!(scene_of("cnbv", StepKind::Search).is_none());
        assert_eq!(READ.len(), EXAMPLES.len());
    }

    #[test]
    fn a_scene_starts_ends_and_goes_away() {
        for kind in steps() {
            let scene = scene_of("sec", kind).unwrap();
            assert_eq!(scene.moment(0.0), (0.0, 0.0));
            assert_eq!(scene.moment(START_DELAY / scene.round()).1, 1.0);
            let held = START_DELAY + scene.length() + END_HOLD / 2.0;
            assert_eq!(scene.moment(held / scene.round()), (scene.length(), 1.0));
            assert_eq!(scene.moment(1.0), (scene.length(), 0.0));
        }
    }

    #[test]
    fn the_example_agrees_with_itself() {
        let example = &READ["sec"];
        let Scene::Read(read) = &example.steps[&StepKind::Read] else {
            panic!("the step reads");
        };
        let Scene::Check(check) = &example.steps[&StepKind::Check] else {
            panic!("the step checks");
        };
        let read_number = whole(&read.rows.last().unwrap()[1], read.scale);
        assert_eq!(read_number, group_digits(&check.ours));
        assert_eq!(check.ours, check.theirs);
        let sum: i64 = check.lines.iter().map(|[_, number]| value(number)).sum();
        assert_eq!(sum, value(&check.total[1]));
        assert!(example.files.iter().any(|file| file.name == read.document));
        assert!(example.files.iter().all(|file| file.checksum.len() == 64));
    }

    #[test]
    fn the_page_of_the_report_has_the_size_of_each_file() {
        let example = &READ["sec"];
        let Scene::Contents(contents) = &example.steps[&StepKind::Page] else {
            panic!("the step looks at a page");
        };
        let rows: Vec<_> = contents
            .tables
            .iter()
            .flat_map(|table| &table.rows)
            .collect();
        let sizes = example.files.iter().filter_map(|file| {
            let row = rows.iter().find(|row| row[1] == file.name)?;
            Some((file.size.to_string(), row[3].clone()))
        });
        let sizes: Vec<_> = sizes.collect();
        // The page does not list the summary of the report.
        assert_eq!(sizes.len(), example.files.len() - 1);
        assert!(sizes.iter().all(|(file, page)| file == page));
    }
}
