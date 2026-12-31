use super::*;

use std::{rc::Rc, time::Instant};

#[derive(Default)]
struct Wheel {
    remaining: f32,
    start: Option<Instant>,
    sending: bool,
    scheduled: bool,
    event: ScrollEvent,

    last: Option<Instant>,
}
impl Wheel {
    fn cancel(&mut self) {
        self.remaining = 0.;
        self.start = None;
        self.last = None;
    }
    fn push(&mut self, delta: f32) {
        if self.remaining.signum() != delta.signum() {
            self.remaining = 0.;
        }
        self.remaining += delta;
        let now = Instant::now();
        self.last.get_or_insert(now);
        self.start = Some(now);
    }
    fn step(&mut self, now: Instant) -> f32 {
        let Some(start) = self.start else { return 0. };
        let remaining =
            |t: Instant| (0.12 - t.saturating_duration_since(start).as_secs_f32()).max(0.);
        let previous = self.last.replace(now).unwrap_or(start);
        let fraction = if remaining(now) == 0. {
            1.
        } else {
            1. - (remaining(now) / remaining(previous)).powi(2)
        };
        let step = self.remaining * fraction;
        self.remaining -= step;
        if fraction >= 1. {
            self.start = None;
            self.last = None;
        }
        step
    }
}
type State = Rc<RefCell<Wheel>>;
// Send fractional lines so each Kit control keeps its native line height and scroll target.
fn animate(state: State, w: &mut Window, cx: &App) {
    state.borrow_mut().scheduled = true;
    let max_wait = std::time::Duration::from_millis(12);
    let interval = w.refresh_interval(cx).unwrap_or(max_wait).min(max_wait);
    w.spawn(cx, async move |cx| {
        let mut next = Instant::now() + interval;
        loop {
            cx.background_executor()
                .timer(next.saturating_duration_since(Instant::now()))
                .await;
            next = Instant::now() + interval;
            if !cx
                .update(|w, cx| {
                    let mut wheel = state.borrow_mut();
                    if cx.reduce_motion() {
                        wheel.cancel();
                    }
                    let dy = wheel.step(Instant::now());
                    if dy != 0. {
                        let mut event = wheel.event.clone();
                        event.delta = ScrollDelta::Lines(point(0., dy));
                        wheel.sending = true;
                        drop(wheel);
                        w.dispatch_event(PlatformInput::Scroll(event), cx);
                        wheel = state.borrow_mut();
                        wheel.sending = false;
                    }
                    wheel.scheduled = wheel.start.is_some();
                    wheel.scheduled
                })
                .unwrap_or(false)
            {
                break;
            }
        }
    })
    .detach();
}
pub(super) fn listener(w: &mut Window, cx: &mut App) -> impl IntoElement {
    let state = w
        .use_keyed_state("wheel-motion", cx, |_, _| State::default())
        .read(cx)
        .clone();
    canvas(
        |_, _, _| (),
        move |_, _, w, _| {
            let cancel = state.clone();
            w.on_mouse_event(move |_: &MouseDownEvent, _, _, _| cancel.borrow_mut().cancel());
            let pointer = state.clone();
            w.on_mouse_event(move |e: &MouseMoveEvent, _, _, _| {
                let mut wheel = pointer.borrow_mut();
                if (wheel.event.position.x - e.position.x).abs() > px(3.)
                    || (wheel.event.position.y - e.position.y).abs() > px(3.)
                {
                    wheel.cancel();
                }
            });
            let keys = state.clone();
            w.on_key_event(move |_: &KeyDownEvent, _, _, _| keys.borrow_mut().cancel());
            w.on_mouse_event(move |e: &ScrollEvent, phase, w, cx| {
                if !phase.capture() || state.borrow().sending {
                    return;
                }
                let mut wheel = state.borrow_mut();
                if let ScrollDelta::Lines(delta) = e.delta
                    && delta.x == 0.
                    && delta.y != 0.
                    && e.modifiers == Modifiers::default()
                    && !cx.reduce_motion()
                {
                    cx.stop_propagation();
                    wheel.event = e.clone();
                    wheel.push(delta.y);
                    let pending = wheel.scheduled;
                    drop(wheel);
                    if !pending {
                        animate(state.clone(), w, cx);
                    }
                } else {
                    wheel.cancel();
                }
            });
        },
    )
    .absolute()
    .size_0()
}

#[cfg(test)]
mod tests {
    use super::Wheel;
    #[test]
    fn uneven_frames_preserve_total_distance() {
        let mut wheel = Wheel::default();
        wheel.push(-3.);
        let start = wheel.start.unwrap();
        let mut total = 0.;
        for ms in [8, 19, 51, 72, 125] {
            let delta = wheel.step(start + std::time::Duration::from_millis(ms));
            assert!(delta < 0.);
            total += delta;
        }
        assert!((total + 3.).abs() < 1e-5);
        assert!(wheel.start.is_none());
    }

    #[test]
    fn wheel_preserves_distance_and_reverses_without_backlog() {
        use std::time::Duration;
        let mut wheel = Wheel::default();
        wheel.push(3.);
        let first = wheel.step(wheel.start.unwrap() + Duration::from_millis(32));
        assert!(first > 0. && first < 3.);
        wheel.push(3.);
        assert_eq!(first + wheel.remaining, 6.);
        wheel.push(-3.);
        assert_eq!(
            wheel.step(wheel.start.unwrap() + Duration::from_millis(121)),
            -3.
        );
        assert!(wheel.start.is_none());
    }
}
