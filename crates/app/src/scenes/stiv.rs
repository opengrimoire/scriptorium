//! The pages of the STIV, the site of CNBV, as a person sees them in a narrow window.
//!
//! The controls, the fonts and what each control does are those of the real pages: the list of
//! companies becomes shorter while the person writes, two fields only let the person choose, and a
//! report opens in a window of the page.

use gpui::{
    AnyElement, Background, Div, FontWeight, Hsla, IntoElement, ParentElement, SharedString,
    Styled, div, linear_color_stop, linear_gradient, prelude::*, rgb,
};
use serde::Deserialize;

use super::pages::{Browser, PAGE, Palette};
use super::{
    APPEAR, INSIDE, LINE, PRESS, Pen, RADIUS, REST, SIDE, Stop, WithFace, appear, between, ease,
    nth, span,
};
use crate::assets::Icon;

/// Heights of the two bands of the header, which stay when the page moves.
const BANDS: (f32, f32) = (18.0, 14.0);
/// Where the part of the page that moves starts, and its height.
const VIEW: f32 = PAGE + BANDS.0 + BANDS.1;
const SEEN: f32 = INSIDE.1 - VIEW;
/// The white column of the page.
const COLUMN: (f32, f32) = (6.0, INSIDE.0 - 12.0);
/// Its content.
const CONTENT: (f32, f32) = (14.0, 376.0);

/// Sizes of the text.
const TITLE: f32 = 13.0;
const LABEL: f32 = 10.5;
const USUAL: f32 = 9.5;
const TINY: f32 = 8.0;

// The colors of the header and of the controls. The others are in the example.
const MAROON: u32 = 0x61_1232;
const WINE: u32 = 0x3a_0b1f;
const WHITE: u32 = 0xff_ffff;
const BLACK: u32 = 0x00_0000;
const AROUND: u32 = 0xe4_e4e4;
const UNDER_BAR: u32 = 0xf0_f0f0;
const FOOTER: u32 = 0xfa_fafa;
const LABELS: u32 = 0x33_3333;
const QUIET: u32 = 0x80_8080;
/// A field with a list where a person can write, and one where a person can only choose.
const COMBO_EDGE: u32 = 0x9f_9f9f;
const SELECT_EDGE: u32 = 0x71_7171;
/// The lists of both, and the item under the pointer.
const COMBO_ITEM: u32 = 0xa0_a0a0;
const OPTIONS: u32 = 0xef_efef;
const OPTION: u32 = 0x19_67d2;
const BUTTON: (u32, u32) = (0xfd_fdfd, 0xe5_e5e5);
const BUTTON_EDGE: u32 = 0x7f_7f7f;
const GROUP: u32 = 0xed_eded;
const HEAD: (u32, u32) = (0xfe_fefe, 0xe8_e8e8);
const HEAD_OF_REPORT: (u32, u32) = (0xfe_fefe, 0xdd_dddd);
const FILTER: u32 = 0xe7_e7e7;
const TABLE_EDGE: u32 = 0x9f_9f9f;
/// What the window with the report covers.
const SHADE: u32 = 0x77_7777;
const WINDOW_EDGE: u32 = 0x8b_8b8b;
const WINDOW_TITLE: u32 = 0x40_4040;

/// A place with its size.
type Place = (f32, f32, f32, f32);

/// One color over another.
fn shaded((from, to): (u32, u32)) -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(rgb(from), 0.0),
        linear_color_stop(rgb(to), 1.0),
    )
}

/// When something that the pointer presses answers.
const fn pressed(arrive: f32) -> f32 {
    arrive + REST + PRESS
}

impl Pen {
    /// Text of a page. What has no space is cut, as in a browser.
    fn print(self, place: Place, size: f32, text: impl Into<SharedString>) -> Div {
        let text = text.into();
        let lines = nth(text.lines().count().max(1));
        self.at(place.0, place.1, place.2, place.3)
            .overflow_hidden()
            .whitespace_nowrap()
            .face(self.face)
            .text_color(self.colors.text)
            .text_size(self.px(size))
            .line_height(self.px(place.3 / lines))
            .child(text)
    }

    /// A link of a page.
    fn link(self, place: Place, size: f32, page: &Palette, text: impl Into<SharedString>) -> Div {
        self.print(place, size, text)
            .font_weight(FontWeight::BOLD)
            .text_color(page.link)
            .underline()
    }

    /// A box with an edge.
    fn cell(self, place: Place, inside: impl Into<Background>, edge: u32) -> AnyElement {
        self.at(place.0, place.1, place.2, place.3)
            .bg(inside.into())
            .border_1()
            .border_color(rgb(edge))
            .into_any_element()
    }

    /// The color behind something that the script takes.
    fn taken(self, place: Place, shown: f32) -> AnyElement {
        self.at(place.0, place.1, place.2, place.3)
            .bg(self.colors.marker.opacity(shown))
            .into_any_element()
    }
}

/// The header of the site, with its two bands.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    /// The two lines of the name of the government.
    government: [String; 2],
    government_links: [String; 2],
    office: String,
    office_links: [String; 2],
}

impl Header {
    fn draw(&self, pen: Pen) -> Vec<AnyElement> {
        let second = PAGE + BANDS.0;
        let white: Hsla = rgb(WHITE).into();
        let mut parts = vec![
            pen.fill(0.0, PAGE, INSIDE.0, BANDS.0, rgb(MAROON)),
            pen.fill(0.0, second, INSIDE.0, BANDS.1, rgb(WINE)),
            pen.icon(Icon::Search, 366.0, PAGE + 4.5, 9.0, white),
        ];
        let texts = [
            (
                (272.0, PAGE, 44.0, BANDS.0),
                USUAL,
                &self.government_links[0],
            ),
            (
                (318.0, PAGE, 44.0, BANDS.0),
                USUAL,
                &self.government_links[1],
            ),
            ((32.0, second, 60.0, BANDS.1), LABEL, &self.office),
            ((290.0, second, 44.0, BANDS.1), USUAL, &self.office_links[0]),
            ((340.0, second, 36.0, BANDS.1), USUAL, &self.office_links[1]),
        ];
        parts.extend(texts.map(|(place, size, text)| {
            pen.print(place, size, text.clone())
                .font_weight(FontWeight::BOLD)
                .text_color(white)
                .into_any_element()
        }));
        // The name of the government is in the other font.
        let [first, second] = &self.government;
        let lines = [
            ((32.0, PAGE + 1.5, 130.0, 7.0), 6.5, first),
            ((32.0, PAGE + 7.0, 130.0, 10.0), 10.0, second),
        ];
        parts.extend(lines.map(|(place, size, text)| {
            pen.sans()
                .print(place, size, text.clone())
                .font_weight(FontWeight::BOLD)
                .text_color(white)
                .into_any_element()
        }));
        parts
    }
}

/// The field with the companies.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Company {
    label: String,
    /// What the person writes.
    pub written: String,
    /// The first items of the list after each letter of the text, in the order of the page.
    pub items: Vec<String>,
}

impl Company {
    /// Items that have space.
    const SHOWN: usize = 7;

    /// The items that have a text, as the page finds them.
    pub(super) fn matches(&self, text: &str) -> Vec<&String> {
        let text = text.to_lowercase();
        self.items
            .iter()
            .filter(|item| item.to_lowercase().contains(&text))
            .take(Self::SHOWN)
            .collect()
    }
}

/// A field where a person can only choose.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Choice {
    label: String,
    pub items: Vec<String>,
    /// The item of the example. The first is the usual one.
    #[serde(default)]
    pub chosen: usize,
}

/// A field with a date, before and after the person writes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Day {
    label: String,
    usual: String,
    written: String,
}

/// What a field shows at one moment.
#[derive(Clone, Default)]
struct Written {
    text: SharedString,
    /// The person works in it.
    active: bool,
    /// All its text is selected.
    selected: bool,
}

impl Written {
    fn usual(text: &str) -> Self {
        Self {
            text: text.to_owned().into(),
            ..Self::default()
        }
    }

    /// A text that a person writes over the usual one, from a press to the end.
    fn over(usual: &str, text: &str, now: f32, press: f32, [from, to]: [f32; 2]) -> Self {
        if now < press {
            return Self::usual(usual);
        }
        if now < from {
            return Self {
                active: true,
                selected: true,
                ..Self::usual(usual)
            };
        }
        // The number of characters is small.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let count = (nth(text.chars().count()) * span(now, from, to)).ceil() as usize;
        Self {
            text: text.chars().take(count).collect::<String>().into(),
            active: true,
            selected: false,
        }
    }
}

/// The reports that a search found.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Found {
    /// What the page says over the names of the columns.
    group: String,
    columns: [String; 3],
    /// A long subject has the lines of the page.
    pub rows: Vec<[String; 3]>,
    /// The row of the report of the example.
    pub wanted: usize,
}

impl Found {
    /// Where the columns start, and their width.
    const COLUMNS: [(f32, f32); 3] = [
        (CONTENT.0, 102.0),
        (CONTENT.0 + 102.0, 54.0),
        (CONTENT.0 + 156.0, 220.0),
    ];
    /// Heights of what is over the rows.
    const GROUP: f32 = 23.0;
    const HEAD: f32 = 16.0;
    const FILTER: f32 = 14.0;
    const ROWS: f32 = Self::GROUP + Self::HEAD + Self::FILTER;
    /// Height of a row with one line, and of another line.
    const ROW: f32 = 16.0;
    const MORE: f32 = 11.0;

    fn height(row: &[String; 3]) -> f32 {
        Self::ROW + Self::MORE * nth(row[2].lines().count().saturating_sub(1))
    }

    /// Where a row is under the top of the table.
    fn row(&self, index: usize) -> f32 {
        let over = self.rows.iter().take(index);
        Self::ROWS + over.map(Self::height).sum::<f32>()
    }

    fn draw(&self, top: f32, page: &Palette, lit: f32, pen: Pen) -> Vec<AnyElement> {
        let (left, width) = CONTENT;
        let head = top + Self::GROUP;
        let filter = head + Self::HEAD;
        let mut parts = vec![
            pen.cell((left, top, width, Self::GROUP), rgb(GROUP), TABLE_EDGE),
            pen.print(
                (left + 5.0, top + 1.5, width - 10.0, 20.0),
                8.5,
                self.group.clone(),
            )
            .text_color(rgb(QUIET))
            .into_any_element(),
            pen.cell((left, filter, width, Self::FILTER), rgb(FILTER), TABLE_EDGE),
        ];
        let sorted = [Some(Icon::SortDown), Some(Icon::SortUp), None];
        for ((name, (x, width)), icon) in self.columns.iter().zip(Self::COLUMNS).zip(sorted) {
            parts.push(pen.cell((x, head, width, Self::HEAD), shaded(HEAD), TABLE_EDGE));
            let space = if icon.is_some() { width - 9.0 } else { width };
            parts.push(
                pen.sans()
                    .print((x, head, space, Self::HEAD), USUAL, name.clone())
                    .font_weight(FontWeight::BOLD)
                    .text_center()
                    .into_any_element(),
            );
            if let Some(icon) = icon {
                parts.push(pen.icon(icon, x + width - 10.0, head + 5.0, 6.0, rgb(LABELS).into()));
            }
        }
        let (x, column) = Self::COLUMNS[1];
        parts.push(pen.cell(
            (x + 1.0, filter + 1.5, column - 2.0, Self::FILTER - 3.0),
            rgb(WHITE),
            COMBO_EDGE,
        ));
        for (index, row) in self.rows.iter().enumerate() {
            parts.extend(self.draw_row(index, row, top, page, lit, pen));
        }
        let height = self.row(self.rows.len()) - Self::ROWS;
        let edge = pen.at(left, top + Self::ROWS, width, height);
        parts.push(
            edge.border_1()
                .border_color(rgb(TABLE_EDGE))
                .into_any_element(),
        );
        parts
    }

    fn draw_row(
        &self,
        index: usize,
        row: &[String; 3],
        top: f32,
        page: &Palette,
        lit: f32,
        pen: Pen,
    ) -> Vec<AnyElement> {
        let (left, width) = CONTENT;
        let y = top + self.row(index);
        let height = Self::height(row);
        let mut parts = Vec::new();
        if index % 2 == 1 {
            let stripe = linear_gradient(
                180.0,
                linear_color_stop(page.stripe, 0.0),
                linear_color_stop(page.paper, 1.0),
            );
            parts.push(pen.at(left, y, width, height).bg(stripe).into_any_element());
        }
        if index == self.wanted {
            parts.push(pen.taken((left, y, width, height), lit));
            parts.push(pen.right(left + width + 0.5, y - 1.0, lit));
        }
        parts.push(pen.rule(left, y, width));
        let [day, company, subject] = row;
        let [(_, day_width), (x, company_width), (last, last_width)] = Self::COLUMNS;
        for x in [x, last] {
            parts.push(pen.fill(x, y, 1.0, height, page.line));
        }
        parts.push(
            pen.print((left, y, day_width, Self::ROW), 9.0, day.clone())
                .text_center()
                .into_any_element(),
        );
        parts.push(
            pen.print((x, y, company_width, Self::ROW), 9.0, company.clone())
                .text_center()
                .into_any_element(),
        );
        parts.push(
            pen.link(
                (last + 2.0, y + 2.0, last_width - 6.0, height - 4.0),
                USUAL,
                page,
                subject.clone(),
            )
            .text_right()
            .into_any_element(),
        );
        parts
    }
}

/// The page with the form, and the reports that it finds.
#[derive(Debug, Deserialize)]
pub(super) struct Form {
    browser: Browser,
    header: Header,
    /// What the gray bar, the title and the box under it say.
    bar: String,
    title: String,
    notice: String,
    pub company: Company,
    pub period: Choice,
    pub kind: Choice,
    days: [Day; 2],
    /// How to write a day.
    hint: String,
    button: String,
    /// The link to another page, and how many reports the table shows.
    viewer: String,
    shown: [String; 3],
    /// While the answer comes.
    loading: String,
    /// The two lines at the end, and the link after them.
    footer: [String; 2],
    footer_link: String,
    pub found: Found,
}

impl Form {
    // Places on the page, from its top.
    const PANEL: Place = (CONTENT.0, 106.0, CONTENT.1, 76.0);
    const COMPANY: Place = (22.0, 122.0, 180.0, 14.0);
    const PERIOD: Place = (207.0, 122.0, 68.0, 14.0);
    const KIND: Place = (279.0, 122.0, 106.0, 14.0);
    const DAYS: [Place; 2] = [(205.0, 151.0, 62.0, 14.0), (272.0, 151.0, 62.0, 14.0)];
    const BUTTON: Place = (161.0, 188.0, 82.0, 14.0);
    const VIEWER: f32 = 207.0;
    const SHOWN: f32 = 214.0;
    const TABLE: f32 = 232.0;
    /// Where the list of the kinds is, and the height of an item of a list.
    const KINDS: (f32, f32) = (94.0, 300.0);
    const ITEM: f32 = 12.5;

    // Times.
    /// How far the page is moved, and when it moves.
    const TO_FORM: (f32, f32, f32) = (98.0, 500.0, 1100.0);
    const TO_TABLE: (f32, f32, f32) = (216.0, 10_700.0, 11_300.0);
    /// When the pointer arrives at the companies, and the person writes.
    const SEARCH: f32 = 1500.0;
    const LETTERS: [f32; 2] = [2400.0, 3100.0];
    /// When it arrives at the only company that is left.
    const COMPANY_ITEM: f32 = 3900.0;
    /// When it arrives at the kinds, and at the wanted one.
    const KIND_FIELD: f32 = 5000.0;
    const KIND_ITEM: f32 = 6300.0;
    /// When it arrives at each day.
    const DAY: [f32; 2] = [7400.0, 8500.0];
    const DAY_WRITTEN: [f32; 2] = [250.0, 550.0];
    const SEND: f32 = 9600.0;
    const ANSWER: f32 = pressed(Self::SEND) + 450.0;
    const LIGHT: f32 = Self::TO_TABLE.2 + 250.0;

    /// When the report is lit.
    pub(super) const LENGTH: f32 = Self::LIGHT + APPEAR;

    fn scrolled(now: f32) -> f32 {
        let (form, from, to) = Self::TO_FORM;
        let there = form * ease(span(now, from, to));
        let (table, from, to) = Self::TO_TABLE;
        between(there, table, ease(span(now, from, to)))
    }

    /// Where a height of the page is on the stage while the person fills the form.
    fn on_stage(y: f32) -> f32 {
        VIEW + y - Self::TO_FORM.0
    }

    /// Where the pointer goes.
    fn stops(&self) -> [Stop; 8] {
        let middle = |place: Place, part: f32| {
            let (x, y, width, height) = place;
            (x + width * part, Self::on_stage(y + height * 0.6))
        };
        let item = |field: Place, x: f32, index: usize| {
            let y = field.1 + field.3 + 1.0 + Self::ITEM * (nth(index) + 0.6);
            (x, Self::on_stage(y))
        };
        [
            Stop::rest((330.0, VIEW + 110.0)),
            Stop::press(middle(Self::COMPANY, 0.6), Self::SEARCH),
            Stop::press(item(Self::COMPANY, 150.0, 0), Self::COMPANY_ITEM),
            Stop::press(middle(Self::KIND, 0.93), Self::KIND_FIELD),
            Stop::press(item(Self::KIND, 230.0, self.kind.chosen), Self::KIND_ITEM),
            Stop::write(middle(Self::DAYS[0], 0.75), Self::DAY[0]),
            Stop::write(middle(Self::DAYS[1], 0.75), Self::DAY[1]),
            Stop::press(middle(Self::BUTTON, 0.8), Self::SEND),
        ]
    }

    pub(super) fn draw(&self, page: &Palette, now: f32, pen: Pen) -> Vec<AnyElement> {
        let stops = self.stops();
        let mut parts = self.page(page, now, pen);
        parts.extend(pen.on(page).pointer(&stops, now));
        parts
    }

    /// The window of the browser at one moment, without the pointer.
    fn page(&self, page: &Palette, now: f32, pen: Pen) -> Vec<AnyElement> {
        let mut parts = self.browser.draw(page, pen);
        let pen = pen.on(page);
        parts.push(
            pen.at(0.0, PAGE, INSIDE.0, INSIDE.1 - PAGE)
                .rounded_b(pen.px(RADIUS.1))
                .bg(rgb(AROUND))
                .into_any_element(),
        );
        parts.push(
            pen.at(COLUMN.0, VIEW, COLUMN.1, SEEN)
                .rounded_b(pen.px(RADIUS.1 - COLUMN.0))
                .bg(page.paper)
                .into_any_element(),
        );
        let mut lines = self.top(page, pen);
        lines.extend(self.form(page, now, pen));
        if now >= Self::ANSWER {
            let lit = appear(now, Self::LIGHT);
            lines.extend(self.found.draw(Self::TABLE, page, lit, pen));
        } else {
            lines.extend(self.bottom(page, pen));
        }
        lines.extend(self.lists(now, pen));
        parts.push(
            pen.at(0.0, VIEW, INSIDE.0, SEEN)
                .overflow_hidden()
                .child(
                    pen.at(0.0, -Self::scrolled(now), INSIDE.0, INSIDE.1)
                        .children(lines),
                )
                .into_any_element(),
        );
        if (pressed(Self::SEND)..Self::ANSWER).contains(&now) {
            let place = (164.0, VIEW + 70.0, 80.0, 24.0);
            parts.push(pen.cell(place, rgb(WHITE), COMBO_EDGE));
            parts.push(
                pen.sans()
                    .print(place, USUAL, self.loading.clone())
                    .text_center()
                    .into_any_element(),
            );
        }
        parts.extend(self.header.draw(pen));
        parts
    }

    /// What is over the form.
    fn top(&self, page: &Palette, pen: Pen) -> Vec<AnyElement> {
        let (left, width) = CONTENT;
        let notice = (left + 20.0, 52.0, width - 40.0, 46.0);
        vec![
            pen.fill(0.0, 0.0, INSIDE.0, 8.0, rgb(AROUND)),
            pen.fill(left, 8.0, width, 15.0, page.bar),
            pen.print((left, 8.0, width, 15.0), TITLE, self.bar.clone())
                .font_weight(FontWeight::BOLD)
                .text_center()
                .text_color(page.on_bar)
                .into_any_element(),
            pen.fill(left, 23.0, width, 6.0, rgb(UNDER_BAR)),
            pen.fill(left, 29.0, width, 1.0, page.edge),
            pen.print(
                (left + 4.0, 33.0, width - 8.0, 16.0),
                TITLE,
                self.title.clone(),
            )
            .font_weight(FontWeight::BOLD)
            .text_color(page.bar)
            .into_any_element(),
            pen.at(notice.0, notice.1, notice.2, notice.3)
                .rounded(pen.px(2.0))
                .bg(page.panel)
                .border_1()
                .border_color(page.edge)
                .into_any_element(),
            pen.print(
                (
                    notice.0 + 4.0,
                    notice.1 + 2.0,
                    notice.2 - 8.0,
                    notice.3 - 4.0,
                ),
                TINY,
                self.notice.clone(),
            )
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(LABELS))
            .into_any_element(),
        ]
    }

    /// The fields and the button.
    fn form(&self, page: &Palette, now: f32, pen: Pen) -> Vec<AnyElement> {
        let (x, y, width, height) = Self::PANEL;
        let mut parts = vec![
            pen.at(x, y, width, height)
                .rounded(pen.px(2.0))
                .bg(page.panel)
                .border_1()
                .border_color(page.edge)
                .into_any_element(),
        ];
        let label = |(x, y, width, _): Place, size: f32, text: &str| {
            pen.print((x, y - 12.0, width, 12.0), size, text.to_owned())
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(LABELS))
                .into_any_element()
        };
        parts.push(label(Self::COMPANY, LABEL, &self.company.label));
        parts.push(label(Self::PERIOD, LABEL, &self.period.label));
        parts.push(label(Self::KIND, LABEL, &self.kind.label));
        parts.extend(combo(Self::COMPANY, self.company_text(now), pen));
        let first = |choice: &Choice| choice.items.first().cloned().unwrap_or_default();
        parts.extend(select(Self::PERIOD, first(&self.period), pen));
        let kind = if now >= pressed(Self::KIND_ITEM) {
            self.kind.items.get(self.kind.chosen).cloned()
        } else {
            None
        };
        parts.extend(select(
            Self::KIND,
            kind.unwrap_or_else(|| first(&self.kind)),
            pen,
        ));
        for ((day, place), arrive) in self.days.iter().zip(Self::DAYS).zip(Self::DAY) {
            parts.push(label(place, 9.0, &day.label));
            let [from, to] = Self::DAY_WRITTEN;
            let written = [arrive + from, arrive + to];
            let press = arrive + PRESS / 2.0;
            let mut text = Written::over(&day.usual, &day.written, now, press, written);
            text.active &= now < arrive + to + REST;
            parts.extend(combo(place, text, pen));
            parts.push(
                pen.print(
                    (place.0, place.1 + 17.0, 62.0, 10.0),
                    TINY,
                    self.hint.clone(),
                )
                .text_color(rgb(LABELS))
                .into_any_element(),
            );
        }
        parts.push(pen.cell(Self::BUTTON, shaded(BUTTON), BUTTON_EDGE));
        parts.push(
            pen.sans()
                .print(Self::BUTTON, 9.0, self.button.clone())
                .text_center()
                .into_any_element(),
        );
        parts.push(
            pen.print((26.0, Self::VIEWER, 10.0, 12.0), 8.0, "►")
                .text_color(rgb(LABELS))
                .into_any_element(),
        );
        parts.push(
            pen.link(
                (36.0, Self::VIEWER, 200.0, 12.0),
                USUAL,
                page,
                self.viewer.clone(),
            )
            .into_any_element(),
        );
        let [before, count, after] = &self.shown;
        for (x, text) in [(278.0, before), (353.0, after)] {
            parts.push(
                pen.print((x, Self::SHOWN, 40.0, 13.0), USUAL, text.clone())
                    .text_color(rgb(LABELS))
                    .into_any_element(),
            );
        }
        parts.extend(combo(
            (311.0, Self::SHOWN, 39.0, 13.0),
            Written::usual(count),
            pen,
        ));
        parts
    }

    /// What the field of the company shows.
    fn company_text(&self, now: f32) -> Written {
        let company = &self.company;
        if now >= pressed(Self::COMPANY_ITEM) {
            let chosen = company.matches(&company.written).first().copied();
            return Written::usual(chosen.map_or("", String::as_str));
        }
        let usual = company.items.first().map_or("", String::as_str);
        let press = pressed(Self::SEARCH);
        Written::over(usual, &company.written, now, press, Self::LETTERS)
    }

    /// The list that is open now. It covers what is under it.
    fn lists(&self, now: f32, pen: Pen) -> Vec<AnyElement> {
        // The item under the pointer.
        let under = |field: Place, now: f32| {
            let (_, y) = Stop::place(&self.stops(), now);
            let top = Self::on_stage(field.1 + field.3 + 1.0);
            // The list has only a few items.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let index = ((y - top) / Self::ITEM).max(0.0) as usize;
            (y >= top).then_some(index)
        };
        if (pressed(Self::SEARCH)..pressed(Self::COMPANY_ITEM)).contains(&now) {
            let written = self.company_text(now);
            let text = if written.selected { "" } else { &written.text };
            let items = self.company.matches(text);
            let (x, y, _, height) = Self::COMPANY;
            let list = List {
                place: (x + 40.0, y + height + 1.0, 300.0),
                colors: [WHITE, COMBO_EDGE, COMBO_ITEM],
                scrolls: items.len() == Company::SHOWN,
                // The usual company is chosen when the list opens.
                on: if written.selected {
                    Some(0)
                } else {
                    under(Self::COMPANY, now)
                },
            };
            return list.draw(&items, pen);
        }
        if (pressed(Self::KIND_FIELD)..pressed(Self::KIND_ITEM)).contains(&now) {
            let items: Vec<_> = self.kind.items.iter().collect();
            let list = List {
                place: (
                    Self::KINDS.0,
                    Self::KIND.1 + Self::KIND.3 + 1.0,
                    Self::KINDS.1,
                ),
                colors: [OPTIONS, SELECT_EDGE, OPTION],
                scrolls: false,
                on: Some(under(Self::KIND, now).unwrap_or(0)),
            };
            return list.draw(&items, pen);
        }
        Vec::new()
    }

    /// What is under the form before the search.
    fn bottom(&self, page: &Palette, pen: Pen) -> Vec<AnyElement> {
        let y = Self::TABLE;
        let line = |under: f32, text: &str| {
            pen.print(
                (CONTENT.0, y + under, CONTENT.1, 9.5),
                TINY,
                text.to_owned(),
            )
            .font_weight(FontWeight::BOLD)
            .text_center()
            .text_color(rgb(QUIET))
        };
        let link = div()
            .text_color(page.link)
            .underline()
            .child(self.footer_link.clone());
        // The end of the page has the corners of the window.
        let height = Self::TO_FORM.0 + SEEN - y;
        vec![
            pen.at(0.0, y, INSIDE.0, height)
                .rounded_b(pen.px(RADIUS.1))
                .bg(rgb(AROUND))
                .into_any_element(),
            pen.fill(COLUMN.0, y, COLUMN.1, 24.0, rgb(FOOTER)),
            pen.fill(COLUMN.0, y, COLUMN.1, 1.0, page.edge),
            line(3.0, &self.footer[0]).into_any_element(),
            line(12.5, &self.footer[1])
                .flex()
                .justify_center()
                .gap(pen.px(3.0))
                .child(link)
                .into_any_element(),
        ]
    }
}

/// An open list of a field.
struct List {
    /// Its corner and its width.
    place: (f32, f32, f32),
    /// Behind it, its edge, and behind the item under the pointer.
    colors: [u32; 3],
    scrolls: bool,
    on: Option<usize>,
}

impl List {
    fn draw(self, items: &[&String], pen: Pen) -> Vec<AnyElement> {
        let (x, y, width) = self.place;
        let [behind, edge, on] = self.colors;
        let pen = pen.sans();
        let height = Form::ITEM * nth(items.len()) + 2.0;
        let mut parts = vec![pen.cell((x, y, width, height), rgb(behind), edge)];
        let bar = if self.scrolls { 9.0 } else { 0.0 };
        for (index, item) in items.iter().enumerate() {
            let place = (
                x + 1.0,
                y + 1.0 + Form::ITEM * nth(index),
                width - 2.0 - bar,
                Form::ITEM,
            );
            let lit = self.on == Some(index);
            if lit {
                parts.push(pen.fill(place.0, place.1, place.2, place.3, rgb(on)));
            }
            let text = (place.0 + 3.0, place.1, place.2 - 3.0, place.3);
            parts.push(
                pen.print(text, 9.0, (*item).clone())
                    .text_color(rgb(if lit { WHITE } else { LABELS }))
                    .into_any_element(),
            );
        }
        if self.scrolls {
            let right = x + width - bar;
            parts.push(
                pen.at(right + 1.5, y + 9.0, 5.0, 9.0)
                    .rounded_full()
                    .bg(rgb(QUIET))
                    .into_any_element(),
            );
            for (icon, y) in [(Icon::Up, y + 1.0), (Icon::Down, y + height - 8.0)] {
                parts.push(pen.icon(icon, right + 0.5, y, 7.0, rgb(QUIET).into()));
            }
        }
        parts
    }
}

/// A field where a person can write or open a list.
fn combo((x, y, width, height): Place, written: Written, pen: Pen) -> Vec<AnyElement> {
    let button = 11.0;
    let left = x + width - button;
    let text = div()
        .whitespace_nowrap()
        .when(written.selected, |text| {
            text.bg(rgb(OPTION)).text_color(rgb(WHITE))
        })
        .child(written.text);
    let caret = div()
        .flex_none()
        .w(pen.px(1.0))
        .h(pen.px(height - 5.0))
        .bg(rgb(BLACK));
    let inside = (x + 3.0, y, width - button - 4.0, height);
    let mut parts = vec![
        pen.cell((x, y, width, height), rgb(WHITE), COMBO_EDGE),
        pen.print(inside, USUAL, "")
            .text_color(rgb(LABELS))
            .flex()
            .items_center()
            .child(text)
            .when(written.active && !written.selected, |line| {
                line.child(caret)
            })
            .into_any_element(),
        pen.cell(
            (left, y, button, height),
            shaded((0xfc_fcfc, 0xd5_d5d5)),
            COMBO_EDGE,
        ),
        pen.icon(
            Icon::Down,
            left + 2.0,
            y + height / 2.0 - 3.5,
            7.0,
            rgb(0x60_6060).into(),
        ),
    ];
    if written.active {
        parts.push(
            pen.at(x, y, width - button, height)
                .rounded(pen.px(2.0))
                .border(pen.px(1.5))
                .border_color(rgb(BLACK))
                .into_any_element(),
        );
    }
    parts
}

/// A field where a person can only choose.
fn select((x, y, width, height): Place, text: String, pen: Pen) -> Vec<AnyElement> {
    let inside = (x + 4.0, y, width - 15.0, height);
    vec![
        pen.at(x, y, width, height)
            .rounded(pen.px(1.0))
            .bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(SELECT_EDGE))
            .into_any_element(),
        pen.print(inside, USUAL, text)
            .text_color(rgb(LABELS))
            .into_any_element(),
        pen.icon(
            Icon::Down,
            x + width - 11.0,
            y + height / 2.0 - 4.0,
            8.0,
            rgb(BLACK).into(),
        ),
    ]
}

/// A click on a report of the search opens it in a window. The script takes the address of that window.
#[derive(Debug, Deserialize)]
pub(super) struct Link {
    /// The name of the window, and its address.
    window: String,
    pub address: String,
}

impl Link {
    const WINDOW: Place = (26.0, PAGE + 8.0, INSIDE.0 - 52.0, 146.0);
    const TITLE: f32 = 17.0;
    /// Size of the page inside the window.
    const PART: f32 = 0.87;
    const TAKEN: (f32, f32) = (INSIDE.1 - 34.0, 24.0);
    const ARRIVE: f32 = 1100.0;
    const OPEN: f32 = pressed(Self::ARRIVE) + 300.0;
    const LIGHT: f32 = Self::OPEN + 900.0;

    /// When the address is lit.
    pub(super) const LENGTH: f32 = Self::LIGHT + APPEAR;

    pub(super) fn draw(
        &self,
        (form, details): (&Form, &Details),
        page: &Palette,
        now: f32,
        ours: Pen,
    ) -> Vec<AnyElement> {
        // It starts where the search ends.
        let mut parts = form.page(page, Form::LENGTH, ours);
        let pen = ours.on(page);
        let opened = appear(now, Self::OPEN);
        if opened > 0.0 {
            let shade: Hsla = rgb(SHADE).into();
            let shade = pen
                .at(0.0, PAGE, INSIDE.0, INSIDE.1 - PAGE)
                .rounded_b(pen.px(RADIUS.1))
                .bg(shade.opacity(0.7));
            let window = self.window(details, page, pen);
            parts.push(
                pen.at(0.0, 0.0, INSIDE.0, INSIDE.1)
                    .opacity(opened)
                    .child(shade)
                    .children(window)
                    .into_any_element(),
            );
        }
        let lit = appear(now, Self::LIGHT);
        if lit > 0.0 {
            parts.push(self.taken(lit, ours));
        }
        let table = &form.found;
        let row = VIEW + Form::TABLE - Form::TO_TABLE.0 + table.row(table.wanted);
        let stops = [
            Stop::rest((250.0, VIEW + 140.0)),
            Stop::press((320.0, row + Found::ROW * 0.6), Self::ARRIVE),
        ];
        parts.extend(pen.pointer(&stops, now));
        parts
    }

    /// The window with the start of the report.
    fn window(&self, details: &Details, page: &Palette, pen: Pen) -> Vec<AnyElement> {
        let (x, y, width, height) = Self::WINDOW;
        let title = (x + 1.0, y + 1.0, width - 2.0, Self::TITLE - 1.0);
        let top = y + Self::TITLE + 3.0;
        let small = Pen {
            factor: pen.factor * Self::PART,
            ..pen
        };
        let inside = width - 14.0;
        vec![
            pen.cell(Self::WINDOW, rgb(WHITE), WINDOW_EDGE),
            pen.fill(title.0, title.1, title.2, title.3, page.head),
            pen.sans()
                .print(
                    (x + 9.0, title.1, 100.0, title.3),
                    USUAL,
                    self.window.clone(),
                )
                .text_color(rgb(WINDOW_TITLE))
                .into_any_element(),
            pen.icon(
                Icon::Close,
                x + width - 14.0,
                y + 4.0,
                9.0,
                rgb(WINDOW_TITLE).into(),
            ),
            pen.at(x + 7.0, top, inside, y + height - top - 2.0)
                .overflow_hidden()
                .children(details.sheet(inside / Self::PART, page, [0.0; 2], small))
                .into_any_element(),
        ]
    }

    /// What the script takes. It is not a part of the page.
    fn taken(&self, shown: f32, pen: Pen) -> AnyElement {
        let (y, height) = Self::TAKEN;
        let (x, width) = (Self::WINDOW.0, Self::WINDOW.2);
        let line = (height - LINE) / 2.0;
        pen.at(x, y, width, height)
            .rounded(pen.px(8.0))
            .bg(pen.colors.surface)
            .opacity(shown)
            .child(pen.light(5.0, line, width - 10.0, 1.0))
            .child(pen.icon(Icon::Link, 11.0, line + 3.0, 12.0, pen.colors.text))
            .child(pen.text(29.0, line, width - 54.0, self.address.clone()))
            .child(pen.right(width - 21.0, line, 1.0))
            .into_any_element()
    }
}

/// The page of one report, where the script confirms what it is and finds its file.
#[derive(Debug, Deserialize)]
pub(super) struct Details {
    pub browser: Browser,
    title: String,
    pub parts: [Part; 2],
    /// The link to another page.
    viewer: String,
}

/// Some lines of the page, under a name.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Part {
    name: String,
    pub rows: Vec<[String; 2]>,
    /// The row that the script looks at.
    pub wanted: usize,
    /// The content of that row opens something.
    #[serde(default)]
    link: bool,
}

impl Details {
    const ROW: f32 = 13.0;
    /// Where the panel starts, and the part of the width with the names of each table.
    const PANEL: f32 = 19.0;
    const NAMES: [f32; 2] = [0.375, 0.4];
    /// When the kind of the report lights up, and when its file does.
    const FIRST: f32 = 700.0;
    const LAST: f32 = 1700.0;

    /// When the file is lit.
    pub(super) const LENGTH: f32 = Self::LAST + APPEAR;

    pub(super) fn draw(&self, page: &Palette, now: f32, pen: Pen) -> Vec<AnyElement> {
        let mut parts = self.browser.draw(page, pen);
        let pen = pen.on(page);
        let lit = [Self::FIRST, Self::LAST].map(|from| appear(now, from));
        let (left, width) = (SIDE - 4.0, INSIDE.0 - 2.0 * SIDE + 8.0);
        parts.push(
            pen.at(left, PAGE + 3.0, width, INSIDE.1 - PAGE - 3.0)
                .overflow_hidden()
                .children(self.sheet(width, page, lit, pen))
                .into_any_element(),
        );
        parts.extend(pen.pointer(&[Stop::rest((330.0, PAGE + 116.0))], now));
        parts
    }

    /// The page from its corner, with a width.
    fn sheet(&self, width: f32, page: &Palette, lit: [f32; 2], pen: Pen) -> Vec<AnyElement> {
        let rows: usize = self.parts.iter().map(|part| part.rows.len() + 1).sum();
        let height = Self::ROW * nth(rows) + 34.0;
        let mut parts = vec![
            pen.print((0.0, 1.0, width, 16.0), 11.5, self.title.clone())
                .font_weight(FontWeight::BOLD)
                .text_color(page.bar)
                .into_any_element(),
            pen.at(0.0, Self::PANEL, width, height)
                .rounded(pen.px(2.0))
                .bg(page.panel)
                .border_1()
                .border_color(page.edge)
                .into_any_element(),
        ];
        let (left, width) = (4.0, width - 8.0);
        let mut y = Self::PANEL + 4.0;
        for ((part, names), lit) in self.parts.iter().zip(Self::NAMES).zip(lit) {
            let middle = left + width * names;
            parts.push(
                pen.at(left, y, width, Self::ROW)
                    .bg(shaded(HEAD_OF_REPORT))
                    .border_1()
                    .border_color(page.edge)
                    .into_any_element(),
            );
            parts.push(
                pen.print((left, y, width, Self::ROW), USUAL, part.name.clone())
                    .font_weight(FontWeight::BOLD)
                    .text_center()
                    .into_any_element(),
            );
            y += Self::ROW;
            let top = y;
            for (index, [name, content]) in part.rows.iter().enumerate() {
                let wanted = index == part.wanted;
                if wanted {
                    parts.push(pen.taken((left, y, width, Self::ROW), lit));
                    parts.push(pen.right(left + width - 14.0, y - 2.5, lit));
                }
                let color = if wanted && part.link {
                    page.link
                } else {
                    page.text
                };
                parts.push(pen.fill(left, y + Self::ROW - 1.0, width, 1.0, page.edge));
                parts.push(
                    pen.print(
                        (left + 3.0, y, middle - left - 4.0, Self::ROW),
                        USUAL,
                        name.clone(),
                    )
                    .font_weight(FontWeight::BOLD)
                    .into_any_element(),
                );
                parts.push(
                    pen.print(
                        (middle + 3.0, y, left + width - middle - 4.0, Self::ROW),
                        USUAL,
                        content.clone(),
                    )
                    .text_color(color)
                    .into_any_element(),
                );
                y += Self::ROW;
            }
            for x in [left, middle, left + width - 1.0] {
                parts.push(pen.fill(x, top, 1.0, y - top, page.edge));
            }
            y += 7.0;
        }
        parts.push(
            pen.print((left + 14.0, y, 10.0, Self::ROW), 8.0, "►")
                .text_color(rgb(LABELS))
                .into_any_element(),
        );
        parts.push(
            pen.print(
                (left + 24.0, y, 220.0, Self::ROW),
                USUAL,
                self.viewer.clone(),
            )
            .text_color(page.link)
            .into_any_element(),
        );
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::TRAVEL;

    #[test]
    fn the_pointer_has_time_to_arrive() {
        // When the pointer arrives at each place, and when the person is done there.
        let written = |arrive: f32| arrive + Form::DAY_WRITTEN[1];
        let places = [
            (Form::SEARCH, Form::LETTERS[1]),
            (Form::COMPANY_ITEM, pressed(Form::COMPANY_ITEM)),
            (Form::KIND_FIELD, pressed(Form::KIND_FIELD)),
            (Form::KIND_ITEM, pressed(Form::KIND_ITEM)),
            (Form::DAY[0], written(Form::DAY[0])),
            (Form::DAY[1], written(Form::DAY[1])),
            (Form::SEND, pressed(Form::SEND)),
        ];
        for pair in places.windows(2) {
            assert!(pair[1].0 - TRAVEL >= pair[0].1);
        }
        assert!(Form::TO_FORM.2 <= Form::SEARCH);
        assert!(Form::ANSWER <= Form::TO_TABLE.1);
    }
}
