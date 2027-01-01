//! The controls that all views share.

use std::time::Duration;

use gpui::{
    Anchor, AnyElement, AnyView, App, ClickEvent, Context, Deferred, Div, ElementId, FocusHandle,
    FontFeatures, FontWeight, IntoElement, ParentElement, Render, RenderOnce, Role, SharedString,
    Stateful, StyleRefinement, Task, Toggled, Transformation, Window, anchored, deferred, div,
    percentage, point, prelude::*, px, relative, svg,
};

use crate::assets::Icon;
use crate::frame::{inside, round_as_window};
use crate::language::texts;
use crate::shell::{
    CloseApp, GoToView, NextControl, NextView, OpenSettings, PreviousControl, PreviousView,
};
use crate::theme::{font, t, theme, u};

/// Time before a tooltip appears.
pub const TOOLTIP_DELAY: Duration = Duration::from_millis(400);
/// How long the app waits in silence for something that usually comes at once.
pub const PATIENCE: Duration = Duration::from_millis(500);
/// Height of a control.
pub const CONTROL: f32 = 32.0;
/// Height of a button on the title bar.
pub const SMALL_CONTROL: f32 = 28.0;
/// Largest part of the window that a dialog covers.
const MODAL_PART: f32 = 0.94;
/// Layer of a dialog.
const MODAL: usize = 2;
/// Layer of a menu, which can be on a dialog.
const POPUP: usize = 3;
/// A question is over everything, also over a popup.
const QUESTION: usize = POPUP + 2;
/// Width of a question.
const QUESTION_WIDTH: f32 = 448.0;
/// Height of the buttons of a question.
const ANSWER: f32 = 48.0;
/// Height of a row of a table.
pub const ROW: f32 = 28.0;
/// Space that the close button of a large dialog needs at the right of the first line.
pub const CLOSE_SPACE: f32 = 36.0;
/// Usual width of a large dialog.
const LARGE: f32 = 1280.0;
/// The part of the height of the window that a large dialog has.
const LARGE_PART: f32 = 0.9;

/// Digits with the same width, so that the numbers of a column line up.
pub fn same_width_digits() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".to_owned(), 1)]))
}

/// Time between two looks at the clock while a countdown is visible.
const TICK: Duration = Duration::from_millis(200);
/// The same, for a person who wants less movement.
const SLOW_TICK: Duration = Duration::from_secs(1);

/// Draws a view again soon, because it shows a countdown. `place` is where the view keeps this task, so that only
/// one of them waits.
pub fn keep_time<V: 'static>(
    view: &mut V,
    place: fn(&mut V) -> &mut Option<Task<()>>,
    cx: &mut Context<V>,
) {
    if place(view).is_some() {
        return;
    }
    let tick = if cx.reduce_motion() { SLOW_TICK } else { TICK };
    *place(view) = Some(cx.spawn(async move |this, cx| {
        cx.background_executor().timer(tick).await;
        // The view can be closed already.
        let _ = this.update(cx, |this, cx| {
            *place(this) = None;
            cx.notify();
        });
    }));
}

/// Styles for text.
pub trait TextStyles: Styled + Sized {
    /// The name of a view.
    fn title(self) -> Self {
        self.text_size(t(20.0))
            .line_height(t(26.0))
            .font_weight(FontWeight::SEMIBOLD)
    }

    /// The name of a part.
    fn section(self) -> Self {
        self.text_size(t(16.0))
            .line_height(t(22.0))
            .font_weight(FontWeight::SEMIBOLD)
    }

    /// Usual text.
    fn body(self) -> Self {
        self.text_size(t(14.0)).line_height(t(20.0))
    }

    /// Small text.
    fn note(self) -> Self {
        self.text_size(t(12.5)).line_height(t(16.0))
    }

    /// The smallest text, for the keys of a shortcut.
    fn small(self) -> Self {
        self.text_size(t(10.67)).line_height(t(14.0))
    }

    /// Text for columns of numbers.
    fn numbers(self) -> Self {
        self.font_features(same_width_digits())
    }
}

impl<T: Styled> TextStyles for T {}

/// An icon with the color of the text around it.
#[derive(IntoElement)]
pub struct IconView {
    icon: Icon,
    turned: bool,
    style: StyleRefinement,
}

/// An icon of 16 pixels.
pub fn icon(icon: Icon) -> IconView {
    IconView {
        icon,
        turned: false,
        style: StyleRefinement::default(),
    }
    .size(u(16.0))
    .flex_none()
}

impl IconView {
    /// Turns it upside down, as the arrow of an open menu.
    pub fn turned(mut self, turned: bool) -> Self {
        self.turned = turned;
        self
    }
}

impl Styled for IconView {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for IconView {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        // GPUI draws an icon only with a color of its own.
        let color = self.style.text.color.unwrap_or(window.text_style().color);
        let mut drawing = svg().path(self.icon.path());
        *drawing.style() = self.style;
        if self.turned {
            drawing = drawing.with_transformation(Transformation::rotate(percentage(0.5)));
        }
        drawing.text_color(color)
    }
}

/// How a button looks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// The main action of a view.
    Main,
    /// Another action.
    Quiet,
    /// An action in the settings, which is smaller. It has no tooltip.
    Small,
    /// A small action beside a control, with an edge. It has no tooltip.
    Beside,
    /// An action on the title bar, which is smaller.
    Frame,
    /// An answer to a question, which is larger.
    Answer,
    /// The answer that does what the question says.
    MainAnswer,
}

/// What a button shows for a while in place of its text. Its width stays the same, so each text has to
/// be shorter than the usual one.
pub enum Status {
    /// It works, and nobody can press it again.
    Busy(&'static str),
    /// It is done.
    Done(&'static str),
    /// It did not work. The detail is the tooltip.
    Failed(&'static str, SharedString),
    /// Nobody can press it for some time. `left` is this time, `passed` is the part of it that is over, from 0 to
    /// 1, and `why` is the tooltip.
    Paused {
        left: SharedString,
        passed: f32,
        why: &'static str,
    },
}

/// What a control does when it is pressed.
type Press = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>;

/// A button with an icon, a text, or both.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    only_icon: bool,
    look: Look,
    selected: Option<bool>,
    open: Option<bool>,
    disabled: bool,
    status: Option<Status>,
    press: Option<Press>,
}

impl Button {
    /// A button with a text.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            only_icon: false,
            look: Look::Quiet,
            selected: None,
            open: None,
            disabled: false,
            status: None,
            press: None,
        }
    }

    /// A button with only an icon. The text is its tooltip.
    pub fn icon(id: impl Into<ElementId>, icon: Icon, label: impl Into<SharedString>) -> Self {
        Self {
            icon: Some(icon),
            only_icon: true,
            ..Self::new(id, label)
        }
    }

    /// Adds an icon before the text.
    pub fn with_icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Changes how it looks.
    pub fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }

    /// Makes it one of several choices.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    /// Makes it the button of a panel, which can be open.
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    /// Makes it impossible to press.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows how its action goes, in the button itself.
    pub fn status(mut self, status: Option<Status>) -> Self {
        self.status = status;
        self
    }

    /// What it does.
    pub fn on_press(
        mut self,
        press: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.press = Some(Box::new(press));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = theme(cx);
        let open = self.open == Some(true);
        let selected = open || self.selected == Some(true);
        let hover = match self.look {
            Look::Frame => colors.frame_hover,
            Look::Quiet | Look::Small | Look::Beside | Look::Answer => colors.hover,
            Look::Main => colors.accent.opacity(0.88),
            Look::MainAnswer => colors.accent.opacity(0.9),
        };
        let (size, picture_size) = match self.look {
            Look::Frame | Look::Small => (SMALL_CONTROL, 14.0),
            Look::Beside => (SMALL_CONTROL, 12.0),
            Look::Main | Look::Quiet => (CONTROL, 16.0),
            Look::Answer | Look::MainAnswer => (ANSWER, 16.0),
        };
        let label = self.label.clone();
        let has_tooltip = !matches!(self.look, Look::Small | Look::Beside);
        let busy = matches!(self.status, Some(Status::Busy(_)));
        let passed = match self.status {
            Some(Status::Paused { passed, .. }) => Some(passed.clamp(0.0, 1.0)),
            _ => None,
        };
        let off = self.disabled || passed.is_some();
        let (status, detail): (Option<(_, SharedString, _)>, Option<SharedString>) =
            match self.status {
                None => (None, None),
                Some(Status::Busy(text)) => (Some((self.icon, text.into(), colors.text_2)), None),
                Some(Status::Done(text)) => (
                    Some((Some(Icon::Check), text.into(), colors.positive)),
                    None,
                ),
                Some(Status::Failed(text, detail)) => (
                    Some((Some(Icon::Warning), text.into(), colors.negative)),
                    Some(detail),
                ),
                Some(Status::Paused { left, why, .. }) => (
                    Some((Some(Icon::Clock), left, colors.text_2)),
                    Some(why.into()),
                ),
            };
        let spoken = status
            .as_ref()
            .map_or_else(|| self.label.clone(), |(_, text, _)| text.clone());
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(spoken)
            .when_some(self.open, |button, open| button.aria_expanded(open))
            .when_some(self.selected, |button, selected| {
                button.aria_toggled(if selected {
                    Toggled::True
                } else {
                    Toggled::False
                })
            })
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(u(8.0))
            .h(u(size))
            .rounded(u(6.0))
            .body()
            .whitespace_nowrap()
            .border_1()
            .border_color(gpui::transparent_black())
            .map(|button| {
                if self.only_icon {
                    button.w(u(size))
                } else if matches!(self.look, Look::Answer | Look::MainAnswer) {
                    button.px(u(14.0)).font_weight(FontWeight::MEDIUM)
                } else {
                    button.px(u(12.0))
                }
            })
            .map(|button| match self.look {
                Look::Main => button.bg(colors.accent).text_color(colors.on_accent),
                Look::MainAnswer => button
                    .border_color(colors.rule)
                    .bg(colors.accent)
                    .text_color(colors.on_accent),
                Look::Answer => button
                    .border_color(colors.rule)
                    .bg(colors.dialog)
                    .text_color(colors.text),
                Look::Quiet if !self.only_icon && self.selected.is_none() => button
                    .border_color(colors.rule_strong)
                    .text_color(colors.text),
                Look::Beside => button
                    .border_color(colors.rule)
                    .bg(colors.button)
                    .text_color(colors.text),
                Look::Small => button.text_color(colors.muted),
                Look::Quiet | Look::Frame => {
                    button.text_color(if selected { colors.text } else { colors.text_2 })
                }
            })
            .when(selected, |button| button.bg(hover))
            .when(self.disabled && passed.is_none(), |button| {
                button.opacity(0.4).cursor_not_allowed()
            })
            // A pause keeps its time easy to read, so the button loses its color and not its text.
            .when(passed.is_some(), |button| {
                button
                    .bg(gpui::transparent_black())
                    .border_color(colors.rule)
                    .cursor_not_allowed()
            })
            .when(!off, |button| {
                button
                    .tab_index(0)
                    .focus_visible(move |style| style.border_color(colors.select))
            })
            .when(!off && !busy, |button| {
                button
                    .hover(move |style| style.bg(hover))
                    .when_some(self.press, |button, press| {
                        button.on_click(move |event, window, cx| {
                            cx.stop_propagation();
                            press(event, window, cx);
                        })
                    })
            })
            // The part of a pause that is over fills the button from the left.
            .when_some(passed, |button, passed| {
                button.relative().child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(relative(passed))
                        .rounded(u(5.0))
                        .bg(colors.hover),
                )
            })
            .map(|button| {
                let content = |picture: Option<Icon>, text: Option<SharedString>| {
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(u(8.0))
                        .children(picture.map(|picture| icon(picture).size(u(picture_size))))
                        .children(text)
                };
                let usual = content(self.icon, (!self.only_icon).then_some(self.label));
                match status {
                    None => button.child(usual),
                    // The usual text still gives the width.
                    Some((picture, text, color)) => {
                        button.relative().child(usual.invisible()).child(
                            content(picture, Some(text))
                                .absolute()
                                .inset_0()
                                .numbers()
                                .text_color(color),
                        )
                    }
                }
            })
            .when_some(detail, |button, detail| {
                button
                    .tooltip(move |_, cx| tooltip(detail.clone(), cx))
                    .tooltip_show_delay(TOOLTIP_DELAY)
            })
            .when(self.only_icon && !open && has_tooltip, |button| {
                button
                    .tooltip(move |_, cx| tooltip(label.clone(), cx))
                    .tooltip_show_delay(TOOLTIP_DELAY)
            })
    }
}

/// The text of a tooltip.
pub struct Tooltip {
    lines: Vec<(SharedString, bool)>,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tooltip_box(
            self.lines
                .iter()
                .map(|(line, strong)| (line.clone(), *strong)),
            cx,
        )
    }
}

/// The box of a tooltip. The strong lines are the data, and the others explain it.
///
/// The lines are blocks, not a flex column: GPUI sizes a column before it knows its width, so the box
/// would have the height of text that does not wrap.
pub fn tooltip_box(lines: impl IntoIterator<Item = (SharedString, bool)>, cx: &App) -> Div {
    let colors = theme(cx);
    tooltip_card(cx)
        .px(u(10.0))
        .py(u(6.0))
        .max_w(u(320.0))
        .children(lines.into_iter().map(|(line, strong)| {
            div()
                .text_color(if strong { colors.text } else { colors.text_2 })
                .when(strong, |line| line.font_weight(FontWeight::SEMIBOLD))
                .child(line)
        }))
}

/// The box of a tooltip, without its content.
pub fn tooltip_card(cx: &App) -> Div {
    let colors = theme(cx);
    div()
        .m(u(4.0))
        .rounded(u(6.0))
        .border_1()
        .border_color(colors.rule)
        .bg(colors.raised)
        .shadow_md()
        // A tooltip is outside of the view that sets the font.
        .font_family(font(cx))
        .note()
}

/// A tooltip with one text.
pub fn tooltip(text: impl Into<SharedString>, cx: &mut App) -> AnyView {
    let line = (text.into(), false);
    cx.new(|_| Tooltip { lines: vec![line] }).into()
}

/// A tooltip with a strong first line.
pub fn tooltip_with_title(
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    cx: &mut App,
) -> AnyView {
    let lines = vec![(title.into(), true), (text.into(), false)];
    cx.new(|_| Tooltip { lines }).into()
}

/// A tooltip with several lines. The strong ones are the data, and the others explain it.
pub fn tooltip_with_lines(lines: Vec<(SharedString, bool)>, cx: &mut App) -> AnyView {
    cx.new(|_| Tooltip { lines }).into()
}

/// A `?` that explains something in its tooltip.
pub fn help(id: impl Into<ElementId>, text: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let colors = theme(cx);
    let text = text.into();
    let shown = text.clone();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(texts(cx).help)
        .aria_description(text)
        .flex_none()
        .p(u(2.0))
        .rounded(u(6.0))
        .text_color(colors.text_3)
        .hover(move |style| style.text_color(colors.text))
        .child(icon(Icon::Help).size(u(14.0)))
        .tooltip(move |_, cx| tooltip(shown.clone(), cx))
        .tooltip_show_delay(Duration::from_millis(100))
}

/// A choice of yes or no.
pub fn checkbox(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    press: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let colors = theme(cx);
    let label = label.into();
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .tab_index(0)
        .flex()
        .items_center()
        .gap(u(8.0))
        .py(u(4.0))
        .rounded(u(6.0))
        .body()
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |style| style.border_color(colors.select))
        .on_click(press)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(u(18.0))
                .rounded(u(4.0))
                .border_1()
                .map(|mark| {
                    if checked {
                        mark.border_color(colors.accent)
                            .bg(colors.accent)
                            .text_color(colors.on_accent)
                            .child(icon(Icon::Check).size(u(14.0)))
                    } else {
                        mark.border_color(colors.rule_strong)
                    }
                }),
        )
        .child(div().min_w_0().child(label))
}

/// A name and its value, on one line.
pub fn fact(name: impl Into<SharedString>, value: impl IntoElement, cx: &App) -> Div {
    let colors = theme(cx);
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(u(12.0))
        .min_h(u(ROW))
        .body()
        .child(
            div()
                .flex_none()
                .text_color(colors.text_2)
                .child(name.into()),
        )
        .child(div().min_w_0().numbers().child(value))
}

/// Something in the middle of an empty view, such as a problem and its action.
pub fn in_the_middle(children: impl IntoIterator<Item = AnyElement>) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(u(12.0))
        .p(u(24.0))
        .body()
        .children(children)
}

/// Moves the focus to the next control inside an element, and starts again after the last one.
pub fn focus_next_inside(area: &FocusHandle, window: &mut Window, cx: &mut App) {
    if area.contains_focused(window, cx) {
        window.focus_next(cx);
    }
    if !area.contains_focused(window, cx) {
        window.focus(area, cx);
        window.focus_next(cx);
    }
}

/// Moves the focus to the control before inside an element, and starts again from the last one.
pub fn focus_previous_inside(area: &FocusHandle, window: &mut Window, cx: &mut App) {
    let before = window.focused(cx);
    if before.as_ref() != Some(area) && area.contains_focused(window, cx) {
        window.focus_prev(cx);
        if area.contains_focused(window, cx) && !area.is_focused(window) {
            return;
        }
    }
    // The last control is the one from which the next one is outside.
    window.focus(area, cx);
    let mut last = area.clone();
    loop {
        window.focus_next(cx);
        match window.focused(cx) {
            Some(next) if next != last && next != *area && area.contains(&next, window) => {
                last = next;
            }
            _ => break,
        }
    }
    window.focus(&last, cx);
}

/// A large dialog, with its close button. Its content has the title and leaves space for the button.
pub fn large_dialog(
    label: impl Into<SharedString>,
    focus: &FocusHandle,
    content: impl IntoElement,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let panel = div()
        .id("dialog")
        .relative()
        .w(u(LARGE))
        .h(inside(window).size.height * LARGE_PART)
        .child(
            // The same color as behind the settings.
            div()
                .size_full()
                .rounded(u(11.0))
                .overflow_hidden()
                .bg(theme(cx).inset)
                .child(content),
        )
        .child(div().absolute().top(u(12.0)).right(u(16.0)).child(
            Button::icon("close-dialog", Icon::Close, texts(cx).close).on_press(close.clone()),
        ));
    modal(label, focus, panel, close, window, cx)
}

/// A text in the middle about something that is on its way. It appears only when the wait is real.
#[derive(IntoElement)]
pub struct Late {
    id: ElementId,
    text: &'static str,
}

impl Late {
    /// Another identity starts another wait.
    pub fn new(id: impl Into<ElementId>, text: &'static str) -> Self {
        Self {
            id: id.into(),
            text,
        }
    }
}

impl RenderOnce for Late {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_late = window.use_keyed_state(self.id, cx, |_, cx| {
            cx.spawn(async move |is_late, cx| {
                cx.background_executor().timer(PATIENCE).await;
                // It can be here already, and then the text is gone.
                let _ = is_late.update(cx, |is_late, cx| {
                    *is_late = true;
                    cx.notify();
                });
            })
            .detach();
            false
        });
        in_the_middle(is_late.read(cx).then(|| {
            div()
                .text_color(theme(cx).text_2)
                .child(self.text)
                .into_any_element()
        }))
    }
}

/// A question over everything else. Enter says yes, and the action to go back says no.
pub fn question(
    text: &'static str,
    (no, yes): (&'static str, &'static str),
    focus: &FocusHandle,
    stay: impl Fn(&mut Window, &mut App) + Clone + 'static,
    accept: impl Fn(&mut Window, &mut App) + Clone + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let texts = texts(cx);
    let (stay_outside, accept_with_key) = (stay.clone(), accept.clone());
    let panel = div()
        .id("question")
        .w(u(QUESTION_WIDTH))
        .px(u(32.0))
        .py(u(20.0))
        .flex()
        .flex_col()
        .gap(u(20.0))
        .capture_key_down(move |event, window, cx| {
            if event.keystroke.key == "enter" {
                cx.stop_propagation();
                accept_with_key(window, cx);
            }
        })
        .on_action(|_: &OpenSettings, _, _| {})
        .on_action(|_: &CloseApp, _, _| {})
        .child(div().section().child(text))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(u(8.0))
                .child(
                    Button::new("no", format!("{no} ({})", texts.escape_key))
                        .look(Look::Answer)
                        .on_press(move |_, window, cx| stay(window, cx)),
                )
                .child(
                    Button::new("yes", format!("{yes} ({})", texts.enter_key))
                        .look(Look::MainAnswer)
                        .on_press(move |_, window, cx| accept(window, cx)),
                ),
        );
    layer(
        text,
        focus,
        panel,
        move |_, window, cx| stay_outside(window, cx),
        window,
        cx,
    )
    .with_priority(QUESTION)
    .into_any_element()
}

/// A panel in the middle of the window that keeps the focus inside. A press outside of it closes it.
pub fn modal(
    label: impl Into<SharedString>,
    focus: &FocusHandle,
    panel: Stateful<Div>,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    layer(label, focus, panel, close, window, cx)
        .with_priority(MODAL)
        .into_any_element()
}

/// A panel in the middle of the window, over the views. The priority says what is over what.
fn layer(
    label: impl Into<SharedString>,
    focus: &FocusHandle,
    panel: Stateful<Div>,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> Deferred {
    let colors = theme(cx);
    let inside = inside(window);
    let (next, previous) = (focus.clone(), focus.clone());
    deferred(
        anchored().position(inside.origin).child(
            round_as_window(div().id("scrim"), window)
                .occlude()
                .w(inside.size.width)
                .h(inside.size.height)
                .flex()
                .items_center()
                .justify_center()
                .bg(colors.scrim)
                .on_click(close)
                .child(
                    panel
                        .role(Role::Dialog)
                        .aria_label(label.into())
                        .track_focus(focus)
                        .tab_group()
                        .on_action(move |_: &NextControl, window, cx| {
                            focus_next_inside(&next, window, cx);
                        })
                        // The view behind a dialog does not change.
                        .on_action(|_: &GoToView, _, _| {})
                        .on_action(|_: &NextView, _, _| {})
                        .on_action(|_: &PreviousView, _, _| {})
                        .on_action(move |_: &PreviousControl, window, cx| {
                            focus_previous_inside(&previous, window, cx);
                        })
                        .max_w(inside.size.width * MODAL_PART)
                        .max_h(inside.size.height * MODAL_PART)
                        .rounded(u(12.0))
                        .border_1()
                        .border_color(colors.rule)
                        .bg(colors.dialog)
                        .text_color(colors.text)
                        .shadow_lg()
                        // A press inside does not close it.
                        .on_click(|_, _, cx| cx.stop_propagation()),
                ),
        ),
    )
}

/// Where a popup opens, next to its control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Below,
    Above,
}

/// Space between a popup and its control.
pub const POPUP_SPACE: f32 = 6.0;

/// Space around the lines of a popup. Its scrollbar is there.
pub const POPUP_EDGE: f32 = 6.0;

/// A menu at the bottom right of a control, above everything else.
///
/// A press outside of it only closes it. If the press also reached the control, it would open the
/// menu again.
pub fn popup(
    menu: Stateful<Div>,
    side: Side,
    close: impl Fn(&mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> Div {
    let colors = theme(cx);
    let size = window.viewport_size();
    let (corner, space) = match side {
        Side::Below => (Anchor::TopRight, POPUP_SPACE),
        Side::Above => (Anchor::BottomRight, -POPUP_SPACE),
    };
    div()
        .absolute()
        .map(|place| match side {
            Side::Below => place.top_full(),
            Side::Above => place.bottom_full(),
        })
        .right_0()
        .child(
            deferred(
                anchored().position(point(px(0.0), px(0.0))).child(
                    div()
                        .occlude()
                        .w(size.width)
                        .h(size.height)
                        .on_any_mouse_down(move |_, window, cx| {
                            cx.stop_propagation();
                            close(window, cx);
                        }),
                ),
            )
            .with_priority(POPUP),
        )
        .child(
            deferred(
                anchored()
                    .anchor(corner)
                    .offset(point(px(0.0), px(space)))
                    .snap_to_window_with_margin(px(16.0))
                    .child(
                        menu.occlude()
                            .max_w(size.width * MODAL_PART)
                            .p(u(POPUP_EDGE))
                            .rounded(u(12.0))
                            .border_1()
                            .border_color(colors.rule)
                            .bg(colors.raised)
                            .text_color(colors.text)
                            .shadow_md(),
                    ),
            )
            .with_priority(POPUP + 1),
        )
}

/// The text as a sentence: a capital letter at the start and a period at the end. An error starts in lowercase, because it can continue another text.
pub fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut rest = text.chars();
    let Some(first) = rest.next() else {
        return String::new();
    };
    let end = if text.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    };
    first.to_uppercase().chain(rest).collect::<String>() + end
}

/// A problem in a sentence.
pub fn warning(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex()
        .gap(u(8.0))
        .body()
        .text_color(theme(cx).caution)
        .child(icon(Icon::Warning).mt(u(2.0)))
        .child(div().flex_1().min_w_0().child(text.into()))
}

/// Opens a page in the browser. An address can come from a source, so only secure pages open.
pub fn open_page(address: &str, cx: &App) {
    if address.starts_with("https://") {
        cx.open_url(address);
    }
}

#[cfg(test)]
pub mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{
        AvailableSpace, Pixels, Size, TestAppContext, VisualTestContext, WindowAppearance, canvas,
        size,
    };

    use super::*;
    use crate::theme::{Appearance, apply};

    #[test]
    fn an_error_reads_as_a_sentence() {
        let cases = [
            ("the status is 500", "The status is 500."),
            (
                "the file is wrong. The file stays",
                "The file is wrong. The file stays.",
            ),
            ("Ready.", "Ready."),
            ("época", "Época."),
            ("/data/facts.json: no space", "/data/facts.json: no space."),
            ("", ""),
        ];
        for (text, expected) in cases {
            assert_eq!(sentence(text), expected);
        }
    }

    /// The size of a box in the space that GPUI gives to a tooltip.
    pub fn measure(
        cx: &mut VisualTestContext,
        make: impl FnOnce(&App) -> Div + 'static,
    ) -> Size<Pixels> {
        let measured = Rc::new(Cell::new(None));
        let result = measured.clone();
        cx.draw(
            point(px(0.0), px(0.0)),
            size(px(800.0), px(600.0)),
            move |_, _| {
                canvas(
                    move |_, window, cx| {
                        result.set(Some(make(cx).into_any_element().layout_as_root(
                            AvailableSpace::min_size(),
                            window,
                            cx,
                        )));
                    },
                    |_, _, _, _| {},
                )
            },
        );
        measured.get().expect("the canvas was measured")
    }

    #[gpui::test]
    fn the_box_of_a_tooltip_has_the_height_of_its_lines(cx: &mut TestAppContext) {
        cx.update(|cx| apply(Appearance::Light, WindowAppearance::Light, cx));
        let cx = cx.add_empty_window();
        let long = || {
            let text = "It never tries again by itself. ".repeat(6);
            [
                ("Stop".into(), true),
                (text.trim().to_owned().into(), false),
            ]
        };
        let short = measure(cx, |cx| {
            tooltip_box([("Stop".into(), true), ("Short".into(), false)], cx)
        });
        let expected = measure(cx, move |cx| tooltip_box(long(), cx).w(u(320.0)));
        let actual = measure(cx, move |cx| tooltip_box(long(), cx));
        assert!(expected.height > short.height, "the long text must wrap");
        assert_eq!(actual, expected);
    }
}
