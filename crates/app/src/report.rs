//! The data of one report: its numbers, and the original file.

use std::iter;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Context, Entity, FontWeight, IntoElement, ParentElement, Render, Role, ScrollHandle,
    SharedString, Styled, Subscription, Task, UniformListScrollHandle, WeakEntity, Window, div,
    prelude::*, uniform_list,
};
use scriptorium_protocol::{
    Ask, Check, Company, FailureKind, PlacedFinding, Reply, Report, ReportKey, ReportState, Row,
    Rule, Section, Sections, Statement, Table, Value,
};

use crate::assets::Icon;
use crate::cells::sample;
use crate::copy::{CopyError, FileCopy, plain_name};
use crate::figures::{MISSING, Scale, amount, currency, period, shown};
use crate::language::{language, size, texts};
use crate::scroll::{Area, Scroll, Scrollbar};
use crate::steps::{Spot, Ways, heading};
use crate::store::{Answer, Link, Store};
use crate::text::{TextView, Wanted};
use crate::theme::{theme, u};
use crate::ui::{
    Button, CLOSE_SPACE, Look, PATIENCE, ROW, Status, TOOLTIP_DELAY, TextStyles, in_the_middle,
    open_page, sentence, tooltip_with_lines, tooltip_with_title,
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
/// Findings that the tooltip of the state lists.
const FINDINGS: usize = 6;

/// Data that comes from the collector.
enum Loaded<T> {
    /// There is none.
    Nothing,
    /// It is on its way, and probably comes at once.
    Soon,
    /// It is on its way, and the person has to wait.
    Waiting,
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

/// A number of a table that does not agree with another one.
struct Mark {
    row: usize,
    column: usize,
    /// What it does not agree with.
    words: SharedString,
    /// Whether the other number is in an earlier report, which is a change and not a failure.
    changed: bool,
}

/// What is visible of a report. It changes as a whole, so that numbers never appear with the name of another quarter.
struct Page {
    key: ReportKey,
    sections: Loaded<Rc<Sections>>,
    /// The section of the table.
    chosen: Option<Section>,
    table: Loaded<Rc<Shown>>,
}

impl Page {
    /// A page without a table.
    fn new(key: ReportKey, sections: Loaded<Rc<Sections>>) -> Self {
        Self {
            key,
            sections,
            chosen: None,
            table: Loaded::Nothing,
        }
    }

    fn is_waiting(&self) -> bool {
        matches!(self.sections, Loaded::Waiting) || matches!(self.table, Loaded::Waiting)
    }

    fn has_failed(&self) -> bool {
        matches!(self.sections, Loaded::Failed(_)) || matches!(self.table, Loaded::Failed(_))
    }
}

/// The view.
pub struct ReportView {
    store: Entity<Store>,
    /// The report that the person asked for.
    key: ReportKey,
    /// The section that the person asked for. It stays the same in the next quarter.
    wanted: Option<Section>,
    /// What is visible: the last report, until the one that the person asked for is here.
    page: Page,
    /// The next page.
    coming: Option<Task<()>>,
    /// Ends when the wait for it is real.
    patience: Option<Task<()>>,
    copying: Copying,
    rows: UniformListScrollHandle,
    /// The next page starts at its first row, because it has another company or another section.
    from_start: bool,
    /// The place of a table that is wider than the window.
    sides: ScrollHandle,
    sections_scroll: ScrollHandle,
    /// A text of the table that the person is reading.
    text: Option<Entity<TextView>>,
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
            page: Page::new(key.clone(), Loaded::Soon),
            key,
            wanted: None,
            coming: None,
            patience: None,
            copying: Copying::Nothing,
            rows: UniformListScrollHandle::new(),
            from_start: true,
            sides: ScrollHandle::new(),
            sections_scroll: ScrollHandle::new(),
            text: None,
            _changes: changes,
        };
        view.load(cx);
        view
    }

    /// Asks again for what the end of a connection interrupted.
    fn try_again(&mut self, cx: &mut Context<Self>) {
        if self.page.has_failed() {
            self.load(cx);
        }
    }

    /// Goes to another report. The last one stays visible until the new one is here.
    pub fn go_to(&mut self, key: ReportKey, cx: &mut Context<Self>) {
        self.from_start |= key.source != self.key.source || key.company != self.key.company;
        self.key = key;
        self.text = None;
        self.copying = Copying::Nothing;
        self.load(cx);
    }

    /// Forgets what is visible, for a view that the person did not see for a while.
    pub fn clear(&mut self) {
        self.text = None;
        self.page = Page::new(self.key.clone(), Loaded::Soon);
        self.patience = None;
    }

    /// The report that the person asked for.
    pub fn spot(&self) -> Spot {
        Spot::Report(self.key.clone())
    }

    /// The text that is open over the table.
    pub fn text(&self) -> Option<&Entity<TextView>> {
        self.text.as_ref()
    }

    /// Opens the whole text of a value.
    fn open_text(
        &mut self,
        row: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Loaded::Here(shown) = &self.page.table else {
            return;
        };
        let table = &shown.table;
        let (Some(row), Some(of)) = (table.rows.get(row), table.periods.get(column)) else {
            return;
        };
        let Some(fact) = row
            .values
            .get(column)
            .and_then(|value| value.as_ref()?.whole)
        else {
            return;
        };
        let (length, end) = period(of, language(cx));
        let wanted = Wanted {
            report: self.page.key.clone(),
            fact,
            title: row.label.clone().into(),
            period: length
                .map_or_else(|| end.clone(), |length| format!("{length} · {end}"))
                .into(),
        };
        let this = cx.weak_entity();
        let close = move |window: &mut Window, cx: &mut App| {
            // The view can be closed already.
            let _ = this.update(cx, |this, cx| this.close_text(window, cx));
        };
        let store = self.store.clone();
        self.text = Some(cx.new(|cx| TextView::new(&store, wanted, close, window, cx)));
        cx.notify();
    }

    /// Closes the text over the table. Returns false if there is none.
    pub fn close_text(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.text.take() else {
            return false;
        };
        let before = text.read(cx).before().cloned();
        if let Some(before) = before {
            window.focus(&before, cx);
        }
        cx.notify();
        true
    }

    /// What scrolls with the keys.
    pub fn areas(&self, cx: &App) -> Vec<Area> {
        if let Some(text) = &self.text {
            return text.read(cx).areas();
        }
        vec![
            Area::of_list(&self.rows),
            Area::Handle(self.sides.clone()),
            Area::Handle(self.sections_scroll.clone()),
        ]
    }

    /// Asks for the page of the report and of the section that the person wants.
    fn load(&mut self, cx: &mut Context<Self>) {
        let is_here = self
            .report(&self.key, cx)
            .is_some_and(|(_, report)| report.state != ReportState::Available);
        if !is_here {
            return self.show(Page::new(self.key.clone(), Loaded::Nothing), cx);
        }
        if self.page.is_waiting() {
            self.wait();
        } else {
            if matches!(self.page.sections, Loaded::Soon) {
                self.page.key = self.key.clone();
            }
            if self.patience.is_none() {
                self.patience = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(PATIENCE).await;
                    // The view can be closed already.
                    let _ = this.update(cx, |this, cx| {
                        this.wait();
                        cx.notify();
                    });
                }));
            }
        }
        let sections = match &self.page.sections {
            Loaded::Here(sections) if self.page.key == self.key => Some(sections.clone()),
            _ => None,
        };
        let (store, key, wanted) = (self.store.clone(), self.key.clone(), self.wanted.clone());
        self.coming = Some(cx.spawn(async move |this, cx| {
            let page = read_page(&store, key, sections, wanted.as_ref(), cx).await;
            // The view can be closed already.
            let _ = this.update(cx, |this, cx| this.show(page, cx));
        }));
        cx.notify();
    }

    /// The next page did not come at once, so the last one goes away and the view says it.
    fn wait(&mut self) {
        if self.page.key == self.key
            && let Loaded::Here(sections) = &self.page.sections
        {
            self.page.chosen = same_section(&sections.sections, self.wanted.as_ref()).cloned();
            self.page.table = Loaded::Waiting;
        } else {
            self.page = Page::new(self.key.clone(), Loaded::Waiting);
        }
    }

    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.from_start) {
            self.rows = UniformListScrollHandle::new();
        }
        self.page = page;
        self.coming = None;
        self.patience = None;
        cx.notify();
    }

    /// Reads another section, from its start.
    fn choose(&mut self, section: Section, cx: &mut Context<Self>) {
        self.wanted = Some(section);
        self.from_start = true;
        self.load(cx);
    }

    /// Finds a report and its company in the catalog.
    fn report<'a>(&self, key: &ReportKey, cx: &'a App) -> Option<(&'a Company, &'a Report)> {
        let company = self
            .store
            .read(cx)
            .catalog()?
            .company(&key.source, &key.company)?;
        let report = company
            .reports
            .iter()
            .find(|report| report.id == key.report)?;
        Some((company, report))
    }

    fn save_copy(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let key = self.page.key.clone();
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
                    Err(detail) => Copying::Failed(sentence(&detail).into()),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// Asks for the sections of a report, if they are not here yet, and for the table of one of them.
async fn read_page(
    store: &Entity<Store>,
    key: ReportKey,
    sections: Option<Rc<Sections>>,
    wanted: Option<&Section>,
    cx: &mut gpui::AsyncApp,
) -> Page {
    let failed = |answer: Answer| match answer {
        Ok(_) => FailureKind::Unknown,
        Err(failure) => failure.kind,
    };
    let sections = match sections {
        Some(sections) => sections,
        None => {
            let ask = Ask::Sections {
                report: key.clone(),
            };
            match store.update(cx, |store, _| store.ask(ask)).await {
                Ok(Reply::Sections(sections)) if sections.sections.is_empty() => {
                    return Page::new(key, Loaded::Nothing);
                }
                Ok(Reply::Sections(sections)) => Rc::new(sections),
                answer => return Page::new(key, Loaded::Failed(failed(answer))),
            }
        }
    };
    let chosen = same_section(&sections.sections, wanted).cloned();
    let table = match &chosen {
        None => Loaded::Nothing,
        Some(section) => {
            let ask = Ask::Table {
                report: key.clone(),
                role: section.role.clone(),
            };
            match store.update(cx, |store, _| store.ask(ask)).await {
                Ok(Reply::Table(table)) => Loaded::Here(Rc::new(Shown {
                    scale: Scale::of(&table),
                    table,
                })),
                answer => Loaded::Failed(failed(answer)),
            }
        }
    };
    Page {
        key,
        sections: Loaded::Here(sections),
        chosen,
        table,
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
        let Some((company, report)) = self.report(&self.page.key, cx) else {
            return in_the_middle([div()
                .text_color(colors.text_2)
                .child(texts.not_found)
                .into_any_element()]);
        };
        let (company, report) = (company.clone(), report.clone());
        let content = match &self.page.sections {
            Loaded::Soon => div().into_any_element(),
            Loaded::Nothing => message(texts.no_numbers, cx).into_any_element(),
            Loaded::Waiting => message(texts.loading, cx).into_any_element(),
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
        let ways = self
            .store
            .read(cx)
            .catalog()
            .map(|catalog| Ways::of(&self.spot(), catalog))
            .unwrap_or_default();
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
                    .pr(u(CLOSE_SPACE))
                    .child(heading(
                        company.name.clone().into(),
                        report.quarter,
                        ways,
                        cx,
                    ))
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
                    .child(self.state(report, cx))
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

    /// The findings of the visible report.
    fn findings(&self) -> &[PlacedFinding] {
        match &self.page.sections {
            Loaded::Here(sections) => &sections.findings,
            _ => &[],
        }
    }

    /// What a number does not agree with, in words.
    fn words(&self, placed: &PlacedFinding, cx: &App) -> SharedString {
        let quarter = placed.finding.earlier.as_ref().and_then(|earlier| {
            let key = ReportKey {
                report: earlier.clone(),
                ..self.page.key.clone()
            };
            self.report(&key, cx).map(|(_, report)| report.quarter)
        });
        texts(cx).finding(&placed.finding, quarter).into()
    }

    /// The state of the report, and in its tooltip what the checks gave.
    fn state(&self, report: &Report, cx: &App) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let language = language(cx);
        let cell = report.cell();
        let (mut name, help) = texts.cell(cell);
        let shown;
        let mut lines: Vec<(SharedString, bool)> = Vec::new();
        match &report.check {
            Some(Check::Done {
                passed,
                failed,
                changed,
            }) => {
                shown = language.checks(*passed, *failed, *changed);
                name = &shown;
                if *failed == 0 {
                    let words = if *changed == 0 {
                        texts.agrees_with_itself
                    } else {
                        texts.changed_since
                    };
                    lines.push((words.into(), false));
                }
                for placed in self.findings().iter().take(FINDINGS) {
                    let finding = &placed.finding;
                    let label = placed.label.as_ref().unwrap_or(&finding.tag);
                    let (length, end) = period(&finding.period, language);
                    let when = length
                        .into_iter()
                        .chain([end])
                        .collect::<Vec<_>>()
                        .join(", ");
                    lines.push((format!("{label} ({when})").into(), true));
                    lines.push((amount(&finding.stated, Some(&finding.unit)).into(), false));
                    lines.push((self.words(placed, cx), false));
                }
                let listed = self.findings().len().min(FINDINGS);
                let more = usize::try_from(failed.saturating_add(*changed))
                    .unwrap_or(usize::MAX)
                    .saturating_sub(listed);
                if more > 0 && listed > 0 {
                    lines.push((format!("+ {more}").into(), false));
                }
            }
            Some(Check::Unread { reason }) => {
                lines.push((texts.unread.into(), true));
                lines.push((sentence(reason).into(), false));
            }
            None => {}
        }
        if lines.is_empty() {
            lines.push((help.into(), false));
        }
        let name = SharedString::from(name.to_owned());
        div()
            .id("state")
            .flex()
            .items_center()
            .gap(u(6.0))
            .child(sample(cell, colors))
            .child(name)
            .tooltip(move |_, cx| tooltip_with_lines(lines.clone(), cx))
            .tooltip_show_delay(TOOLTIP_DELAY)
    }

    /// The numbers of the visible table that do not agree with others, with the reasons.
    fn marks(&self, role: &str, cx: &App) -> Vec<Mark> {
        let mut marks = Vec::new();
        for placed in self.findings() {
            let words = self.words(placed, cx);
            let here = placed.cells.iter().filter(|cell| cell.role == role);
            marks.extend(here.map(|cell| Mark {
                row: cell.row,
                column: cell.column,
                words: words.clone(),
                changed: placed.finding.rule == Rule::Earlier,
            }));
        }
        marks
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
        sections: &Rc<Sections>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let findings = &sections.findings;
        let sections = &sections.sections;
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
                // The facts that are in no section of the form.
                None if section.title.is_empty() => texts.no_section.into(),
                None => section.title.clone().into(),
            };
            let chosen = self
                .page
                .chosen
                .as_ref()
                .is_some_and(|chosen| chosen.role == section.role);
            let disagrees = findings
                .iter()
                .flat_map(|finding| &finding.cells)
                .any(|cell| cell.role == section.role);
            let title = if section.title.is_empty() {
                name.clone()
            } else {
                SharedString::from(section.title.clone())
            };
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
                    this.choose(section.clone(), cx);
                }))
                .tooltip(move |_, cx| crate::ui::tooltip(title.clone(), cx))
                .tooltip_show_delay(TOOLTIP_DELAY)
                .child(div().flex_1().min_w_0().truncate().child(name))
                .when(disagrees, |item| {
                    item.child(
                        div()
                            .flex_none()
                            .ml(u(8.0))
                            .size(u(6.0))
                            .rounded_full()
                            .bg(colors.caution),
                    )
                })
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
            .track(&self.sections_scroll)
            .w(u(SECTIONS))
            .flex_none()
            .h_full()
            .border_r_1()
            .border_color(colors.rule)
    }

    fn table(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let texts = texts(cx);
        let place = div().relative().flex_1().min_w_0().h_full();
        let shown = match &self.page.table {
            Loaded::Here(shown) => shown.clone(),
            Loaded::Soon => return place,
            Loaded::Nothing => return place.child(message(texts.no_numbers, cx)),
            Loaded::Waiting => return place.child(message(texts.loading, cx)),
            Loaded::Failed(kind) => return place.child(message(texts.failure(*kind), cx)),
        };
        // A table has few periods.
        #[allow(clippy::cast_precision_loss)]
        let width = LABELS + shown.table.periods.len() as f32 * PERIOD;
        let rows = shown.clone();
        let marks = self.marks(&shown.table.role, cx);
        let this = cx.weak_entity();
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
                                                Some(table_row(
                                                    index, row, rows.scale, &marks, &this, cx,
                                                ))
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

/// The button of a text that is too long for the table. It is off if the company left the text empty.
fn text_button(
    (row, column): (usize, usize),
    value: &Value,
    view: &WeakEntity<ReportView>,
    cx: &App,
) -> impl IntoElement + use<> {
    let texts = texts(cx);
    let lines: Vec<(SharedString, bool)> = if value.is_empty() {
        vec![(texts.left_empty.into(), false)]
    } else {
        // A text with only pictures or tables without words has no start to show.
        let start = (!value.text.is_empty()).then(|| (value.text.clone().into(), false));
        iter::once((texts.company_text.into(), true))
            .chain(start)
            .collect()
    };
    // A tooltip that waits would come over the text.
    let open = view
        .upgrade()
        .is_some_and(|view| view.read(cx).text.is_some());
    let view = view.clone();
    div()
        .id("text")
        // The icon ends where the numbers end.
        .mr(u(-7.0))
        .child(
            Button::icon("open", Icon::Page, lines[0].0.clone())
                .look(Look::Small)
                .disabled(value.is_empty())
                .on_press(move |_, window, cx| {
                    // The view can be closed already.
                    let _ = view.update(cx, |view, cx| view.open_text(row, column, window, cx));
                }),
        )
        .when(!open, |button| {
            button
                .tooltip(move |_, cx| tooltip_with_lines(lines.clone(), cx))
                .tooltip_show_delay(TOOLTIP_DELAY)
        })
}

fn table_row(
    index: usize,
    row: &Row,
    scale: Scale,
    marks: &[Mark],
    view: &WeakEntity<ReportView>,
    cx: &App,
) -> impl IntoElement + use<> {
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
            Some(value) if value.is_empty() || value.whole.is_some() => {
                place.child(text_button((index, column), value, view, cx))
            }
            Some(value) => {
                let unit = value.unit.as_deref();
                let exact = if value.numeric {
                    amount(&value.text, unit)
                } else {
                    value.text.clone()
                };
                let mut lines = vec![(exact.into(), true), (value_tag.clone(), false)];
                let of_value: Vec<&Mark> = marks
                    .iter()
                    .filter(|mark| (mark.row, mark.column) == (index, column))
                    .collect();
                lines.extend(of_value.iter().map(|mark| (mark.words.clone(), false)));
                let disagrees = of_value.iter().any(|mark| !mark.changed);
                // A change is usual, so it has a quiet line and not the color of a problem.
                let changed = !disagrees && !of_value.is_empty();
                place
                    .when(disagrees, |place| place.text_color(colors.caution))
                    .when(changed, |place| {
                        place.underline().text_decoration_color(colors.text_3)
                    })
                    .child(div().truncate().child(shown(value, scale)))
                    .tooltip(move |_, cx| tooltip_with_lines(lines.clone(), cx))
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
