//! The totals: what is here and what is missing, what comes next, the disk and the sources.

use gpui::{
    AnyElement, App, Context, Div, Entity, IntoElement, ParentElement, Render, Role, ScrollHandle,
    SharedString, Styled, Window, canvas, div, prelude::*, px, relative,
};
use jiff::Zoned;
use jiff::civil::Date;
use scriptorium_protocol::{Catalog, CellState, Quarter, Region, ReportState, ScriptState};

use crate::assets::Icon;
use crate::cells::{paint_cell, sample};
use crate::figures::MISSING;
use crate::grid::Grid;
use crate::language::{COMPANIES, FILES, REPORTS, group, language, size, texts};
use crate::pipelines::script_color;
use crate::scroll::{Area, Scroll};
use crate::store::Store;
use crate::theme::{theme, u};
use crate::ui::{ROW, TOOLTIP_DELAY, TextStyles, icon, tooltip_with_title};

/// Usual smallest width of a list. Without space for two, one goes below the other.
const COLUMN: f32 = 280.0;
/// The states, from the best one to the missing ones.
const STATES: [CellState; 7] = [
    CellState::Report(ReportState::Published),
    CellState::Report(ReportState::Checked),
    CellState::Failed,
    CellState::Report(ReportState::Read),
    CellState::Report(ReportState::Saved),
    CellState::Report(ReportState::Available),
    CellState::Absent,
];
/// Height of the bars of the quarters.
const BAR: f32 = 20.0;
/// Height of the bars of the sizes.
const THIN: f32 = 8.0;
/// Space between two parts of a bar.
const GAP: f32 = 2.0;
/// Width of the names on the left.
const NAMES: f32 = 180.0;
/// Reports that come next in the list.
const NEXT: usize = 8;

/// The view.
pub struct DashboardView {
    store: Entity<Store>,
    scroll: ScrollHandle,
}

impl DashboardView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            scroll: ScrollHandle::new(),
        }
    }

    /// What scrolls with the keys.
    pub fn areas(&self) -> Vec<Area> {
        vec![Area::Handle(self.scroll.clone())]
    }
}

impl Render for DashboardView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = div().id("dashboard").px(u(20.0)).pt(u(16.0)).pb(u(24.0));
        let Some(catalog) = self.store.read(cx).catalog().cloned() else {
            return Scroll::new("dashboard-scroll", view)
                .track(&self.scroll)
                .size_full();
        };
        let today = Zoned::now().date();
        let view = view
            .child(coverage(&catalog, cx))
            .child(
                div()
                    .mt(u(36.0))
                    .flex()
                    .items_start()
                    .flex_wrap()
                    .gap_x(u(48.0))
                    .gap_y(u(36.0))
                    .child(
                        coming(&catalog, today, cx)
                            .flex_1()
                            .flex_basis(u(COLUMN))
                            .min_w_0(),
                    )
                    .child(
                        storage(&catalog, cx)
                            .flex_1()
                            .flex_basis(u(COLUMN))
                            .min_w_0(),
                    ),
            )
            .child(sources(&catalog, cx).mt(u(36.0)));
        Scroll::new("dashboard-scroll", view)
            .track(&self.scroll)
            .size_full()
    }
}

/// How many quarters of a region have each state.
#[derive(Debug, PartialEq, Eq)]
struct Coverage {
    counts: [u64; STATES.len()],
}

impl Coverage {
    fn of(grid: &Grid, region: usize, companies: usize) -> Self {
        let mut counts = [0; STATES.len()];
        for state in (0..companies)
            .flat_map(|company| grid.states(region, company))
            .flatten()
        {
            if let Some(place) = STATES.iter().position(|known| known == state) {
                counts[place] += 1;
            }
        }
        Self { counts }
    }

    fn total(&self) -> u64 {
        self.counts.iter().sum()
    }

    /// The quarters whose original is here.
    fn here(&self) -> u64 {
        STATES
            .iter()
            .zip(self.counts)
            .filter(|(state, _)| {
                !matches!(
                    state,
                    CellState::Report(ReportState::Available) | CellState::Absent
                )
            })
            .map(|(_, count)| count)
            .sum()
    }
}

/// A part of a whole, for a width or a percentage.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn share(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 / whole as f64) as f32
    }
}

/// A percentage that says 0 or 100 only when it is exact.
fn percent(part: u64, whole: u64) -> String {
    let exact = share(part, whole) * 100.0;
    if part > 0 && exact < 1.0 {
        "<1%".to_owned()
    } else if part < whole && exact > 99.0 {
        ">99%".to_owned()
    } else {
        format!("{exact:.0}%")
    }
}

/// A bar for each region, with a part for each state.
fn coverage(catalog: &Catalog, cx: &App) -> Div {
    let texts = texts(cx);
    let colors = theme(cx);
    let grid = Grid::new(catalog);
    let regions: Vec<_> = catalog
        .regions
        .iter()
        .enumerate()
        .map(|(index, region)| {
            let coverage = Coverage::of(&grid, index, region.companies.len());
            (region, coverage)
        })
        .collect();
    let legend = STATES
        .into_iter()
        .enumerate()
        .filter(|(index, _)| {
            regions
                .iter()
                .any(|(_, coverage)| coverage.counts[*index] > 0)
        })
        .map(|(_, state)| {
            div()
                .flex()
                .items_center()
                .gap(u(8.0))
                .body()
                .child(sample(state, colors))
                .child(texts.cell(state).0)
        });
    div()
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(20.0))
                .pb(u(12.0))
                .child(div().w(u(NAMES - 20.0)).section().child(texts.coverage))
                .children(legend),
        )
        .children(
            regions
                .iter()
                .enumerate()
                .map(|(index, (region, coverage))| region_row(index, region, coverage, cx)),
        )
}

fn region_row(index: usize, region: &Region, coverage: &Coverage, cx: &App) -> Div {
    let colors = theme(cx);
    let texts = texts(cx);
    let language = language(cx);
    let total = coverage.total();
    let companies = u64::try_from(region.companies.len()).unwrap_or(u64::MAX);
    let parts = STATES
        .into_iter()
        .zip(coverage.counts)
        .enumerate()
        .filter(|(_, (_, count))| *count > 0)
        .map(|(place, (state, count))| {
            let name = texts.cell(state).0;
            let detail = format!("{} ({})", group(count), percent(count, total));
            let shown = detail.clone();
            div()
                .id(("part", index * STATES.len() + place))
                .role(Role::Group)
                .aria_label(format!("{name}: {detail}"))
                .h_full()
                .min_w(u(3.0))
                .flex_basis(relative(share(count, total)))
                .flex_grow(share(count, total))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            let scale = window.rem_size() / px(16.0);
                            paint_cell(state, false, bounds, scale, colors, window);
                        },
                    )
                    .size_full(),
                )
                .tooltip(move |_, cx| tooltip_with_title(name, shown.clone(), cx))
        });
    div()
        .flex()
        .items_center()
        .gap(u(12.0))
        .min_h(u(44.0))
        .body()
        .child(
            div()
                .w(u(NAMES - 12.0))
                .flex_none()
                .child(language.of(&region.name))
                .child(
                    div()
                        .note()
                        .text_color(colors.text_2)
                        .child(language.count(companies, &COMPANIES)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .h(u(BAR))
                .gap(u(GAP))
                .children(parts),
        )
        .child(
            div()
                .flex_none()
                .w(u(48.0))
                .text_right()
                .numbers()
                .child(percent(coverage.here(), total)),
        )
}

/// A report that is not public yet.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Next {
    day: Date,
    company: String,
    quarter: Quarter,
}

/// The reports that come next, with the first one first.
fn next(catalog: &Catalog) -> Vec<Next> {
    let mut next: Vec<_> = catalog
        .regions
        .iter()
        .flat_map(|region| &region.companies)
        .filter_map(|company| {
            let next = company.next.as_ref()?;
            Some(Next {
                day: next.day,
                company: company.name.clone(),
                quarter: next.quarter,
            })
        })
        .collect();
    next.sort();
    next
}

fn coming(catalog: &Catalog, today: Date, cx: &App) -> Div {
    let colors = theme(cx);
    let texts = texts(cx);
    let language = language(cx);
    let rows = next(catalog).into_iter().take(NEXT).map(|next| {
        let late = next.day < today;
        line(cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(next.company),
            )
            .when(late, |row| {
                row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(4.0))
                        .text_color(colors.caution)
                        .child(icon(Icon::Calendar).size(u(14.0)))
                        .child(texts.late),
                )
            })
            .child(
                div()
                    .w(u(72.0))
                    .text_right()
                    .text_color(colors.text_2)
                    .child(next.quarter.to_string()),
            )
            .child(div().w(u(96.0)).text_right().child(language.day(next.day)))
    });
    heading(texts.next_reports).children(rows)
}

/// The name of a part of the view.
fn heading(name: &'static str) -> Div {
    div().child(div().section().pb(u(8.0)).child(name))
}

/// A row of a table.
fn line(cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(12.0))
        .h(u(ROW))
        .border_b_1()
        .border_color(theme(cx).rule)
        .body()
        .numbers()
}

/// Some files that belong together.
#[derive(Debug, PartialEq, Eq)]
struct Files {
    name: String,
    detail: String,
    size: u64,
}

fn storage(catalog: &Catalog, cx: &App) -> Div {
    let texts = texts(cx);
    let language = language(cx);
    let of_regions = catalog.regions.iter().filter_map(|region| {
        let sizes: Vec<_> = region
            .companies
            .iter()
            .flat_map(|company| &company.reports)
            .filter(|report| report.state != ReportState::Available)
            .filter_map(|report| report.size)
            .collect();
        (!sizes.is_empty()).then(|| Files {
            name: language.of(&region.name),
            detail: language.count(u64::try_from(sizes.len()).unwrap_or(u64::MAX), &REPORTS),
            size: sizes.iter().sum(),
        })
    });
    let others = catalog.datasets.iter().map(|dataset| Files {
        name: language.of(&dataset.name),
        detail: language.count(dataset.files, &FILES),
        size: dataset.size,
    });
    let mut files: Vec<_> = of_regions.chain(others).collect();
    files.sort_by_key(|files| std::cmp::Reverse(files.size));
    let largest = files.first().map_or(0, |files| files.size);
    let bars = files
        .into_iter()
        .enumerate()
        .map(|(index, files)| size_row(index, files, largest, cx));
    heading(texts.storage)
        .children(bars)
        .children(catalog.disk.map(|disk| {
            line(cx)
                .child(div().flex_1().child(texts.free))
                .child(format!(
                    "{} {} {}",
                    size(disk.free),
                    texts.of,
                    size(disk.total)
                ))
                .into_any_element()
        }))
}

fn size_row(index: usize, files: Files, largest: u64, cx: &App) -> AnyElement {
    let colors = theme(cx);
    let name = SharedString::from(files.name);
    let title = name.clone();
    line(cx)
        .id(("files", index))
        .child(
            div()
                .w(u(NAMES))
                .flex_none()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(name),
        )
        .child(
            div().flex_1().min_w_0().child(
                div()
                    .h(u(THIN))
                    .min_w(u(2.0))
                    .w(relative(share(files.size, largest)))
                    .rounded_r(u(4.0))
                    .bg(colors.ink),
            ),
        )
        .child(
            div()
                .flex_none()
                .w(u(64.0))
                .text_right()
                .child(size(files.size)),
        )
        .tooltip(move |_, cx| tooltip_with_title(title.clone(), files.detail.clone(), cx))
        .tooltip_show_delay(TOOLTIP_DELAY)
        .into_any_element()
}

/// The state of each source, its last request and its refusals.
fn sources(catalog: &Catalog, cx: &App) -> Div {
    let colors = theme(cx);
    let texts = texts(cx);
    let language = language(cx);
    let column = || div().flex_1().min_w_0();
    let rows = catalog.sources.iter().map(|source| {
        // The requests of a script that is not here have no record here.
        let none = if source.script == ScriptState::Elsewhere {
            MISSING
        } else {
            texts.never
        };
        let refused = source.refusals.first().map(|last| {
            let times = u64::try_from(source.refusals.len()).unwrap_or(u64::MAX);
            format!("{} ({})", language.moment(*last), group(times))
        });
        line(cx)
            .child(column().child(language.of(&source.name)))
            .child(
                column()
                    .text_color(script_color(source.script, colors))
                    .child(texts.script(source.script)),
            )
            .child(
                column().child(
                    source
                        .last_request
                        .map_or_else(|| none.to_owned(), |last| language.moment(last)),
                ),
            )
            .child(
                column()
                    .when(refused.is_some(), |cell| cell.text_color(colors.negative))
                    .child(refused.unwrap_or_else(|| none.to_owned())),
            )
    });
    heading(texts.sources)
        .child(
            line(cx)
                .note()
                .text_color(colors.text_2)
                .child(column())
                .child(column().child(texts.script_name))
                .child(column().child(texts.last_request))
                .child(column().child(texts.refusals)),
        )
        .children(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples;

    #[test]
    fn the_quarters_of_a_region_count_the_missing_ones_too() {
        let catalog = samples::catalog();
        let grid = Grid::new(&catalog);
        let first = Coverage::of(&grid, 0, 2);
        // One company has no report in a quarter between two others.
        assert_eq!(first.counts, [0, 4, 0, 0, 1, 0, 1]);
        assert_eq!((first.here(), first.total()), (5, 6));
        let second = Coverage::of(&grid, 1, 1);
        assert_eq!((second.here(), second.total()), (1, 3));
    }

    #[test]
    fn a_percentage_is_100_only_when_nothing_is_missing() {
        assert_eq!(percent(0, 605), "0%");
        assert_eq!(percent(1, 605), "<1%");
        assert_eq!(percent(604, 605), ">99%");
        assert_eq!(percent(605, 605), "100%");
        assert_eq!(percent(0, 0), "0%");
    }

    #[test]
    fn the_next_reports_go_by_day_and_name() {
        let next = next(&samples::catalog());
        let names: Vec<_> = next.iter().map(|next| next.company.as_str()).collect();
        assert_eq!(names, ["Alfa", "Beta", "Gama"]);
    }
}
