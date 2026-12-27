//! Areas that scroll, and their scrollbar.
//!
//! A scrollbar is over the margin of its area and takes no space, so nothing moves when it appears.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    Along, App, Axis, Bounds, DispatchPhase, Div, ElementId, Entity, EntityId, Hitbox,
    HitboxBehavior, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, ScrollHandle, Stateful,
    StyleRefinement, UniformListScrollHandle, Window, canvas, div, fill, point, prelude::*, px,
};

use crate::grid::Direction;
use crate::theme::{ROOT, theme, u};

/// Width of the place where the thumb moves.
const TRACK: f32 = 8.0;
/// Space at each side of a vertical thumb.
const SIDE: f32 = 2.0;
/// Space at each side of a horizontal thumb.
const HORIZONTAL_SIDE: f32 = 1.0;
/// Shortest thumb, so that it is easy to hold.
const SHORTEST: f32 = 24.0;
/// A smaller distance than this comes from rounding, and needs no scrollbar.
const LEAST: f32 = 2.0;
/// How far a key scrolls.
const KEY_STEP: f32 = 48.0;
/// How fast a movement slows down: in this time, in seconds, it does about two thirds of what is left.
const EASE: f32 = 0.05;
/// A movement ends when less than this is left.
const REST: f32 = 0.5;
/// How much of the text color a floating thumb has.
const FLOATING: f32 = 0.22;
/// The same, under the pointer.
const FLOATING_HOVER: f32 = 0.55;

/// The part of a scrollbar that moves, from the start of its track.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Thumb {
    start: f32,
    length: f32,
}

impl Thumb {
    /// The thumb of an area that shows `visible` and can scroll `range` more. There is none if
    /// everything is visible.
    fn new(track: f32, visible: f32, range: f32, scrolled: f32, shortest: f32) -> Option<Self> {
        if range <= LEAST || track <= 0.0 {
            return None;
        }
        let length = (visible / (visible + range) * track)
            .max(shortest)
            .min(track);
        let progress = (scrolled / range).clamp(0.0, 1.0);
        Some(Self {
            start: progress * (track - length),
            length,
        })
    }

    fn has(self, place: f32) -> bool {
        (self.start..=self.start + self.length).contains(&place)
    }

    /// How much is scrolled when the middle of the thumb is at a place of the track.
    fn scrolled_at(self, place: f32, track: f32, range: f32) -> f32 {
        self.scrolled_by(place - self.length / 2.0, track, range)
            .clamp(0.0, range)
    }

    /// How much more is scrolled when the thumb moves a distance.
    fn scrolled_by(self, distance: f32, track: f32, range: f32) -> f32 {
        let free = track - self.length;
        if free > 0.0 {
            distance / free * range
        } else {
            0.0
        }
    }
}

/// Where the pointer took the thumb.
#[derive(Clone, Copy)]
struct Grab {
    pointer: f32,
    scrolled: f32,
}

/// How far an area scrolled, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    /// Length of the visible part.
    pub visible: f32,
    /// How much more there is.
    pub range: f32,
    /// How much of it is before the visible part.
    pub scrolled: f32,
}

/// Says how far a view scrolled, or none before it was drawn.
type Measure = Rc<dyn Fn() -> Option<Extent>>;
/// Scrolls a view to a place, in pixels.
type ScrollTo = Rc<dyn Fn(f32, &mut App)>;

/// Something that scrolls, with its scrollbar or with the keys.
#[derive(Clone)]
pub enum Area {
    /// An area that the interface library scrolls.
    Handle(ScrollHandle),
    /// A view that scrolls its content in steps. The scrollbar is as long as its own place.
    Steps {
        /// The only direction that it has.
        axis: Axis,
        /// How far it scrolled.
        measure: Measure,
        /// Scrolls it.
        scroll_to: ScrollTo,
    },
}

impl Area {
    /// A list of rows with the same height.
    pub fn of_list(handle: &UniformListScrollHandle) -> Self {
        Self::Handle(handle.0.borrow().base_handle.clone())
    }

    fn has(&self, place: Point<Pixels>) -> bool {
        match self {
            Self::Handle(handle) => handle.bounds().contains(&place),
            Self::Steps { .. } => false,
        }
    }

    /// How far it scrolled, if it has more than what is visible.
    fn extent_with_more(&self, axis: Axis) -> Option<Extent> {
        self.extent(axis).filter(|extent| extent.range > LEAST)
    }

    fn extent(&self, axis: Axis) -> Option<Extent> {
        match self {
            Self::Handle(handle) => Some(Extent {
                visible: f32::from(handle.bounds().size.along(axis)),
                range: f32::from(handle.max_offset().along(axis)),
                scrolled: -f32::from(handle.offset().along(axis)),
            }),
            Self::Steps {
                axis: only,
                measure,
                ..
            } => (*only == axis).then(|| measure())?,
        }
    }

    fn scroll_to(&self, axis: Axis, scrolled: f32, cx: &mut App) {
        match self {
            Self::Handle(handle) => {
                handle.set_offset(handle.offset().apply_along(axis, |_| px(-scrolled)));
            }
            Self::Steps { scroll_to, .. } => scroll_to(scrolled, cx),
        }
    }
}

/// What a movement scrolls.
#[derive(Clone)]
enum Moved {
    /// What is under the pointer, as the wheel does.
    UnderPointer,
    /// An area, from a place. An area with steps does not say the exact place.
    Area {
        area: Area,
        axis: Axis,
        place: f32,
        view: EntityId,
    },
}

/// A movement that did not end yet.
struct Motion {
    moved: Moved,
    left: Point<f32>,
    last: Instant,
}

/// What is left after another step. A step to the other side does not wait for the one before.
fn joined(left: f32, more: f32) -> f32 {
    if left * more < 0.0 { more } else { left + more }
}

/// The part of a movement for a time in seconds.
fn part(left: f32, seconds: f32) -> f32 {
    if left.abs() < REST {
        left
    } else {
        left * (1.0 - (-seconds / EASE).exp())
    }
}

/// Makes the steps of the wheel and of the keys smooth. A touchpad is smooth already.
#[derive(Clone, Default)]
pub struct Glide(Rc<RefCell<Option<Motion>>>);

impl Glide {
    /// Forgets what is left.
    pub fn stop(&self) {
        self.0.take();
    }

    /// Takes the steps of the wheel before anything else. It has to come before everything that scrolls.
    pub fn wheel(&self) -> impl IntoElement + use<> {
        let glide = self.clone();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let line = window.line_height();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && !event.delta.precise() {
                        cx.stop_propagation();
                        let more = event.delta.pixel_delta(line).map(f32::from);
                        glide.push(Moved::UnderPointer, more, window);
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Adds a step to the movement.
    fn push(&self, moved: Moved, more: Point<f32>, window: &Window) {
        let mut motion = self.0.borrow_mut();
        if let Some(motion) = motion.as_mut() {
            // It waits for a frame already.
            let goes_on = matches!(
                (&motion.moved, &moved),
                (Moved::UnderPointer, Moved::UnderPointer)
            );
            motion.left = if goes_on {
                point(joined(motion.left.x, more.x), joined(motion.left.y, more.y))
            } else {
                more
            };
            motion.moved = moved;
            return;
        }
        *motion = Some(Motion {
            moved,
            left: more,
            last: Instant::now(),
        });
        drop(motion);
        self.wait(window);
    }

    /// How much is left in an axis of a movement that a key started.
    fn left_of_key(&self, axis: Axis) -> f32 {
        match self.0.borrow().as_ref() {
            Some(Motion {
                moved: Moved::Area { axis: same, .. },
                left,
                ..
            }) if *same == axis => left.along(axis),
            _ => 0.0,
        }
    }

    fn wait(&self, window: &Window) {
        let glide = self.clone();
        window.on_next_frame(move |window, cx| glide.advance(window, cx));
    }

    /// Does the part of this frame.
    fn advance(&self, window: &mut Window, cx: &mut App) {
        // Nothing can hold the movement while the views scroll.
        let Some(mut motion) = self.0.take() else {
            return;
        };
        let now = Instant::now();
        let seconds = now.duration_since(motion.last).as_secs_f32();
        let step = if cx.reduce_motion() {
            motion.left
        } else {
            motion.left.map(|left| part(left, seconds))
        };
        motion.last = now;
        motion.left -= step;
        match &mut motion.moved {
            Moved::UnderPointer => {
                let event = ScrollEvent {
                    position: window.mouse_position(),
                    delta: ScrollDelta::Pixels(step.map(px)),
                    modifiers: window.modifiers(),
                    ..ScrollEvent::default()
                };
                window.dispatch_event(PlatformInput::Scroll(event), cx);
            }
            Moved::Area {
                area,
                axis,
                place,
                view,
            } => {
                *place += step.along(*axis);
                area.scroll_to(*axis, *place, cx);
                cx.notify(*view);
            }
        }
        if motion.left != Point::default() {
            self.0.replace(Some(motion));
            self.wait(window);
        }
    }
}

/// Scrolls with a key: the area under the pointer, or else the first one that has more to show in that direction.
pub fn scroll_with_key(
    glide: &Glide,
    areas: &[Area],
    direction: Direction,
    view: EntityId,
    window: &Window,
) {
    let (axis, sign) = match direction {
        Direction::Up => (Axis::Vertical, -1.0),
        Direction::Down => (Axis::Vertical, 1.0),
        Direction::Left => (Axis::Horizontal, -1.0),
        Direction::Right => (Axis::Horizontal, 1.0),
    };
    let pointer = window.mouse_position();
    let mut found = None;
    for area in areas {
        let Some(extent) = area.extent_with_more(axis) else {
            continue;
        };
        if area.has(pointer) {
            found = Some((area, extent));
            break;
        }
        found = found.or(Some((area, extent)));
    }
    if let Some((area, extent)) = found {
        let step = KEY_STEP * (window.rem_size() / px(ROOT));
        let place = extent.scrolled;
        let more = joined(glide.left_of_key(axis), sign * step);
        let more = (place + more).clamp(0.0, extent.range) - place;
        let moved = Moved::Area {
            area: area.clone(),
            axis,
            place,
            view,
        };
        glide.push(moved, Point::default().apply_along(axis, |_| more), window);
    }
}

/// What the pointer does with a scrollbar.
#[derive(Default)]
struct Pointer {
    over: bool,
    grab: Option<Grab>,
}

/// A scrollbar over the edge of its parent, which needs a relative position. It has to come after
/// the area that scrolls.
#[derive(IntoElement)]
pub struct Scrollbar {
    id: ElementId,
    area: Area,
    axis: Axis,
    inset: f32,
    outside: f32,
    floating: bool,
}

impl Scrollbar {
    /// The scrollbar at the right of an area.
    pub fn new(id: impl Into<ElementId>, handle: &ScrollHandle) -> Self {
        Self::of(id, Area::Handle(handle.clone()))
    }

    /// The scrollbar of something that scrolls. A view that scrolls in steps uses the wheel itself.
    pub fn of(id: impl Into<ElementId>, area: Area) -> Self {
        let axis = match &area {
            Area::Handle(_) => Axis::Vertical,
            Area::Steps { axis, .. } => *axis,
        };
        Self {
            id: id.into(),
            area,
            axis,
            inset: SIDE,
            outside: 0.0,
            floating: false,
        }
    }

    /// The scrollbar at the right of a list.
    pub fn of_list(id: impl Into<ElementId>, handle: &UniformListScrollHandle) -> Self {
        Self::of(id, Area::of_list(handle))
    }

    /// Puts it at the bottom, to scroll to the sides.
    pub fn horizontal(mut self) -> Self {
        self.axis = Axis::Horizontal;
        self
    }
}

/// What a frame needs to draw a scrollbar and to use it.
#[derive(Clone)]
struct Placed {
    hitbox: Hitbox,
    track: Bounds<Pixels>,
    thumb: Thumb,
    range: f32,
}

/// The controls of a scrollbar, for the events of the pointer.
#[derive(Clone)]
struct Controls {
    area: Area,
    axis: Axis,
    pointer: Entity<Pointer>,
    view: EntityId,
    placed: Placed,
}

impl Controls {
    fn track(&self) -> f32 {
        f32::from(self.placed.track.size.along(self.axis))
    }

    fn scrolled(&self) -> f32 {
        self.area
            .extent(self.axis)
            .map_or(0.0, |extent| extent.scrolled)
    }

    fn scroll_to(&self, scrolled: f32, cx: &mut App) {
        let scrolled = scrolled.clamp(0.0, self.placed.range);
        self.area.scroll_to(self.axis, scrolled, cx);
        cx.notify(self.view);
    }

    fn set_grab(&self, grab: Option<Grab>, cx: &mut App) {
        self.pointer.update(cx, |pointer, cx| {
            pointer.grab = grab;
            cx.notify();
        });
    }

    fn set_over(&self, over: bool, cx: &mut App) {
        self.pointer.update(cx, |pointer, cx| {
            if pointer.over != over {
                pointer.over = over;
                cx.notify();
            }
        });
    }

    fn press(&self, event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
        if event.button != MouseButton::Left || !self.placed.hitbox.is_hovered(window) {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
        let pointer = f32::from(event.position.along(self.axis));
        let place = pointer - f32::from(self.placed.track.origin.along(self.axis));
        let scrolled = if self.placed.thumb.has(place) {
            self.scrolled()
        } else {
            let there = self
                .placed
                .thumb
                .scrolled_at(place, self.track(), self.placed.range);
            self.scroll_to(there, cx);
            there
        };
        self.set_grab(Some(Grab { pointer, scrolled }), cx);
    }

    fn drag(&self, event: &MouseMoveEvent, window: &Window, cx: &mut App) {
        let Some(grab) = self.pointer.read(cx).grab else {
            return self.set_over(self.placed.hitbox.is_hovered(window), cx);
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // The button went up where the window does not see it.
            return self.set_grab(None, cx);
        }
        cx.stop_propagation();
        let distance = f32::from(event.position.along(self.axis)) - grab.pointer;
        let more = self
            .placed
            .thumb
            .scrolled_by(distance, self.track(), self.placed.range);
        self.scroll_to(grab.scrolled + more, cx);
    }

    fn release(&self, event: &MouseUpEvent, cx: &mut App) {
        if event.button == MouseButton::Left && self.pointer.read(cx).grab.is_some() {
            cx.stop_propagation();
            self.set_grab(None, cx);
        }
    }

    /// Scrolls with the wheel over the scrollbar, which can be outside its area.
    fn wheel(&self, event: &ScrollEvent, window: &Window, cx: &mut App) {
        if matches!(self.area, Area::Steps { .. })
            || !self.placed.hitbox.should_handle_scroll(window)
        {
            return;
        }
        let distance = f32::from(
            event
                .delta
                .pixel_delta(window.line_height())
                .along(self.axis),
        );
        if distance != 0.0 {
            // The area can be below the pointer too, and would scroll a second time.
            cx.stop_propagation();
            self.scroll_to(self.scrolled() - distance, cx);
        }
    }

    fn listen(self, window: &mut Window) {
        let (press, drag, release, leave) =
            (self.clone(), self.clone(), self.clone(), self.clone());
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                self.wheel(event, window, cx);
            }
        });
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                press.press(event, window, cx);
            }
        });
        // While the thumb moves, nothing else sees the pointer.
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                drag.drag(event, window, cx);
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                release.release(event, cx);
            }
        });
        window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                leave.set_over(false, cx);
            }
        });
    }
}

impl RenderOnce for Scrollbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = theme(cx);
        let pointer = window.use_keyed_state(self.id, cx, |_, _| Pointer::default());
        let view = window.current_view();
        let (usual, active) = if self.floating {
            (
                colors.text.opacity(FLOATING),
                colors.text.opacity(FLOATING_HOVER),
            )
        } else {
            (colors.thumb, colors.muted)
        };
        let (axis, area, inset) = (self.axis, self.area, self.inset);
        let measured = area.clone();
        let bar = canvas(
            move |place: Bounds<Pixels>, window: &mut Window, _: &mut App| {
                let scale = window.rem_size() / px(ROOT);
                // It starts and ends with the area, which can be smaller than the parent.
                let area = match &measured {
                    Area::Handle(handle) => handle.bounds(),
                    Area::Steps { .. } => place,
                };
                let extent = measured.extent(axis)?;
                let track = match axis {
                    Axis::Vertical => Bounds::from_corners(
                        gpui::point(place.left(), area.top() + px(inset * scale)),
                        gpui::point(place.right(), area.bottom() - px(inset * scale)),
                    ),
                    Axis::Horizontal => Bounds::from_corners(
                        gpui::point(area.left() + px(inset * scale), place.top()),
                        gpui::point(area.right() - px(inset * scale), place.bottom()),
                    ),
                };
                let thumb = Thumb::new(
                    f32::from(track.size.along(axis)),
                    extent.visible,
                    extent.range,
                    extent.scrolled,
                    SHORTEST * scale,
                )?;
                Some(Placed {
                    hitbox: window.insert_hitbox(track, HitboxBehavior::BlockMouseExceptScroll),
                    track,
                    thumb,
                    range: extent.range,
                })
            },
            move |_, placed: Option<Placed>, window, cx| {
                let Some(placed) = placed else {
                    return;
                };
                let scale = window.rem_size() / px(ROOT);
                let (start, length) = (px(placed.thumb.start), px(placed.thumb.length));
                let mut thumb = placed.track;
                match axis {
                    Axis::Vertical => {
                        thumb.origin.y += start;
                        thumb.size.height = length;
                        thumb.origin.x += px(SIDE * scale);
                        thumb.size.width -= px(2.0 * SIDE * scale);
                    }
                    Axis::Horizontal => {
                        thumb.origin.x += start;
                        thumb.size.width = length;
                        thumb.origin.y += px(HORIZONTAL_SIDE * scale);
                        thumb.size.height -= px(2.0 * HORIZONTAL_SIDE * scale);
                    }
                }
                let state = pointer.read(cx);
                let color = if state.over || state.grab.is_some() {
                    active
                } else {
                    usual
                };
                let radius = thumb.size.width.min(thumb.size.height) / 2.0;
                window.paint_quad(fill(thumb, color).corner_radii(radius));
                Controls {
                    area,
                    axis,
                    pointer,
                    view,
                    placed,
                }
                .listen(window);
            },
        )
        .absolute();
        match axis {
            Axis::Vertical => bar.top_0().bottom_0().right(u(-self.outside)).w(u(TRACK)),
            Axis::Horizontal => bar.left_0().right_0().bottom(u(-self.outside)).h(u(TRACK)),
        }
    }
}

/// An area that scrolls down, with its scrollbar. Its styles are those of the outer part, which does
/// not scroll.
#[derive(IntoElement)]
pub struct Scroll {
    id: ElementId,
    area: Stateful<Div>,
    handle: Option<ScrollHandle>,
    inset: f32,
    outside: f32,
    floating: bool,
    style: StyleRefinement,
}

impl Scroll {
    /// The margins belong to the area, so that the scrollbar has a place at the right.
    pub fn new(id: impl Into<ElementId>, area: Stateful<Div>) -> Self {
        Self {
            id: id.into(),
            area,
            handle: None,
            inset: SIDE,
            outside: 0.0,
            floating: false,
            style: StyleRefinement::default(),
        }
    }

    /// Uses this handle, for a view that has to know or to change the position.
    pub fn track(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    /// Space above and below the scrollbar, for an area with round corners.
    pub fn inset(mut self, inset: f32) -> Self {
        self.inset = inset;
        self
    }

    /// Puts the scrollbar out of the area, over the margin of what has it.
    pub fn outside(mut self, outside: f32) -> Self {
        self.outside = outside;
        self
    }

    /// Uses the colors for a menu or a dialog.
    pub fn floating(mut self) -> Self {
        self.floating = true;
        self
    }
}

impl Styled for Scroll {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Scroll {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = self.handle.unwrap_or_else(|| {
            window
                .use_keyed_state(self.id.clone(), cx, |_, _| ScrollHandle::new())
                .read(cx)
                .clone()
        });
        let mut bar = Scrollbar::new((self.id, "bar"), &handle);
        bar.inset = self.inset;
        bar.outside = self.outside;
        bar.floating = self.floating;
        let mut outer = div().relative().flex().flex_col().min_w_0().min_h_0();
        outer.style().refine(&self.style);
        outer
            .child(
                self.area
                    .flex_auto()
                    .min_h_0()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&handle),
            )
            .child(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_movement_slows_down_and_arrives() {
        let frame = 1.0 / 60.0;
        let (mut left, mut done, mut before) = (KEY_STEP, 0.0, f32::INFINITY);
        let mut frames = 0;
        while left != 0.0 {
            let step = part(left, frame);
            assert!(step > 0.0 && (step < before || step == left));
            before = step;
            left -= step;
            done += step;
            frames += 1;
        }
        assert!((done - KEY_STEP).abs() < 0.01);
        assert!((5..30).contains(&frames));
    }

    #[test]
    fn a_step_to_the_other_side_starts_at_once() {
        assert_eq!(joined(30.0, 48.0), 78.0);
        assert_eq!(joined(30.0, -48.0), -48.0);
        assert_eq!(joined(0.0, -48.0), -48.0);
    }

    #[test]
    fn a_thumb_shows_the_visible_part() {
        let thumb = |scrolled| Thumb::new(200.0, 100.0, 300.0, scrolled, SHORTEST);
        let place = |start| {
            Some(Thumb {
                start,
                length: 50.0,
            })
        };
        assert_eq!(thumb(0.0), place(0.0));
        assert_eq!(thumb(150.0), place(75.0));
        assert_eq!(thumb(300.0), place(150.0));
    }

    #[test]
    fn a_thumb_is_never_too_short_and_never_leaves_the_track() {
        let end = Thumb::new(200.0, 100.0, 100_000.0, 200_000.0, SHORTEST);
        assert_eq!(
            end,
            Some(Thumb {
                start: 200.0 - SHORTEST,
                length: SHORTEST,
            })
        );
        let small = Thumb::new(10.0, 10.0, 100.0, 50.0, SHORTEST);
        assert_eq!(
            small,
            Some(Thumb {
                start: 0.0,
                length: 10.0,
            })
        );
    }

    #[test]
    fn there_is_no_thumb_without_a_place_to_go() {
        assert_eq!(Thumb::new(200.0, 100.0, 0.0, 0.0, SHORTEST), None);
        assert_eq!(Thumb::new(200.0, 100.0, LEAST, 0.0, SHORTEST), None);
        assert_eq!(Thumb::new(0.0, 100.0, 300.0, 0.0, SHORTEST), None);
    }

    #[test]
    fn a_press_on_the_track_goes_there() {
        let thumb = Thumb {
            start: 0.0,
            length: 50.0,
        };
        assert_eq!(thumb.scrolled_at(100.0, 200.0, 300.0), 150.0);
        assert_eq!(thumb.scrolled_at(0.0, 200.0, 300.0), 0.0);
        assert_eq!(thumb.scrolled_at(200.0, 200.0, 300.0), 300.0);
        assert_eq!(thumb.scrolled_by(15.0, 200.0, 300.0), 30.0);
    }
}
