//! The panel at the bottom of a phone. NSH's own sheet moves on a fixed curve, which
//! starts and stops hard. This one is on a spring and keeps the speed of the finger.

use std::time::Duration;

use nsh_base::dialog;
use nsh_core::prelude::*;

use super::{Feel, feel, felt, modal::OpenList, motion, tokens};

/// A release this far down, as a share of the height, closes the drawer.
const CLOSE_SHARE: f32 = 0.3;
/// So does one this fast, in points per second.
const CLOSE_SPEED: f32 = 800.0;
/// Heights per second at the start, so that it answers the press at once.
const ENTRY_SPEED: f32 = 9.0;
/// Longer than any exit, for a system that does not report the end.
const EXIT_LIMIT: Duration = Duration::from_millis(600);

#[derive(Clone, Copy)]
struct Drawer {
    /// It is in the view: while open and on its way out.
    shown: Signal<bool>,
    /// 1 below the screen, 0 in its place.
    away: AnimatedValue,
    /// Points that a finger moved it down.
    drag: AnimatedValue,
    height: AnimatedValue,
    size: Stored<f32>,
    /// Waits for its first layout to come in.
    entering: Stored<bool>,
    closing: Stored<bool>,
    /// The speed of the release that closes it.
    thrown: Stored<Option<f32>>,
    /// Counts the motions, so that the end of an old one means nothing.
    motions: Stored<u64>,
}

impl Drawer {
    fn new() -> Self {
        Self {
            shown: signal(false),
            away: animated_value(1.0),
            drag: animated_value(0.0),
            height: animated_value(1.0),
            size: stored(1.0),
            entering: stored(false),
            closing: stored(false),
            thrown: stored(None),
            motions: stored(0),
        }
    }

    fn follow(self, open: bool) {
        if open {
            if self.closing.replace(false) {
                self.come_in();
            } else if !self.shown.get_untracked() {
                self.away.set(1.0);
                self.drag.set(0.0);
                // Out of sight until its height is known.
                self.height.set(window().height.0);
                self.entering.replace(true);
                self.shown.set(true);
            }
        } else if self.shown.get_untracked() && !self.closing.replace(true) {
            self.go();
        }
    }

    fn laid_out(self, height: f32) {
        let height = height.max(1.0);
        self.size.replace(height);
        self.height.set(height);
        if self.entering.replace(false) {
            self.come_in();
        }
    }

    fn come_in(self) {
        self.motions.with(|count| *count += 1);
        self.thrown.replace(None);
        if reduce_motion() {
            self.away.set(0.0);
            self.drag.set(0.0);
            return;
        }
        let mut entry = Spring::new(motion::DRAWER);
        entry.velocity = Some(-ENTRY_SPEED);
        self.away.spring(0.0, entry);
        self.settle();
    }

    /// Back to its place after a drag.
    fn settle(self) {
        self.drag.spring(0.0, Spring::new(motion::DRAWER));
    }

    fn go(self) {
        let number = self.motions.with(|count| {
            *count += 1;
            *count
        });
        self.entering.replace(false);
        let gone = move || {
            if self.motions.get() == number && self.closing.replace(false) {
                self.shown.set(false);
            }
        };
        if reduce_motion() {
            return gone();
        }
        let end = match self.thrown.replace(None) {
            // On in the direction and at the speed of the finger.
            Some(speed) => {
                let time = self.size.get() / speed.max(1.0) * 1_000.0;
                let time = time.clamp(motion::INSTANT, motion::FAST);
                self.drag.timing(self.size.get(), time, Easing::EaseOut)
            }
            None => self.away.timing(1.0, motion::FAST, Easing::EaseIn),
        };
        spawn(async move {
            end.await;
            gone();
        });
        set_timeout(EXIT_LIMIT, gone);
    }
}

/// How far the drawer stands on the keyboard. It pads the safe area itself.
fn keyboard_lift() -> Points {
    (keyboard_height() - safe_area().bottom).max(Points::ZERO)
}

/// Shows `content` in a panel at the bottom and `above` over everything.
pub(super) fn drawer<E: IntoElement, A: IntoElement>(
    open: impl Fn() -> bool + Copy + 'static,
    label: impl Fn() -> &'static str + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
    content: impl Fn() -> E + Copy + 'static,
    above: impl Fn() -> A + Copy + 'static,
) -> impl IntoElement {
    let drawer = Drawer::new();
    effect(move || {
        let open = open();
        untracked(|| drawer.follow(open));
    });
    let close = move || {
        // Presses during the way out mean nothing.
        if untracked(open) {
            on_close();
        }
    };
    when(drawer.shown, move || {
        let list = OpenList::provide();
        // It moves on the system's side, without a turn of the app per frame.
        let dragged = drawer
            .drag
            .div(&drawer.height)
            .interpolate(&[0.0, 1.0], &[0.0, 1.0]);
        let shift = drawer.away.add(&dragged).mul(&drawer.height);
        let light = drawer
            .away
            .add(&dragged)
            .interpolate(&[0.0, 1.0], &[1.0, 0.0]);
        let backdrop = overlay()
            .inset_0()
            .bg(|| tokens::named("scrim"))
            .bind_opacity(&light)
            .focusable(false)
            .accessibility_elements_hidden(true)
            .on_press(felt(close));
        let panel = overlay()
            .left_0()
            .right_0()
            .style_with(|s| {
                let lift = keyboard_lift();
                let room = window().height - safe_area().top - lift;
                let height = Points(window().height.0 * 0.88).min(room);
                s.bottom(Length::from(lift)).max_h(Length::from(height))
            })
            .clears_keyboard(true)
            .bind_translate_y(&shift)
            .on_layout(move |frame: &Bounds<Points>| drawer.laid_out(frame.size.height.0))
            .pan_values(None, Some(&drawer.drag))
            .pan_scroll_handoff(|| true)
            .on_pan_start(|_: &PanEvent| dismiss_keyboard())
            .on_pan_end(move |release: &PanEvent| {
                let distance = release.value_y.unwrap_or(0.0);
                let far = distance >= drawer.size.get() * CLOSE_SHARE;
                let fast = release.velocity_y >= CLOSE_SPEED;
                if !release.cancelled && distance > 0.0 && (far || fast) {
                    feel(Feel::Switch);
                    drawer.thrown.replace(Some(release.velocity_y));
                    close();
                }
                // It may have gone back to the dialog before instead.
                if untracked(open) {
                    drawer.thrown.replace(None);
                    drawer.settle();
                }
            })
            .child(content());
        dialog()
            .optional_label(move || Some(label().into()))
            .status_bar_translucent(true)
            .animation(ModalAnimation::None)
            .on_cancel(move || list.cancel(close))
            // The app closes it. The system would also close it where back only leaves for the
            // dialog before, and then the app would show the rest in a window that is gone.
            .close_on_escape(false)
            .child(backdrop)
            .child(panel)
            // The panel is an overlay, so what shows over it has to be a later one.
            .child(
                overlay()
                    .inset_0()
                    .pointer_events(PointerEvents::None)
                    .child(above()),
            )
    })
}
