//! The map: each company, each quarter, and what we have of it.

use std::cell::Cell as Shared;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels,
    Point, Render, Role, ScrollEvent, ScrollStrategy, SharedString, Styled, Subscription, Task,
    TextAlign, TextRun, Toggled, UniformListScrollHandle, Window, anchored, canvas, deferred, div,
    point, prelude::*, px, quad, size, uniform_list,
};
use jiff::Zoned;
use scriptorium_protocol::{
    Catalog, CellState, Company, Quarter, ReportKey, ReportState, RunId, Target,
};

use crate::assets::Icon;
use crate::cells::{paint_cell, sample};
use crate::grid::{Cell, Columns, Direction, Grid, Row, company_of, is_late};
use crate::language::{QUARTERS, REPORTS, language, texts};
use crate::plan::{PlanEvent, PlanView};
use crate::scroll::{Scroll, Scrollbar};
use crate::store::Store;
use crate::theme::{ROOT, theme, u};
use crate::ui::{
    Button, PANEL, ROW, TOOLTIP_DELAY, TextStyles, fact, help, icon, in_the_middle, open_page,
    tooltip_box,
};

/// Width of the column with the names.
const NAMES: f32 = 172.0;
/// Width of the column with the next dates.
const DATES: f32 = 92.0;
/// Space above and below a quarter.
const CELL_MARGIN: f32 = 3.0;
/// Quarters that one step of the wheel moves.
const WHEEL_STEP: f32 = 40.0;

/// All the states, in the order of the legend.
const STATES: [CellState; 7] = [
    CellState::Report(ReportState::Available),
    CellState::Report(ReportState::Saved),
    CellState::Report(ReportState::Read),
    CellState::Report(ReportState::Checked),
    CellState::Report(ReportState::Published),
    CellState::Absent,
    CellState::Expected,
];

/// Where the map wants to go.
pub enum MapEvent {
    /// The person wants the data of a report.
    Open(ReportKey),
    /// A run started.
    Started(RunId),
}

/// Where the quarters were drawn the last time.
#[derive(Clone, Copy)]
struct Drawn {
    left: Pixels,
    scale: f32,
    columns: Columns,
}

/// A press of the pointer that did not end yet.
struct Press {
    from: Cell,
    /// What was selected before, when the person adds to it.
    before: BTreeSet<Cell>,
    moved: bool,
}

/// The pointer over a quarter.
struct Hover {
    cell: Cell,
    position: Point<Pixels>,
    /// The tooltip is visible.
    shown: bool,
}

/// The view.
pub struct MapView {
    store: Entity<Store>,
    plan: Entity<PlanView>,
    catalog: Option<Rc<Catalog>>,
    grid: Rc<Grid>,
    drawn: Rc<Shared<Option<Drawn>>>,
    list: UniformListScrollHandle,
    focus: FocusHandle,
    /// Newest quarters that are out of view on a narrow window.
    hidden: usize,
    /// Rest of a movement of the wheel.
    wheel: f32,
    filter: Option<CellState>,
    selection: BTreeSet<Cell>,
    /// The quarter of the keyboard.
    cursor: Option<Cell>,
    /// Where the selection of the keyboard started.
    anchor: Option<Cell>,
    by_keyboard: bool,
    press: Option<Press>,
    hover: Option<Hover>,
    hover_task: Option<Task<()>>,
    _changes: [Subscription; 2],
}

impl EventEmitter<MapEvent> for MapView {}

impl Focusable for MapView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl MapView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let plan = cx.new(|cx| PlanView::new(store.clone(), cx));
        let changes = [
            cx.observe(&store, |this, _, cx| this.read_catalog(cx)),
            cx.subscribe(&plan, |this, _, event, cx| match event {
                PlanEvent::Started(run) => {
                    this.select(BTreeSet::new(), cx);
                    cx.emit(MapEvent::Started(*run));
                }
            }),
        ];
        let mut map = Self {
            store,
            plan,
            catalog: None,
            grid: Rc::default(),
            drawn: Rc::default(),
            list: UniformListScrollHandle::new(),
            focus: cx.focus_handle().tab_stop(true),
            hidden: 0,
            wheel: 0.0,
            filter: None,
            selection: BTreeSet::new(),
            cursor: None,
            anchor: None,
            by_keyboard: false,
            press: None,
            hover: None,
            hover_task: None,
            _changes: changes,
        };
        map.read_catalog(cx);
        map
    }

    fn read_catalog(&mut self, cx: &mut Context<Self>) {
        let new = self.store.read(cx).catalog().cloned();
        let same = match (&self.catalog, &new) {
            (Some(old), Some(new)) => Rc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let grid = new.as_deref().map(Grid::new).unwrap_or_default();
        // The positions of the selection mean the same only if the companies and the quarters are the same.
        let comparable = self.catalog.is_some()
            && self.grid.rows() == grid.rows()
            && self.grid.quarter(0) == grid.quarter(0);
        self.grid = Rc::new(grid);
        self.catalog = new;
        if self.filter.is_some_and(|state| !self.grid.has(state)) {
            self.filter = None;
        }
        self.hover = None;
        self.press = None;
        if comparable {
            let selection = std::mem::take(&mut self.selection);
            let grid = self.grid.clone();
            self.select(
                selection
                    .into_iter()
                    .filter(|cell| grid.state(*cell).is_some())
                    .collect(),
                cx,
            );
        } else {
            self.cursor = None;
            self.anchor = None;
            self.select(BTreeSet::new(), cx);
        }
    }

    /// Clears what the person chose last. Returns false if there was nothing.
    pub fn go_back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.plan.update(cx, PlanView::go_back) {
            return true;
        }
        if self.selection.is_empty() && self.filter.is_none() {
            return false;
        }
        if self.selection.is_empty() {
            self.filter = None;
        }
        self.select(BTreeSet::new(), cx);
        true
    }

    fn select(&mut self, selection: BTreeSet<Cell>, cx: &mut Context<Self>) {
        self.selection = selection;
        let targets: Vec<Target> = self
            .catalog
            .iter()
            .flat_map(|catalog| self.selection.iter().map(move |cell| (catalog, *cell)))
            .filter(|(_, cell)| matches!(self.grid.state(*cell), Some(CellState::Report(_))))
            .filter_map(|(catalog, cell)| {
                Some(Target {
                    company: company_of(catalog, cell)?.1.id.clone(),
                    quarter: self.grid.quarter(cell.quarter)?,
                })
            })
            .collect();
        let has_work = self
            .selection
            .iter()
            .any(|cell| self.grid.state(*cell) == Some(CellState::Report(ReportState::Available)));
        let source = self
            .selection
            .first()
            .and_then(|cell| self.catalog.as_ref()?.regions.get(cell.region))
            .map(|region| region.source.clone())
            .filter(|_| has_work);
        self.plan
            .update(cx, |plan, cx| plan.set_targets(source, targets, None, cx));
        cx.notify();
    }

    fn cell_at(&self, row: Row, position: Point<Pixels>) -> Option<Cell> {
        let Row::Company(region, company) = row else {
            return None;
        };
        let drawn = self.drawn.get()?;
        let quarter = drawn
            .columns
            .hit((position.x - drawn.left) / px(drawn.scale))?;
        Some(Cell {
            region,
            company,
            quarter,
        })
    }

    fn pointer_moved(&mut self, row: Row, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.by_keyboard = false;
        if let Some(press) = &mut self.press
            && event.pressed_button == Some(MouseButton::Left)
        {
            // During a drag, a space between two quarters is a part of the closest one.
            if let (Row::Company(region, company), Some(drawn)) = (row, self.drawn.get()) {
                let to = Cell {
                    region,
                    company,
                    quarter: drawn
                        .columns
                        .nearest((event.position.x - drawn.left) / px(drawn.scale)),
                };
                if region == press.from.region && (press.moved || to != press.from) {
                    press.moved = true;
                    let mut selection = self.grid.between(press.from, to);
                    selection.extend(press.before.iter().copied());
                    if selection != self.selection {
                        self.select(selection, cx);
                    }
                }
            }
            self.set_hover(None, cx);
            return;
        }
        let cell = self
            .cell_at(row, event.position)
            .filter(|cell| self.grid.state(*cell).is_some());
        self.set_hover(cell.map(|cell| (cell, event.position)), cx);
    }

    fn set_hover(&mut self, to: Option<(Cell, Point<Pixels>)>, cx: &mut Context<Self>) {
        if self.hover.as_ref().map(|hover| hover.cell) == to.map(|to| to.0) {
            return;
        }
        // After the first tooltip, the next one does not wait.
        let shown = self.hover.as_ref().is_some_and(|hover| hover.shown);
        self.hover = to.map(|(cell, position)| Hover {
            cell,
            position,
            shown,
        });
        self.hover_task = (self.hover.is_some() && !shown).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TOOLTIP_DELAY).await;
                // The view can be closed already.
                let _ = this.update(cx, |this, cx| {
                    if let Some(hover) = &mut this.hover {
                        hover.shown = true;
                        cx.notify();
                    }
                });
            })
        });
        cx.notify();
    }

    fn pressed(&mut self, row: Row, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.by_keyboard = false;
        self.set_hover(None, cx);
        let Some(cell) = self.cell_at(row, event.position) else {
            return;
        };
        let adds = event.modifiers.secondary(cx);
        let same_region = self
            .selection
            .first()
            .is_none_or(|first| first.region == cell.region);
        if event.modifiers.shift
            && let Some(anchor) = self.anchor
        {
            self.cursor = Some(cell);
            let selection = self.grid.between(anchor, cell);
            self.select(selection, cx);
            return;
        }
        self.cursor = Some(cell);
        self.anchor = Some(cell);
        self.press = Some(Press {
            from: cell,
            before: if adds && same_region {
                self.selection.clone()
            } else {
                BTreeSet::new()
            },
            moved: false,
        });
        if adds {
            let mut selection = self
                .press
                .as_ref()
                .map(|press| press.before.clone())
                .unwrap_or_default();
            if !selection.remove(&cell) && self.grid.state(cell).is_some() {
                selection.insert(cell);
            }
            if let Some(press) = &mut self.press {
                press.before.clone_from(&selection);
                // The change is already done.
                press.moved = true;
            }
            self.select(selection, cx);
        }
    }

    fn released(&mut self, cx: &mut Context<Self>) {
        if let Some(press) = self.press.take()
            && !press.moved
        {
            self.open(press.from, cx);
        }
    }

    /// Opens the data of a quarter, or its details when there is no data here.
    fn open(&mut self, cell: Cell, cx: &mut Context<Self>) {
        match self.key_of(cell) {
            Some(key) => cx.emit(MapEvent::Open(key)),
            None if self.grid.state(cell).is_some() => {
                self.select(BTreeSet::from([cell]), cx);
            }
            None => self.select(BTreeSet::new(), cx),
        }
    }

    /// The report of a quarter, if it is here.
    fn key_of(&self, cell: Cell) -> Option<ReportKey> {
        let (region, company) = company_of(self.catalog.as_ref()?, cell)?;
        let report = company
            .reports_of(self.grid.quarter(cell.quarter)?)
            .find(|report| report.state != ReportState::Available)?;
        Some(ReportKey {
            source: region.source.clone(),
            company: company.id.clone(),
            report: report.id.clone(),
        })
    }

    fn key_pressed(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let direction = match event.keystroke.key.as_str() {
            "up" => Direction::Up,
            "down" => Direction::Down,
            "left" => Direction::Left,
            "right" => Direction::Right,
            "enter" => {
                if let Some(cell) = self.cursor {
                    self.open(cell, cx);
                    cx.stop_propagation();
                }
                return;
            }
            "space" => {
                if let Some(cell) = self.cursor.filter(|cell| self.grid.state(*cell).is_some()) {
                    self.anchor = Some(cell);
                    self.select(BTreeSet::from([cell]), cx);
                    cx.stop_propagation();
                }
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        self.by_keyboard = true;
        self.set_hover(None, cx);
        let cell = match self.cursor {
            Some(cell) => self.grid.step(cell, direction),
            None => match self.grid.start() {
                Some(cell) => cell,
                None => return,
            },
        };
        if event.keystroke.modifiers.shift {
            let anchor = self.anchor.or(self.cursor).unwrap_or(cell);
            if anchor.region != cell.region {
                return;
            }
            self.anchor = Some(anchor);
            let selection = self.grid.between(anchor, cell);
            self.select(selection, cx);
        } else {
            self.anchor = Some(cell);
        }
        self.cursor = Some(cell);
        self.show(cell);
        cx.notify();
    }

    /// Moves the map until a quarter is visible.
    fn show(&mut self, cell: Cell) {
        if let Some(row) = self.grid.row_of(cell) {
            self.list.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        if let Some(Drawn { columns, .. }) = self.drawn.get() {
            let range = columns.range();
            if cell.quarter < range.start {
                self.hidden += range.start - cell.quarter;
            } else if cell.quarter >= range.end {
                self.hidden = self.hidden.saturating_sub(cell.quarter + 1 - range.end);
            }
        }
    }

    /// Moves to other years on a narrow window.
    fn scrolled(&mut self, event: &ScrollEvent, window: &Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let sideways = if event.modifiers.shift && delta.x == px(0.0) {
            delta.y
        } else {
            delta.x
        };
        let Some(drawn) = self.drawn.get() else {
            return;
        };
        let most = self.grid.quarters() - drawn.columns.visible;
        if sideways == px(0.0) || most == 0 {
            return;
        }
        cx.stop_propagation();
        self.wheel += sideways / px(WHEEL_STEP * drawn.scale);
        let steps = self.wheel.trunc();
        self.wheel -= steps;
        // A step of the wheel is a small number.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let amount = steps.abs() as usize;
        self.hidden = if steps > 0.0 {
            (self.hidden + amount).min(most)
        } else {
            self.hidden.saturating_sub(amount)
        };
        cx.notify();
    }
}

impl Render for MapView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme(cx);
        if self.grid.rows().is_empty() {
            let text = if self.catalog.is_some() {
                texts(cx).empty_map
            } else {
                ""
            };
            return in_the_middle([div()
                .text_color(colors.text_2)
                .child(text)
                .into_any_element()]);
        }
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .px(u(20.0))
                    .pt(u(12.0))
                    .child(self.legend(cx))
                    .child(self.years(cx))
                    .child(self.rows(cx))
                    .child(Scrollbar::of_list("map-bar", &self.list)),
            )
            .when(!self.selection.is_empty(), |view| {
                view.child(self.panel(cx))
            })
            .children(self.tooltip(cx))
    }
}

/// Parts of the view.
impl MapView {
    fn legend(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let states = STATES
            .into_iter()
            .enumerate()
            .filter(|(_, state)| self.grid.has(*state));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(4.0))
            .pb(u(12.0))
            .children(states.map(|(index, state)| {
                let (name, meaning) = texts.cell(state);
                let chosen = self.filter == Some(state);
                div()
                    .id(("state", index))
                    .role(Role::Button)
                    .aria_label(name)
                    .aria_toggled(if chosen {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap(u(8.0))
                    .h(u(ROW))
                    .px(u(8.0))
                    .rounded(u(6.0))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .body()
                    .text_color(if self.filter.is_none() || chosen {
                        colors.text
                    } else {
                        colors.text_3
                    })
                    .when(chosen, |item| item.bg(colors.hover))
                    .hover(move |style| style.bg(colors.hover))
                    .focus_visible(move |style| style.border_color(colors.select))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.filter = (this.filter != Some(state)).then_some(state);
                        cx.notify();
                    }))
                    .tooltip(move |_, cx| crate::ui::tooltip(meaning, cx))
                    .tooltip_show_delay(TOOLTIP_DELAY)
                    .child(sample(state, colors))
                    .child(name)
            }))
            .child(help("map-help", texts.map_help, cx))
    }

    fn years(&self, cx: &App) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let grid = self.grid.clone();
        let drawn = self.drawn.clone();
        let hidden = self.hidden;
        let measure = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            let scale = window.rem_size() / px(ROOT);
            let columns = Columns::new(&grid, bounds.size.width / px(scale), hidden);
            drawn.set(Some(Drawn {
                left: bounds.left(),
                scale,
                columns,
            }));
            (grid.clone(), columns, scale)
        };
        div()
            .flex()
            .items_center()
            .h(u(20.0))
            .note()
            .text_color(colors.text_2)
            .child(div().w(u(NAMES)).flex_none())
            .child(
                canvas(
                    measure,
                    move |bounds, (grid, columns, scale), window, cx| {
                        paint_years(&grid, columns, scale, bounds, window, cx);
                    },
                )
                .flex_1()
                .h_full(),
            )
            .child(
                div()
                    .w(u(DATES))
                    .flex_none()
                    .text_right()
                    .child(texts(cx).next),
            )
    }

    fn rows(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let label = self
            .cursor
            .and_then(|cell| self.lines(cell, cx))
            .map(|lines| {
                lines
                    .into_iter()
                    .map(|(line, _)| line.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        div()
            .id("map")
            .role(Role::Grid)
            .aria_label(texts(cx).map)
            .aria_value(label)
            .track_focus(&self.focus)
            .flex_1()
            .min_h_0()
            .rounded(u(6.0))
            .on_key_down(cx.listener(Self::key_pressed))
            .on_scroll(cx.listener(|this, event, window, cx| {
                this.scrolled(event, window, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.released(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.press = None),
            )
            .on_hover(cx.listener(|this, inside, _, cx| {
                if !inside {
                    this.set_hover(None, cx);
                }
            }))
            .child(
                uniform_list(
                    "rows",
                    self.grid.rows().len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|index| {
                                let row = *this.grid.rows().get(index)?;
                                Some(this.row(index, row, cx))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .size_full()
                .text_color(colors.text)
                .track_scroll(&self.list),
            )
    }

    fn row(&self, index: usize, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let base = div().id(("row", index)).h(u(ROW)).w_full();
        let Some(catalog) = &self.catalog else {
            return base.into_any_element();
        };
        match row {
            Row::Space => base.into_any_element(),
            Row::Region(region) => {
                let Some(name) = catalog
                    .regions
                    .get(region)
                    .map(|region| language(cx).of(&region.name))
                else {
                    return base.into_any_element();
                };
                let state = CellState::Report(ReportState::Available);
                let can_select = self
                    .grid
                    .rows()
                    .iter()
                    .any(|row| matches!(row, Row::Company(of, company) if *of == region && self.grid.states(region, *company).contains(&Some(state))));
                base.flex()
                    .items_center()
                    .justify_between()
                    .child(div().section().child(name))
                    .when(can_select, |row| {
                        row.child(
                            Button::new(("select", region), texts(cx).select_available)
                                .selected(false)
                                .on_press(cx.listener(move |this, _, _, cx| {
                                    let all = this.grid.all(region, state);
                                    this.select(all, cx);
                                })),
                        )
                    })
                    .into_any_element()
            }
            Row::Company(region, index) => {
                let Some(company) = catalog
                    .regions
                    .get(region)
                    .and_then(|region| region.companies.get(index))
                else {
                    return base.into_any_element();
                };
                base.flex()
                    .items_center()
                    .body()
                    .on_mouse_move(
                        cx.listener(move |this, event, _, cx| this.pointer_moved(row, event, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event, _, cx| this.pressed(row, event, cx)),
                    )
                    .child(
                        div()
                            .w(u(NAMES))
                            .flex_none()
                            .pr(u(12.0))
                            .truncate()
                            .child(SharedString::from(company.name.clone())),
                    )
                    .child(self.quarters(region, index, cx))
                    .child(next_date(company, cx))
                    .into_any_element()
            }
        }
    }

    /// The quarters of a company.
    fn quarters(&self, region: usize, company: usize, cx: &App) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let grid = self.grid.clone();
        let hidden = self.hidden;
        let filter = self.filter;
        let of_row = |cell: &Cell| cell.region == region && cell.company == company;
        let selected: BTreeSet<usize> = self
            .selection
            .iter()
            .filter(|cell| of_row(cell))
            .map(|cell| cell.quarter)
            .collect();
        let pointed = self
            .hover
            .as_ref()
            .map(|hover| hover.cell)
            .or(self.cursor.filter(|_| self.by_keyboard))
            .filter(of_row)
            .map(|cell| cell.quarter);
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let scale = window.rem_size() / px(ROOT);
                let columns = Columns::new(&grid, bounds.size.width / px(scale), hidden);
                let states = grid.states(region, company);
                for quarter in columns.range() {
                    let place = Bounds::new(
                        point(
                            bounds.left() + px((columns.x(quarter) + 1.0) * scale),
                            bounds.top() + px(CELL_MARGIN * scale),
                        ),
                        size(
                            px((columns.pitch - 2.0) * scale),
                            bounds.size.height - px(2.0 * CELL_MARGIN * scale),
                        ),
                    );
                    if let Some(Some(state)) = states.get(quarter) {
                        let dimmed = filter.is_some_and(|filter| filter != *state);
                        paint_cell(*state, dimmed, place, scale, colors, window);
                    }
                    let edge = if selected.contains(&quarter) {
                        colors.select
                    } else if pointed == Some(quarter) {
                        colors.text
                    } else {
                        continue;
                    };
                    window.paint_quad(quad(
                        place.dilate(px(1.5 * scale)),
                        px(3.0 * scale),
                        gpui::transparent_black(),
                        px(2.0 * scale),
                        edge,
                        BorderStyle::Solid,
                    ));
                }
            },
        )
        .flex_1()
        .h_full()
    }

    /// What the tooltip of a quarter says.
    fn lines(&self, cell: Cell, cx: &App) -> Option<Vec<(SharedString, bool)>> {
        let texts = texts(cx);
        let language = language(cx);
        let (_, company) = company_of(self.catalog.as_ref()?, cell)?;
        let quarter = self.grid.quarter(cell.quarter)?;
        let state = self.grid.state(cell)?;
        let mut lines = vec![
            (format!("{} {quarter}", company.name).into(), true),
            (texts.cell(state).0.into(), false),
        ];
        match state {
            CellState::Report(_) => {
                let reports: Vec<_> = company.reports_of(quarter).collect();
                if let Some(report) = reports.first() {
                    let sent = format!("{} {}", texts.sent, language.day(report.sent));
                    lines.push((sent.into(), false));
                }
                if reports.len() > 1 {
                    let count = u64::try_from(reports.len()).unwrap_or(u64::MAX);
                    lines.push((language.count(count, &REPORTS).into(), false));
                }
            }
            CellState::Expected => {
                if let Some(next) = &company.next {
                    lines.push((language.day(next.day).into(), false));
                }
            }
            CellState::Absent => {}
        }
        Some(lines)
    }

    fn tooltip(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let hover = self.hover.as_ref().filter(|hover| hover.shown)?;
        let lines = self.lines(hover.cell, cx)?;
        Some(
            deferred(
                anchored()
                    .position(hover.position + point(px(8.0), px(16.0)))
                    .snap_to_window_with_margin(px(12.0))
                    .child(tooltip_box(lines, cx)),
            )
            .with_priority(1),
        )
    }

    /// What is selected, and what can be done with it.
    fn panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let single = (self.selection.len() == 1)
            .then(|| self.selection.first().copied())
            .flatten();
        let title: SharedString = match single {
            Some(cell) => self
                .catalog
                .as_ref()
                .and_then(|catalog| company_of(catalog, cell))
                .zip(self.grid.quarter(cell.quarter))
                .map(|((_, company), quarter)| format!("{} {quarter}", company.name).into())
                .unwrap_or_default(),
            None => {
                let count = u64::try_from(self.selection.len()).unwrap_or(u64::MAX);
                language(cx).count(count, &QUARTERS).into()
            }
        };
        let panel = div()
            .id("panel")
            .flex()
            .flex_col()
            .px(u(20.0))
            .py(u(12.0))
            .gap(u(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(u(8.0))
                    .child(div().section().min_w_0().truncate().child(title))
                    .child(
                        Button::icon("close-panel", Icon::Close, texts.close).on_press(
                            cx.listener(|this, _, _, cx| this.select(BTreeSet::new(), cx)),
                        ),
                    ),
            )
            .map(|panel| match single {
                Some(cell) => panel.children(self.details(cell, cx)),
                None => panel.child(self.by_state(cx)),
            })
            .child(self.plan.clone());
        Scroll::new("panel-scroll", panel)
            .flex_none()
            .w(u(PANEL))
            .h_full()
            .border_l_1()
            .border_color(colors.rule)
    }

    fn by_state(&self, cx: &App) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let count = |state: CellState| {
            self.selection
                .iter()
                .filter(|cell| self.grid.state(**cell) == Some(state))
                .count()
        };
        div().flex().flex_col().children(
            STATES
                .into_iter()
                .map(|state| (state, count(state)))
                .filter(|(_, count)| *count > 0)
                .map(|(state, count)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(u(8.0))
                        .h(u(ROW))
                        .body()
                        .child(sample(state, colors))
                        .child(div().flex_1().child(texts.cell(state).0))
                        .child(div().numbers().child(count.to_string()))
                }),
        )
    }

    fn details(&self, cell: Cell, cx: &App) -> Option<impl IntoElement + use<>> {
        let texts = texts(cx);
        let language = language(cx);
        let (_, company) = company_of(self.catalog.as_ref()?, cell)?;
        let quarter: Quarter = self.grid.quarter(cell.quarter)?;
        let state = self.grid.state(cell)?;
        let (name, meaning) = texts.cell(state);
        let expected = company
            .next
            .as_ref()
            .filter(|_| state == CellState::Expected);
        let report = company.reports_of(quarter).next();
        Some(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(8.0))
                        .h(u(ROW))
                        .body()
                        .child(sample(state, theme(cx)))
                        .child(name)
                        .child(help("state-help", meaning, cx)),
                )
                .children(expected.map(|next| fact(texts.expected, language.day(next.day), cx)))
                .children(report.map(|report| fact(texts.sent, language.day(report.sent), cx)))
                .children(
                    report
                        .and_then(|report| report.address.clone())
                        .map(|address| {
                            div().flex().pt(u(8.0)).child(
                                Button::new("official", texts.official)
                                    .with_icon(Icon::Open)
                                    .on_press(move |_, _, cx| open_page(&address, cx)),
                            )
                        }),
                ),
        )
    }
}

/// When the next report of a company comes.
fn next_date(company: &Company, cx: &App) -> impl IntoElement + use<> {
    let colors = theme(cx);
    let late = is_late(company, Zoned::now().date());
    div()
        .w(u(DATES))
        .flex_none()
        .flex()
        .items_center()
        .justify_end()
        .gap(u(4.0))
        .note()
        .numbers()
        .text_color(if late { colors.caution } else { colors.text_2 })
        .when(late, |date| date.child(icon(Icon::Calendar).size(u(12.0))))
        .children(company.next.as_ref().map(|next| language(cx).day(next.day)))
}

fn paint_years(
    grid: &Grid,
    columns: Columns,
    scale: f32,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let style = window.text_style();
    let size = style.font_size.to_pixels(window.rem_size());
    for quarter in columns
        .range()
        .filter(|quarter| columns.starts_year(*quarter))
    {
        let Some(year) = grid.quarter(quarter).map(Quarter::year) else {
            continue;
        };
        let text = SharedString::from(year.to_string());
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(text, size, &[run], None);
        let place = point(
            bounds.left() + px((columns.x(quarter) + 1.0) * scale),
            bounds.top(),
        );
        // A year that ends outside of the map would cover the next column.
        if place.x + line.width() > bounds.right() {
            continue;
        }
        if let Err(error) = line.paint(place, bounds.size.height, TextAlign::Left, None, window, cx)
        {
            eprintln!("A year was not drawn: {error}");
        }
    }
}
