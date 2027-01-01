//! The fonts and the icons, inside the program.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

/// Name of the font.
pub const FONT: &str = "Source Sans 3";

macro_rules! icons {
    ($($name:ident = $file:literal),* $(,)?) => {
        /// An icon of the interface.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon { $($name),* }

        impl Icon {
            /// Where [`Assets`] has it.
            pub const fn path(self) -> &'static str {
                match self { $(Self::$name => $file),* }
            }
        }

        fn find(path: &str) -> Option<&'static [u8]> {
            match path {
                $($file => Some(include_bytes!(concat!("../../../assets/icons/", $file)).as_slice()),)*
                _ => None,
            }
        }

        const PATHS: &[&str] = &[$($file),*];
    };
}

icons! {
    Appearance = "palette.svg",
    ArrowLeft = "arrow-left.svg",
    ArrowRight = "arrow-right.svg",
    Calendar = "calendar-clock.svg",
    Check = "check.svg",
    Checked = "shield-check.svg",
    Clock = "clock.svg",
    Close = "x.svg",
    Computer = "monitor.svg",
    CursorArrow = "cursor-arrow.svg",
    CursorArrowEdge = "cursor-arrow-edge.svg",
    CursorHand = "cursor-hand.svg",
    CursorHandEdge = "cursor-hand-edge.svg",
    Connected = "refresh-cw.svg",
    Dashboard = "layout-dashboard.svg",
    Disconnected = "refresh-cw-off.svg",
    Down = "chevron-down.svg",
    Equal = "equal.svg",
    File = "file-down.svg",
    Folder = "folder.svg",
    Help = "circle-question-mark.svg",
    Link = "link.svg",
    Map = "map.svg",
    Maximize = "square.svg",
    Menu = "menu.svg",
    Minimize = "minus.svg",
    Moon = "moon.svg",
    Next = "chevron-right.svg",
    Open = "external-link.svg",
    Page = "file-text.svg",
    Pipelines = "workflow.svg",
    Plus = "plus.svg",
    Practice = "flask-conical.svg",
    Previous = "chevron-left.svg",
    Read = "scan-text.svg",
    Reload = "rotate-cw.svg",
    Reset = "rotate-ccw.svg",
    Restore = "minimize-2.svg",
    Runs = "scroll-text.svg",
    Save = "save.svg",
    Search = "search.svg",
    Server = "server.svg",
    Settings = "settings.svg",
    SortDown = "sort-down.svg",
    SortUp = "sort-up.svg",
    Start = "play.svg",
    Stop = "octagon-x.svg",
    Sun = "sun.svg",
    Up = "chevron-up.svg",
    Warning = "triangle-alert.svg",
}

/// Gives the icons to GPUI.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(find(path).map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(PATHS
            .iter()
            .filter(|name| name.starts_with(path))
            .map(|name| SharedString::from(*name))
            .collect())
    }
}

/// Loads the fonts.
///
/// # Errors
///
/// Fails if the system cannot use them.
pub fn load_fonts(cx: &App) -> Result<()> {
    cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../../../assets/fonts/SourceSans3-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/SourceSans3-Semibold.ttf").as_slice()),
        Cow::Borrowed(
            include_bytes!("../../../assets/fonts/LiberationSerif-Regular.ttf").as_slice(),
        ),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/LiberationSerif-Bold.ttf").as_slice()),
        Cow::Borrowed(
            include_bytes!("../../../assets/fonts/LiberationSans-Regular.ttf").as_slice(),
        ),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/LiberationSans-Bold.ttf").as_slice()),
    ])
}
