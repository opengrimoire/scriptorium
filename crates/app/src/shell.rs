//! The window: the views, the navigation and the notifications.

use gpui::{
    App, Context, Entity, FocusHandle, IntoElement, MouseButton, ParentElement, Render, Role,
    SharedString, Styled, Subscription, SystemNotification, Window, WindowAppearance, actions,
    anchored, deferred, div, prelude::*, px,
};
use scriptorium_protocol::{Problem, ReportKey, RunId, RunState};

use crate::assets::{FONT, Icon};
use crate::client::LinkProblem;
use crate::dashboard::DashboardView;
use crate::frame::{frame, moves_window, window_buttons};
use crate::language::{Language, language, texts};
use crate::map::{MapEvent, MapView};
use crate::notices::{Notice, NoticeKind};
use crate::pipelines::PipelinesView;
use crate::report::ReportView;
use crate::runs::{RunsEvent, RunsView};
use crate::settings::Place;
use crate::store::{Link, Store, StoreEvent};
use crate::theme::{Appearance, ROOT, apply, theme, u};
use crate::ui::{Button, Look, TOOLTIP_DELAY, TextStyles, help, icon, in_the_middle, tooltip};

actions!(
    scriptorium,
    [
        /// Closes the last thing that opened.
        Back,
        /// Goes to the next control.
        NextControl,
        /// Goes to the control before.
        PreviousControl,
        /// Closes the app.
        Quit,
    ]
);

/// Width of the navigation with and without names.
const NAVIGATION: (f32, f32) = (176.0, 52.0);
/// Width of a window that has space for the names.
const WIDE: f32 = 1120.0;
/// Height of the title bar.
const TITLE_BAR: f32 = 44.0;
/// Start of the tag of a notification. The number of the run follows.
const RUN_TAG: &str = "run-";

/// A view of the navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Map,
    Dashboard,
    Pipelines,
    Runs,
}

const VIEWS: [View; 4] = [View::Map, View::Dashboard, View::Pipelines, View::Runs];

impl View {
    fn icon(self) -> Icon {
        match self {
            Self::Map => Icon::Map,
            Self::Dashboard => Icon::Dashboard,
            Self::Pipelines => Icon::Pipelines,
            Self::Runs => Icon::Runs,
        }
    }

    fn name(self, cx: &App) -> &'static str {
        let texts = texts(cx);
        match self {
            Self::Map => texts.map,
            Self::Dashboard => texts.dashboard,
            Self::Pipelines => texts.pipelines,
            Self::Runs => texts.runs,
        }
    }
}

/// The root of the window.
pub struct Shell {
    store: Entity<Store>,
    view: View,
    map: Entity<MapView>,
    dashboard: Entity<DashboardView>,
    pipelines: Entity<PipelinesView>,
    runs: Entity<RunsView>,
    /// The data of a report, over the view that opened it.
    report: Option<Entity<ReportView>>,
    /// The menu of the places is open.
    places: bool,
    focus: FocusHandle,
    _changes: Vec<Subscription>,
}

impl Shell {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let map = cx.new(|cx| MapView::new(store.clone(), cx));
        let runs = cx.new(|cx| RunsView::new(store.clone(), cx));
        let pipelines = cx.new(|cx| PipelinesView::new(store.clone(), cx));
        let dashboard = cx.new(|cx| DashboardView::new(store.clone(), cx));
        let changes = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe(&store, |_, _, event, cx| match event {
                StoreEvent::Notice(notice) => notify(notice, cx),
            }),
            cx.subscribe(&map, |this, _, event, cx| match event {
                MapEvent::Open(key) => this.open(key.clone(), cx),
                MapEvent::Started(run) => this.show_run(*run, cx),
            }),
            cx.subscribe(&runs, |this, _, event, cx| match event {
                RunsEvent::Open(key) => this.open(key.clone(), cx),
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.apply_theme(window.appearance(), cx);
            }),
            // Keys reach nothing while the control that had the focus is gone.
            cx.on_focus_lost(window, |this, window, cx| {
                let near = window.focus_lost_restore_target(cx);
                window.focus(near.as_ref().unwrap_or(&this.focus), cx);
            }),
        ];
        let shell = Self {
            store,
            view: View::Map,
            map,
            dashboard,
            pipelines,
            runs,
            report: None,
            places: false,
            focus: cx.focus_handle(),
            _changes: changes,
        };
        shell.apply_theme(window.appearance(), cx);
        window.focus(&shell.focus, cx);
        shell
    }

    /// Goes to a view.
    pub fn go_to(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.report = None;
        self.places = false;
        cx.notify();
    }

    /// Shows a run.
    pub fn show_run(&mut self, run: RunId, cx: &mut Context<Self>) {
        self.runs.update(cx, |runs, cx| runs.choose(run, cx));
        self.go_to(View::Runs, cx);
    }

    /// Shows the data of a report.
    pub fn open(&mut self, key: ReportKey, cx: &mut Context<Self>) {
        let store = self.store.clone();
        self.report = Some(cx.new(|cx| ReportView::new(store, key, cx)));
        cx.notify();
    }

    fn apply_theme(&self, system: WindowAppearance, cx: &mut Context<Self>) {
        apply(self.store.read(cx).settings().appearance, system, cx);
    }

    fn back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.places) || self.report.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        match self.view {
            View::Map => {
                self.map.update(cx, MapView::go_back);
            }
            View::Runs => {
                self.runs.update(cx, RunsView::go_back);
            }
            View::Dashboard | View::Pipelines => {}
        }
    }

    fn change_place(&mut self, place: Place, cx: &mut Context<Self>) {
        self.places = false;
        self.report = None;
        self.store.update(cx, |store, cx| store.go_to(place, cx));
        cx.notify();
    }
}

/// Tells the system what happened with a run.
fn notify(notice: &Notice, cx: &App) {
    let texts = texts(cx);
    let title = match notice.kind {
        NoticeKind::Review => texts.in_review,
        NoticeKind::Finished => texts.finished,
        NoticeKind::Stopped(reason) => texts.stop_reason(reason),
    };
    cx.show_system_notification(SystemNotification {
        tag: format!("{RUN_TAG}{}", notice.run).into(),
        title: title.into(),
        body: format!(
            "{}: {} {} {}",
            texts.saved, notice.saved, texts.of, notice.of
        )
        .into(),
        actions: Vec::new(),
    });
}

/// The run of a notification.
pub fn run_of_tag(tag: &str) -> Option<RunId> {
    tag.strip_prefix(RUN_TAG)?.parse().ok()
}

/// Sets the language of the person, or the one of the system.
pub fn apply_language(choice: Option<Language>, cx: &mut App) {
    cx.set_global(choice.unwrap_or_else(Language::of_system));
    cx.refresh_windows();
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(px(ROOT * cx.text_scale_factor()));
        let colors = theme(cx);
        let wide = window.viewport_size().width / window.rem_size() * ROOT >= WIDE;
        let content = div()
            .size_full()
            .flex()
            .font_family(FONT)
            .text_color(colors.text)
            .body()
            .child(self.navigation(wide, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.title_bar(window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .rounded_tl(u(8.0))
                            .border_t_1()
                            .border_l_1()
                            .border_color(colors.rule)
                            .bg(colors.surface)
                            .children(self.trouble(cx))
                            .child(div().flex_1().min_h_0().child(self.content(cx))),
                    ),
            );
        div()
            .id("app")
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::back))
            .on_action(|_: &NextControl, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousControl, window, cx| window.focus_prev(cx))
            .child(frame(content, window, cx))
    }
}

/// Parts of the window.
impl Shell {
    fn content(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let store = self.store.read(cx);
        if store.catalog().is_none() {
            // The strip above says why when the connection is lost.
            let text = match store.link() {
                Link::Connecting => texts(cx).connecting,
                Link::Ready => texts(cx).loading,
                Link::Lost { .. } => "",
            };
            return in_the_middle([div()
                .text_color(theme(cx).text_2)
                .child(text)
                .into_any_element()])
            .into_any_element();
        }
        if let Some(report) = &self.report {
            return report.clone().into_any_element();
        }
        match self.view {
            View::Map => self.map.clone().into_any_element(),
            View::Dashboard => self.dashboard.clone().into_any_element(),
            View::Pipelines => self.pipelines.clone().into_any_element(),
            View::Runs => self.runs.clone().into_any_element(),
        }
    }

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let practice = self.store.read(cx).settings().place.practice;
        moves_window(div().id("title-bar"))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.0))
            .h(u(TITLE_BAR))
            .pl(u(if self.report.is_some() { 8.0 } else { 20.0 }))
            .pr(u(10.0))
            .when(self.report.is_some(), |bar| {
                bar.child(
                    Button::icon("back", Icon::Back, texts.back)
                        .look(Look::Frame)
                        .on_press(cx.listener(|this, _, window, cx| {
                            this.back(&Back, window, cx);
                        })),
                )
            })
            .child(div().section().child(if self.report.is_some() {
                texts.data
            } else {
                self.view.name(cx)
            }))
            .when(practice, |bar| {
                bar.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(6.0))
                        .px(u(8.0))
                        .py(u(2.0))
                        .rounded(u(4.0))
                        .bg(colors.marker)
                        .note()
                        .child(icon(Icon::Practice).size(u(14.0)))
                        .child(texts.practice),
                )
            })
            .child(div().flex_1())
            .child(window_buttons(window, cx))
    }

    fn navigation(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let active = self
            .store
            .read(cx)
            .runs()
            .iter()
            .find(|run| !run.state.is_over())
            .map(|run| match run.state {
                RunState::Review => colors.caution,
                _ => colors.select,
            });
        let items: Vec<_> = VIEWS
            .into_iter()
            .map(|view| {
                let name = view.name(cx);
                let selected = self.view == view;
                navigation_item(name, view.icon(), name.into(), selected, wide, cx)
                    .role(Role::Tab)
                    .aria_selected(selected)
                    .on_click(cx.listener(move |this, _, _, cx| this.go_to(view, cx)))
                    .children(active.filter(|_| view == View::Runs).map(|color| {
                        div()
                            .size(u(8.0))
                            .flex_none()
                            .rounded(u(4.0))
                            .bg(color)
                            .when(!wide, |dot| dot.absolute().top(u(4.0)).right(u(4.0)))
                    }))
            })
            .collect();
        div()
            .w(u(if wide { NAVIGATION.0 } else { NAVIGATION.1 }))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .px(u(8.0))
            .pb(u(8.0))
            .child(moves_window(div().id("navigation-top")).h(u(TITLE_BAR)))
            .child(
                div()
                    .id("views")
                    .role(Role::TabList)
                    .flex()
                    .flex_col()
                    .gap(u(2.0))
                    .children(items),
            )
            .child(moves_window(div().id("navigation-space")).flex_1())
            .child(self.place(wide, cx))
            .child(self.preferences(wide, cx))
    }

    fn preferences(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let texts = texts(cx);
        let (picture, label, next) = if theme(cx).dark {
            (Icon::Sun, texts.to_light, Appearance::Light)
        } else {
            (Icon::Moon, texts.to_dark, Appearance::Dark)
        };
        div()
            .flex()
            .when(!wide, Styled::flex_col)
            .gap(u(2.0))
            .pt(u(4.0))
            .child(
                Button::icon("theme", picture, label)
                    .look(Look::Frame)
                    .on_press(cx.listener(move |this, _, window, cx| {
                        this.store.update(cx, |store, cx| {
                            store.change_settings(|settings| settings.appearance = next, cx);
                        });
                        this.apply_theme(window.appearance(), cx);
                    })),
            )
            .child(
                Button::icon("language", Icon::Languages, texts.other_language)
                    .look(Look::Frame)
                    .on_press(cx.listener(|this, _, _, cx| {
                        let next = language(cx).other();
                        this.store.update(cx, |store, cx| {
                            store.change_settings(|settings| settings.language = Some(next), cx);
                        });
                        apply_language(Some(next), cx);
                    })),
            )
    }

    /// Whose data this is, and the menu to change it.
    fn place(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let store = self.store.read(cx);
        let place = store.settings().place.clone();
        let (color, state) = match store.link() {
            Link::Connecting => (colors.caution, texts(cx).connecting),
            Link::Ready => (colors.positive, ""),
            Link::Lost { .. } => (colors.negative, texts(cx).disconnected),
        };
        let name = place_name(place.host.as_deref(), cx);
        let picture = if place.host.is_some() {
            Icon::Server
        } else {
            Icon::Computer
        };
        let hint: SharedString = if state.is_empty() {
            format!("{} {name}", texts(cx).data_in).into()
        } else {
            format!("{name}: {state}").into()
        };
        let menu = self.places.then(|| self.places_menu(&place, cx));
        div()
            .relative()
            .child(
                navigation_item("place", picture, name.clone(), false, wide, cx)
                    .role(Role::Button)
                    .aria_expanded(self.places)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.places = !this.places;
                        cx.notify();
                    }))
                    .when(!self.places && wide, |item| {
                        item.tooltip(move |_, cx| tooltip(hint.clone(), cx))
                            .tooltip_show_delay(TOOLTIP_DELAY)
                    })
                    .child(
                        div()
                            .size(u(8.0))
                            .flex_none()
                            .rounded(u(4.0))
                            .bg(color)
                            .when(!wide, |dot| dot.absolute().top(u(4.0)).right(u(4.0))),
                    ),
            )
            .children(menu)
    }

    fn places_menu(&self, place: &Place, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let hosts = self
            .store
            .read(cx)
            .settings()
            .hosts
            .keys()
            .cloned()
            .map(Some);
        let items: Vec<_> = std::iter::once(None)
            .chain(hosts)
            .enumerate()
            .map(|(index, host)| {
                let chosen = host == place.host;
                let next = Place {
                    host: host.clone(),
                    practice: place.practice,
                };
                let picture = if host.is_some() {
                    Icon::Server
                } else {
                    Icon::Computer
                };
                menu_item(
                    ("host", index),
                    picture,
                    place_name(host.as_deref(), cx),
                    chosen,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_place(next.clone(), cx);
                }))
            })
            .collect();
        let practice = Place {
            host: place.host.clone(),
            practice: !place.practice,
        };
        deferred(
            anchored()
                .anchor(gpui::Anchor::BottomLeft)
                .offset(gpui::point(px(0.0), px(-4.0)))
                .snap_to_window_with_margin(px(8.0))
                .child(
                    div()
                        .id("places")
                        .role(Role::Menu)
                        .occlude()
                        .w(u(220.0))
                        .p(u(4.0))
                        .rounded(u(8.0))
                        .border_1()
                        .border_color(colors.rule)
                        .bg(colors.raised)
                        .shadow_md()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.places = false;
                            cx.notify();
                        }))
                        .children(items)
                        .child(div().h(px(1.0)).my(u(4.0)).bg(colors.rule))
                        .child(
                            menu_item(
                                "practice",
                                Icon::Practice,
                                texts.practice.into(),
                                place.practice,
                                cx,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_place(practice.clone(), cx);
                            }))
                            .child(help(
                                "practice-help",
                                texts.practice_help,
                                cx,
                            )),
                        ),
                ),
        )
        .with_priority(1)
    }

    /// What is wrong with the connection or the data, above the view.
    fn trouble(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let texts = texts(cx);
        let store = self.store.read(cx);
        let (text, detail, lost) = match store.link() {
            Link::Lost { problem } => {
                let (text, detail) = match problem {
                    LinkProblem::Name(name) => (texts.unknown_host, name.clone()),
                    LinkProblem::Version { .. } => (texts.other_version, String::new()),
                    LinkProblem::Ended(detail) => (
                        texts.disconnected,
                        format!("{} {detail}", texts.disconnected_help),
                    ),
                };
                (text, detail, true)
            }
            Link::Connecting | Link::Ready => {
                let problem = store.catalog()?.problems.first()?;
                let (text, detail) = match problem {
                    Problem::HalfWritten { .. } => (texts.half_written, String::new()),
                    Problem::Unreadable { detail } => (texts.unreadable, detail.clone()),
                };
                (text, detail, false)
            }
        };
        let colors = theme(cx);
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(8.0))
                .px(u(20.0))
                .min_h(u(44.0))
                .border_b_1()
                .border_color(colors.rule)
                .child(icon(Icon::Warning).text_color(colors.caution))
                .child(div().min_w_0().child(text))
                .when(!detail.is_empty(), |strip| {
                    strip.child(help("trouble-help", detail, cx))
                })
                .child(div().flex_1())
                .when(lost, |strip| {
                    strip.child(
                        Button::new("connect", texts.connect_now).on_press(cx.listener(
                            |this, _, _, cx| {
                                this.store.update(cx, Store::connect);
                            },
                        )),
                    )
                }),
        )
    }
}

fn place_name(host: Option<&str>, cx: &App) -> SharedString {
    host.map_or_else(
        || texts(cx).here.into(),
        |host| SharedString::from(host.to_owned()),
    )
}

/// A line of the navigation: an icon, and its name if there is space.
fn navigation_item(
    id: &'static str,
    picture: Icon,
    name: SharedString,
    selected: bool,
    wide: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let colors = theme(cx);
    let label = name.clone();
    div()
        .id(id)
        .aria_label(name.clone())
        .tab_index(0)
        .relative()
        .flex()
        .items_center()
        .gap(u(10.0))
        .h(u(34.0))
        .px(u(9.0))
        .rounded(u(6.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .body()
        .text_color(if selected { colors.text } else { colors.text_2 })
        .when(selected, |item| item.bg(colors.frame_hover))
        .hover(move |style| style.bg(colors.frame_hover))
        .focus_visible(move |style| style.border_color(colors.select))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(picture))
        .when(wide, |item| {
            item.child(div().flex_1().min_w_0().truncate().child(name))
        })
        .when(!wide, |item| {
            item.tooltip(move |_, cx| tooltip(label.clone(), cx))
                .tooltip_show_delay(TOOLTIP_DELAY)
        })
}

/// A line of a menu.
fn menu_item(
    id: impl Into<gpui::ElementId>,
    picture: Icon,
    name: SharedString,
    chosen: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let colors = theme(cx);
    div()
        .id(id)
        .role(Role::MenuItemCheckBox)
        .aria_label(name.clone())
        .aria_selected(chosen)
        .tab_index(0)
        .flex()
        .items_center()
        .gap(u(8.0))
        .h(u(32.0))
        .px(u(8.0))
        .rounded(u(6.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .body()
        .hover(move |style| style.bg(colors.hover))
        .focus_visible(move |style| style.border_color(colors.select))
        .child(icon(picture))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .when(chosen, |item| item.child(icon(Icon::Check)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_leads_to_its_run() {
        assert_eq!(run_of_tag("run-12"), Some(12));
        assert_eq!(run_of_tag("run-"), None);
        assert_eq!(run_of_tag("other"), None);
    }
}
