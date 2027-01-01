//! Where each quarter of each company is on the map. Nothing here draws.

use std::collections::BTreeSet;
use std::ops::Range;

use jiff::civil::Date;
use scriptorium_protocol::{Catalog, CellState, Company, Quarter, Region, Target};

/// A quarter of a company.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cell {
    /// Position of the region in the catalog.
    pub region: usize,
    /// Position of the company in the region.
    pub company: usize,
    /// Quarters after the first one of the map.
    pub quarter: usize,
}

/// A row of the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Region(usize),
    Company(usize, usize),
    /// Empty space between two regions.
    Space,
}

/// A step of the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// The states of all the quarters.
#[derive(Debug, Default)]
pub struct Grid {
    first: Option<Quarter>,
    quarters: usize,
    rows: Vec<Row>,
    /// By region, company and quarter.
    states: Vec<Vec<Vec<Option<CellState>>>>,
}

impl Grid {
    /// Reads the catalog.
    pub fn new(catalog: &Catalog) -> Self {
        let companies = || catalog.regions.iter().flat_map(|region| &region.companies);
        let unlisted = || {
            catalog
                .regions
                .iter()
                .filter_map(|region| catalog.unlisted(region))
        };
        let quarters = || {
            companies()
                .flat_map(|company| {
                    company
                        .reports
                        .iter()
                        .map(|report| report.quarter)
                        .chain(company.next.as_ref().map(|next| next.quarter))
                })
                .chain(unlisted().map(|quarters| quarters.start))
        };
        let (Some(first), Some(last)) = (quarters().min(), quarters().max()) else {
            return Self::default();
        };
        let count = distance(first, last) + 1;
        let all = |region: &Region, company: &Company| {
            (0..count)
                .map(|index| catalog.state(region, company, after(first, index)))
                .collect()
        };
        let mut rows = Vec::new();
        for (index, region) in catalog.regions.iter().enumerate() {
            if index > 0 {
                rows.push(Row::Space);
            }
            rows.push(Row::Region(index));
            rows.extend((0..region.companies.len()).map(|company| Row::Company(index, company)));
        }
        Self {
            first: Some(first),
            quarters: count,
            rows,
            states: catalog
                .regions
                .iter()
                .map(|region| {
                    region
                        .companies
                        .iter()
                        .map(|company| all(region, company))
                        .collect()
                })
                .collect(),
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// How many quarters the map has.
    pub fn quarters(&self) -> usize {
        self.quarters
    }

    /// The quarter at a position.
    pub fn quarter(&self, index: usize) -> Option<Quarter> {
        self.first.map(|first| after(first, index))
    }

    /// The state of a quarter.
    pub fn state(&self, cell: Cell) -> Option<CellState> {
        *self
            .states
            .get(cell.region)?
            .get(cell.company)?
            .get(cell.quarter)?
    }

    /// The states of a company, from the first quarter of the map.
    pub fn states(&self, region: usize, company: usize) -> &[Option<CellState>] {
        self.states
            .get(region)
            .and_then(|region| region.get(company))
            .map_or(&[], Vec::as_slice)
    }

    /// The states that exist on the map.
    pub fn has(&self, state: CellState) -> bool {
        self.states
            .iter()
            .flatten()
            .flatten()
            .any(|cell| *cell == Some(state))
    }

    /// The quarters with data between two corners of the same region.
    pub fn between(&self, one: Cell, other: Cell) -> BTreeSet<Cell> {
        if one.region != other.region {
            return BTreeSet::new();
        }
        let range = |a: usize, b: usize| a.min(b)..=a.max(b);
        range(one.company, other.company)
            .flat_map(|company| {
                range(one.quarter, other.quarter).map(move |quarter| Cell {
                    region: one.region,
                    company,
                    quarter,
                })
            })
            .filter(|cell| self.state(*cell).is_some())
            .collect()
    }

    /// All the quarters of a region with a state.
    pub fn all(&self, region: usize, state: CellState) -> BTreeSet<Cell> {
        let companies = self.states.get(region).map_or(0, Vec::len);
        (0..companies)
            .flat_map(|company| {
                (0..self.quarters).map(move |quarter| Cell {
                    region,
                    company,
                    quarter,
                })
            })
            .filter(|cell| self.state(*cell) == Some(state))
            .collect()
    }

    /// The row of a company.
    pub fn row_of(&self, cell: Cell) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| *row == Row::Company(cell.region, cell.company))
    }

    /// Where the map has a quarter of a company.
    pub fn cell_of(&self, catalog: &Catalog, source: &str, target: &Target) -> Option<Cell> {
        let (region, company) =
            catalog
                .regions
                .iter()
                .enumerate()
                .find_map(|(index, region)| {
                    let company = region
                        .companies
                        .iter()
                        .position(|company| company.id == target.company)?;
                    (region.source == source).then_some((index, company))
                })?;
        let quarter = usize::try_from(target.quarter.since(self.first?)).ok()?;
        (quarter < self.quarters).then_some(Cell {
            region,
            company,
            quarter,
        })
    }

    /// The next cell in a direction, also into another region when the person goes up or down.
    pub fn step(&self, from: Cell, direction: Direction) -> Cell {
        let row = self.row_of(from).unwrap_or(0);
        let company = |row: &Row| match *row {
            Row::Company(region, company) => Some(Cell {
                region,
                company,
                quarter: from.quarter,
            }),
            Row::Region(_) | Row::Space => None,
        };
        let next = match direction {
            Direction::Left => Some(Cell {
                quarter: from.quarter.saturating_sub(1),
                ..from
            }),
            Direction::Right => Some(Cell {
                quarter: (from.quarter + 1).min(self.quarters.saturating_sub(1)),
                ..from
            }),
            Direction::Up => self.rows[..row].iter().rev().find_map(company),
            Direction::Down => self.rows.iter().skip(row + 1).find_map(company),
        };
        next.unwrap_or(from)
    }

    /// The last quarter with data of the first company.
    pub fn start(&self) -> Option<Cell> {
        let Row::Company(region, company) = *self
            .rows
            .iter()
            .find(|row| matches!(row, Row::Company(..)))?
        else {
            return None;
        };
        let quarter = self
            .states(region, company)
            .iter()
            .rposition(|state| matches!(state, Some(CellState::Report(_) | CellState::Failed)))?;
        Some(Cell {
            region,
            company,
            quarter,
        })
    }
}

/// The company of a cell, and its region.
pub fn company_of(catalog: &Catalog, cell: Cell) -> Option<(&Region, &Company)> {
    let region = catalog.regions.get(cell.region)?;
    Some((region, region.companies.get(cell.company)?))
}

/// Tells whether an expected report is late.
pub fn is_late(company: &Company, today: Date) -> bool {
    company.next.as_ref().is_some_and(|next| next.day < today)
}

fn distance(first: Quarter, last: Quarter) -> usize {
    usize::try_from(last.since(first)).unwrap_or(0)
}

fn after(first: Quarter, index: usize) -> Quarter {
    i32::try_from(index)
        .ok()
        .and_then(|steps| first.plus(steps))
        .unwrap_or(first)
}

/// Space between two years.
const YEAR_GAP: f32 = 4.0;
/// Narrowest and widest quarter. The map has more than 30 years, so it scrolls before the quarters are hard to press.
const PITCH: (f32, f32) = (16.0, 24.0);

/// Where the quarters are in a row. All the lengths are at the usual text size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    /// First visible quarter.
    pub first: usize,
    /// Visible quarters.
    pub visible: usize,
    /// Width of a quarter.
    pub pitch: f32,
    /// Quarters of the first year that are before the map.
    offset: usize,
}

impl Columns {
    /// Puts as many quarters as possible in a width. `hidden` are the newest ones that the person moved out of view.
    pub fn new(grid: &Grid, width: f32, hidden: usize) -> Self {
        let offset = grid.first.map_or(0, |quarter| {
            usize::try_from(quarter.number() - 1).unwrap_or(0)
        });
        let mut columns = Self {
            first: 0,
            visible: grid.quarters,
            pitch: PITCH.1,
            offset,
        };
        let count = grid.quarters;
        if count == 0 {
            return columns;
        }
        // The number of quarters is small.
        #[allow(clippy::cast_precision_loss)]
        let fit = (width - columns.gaps(0, count - 1)) / count as f32;
        columns.pitch = fit.clamp(PITCH.0, PITCH.1);
        if fit < PITCH.0 {
            while columns.visible > 1 && columns.width_from(count - columns.visible) > width {
                columns.visible -= 1;
            }
            columns.first = (count - columns.visible).saturating_sub(hidden);
        }
        columns
    }

    /// Width of all the quarters from one to the end of the map.
    fn width_from(&self, first: usize) -> f32 {
        let last = first + self.visible - 1;
        // The number of quarters is small.
        #[allow(clippy::cast_precision_loss)]
        let quarters = self.visible as f32;
        quarters * self.pitch + self.gaps(first, last)
    }

    fn gaps(&self, from: usize, to: usize) -> f32 {
        let years = (self.offset + to) / 4 - (self.offset + from) / 4;
        // The number of years is small.
        #[allow(clippy::cast_precision_loss)]
        let years = years as f32;
        years * YEAR_GAP
    }

    /// The visible quarters.
    pub fn range(&self) -> Range<usize> {
        self.first..self.first + self.visible
    }

    /// Where a visible quarter starts.
    pub fn x(&self, quarter: usize) -> f32 {
        // The number of quarters is small.
        #[allow(clippy::cast_precision_loss)]
        let before = quarter.saturating_sub(self.first) as f32;
        before * self.pitch + self.gaps(self.first, quarter.max(self.first))
    }

    /// Width of all the visible quarters.
    #[cfg(test)]
    pub fn width(&self) -> f32 {
        if self.visible == 0 {
            0.0
        } else {
            self.x(self.first + self.visible - 1) + self.pitch
        }
    }

    /// The quarter at a position.
    pub fn hit(&self, x: f32) -> Option<usize> {
        self.range()
            .find(|quarter| (self.x(*quarter)..self.x(*quarter) + self.pitch).contains(&x))
    }

    /// The quarter closest to a position.
    pub fn nearest(&self, x: f32) -> usize {
        self.range()
            .take_while(|quarter| self.x(*quarter) <= x)
            .last()
            .unwrap_or(self.first)
    }

    /// Tells whether a year starts at a quarter.
    pub fn starts_year(&self, quarter: usize) -> bool {
        (self.offset + quarter).is_multiple_of(4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scriptorium_protocol::ReportState;

    use crate::samples::catalog;

    fn cell(region: usize, company: usize, quarter: usize) -> Cell {
        Cell {
            region,
            company,
            quarter,
        }
    }

    #[test]
    fn a_selection_has_only_quarters_with_data_of_one_region() {
        let grid = Grid::new(&catalog());
        let all = grid.between(cell(0, 0, 0), cell(0, 1, grid.quarters() - 1));
        assert!(all.iter().all(|cell| grid.state(*cell).is_some()));
        assert_eq!(
            all,
            grid.between(cell(0, 1, grid.quarters() - 1), cell(0, 0, 0))
        );
        assert!(grid.between(cell(0, 0, 0), cell(1, 0, 0)).is_empty());
    }

    #[test]
    fn the_map_starts_where_a_source_can_start() {
        let mut catalog = catalog();
        let known = Grid::new(&catalog);
        catalog.sources[1].first_quarter = known.quarter(0).and_then(|first| first.plus(-3));
        let grid = Grid::new(&catalog);
        assert_eq!(grid.quarters(), known.quarters() + 3);
        assert_eq!(grid.state(cell(0, 0, 0)), None);
        assert_eq!(grid.state(cell(1, 0, 0)), Some(CellState::Unlisted));
        assert_eq!(
            grid.state(cell(1, 0, 4)),
            Some(CellState::Report(ReportState::Available))
        );
        assert_eq!(
            grid.start(),
            known.start().map(|start| cell(0, 0, start.quarter + 3))
        );
    }

    #[test]
    fn the_keyboard_goes_over_the_name_of_a_region() {
        let grid = Grid::new(&catalog());
        let last = cell(0, 1, 2);
        assert_eq!(grid.step(last, Direction::Down), cell(1, 0, 2));
        assert_eq!(grid.step(cell(1, 0, 2), Direction::Up), last);
        assert_eq!(grid.step(cell(0, 0, 0), Direction::Up), cell(0, 0, 0));
        assert_eq!(grid.step(cell(0, 0, 0), Direction::Left), cell(0, 0, 0));
    }

    #[test]
    fn a_point_finds_the_quarter_drawn_there() {
        let grid = Grid::new(&catalog());
        for width in [40.0, 90.0, 5000.0] {
            for hidden in [0, 1, 500] {
                let columns = Columns::new(&grid, width, hidden);
                for quarter in columns.range() {
                    assert_eq!(columns.hit(columns.x(quarter) + 0.5), Some(quarter));
                }
                assert!(columns.range().end <= grid.quarters());
                assert!(columns.pitch >= PITCH.0 && columns.pitch <= PITCH.1);
            }
        }
    }

    #[test]
    fn a_narrow_map_shows_the_newest_quarters() {
        let grid = Grid::new(&catalog());
        let columns = Columns::new(&grid, 40.0, 0);
        assert_eq!(columns.range().end, grid.quarters());
        assert!(columns.width() <= 40.0);
    }
}
