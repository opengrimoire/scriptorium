//! Shows the data of Scriptorium and controls its scripts.

// On Windows, no console opens next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod cells;
mod choice;
mod client;
mod copy;
mod dashboard;
mod figures;
mod frame;
mod grid;
mod language;
mod live;
mod map;
mod notices;
mod pipelines;
mod plan;
mod planned;
mod preferences;
mod report;
mod runs;
#[cfg(test)]
mod samples;
mod scenes;
mod scroll;
mod settings;
mod shell;
mod steps;
mod store;
mod text;
mod theme;
mod ui;

use std::process::ExitCode;

use gpui::{
    App, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions,
    prelude::*, px, size,
};

use crate::assets::{Assets, load_fonts};
use crate::settings::{Place, Settings, SettingsFile};
use crate::shell::{
    Back, CloseApp, GoToView, LAST_VIEW, NextControl, NextView, OpenSettings, PreviousControl,
    PreviousView, Quit, Shell, ToggleTheme, ZoomIn, ZoomOut, ZoomReset, apply_language, run_of_tag,
};
use crate::store::Store;

/// Identifier of the app for the system.
const APP_ID: &str = "org.opengrimoire.scriptorium";
/// Name of the app for the system.
const APP_NAME: &str = "Scriptorium";
/// Size of the window when it is not maximized, and its smallest size. It opens maximized.
const WINDOW: ((f32, f32), (f32, f32)) = ((1280.0, 800.0), (960.0, 600.0));

/// A key together with the main key of the system.
macro_rules! main_key {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

/// The keys of the views, by position.
const VIEW_KEYS: [&str; LAST_VIEW] = [
    "alt-1", "alt-2", "alt-3", "alt-4", "alt-5", "alt-6", "alt-7", "alt-8", "alt-9",
];

/// The keys of the app.
fn keys() -> Vec<KeyBinding> {
    let mut keys = vec![
        KeyBinding::new("escape", Back, None),
        KeyBinding::new("tab", NextControl, None),
        KeyBinding::new("shift-tab", PreviousControl, None),
        KeyBinding::new(main_key!(","), OpenSettings, None),
        KeyBinding::new(main_key!("shift-l"), ToggleTheme, None),
        KeyBinding::new(main_key!("="), ZoomIn, None),
        KeyBinding::new(main_key!("+"), ZoomIn, None),
        KeyBinding::new(main_key!("shift-="), ZoomIn, None),
        KeyBinding::new(main_key!("-"), ZoomOut, None),
        KeyBinding::new(main_key!("0"), ZoomReset, None),
        KeyBinding::new(main_key!("shift-w"), CloseApp, None),
        KeyBinding::new(main_key!("w"), CloseApp, None),
        KeyBinding::new(main_key!("q"), Quit, None),
        KeyBinding::new("ctrl-tab", NextView, None),
        KeyBinding::new("ctrl-shift-tab", PreviousView, None),
        KeyBinding::new("ctrl-pagedown", NextView, None),
        KeyBinding::new("ctrl-pageup", PreviousView, None),
    ];
    keys.extend(
        (1..)
            .zip(VIEW_KEYS)
            .map(|(position, key)| KeyBinding::new(key, GoToView(position), None)),
    );
    keys
}

const USAGE: &str = "Usage: scriptorium [--host <name>] [--here] [--practice]

  --host <name>  Shows the data of another computer over SSH, and remembers it
  --here         Shows the data of this computer
  --practice     Shows invented data";

/// What the command line asks for.
#[derive(Debug, Default, PartialEq)]
struct Arguments {
    host: Option<String>,
    here: bool,
    practice: bool,
}

impl Arguments {
    fn read(mut arguments: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut read = Self::default();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--host" => {
                    read.host = Some(arguments.next().ok_or("--host needs a name")?);
                }
                "--here" => read.here = true,
                "--practice" => read.practice = true,
                other => return Err(format!("{other} is not known")),
            }
        }
        if read.here && read.host.is_some() {
            return Err("--here and --host exclude each other".to_owned());
        }
        Ok(read)
    }

    /// Changes the place where the app starts. Without arguments, it is the last one.
    fn apply(self, settings: &mut Settings) {
        if self == Self::default() {
            return;
        }
        if let Some(host) = &self.host {
            settings.add_host(host);
        }
        let host = if self.here {
            None
        } else {
            self.host.or_else(|| settings.place.host.take())
        };
        settings.place = Place {
            host,
            practice: self.practice,
        };
    }
}

fn main() -> ExitCode {
    let arguments = match Arguments::read(std::env::args().skip(1)) {
        Ok(arguments) => arguments,
        Err(problem) => {
            eprintln!("{problem}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let file = SettingsFile::of_person();
    let mut settings = file.as_ref().map(SettingsFile::load).unwrap_or_default();
    arguments.apply(&mut settings);
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx| start(settings, file, cx));
    ExitCode::SUCCESS
}

fn start(settings: Settings, file: Option<SettingsFile>, cx: &mut App) {
    cx.set_app_identity(APP_ID, APP_NAME);
    if let Err(error) = load_fonts(cx) {
        eprintln!("The font was not loaded: {error}");
    }
    apply_language(settings.language, cx);
    theme::apply(settings.appearance, cx.window_appearance(), cx);
    theme::apply_font(settings.font, cx);
    cx.bind_keys(keys());
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_text_scale_factor_change(App::refresh_windows)
        .detach();
    let store = cx.new(|cx| Store::new(settings, file, cx));
    let ((width, height), smallest) = WINDOW;
    let scale = cx.text_scale_factor();
    let bounds = Bounds::centered(None, size(px(width * scale), px(height * scale)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Maximized(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        app_id: Some(APP_ID.to_owned()),
        window_min_size: Some(size(px(smallest.0), px(smallest.1))),
        window_decorations: Some(WindowDecorations::Client),
        ..WindowOptions::default()
    };
    let window = cx.open_window(options, |window, cx| {
        cx.new(|cx| Shell::new(store, window, cx))
    });
    cx.spawn(async move |cx| {
        let window = match window.await {
            Ok(window) => window,
            Err(error) => {
                eprintln!("The window did not open: {error}");
                cx.update(|cx| cx.quit());
                return;
            }
        };
        cx.update(|cx| {
            cx.on_system_notification_response(move |response, cx| {
                let Some(run) = run_of_tag(&response.tag) else {
                    return;
                };
                let shown = window.update(cx, |shell, window, cx| {
                    window.activate_window();
                    shell.show_run(run, cx);
                });
                if let Err(error) = shown {
                    eprintln!("The run of a notification was not shown: {error}");
                }
            });
            cx.activate(true);
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(arguments: &[&str]) -> Result<Arguments, String> {
        Arguments::read(arguments.iter().map(|&argument| argument.to_owned()))
    }

    #[test]
    fn the_app_remembers_its_place() -> Result<(), String> {
        let mut settings = Settings::default();
        read(&["--host", "mini"])?.apply(&mut settings);
        let place = settings.place.clone();
        assert_eq!(place.host.as_deref(), Some("mini"));
        assert!(settings.hosts.contains_key("mini"));
        read(&[])?.apply(&mut settings);
        assert_eq!(settings.place, place);
        read(&["--practice"])?.apply(&mut settings);
        assert_eq!(settings.place.host.as_deref(), Some("mini"));
        assert!(settings.place.practice);
        read(&["--here"])?.apply(&mut settings);
        assert_eq!(settings.place, Place::default());
        Ok(())
    }

    #[test]
    fn gpui_understands_the_keys() {
        // A key that it does not understand stops the app at its start.
        assert!(!keys().is_empty());
    }

    #[test]
    fn a_wrong_command_line_is_a_problem() {
        assert!(read(&["--host"]).is_err());
        assert!(read(&["--here", "--host", "a"]).is_err());
        assert!(read(&["--other"]).is_err());
    }
}
