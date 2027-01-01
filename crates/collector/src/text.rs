//! Reads a text of a report, which can be a part of a page, into paragraphs, lists and tables.
//!
//! It is not a browser. It keeps the words and their order, and it leaves out the design, the links and the pictures.

use std::mem;

use scriptorium_protocol::{Block, Text, TextCell};

use crate::html::{Piece, decode, pieces};

/// Longest text of one line, in characters. A table can show it without another view.
const LONGEST_LINE: usize = 80;
/// Longest whole text, in bytes.
const LONGEST: usize = 2 * 1024 * 1024;
/// Most columns of a table.
const COLUMNS: usize = 64;
/// Most cells of all the tables of a text.
const CELLS: usize = 50_000;
/// Most paragraphs, items, tables and pictures of a text.
const BLOCKS: usize = 20_000;
/// Most elements that can be inside each other.
const DEPTH: usize = 256;
/// Elements that never have an end.
const WITHOUT_END: [&str; 8] = ["area", "br", "col", "hr", "img", "input", "link", "meta"];
/// Elements that start another line.
const LINES: [&str; 12] = [
    "p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "hr",
];
/// Elements whose words are not for people.
const HIDDEN: [&str; 4] = ["style", "script", "title", "xml"];

/// Reads a text.
#[must_use]
pub fn read(text: &str) -> Text {
    let mut reader = Reader::default();
    if !has_tags(text) {
        for line in text.lines() {
            if reader.is_full() {
                reader.cut = true;
                break;
            }
            reader.add(line);
            reader.end_block();
        }
        return reader.finish();
    }
    for piece in pieces(text) {
        if reader.is_full() {
            reader.cut = true;
            break;
        }
        match piece {
            Piece::Words(words) => reader.add(words),
            Piece::Start(name, tag) => reader.start(
                &name,
                tag.attribute("style").as_deref().unwrap_or_default(),
                |name| tag.attribute(name)?.trim().parse().ok(),
            ),
            Piece::End(name) => reader.end(&name),
        }
    }
    reader.finish()
}

/// Tells whether a text is only one line, which a table can show.
#[must_use]
pub fn is_line(text: &Text) -> bool {
    match text.blocks.as_slice() {
        [] => true,
        [Block::Paragraph { text, .. }] => {
            !text.contains('\n') && text.chars().count() <= LONGEST_LINE
        }
        _ => false,
    }
}

/// Returns only the words of a text, in one line.
#[must_use]
pub fn words(text: &Text) -> String {
    let mut words: Vec<&str> = Vec::new();
    for block in &text.blocks {
        match block {
            Block::Paragraph { text, .. } | Block::Item { text, .. } => {
                words.extend(text.split_whitespace());
            }
            Block::Table { rows } => {
                let cells = rows.iter().flatten();
                words.extend(cells.flat_map(|cell| cell.text.split_whitespace()));
            }
            Block::Picture => {}
        }
    }
    words.join(" ")
}

/// Tells whether a text is a part of a page. A sign such as "less than" is not a tag.
fn has_tags(text: &str) -> bool {
    text.split('<').skip(1).any(|after| {
        after
            .strip_prefix('/')
            .unwrap_or(after)
            .starts_with(|next: char| next.is_ascii_alphabetic())
    })
}

/// Words that are not complete yet.
#[derive(Default)]
struct Words {
    text: String,
    /// The last sign was a space, which counts only if more words follow.
    space: bool,
    strong: bool,
    plain: bool,
}

impl Words {
    fn add(&mut self, words: &str, strong: bool) {
        for next in decode(words).chars() {
            if next.is_whitespace() {
                self.space = true;
                continue;
            }
            // It has no width and no meaning here.
            if matches!(next, '\u{200b}' | '\u{feff}' | '\u{ad}') || next.is_control() {
                continue;
            }
            if self.space && !self.text.is_empty() && !self.text.ends_with('\n') {
                self.text.push(' ');
            }
            self.space = false;
            self.text.push(next);
            if strong {
                self.strong = true;
            } else {
                self.plain = true;
            }
        }
    }

    /// Another line starts, if this one has words.
    fn end_line(&mut self) {
        self.space = false;
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }

    /// Another line starts. Two breaks leave an empty line.
    fn add_break(&mut self) {
        self.space = false;
        if !self.text.is_empty() && !self.text.ends_with("\n\n") {
            self.text.push('\n');
        }
    }

    /// Returns the words and whether all of them are bold.
    fn take(&mut self) -> (String, bool) {
        let words = mem::take(self);
        (
            words.text.trim_end().to_owned(),
            words.strong && !words.plain,
        )
    }
}

/// A list that is open.
struct List {
    /// The number of the next item, if it has numbers.
    next: Option<u32>,
}

/// A cell with its place in the table.
struct Placed {
    column: usize,
    columns: usize,
    text: String,
    strong: bool,
}

/// A table that is open.
#[derive(Default)]
struct Grid {
    rows: Vec<Vec<Placed>>,
    /// How many more rows each column is taken by a cell from above.
    taken: Vec<usize>,
    /// The column and the width of the open cell.
    cell: Option<(usize, usize)>,
    /// Tables inside this one. Their words belong to the cell.
    inside: usize,
    /// Pictures in the cells. The text says after the table that they are there.
    pictures: usize,
}

#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    /// The open elements, and whether their words are bold.
    open: Vec<(String, bool)>,
    /// Open elements whose words are not for people.
    hidden: usize,
    lists: Vec<List>,
    /// The number of an item without words yet.
    item: Option<Option<u32>>,
    words: Words,
    grid: Option<Grid>,
    size: usize,
    cells: usize,
    cut: bool,
}

impl Reader {
    fn is_full(&self) -> bool {
        self.size > LONGEST || self.blocks.len() > BLOCKS || self.cells > CELLS
    }

    fn is_strong(&self) -> bool {
        self.open.last().is_some_and(|(_, strong)| *strong)
    }

    fn add(&mut self, words: &str) {
        // The words between the cells of a table are only its form.
        let outside_cell = self.grid.as_ref().is_some_and(|grid| grid.cell.is_none());
        if self.hidden > 0 || (outside_cell && words.trim().is_empty()) {
            return;
        }
        let mut end = words.len().min(LONGEST.saturating_sub(self.size));
        while !words.is_char_boundary(end) {
            end -= 1;
        }
        self.cut |= end < words.len();
        self.size += words.len();
        self.words.add(&words[..end], self.is_strong());
    }

    /// Another line starts. In a cell it stays in the cell.
    fn end_block(&mut self) {
        if self.grid.is_some() {
            self.words.end_line();
            return;
        }
        let (text, strong) = self.words.take();
        if text.is_empty() {
            return;
        }
        self.blocks.push(match self.item.take() {
            Some(number) => Block::Item { number, text },
            None => Block::Paragraph { text, strong },
        });
    }

    fn start(&mut self, name: &str, style: &str, number: impl Fn(&str) -> Option<u32>) {
        let has_end = !WITHOUT_END.contains(&name);
        if has_end && self.open.len() < DEPTH {
            let strong = bold(style).unwrap_or_else(|| {
                self.is_strong()
                    || matches!(
                        name,
                        "b" | "strong" | "th" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                    )
            });
            self.open.push((name.to_owned(), strong));
            self.hidden += usize::from(HIDDEN.contains(&name));
        }
        if LINES.contains(&name) {
            self.end_block();
        }
        match name {
            "br" => self.words.add_break(),
            "ul" => self.lists.push(List { next: None }),
            "ol" => self.lists.push(List {
                next: Some(number("start").unwrap_or(1)),
            }),
            "li" => {
                let next = self.lists.last_mut().and_then(|list| {
                    let next = list.next?;
                    list.next = next.checked_add(1);
                    Some(next)
                });
                self.item = Some(next);
            }
            "img" if self.hidden == 0 => {
                if let Some(grid) = &mut self.grid {
                    grid.pictures += 1;
                    return;
                }
                self.end_block();
                self.blocks.push(Block::Picture);
            }
            "table" => match &mut self.grid {
                Some(grid) => {
                    grid.inside += 1;
                    self.words.end_line();
                }
                None => {
                    self.end_block();
                    self.item = None;
                    self.grid = Some(Grid::default());
                }
            },
            "tr" => {
                self.end_cell();
                if let Some(grid) = self.grid.as_mut().filter(|grid| grid.inside == 0) {
                    grid.start_row();
                } else if self.grid.is_some() {
                    self.words.end_line();
                }
            }
            "td" | "th" => {
                self.end_cell();
                if let Some(grid) = self.grid.as_mut().filter(|grid| grid.inside == 0) {
                    self.cells += 1;
                    // Zero has no meaning in a page.
                    let of = |name| number(name).map_or(1, |number| number.max(1) as usize);
                    self.cut |= !grid.start_cell(of("colspan"), of("rowspan"));
                } else {
                    self.words.space = true;
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, name: &str) {
        if LINES.contains(&name) {
            self.end_block();
        }
        match name {
            "ul" | "ol" => {
                self.lists.pop();
                self.item = None;
            }
            "li" => self.item = None,
            "td" | "th" | "tr" => self.end_cell(),
            "table" => {
                self.end_cell();
                match &mut self.grid {
                    Some(grid) if grid.inside > 0 => {
                        grid.inside -= 1;
                        self.words.end_line();
                    }
                    Some(_) => self.end_table(),
                    None => {}
                }
            }
            _ => {}
        }
        // An end without a start ends nothing, and an end also ends what is open inside.
        if let Some(place) = self.open.iter().rposition(|(open, _)| open == name) {
            let ended = self.open.drain(place..);
            self.hidden -= ended
                .filter(|(name, _)| HIDDEN.contains(&name.as_str()))
                .count();
        }
    }

    fn end_cell(&mut self) {
        let Some(grid) = self.grid.as_mut().filter(|grid| grid.inside == 0) else {
            return;
        };
        if let Some((column, columns)) = grid.cell.take() {
            let (text, strong) = self.words.take();
            if let Some(row) = grid.rows.last_mut() {
                row.push(Placed {
                    column,
                    columns,
                    text,
                    strong,
                });
            }
        }
    }

    fn end_table(&mut self) {
        let Some(grid) = self.grid.take() else {
            return;
        };
        // Words that a damaged table has out of its cells.
        self.end_block();
        let pictures = grid.pictures.min(BLOCKS);
        let rows = grid.finish();
        match rows.first().map(Vec::len) {
            None => {}
            // Such a table only gives the text its place.
            Some(1) if rows.iter().all(|row| row.len() == 1 && row[0].columns == 1) => {
                self.blocks
                    .extend(rows.into_iter().flatten().map(|cell| Block::Paragraph {
                        text: cell.text,
                        strong: cell.strong,
                    }));
            }
            Some(_) => self.blocks.push(Block::Table { rows }),
        }
        for _ in 0..pictures {
            self.blocks.push(Block::Picture);
        }
    }

    fn finish(mut self) -> Text {
        if let Some(grid) = &mut self.grid {
            grid.inside = 0;
            self.end_cell();
            self.end_table();
        }
        self.end_block();
        Text {
            blocks: self.blocks,
            cut: self.cut,
        }
    }
}

impl Grid {
    fn start_row(&mut self) {
        for taken in &mut self.taken {
            *taken = taken.saturating_sub(1);
        }
        self.rows.push(Vec::new());
    }

    /// Returns false if the row has too many cells.
    fn start_cell(&mut self, columns: usize, rows: usize) -> bool {
        if self.rows.is_empty() {
            self.start_row();
        }
        let after = self
            .rows
            .last()
            .and_then(|row| row.last())
            .map_or(0, |cell| cell.column + cell.columns);
        let free =
            (after..COLUMNS).find(|column| self.taken.get(*column).is_none_or(|taken| *taken == 0));
        let column = free.unwrap_or(COLUMNS - 1);
        let columns = columns.min(COLUMNS - column);
        if self.taken.len() < column + columns {
            self.taken.resize(column + columns, 0);
        }
        // This row counts too, and the start of the next one takes it away.
        self.taken[column..column + columns].fill(rows);
        self.cell = Some((column, columns));
        free.is_some()
    }

    /// Leaves out the rows and the columns without words, which only make space. Each row fills all the columns.
    fn finish(self) -> Vec<Vec<TextCell>> {
        let mut kept = [false; COLUMNS];
        for cell in self.rows.iter().flatten() {
            kept[cell.column] |= !cell.text.is_empty();
        }
        let count = |from: usize, to: usize| kept[from..to].iter().filter(|kept| **kept).count();
        let empty = |columns: usize| {
            (0..columns).map(|_| TextCell {
                text: String::new(),
                strong: false,
                columns: 1,
            })
        };
        self.rows
            .into_iter()
            .filter(|row| row.iter().any(|cell| !cell.text.is_empty()))
            .map(|row| {
                let mut cells = Vec::new();
                let mut place = 0;
                for cell in row {
                    let end = cell.column + cell.columns;
                    // A row with more cells than the limit has the last ones in the same place.
                    if cell.column < place {
                        continue;
                    }
                    cells.extend(empty(count(place, cell.column)));
                    let columns = count(cell.column, end);
                    if cell.text.is_empty() {
                        cells.extend(empty(columns));
                    } else {
                        cells.push(TextCell {
                            text: cell.text,
                            strong: cell.strong,
                            columns,
                        });
                    }
                    place = end;
                }
                cells.extend(empty(count(place, COLUMNS)));
                cells
            })
            .collect()
    }
}

/// Reads from a style whether the words are bold, or none if it does not say it.
fn bold(style: &str) -> Option<bool> {
    let (_, weight) = style
        .split(';')
        .filter_map(|part| part.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("font-weight"))?;
    let weight = weight.trim();
    Some(
        weight.to_ascii_lowercase().starts_with("bold")
            || weight.parse::<u32>().is_ok_and(|weight| weight >= 600),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph(text: &str, strong: bool) -> Block {
        Block::Paragraph {
            text: text.to_owned(),
            strong,
        }
    }

    fn rows(text: &Text) -> Vec<Vec<(&str, usize)>> {
        let Some(Block::Table { rows }) = text
            .blocks
            .iter()
            .find(|block| matches!(block, Block::Table { .. }))
        else {
            return Vec::new();
        };
        rows.iter()
            .map(|row| {
                row.iter()
                    .map(|cell| (cell.text.as_str(), cell.columns))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_page_keeps_its_paragraphs_and_lists() {
        let text = read(
            "<style>p { color: red }</style><!-- <p>no</p> --><h1>Debt</h1>\n<p style=\"margin: 0\">One\n  \
             <b>two</b>,&nbsp;<span>caf&eacute;</span><br/>three</p><p>&nbsp;</ p ><img src=\"x\"/>\
             <p><span style=\"font-weight:bold\">Bold</span> </p>\
             <ol start=\"4\"><li><p>Four</p></li><li>Five<ul><li>Dot</li></ul></li></ol>End",
        );
        let item = |number, text: &str| Block::Item {
            number,
            text: text.to_owned(),
        };
        assert_eq!(
            text.blocks,
            [
                paragraph("Debt", true),
                paragraph("One two, café\nthree", false),
                Block::Picture,
                paragraph("Bold", true),
                item(Some(4), "Four"),
                item(Some(5), "Five"),
                item(None, "Dot"),
                paragraph("End", false),
            ]
        );
        assert!(!text.cut);
    }

    #[test]
    fn a_table_loses_only_its_empty_rows_and_columns() {
        let text = read(
            "<table><tr><td></td><td></td><td colspan=\"3\">2025</td></tr><tr><td> </td></tr>\
             <tr><td rowspan=\"2\">Debt</td><td></td><td>$</td><td></td><td>7</td></tr>\
             <tr><td><img></td><td>$</td><td></td><td><p>8</p><p>9</p></td></tr></table>",
        );
        assert_eq!(
            rows(&text),
            [
                vec![("", 1), ("2025", 2)],
                vec![("Debt", 1), ("$", 1), ("7", 1)],
                vec![("", 1), ("$", 1), ("8\n9", 1)],
            ]
        );
        assert_eq!(text.blocks.last(), Some(&Block::Picture));
    }

    #[test]
    fn a_table_that_only_gives_a_place_is_text() {
        let text =
            read("<table><tr><td></td><td>One</td></tr><tr><td></td><td>Two</td></tr></table>");
        assert_eq!(
            text.blocks,
            [paragraph("One", false), paragraph("Two", false)]
        );
    }

    #[test]
    fn a_table_inside_a_cell_is_words_of_the_cell() {
        let text = read(
            "<table><tr><td>A</td><td><table><tr><td>B</td><td>C</td></tr></table></td></tr>\
             <tr><td>D</td><td>E</td></tr></table>",
        );
        assert_eq!(
            rows(&text),
            [vec![("A", 1), ("B C", 1)], vec![("D", 1), ("E", 1)],]
        );
    }

    #[test]
    fn a_text_without_tags_keeps_its_lines() {
        let text = read("1 < 2 & 3\n\n  End ");
        assert_eq!(
            text.blocks,
            [paragraph("1 < 2 & 3", false), paragraph("End", false)]
        );
    }

    #[test]
    fn only_a_short_line_is_a_line() {
        assert!(is_line(&read("")));
        assert!(is_line(&read("<p>One line</p>")));
        assert!(!is_line(&read("<p>One<br>two</p>")));
        assert!(!is_line(&read("<img>")));
        assert!(!is_line(&read(&"a".repeat(LONGEST_LINE + 1))));
    }

    #[test]
    fn damaged_and_very_large_pages_end() {
        for page in [
            "<table><td>1<td>2",
            "</table></td></p></li>",
            "<table><tr><td colspan=99999 rowspan=99999>1</td></tr><tr><td>2",
            "<p",
            "<!-- a",
            "<style>a",
            "<td>x</td>",
            "</ p >",
        ] {
            let _ = read(page);
        }
        let deep = "<div>".repeat(10_000) + "end" + &"</div>".repeat(10_000);
        assert_eq!(read(&deep).blocks, [paragraph("end", false)]);
        assert!(read(&"<p>é</p>".repeat(BLOCKS + 2)).cut);
        assert!(read(&"é".repeat(LONGEST)).cut);
        let wide = format!("<table><tr>{}</tr></table>", "<td>1</td>".repeat(1_000));
        let wide = read(&wide);
        assert!(wide.cut);
        assert_eq!(rows(&wide)[0].len(), COLUMNS);
    }
}
