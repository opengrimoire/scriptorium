//! Colors and sizes. Views use these names, never a color of their own.

use gpui::{App, Global, Hsla, Rems, WindowAppearance, rems, rgb};
use serde::{Deserialize, Serialize};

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
    /// Behind everything: title bar and navigation.
    pub frame: Hsla,
    /// A control of the frame under the pointer.
    pub frame_hover: Hsla,
    /// Behind the content.
    pub surface: Hsla,
    /// A tooltip, a menu or a dialog.
    pub raised: Hsla,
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

/// Opacity of the line between parts, on both themes.
const RULE: f32 = 0.1;

impl Theme {
    fn light() -> Self {
        Self {
            dark: false,
            frame: color(0xEE_EE_F1),
            frame_hover: color(0xE0_E0_E5),
            surface: color(0xFF_FF_FF),
            raised: color(0xFF_FF_FF),
            hover: color(0xE8_E8_ED),
            scrim: color(0x17_17_1F).opacity(0.35),
            rule: color(0x00_00_14).opacity(RULE),
            rule_strong: color(0x82_82_8E),
            text: color(0x17_17_1F),
            text_2: color(0x52_52_5C),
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
            hover: color(0x3B_3B_3F),
            scrim: color(0x00_00_00).opacity(0.55),
            rule: color(0xFF_FF_FF).opacity(RULE),
            rule_strong: color(0x86_86_92),
            text: color(0xEC_EC_F2),
            text_2: color(0xC2_C2_CC),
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

/// Pixels at the usual text size. The real size follows the text size of the person.
pub const ROOT: f32 = 16.0;

/// A length that follows the text size of the person.
pub fn u(pixels: f32) -> Rems {
    rems(pixels / ROOT)
}
