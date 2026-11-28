//! Window state controls (fullscreen, cursor grab, title, HiDPI scale) and fixed-tick pacing.

use std::time::{Duration, Instant};

/// Default simulation rate in ticks per second when `RL_FPS` is unset.
pub const DEFAULT_FPS: f64 = 30.0;

/// Most ticks one event-loop wakeup runs to catch up (see [`TickPacer::run_due`]).
pub const MAX_CATCH_UP_TICKS: u32 = 4;

/// Wall time after which a wakeup stops catching up and drops the backlog.
pub const CATCH_UP_BUDGET: Duration = Duration::from_millis(50);

/// Window and timing controls exposed to [`crate::App::tick`].
#[derive(Clone, Debug)]
pub struct Window {
    title: String,
    fullscreen: bool,
    grab: bool,
    cursor_hidden: bool,
    scale_factor: f64,
    fps: f64,
    speed: f64,
    quit: bool,
}

impl Default for Window {
    fn default() -> Window {
        Window::new("Rising Lands", DEFAULT_FPS)
    }
}

impl Window {
    /// Creates a new window control state with the given `title` and base `fps`.
    pub fn new(title: impl Into<String>, fps: f64) -> Window {
        Window {
            title: title.into(),
            fullscreen: false,
            grab: false,
            cursor_hidden: false,
            scale_factor: 1.0,
            fps: fps.clamp(1.0, 240.0),
            speed: 1.0,
            quit: false,
        }
    }

    /// Current window title.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Sets the window title.
    pub fn set_title(&mut self, title: impl Into<String>) {
        self.title = title.into();
    }

    /// Returns `true` if fullscreen mode is active.
    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    /// Requests fullscreen (`true`) or windowed (`false`) mode.
    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        self.fullscreen = fullscreen;
    }

    /// Toggles fullscreen mode.
    pub fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
    }

    /// Returns `true` if the pointer is grabbed to the window.
    pub fn is_grabbed(&self) -> bool {
        self.grab
    }

    /// Requests pointer confinement (`true`) or release (`false`).
    pub fn set_grab(&mut self, grab: bool) {
        self.grab = grab;
    }

    /// Toggles pointer confinement.
    pub fn toggle_grab(&mut self) {
        self.grab = !self.grab;
    }

    /// Returns `true` if the system pointer is hidden over the window.
    pub fn is_cursor_hidden(&self) -> bool {
        self.cursor_hidden
    }

    /// Hides (`true`) or shows the system pointer over the window (the game draws its own).
    pub fn set_cursor_hidden(&mut self, hidden: bool) {
        self.cursor_hidden = hidden;
    }

    /// Current HiDPI display scale factor reported by the backend (`1.0` in headless).
    pub fn scale_factor(&self) -> f64 {
        self.scale_factor
    }

    /// Updates the HiDPI scale factor (called by windowed backends).
    pub fn set_scale_factor(&mut self, scale: f64) {
        if scale > 0.0 && scale.is_finite() {
            self.scale_factor = scale;
        }
    }

    /// Base tick rate in ticks per second (`RL_FPS`, default `30.0`).
    pub fn fps(&self) -> f64 {
        self.fps
    }

    /// Sets the base tick rate in ticks per second (clamped to `1.0..=240.0`).
    pub fn set_fps(&mut self, fps: f64) {
        if fps.is_finite() {
            self.fps = fps.clamp(1.0, 240.0);
        }
    }

    /// Game speed multiplier (`1.0`, `1.5`, `2.0`, ...).
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Sets the game speed multiplier (clamped to `0.1..=16.0`).
    pub fn set_speed(&mut self, speed: f64) {
        if speed.is_finite() {
            self.speed = speed.clamp(0.1, 16.0);
        }
    }

    /// Effective interval between simulation ticks (`1 / (fps * speed)`).
    pub fn tick_interval(&self) -> Duration {
        Duration::from_secs_f64(1.0 / (self.fps * self.speed))
    }

    /// Marks that the application wants to quit.
    pub fn request_quit(&mut self) {
        self.quit = true;
    }

    /// Returns `true` if [`Self::request_quit`] was called.
    pub fn quit_requested(&self) -> bool {
        self.quit
    }
}

/// Fixed-rate tick scheduler that avoids burst catch-up ("spiral of death") when a tick runs slow,
/// keeping windowed event pumps responsive.
#[derive(Clone, Debug)]
pub struct TickPacer {
    next_tick: Instant,
}

impl TickPacer {
    /// Starts a pacer anchored at `now`.
    pub fn new(now: Instant) -> TickPacer {
        TickPacer { next_tick: now }
    }

    /// Returns `true` if a tick is due at `now`, advancing the deadline.
    ///
    /// When `now` is more than one full `interval` behind `next_tick` (for example after a slow
    /// simulation tick), the deadline resets to `now + interval` instead of firing catch-up ticks
    /// back-to-back, so the event loop can continue pumping window events and presenting frames.
    pub fn poll_due(&mut self, now: Instant, interval: Duration) -> bool {
        if now < self.next_tick {
            return false;
        }
        let lag = now.saturating_duration_since(self.next_tick);
        if lag > interval {
            self.next_tick = now + interval;
        } else {
            self.next_tick += interval;
        }
        true
    }

    /// Returns how many ticks are due at `now` (at most `max`) and advances the deadline past them.
    ///
    /// When more than `max` are due, the backlog is dropped: `max` run and the next deadline becomes
    /// `now + interval`.
    pub fn take_due(&mut self, now: Instant, interval: Duration, max: u32) -> u32 {
        if max == 0 || now < self.next_tick {
            return 0;
        }
        let lag = now.duration_since(self.next_tick).as_nanos();
        let due = lag.checked_div(interval.as_nanos()).map_or(u128::MAX, |n| n.saturating_add(1));
        if due > u128::from(max) {
            self.next_tick = now + interval;
            max
        } else {
            let due = due as u32;
            self.next_tick += interval * due;
            due
        }
    }

    /// Runs the ticks due now for one event-loop wakeup: up to `max` catch-up ticks back to back,
    /// stopping early (and dropping the backlog) once the wakeup has spent `budget`, so slow ticks
    /// cannot spiral and the caller gets back to its events. `tick` returns `false` to stop the loop;
    /// `run_due` then returns `false` too.
    pub fn run_due(
        &mut self,
        mut clock: impl FnMut() -> Instant,
        interval: Duration,
        max: u32,
        budget: Duration,
        mut tick: impl FnMut() -> bool,
    ) -> bool {
        let start = clock();
        let due = self.take_due(start, interval, max);
        for i in 1..=due {
            if !tick() {
                return false;
            }
            let now = clock();
            if i < due && now.saturating_duration_since(start) >= budget {
                self.next_tick = now + interval;
                break;
            }
        }
        true
    }

    /// Next scheduled tick deadline.
    pub fn next_deadline(&self) -> Instant {
        self.next_tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_controls_and_tick_interval() {
        let mut w = Window::new("Test", 30.0);
        assert_eq!(w.title(), "Test");
        w.set_title("Rising Lands");
        assert_eq!(w.title(), "Rising Lands");
        assert!(!w.is_fullscreen());
        w.toggle_fullscreen();
        assert!(w.is_fullscreen());
        w.set_fullscreen(false);
        assert!(!w.is_fullscreen());

        assert!(!w.is_cursor_hidden());
        w.set_cursor_hidden(true);
        assert!(w.is_cursor_hidden());

        assert!(!w.is_grabbed());
        w.toggle_grab();
        assert!(w.is_grabbed());
        w.set_grab(false);
        assert!(!w.is_grabbed());

        w.set_scale_factor(2.0);
        assert_eq!(w.scale_factor(), 2.0);

        w.set_fps(40.0);
        w.set_speed(2.0);
        assert!((w.tick_interval().as_secs_f64() - 1.0 / 80.0).abs() < 1e-6);

        assert!(!w.quit_requested());
        w.request_quit();
        assert!(w.quit_requested());
    }

    #[test]
    fn tick_pacer_caps_catchup_after_a_slow_tick() {
        let t0 = Instant::now();
        let interval = Duration::from_millis(20);
        let mut pacer = TickPacer::new(t0);

        assert!(pacer.poll_due(t0, interval));
        assert!(!pacer.poll_due(t0 + Duration::from_millis(10), interval));
        assert!(pacer.poll_due(t0 + Duration::from_millis(25), interval));
        assert_eq!(pacer.next_deadline(), t0 + Duration::from_millis(40));

        // Simulate a 500ms stall: one tick fires and deadline resets to now + interval (no burst).
        let stalled = t0 + Duration::from_millis(500);
        assert!(pacer.poll_due(stalled, interval));
        assert_eq!(pacer.next_deadline(), stalled + interval);
        assert!(!pacer.poll_due(stalled + Duration::from_millis(5), interval));
    }

    #[test]
    fn take_due_catches_up_a_bounded_number_of_ticks() {
        let t0 = Instant::now();
        let iv = Duration::from_millis(10);
        let ms = Duration::from_millis;
        let mut p = TickPacer::new(t0);
        assert_eq!(p.take_due(t0, iv, 4), 1);
        assert_eq!(p.take_due(t0 + ms(5), iv, 4), 0);
        // A 16.7 ms vsync wait at 100 ticks/s: two ticks are due, and no time is lost.
        assert_eq!(p.take_due(t0 + ms(25), iv, 4), 2);
        assert_eq!(p.next_deadline(), t0 + ms(30));
        assert_eq!(p.take_due(t0 + ms(30), iv, 4), 1);
        assert_eq!(p.next_deadline(), t0 + ms(40));
        // Far behind: four run, the rest is dropped.
        assert_eq!(p.take_due(t0 + ms(500), iv, 4), 4);
        assert_eq!(p.next_deadline(), t0 + ms(510));
        assert_eq!(p.take_due(t0 + ms(505), iv, 0), 0);
        // A zero interval cannot divide: run the maximum.
        assert_eq!(p.take_due(t0 + ms(600), Duration::ZERO, 3), 3);
    }

    #[test]
    fn run_due_keeps_the_rate_above_the_wakeup_rate() {
        // 240 ticks/s woken only at 60 Hz (a blocking vsync present): 240 ticks in one second.
        let t0 = Instant::now();
        let iv = Duration::from_secs_f64(1.0 / 240.0);
        let mut p = TickPacer::new(t0);
        let mut ticks = 0u32;
        for frame in 0..60u32 {
            let now = t0 + Duration::from_secs_f64(f64::from(frame) / 60.0 + 1e-6);
            assert!(p.run_due(
                || now,
                iv,
                MAX_CATCH_UP_TICKS,
                CATCH_UP_BUDGET,
                || {
                    ticks += 1;
                    true
                }
            ));
        }
        assert!((236..=240).contains(&ticks), "{ticks}");
    }

    #[test]
    fn run_due_stops_on_slow_ticks_and_on_quit() {
        use std::cell::Cell;
        let t0 = Instant::now();
        let iv = Duration::from_millis(10);
        let clock = Cell::new(t0 + Duration::from_millis(100));
        let mut p = TickPacer::new(t0);
        // Each tick takes 60 ms (over the budget): one runs, the backlog is dropped.
        let mut ticks = 0;
        assert!(p.run_due(
            || clock.get(),
            iv,
            4,
            CATCH_UP_BUDGET,
            || {
                ticks += 1;
                clock.set(clock.get() + Duration::from_millis(60));
                true
            }
        ));
        assert_eq!(ticks, 1);
        assert_eq!(p.next_deadline(), clock.get() + iv);
        // The app quitting ends the run at once.
        clock.set(clock.get() + Duration::from_millis(100));
        let mut ticks = 0;
        assert!(!p.run_due(
            || clock.get(),
            iv,
            4,
            CATCH_UP_BUDGET,
            || {
                ticks += 1;
                false
            }
        ));
        assert_eq!(ticks, 1);
    }
}
