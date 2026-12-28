//! The window: the title bar, the views and the notifications.

use gpui::{
    Action, App, Context, Entity, FocusHandle, FontWeight, IntoElement, KeyDownEvent, Modifiers,
    ParentElement, Render, Role, ScrollHandle, SharedString, Stateful, Styled, Subscription,
    SystemNotification, Window, WindowAppearance, actions, div, prelude::*, px,
};
use scriptorium_protocol::{Problem, ReportKey, RunId, RunState};

use crate::assets::Icon;
use crate::choice::{Choice, ChoiceView};
use crate::client::LinkProblem;
use crate::dashboard::DashboardView;
use crate::frame::{frame, inside, moves_window, round_bottom_as_window, window_buttons};
use crate::grid::Direction;
use crate::language::{Language, texts};
use crate::map::{MapEvent, MapView};
use crate::notices::{Notice, NoticeKind};
use crate::pipelines::PipelinesView;
use crate::plan::PlanEvent;
use crate::preferences::{Preferences, PreferencesEvent, change};
use crate::report::ReportView;
use crate::runs::{RunsEvent, RunsView};
use crate::scroll::{Area, Glide, Scroll, scroll_with_key};
use crate::settings::Place;
use crate::steps::{Spot, Step};
use crate::store::{Link, Store, StoreEvent};
use crate::text::TextView;
use crate::theme::{Appearance, Percent, ROOT, ZOOMS, apply, font, set_text_size, theme, u};
use crate::ui::{
    Button, Late, Look, POPUP_EDGE, POPUP_SPACE, SMALL_CONTROL, Side, TOOLTIP_DELAY, TextStyles,
    focus_next_inside, focus_previous_inside, help, icon, large_dialog, popup, question, sentence,
    tooltip,
};

actions!(
    scriptorium,
    [
        /// Closes the last thing that opened.
        Back,
        /// Goes to the next control.
        NextControl,
        /// Goes to the control before.
        PreviousControl,
        /// Goes to the next view, and from the last one to the first.
        NextView,
        /// Goes to the view before, and from the first one to the last.
        PreviousView,
        /// Changes between the light and the dark theme.
        ToggleTheme,
        /// Opens the settings, or closes them.
        OpenSettings,
        /// Makes everything larger.
        ZoomIn,
        /// Makes everything smaller.
        ZoomOut,
        /// Goes back to the usual size.
        ZoomReset,
        /// Asks if the app closes.
        CloseApp,
        /// Closes the app at once.
        Quit,
    ]
);

/// Goes to the view at a position, which starts at 1. [`LAST_VIEW`] is always the last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = scriptorium, no_json)]
pub struct GoToView(pub usize);

/// Position that means the last view, however many there are.
pub const LAST_VIEW: usize = 9;

/// How much of the title bar has space in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Space {
    /// Only what is nowhere else.
    Least,
    /// The views without their names.
    Icons,
    /// Part of the names.
    Short,
    Full,
}

impl Space {
    /// The space in a window of this width, without the zoom.
    fn of(width: f32) -> Self {
        match width {
            900.0.. => Self::Full,
            680.0.. => Self::Short,
            480.0.. => Self::Icons,
            _ => Self::Least,
        }
    }

    fn in_window(window: &Window) -> Self {
        Self::of(inside(window).size.width / window.rem_size() * ROOT)
    }
}

/// Height of the title bar.
const TITLE_BAR: f32 = 34.0;
/// Largest width of a tab.
const TAB_WIDTH: f32 = 200.0;
/// Width of a tab without its name.
const SMALL_TAB_WIDTH: f32 = 30.0;
/// Start of the tag of a notification. The number of the run follows.
const RUN_TAG: &str = "run-";

/// A view, with its own tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Dashboard,
    Map,
    Pipelines,
    Runs,
}

const VIEWS: [View; 4] = [View::Dashboard, View::Map, View::Pipelines, View::Runs];

impl View {
    /// The view at a position, which starts at 1.
    fn at(position: usize) -> Option<Self> {
        if position == LAST_VIEW {
            return VIEWS.last().copied();
        }
        VIEWS.get(position.checked_sub(1)?).copied()
    }

    /// The view some places after this one. After the last one comes the first.
    fn after(self, places: usize) -> Self {
        VIEWS[(self as usize + places) % VIEWS.len()]
    }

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

/// The settings while they are open.
struct OpenPreferences {
    view: Entity<Preferences>,
    /// What had the focus before.
    before: Option<FocusHandle>,
    _close: Subscription,
}

/// What a large dialog shows.
enum Content {
    /// The data of a report.
    Report(Entity<ReportView>),
    /// Quarters that the person chose.
    Choice(Entity<ChoiceView>, #[allow(dead_code)] Subscription),
}

impl Content {
    /// The quarter that it shows, if the keys can go to another one.
    fn spot(&self, cx: &App) -> Option<Spot> {
        match self {
            Self::Report(report) => {
                let report = report.read(cx);
                report.text().is_none().then(|| report.spot())
            }
            Self::Choice(choice, _) => choice.read(cx).spot(cx),
        }
    }

    /// Returns true if it can show a quarter.
    fn fits(&self, spot: &Spot) -> bool {
        matches!(
            (self, spot),
            (Self::Report(_), Spot::Report(_)) | (Self::Choice(..), Spot::Quarter(..))
        )
    }

    fn areas(&self, cx: &App) -> Vec<Area> {
        match self {
            Self::Report(report) => report.read(cx).areas(cx),
            Self::Choice(choice, _) => choice.read(cx).areas(),
        }
    }
}

/// What an arrow key does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrow {
    Scroll(Direction),
    Go(Step),
}

impl Arrow {
    /// Reads a key. With a quarter in a dialog, the arrows go to the ones beside it, and Shift scrolls to the sides.
    fn of(key: &str, modifiers: Modifiers, on_quarter: bool) -> Option<Self> {
        let direction = match key {
            "up" => Direction::Up,
            "down" => Direction::Down,
            "left" => Direction::Left,
            "right" => Direction::Right,
            _ => return None,
        };
        let sideways = matches!(direction, Direction::Left | Direction::Right);
        if modifiers == Modifiers::none() {
            return Some(match direction {
                Direction::Left if on_quarter => Self::Go(Step::Earlier),
                Direction::Right if on_quarter => Self::Go(Step::Later),
                _ => Self::Scroll(direction),
            });
        }
        if modifiers == Modifiers::shift() && sideways {
            return Some(Self::Scroll(direction));
        }
        match direction {
            Direction::Up if on_quarter && modifiers == Modifiers::control() => {
                Some(Self::Go(Step::Above))
            }
            Direction::Down if on_quarter && modifiers == Modifiers::control() => {
                Some(Self::Go(Step::Below))
            }
            _ => None,
        }
    }
}

/// The large dialog while it is open.
struct OpenDialog {
    content: Content,
    /// The other kind of content, from an earlier step. It keeps what the person chose there.
    kept: Option<Content>,
    focus: FocusHandle,
    /// What had the focus before.
    before: Option<FocusHandle>,
}

/// The question to close the app while it is open.
struct OpenQuestion {
    focus: FocusHandle,
    /// What had the focus before.
    before: Option<FocusHandle>,
}

/// The root of the window.
pub struct Shell {
    store: Entity<Store>,
    view: View,
    map: Entity<MapView>,
    dashboard: Entity<DashboardView>,
    pipelines: Entity<PipelinesView>,
    runs: Entity<RunsView>,
    /// What the person opened in a view, over it.
    dialog: Option<OpenDialog>,
    /// The tab under the pointer.
    pointed: Option<View>,
    /// The settings, over everything.
    preferences: Option<OpenPreferences>,
    /// The question to close the app, over the settings too.
    closing: Option<OpenQuestion>,
    /// What still scrolls.
    glide: Glide,
    /// The panel of the data is open.
    places: bool,
    places_focus: FocusHandle,
    places_scroll: ScrollHandle,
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
            cx.subscribe_in(&map, window, |this, _, event, window, cx| match event {
                MapEvent::Open(key) => this.open(key.clone(), window, cx),
                MapEvent::Choose(choice) => {
                    let store = this.store.clone();
                    let choice = cx.new(|cx| ChoiceView::new(store, choice.clone(), cx));
                    this.open_choice(choice, window, cx);
                }
            }),
            cx.subscribe_in(&runs, window, |this, _, event, window, cx| match event {
                RunsEvent::Open(key) => this.open(key.clone(), window, cx),
                RunsEvent::Continue(run, order) => {
                    let store = this.store.clone();
                    let choice = cx.new(|cx| ChoiceView::to_continue(store, *run, order, cx));
                    this.open_choice(choice, window, cx);
                }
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
            view: View::Dashboard,
            map,
            dashboard,
            pipelines,
            runs,
            dialog: None,
            pointed: None,
            preferences: None,
            closing: None,
            glide: Glide::default(),
            places: false,
            places_focus: cx.focus_handle(),
            places_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _changes: changes,
        };
        shell.apply_theme(window.appearance(), cx);
        window.focus(&shell.focus, cx);
        let this = cx.weak_entity();
        // The system can ask to close the window too.
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.ask_to_close(&CloseApp, window, cx))
                .is_err()
        });
        shell
    }

    /// Goes to a view.
    pub fn go_to(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.glide.stop();
        self.drop_dialog(cx);
        self.places = false;
        cx.notify();
    }

    /// Goes to a view with the keyboard. The control that had the focus is not in the new view.
    fn go_with_keys(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.go_to(view, cx);
    }

    /// Shows a run.
    pub fn show_run(&mut self, run: RunId, cx: &mut Context<Self>) {
        self.runs.update(cx, |runs, cx| runs.choose(run, cx));
        self.go_to(View::Runs, cx);
    }

    /// Shows the data of a report.
    fn open(&mut self, key: ReportKey, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let report = cx.new(|cx| ReportView::new(store, key, cx));
        self.open_dialog(Content::Report(report), window, cx);
    }

    fn open_choice(
        &mut self,
        choice: Entity<ChoiceView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let content = Self::choice_content(choice, cx);
        self.open_dialog(content, window, cx);
    }

    fn choice_content(choice: Entity<ChoiceView>, cx: &mut Context<Self>) -> Content {
        let start = cx.subscribe(&choice, |this, _, event, cx| match event {
            PlanEvent::Started(run) => {
                this.map.update(cx, MapView::clear);
                this.show_run(*run, cx);
            }
        });
        Content::Choice(choice, start)
    }

    /// Goes to a quarter beside the one of the dialog.
    fn step(&mut self, step: &Step, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let next = dialog.content.spot(cx).and_then(|spot| {
            let catalog = self.store.read(cx).catalog()?;
            spot.after(*step, catalog)
        });
        let Some(next) = next else {
            return;
        };
        self.glide.stop();
        if !dialog.content.fits(&next) {
            let kept = dialog.kept.take().filter(|kept| kept.fits(&next));
            let content = kept.unwrap_or_else(|| {
                let store = self.store.clone();
                match next.clone() {
                    Spot::Report(key) => {
                        Content::Report(cx.new(|cx| ReportView::new(store, key, cx)))
                    }
                    Spot::Quarter(source, target) => {
                        let targets = vec![target];
                        let choice = Choice { source, targets };
                        let choice = cx.new(|cx| ChoiceView::new(store, choice, cx));
                        Self::choice_content(choice, cx)
                    }
                }
            });
            if let Content::Report(report) = &content {
                report.update(cx, |report, _| report.clear());
            }
            dialog.kept = Some(std::mem::replace(&mut dialog.content, content));
            // The control with the focus can be in the content that is gone.
            window.focus(&dialog.focus, cx);
        }
        match (&dialog.content, next.clone()) {
            (Content::Report(report), Spot::Report(key)) => {
                report.update(cx, |report, cx| report.go_to(key, cx));
            }
            (Content::Choice(choice, _), Spot::Quarter(source, target)) => {
                let targets = vec![target];
                let next = Choice { source, targets };
                choice.update(cx, |choice, cx| choice.go_to(next, cx));
            }
            _ => {}
        }
        if self.view == View::Map {
            self.map.update(cx, |map, cx| map.follow(&next, cx));
        }
        cx.notify();
    }

    /// Uses the arrows that no control needed.
    fn key_pressed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let is_covered = self.closing.is_some() || self.preferences.is_some() || self.places;
        let on_quarter = !is_covered
            && self
                .dialog
                .as_ref()
                .is_some_and(|dialog| dialog.content.spot(cx).is_some());
        let keystroke = &event.keystroke;
        match Arrow::of(&keystroke.key, keystroke.modifiers, on_quarter) {
            Some(Arrow::Go(step)) => self.step(&step, window, cx),
            Some(Arrow::Scroll(direction)) => {
                let areas = self.areas(cx);
                scroll_with_key(&self.glide, &areas, direction, cx.entity_id(), window);
            }
            None => return,
        }
        cx.stop_propagation();
    }

    /// What scrolls with the keys: only what is over everything else.
    fn areas(&self, cx: &mut Context<Self>) -> Vec<Area> {
        if self.closing.is_some() {
            return Vec::new();
        }
        if let Some(open) = &self.preferences {
            return open.view.read(cx).areas();
        }
        if self.places {
            return vec![Area::Handle(self.places_scroll.clone())];
        }
        if let Some(dialog) = &self.dialog {
            return dialog.content.areas(cx);
        }
        match self.view {
            View::Dashboard => self.dashboard.read(cx).areas(),
            View::Map => self.map.update(cx, MapView::areas),
            View::Pipelines => self.pipelines.read(cx).areas(),
            View::Runs => self.runs.read(cx).areas(),
        }
    }

    /// Tells the map that the focus moved with the keys. A dialog gives the focus back to the map,
    /// so what happens inside it does not count.
    fn focus_moved(&self, window: &Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() || self.preferences.is_some() || self.closing.is_some() {
            return;
        }
        self.map.update(cx, |map, cx| map.focus_moved(window, cx));
    }

    fn open_dialog(&mut self, content: Content, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        let before = window.focused(cx);
        window.focus(&focus, cx);
        self.glide.stop();
        self.dialog = Some(OpenDialog {
            content,
            focus,
            before,
            kept: None,
        });
        cx.notify();
    }

    fn drop_dialog(&mut self, cx: &mut Context<Self>) -> Option<OpenDialog> {
        let dialog = self.dialog.take()?;
        self.map.update(cx, MapView::closed);
        cx.notify();
        Some(dialog)
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.drop_dialog(cx) {
            window.focus(dialog.before.as_ref().unwrap_or(&self.focus), cx);
        }
    }

    fn apply_theme(&self, system: WindowAppearance, cx: &mut Context<Self>) {
        apply(self.store.read(cx).settings().appearance, system, cx);
    }

    fn ask_to_close(&mut self, _: &CloseApp, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        let focus = cx.focus_handle();
        let before = window.focused(cx);
        window.focus(&focus, cx);
        self.closing = Some(OpenQuestion { focus, before });
        self.glide.stop();
        cx.notify();
    }

    fn stay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.closing.take() {
            window.focus(open.before.as_ref().unwrap_or(&self.focus), cx);
            cx.notify();
        }
    }

    fn back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return self.stay(window, cx);
        }
        if self.preferences.is_some() {
            return self.close_preferences(window, cx);
        }
        if self.places {
            return self.close_places(window, cx);
        }
        if let Some(dialog) = &self.dialog {
            let went_back = match &dialog.content {
                Content::Report(report) => {
                    let report = report.clone();
                    report.update(cx, |report, cx| report.close_text(window, cx))
                }
                Content::Choice(choice, _) => {
                    let choice = choice.clone();
                    choice.update(cx, |choice, cx| choice.go_back(window, cx))
                }
            };
            if !went_back {
                self.close_dialog(window, cx);
            }
            return;
        }
        if self.view == View::Map {
            self.map.update(cx, MapView::go_back);
        }
    }

    fn close_places(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.places = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn change_place(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_dialog(cx);
        self.store.update(cx, |store, cx| store.go_to(place, cx));
        self.close_places(window, cx);
    }

    fn toggle_theme(&mut self, _: &ToggleTheme, window: &mut Window, cx: &mut Context<Self>) {
        let next = if theme(cx).dark {
            Appearance::Light
        } else {
            Appearance::Dark
        };
        change(
            &self.store,
            |settings| settings.appearance = next,
            window,
            cx,
        );
    }

    fn toggle_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.preferences.is_some() {
            return self.close_preferences(window, cx);
        }
        self.places = false;
        let before = window.focused(cx);
        let view = cx.new(|cx| Preferences::new(self.store.clone(), window, cx));
        let close = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            PreferencesEvent::Close => this.close_preferences(window, cx),
        });
        self.preferences = Some(OpenPreferences {
            view,
            before,
            _close: close,
        });
        cx.notify();
    }

    fn close_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.preferences.take() {
            window.focus(open.before.as_ref().unwrap_or(&self.focus), cx);
            cx.notify();
        }
    }

    fn zoom(&self, next: impl FnOnce(Percent) -> Percent, window: &Window, cx: &mut Context<Self>) {
        change(
            &self.store,
            |settings| settings.zoom = next(settings.zoom),
            window,
            cx,
        );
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
        let settings = self.store.read(cx).settings();
        let (zoom, text_size) = (settings.zoom, settings.text_size);
        window.set_rem_size(px(ROOT * cx.text_scale_factor() * zoom.factor()));
        set_text_size(text_size);
        let colors = theme(cx);
        let dialog = self.dialog(window, cx);
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.title_bar(window, cx))
            .child(
                round_bottom_as_window(div(), window)
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded_t(u(8.0))
                    .border_t_1()
                    .border_color(colors.rule)
                    .bg(colors.surface)
                    .children(self.trouble(cx))
                    .child(div().flex_1().min_h_0().child(self.content(cx))),
            );
        div()
            .id("app")
            .size_full()
            .font_family(font(cx))
            .text_color(colors.text)
            .body()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::back))
            .on_action(cx.listener(Self::toggle_theme))
            .on_action(cx.listener(Self::toggle_settings))
            .on_action(cx.listener(Self::ask_to_close))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| {
                this.zoom(|zoom| zoom.larger(ZOOMS), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| {
                this.zoom(|zoom| zoom.smaller(ZOOMS), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, window, cx| {
                this.zoom(|_| Percent::default(), window, cx);
            }))
            .on_action(cx.listener(|this, go: &GoToView, window, cx| {
                if let Some(view) = View::at(go.0) {
                    this.go_with_keys(view, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextView, window, cx| {
                this.go_with_keys(this.view.after(1), window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousView, window, cx| {
                this.go_with_keys(this.view.after(VIEWS.len() - 1), window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextControl, window, cx| {
                window.focus_next(cx);
                this.focus_moved(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousControl, window, cx| {
                window.focus_prev(cx);
                this.focus_moved(window, cx);
            }))
            .on_action(cx.listener(Self::step))
            .on_key_down(cx.listener(Self::key_pressed))
            .child(self.glide.wheel())
            .child(frame(content, window, cx))
            .children(dialog)
            .children(self.text(cx))
            .children(self.preferences.as_ref().map(|open| open.view.clone()))
            .children(self.closing(window, cx))
    }
}

/// Parts of the window.
impl Shell {
    fn closing(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let open = self.closing.as_ref()?;
        let texts = texts(cx);
        let this = cx.weak_entity();
        let stay = move |window: &mut Window, cx: &mut App| {
            // The window can be closed already.
            let _ = this.update(cx, |this, cx| this.stay(window, cx));
        };
        Some(question(
            texts.close_app,
            (texts.stay, texts.close),
            &open.focus,
            stay,
            |window, _| window.remove_window(),
            window,
            cx,
        ))
    }

    /// The text that is open over the table of a report.
    fn text(&self, cx: &App) -> Option<Entity<TextView>> {
        match &self.dialog.as_ref()?.content {
            Content::Report(report) => report.read(cx).text().cloned(),
            Content::Choice(..) => None,
        }
    }

    fn dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let (label, content) = match &dialog.content {
            Content::Report(report) => (texts(cx).report.into(), report.clone().into_any_element()),
            Content::Choice(choice, _) => {
                (choice.read(cx).title(cx), choice.clone().into_any_element())
            }
        };
        let this = cx.entity().downgrade();
        let close = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            // The window can be closed already.
            let _ = this.update(cx, |this, cx| this.close_dialog(window, cx));
        };
        Some(large_dialog(
            label,
            &dialog.focus,
            content,
            close,
            window,
            cx,
        ))
    }

    fn content(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let store = self.store.read(cx);
        if store.catalog().is_none() {
            // The strip above says why when the connection is lost.
            return match store.link() {
                _ if store.trouble().is_some() => div().into_any_element(),
                Link::Ready => Late::new("loading", texts(cx).loading).into_any_element(),
                Link::Connecting | Link::Lost => {
                    Late::new("connecting", texts(cx).connecting).into_any_element()
                }
            };
        }
        match self.view {
            View::Map => self.map.clone().into_any_element(),
            View::Dashboard => self.dashboard.clone().into_any_element(),
            View::Pipelines => self.pipelines.clone().into_any_element(),
            View::Runs => self.runs.clone().into_any_element(),
        }
    }

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let texts = texts(cx);
        let space = Space::in_window(window);
        let practice = self.store.read(cx).settings().place.practice;
        let picture = if theme(cx).dark {
            Icon::Sun
        } else {
            Icon::Moon
        };
        // Only the empty space moves the window: a press that moves it is not a click.
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(u(TITLE_BAR))
            .pl(u(6.0))
            .pr(u(6.0))
            .child(self.tabs(window, cx))
            .child(
                moves_window(div().id("title-space"))
                    .flex_1()
                    .min_w(u(if space > Space::Least { 32.0 } else { 4.0 }))
                    .h_full(),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(2.0))
                    .when(practice && space > Space::Least, |bar| {
                        bar.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(u(6.0))
                                .mr(u(4.0))
                                .px(u(8.0))
                                .py(u(2.0))
                                .rounded(u(4.0))
                                .bg(theme(cx).marker)
                                .note()
                                .child(icon(Icon::Practice).size(u(14.0)))
                                .child(texts.practice),
                        )
                    })
                    .child(self.place(window, cx))
                    // The settings have it too.
                    .when(space > Space::Least, |bar| {
                        bar.child(
                            Button::icon("theme", picture, texts.theme)
                                .look(Look::Frame)
                                .on_press(cx.listener(|this, _, window, cx| {
                                    this.toggle_theme(&ToggleTheme, window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::icon("open-settings", Icon::Settings, texts.settings)
                            .look(Look::Frame)
                            .open(self.preferences.is_some())
                            .on_press(cx.listener(|this, _, window, cx| {
                                this.toggle_settings(&OpenSettings, window, cx);
                            })),
                    )
                    .child(window_buttons(window, cx)),
            )
    }

    fn tabs(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let space = Space::in_window(window);
        let run = self
            .store
            .read(cx)
            .runs()
            .iter()
            .find(|run| !run.state.is_over())
            .map(|run| match run.state {
                RunState::Review => colors.caution,
                _ => colors.select,
            });
        let is_plain = |view: View| view != self.view && Some(view) != self.pointed;
        let tabs: Vec<_> = VIEWS
            .into_iter()
            .enumerate()
            .map(|(index, view)| {
                let name = view.name(cx);
                let before = index.checked_sub(1).and_then(|index| VIEWS.get(index));
                let line = before.is_some_and(|before| is_plain(*before) && is_plain(view));
                tab(view, name, self.view == view, space, cx)
                    .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                        if *inside {
                            this.pointed = Some(view);
                        } else if this.pointed == Some(view) {
                            this.pointed = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.go_to(view, cx)))
                    .children(run.filter(|_| view == View::Runs).map(|color| {
                        div()
                            .size(u(8.0))
                            .flex_none()
                            .rounded(u(4.0))
                            .bg(color)
                            .when(space < Space::Short, |dot| {
                                dot.absolute().top(u(3.0)).right(u(3.0))
                            })
                    }))
                    .when(line, |tab| {
                        tab.child(
                            div()
                                .absolute()
                                .left(u(-3.0))
                                .top(u(5.0))
                                .w(px(1.0))
                                .h(u(16.0))
                                .bg(colors.text.opacity(0.12)),
                        )
                    })
            })
            .collect();
        div()
            .id("views")
            .role(Role::TabList)
            .flex()
            .min_w_0()
            .gap(u(4.0))
            .children(tabs)
    }

    /// Whose data this is, and the panel to change it.
    fn place(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let store = self.store.read(cx);
        let place = store.settings().place.clone();
        let lost = store.trouble().is_some();
        let state = match store.link() {
            _ if lost => texts(cx).disconnected,
            Link::Ready => "",
            Link::Connecting | Link::Lost => texts(cx).connecting,
        };
        let problem = lost
            || store
                .catalog()
                .is_some_and(|catalog| !catalog.problems.is_empty());
        let name = place_name(place.host.as_deref(), cx);
        let hint = if state.is_empty() {
            format!("{}: {name}", texts(cx).data)
        } else {
            format!("{name}: {state}")
        };
        let picture = if lost {
            Icon::Disconnected
        } else {
            Icon::Connected
        };
        let panel = self.places.then(|| {
            let this = cx.entity();
            popup(
                self.places_panel(&place, state, lost, window, cx),
                Side::Below,
                move |window, cx| {
                    this.update(cx, |this, cx| this.close_places(window, cx));
                },
                window,
                cx,
            )
        });
        div()
            .relative()
            // Without space for the mark, the button has its color.
            .when(
                place.practice && Space::in_window(window) == Space::Least,
                |button| button.rounded(u(6.0)).bg(colors.marker),
            )
            .child(
                Button::icon("place", picture, hint)
                    .look(Look::Frame)
                    .open(self.places)
                    .on_press(cx.listener(|this, _, window, cx| {
                        this.places = true;
                        window.focus(&this.places_focus, cx);
                        cx.notify();
                    })),
            )
            .when(problem, |button| {
                button.child(
                    icon(Icon::Warning)
                        .absolute()
                        .right(u(2.0))
                        .bottom(u(2.0))
                        .size(u(10.0))
                        .text_color(colors.caution),
                )
            })
            .children(panel)
    }

    fn places_panel(
        &self,
        place: &Place,
        state: &'static str,
        lost: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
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
                let name = place_name(host.as_deref(), cx);
                let state = if chosen { state } else { "" };
                menu_item(("host", index), picture, name, state, chosen, cx)
                    .role(Role::MenuItemRadio)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change_place(next.clone(), window, cx);
                    }))
            })
            .collect();
        let practice = Place {
            host: place.host.clone(),
            practice: !place.practice,
        };
        let lines = div()
            .id("places-lines")
            .child(
                div()
                    .px(u(8.0))
                    .py(u(4.0))
                    .note()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text_2)
                    .child(texts.data),
            )
            .children(items)
            .child(div().h(px(1.0)).my(u(6.0)).bg(colors.rule))
            .child(
                menu_item(
                    "practice",
                    Icon::Practice,
                    texts.practice.into(),
                    "",
                    place.practice,
                    cx,
                )
                .role(Role::MenuItemCheckBox)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change_place(practice.clone(), window, cx);
                }))
                .child(help("practice-help", texts.practice_help, cx)),
            )
            .when(lost, |panel| {
                panel.child(div().flex().justify_end().pt(u(6.0)).child(
                    Button::new("connect-place", texts.connect_now).on_press(cx.listener(
                        |this, _, _, cx| {
                            this.store.update(cx, Store::connect);
                        },
                    )),
                ))
            });
        let (next, previous) = (self.places_focus.clone(), self.places_focus.clone());
        div()
            .id("places")
            .role(Role::Menu)
            .aria_label(texts.data)
            .track_focus(&self.places_focus)
            .tab_group()
            .on_action(move |_: &NextControl, window, cx| focus_next_inside(&next, window, cx))
            .on_action(move |_: &PreviousControl, window, cx| {
                focus_previous_inside(&previous, window, cx);
            })
            .w(u(240.0))
            .max_h(
                inside(window).size.height
                    - u(TITLE_BAR).to_pixels(window.rem_size())
                    - px(2.0 * POPUP_SPACE),
            )
            .flex()
            .flex_col()
            .child(
                Scroll::new("places-scroll", lines)
                    .track(&self.places_scroll)
                    .inset(0.0)
                    .outside(POPUP_EDGE)
                    .floating(),
            )
    }

    /// What is wrong with the connection or the data, above the view.
    fn trouble(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let texts = texts(cx);
        let store = self.store.read(cx);
        let (text, detail, lost) = match store.trouble() {
            Some(problem) => {
                let (text, detail) = match problem {
                    LinkProblem::Name(name) => (texts.unknown_host, name.clone()),
                    LinkProblem::Version { .. } => (texts.other_version, String::new()),
                    LinkProblem::Ended(detail) => (
                        texts.disconnected,
                        format!("{} {}", texts.disconnected_help, sentence(detail)),
                    ),
                };
                (text, detail, true)
            }
            None => {
                let problem = store.catalog()?.problems.first()?;
                let (text, detail) = match problem {
                    Problem::HalfWritten { .. } => (texts.half_written, String::new()),
                    Problem::Unreadable { detail } => (texts.unreadable, sentence(detail)),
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

/// A view on the title bar.
fn tab(
    view: View,
    name: &'static str,
    selected: bool,
    space: Space,
    cx: &App,
) -> Stateful<gpui::Div> {
    let colors = theme(cx);
    let hint = SharedString::from(format!("{name} (Alt+{})", view as usize + 1));
    div()
        .id(("view", view as usize))
        .role(Role::Tab)
        .aria_label(name)
        .aria_selected(selected)
        .tab_index(0)
        .relative()
        .flex()
        .items_center()
        .gap(u(6.0))
        .w(u(if space > Space::Icons {
            TAB_WIDTH
        } else {
            SMALL_TAB_WIDTH
        }))
        .min_w_0()
        .h(u(SMALL_CONTROL))
        .px(u(if space == Space::Full { 11.0 } else { 7.0 }))
        .rounded(u(6.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .body()
        .font_weight(FontWeight::MEDIUM)
        .text_color(if selected {
            colors.text
        } else {
            colors.text.opacity(0.7)
        })
        .map(|tab| {
            if selected {
                tab.bg(colors.surface)
            } else {
                tab.hover(move |style| style.bg(colors.frame_hover))
            }
        })
        .focus_visible(move |style| style.border_color(colors.select))
        .child(icon(view.icon()).size(u(14.0)))
        .when(space > Space::Icons, |tab| {
            tab.child(div().flex_1().min_w_0().truncate().child(name))
        })
        // The view that a click just opened does not need its name again.
        .when(!selected || space < Space::Full, |tab| {
            tab.tooltip(move |_, cx| tooltip(hint.clone(), cx))
                .tooltip_show_delay(TOOLTIP_DELAY)
        })
}

/// A line of the data panel, with the state of the connection under the name.
fn menu_item(
    id: impl Into<gpui::ElementId>,
    picture: Icon,
    name: SharedString,
    state: &'static str,
    chosen: bool,
    cx: &App,
) -> Stateful<gpui::Div> {
    let colors = theme(cx);
    div()
        .id(id)
        .aria_label(name.clone())
        .aria_selected(chosen)
        .when(!state.is_empty(), |item| item.aria_description(state))
        .tab_index(0)
        .flex()
        .items_center()
        .gap(u(8.0))
        .min_h(u(32.0))
        .px(u(8.0))
        .py(u(3.0))
        .rounded(u(6.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .body()
        .hover(move |style| style.bg(colors.hover))
        .focus_visible(move |style| style.border_color(colors.select))
        .child(icon(picture).size(u(14.0)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(name))
                .when(!state.is_empty(), |text| {
                    text.child(div().note().text_color(colors.text_2).child(state))
                }),
        )
        .when(chosen, |item| item.child(icon(Icon::Check).size(u(14.0))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smaller_window_shows_less_of_the_title_bar() {
        let spaces = [320.0, 480.0, 680.0, 1280.0].map(Space::of);
        assert_eq!(
            spaces,
            [Space::Least, Space::Icons, Space::Short, Space::Full]
        );
    }

    #[test]
    fn the_arrows_scroll_or_go_to_another_quarter() {
        let none = Modifiers::none();
        let control = Modifiers::control();
        let shift = Modifiers::shift();
        let arrow = |key, modifiers, on_quarter| Arrow::of(key, modifiers, on_quarter);
        let scroll = |direction| Some(Arrow::Scroll(direction));
        let go = |step| Some(Arrow::Go(step));
        assert_eq!(arrow("left", none, false), scroll(Direction::Left));
        assert_eq!(arrow("left", none, true), go(Step::Earlier));
        assert_eq!(arrow("right", none, true), go(Step::Later));
        assert_eq!(arrow("right", shift, true), scroll(Direction::Right));
        assert_eq!(arrow("down", none, true), scroll(Direction::Down));
        assert_eq!(arrow("up", control, true), go(Step::Above));
        assert_eq!(arrow("down", control, true), go(Step::Below));
        assert_eq!(arrow("down", control, false), None);
        assert_eq!(arrow("left", Modifiers::alt(), true), None);
        assert_eq!(arrow("a", none, true), None);
    }

    #[test]
    fn a_position_leads_to_its_view() {
        assert_eq!(View::at(1), Some(View::Dashboard));
        assert_eq!(View::at(4), Some(View::Runs));
        assert_eq!(View::at(5), None);
        assert_eq!(View::at(LAST_VIEW), Some(View::Runs));
        assert_eq!(View::at(0), None);
    }

    #[test]
    fn the_views_go_around() {
        assert_eq!(View::Dashboard.after(1), View::Map);
        assert_eq!(View::Runs.after(1), View::Dashboard);
        assert_eq!(View::Dashboard.after(VIEWS.len() - 1), View::Runs);
    }

    #[test]
    fn a_notification_leads_to_its_run() {
        assert_eq!(run_of_tag("run-12"), Some(12));
        assert_eq!(run_of_tag("run-"), None);
        assert_eq!(run_of_tag("other"), None);
    }
}
