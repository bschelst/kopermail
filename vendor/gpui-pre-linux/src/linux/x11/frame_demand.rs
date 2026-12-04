//! rust-outlook: the x11 frame timer parks when nothing asks for a frame, like the
//! wayland path does. gpui calls the window's frame waker (or `schedule_frame`) when a
//! view gets dirty or an animation wants the next frame, that wakes the timer again.

use std::cell::Cell;

/// idle frames in a row before the timer parks (about 130 ms at 60 hz), so a scroll
/// or a short animation does not start and stop the timer every frame
pub(crate) const PARK_AFTER: u32 = 8;

pub(crate) struct FrameDemand {
    /// something asked for a frame since the last frame began
    wanted: Cell<bool>,
    /// the timer is not running, a wish must wake it
    parked: Cell<bool>,
    idle: Cell<u32>,
    /// bumped on every timer start, an older timer that still runs stops itself
    generation: Cell<u64>,
    wake: Box<dyn Fn()>,
}

impl FrameDemand {
    pub(crate) fn new(wake: Box<dyn Fn()>) -> Self {
        Self {
            wanted: Cell::new(true),
            parked: Cell::new(false),
            idle: Cell::new(0),
            generation: Cell::new(0),
            wake,
        }
    }

    /// gpui wants a frame. Only a parked timer needs the wake up call.
    pub(crate) fn want(&self) {
        self.wanted.set(true);
        if self.parked.get() {
            (self.wake)();
        }
    }

    /// a timer (re)starts, gives its generation
    pub(crate) fn started(&self) -> u64 {
        let next = self.generation.get().wrapping_add(1);
        self.generation.set(next);
        self.parked.set(false);
        self.idle.set(0);
        next
    }

    /// the timer of `generation` is still the one that counts
    pub(crate) fn is_current(&self, generation: u64) -> bool {
        self.generation.get() == generation
    }

    pub(crate) fn begin_frame(&self) {
        self.wanted.set(false);
    }

    /// After a frame: true when the timer should park now. A later `want` wakes it.
    pub(crate) fn park_now(&self) -> bool {
        if self.wanted.get() {
            self.idle.set(0);
            return false;
        }
        let idle = self.idle.get() + 1;
        if idle < PARK_AFTER {
            self.idle.set(idle);
            return false;
        }
        self.idle.set(0);
        self.parked.set(true);
        true
    }

    #[cfg(test)]
    pub(crate) fn is_parked(&self) -> bool {
        self.parked.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    fn demand() -> (FrameDemand, Rc<Cell<u32>>) {
        let woke = Rc::new(Cell::new(0));
        let w = woke.clone();
        (FrameDemand::new(Box::new(move || w.set(w.get() + 1))), woke)
    }

    fn idle_frames(d: &FrameDemand, n: u32) -> bool {
        let mut parked = false;
        for _ in 0..n {
            d.begin_frame();
            parked = d.park_now();
        }
        parked
    }

    #[test]
    fn parks_after_idle_frames_only() {
        let (d, woke) = demand();
        d.started();
        assert!(!idle_frames(&d, PARK_AFTER - 1));
        assert!(idle_frames(&d, 1));
        assert!(d.is_parked());
        assert_eq!(woke.get(), 0);
    }

    #[test]
    fn a_wish_keeps_the_timer_going() {
        let (d, _) = demand();
        d.started();
        for _ in 0..PARK_AFTER * 3 {
            d.begin_frame();
            d.want();
            assert!(!d.park_now());
        }
    }

    #[test]
    fn a_wish_wakes_a_parked_timer_once_started_again() {
        let (d, woke) = demand();
        let first = d.started();
        idle_frames(&d, PARK_AFTER);
        d.want();
        assert_eq!(woke.get(), 1);
        let second = d.started();
        assert!(!d.is_current(first));
        assert!(d.is_current(second));
        // running again: no more wake ups needed
        d.want();
        assert_eq!(woke.get(), 1);
    }

    #[test]
    fn first_frames_never_park_at_once() {
        let (d, _) = demand();
        d.started();
        // new window: wanted from the start
        assert!(!d.park_now());
    }
}
