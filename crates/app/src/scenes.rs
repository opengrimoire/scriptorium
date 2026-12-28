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

mod pages;
mod stiv;

use pages::{Contents, List, Palette};
use stiv::{Details, Form, Link};

/// The examples of the sources that have one.
const EXAMPLES: [(&str, &str); 2] = [
    ("sec", include_str!("../../../sources/sec/example.toml")),
    ("cnbv", include_str!("../../../sources/cnbv/example.toml")),
];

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
    page: Palette,
    steps: HashMap<StepKind, Scene>,
}

impl Example {
    /// The pages where a person finds the report and reads it.
    fn search_and_report(&self) -> Option<(&Form, &Details)> {
        match (
            self.steps.get(&StepKind::Search)?,
            self.steps.get(&StepKind::Page)?,
        ) {
            (Scene::Form(form), Scene::Details(details)) => Some((form, details)),
            _ => None,
        }
    }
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
    Form(Box<Form>),
    Link(Link),
    Contents(Contents),
    Details(Details),
    Download(Download),
    Save(Save),
    Read(Read),
    Check(Check),
}

/// The files come from the server, one after another.
#[derive(Debug, Deserialize)]
struct Download {
    server: String,
    /// What the last file has inside.
    inside: Option<Inside>,
}

/// The file inside a ZIP, with some of its lines.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inside {
    name: String,
    size: u64,
    lines: Vec<String>,
}

/// The folder with the files and their checksums.
#[derive(Debug, Deserialize)]
struct Save {
    folder: String,
    record: String,
    /// The first bytes of the only file, in rows. The checksum comes from the whole file.
    #[serde(default)]
    bytes: Vec<String>,
}

/// A number of the document becomes a row of data.
#[derive(Debug, Deserialize)]
struct Read {
    title: String,
    scale_note: String,
    rows: Vec<[String; 2]>,
    /// Zeros that the document leaves out, if the file says it. Without it, the mark is the number itself.
    scale: Option<usize>,
    unit: String,
    /// Name of the unit in the file, if it is another one.
    unit_mark: Option<String>,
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
    /// Name of the second number, if it is not the one of ours.
    second: Option<String>,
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
            Scene::List(list) => list.length(),
            Scene::Form(_) => Form::LENGTH,
            Scene::Link(_) => Link::LENGTH,
            Scene::Contents(_) => Contents::LENGTH,
            Scene::Details(_) => Details::LENGTH,
            Scene::Download(download) => download.length(self.example.files.len()),
            Scene::Save(save) => save.starts(self.example.files.len()) + APPEAR,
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
        let page = &self.example.page;
        match self.scene {
            Scene::List(list) => list.draw(page, now, pen),
            Scene::Form(form) => form.draw(page, now, pen),
            Scene::Link(link) => self
                .example
                .search_and_report()
                .map_or_else(Vec::new, |pages| link.draw(pages, page, now, pen)),
            Scene::Contents(contents) => contents.draw(files, page, now, pen),
            Scene::Details(details) => details.draw(page, now, pen),
            Scene::Download(download) => download.draw(files, now, pen),
            Scene::Save(save) => save.draw(files, now, pen),
            Scene::Read(read) => read.draw(page, now, pen),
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

/// A font.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Face {
    /// The one of the app.
    #[default]
    App,
    /// The same widths and shapes as Times and as Arial.
    Serif,
    Sans,
}

impl Face {
    /// The name of the font, if it is not the one of the app.
    const fn family(self) -> Option<&'static str> {
        match self {
            Self::App => None,
            Self::Serif => Some("Liberation Serif"),
            Self::Sans => Some("Liberation Sans"),
        }
    }
}

/// Text with the font of a page.
trait WithFace: Styled + Sized {
    fn face(self, face: Face) -> Self {
        match face.family() {
            Some(family) => self.font_family(family),
            None => self,
        }
    }
}

impl WithFace for Div {}

/// Draws on the stage.
#[derive(Clone, Copy)]
struct Pen {
    /// Real pixels of one pixel of the stage.
    factor: f32,
    colors: Theme,
    face: Face,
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
            face: Face::default(),
            language: language(cx),
            texts: texts(cx),
        }
    }

    fn px(self, length: f32) -> Pixels {
        px(length * self.factor)
    }

    /// The same pen with the font of buttons and lists.
    fn sans(self) -> Self {
        Self {
            face: Face::Sans,
            ..self
        }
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
            .text_color(self.colors.text)
            .face(self.face)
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

    /// The pointer of the mouse at one moment.
    fn pointer(self, stops: &[Stop], now: f32) -> Vec<AnyElement> {
        let Some(first) = stops.first() else {
            return Vec::new();
        };
        let place = Stop::place(stops, now);
        let mut hand = first.hand;
        let mut pressed = 0.0;
        for stop in stops.iter().skip(1) {
            if stop.part(now) > 0.9 {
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

impl Stop {
    /// How much of the way to this place is done, from 0 to 1.
    fn part(&self, now: f32) -> f32 {
        // The travel is slow at both ends, as the movement of a hand.
        let travelled = span(now, self.arrive - TRAVEL, self.arrive);
        0.5 - (std::f32::consts::PI * travelled).cos() / 2.0
    }

    /// Where the pointer is at one moment.
    fn place(stops: &[Self], now: f32) -> (f32, f32) {
        let mut place = stops.first().map_or((0.0, 0.0), |stop| stop.at);
        for stop in stops.iter().skip(1) {
            let part = stop.part(now);
            place = (
                between(place.0, stop.at.0, part),
                between(place.1, stop.at.1, part),
            );
        }
        place
    }

    /// The place where the pointer is at the start.
    fn rest(at: (f32, f32)) -> Self {
        Self {
            at,
            arrive: 0.0,
            press: None,
            hand: false,
        }
    }

    /// Something that the pointer presses after a rest.
    fn press(at: (f32, f32), arrive: f32) -> Self {
        Self {
            at,
            arrive,
            press: Some(arrive + REST),
            hand: true,
        }
    }

    /// A field where the person writes.
    fn write(at: (f32, f32), arrive: f32) -> Self {
        Self {
            at,
            arrive,
            press: Some(arrive),
            hand: false,
        }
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

    /// When all the files are here.
    fn came(files: usize) -> f32 {
        Self::starts(files) - Self::EACH + Self::ASK + Self::COME + APPEAR
    }

    /// When a line of the file inside shows.
    fn shows(files: usize, line: usize) -> f32 {
        Self::came(files) + 800.0 + 350.0 * nth(line)
    }

    /// When everything shows.
    fn length(&self, files: usize) -> f32 {
        self.inside.as_ref().map_or(Self::came(files), |inside| {
            Self::shows(files, inside.lines.len()) + APPEAR
        })
    }

    /// The file inside the last one, and some of its lines.
    fn open(inside: &Inside, files: usize, now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let y = Self::ROWS_TOP + Self::ROW * nth(files);
        let shown = appear(now, Self::came(files) + 300.0);
        let color = colors.text.opacity(shown);
        let top = y + Self::ROW + 6.0;
        let height = LINE * nth(inside.lines.len()) + 12.0;
        let mut parts = vec![
            pen.icon(Icon::Page, SIDE + 20.0, y + 3.0, 12.0, color),
            pen.text(SIDE + 40.0, y, 210.0, inside.name.clone())
                .text_color(color)
                .into_any_element(),
            pen.text(280.0, y, 80.0, size(inside.size))
                .text_right()
                .text_color(color)
                .into_any_element(),
            pen.at(SIDE + 20.0, top, INSIDE.0 - 2.0 * SIDE - 20.0, height)
                .rounded(pen.px(8.0))
                .bg(colors.text.opacity(0.05 * shown))
                .into_any_element(),
        ];
        for (index, line) in inside.lines.iter().enumerate() {
            let y = top + 6.0 + LINE * nth(index);
            let shown = appear(now, Self::shows(files, index));
            parts.push(
                pen.text(SIDE + 30.0, y, 330.0, line.clone())
                    .opacity(shown)
                    .into_any_element(),
            );
        }
        parts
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
        if let Some(inside) = &self.inside {
            parts.extend(Self::open(inside, files.len(), now, pen));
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
    /// How long the program reads a file, and a row of its bytes when they show.
    const TAKES: f32 = 420.0;
    const ROW_TAKES: f32 = 700.0;
    /// Width of a byte.
    const BYTE: f32 = 23.0;

    /// How long the program reads one file.
    fn takes(&self) -> f32 {
        Self::TAKES.max(Self::ROW_TAKES * nth(self.bytes.len()))
    }

    /// When the program starts to read a file.
    fn starts(&self, file: usize) -> f32 {
        300.0 + (self.takes() + 100.0) * nth(file)
    }

    /// The bytes of the file. The ones that the program already read are lit.
    fn content(&self, top: f32, read: f32, pen: Pen) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        for (index, row) in self.bytes.iter().enumerate() {
            let y = top + LINE * nth(index);
            let bytes: Vec<_> = row.split(' ').collect();
            let width = Self::BYTE * nth(bytes.len());
            let part = (read * nth(self.bytes.len()) - nth(index)).clamp(0.0, 1.0);
            parts.push(pen.light(SIDE, y, width * part, 1.0));
            parts.extend(bytes.into_iter().enumerate().map(|(index, byte)| {
                let x = SIDE + Self::BYTE * nth(index);
                pen.text(x, y, Self::BYTE, byte.to_owned())
                    .text_center()
                    .into_any_element()
            }));
        }
        let end = top + LINE * nth(self.bytes.len());
        parts.push(
            pen.text(SIDE, end, Self::BYTE, "…")
                .text_center()
                .into_any_element(),
        );
        parts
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
            let from = self.starts(index);
            let read = span(now, from, from + self.takes());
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
            let done = appear(now, from + self.takes());
            parts.push(pen.right(INSIDE.0 - SIDE - 12.0, y, done));
        }
        let mut y = Self::ROWS_TOP + Self::ROW * nth(files.len());
        if !self.bytes.is_empty() {
            let from = self.starts(0);
            let read = span(now, from, from + self.takes());
            parts.extend(self.content(y + 8.0, read, pen));
            y += LINE * nth(self.bytes.len() + 1) + 16.0;
        }
        let written = appear(now, self.starts(files.len()));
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

    /// Width of the number that the script takes.
    fn width(&self) -> f32 {
        let number = self.rows.last().map_or("", |[_, number]| number.as_str());
        let commas = number.matches(',').count();
        8.0 * nth(number.len() - commas) + 4.0 * nth(commas)
    }

    /// When a field starts to move.
    fn starts(field: usize) -> f32 {
        Self::MOVE.1 + 600.0 + Self::EACH * nth(field)
    }

    fn draw(&self, page: &Palette, now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        // The document keeps its colors in both themes.
        let paper = pen.on(page);
        let mut parts = vec![
            pen.at(0.0, 0.0, INSIDE.0, Self::FIELDS_TOP - 14.0)
                .rounded_t(pen.px(RADIUS.1))
                .bg(page.paper)
                .into_any_element(),
            paper
                .text(SIDE, 10.0, 280.0, self.title.clone())
                .text_size(pen.px(USUAL))
                .font_weight(FontWeight::SEMIBOLD)
                .into_any_element(),
            paper
                .text(Self::NUMBERS - 100.0, 10.0, 100.0, self.scale_note.clone())
                .text_right()
                .into_any_element(),
        ];
        let last = self.rows.len().saturating_sub(1);
        let last_y = Self::ROWS_TOP + LINE * nth(last);
        let lit = appear(now, Self::LIGHT);
        let number_x = Self::NUMBERS - self.width();
        for (index, [label, number]) in self.rows.iter().enumerate() {
            let y = Self::ROWS_TOP + LINE * nth(index) + f32::from(u8::from(index == last));
            if index % 2 == 0 {
                parts.push(
                    pen.at(SIDE - 6.0, y, INSIDE.0 - 2.0 * SIDE + 12.0, LINE)
                        .bg(page.stripe)
                        .into_any_element(),
                );
            }
            if index == last {
                let line = paper.at(number_x - 8.0, last_y, self.width() + 13.0, 1.0);
                parts.push(line.bg(page.text).into_any_element());
                parts.push(paper.light(number_x, last_y + 1.0, self.width() + 5.0, lit));
            }
            let line = [
                paper.text(SIDE, y, 200.0, label.clone()),
                paper
                    .text(Self::NUMBERS - 100.0, y, 100.0, number.clone())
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
            // It leaves with the colors of the document and arrives with ours.
            for (pen, shown) in [(paper, 1.0), (pen, travel)] {
                parts.push(pen.light(x, y, self.width() + 5.0, shown));
                parts.push(
                    pen.text(x + 5.0, y, self.width(), number.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .opacity(shown)
                        .into_any_element(),
                );
            }
        }
        parts
    }

    /// The marks of the number in the file, and the row of data that they become.
    fn fields(&self, number: &str, now: f32, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let day = |day| pen.language.day(day);
        let fields: [(String, &str, String); Self::FIELDS] = [
            (
                self.scale
                    .map(|scale| format!("scale=\"{scale}\""))
                    .unwrap_or_default(),
                pen.texts.number,
                whole(number, self.scale.unwrap_or_default()),
            ),
            (
                format!(
                    "unitRef=\"{}\"",
                    self.unit_mark.as_ref().unwrap_or(&self.unit)
                ),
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
                SIDE + self.width() + 10.0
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
            (self.second.as_deref().unwrap_or(pen.texts.ours), &self.ours),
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

    /// The sources with an example, and their steps in the file that the collector reads.
    fn steps() -> Vec<(&'static str, StepKind)> {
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
        let sources = [
            ("sec", include_str!("../../../sources/sec/source.toml")),
            ("cnbv", include_str!("../../../sources/cnbv/source.toml")),
        ];
        let steps = sources.into_iter().flat_map(|(id, text)| {
            let source: Source = toml::from_str(text).unwrap();
            source
                .pipeline
                .steps
                .into_iter()
                .map(move |step| (id, step.kind))
        });
        // To open the source shows nothing about a report, so its text is enough.
        steps.filter(|(_, kind)| *kind != StepKind::Open).collect()
    }

    #[test]
    fn every_step_has_a_scene() {
        for (source, kind) in steps() {
            assert!(scene_of(source, kind).is_some(), "{source} {kind:?}");
        }
        assert!(scene_of("practice", StepKind::Search).is_none());
        assert!(scene_of("cnbv", StepKind::Open).is_none());
        assert_eq!(READ.len(), EXAMPLES.len());
    }

    #[test]
    fn a_scene_starts_ends_and_goes_away() {
        for (source, kind) in steps() {
            let scene = scene_of(source, kind).unwrap();
            assert_eq!(scene.moment(0.0), (0.0, 0.0));
            assert_eq!(scene.moment(START_DELAY / scene.round()).1, 1.0);
            let held = START_DELAY + scene.length() + END_HOLD / 2.0;
            assert_eq!(scene.moment(held / scene.round()), (scene.length(), 1.0));
            assert_eq!(scene.moment(1.0), (scene.length(), 0.0));
        }
    }

    #[test]
    fn the_steps_of_cnbv_follow_the_same_report() {
        let example = &READ["cnbv"];
        let [
            Scene::Form(form),
            Scene::Link(link),
            Scene::Details(details),
        ] = [StepKind::Search, StepKind::Link, StepKind::Page].map(|kind| &example.steps[&kind])
        else {
            panic!("the steps look at pages");
        };
        let subject = &form.found.rows[form.found.wanted][2];
        assert!(details.browser.address.ends_with(&link.address));
        // What the person writes leaves only the company of the example.
        let company = &form.company;
        let left = company.matches(&company.written);
        assert_eq!(left.len(), 1);
        assert_eq!(company.matches("")[0], &company.items[0]);
        let code = &form.found.rows[form.found.wanted][1];
        assert!(left[0].starts_with(&format!("[{code}]")));
        // The report has the kind that the person chooses.
        assert_eq!(form.period.chosen, 0);
        let kind = &form.kind.items[form.kind.chosen];
        assert!(
            details.parts[0]
                .rows
                .iter()
                .any(|[_, content]| content == kind)
        );
        for part in &details.parts {
            assert!(part.wanted < part.rows.len());
            assert!(part.rows.iter().any(|[_, content]| content == subject));
        }
        // A ZIP starts with these letters, and its first name is the one of the file inside.
        let Scene::Save(save) = &example.steps[&StepKind::Save] else {
            panic!("the step saves");
        };
        let Scene::Download(Download {
            inside: Some(inside),
            ..
        }) = &example.steps[&StepKind::File]
        else {
            panic!("the step downloads a file with another inside");
        };
        let bytes: Vec<_> = save
            .bytes
            .iter()
            .flat_map(|row| row.split(' '))
            .map(|byte| u8::from_str_radix(byte, 16).unwrap())
            .collect();
        assert!(bytes.starts_with(b"PK"));
        assert!(
            bytes
                .windows(inside.name.len())
                .any(|part| part == inside.name.as_bytes())
        );
        assert!(example.files.iter().all(|file| file.checksum.len() == 64));
    }

    #[test]
    fn the_numbers_of_the_sec_agree() {
        let example = &READ["sec"];
        let Scene::Read(read) = &example.steps[&StepKind::Read] else {
            panic!("the step reads");
        };
        let Scene::Check(check) = &example.steps[&StepKind::Check] else {
            panic!("the step checks");
        };
        let read_number = whole(
            &read.rows.last().unwrap()[1],
            read.scale.unwrap_or_default(),
        );
        assert_eq!(read_number, group_digits(&check.ours));
        assert_eq!(check.ours, check.theirs);
        let sum: i64 = check.lines.iter().map(|[_, number]| value(number)).sum();
        assert_eq!(sum, value(&check.total[1]));
        assert!(example.files.iter().any(|file| file.name == read.document));
        assert!(example.files.iter().all(|file| file.checksum.len() == 64));
    }

    #[test]
    fn the_numbers_of_cnbv_agree() {
        let example = &READ["cnbv"];
        let Scene::Read(read) = &example.steps[&StepKind::Read] else {
            panic!("the step reads");
        };
        let Scene::Check(check) = &example.steps[&StepKind::Check] else {
            panic!("the step checks");
        };
        let numbers: Vec<_> = read.rows.iter().map(|[_, number]| value(number)).collect();
        assert_eq!(numbers[0] - numbers[1], numbers[2]);
        assert_eq!(check.ours, check.theirs);
        let sum: i64 = check.lines.iter().map(|[_, number]| value(number)).sum();
        assert_eq!(sum, value(&check.total[1]));
        assert_eq!(whole(&check.total[1], 3), group_digits(&check.ours));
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
