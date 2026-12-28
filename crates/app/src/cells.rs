//! How the state of a quarter looks. The map, its legend and the dashboard use the same drawing.

use gpui::{
    BorderStyle, Bounds, Canvas, PathBuilder, Pixels, Window, canvas, fill, point, prelude::*, px,
    quad, size,
};
use scriptorium_protocol::{CellState, ReportState};

use crate::theme::{Theme, u};

/// Opacity of a quarter that the filter leaves out.
const DIMMED: f32 = 0.18;

/// Size of the dot of a quarter that nobody asked for.
const DOT: f32 = 3.0;

/// How much of a quarter is full in each state.
fn level(state: ReportState) -> f32 {
    match state {
        ReportState::Available => 0.0,
        ReportState::Saved => 0.34,
        ReportState::Read => 0.67,
        ReportState::Checked | ReportState::Published => 1.0,
    }
}

/// Draws a quarter. `scale` is the text size of the person.
pub fn paint_cell(
    state: CellState,
    dimmed: bool,
    bounds: Bounds<Pixels>,
    scale: f32,
    colors: Theme,
    window: &mut Window,
) {
    let opacity = if dimmed { DIMMED } else { 1.0 };
    let radius = px(2.0 * scale);
    let ink = colors.ink.opacity(opacity);
    let caution = colors.caution.opacity(opacity);
    let dot = |diameter: f32, color, window: &mut Window| {
        let diameter = px(diameter * scale);
        let place = Bounds::new(
            bounds.center() - point(diameter / 2.0, diameter / 2.0),
            size(diameter, diameter),
        );
        window.paint_quad(fill(place, color).corner_radii(diameter / 2.0));
    };
    let (edge, style) = match state {
        CellState::Report(ReportState::Checked | ReportState::Published) => {
            (ink, BorderStyle::Solid)
        }
        CellState::Report(_) => (colors.rule_strong.opacity(opacity), BorderStyle::Solid),
        CellState::Failed => (caution, BorderStyle::Solid),
        CellState::Expected => (colors.rule_strong.opacity(opacity), BorderStyle::Dashed),
        CellState::Absent => (caution, BorderStyle::Solid),
        CellState::Unlisted => return dot(DOT, colors.rule_strong.opacity(opacity), window),
    };
    if let CellState::Report(report) = state {
        let full = bounds.size.height * level(report);
        let part = Bounds::new(
            point(bounds.left(), bounds.bottom() - full),
            size(bounds.size.width, full),
        );
        if full > px(0.0) {
            window.paint_quad(fill(part, ink).corner_radii(radius));
        }
        if report == ReportState::Published {
            dot(4.0, colors.surface, window);
        }
    }
    window.paint_quad(quad(
        bounds,
        radius,
        gpui::transparent_black(),
        px(1.0),
        edge,
        style,
    ));
    if state == CellState::Failed {
        window.paint_quad(fill(bounds, caution).corner_radii(radius));
    }
    if state == CellState::Absent {
        let mut line = PathBuilder::stroke(px(1.0));
        line.move_to(point(bounds.left() + px(1.0), bounds.bottom() - px(1.0)));
        line.line_to(point(bounds.right() - px(1.0), bounds.top() + px(1.0)));
        if let Ok(line) = line.build() {
            window.paint_path(line, edge);
        }
    }
}

/// A small sample of a state, for a legend.
pub fn sample(state: CellState, colors: Theme) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = window.rem_size() / px(16.0);
            paint_cell(state, false, bounds, scale, colors, window);
        },
    )
    .w(u(10.0))
    .h(u(16.0))
    .flex_none()
}
