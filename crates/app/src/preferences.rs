//! The settings: how the app looks, and its language.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    ParentElement, Pixels, Render, Role, ScrollHandle, SharedString, Stateful, Styled,
    Subscription, Window, div, prelude::*, px,
};

use crate::assets::Icon;
use crate::frame::inside;
use crate::language::{Language, texts};
use crate::planned::PLANNED;
use crate::scroll::{Area, Scroll};
use crate::settings::Settings;
use crate::shell::{Back, NextControl, PreviousControl, apply_language};
use crate::store::Store;
use crate::theme::{
    self, Appearance, Percent, ROOT, TEXT_SIZES, TYPEFACES, Typeface, ZOOMS, apply_font, theme, u,
};
use crate::ui::{
    Button, Look, POPUP_EDGE, POPUP_SPACE, SMALL_CONTROL, Side, TOOLTIP_DELAY, TextStyles, icon,
    modal, popup, tooltip,
};

/// Width of the settings.
const WIDTH: f32 = 900.0;
/// Part of the height of the window that they use.
const HEIGHT: f32 = 0.8;
/// Width of the list of sections, with and without names.
const SECTIONS: (f32, f32) = (232.0, 48.0);
/// Smallest width of a window that has space for the names of the sections.
const WIDE: f32 = 760.0;
/// Width of the control of a setting.
const CONTROL_WIDTH: f32 = 176.0;
/// Width of the menu of languages, which shows two names on each line.
const LANGUAGES_WIDTH: f32 = 304.0;
/// Largest height of a menu. It cuts a line, which shows that there are more.
const MENU_HEIGHT: f32 = 306.0;
/// Smallest space between a menu and the edge of the settings.
const MENU_MARGIN: f32 = 8.0;
/// Height of the edges of a menu, above and below its lines.
const MENU_EDGES: f32 = 14.0;
/// Name of the main key of the shortcuts.
pub const MAIN_KEY: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Ctrl"
};

/// A setting that the person can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Theme,
    Zoom,
    Font,
    TextSize,
    Language,
}

const FIELDS: [Field; 5] = [
    Field::Theme,
    Field::Zoom,
    Field::Font,
    Field::TextSize,
    Field::Language,
];
const APPEARANCES: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];

/// A line of a menu.
struct Choice {
    label: SharedString,
    /// The same name in its own language.
    own_name: &'static str,
    /// The font that draws it.
    font: Option<&'static str>,
    /// Why it cannot be chosen yet.
    notice: Option<&'static str>,
}

impl Choice {
    fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            own_name: "",
            font: None,
            notice: None,
        }
    }
}

/// The menu that is open.
struct Menu {
    field: Field,
    /// The line that Enter chooses.
    active: usize,
}

/// What the settings ask for.
pub enum PreferencesEvent {
    /// The person is done.
    Close,
}

/// The settings, over the window.
pub struct Preferences {
    store: Entity<Store>,
    focus: FocusHandle,
    content: ScrollHandle,
    /// Each setting, to show the one with the focus.
    rows: [FocusHandle; FIELDS.len()],
    /// The control that opened the menu gets the focus back.
    controls: [FocusHandle; FIELDS.len()],
    /// Where each control was in the last picture, to know the space around it.
    places: [Rc<Cell<Bounds<Pixels>>>; FIELDS.len()],
    menu_focus: FocusHandle,
    menu: Option<Menu>,
    lines: ScrollHandle,
    /// Names of the fonts of this computer.
    fonts: Vec<String>,
    _focused: Vec<Subscription>,
}

impl EventEmitter<PreferencesEvent> for Preferences {}

/// Changes the settings and shows the result.
pub fn change(
    store: &Entity<Store>,
    change: impl FnOnce(&mut Settings),
    window: &Window,
    cx: &mut App,
) {
    let font = store.read(cx).settings().font;
    store.update(cx, |store, cx| store.change_settings(change, cx));
    let settings = store.read(cx).settings();
    let (language, appearance, new_font) = (settings.language, settings.appearance, settings.font);
    apply_language(language, cx);
    theme::apply(appearance, window.appearance(), cx);
    if new_font != font {
        apply_font(new_font, cx);
    }
}

impl Preferences {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows: [FocusHandle; FIELDS.len()] = std::array::from_fn(|_| cx.focus_handle());
        let focused = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                cx.on_focus_in(row, window, move |this, window, cx| {
                    // With the pointer, it would move the control before the press ends.
                    if window.last_input_was_keyboard() {
                        this.content.scroll_to_item(index);
                        // This runs inside a draw, where a request for another one is lost.
                        cx.defer_in(window, |_, _, cx| cx.notify());
                    }
                })
            })
            .collect();
        let preferences = Self {
            store,
            focus: cx.focus_handle(),
            content: ScrollHandle::new(),
            rows,
            controls: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            places: std::array::from_fn(|_| Rc::default()),
            menu_focus: cx.focus_handle(),
            menu: None,
            lines: ScrollHandle::new(),
            fonts: cx.text_system().all_font_names(),
            _focused: focused,
        };
        window.focus(&preferences.focus, cx);
        preferences
    }

    fn choices(&self, field: Field, cx: &App) -> Vec<Choice> {
        let texts = texts(cx);
        let percents = |levels: &[u16]| {
            levels
                .iter()
                .map(|level| Choice::new(format!("{level}%")))
                .collect()
        };
        match field {
            Field::Theme => [texts.of_system, texts.light, texts.dark]
                .map(Choice::new)
                .into(),
            Field::Zoom => percents(ZOOMS),
            Field::TextSize => percents(TEXT_SIZES),
            Field::Font => self
                .typefaces()
                .map(|(typeface, name)| Choice {
                    font: Some(name),
                    ..Choice::new(match typeface {
                        Typeface::Own => name,
                        Typeface::System => texts.of_system,
                        Typeface::Serif => texts.serif,
                        Typeface::Mono => texts.mono,
                    })
                })
                .collect(),
            Field::Language => std::iter::once(Choice::new(texts.system_language))
                .chain(Language::ALL.map(|language| {
                    let (name, own_name) = language.names();
                    Choice {
                        own_name,
                        ..Choice::new(name)
                    }
                }))
                .chain(PLANNED.iter().map(|language| Choice {
                    own_name: language.own_name,
                    notice: Some(language.notice),
                    ..Choice::new(language.name)
                }))
                .collect(),
        }
    }

    /// The fonts that this computer has, with their names.
    fn typefaces(&self) -> impl Iterator<Item = (Typeface, &'static str)> {
        TYPEFACES
            .into_iter()
            .filter_map(|typeface| Some((typeface, typeface.find(&self.fonts)?)))
    }

    /// The line of the menu with the value now.
    fn chosen(&self, field: Field, cx: &App) -> usize {
        let settings = self.store.read(cx).settings();
        match field {
            Field::Theme => APPEARANCES
                .iter()
                .position(|choice| *choice == settings.appearance),
            Field::Zoom => ZOOMS.iter().position(|level| *level == settings.zoom.0),
            Field::TextSize => TEXT_SIZES
                .iter()
                .position(|level| *level == settings.text_size.0),
            Field::Font => self
                .typefaces()
                .position(|(typeface, _)| typeface == settings.font),
            Field::Language => settings
                .language
                .and_then(|chosen| Language::ALL.iter().position(|one| *one == chosen))
                .map(|index| index + 1),
        }
        .unwrap_or(0)
    }

    /// Uses a line of a menu. Nothing happens with a language that the app does not have yet.
    fn choose(&mut self, field: Field, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let typeface = self.typefaces().nth(index).map(|(typeface, _)| typeface);
        let language = match index.checked_sub(1) {
            None => None,
            Some(index) => match Language::ALL.get(index) {
                Some(language) => Some(*language),
                None if field == Field::Language => return,
                None => None,
            },
        };
        change(
            &self.store,
            |settings| match field {
                Field::Theme => {
                    settings.appearance = APPEARANCES.get(index).copied().unwrap_or_default();
                }
                Field::Zoom => {
                    settings.zoom = ZOOMS.get(index).copied().map(Percent).unwrap_or_default();
                }
                Field::TextSize => {
                    settings.text_size = TEXT_SIZES
                        .get(index)
                        .copied()
                        .map(Percent)
                        .unwrap_or_default();
                }
                Field::Font => settings.font = typeface.unwrap_or_default(),
                Field::Language => settings.language = language,
            },
            window,
            cx,
        );
        self.close_menu(window, cx);
    }

    fn reset(&self, field: Field, window: &Window, cx: &mut App) {
        let usual = Settings::default();
        change(
            &self.store,
            |settings| match field {
                Field::Theme => settings.appearance = usual.appearance,
                Field::Zoom => settings.zoom = usual.zoom,
                Field::TextSize => settings.text_size = usual.text_size,
                Field::Font => settings.font = usual.font,
                Field::Language => settings.language = usual.language,
            },
            window,
            cx,
        );
    }

    fn is_usual(&self, field: Field, cx: &App) -> bool {
        let (settings, usual) = (self.store.read(cx).settings(), Settings::default());
        match field {
            Field::Theme => settings.appearance == usual.appearance,
            Field::Zoom => settings.zoom == usual.zoom,
            Field::TextSize => settings.text_size == usual.text_size,
            Field::Font => settings.font == usual.font,
            Field::Language => settings.language == usual.language,
        }
    }

    fn open_menu(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.chosen(field, cx);
        self.menu = Some(Menu { field, active });
        self.lines = ScrollHandle::new();
        self.lines.scroll_to_item(active);
        window.focus(&self.menu_focus, cx);
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            window.focus(&self.controls[menu.field as usize], cx);
            cx.notify();
        }
    }

    fn press_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Menu { field, active }) = self.menu else {
            return;
        };
        let last = self.choices(field, cx).len().saturating_sub(1);
        let next = match event.keystroke.key.as_str() {
            "down" => (active + 1).min(last),
            "up" => active.saturating_sub(1),
            "home" => 0,
            "end" => last,
            "enter" | "space" => {
                cx.stop_propagation();
                return self.choose(field, active, window, cx);
            }
            _ => return,
        };
        cx.stop_propagation();
        self.menu = Some(Menu {
            field,
            active: next,
        });
        self.lines.scroll_to_item(next);
        cx.notify();
    }
}

impl Render for Preferences {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = inside(window).size;
        let wide = is_wide(window);
        let panel = div()
            .id("settings")
            .w(u(WIDTH))
            .h(space.height * HEIGHT)
            .flex()
            .body()
            .child(
                // One color behind the sections and the content.
                div()
                    .flex()
                    .size_full()
                    .rounded(u(11.0))
                    .bg(theme(cx).inset)
                    .child(self.sections(wide, cx))
                    .child(self.content(window, cx)),
            );
        modal(
            texts(cx).settings,
            &self.focus,
            panel,
            cx.listener(|_, _, _, cx| cx.emit(PreferencesEvent::Close)),
            window,
            cx,
        )
    }
}

/// Parts of the settings.
impl Preferences {
    fn sections(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let texts = texts(cx);
        let close = Button::icon("close-settings", Icon::Close, texts.close)
            .look(Look::Small)
            .on_press(cx.listener(|_, _, _, cx| cx.emit(PreferencesEvent::Close)));
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(u(8.0))
            .w(u(if wide { SECTIONS.0 } else { SECTIONS.1 }))
            .h_full()
            .px(u(if wide { 12.0 } else { 9.0 }))
            .py(u(16.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(10.0))
                    .when(wide, |row| {
                        row.pl(u(12.0))
                            .text_color(colors.muted)
                            .child(icon(Icon::Settings).size(u(15.0)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(texts.settings),
                            )
                    })
                    .child(close),
            )
            .child(
                // The only section for now.
                div()
                    .id("section-appearance")
                    .role(Role::Tab)
                    .aria_label(texts.appearance)
                    .aria_selected(true)
                    .flex()
                    .items_center()
                    .gap(u(10.0))
                    .min_h(u(30.0))
                    .px(u(if wide { 12.0 } else { 7.0 }))
                    .rounded(u(6.0))
                    .bg(colors.hover)
                    .font_weight(FontWeight::MEDIUM)
                    .child(icon(Icon::Appearance).size(u(15.0)))
                    .when(wide, |row| {
                        row.child(div().min_w_0().truncate().child(texts.appearance))
                    }),
            )
    }

    /// What scrolls with the keys.
    pub fn areas(&self) -> Vec<Area> {
        vec![Area::Handle(self.content.clone())]
    }

    fn content(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (colors, texts) = (theme(cx), texts(cx));
        let mut parts = Vec::new();
        for (index, field) in FIELDS.into_iter().enumerate() {
            let name = match field {
                Field::Theme => Some(texts.theme),
                Field::Zoom => Some(texts.zoom),
                Field::Font => Some(texts.text),
                Field::TextSize => None,
                Field::Language => Some(texts.language),
            };
            parts.push(
                div()
                    .track_focus(&self.rows[index])
                    .flex()
                    .flex_none()
                    .flex_col()
                    .gap(u(15.0))
                    .when_some(name, |part, name| {
                        part.when(index > 0, |part| {
                            part.mt(u(11.5))
                                .pt(u(22.5))
                                .border_t_1()
                                .border_color(colors.rule.opacity(0.5))
                        })
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                    })
                    .child(self.setting(field, window, cx)),
            );
        }
        let wide = is_wide(window);
        let content = div()
            .id("appearance")
            .flex()
            .flex_col()
            .gap(u(11.0))
            .p(u(if wide { 32.0 } else { 16.0 }))
            .children(parts);
        Scroll::new("appearance-scroll", content)
            .track(&self.content)
            .inset(if wide { 24.0 } else { 16.0 })
            .flex_1()
            .h_full()
    }

    fn setting(
        &self,
        field: Field,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (colors, texts) = (theme(cx), texts(cx));
        let (name, help) = match field {
            Field::Theme => (
                texts.app_theme,
                self.shortcuts(texts.shortcut, &[&[MAIN_KEY, "Shift", "L"]], cx),
            ),
            Field::Zoom => (
                texts.app_zoom,
                self.shortcuts(
                    texts.shortcuts,
                    &[&[MAIN_KEY, "+"], &[MAIN_KEY, "-"], &[MAIN_KEY, "0"]],
                    cx,
                ),
            ),
            Field::Font => (texts.font, div().note().child(texts.font_help)),
            Field::TextSize => (texts.text_size, div().note().child(texts.text_size_help)),
            Field::Language => (texts.language, div().note().child(texts.language_help)),
        };
        let usual = self.is_usual(field, cx);
        let wide = is_wide(window);
        div()
            .flex()
            .map(|row| {
                if wide {
                    row.items_center().justify_between()
                } else {
                    row.flex_col()
                }
            })
            .gap(u(if wide { 16.0 } else { 6.0 }))
            .px(u(4.0))
            .py(u(4.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(u(2.0))
                    .child(name)
                    .child(help.text_color(colors.muted)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(u(6.0))
                    .child(self.control(field, name, window, cx))
                    .child(
                        Button::icon(("reset", field as usize), Icon::Reset, texts.reset)
                            .look(Look::Beside)
                            .disabled(usual)
                            .on_press(cx.listener(move |this, _, window, cx| {
                                this.reset(field, window, cx);
                            })),
                    ),
            )
    }

    /// The shortcuts of a setting, with the keys in boxes.
    fn shortcuts(&self, label: &'static str, shortcuts: &[&[&'static str]], cx: &App) -> gpui::Div {
        let colors = theme(cx);
        let font = Typeface::Mono.find(&self.fonts);
        let key = |name: &'static str| {
            div()
                .flex()
                .items_center()
                .justify_center()
                .min_w(u(16.0))
                .h(u(16.0))
                .px(u(4.0))
                .rounded(u(4.0))
                .border_1()
                .border_color(colors.rule)
                .bg(colors.key)
                .text_color(colors.text)
                .shadow_xs()
                .when_some(font, |key, font| key.font_family(font))
                .child(name)
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(u(15.0))
            .gap_y(u(4.0))
            .small()
            .children(shortcuts.iter().enumerate().map(|(index, shortcut)| {
                let mut keys = div().flex().items_center().gap(u(2.0));
                if index == 0 {
                    keys = keys.child(div().mr(u(4.0)).child(label));
                }
                for (index, name) in shortcut.iter().enumerate() {
                    keys = keys
                        .when(index > 0, |keys| keys.child("+"))
                        .child(key(name));
                }
                keys
            }))
    }

    fn control(
        &self,
        field: Field,
        name: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = theme(cx);
        let chosen = self.chosen(field, cx);
        let choices = self.choices(field, cx);
        let label = choices
            .get(chosen)
            .map_or_else(SharedString::default, |choice| choice.label.clone());
        let active = self
            .menu
            .as_ref()
            .filter(|menu| menu.field == field)
            .map(|menu| menu.active);
        let menu = active.map(|active| {
            let this = cx.entity();
            let (side, height) = self.menu_place(field, choices.len(), window);
            popup(
                self.lines(field, &choices, chosen, active, height, cx),
                side,
                move |window, cx| {
                    this.update(cx, |this, cx| this.close_menu(window, cx));
                },
                window,
                cx,
            )
        });
        let place = self.places[field as usize].clone();
        div()
            .relative()
            .on_children_prepainted(move |children, _, _| {
                if let Some(control) = children.first() {
                    place.set(*control);
                }
            })
            .child(
                div()
                    .id(("control", field as usize))
                    .role(Role::ComboBox)
                    .aria_label(name)
                    .aria_value(label.clone())
                    .aria_expanded(active.is_some())
                    .track_focus(&self.controls[field as usize])
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap(u(6.0))
                    .w(u(CONTROL_WIDTH))
                    .h(u(SMALL_CONTROL))
                    .px(u(10.0))
                    .rounded(u(6.0))
                    .border_1()
                    .border_color(colors.rule)
                    .note()
                    .font_weight(FontWeight::MEDIUM)
                    .hover(move |style| style.bg(colors.hover))
                    .focus_visible(move |style| style.border_color(colors.select))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_menu(field, window, cx);
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(
                        icon(Icon::Down)
                            .turned(active.is_some())
                            .size(u(13.0))
                            .text_color(colors.muted),
                    ),
            )
            .children(menu)
    }

    /// The side of a menu, and its largest height. It stays inside the settings.
    fn menu_place(&self, field: Field, lines: usize, window: &Window) -> (Side, Pixels) {
        let scale = f32::from(window.rem_size()) / ROOT;
        let (control, content) = (self.places[field as usize].get(), self.content.bounds());
        let space = POPUP_SPACE + MENU_MARGIN;
        let wanted = (lines as f32 * SMALL_CONTROL + MENU_EDGES).min(MENU_HEIGHT) * scale;
        let (side, height) = menu_side(
            wanted,
            f32::from(content.bottom() - control.bottom()) - space,
            f32::from(control.top() - content.top()) - space,
        );
        (side, px(height))
    }

    fn lines(
        &self,
        field: Field,
        choices: &[Choice],
        chosen: usize,
        active: usize,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let width = if field == Field::Language {
            LANGUAGES_WIDTH
        } else {
            CONTROL_WIDTH
        };
        div()
            .id("menu")
            .role(Role::ListBox)
            .track_focus(&self.menu_focus)
            .on_key_down(cx.listener(Self::press_key))
            .on_action(cx.listener(|this, _: &Back, window, cx| this.close_menu(window, cx)))
            .on_action(cx.listener(|this, _: &NextControl, window, cx| {
                this.close_menu(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousControl, window, cx| {
                this.close_menu(window, cx);
            }))
            .w(u(width))
            .max_h(height)
            .flex()
            .flex_col()
            .note()
            .child(
                Scroll::new(
                    "menu-scroll",
                    div()
                        .id("menu-lines")
                        .children(choices.iter().enumerate().map(|(index, choice)| {
                            line(index, choice, index == chosen, index == active, cx)
                                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                    if let Some(menu) = &mut this.menu
                                        && menu.active != index
                                    {
                                        menu.active = index;
                                        cx.notify();
                                    }
                                }))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.choose(field, index, window, cx);
                                }))
                        })),
                )
                .track(&self.lines)
                .inset(0.0)
                .outside(POPUP_EDGE)
                .floating(),
            )
    }
}

/// The side of a menu and its height: below when it fits there, or else the side with more space.
fn menu_side(wanted: f32, below: f32, above: f32) -> (Side, f32) {
    if below >= wanted || below >= above {
        (Side::Below, wanted.min(below.max(0.0)))
    } else {
        (Side::Above, wanted.min(above))
    }
}

/// The window has space for the names of the sections, and for a setting in one line.
fn is_wide(window: &Window) -> bool {
    inside(window).size.width / window.rem_size() * ROOT >= WIDE
}

fn line(
    index: usize,
    choice: &Choice,
    chosen: bool,
    active: bool,
    cx: &App,
) -> Stateful<gpui::Div> {
    let colors = theme(cx);
    div()
        .id(("line", index))
        .role(Role::ListBoxOption)
        .aria_label(choice.label.clone())
        .aria_selected(chosen)
        .flex()
        .items_center()
        .gap(u(6.0))
        .min_h(u(SMALL_CONTROL))
        .px(u(8.0))
        .rounded(u(6.0))
        .when(active, |line| line.bg(colors.hover))
        .when_some(choice.font, |line, font| line.font_family(font))
        .when_some(choice.notice, |line, notice| {
            line.aria_description(notice)
                .cursor_not_allowed()
                .text_color(colors.muted)
                .opacity(0.6)
                .tooltip(move |_, cx| tooltip(notice, cx))
                .tooltip_show_delay(TOOLTIP_DELAY)
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(choice.label.clone()),
        )
        .when(chosen, |line| line.child(icon(Icon::Check).size(u(12.0))))
        .when(!choice.own_name.is_empty(), |line| {
            line.child(
                div()
                    .flex_none()
                    .text_color(colors.muted)
                    .child(choice.own_name),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_takes_the_side_with_space() {
        assert_eq!(menu_side(100.0, 200.0, 400.0), (Side::Below, 100.0));
        assert_eq!(menu_side(300.0, 100.0, 400.0), (Side::Above, 300.0));
        assert_eq!(menu_side(300.0, 100.0, 200.0), (Side::Above, 200.0));
        assert_eq!(menu_side(300.0, 200.0, 100.0), (Side::Below, 200.0));
    }
}
