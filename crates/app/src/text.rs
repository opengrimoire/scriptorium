//! A whole text of a report, in a dialog over its table.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, FontWeight, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, Styled, Task, Window, div, prelude::*,
};
use scriptorium_protocol::{Ask, Block, FailureKind, Reply, ReportKey, Text, TextCell};

use crate::assets::Icon;
use crate::language::texts;
use crate::scroll::{Area, Scroll, Scrollbar};
use crate::store::Store;
use crate::theme::{theme, u};
use crate::ui::{Button, CLOSE_SPACE, Look, PATIENCE, TextStyles, icon, modal};

/// Width of the dialog, which is good for reading, and the most that a table can give it.
const WIDTH: (f32, f32) = (760.0, 1200.0);
/// Space at each side of the text.
const SIDE: f32 = 24.0;
/// Width of the marks of a list.
const MARK: f32 = 28.0;
/// Width of a character of a table, more or less.
const CHARACTER: f32 = 7.2;
/// Space at each side of a cell.
const CELL_SIDE: f32 = 8.0;
/// Fewest and most characters on a line of a column.
const COLUMN: (usize, usize) = (3, 40);

/// Closes the dialog.
type Close = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the person asked to read.
pub struct Wanted {
    pub report: ReportKey,
    /// Number of the fact.
    pub fact: usize,
    /// The name of the row.
    pub title: SharedString,
    pub period: SharedString,
}

/// A table, ready to draw.
struct Grid {
    rows: Vec<Vec<TextCell>>,
    columns: Vec<Column>,
    /// The place of a table that is wider than the dialog.
    place: ScrollHandle,
}

/// A column of a table.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Column {
    width: f32,
    /// Its numbers are at the right.
    numbers: bool,
}

/// A part of the text, ready to draw.
enum Part {
    Paragraph {
        text: SharedString,
        strong: bool,
    },
    Item {
        mark: SharedString,
        text: SharedString,
    },
    Table(Grid),
    Picture,
}

/// What the dialog has.
enum Content {
    /// Nothing yet, and it probably comes at once. There is no dialog.
    Soon,
    /// The person has to wait.
    Waiting,
    Here {
        parts: Vec<Part>,
        cut: bool,
    },
    Failed(FailureKind),
}

/// The dialog.
pub struct TextView {
    title: SharedString,
    period: SharedString,
    content: Content,
    focus: FocusHandle,
    /// What had the focus before.
    before: Option<FocusHandle>,
    place: ScrollHandle,
    close: Close,
    _answer: Task<()>,
    _patience: Task<()>,
}

impl TextView {
    /// Asks for a text. The dialog appears when the text is here, or when the wait is real.
    pub fn new(
        store: &Entity<Store>,
        wanted: Wanted,
        close: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let before = window.focused(cx);
        window.focus(&focus, cx);
        let ask = Ask::Text {
            report: wanted.report,
            fact: wanted.fact,
        };
        let store = store.clone();
        let answer = cx.spawn(async move |this, cx| {
            let content = match store.update(cx, |store, _| store.ask(ask)).await {
                Ok(Reply::Text(text)) => Content::of(text),
                Ok(_) => Content::Failed(FailureKind::Unknown),
                Err(failure) => Content::Failed(failure.kind),
            };
            // The dialog can be closed already.
            let _ = this.update(cx, |this, cx| {
                this.content = content;
                cx.notify();
            });
        });
        let patience = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            // The dialog can be closed already.
            let _ = this.update(cx, |this, cx| {
                if matches!(this.content, Content::Soon) {
                    this.content = Content::Waiting;
                    cx.notify();
                }
            });
        });
        Self {
            title: wanted.title,
            period: wanted.period,
            content: Content::Soon,
            focus,
            before,
            place: ScrollHandle::new(),
            close: Rc::new(close),
            _answer: answer,
            _patience: patience,
        }
    }

    /// What had the focus before the dialog.
    pub fn before(&self) -> Option<&FocusHandle> {
        self.before.as_ref()
    }

    /// What scrolls with the keys.
    pub fn areas(&self) -> Vec<Area> {
        let mut areas = vec![Area::Handle(self.place.clone())];
        // With more tables, the keys cannot know which one the person wants.
        let mut tables = self.content.tables();
        if let (Some(table), None) = (tables.next(), tables.next()) {
            areas.push(Area::Handle(table.place.clone()));
        }
        areas
    }

    fn body(&self, cx: &App) -> AnyElement {
        let colors = theme(cx);
        let texts = texts(cx);
        let message = |text: &'static str| {
            div()
                .px(u(SIDE))
                .pb(u(SIDE))
                .text_color(colors.text_2)
                .child(text)
                .into_any_element()
        };
        let (parts, cut) = match &self.content {
            Content::Soon => return div().into_any_element(),
            Content::Waiting => return message(texts.loading),
            Content::Failed(kind) => return message(texts.failure(*kind)),
            Content::Here { parts, cut } => (parts, *cut),
        };
        let area = div()
            .id("text")
            .flex()
            .flex_col()
            .gap(u(10.0))
            .px(u(SIDE))
            .pb(u(SIDE))
            .children(
                parts
                    .iter()
                    .enumerate()
                    .map(|(index, part)| part.draw(index, cx)),
            )
            .when(cut, |area| {
                area.child(div().note().text_color(colors.text_2).child(texts.text_cut))
            });
        Scroll::new("text-scroll", area)
            .track(&self.place)
            .floating()
            .into_any_element()
    }
}

impl Render for TextView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if matches!(self.content, Content::Soon) {
            return div().into_any_element();
        }
        let widest = self
            .content
            .tables()
            .map(Grid::width)
            .fold(0.0_f32, f32::max);
        let close = self.close.clone();
        let press = move |_: &ClickEvent, window: &mut Window, cx: &mut App| close(window, cx);
        let panel = div()
            .id("text-dialog")
            .relative()
            .flex()
            .flex_col()
            .w(u((widest + 2.0 * SIDE).clamp(WIDTH.0, WIDTH.1)))
            .body()
            .child(
                div()
                    .flex_none()
                    .pl(u(SIDE))
                    .pr(u(SIDE + CLOSE_SPACE))
                    .pt(u(18.0))
                    .pb(u(14.0))
                    .child(div().section().child(self.title.clone()))
                    .child(
                        div()
                            .note()
                            .text_color(theme(cx).text_2)
                            .child(self.period.clone()),
                    ),
            )
            .child(self.body(cx))
            .child(
                div().absolute().top(u(12.0)).right(u(16.0)).child(
                    Button::icon("close-text", Icon::Close, texts(cx).close)
                        .look(Look::Quiet)
                        .on_press(press.clone()),
                ),
            );
        modal(self.title.clone(), &self.focus, panel, press, window, cx)
    }
}

impl Content {
    fn of(text: Text) -> Self {
        let parts = text.blocks.into_iter().map(Part::of).collect();
        Self::Here {
            parts,
            cut: text.cut,
        }
    }

    fn tables(&self) -> impl Iterator<Item = &Grid> {
        let parts = match self {
            Self::Here { parts, .. } => parts.as_slice(),
            _ => &[],
        };
        parts.iter().filter_map(|part| match part {
            Part::Table(grid) => Some(grid),
            _ => None,
        })
    }
}

impl Part {
    fn of(block: Block) -> Self {
        match block {
            Block::Paragraph { text, strong } => Self::Paragraph {
                text: text.into(),
                strong,
            },
            Block::Item { number, text } => Self::Item {
                mark: number
                    .map_or_else(|| "•".to_owned(), |number| format!("{number}."))
                    .into(),
                text: text.into(),
            },
            Block::Table { rows } => Self::Table(Grid {
                columns: columns(&rows),
                rows,
                place: ScrollHandle::new(),
            }),
            Block::Picture => Self::Picture,
        }
    }

    fn draw(&self, index: usize, cx: &App) -> AnyElement {
        let colors = theme(cx);
        match self {
            Self::Paragraph { text, strong } => div()
                .when(*strong, |line| line.font_weight(FontWeight::SEMIBOLD))
                .child(text.clone())
                .into_any_element(),
            Self::Item { mark, text } => div()
                .flex()
                .child(
                    div()
                        .flex_none()
                        .w(u(MARK))
                        .text_color(colors.text_2)
                        .child(mark.clone()),
                )
                .child(div().flex_1().min_w_0().child(text.clone()))
                .into_any_element(),
            Self::Table(grid) => grid.draw(index, cx),
            Self::Picture => div()
                .flex()
                .items_center()
                .gap(u(6.0))
                .note()
                .text_color(colors.text_2)
                .child(icon(Icon::Page).size(u(14.0)))
                .child(texts(cx).text_picture)
                .into_any_element(),
        }
    }
}

impl Grid {
    fn width(&self) -> f32 {
        self.columns.iter().map(|column| column.width).sum()
    }

    fn draw(&self, index: usize, cx: &App) -> AnyElement {
        let colors = theme(cx);
        let rows = self.rows.iter().map(|row| {
            let mut left = self.columns.as_slice();
            let cells = row.iter().map(|cell| {
                let (inside, after) = left.split_at(cell.columns.min(left.len()));
                left = after;
                let numbers = !inside.is_empty() && inside.iter().all(|column| column.numbers);
                div()
                    .flex_none()
                    .w(u(inside.iter().map(|column| column.width).sum()))
                    .px(u(CELL_SIDE))
                    .py(u(4.0))
                    .when(cell.strong, |cell| cell.font_weight(FontWeight::SEMIBOLD))
                    .when(numbers && cell.columns == 1, Styled::text_right)
                    .when(numbers && cell.columns > 1, Styled::text_center)
                    .child(SharedString::from(cell.text.clone()))
            });
            div()
                .flex()
                .border_b_1()
                .border_color(colors.rule)
                .children(cells)
        });
        // The scrollbar has its own space under the table, so it never covers a number.
        div()
            .relative()
            .flex_none()
            .pb(u(12.0))
            .child(
                div()
                    .id(("text-table", index))
                    .w_full()
                    .overflow_x_scroll()
                    // The wheel moves the text, not the table.
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.place)
                    .note()
                    .numbers()
                    .child(
                        div()
                            .w(u(self.width()))
                            .border_t_1()
                            .border_color(colors.rule)
                            .children(rows),
                    ),
            )
            .child(Scrollbar::new(("text-table-bar", index), &self.place).horizontal())
            .into_any_element()
    }
}

/// Finds how wide each column has to be, and which ones have numbers.
fn columns(rows: &[Vec<TextCell>]) -> Vec<Column> {
    #[derive(Clone, Default)]
    struct Found {
        longest: usize,
        numbers: usize,
        words: usize,
    }
    let count = rows
        .iter()
        .map(|row| row.iter().map(|cell| cell.columns).sum())
        .max()
        .unwrap_or(0);
    let mut found = vec![Found::default(); count];
    for row in rows {
        let mut place = 0;
        for cell in row {
            if cell.columns == 1 && !cell.text.is_empty() {
                let column = &mut found[place];
                column.longest = column.longest.max(longest_line(&cell.text));
                if is_number(&cell.text) {
                    column.numbers += 1;
                } else {
                    column.words += 1;
                }
            }
            place += cell.columns;
        }
    }
    let characters = |column: &Found| column.longest.clamp(COLUMN.0, COLUMN.1);
    let width = |characters: usize| {
        // A text is short enough for an exact number.
        #[allow(clippy::cast_precision_loss)]
        let characters = characters as f32;
        characters * CHARACTER + 2.0 * CELL_SIDE
    };
    // The columns with long words share what is left of the dialog.
    let used: f32 = found.iter().map(|column| width(characters(column))).sum();
    let long = found.iter().filter(|column| column.longest > COLUMN.1);
    #[allow(clippy::cast_precision_loss)]
    let share = (WIDTH.0 - 2.0 * SIDE - used).max(0.0) / long.count().max(1) as f32;
    found
        .into_iter()
        .map(|column| Column {
            width: (width(characters(&column)) + share).min(width(column.longest.max(COLUMN.0))),
            numbers: column.numbers > 0 && column.numbers >= column.words,
        })
        .collect()
}

fn longest_line(text: &str) -> usize {
    text.lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0)
}

/// Tells whether a cell has a number, as a company writes it, or the line that means zero.
fn is_number(text: &str) -> bool {
    text.chars()
        .all(|sign| sign.is_ascii_digit() || sign.is_whitespace() || "$€%.,()+-–—−*".contains(sign))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(text: &str, columns: usize) -> TextCell {
        TextCell {
            text: text.to_owned(),
            strong: false,
            columns,
        }
    }

    #[test]
    fn a_column_is_as_wide_as_its_words() {
        let long = "a".repeat(COLUMN.1 * 2);
        let found = columns(&[
            vec![cell("", 1), cell("A title over two columns", 2)],
            vec![cell(&long, 1), cell("2025", 1), cell("Notes", 1)],
            vec![cell("Debt", 1), cell("(1,250)", 1), cell("One\nThree", 1)],
        ]);
        let of = |characters: f32, numbers| Column {
            width: characters * CHARACTER + 2.0 * CELL_SIDE,
            numbers,
        };
        // The first one gets what is left, up to its own length.
        assert_eq!(found, [of(80.0, false), of(7.0, true), of(5.0, false)]);
        assert!(columns(&[]).is_empty());
    }

    #[test]
    fn a_number_can_have_signs_but_not_words() {
        for text in ["1,250", "(35)", "$ 7.5", "12 %", "–"] {
            assert!(is_number(text), "{text}");
        }
        for text in ["2T 2025", "Debt"] {
            assert!(!is_number(text), "{text}");
        }
    }
}
