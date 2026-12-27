//! Colors and sizes. Views use these names, never a color of their own.

use std::cell::Cell;

use gpui::{App, Global, Hsla, Rems, WindowAppearance, rems, rgb};
use serde::{Deserialize, Serialize};

use crate::assets::FONT;

/// Which theme the person chose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// The one of the system.
    #[default]
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
}

/// The colors of a theme.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    /// Tells whether it is the dark theme.
    pub dark: bool,
    /// Behind everything: the title bar.
    pub frame: Hsla,
    /// A control of the frame under the pointer.
    pub frame_hover: Hsla,
    /// Behind the content.
    pub surface: Hsla,
    /// A tooltip or a menu.
    pub raised: Hsla,
    /// A dialog.
    pub dialog: Hsla,
    /// Over a dialog, behind all the parts of the settings.
    pub inset: Hsla,
    /// A small button beside a control.
    pub button: Hsla,
    /// A key of a shortcut.
    pub key: Hsla,
    /// A control of the content under the pointer.
    pub hover: Hsla,
    /// Behind a dialog.
    pub scrim: Hsla,
    /// A line between parts.
    pub rule: Hsla,
    /// The edge of a control.
    pub rule_strong: Hsla,
    /// Main text.
    pub text: Hsla,
    /// Second level of text.
    pub text_2: Hsla,
    /// The part of a scrollbar that moves.
    pub thumb: Hsla,
    /// Text that explains a setting. Also a scrollbar under the pointer.
    pub muted: Hsla,
    /// Third level of text.
    pub text_3: Hsla,
    /// The main action.
    pub accent: Hsla,
    /// Text on the main action.
    pub on_accent: Hsla,
    /// The close button under the pointer.
    pub close: Hsla,
    /// Text on the close button.
    pub on_close: Hsla,
    /// Behind a mark, such as the one of the practice.
    pub marker: Hsla,
    /// Something went well.
    pub positive: Hsla,
    /// Something is wrong.
    pub negative: Hsla,
    /// Something needs attention.
    pub caution: Hsla,
    /// What the person chose, and the focus.
    pub select: Hsla,
    /// The data on the map.
    pub ink: Hsla,
}

impl Global for Theme {}

/// Opacity of what is behind a dialog, on both themes.
const SCRIM: f32 = 0.45;
/// Opacity of the line between parts, on both themes.
const RULE: f32 = 0.1;

impl Theme {
    pub fn light() -> Self {
        Self {
            dark: false,
            frame: color(0xEE_EE_F1),
            frame_hover: color(0xE0_E0_E5),
            surface: color(0xFF_FF_FF),
            raised: color(0xFF_FF_FF),
            dialog: color(0xFF_FF_FF),
            inset: color(0xF4_F4_F7).opacity(0.4),
            button: color(0xE2_E2_E7),
            key: color(0xF4_F4_F7),
            hover: color(0xE8_E8_ED),
            scrim: color(0x00_00_00).opacity(SCRIM),
            rule: color(0x00_00_14).opacity(RULE),
            rule_strong: color(0x82_82_8E),
            text: color(0x17_17_1F),
            text_2: color(0x52_52_5C),
            thumb: color(0xE2_E2_E7),
            muted: color(0x6F_6F_7A),
            text_3: color(0x67_67_72),
            accent: color(0x40_40_48),
            on_accent: color(0xF4_F4_F7),
            close: color(0xD9_3B_3B),
            on_close: color(0xFF_FF_FF),
            marker: color(0xFF_E1_73),
            positive: color(0x1C_6B_3C),
            negative: color(0xA8_32_22),
            caution: color(0x7A_52_00),
            select: color(0x00_80_9A),
            ink: color(0x4B_4B_57),
        }
    }

    fn dark() -> Self {
        Self {
            dark: true,
            frame: color(0x15_15_18),
            frame_hover: color(0x2A_2B_2F),
            surface: color(0x1F_20_23),
            raised: color(0x35_36_38),
            dialog: color(0x2E_2F_31),
            inset: color(0x00_00_00).opacity(0.2),
            button: color(0x33_34_36),
            key: color(0x27_28_2A),
            hover: color(0x3B_3B_3F),
            scrim: color(0x00_00_00).opacity(SCRIM),
            rule: color(0xFF_FF_FF).opacity(RULE),
            rule_strong: color(0x86_86_92),
            text: color(0xEC_EC_F2),
            text_2: color(0xC2_C2_CC),
            thumb: color(0x33_34_36),
            muted: color(0x9C_9C_A8),
            text_3: color(0xA8_A8_B4),
            accent: color(0xEC_EC_F2),
            on_accent: color(0x27_28_2A),
            close: color(0xE5_45_45),
            on_close: color(0xFF_FF_FF),
            marker: color(0x5E_4B_0E),
            positive: color(0x74_C2_91),
            negative: color(0xEE_8F_7F),
            caution: color(0xDD_B1_58),
            select: color(0x0F_A3_BE),
            ink: color(0xB4_B4_C0),
        }
    }
}

fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Sets the theme that the person chose, or the one of the system.
pub fn apply(choice: Appearance, system: WindowAppearance, cx: &mut App) {
    let dark = match choice {
        Appearance::Light => false,
        Appearance::Dark => true,
        Appearance::System => matches!(
            system,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    };
    cx.set_global(if dark { Theme::dark() } else { Theme::light() });
    cx.refresh_windows();
}

/// The colors now.
pub fn theme(cx: &App) -> Theme {
    *cx.global::<Theme>()
}

/// Pixels at the usual zoom. The real size follows the zoom of the person.
pub const ROOT: f32 = 16.0;

/// A length that follows the zoom of the person.
pub fn u(pixels: f32) -> Rems {
    rems(pixels / ROOT)
}

/// Levels of the zoom, in percent.
pub const ZOOMS: &[u16] = &[
    25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300,
];
/// Sizes of the text, in percent.
pub const TEXT_SIZES: &[u16] = &[85, 90, 95, 100, 105, 110, 115, 120, 125, 130];

/// A size that the person can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Percent(pub u16);

impl Default for Percent {
    fn default() -> Self {
        Self(100)
    }
}

impl Percent {
    /// What multiplies a length.
    pub fn factor(self) -> f32 {
        f32::from(self.0) / 100.0
    }

    /// The nearest of some levels. A file can have any number.
    pub fn nearest(self, levels: &[u16]) -> Self {
        levels
            .iter()
            .min_by_key(|level| level.abs_diff(self.0))
            .map_or(self, |level| Self(*level))
    }

    /// The next level, or the same one at the end.
    pub fn larger(self, levels: &[u16]) -> Self {
        let next = levels.iter().find(|level| **level > self.0);
        next.map_or(self, |level| Self(*level))
    }

    /// The level before, or the same one at the start.
    pub fn smaller(self, levels: &[u16]) -> Self {
        let before = levels.iter().rev().find(|level| **level < self.0);
        before.map_or(self, |level| Self(*level))
    }
}

thread_local! {
    /// The styles of text have no context, and only one thread draws.
    static TEXT_SIZE: Cell<f32> = const { Cell::new(1.0) };
}

/// Sets the size of the text for the next frame.
pub fn set_text_size(size: Percent) {
    TEXT_SIZE.set(size.factor());
}

/// A length of text, which follows its size and the zoom.
pub fn t(pixels: f32) -> Rems {
    u(pixels * TEXT_SIZE.get())
}

/// Which font the person chose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum Typeface {
    /// The one that comes with the app.
    #[default]
    Own,
    /// The one of the system.
    System,
    /// One with serifs.
    Serif,
    /// One where all the letters have the same width.
    Mono,
}

/// All the fonts to choose from.
pub const TYPEFACES: [Typeface; 4] = [
    Typeface::Own,
    Typeface::System,
    Typeface::Serif,
    Typeface::Mono,
];

impl From<String> for Typeface {
    /// A name of another version must not make the settings useless.
    fn from(name: String) -> Self {
        match name.as_str() {
            "system" => Self::System,
            "serif" => Self::Serif,
            "mono" => Self::Mono,
            _ => Self::Own,
        }
    }
}

impl Typeface {
    /// Names of fonts, the best one first. GPUI finds a font only by its name.
    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Own => &[FONT],
            Self::System => &[
                "Segoe UI Variable Text",
                "Segoe UI",
                "Adwaita Sans",
                "Cantarell",
                "Ubuntu Sans",
                "Ubuntu",
                "Noto Sans",
                "DejaVu Sans",
                "Liberation Sans",
            ],
            Self::Serif => &[
                "Georgia",
                "Times New Roman",
                "Noto Serif",
                "Liberation Serif",
                "DejaVu Serif",
            ],
            Self::Mono => &[
                "Consolas",
                "Adwaita Mono",
                "Ubuntu Sans Mono",
                "Ubuntu Mono",
                "Noto Sans Mono",
                "DejaVu Sans Mono",
                "Liberation Mono",
            ],
        }
    }

    /// The first of its fonts that this computer has.
    pub fn find(self, installed: &[String]) -> Option<&'static str> {
        self.names()
            .iter()
            .copied()
            .find(|name| installed.iter().any(|font| font == name))
    }
}

/// The font now.
struct Font(&'static str);

impl Global for Font {}

/// Sets the font that the person chose, or the one of the app if this computer has none like it.
pub fn apply_font(choice: Typeface, cx: &mut App) {
    let name = choice
        .find(&cx.text_system().all_font_names())
        .unwrap_or(FONT);
    cx.set_global(Font(name));
    cx.refresh_windows();
}

/// The name of the font now.
pub fn font(cx: &App) -> &'static str {
    cx.try_global::<Font>().map_or(FONT, |font| font.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zoom_goes_through_its_levels() {
        let usual = Percent::default();
        assert_eq!(usual.larger(ZOOMS), Percent(110));
        assert_eq!(usual.smaller(ZOOMS), Percent(90));
        assert_eq!(Percent(300).larger(ZOOMS), Percent(300));
        assert_eq!(Percent(25).smaller(ZOOMS), Percent(25));
        assert_eq!(Percent(0).nearest(ZOOMS), Percent(25));
        assert_eq!(Percent(102).nearest(TEXT_SIZES), Percent(100));
    }

    #[test]
    fn a_font_is_one_that_the_computer_has() {
        let installed = ["DejaVu Serif".to_owned(), "Noto Serif".to_owned()];
        assert_eq!(Typeface::Serif.find(&installed), Some("Noto Serif"));
        assert_eq!(Typeface::Mono.find(&installed), None);
    }
}
