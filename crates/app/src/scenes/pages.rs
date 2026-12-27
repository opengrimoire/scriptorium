//! The pages of the sources, where a person can do the same steps by hand.
//!
//! A page keeps the colors of the real one in both themes, because a person must recognize it.

use gpui::{AnyElement, FontWeight, Hsla, IntoElement, ParentElement, Rgba, Styled};
use serde::Deserialize;

use super::{
    APPEAR, INSIDE, LARGE, LINE, PRESS, Pen, RADIUS, REST, SIDE, SMALL, SavedFile, Stop, TRAVEL,
    USUAL, appear, between, ease, nth, span,
};
use crate::assets::Icon;
use crate::theme::Theme;

/// Height of the tabs of a browser.
const TABS: f32 = 28.0;
/// Height of its address.
const ADDRESS: f32 = 32.0;
/// Where its page starts.
const PAGE: f32 = TABS + ADDRESS;
/// Height of the bar with the name of the page.
const BAR: f32 = 20.0;
/// Where the content of the page starts.
const TOP: f32 = PAGE + BAR;
/// Space under the last line of a page.
const BOTTOM: f32 = 6.0;
/// Height of a button or a field.
const CONTROL: f32 = 18.0;
/// Width of the content, with the space around the text of a row.
const WIDE: f32 = INSIDE.0 - 2.0 * SIDE + 12.0;
/// Between two things that light up.
const EACH: f32 = 180.0;

/// The colors of the pages of a source, as in their real styles.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Palette {
    /// Behind the page, and its text.
    pub paper: Rgba,
    pub text: Rgba,
    /// The bar with the name of the page.
    bar: Rgba,
    on_bar: Rgba,
    /// The names of the columns.
    head: Rgba,
    on_head: Rgba,
    /// Every second row of a table.
    pub stripe: Rgba,
    /// The line between two rows, and the edge of a field.
    line: Rgba,
    edge: Rgba,
    link: Rgba,
    button: Rgba,
    on_button: Rgba,
    /// Behind a form.
    panel: Rgba,
}

impl Pen {
    /// The pen for a page. What the script takes keeps the color of the light theme.
    pub(super) fn on(self, page: &Palette) -> Self {
        let colors = Theme {
            surface: page.paper.into(),
            text: page.text.into(),
            text_2: page.text.into(),
            rule: page.line.into(),
            ..Theme::light()
        };
        Self { colors, ..self }
    }

    /// A part with one color.
    fn fill(self, x: f32, y: f32, width: f32, height: f32, color: impl Into<Hsla>) -> AnyElement {
        self.at(x, y, width, height)
            .bg(color.into())
            .into_any_element()
    }

    /// What is under a place of the page. Lines that are too low do not show.
    fn window(self, top: f32, lines: Vec<AnyElement>) -> AnyElement {
        self.at(0.0, top, INSIDE.0, INSIDE.1 - top)
            .overflow_hidden()
            .children(lines)
            .into_any_element()
    }

    /// A part with an edge.
    fn boxed(self, place: (f32, f32, f32, f32), color: Rgba, edge: Rgba) -> AnyElement {
        self.at(place.0, place.1, place.2, place.3)
            .bg(color)
            .border_1()
            .border_color(edge)
            .into_any_element()
    }
}

/// The window of a browser with the bar of its page.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Browser {
    tab: String,
    address: String,
    bar: String,
}

impl Browser {
    /// The browser follows the theme of the app, and its page does not.
    fn draw(&self, page: &Palette, pen: Pen) -> Vec<AnyElement> {
        let colors = pen.colors;
        let quiet = colors.text_2;
        let dots = (0..3).map(|index| {
            pen.at(INSIDE.0 - 46.0 + 12.0 * nth(index), 10.0, 8.0, 8.0)
                .rounded_full()
                .bg(colors.text.opacity(0.15))
                .into_any_element()
        });
        let middle = TABS + ADDRESS / 2.0;
        let mut parts = vec![
            pen.at(0.0, 0.0, INSIDE.0, TABS)
                .rounded_t(pen.px(RADIUS.1))
                .bg(colors.text.opacity(0.05))
                .into_any_element(),
            pen.at(10.0, 4.0, 124.0, TABS - 4.0)
                .rounded_t(pen.px(8.0))
                .bg(colors.surface)
                .into_any_element(),
            pen.text(20.0, 7.0, 104.0, self.tab.clone())
                .into_any_element(),
            pen.icon(Icon::Plus, 140.0, 9.0, 12.0, quiet),
            pen.icon(Icon::ArrowLeft, 10.0, middle - 6.0, 12.0, quiet),
            pen.icon(
                Icon::ArrowRight,
                30.0,
                middle - 6.0,
                12.0,
                quiet.opacity(0.5),
            ),
            pen.icon(Icon::Reload, 50.0, middle - 5.5, 11.0, quiet),
            pen.at(69.0, middle - 10.0, INSIDE.0 - 99.0, 20.0)
                .rounded_full()
                .bg(colors.text.opacity(0.06))
                .into_any_element(),
            pen.text(79.0, middle - 9.0, INSIDE.0 - 119.0, self.address.clone())
                .text_color(quiet)
                .into_any_element(),
            pen.icon(Icon::Menu, INSIDE.0 - 22.0, middle - 6.0, 12.0, quiet),
            pen.at(0.0, PAGE, INSIDE.0, INSIDE.1 - PAGE)
                .rounded_b(pen.px(RADIUS.1))
                .bg(page.paper)
                .into_any_element(),
            pen.fill(0.0, PAGE, INSIDE.0, BAR, page.bar),
            pen.text(SIDE, PAGE + 1.0, INSIDE.0 - 2.0 * SIDE, self.bar.clone())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(page.on_bar)
                .into_any_element(),
        ];
        parts.extend(dots);
        parts
    }
}

/// A page with all the reports of a company, where a filter leaves only some of them.
#[derive(Debug, Deserialize)]
pub(super) struct List {
    browser: Browser,
    title: String,
    /// The first is the usual one, and the last is the one that the script needs.
    filters: Vec<String>,
    columns: [String; 3],
    all: Vec<[String; 3]>,
    wanted: Vec<[String; 3]>,
}

impl List {
    /// Where the columns start.
    const COLUMNS: [f32; 3] = [SIDE, 130.0, 250.0];
    /// Where the filter starts, and its width before and after the choice.
    const FILTER: (f32, f32) = (130.0, TOP + 7.0);
    const WIDTHS: (f32, f32) = (48.0, 176.0);
    const TABLE_TOP: f32 = TOP + 34.0;
    /// When the pointer arrives at the filter, and when its menu opens.
    const ARRIVE: f32 = 900.0;
    const OPEN: f32 = Self::ARRIVE + REST + PRESS;
    /// When the pointer arrives at the wanted filter, and when that filter works.
    const CHOOSE: f32 = Self::OPEN + 250.0 + TRAVEL;
    const CHOSEN: f32 = Self::CHOOSE + REST + PRESS;
    /// When the first row lights up.
    const LIGHT: f32 = Self::CHOSEN + 600.0;

    /// When all the wanted rows are lit.
    pub(super) fn length(&self) -> f32 {
        Self::LIGHT + EACH * nth(self.wanted.len()) + APPEAR
    }

    pub(super) fn draw(&self, page: &Palette, now: f32, pen: Pen) -> Vec<AnyElement> {
        let mut parts = self.browser.draw(page, pen);
        let pen = pen.on(page);
        parts.push(
            pen.text(SIDE, TOP + 7.0, 110.0, self.title.clone())
                .text_size(pen.px(LARGE))
                .font_weight(FontWeight::SEMIBOLD)
                .into_any_element(),
        );
        for (name, x) in self.columns.iter().zip(Self::COLUMNS) {
            parts.push(
                pen.text(x, Self::TABLE_TOP, 110.0, name.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_any_element(),
            );
        }
        let filtered = now >= Self::CHOSEN;
        let (rows, shown) = if filtered {
            (&self.wanted, appear(now, Self::CHOSEN))
        } else {
            (&self.all, 1.0)
        };
        for (index, row) in rows.iter().enumerate() {
            let y = Self::TABLE_TOP + LINE + LINE * nth(index);
            if index % 2 == 0 {
                parts.push(pen.fill(SIDE - 6.0, y, WIDE, LINE, page.stripe));
            }
            parts.push(pen.rule(SIDE - 6.0, y, WIDE));
            if filtered {
                let lit = appear(now, Self::LIGHT + EACH * nth(index));
                parts.push(pen.light(SIDE - 6.0, y, WIDE, lit));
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
        parts.extend(self.filter(page, now, pen));
        let item = Self::FILTER.1 + CONTROL + LINE * (nth(self.filters.len()) - 0.4);
        let stops = [
            Stop::rest((300.0, TOP + 120.0)),
            Stop::press((Self::FILTER.0 + 36.0, Self::FILTER.1 + 11.0), Self::ARRIVE),
            Stop::press((Self::FILTER.0 + 120.0, item), Self::CHOOSE),
        ];
        parts.extend(pen.pointer(&stops, now));
        parts
    }

    /// The button with the filter of now, and its menu while it is open.
    fn filter(&self, page: &Palette, now: f32, pen: Pen) -> Vec<AnyElement> {
        let (x, y) = Self::FILTER;
        let (name, width) = if now >= Self::CHOSEN {
            (self.filters.last(), Self::WIDTHS.1)
        } else {
            (self.filters.first(), Self::WIDTHS.0)
        };
        let mut parts = vec![
            pen.fill(x, y, width, CONTROL, page.button),
            pen.text(x + 8.0, y, width - 26.0, name.cloned().unwrap_or_default())
                .text_color(page.on_button)
                .into_any_element(),
            pen.icon(
                Icon::Down,
                x + width - 16.0,
                y + 4.0,
                10.0,
                page.on_button.into(),
            ),
        ];
        if (Self::OPEN..Self::CHOSEN).contains(&now) {
            let top = y + CONTROL;
            let height = LINE * nth(self.filters.len()) + 4.0;
            parts.push(pen.boxed((x, top, Self::WIDTHS.1, height), page.paper, page.edge));
            let last = self.filters.len().saturating_sub(1);
            for (index, name) in self.filters.iter().enumerate() {
                let y = top + 2.0 + LINE * nth(index);
                if index == last && now >= Self::CHOOSE {
                    parts.push(pen.fill(x + 1.0, y, Self::WIDTHS.1 - 2.0, LINE, page.stripe));
                }
                parts.push(
                    pen.text(x + 8.0, y, Self::WIDTHS.1 - 16.0, name.clone())
                        .into_any_element(),
                );
            }
        }
        parts
    }
}

/// A page with the files of a report, where the script finds the ones that it needs.
#[derive(Debug, Deserialize)]
pub(super) struct Contents {
    browser: Browser,
    title: String,
    columns: [String; 4],
    pub tables: Vec<Table>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Table {
    name: String,
    pub rows: Vec<[String; 4]>,
}

impl Contents {
    /// Where the columns start.
    const COLUMNS: [f32; 4] = [SIDE, SIDE + 34.0, 236.0, 312.0];
    const WIDTHS: [f32; 4] = [30.0, 180.0, 72.0, 60.0];
    const TABLE_TOP: f32 = TOP + 30.0;
    /// When the first table shows what the script needs.
    const FIRST: f32 = 700.0;
    /// When the page moves, and when it stops.
    const SCROLL: (f32, f32) = (1500.0, 3100.0);
    /// When the last table shows what the script needs.
    const FOUND: f32 = Self::SCROLL.1 + 1200.0;

    /// When all the files are found.
    pub(super) const LENGTH: f32 = Self::FOUND + APPEAR;

    /// The lines over the last table. A table has its name, its columns and its rows.
    fn lines_over(&self) -> usize {
        let over = self.tables.iter().rev().skip(1);
        over.map(|table| table.rows.len() + 2).sum()
    }

    pub(super) fn draw(
        &self,
        files: &[SavedFile],
        page: &Palette,
        now: f32,
        pen: Pen,
    ) -> Vec<AnyElement> {
        let mut parts = self.browser.draw(page, pen);
        let pen = pen.on(page);
        parts.push(
            pen.text(SIDE, TOP + 7.0, 300.0, self.title.clone())
                .text_size(pen.px(LARGE))
                .font_weight(FontWeight::SEMIBOLD)
                .into_any_element(),
        );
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
            lines.push(pen.fill(SIDE - 6.0, y + LINE, WIDE, LINE, page.head));
            lines.extend(Self::row(&self.columns, y + LINE, pen, [page.on_head; 2]));
            y += 2.0 * LINE;
            for (index, row) in table.rows.iter().enumerate() {
                if index % 2 == 1 {
                    lines.push(pen.fill(SIDE - 6.0, y, WIDE, LINE, page.stripe));
                }
                if needed(&row[1]) {
                    let place = in_last.iter().position(|name| *name == row[1]);
                    let from =
                        place.map_or(Self::FIRST, |place| Self::SCROLL.1 + each * nth(place));
                    let lit = appear(now, from);
                    lines.push(pen.light(SIDE - 6.0, y, WIDE, lit));
                    lines.push(pen.right(INSIDE.0 - SIDE - 12.0, y, lit));
                }
                lines.extend(Self::row(row, y, pen, [page.text, page.link]));
                y += LINE;
            }
        }
        parts.push(pen.window(Self::TABLE_TOP, lines));
        parts.extend(pen.pointer(&[Stop::rest((214.0, TOP + 110.0))], now));
        parts
    }

    /// The cells of a row. The name of a file is a link.
    fn row(
        cells: &[String; 4],
        y: f32,
        pen: Pen,
        [text, link]: [Rgba; 2],
    ) -> impl Iterator<Item = AnyElement> {
        let cells = cells.iter().zip(Self::COLUMNS).zip(Self::WIDTHS);
        cells.enumerate().map(move |(index, ((cell, x), width))| {
            let color = if index == 1 { link } else { text };
            let text = pen.text(x, y, width, cell.clone()).text_color(color);
            // Sizes line up at the right.
            let text = if index == 3 { text.text_right() } else { text };
            text.into_any_element()
        })
    }
}

/// The reports that a search found.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Found {
    columns: [String; 3],
    pub rows: Vec<[String; 3]>,
    /// The row of the report of the example.
    pub wanted: usize,
}

impl Found {
    /// Where the columns start, and their width.
    const COLUMNS: [(f32, f32); 3] = [(SIDE, 64.0), (84.0, 52.0), (140.0, 262.0)];

    /// Where a row is.
    fn row(top: f32, index: usize) -> f32 {
        top + LINE + 1.0 + LINE * nth(index)
    }

    fn draw(&self, top: f32, page: &Palette, lit: f32, pen: Pen) -> Vec<AnyElement> {
        let mut parts = vec![pen.fill(SIDE - 6.0, top, WIDE, LINE, page.head)];
        parts.extend(
            self.columns
                .iter()
                .zip(Self::COLUMNS)
                .map(|(name, (x, width))| {
                    pen.text(x, top, width, name.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(page.on_head)
                        .into_any_element()
                }),
        );
        for (index, row) in self.rows.iter().enumerate() {
            let y = Self::row(top, index);
            if index == self.wanted {
                parts.push(pen.light(SIDE - 6.0, y, WIDE, lit));
            }
            for (column, (cell, (x, width))) in row.iter().zip(Self::COLUMNS).enumerate() {
                let color = if column == 2 { page.link } else { page.text };
                parts.push(
                    pen.text(x, y, width, cell.clone())
                        .text_color(color)
                        .into_any_element(),
                );
            }
        }
        parts
    }
}

/// A page with a form, and the reports that it finds.
#[derive(Debug, Deserialize)]
pub(super) struct Form {
    browser: Browser,
    /// The name and the content of each field.
    fields: [[String; 2]; 4],
    button: String,
    pub found: Found,
}

impl Form {
    /// Behind the fields.
    const PANEL: (f32, f32) = (TOP + 5.0, 72.0);
    /// Where each field is, and its width.
    const FIELDS: [(f32, f32, f32); 4] = [
        (SIDE + 4.0, TOP + 6.0, 178.0),
        (SIDE + 194.0, TOP + 6.0, 178.0),
        (SIDE + 4.0, TOP + 40.0, 84.0),
        (SIDE + 98.0, TOP + 40.0, 84.0),
    ];
    const BUTTON: (f32, f32, f32) = (SIDE + 194.0, TOP + 56.0, 90.0);
    const TABLE_TOP: f32 = TOP + 83.0;
    /// When the pointer arrives at the first field, and the time for each field.
    const START: f32 = 700.0;
    const FILL: f32 = 850.0;
    /// How long the text of a field takes.
    const TYPE: f32 = 260.0;
    /// When the pointer arrives at the button.
    const ARRIVE: f32 = Self::START + Self::FILL * 4.0;
    /// When the answer comes, and when the report lights up.
    const ANSWER: f32 = Self::ARRIVE + REST + PRESS + 400.0;
    const LIGHT: f32 = Self::ANSWER + 600.0;

    /// When the report is lit.
    pub(super) const LENGTH: f32 = Self::LIGHT + APPEAR;

    pub(super) fn draw(&self, page: &Palette, now: f32, pen: Pen) -> Vec<AnyElement> {
        let mut parts = self.browser.draw(page, pen);
        let pen = pen.on(page);
        let (top, height) = Self::PANEL;
        parts.push(pen.boxed((SIDE - 6.0, top, WIDE, height), page.panel, page.edge));
        let mut stops = vec![Stop::rest((300.0, TOP + 130.0))];
        for (index, ([name, content], (x, y, width))) in
            self.fields.iter().zip(Self::FIELDS).enumerate()
        {
            let arrive = Self::START + Self::FILL * nth(index);
            stops.push(Stop::write((x + width * 0.7, y + 25.0), arrive));
            parts.push(
                pen.text(x, y - 1.0, width, name.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_any_element(),
            );
            let edge = if (arrive..arrive + Self::FILL).contains(&now) {
                page.text
            } else {
                page.edge
            };
            parts.push(pen.boxed((x, y + 16.0, width, CONTROL - 1.0), page.paper, edge));
            let written = span(now, arrive + PRESS, arrive + PRESS + Self::TYPE);
            // The number of characters is small.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let count = (nth(content.chars().count()) * written).round() as usize;
            let content: String = content.chars().take(count).collect();
            parts.push(
                pen.text(x + 5.0, y + 15.5, width - 8.0, content)
                    .into_any_element(),
            );
        }
        let (x, y, width) = Self::BUTTON;
        parts.push(pen.boxed((x, y, width, CONTROL), page.button, page.edge));
        parts.push(
            pen.text(x, y, width, self.button.clone())
                .text_center()
                .text_color(page.on_button)
                .into_any_element(),
        );
        stops.push(Stop::press((x + width * 0.8, y + 11.0), Self::ARRIVE));
        if now >= Self::ANSWER {
            let lit = appear(now, Self::LIGHT);
            let rows = self.found.draw(0.0, page, lit, pen);
            parts.push(pen.window(Self::TABLE_TOP, rows));
        }
        parts.extend(pen.pointer(&stops, now));
        parts
    }
}

/// The reports of a search, where a click asks for the address of one.
#[derive(Debug, Deserialize)]
pub(super) struct Link {
    browser: Browser,
    pub found: Found,
    /// The name of the window that opens, and the address that it opens.
    window: String,
    address: String,
}

impl Link {
    const TABLE_TOP: f32 = TOP + 6.0;
    const WINDOW: (f32, f32, f32, f32) = (44.0, TOP + 86.0, INSIDE.0 - 88.0, 62.0);
    const ARRIVE: f32 = 1100.0;
    const OPEN: f32 = Self::ARRIVE + REST + PRESS + 300.0;
    const LIGHT: f32 = Self::OPEN + 600.0;

    /// When the address is lit.
    pub(super) const LENGTH: f32 = Self::LIGHT + APPEAR;

    pub(super) fn draw(&self, page: &Palette, now: f32, pen: Pen) -> Vec<AnyElement> {
        let mut parts = self.browser.draw(page, pen);
        let pen = pen.on(page);
        let table = self.found.draw(0.0, page, 1.0, pen);
        parts.push(pen.window(Self::TABLE_TOP, table));
        let opened = appear(now, Self::OPEN);
        if opened > 0.0 {
            let (x, y, width, height) = Self::WINDOW;
            let shade: Hsla = page.text.into();
            parts.push(
                pen.at(0.0, PAGE, INSIDE.0, INSIDE.1 - PAGE)
                    .rounded_b(pen.px(RADIUS.1))
                    .bg(shade.opacity(0.35 * opened))
                    .into_any_element(),
            );
            let lit = appear(now, Self::LIGHT);
            let line = y + 32.0;
            let window = [
                pen.boxed((x, y, width, height), page.paper, page.edge),
                pen.fill(x + 1.0, y + 1.0, width - 2.0, 20.0, page.head),
                pen.text(x + 10.0, y + 2.0, width - 20.0, self.window.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(page.on_head)
                    .into_any_element(),
                pen.light(x + 6.0, line, width - 12.0, lit),
                pen.text(x + 12.0, line, width - 40.0, self.address.clone())
                    .into_any_element(),
                pen.right(x + width - 24.0, line, lit),
            ];
            parts.push(
                pen.at(0.0, 0.0, INSIDE.0, INSIDE.1)
                    .opacity(opened)
                    .children(window)
                    .into_any_element(),
            );
        }
        let row = Found::row(Self::TABLE_TOP, self.found.wanted);
        let stops = [
            Stop::rest((330.0, TOP + 150.0)),
            Stop::press((Found::COLUMNS[2].0 + 110.0, row + 11.0), Self::ARRIVE),
        ];
        parts.extend(pen.pointer(&stops, now));
        parts
    }
}

/// The page of one report, where the script confirms what it is and finds its file.
#[derive(Debug, Deserialize)]
pub(super) struct Details {
    browser: Browser,
    pub parts: Vec<Part>,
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
    const TABLE_TOP: f32 = TOP + 5.0;
    const VALUE: f32 = 178.0;
    /// When the kind of the report lights up.
    const FIRST: f32 = 700.0;
    /// When the page moves, and when it stops.
    const SCROLL: (f32, f32) = (1700.0, 2500.0);
    /// When the file lights up.
    const LAST: f32 = Self::SCROLL.1 + 300.0;

    /// When the file is lit.
    pub(super) const LENGTH: f32 = Self::LAST + APPEAR;

    pub(super) fn draw(&self, page: &Palette, now: f32, pen: Pen) -> Vec<AnyElement> {
        let mut parts = self.browser.draw(page, pen);
        let pen = pen.on(page);
        let count: usize = self.parts.iter().map(|part| part.rows.len() + 1).sum();
        let space = INSIDE.1 - Self::TABLE_TOP - BOTTOM;
        // The page stops at the start of a line.
        let farthest = LINE * (nth(count) - space / LINE).ceil().max(0.0);
        let mut y = between(
            0.0,
            -farthest,
            ease(span(now, Self::SCROLL.0, Self::SCROLL.1)),
        );
        let mut lines = Vec::new();
        for (index, part) in self.parts.iter().enumerate() {
            let lit = appear(now, if index == 0 { Self::FIRST } else { Self::LAST });
            lines.push(
                pen.text(SIDE, y, 300.0, part.name.clone())
                    .into_any_element(),
            );
            y += LINE;
            for (index, [name, content]) in part.rows.iter().enumerate() {
                let wanted = index == part.wanted;
                if index > 0 {
                    lines.push(pen.rule(SIDE - 6.0, y, WIDE));
                }
                if wanted {
                    lines.push(pen.light(SIDE - 6.0, y, WIDE, lit));
                    lines.push(pen.right(INSIDE.0 - SIDE - 12.0, y, lit));
                }
                lines.push(
                    pen.text(SIDE, y, Self::VALUE - SIDE - 6.0, name.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .into_any_element(),
                );
                let color = if wanted && part.link {
                    page.link
                } else {
                    page.text
                };
                let width = INSIDE.0 - Self::VALUE - SIDE - 14.0;
                lines.push(
                    pen.text(Self::VALUE, y, width, content.clone())
                        .text_size(pen.px(SMALL))
                        .text_color(color)
                        .into_any_element(),
                );
                y += LINE;
            }
        }
        parts.push(pen.window(Self::TABLE_TOP, lines));
        parts.extend(pen.pointer(&[Stop::rest((356.0, TOP + 100.0))], now));
        parts
    }
}
