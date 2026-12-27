//! The data of one report: its numbers, and the original file.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Context, Entity, FontWeight, IntoElement, ParentElement, Render, Role, ScrollHandle,
    SharedString, Styled, Subscription, Task, UniformListScrollHandle, Window, div, prelude::*,
    uniform_list,
};
use scriptorium_protocol::{
    Ask, CellState, Company, FailureKind, Reply, Report, ReportKey, ReportState, Row, Section,
    Statement, Table,
};

use crate::assets::Icon;
use crate::cells::sample;
use crate::copy::{CopyError, FileCopy, plain_name};
use crate::figures::{MISSING, Scale, currency, period, shown};
use crate::language::{language, size, texts};
use crate::scroll::{Scroll, Scrollbar};
use crate::shell::Back;
use crate::store::{Link, Store};
use crate::theme::{theme, u};
use crate::ui::{
    Button, ROW, Status, TOOLTIP_DELAY, TextStyles, in_the_middle, open_page, tooltip_with_title,
};

/// Width of the list of sections.
const SECTIONS: f32 = 256.0;
/// Smallest width of the names of a table.
const LABELS: f32 = 300.0;
/// Width of a period.
const PERIOD: f32 = 116.0;
/// Space before a row for each level.
const INDENT: f32 = 12.0;
/// Space at each side of a table.
const TABLE_EDGE: f32 = 20.0;
/// The part of that space that has the scrollbar.
const BESIDE_TABLE: f32 = 12.0;
/// How long the button says that the copy is saved.
const SAVED: Duration = Duration::from_millis(1600);
/// Digits of the checksum that fit on a line.
const SHORT_CHECKSUM: usize = 12;

/// Data that comes from the collector.
enum Loaded<T> {
    /// Nobody asked for it.
    Nothing,
    /// It is on its way.
    Loading(#[allow(dead_code)] Task<()>),
    /// It is here.
    Here(T),
    /// It did not come.
    Failed(FailureKind),
}

/// The copy of the original file.
enum Copying {
    /// Nobody asked for one.
    Nothing,
    /// It is on its way.
    Saving(#[allow(dead_code)] Task<()>),
    /// It is complete and checked. The button says it for a moment.
    Saved(#[allow(dead_code)] Task<()>),
    /// It was not saved.
    Failed(SharedString),
}

/// A table and what its header needs.
struct Shown {
    table: Table,
    scale: Scale,
}

/// The view.
pub struct ReportView {
    store: Entity<Store>,
    key: ReportKey,
    sections: Loaded<Rc<Vec<Section>>>,
    /// The section that the person reads. It stays the same in the next quarter.
    chosen: Option<Section>,
    table: Loaded<Rc<Shown>>,
    copying: Copying,
    rows: UniformListScrollHandle,
    /// The place of a table that is wider than the window.
    sides: ScrollHandle,
    connected: bool,
    _changes: Subscription,
}

impl ReportView {
    pub fn new(store: Entity<Store>, key: ReportKey, cx: &mut Context<Self>) -> Self {
        let changes = cx.observe(&store, |this, store, cx| {
            let connected = matches!(store.read(cx).link(), Link::Ready);
            if connected && !this.connected {
                this.try_again(cx);
            }
            this.connected = connected;
            cx.notify();
        });
        let mut view = Self {
            connected: matches!(store.read(cx).link(), Link::Ready),
            store,
            key,
            sections: Loaded::Nothing,
            chosen: None,
            table: Loaded::Nothing,
            copying: Copying::Nothing,
            rows: UniformListScrollHandle::new(),
            sides: ScrollHandle::new(),
            _changes: changes,
        };
        view.load(cx);
        view
    }

    /// Asks again for what the end of a connection interrupted.
    fn try_again(&mut self, cx: &mut Context<Self>) {
        if matches!(self.sections, Loaded::Failed(_)) {
            self.load(cx);
        } else if matches!(self.table, Loaded::Failed(_)) {
            self.load_table(cx);
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.table = Loaded::Nothing;
        let has_numbers = self
            .report(cx)
            .is_some_and(|(_, report)| report.state >= ReportState::Read);
        if !has_numbers {
            self.sections = Loaded::Nothing;
            cx.notify();
            return;
        }
        let ask = Ask::Sections {
            report: self.key.clone(),
        };
        let answer = self.store.update(cx, |store, _| store.ask(ask));
        self.sections = Loaded::Loading(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            // The view can be closed already.
            let _ = this.update(cx, |this, cx| {
                this.sections = match answer {
                    Ok(Reply::Sections(sections)) => {
                        let sections = Rc::new(sections.sections);
                        this.chosen = same_section(&sections, this.chosen.as_ref()).cloned();
                        Loaded::Here(sections)
                    }
                    Ok(_) => Loaded::Failed(FailureKind::Unknown),
                    Err(failure) => Loaded::Failed(failure.kind),
                };
                if matches!(this.sections, Loaded::Here(_)) {
                    this.load_table(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load_table(&mut self, cx: &mut Context<Self>) {
        let Some(section) = &self.chosen else {
            self.table = Loaded::Nothing;
            return;
        };
        let ask = Ask::Table {
            report: self.key.clone(),
            role: section.role.clone(),
        };
        let answer = self.store.update(cx, |store, _| store.ask(ask));
        self.table = Loaded::Loading(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            // The view can be closed already.
            let _ = this.update(cx, |this, cx| {
                this.table = match answer {
                    Ok(Reply::Table(table)) => {
                        this.rows = UniformListScrollHandle::new();
                        Loaded::Here(Rc::new(Shown {
                            scale: Scale::of(&table),
                            table,
                        }))
                    }
                    Ok(_) => Loaded::Failed(FailureKind::Unknown),
                    Err(failure) => Loaded::Failed(failure.kind),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Finds the report and its company in the catalog.
    fn report<'a>(&self, cx: &'a App) -> Option<(&'a Company, &'a Report)> {
        let company = self
            .store
            .read(cx)
            .catalog()?
            .regions
            .iter()
            .filter(|region| region.source == self.key.source)
            .flat_map(|region| &region.companies)
            .find(|company| company.id == self.key.company)?;
        let report = company
            .reports
            .iter()
            .find(|report| report.id == self.key.report)?;
        Some((company, report))
    }

    /// The report before or after this one that is also here.
    fn neighbor(&self, later: bool, cx: &App) -> Option<ReportKey> {
        let (company, _) = self.report(cx)?;
        let mut here: Vec<&Report> = company
            .reports
            .iter()
            .filter(|report| report.state != ReportState::Available)
            .collect();
        here.sort_by_key(|report| report.quarter);
        let now = here
            .iter()
            .position(|report| report.id == self.key.report)?;
        let next = if later {
            now.checked_add(1)?
        } else {
            now.checked_sub(1)?
        };
        Some(ReportKey {
            report: here.get(next)?.id.clone(),
            ..self.key.clone()
        })
    }

    /// Goes to the report before or after this one.
    pub fn go(&mut self, later: bool, cx: &mut Context<Self>) {
        if let Some(key) = self.neighbor(later, cx) {
            self.key = key;
            self.copying = Copying::Nothing;
            self.load(cx);
        }
    }

    fn save_copy(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let key = self.key.clone();
        self.copying = Copying::Saving(cx.spawn(async move |this, cx| {
            let result = copy_original(&store, key, cx).await;
            // The view can be closed already.
            let _ = this.update(cx, |this, cx| {
                this.copying = match result {
                    Ok(true) => Copying::Saved(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(SAVED).await;
                        // The view can be closed already.
                        let _ = this.update(cx, |this, cx| {
                            this.copying = Copying::Nothing;
                            cx.notify();
                        });
                    })),
                    Ok(false) => Copying::Nothing,
                    Err(detail) => Copying::Failed(detail.into()),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// Finds the section of another quarter that shows the same as the one of this quarter.
fn same_section<'a>(sections: &'a [Section], before: Option<&Section>) -> Option<&'a Section> {
    let by = |test: &dyn Fn(&Section, &Section) -> bool| {
        before.and_then(|before| sections.iter().find(|section| test(section, before)))
    };
    by(&|section, before| section.role == before.role)
        .or_else(|| {
            by(&|section, before| {
                section.statement.is_some() && section.statement == before.statement
            })
        })
        .or_else(|| {
            sections
                .iter()
                .find(|section| section.statement == Some(Statement::Income))
        })
        .or_else(|| sections.first())
}

/// Copies the original to a place that the person chooses. Returns false if they choose none.
async fn copy_original(
    store: &Entity<Store>,
    report: ReportKey,
    cx: &mut gpui::AsyncApp,
) -> Result<bool, String> {
    let part = async |offset: u64, cx: &mut gpui::AsyncApp| {
        let ask = Ask::Original {
            report: report.clone(),
            offset,
        };
        let answer = store.update(cx, |store, _| store.ask(ask)).await;
        match answer {
            Ok(Reply::Original(chunk)) => Ok(chunk),
            Ok(_) => Err(CopyError::Part.to_string()),
            Err(failure) => Err(cx.update(|cx| texts(cx).failure(failure.kind)).to_owned()),
        }
    };
    let mut chunk = part(0, cx).await?;
    let folder = dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default();
    let name = plain_name(&chunk.name);
    let chosen = cx
        .update(|cx| cx.prompt_for_new_path(&folder, Some(&name)))
        .await;
    let target = match chosen {
        Ok(Ok(Some(target))) => target,
        Ok(Ok(None)) | Err(_) => return Ok(false),
        Ok(Err(error)) => return Err(error.to_string()),
    };
    let detail = |error: CopyError| error.to_string();
    let mut copy = FileCopy::new(&target, &chunk).map_err(detail)?;
    // A part is one megabyte, so the interface does not stop while it is written.
    while let Some(next) = copy.add(&chunk).map_err(detail)? {
        chunk = part(next, cx).await?;
    }
    cx.background_executor()
        .spawn(async move { copy.finish(&target) })
        .await
        .map_err(detail)?;
    Ok(true)
}

impl Render for ReportView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme(cx);
        let texts = texts(cx);
        let Some((company, report)) = self.report(cx) else {
            return in_the_middle([
                back_button(cx).into_any_element(),
                div()
                    .text_color(colors.text_2)
                    .child(texts.not_found)
                    .into_any_element(),
            ]);
        };
        let (company, report) = (company.clone(), report.clone());
        let content = match &self.sections {
            Loaded::Nothing => message(texts.no_numbers, cx).into_any_element(),
            Loaded::Loading(_) => message(texts.loading, cx).into_any_element(),
            Loaded::Failed(kind) => message(texts.failure(*kind), cx).into_any_element(),
            Loaded::Here(sections) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(self.section_list(&sections.clone(), cx))
                .child(self.table(cx))
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(&company, &report, cx))
            .child(content)
    }
}

fn message(text: &'static str, cx: &App) -> impl IntoElement + use<> {
    in_the_middle([div()
        .text_color(theme(cx).text_2)
        .child(text)
        .into_any_element()])
}

fn back_button(cx: &App) -> Button {
    Button::icon("back", Icon::Back, texts(cx).back)
        .on_press(|_, window, cx| window.dispatch_action(Box::new(Back), cx))
}

/// Parts of the view.
impl ReportView {
    fn header(
        &self,
        company: &Company,
        report: &Report,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let language = language(cx);
        let earlier = self.neighbor(false, cx).is_some();
        let later = self.neighbor(true, cx).is_some();
        let mut facts: Vec<String> = Vec::new();
        facts.extend(report.form.clone());
        facts.extend(
            report
                .period_end
                .map(|day| format!("{} {}", texts.period_end, language.day(day))),
        );
        facts.push(format!("{} {}", texts.sent, language.day(report.sent)));
        facts.extend(report.size.map(size));
        div()
            .flex()
            .flex_col()
            .gap(u(4.0))
            .px(u(20.0))
            .pt(u(12.0))
            .pb(u(12.0))
            .border_b_1()
            .border_color(colors.rule)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.0))
                    .child(back_button(cx))
                    .child(
                        div()
                            .title()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(company.name.clone())),
                    )
                    .child(
                        Button::icon("earlier", Icon::Previous, texts.earlier)
                            .disabled(!earlier)
                            .on_press(cx.listener(|this, _, _, cx| this.go(false, cx))),
                    )
                    .child(div().title().numbers().child(report.quarter.to_string()))
                    .child(
                        Button::icon("later", Icon::Next, texts.later)
                            .disabled(!later)
                            .on_press(cx.listener(|this, _, _, cx| this.go(true, cx))),
                    )
                    .child(div().flex_1())
                    .children(report.address.clone().map(|address| {
                        Button::new("official", texts.official)
                            .with_icon(Icon::Open)
                            .on_press(move |_, _, cx| open_page(&address, cx))
                    }))
                    .child(self.copy_button(cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(16.0))
                    .note()
                    .numbers()
                    .text_color(colors.text_2)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(6.0))
                            .child(sample(CellState::Report(report.state), colors))
                            .child(texts.cell(CellState::Report(report.state)).0),
                    )
                    .children(facts)
                    .children(report.checksum.clone().map(|checksum| {
                        let short: String = checksum.chars().take(SHORT_CHECKSUM).collect();
                        div()
                            .id("checksum")
                            .child(format!("SHA-256 {short}"))
                            .tooltip(move |_, cx| {
                                tooltip_with_title(texts.checksum, checksum.clone(), cx)
                            })
                            .tooltip_show_delay(TOOLTIP_DELAY)
                    })),
            )
    }

    fn copy_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let texts = texts(cx);
        let status = match &self.copying {
            Copying::Nothing => None,
            Copying::Saving(_) => Some(Status::Busy(texts.saving)),
            Copying::Saved(_) => Some(Status::Done(texts.copy_saved)),
            Copying::Failed(detail) => Some(Status::Failed(texts.copy_failed, detail.clone())),
        };
        div()
            .flex()
            .items_center()
            .gap(u(8.0))
            .child(
                Button::new("save-copy", texts.save_copy)
                    .with_icon(Icon::File)
                    .status(status)
                    .on_press(cx.listener(|this, _, _, cx| this.save_copy(cx))),
            )
            .child(crate::ui::help("save-help", texts.save_copy_help, cx))
    }

    fn section_list(
        &self,
        sections: &Rc<Vec<Section>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let mut statements: Vec<usize> = (0..sections.len())
            .filter(|index| sections[*index].statement.is_some())
            .collect();
        statements.sort_by_key(|index| sections[*index].statement);
        let others: Vec<usize> = (0..sections.len())
            .filter(|index| sections[*index].statement.is_none())
            .collect();
        let item = |index: usize, cx: &mut Context<Self>| {
            let section = sections[index].clone();
            let name: SharedString = match section.statement {
                Some(Statement::Income) => texts.income.into(),
                Some(Statement::Balance) => texts.balance.into(),
                Some(Statement::CashFlow) => texts.cash_flow.into(),
                None => section.title.clone().into(),
            };
            let chosen = self
                .chosen
                .as_ref()
                .is_some_and(|chosen| chosen.role == section.role);
            let title = SharedString::from(section.title.clone());
            div()
                .id(("section", index))
                .role(Role::Tab)
                .aria_label(name.clone())
                .aria_selected(chosen)
                .tab_index(0)
                .flex()
                .flex_none()
                .items_center()
                .h(u(ROW))
                .px(u(8.0))
                .rounded(u(6.0))
                .border_1()
                .border_color(gpui::transparent_black())
                .body()
                .text_color(if chosen { colors.text } else { colors.text_2 })
                .when(chosen, |item| item.bg(colors.hover))
                .hover(move |style| style.bg(colors.hover))
                .focus_visible(move |style| style.border_color(colors.select))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.chosen = Some(section.clone());
                    this.load_table(cx);
                }))
                .tooltip(move |_, cx| crate::ui::tooltip(title.clone(), cx))
                .tooltip_show_delay(TOOLTIP_DELAY)
                .child(div().min_w_0().truncate().child(name))
        };
        let statements: Vec<_> = statements
            .into_iter()
            .map(|index| item(index, cx))
            .collect();
        let others: Vec<_> = others.into_iter().map(|index| item(index, cx)).collect();
        let list = div()
            .id("sections")
            .role(Role::TabList)
            .flex()
            .flex_col()
            .px(u(12.0))
            .py(u(12.0))
            .children(statements)
            .when(!others.is_empty(), |list| {
                list.child(
                    div()
                        .px(u(8.0))
                        .pt(u(16.0))
                        .pb(u(4.0))
                        .note()
                        .text_color(colors.text_3)
                        .child(texts.other_sections),
                )
            })
            .children(others);
        Scroll::new("sections-scroll", list)
            .w(u(SECTIONS))
            .flex_none()
            .h_full()
            .border_r_1()
            .border_color(colors.rule)
    }

    fn table(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let texts = texts(cx);
        let place = div().relative().flex_1().min_w_0().h_full();
        let shown = match &self.table {
            Loaded::Here(shown) => shown.clone(),
            Loaded::Nothing | Loaded::Loading(_) => {
                return place.child(message(texts.loading, cx));
            }
            Loaded::Failed(kind) => return place.child(message(texts.failure(*kind), cx)),
        };
        // A table has few periods.
        #[allow(clippy::cast_precision_loss)]
        let width = LABELS + shown.table.periods.len() as f32 * PERIOD;
        let rows = shown.clone();
        // The scrollbars have their own space at the right and at the bottom, so they never cover a
        // number.
        place
            .pr(u(BESIDE_TABLE))
            .child(
                div()
                    .id("table-width")
                    .size_full()
                    .overflow_x_scroll()
                    // The wheel moves the rows, not the periods.
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.sides)
                    .child(
                        div()
                            .h_full()
                            .w_full()
                            .min_w(u(width + 2.0 * TABLE_EDGE - BESIDE_TABLE))
                            .flex()
                            .flex_col()
                            .pl(u(TABLE_EDGE))
                            .pr(u(TABLE_EDGE - BESIDE_TABLE))
                            .pt(u(12.0))
                            .pb(u(8.0))
                            .child(table_header(&shown, cx))
                            .child(
                                uniform_list("table", shown.table.rows.len(), {
                                    move |range, _, cx| {
                                        range
                                            .filter_map(|index| {
                                                let row = rows.table.rows.get(index)?;
                                                Some(table_row(index, row, rows.scale, cx))
                                            })
                                            .collect::<Vec<_>>()
                                    }
                                })
                                .flex_1()
                                .min_h_0()
                                .track_scroll(&self.rows)
                                .map(|mut list| {
                                    list.style().restrict_scroll_to_axis = Some(true);
                                    list
                                }),
                            ),
                    ),
            )
            .child(Scrollbar::of_list("table-bar", &self.rows))
            .child(Scrollbar::new("table-width-bar", &self.sides).horizontal())
    }
}

/// The unit and the periods.
fn table_header(shown: &Shown, cx: &App) -> impl IntoElement + use<> {
    let colors = theme(cx);
    let texts = texts(cx);
    let language = language(cx);
    let unit = currency(&shown.table).map(|currency| match shown.scale {
        Scale::One => currency.to_owned(),
        Scale::Thousands => format!("{currency}, {}", texts.thousands),
        Scale::Millions => format!("{currency}, {}", texts.millions),
    });
    div()
        .flex()
        .flex_none()
        .items_end()
        .pb(u(8.0))
        .border_b_1()
        .border_color(colors.rule)
        .note()
        .numbers()
        .text_color(colors.text_2)
        .child(div().flex_1().min_w(u(LABELS)).children(unit))
        .children(shown.table.periods.iter().map(|of| {
            let (length, end) = period(of, language);
            div()
                .w(u(PERIOD))
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .children(length)
                .child(end)
        }))
}

fn table_row(index: usize, row: &Row, scale: Scale, cx: &App) -> impl IntoElement + use<> {
    let colors = theme(cx);
    let strong = row.heading || row.total;
    let label = SharedString::from(row.label.clone());
    let tag = SharedString::from(row.tag.clone());
    let value_tag = tag.clone();
    let values = row.values.iter().enumerate().map(|(column, value)| {
        let place = div()
            .id(("value", column))
            .w(u(PERIOD))
            .flex_none()
            .flex()
            .justify_end();
        match value {
            None if row.heading => place,
            None => place.text_color(colors.text_3).child(MISSING),
            Some(value) => {
                let exact = match &value.unit {
                    Some(unit) => format!("{} {unit}", value.text),
                    None => value.text.clone(),
                };
                let tag = value_tag.clone();
                place
                    .child(div().truncate().child(shown(value, scale)))
                    .tooltip(move |_, cx| tooltip_with_title(exact.clone(), tag.clone(), cx))
                    .tooltip_show_delay(TOOLTIP_DELAY)
            }
        }
    });
    div()
        .id(("line", index))
        .flex()
        .items_center()
        .w_full()
        .h(u(ROW))
        .body()
        .numbers()
        .when(strong, |line| line.font_weight(FontWeight::SEMIBOLD))
        .when(row.total, |line| {
            line.border_t_1().border_color(colors.rule)
        })
        .hover(move |style| style.bg(colors.hover))
        .child(
            div()
                .id("label")
                .flex_1()
                .min_w(u(LABELS))
                .pl(u(f32::from(row.depth) * INDENT))
                .pr(u(12.0))
                .truncate()
                .child(label.clone())
                .tooltip(move |_, cx| tooltip_with_title(label.clone(), tag.clone(), cx))
                .tooltip_show_delay(TOOLTIP_DELAY),
        )
        .children(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(role: &str, statement: Option<Statement>) -> Section {
        Section {
            role: role.to_owned(),
            title: role.to_owned(),
            statement,
        }
    }

    #[test]
    fn the_next_quarter_shows_the_same_section() {
        let sections = [
            section("cover", None),
            section("balance-2", Some(Statement::Balance)),
            section("income", Some(Statement::Income)),
        ];
        let role = |before: Option<&Section>| {
            same_section(&sections, before).map(|section| section.role.as_str())
        };
        assert_eq!(role(None), Some("income"));
        assert_eq!(role(Some(&section("cover", None))), Some("cover"));
        assert_eq!(
            role(Some(&section("balance", Some(Statement::Balance)))),
            Some("balance-2")
        );
        assert_eq!(role(Some(&section("gone", None))), Some("income"));
    }
}
