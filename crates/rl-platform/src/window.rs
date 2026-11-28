//! Window state controls (fullscreen, cursor grab, title, HiDPI scale) and fixed-tick pacing.

use std::time::{Duration, Instant};

/// Default simulation rate in ticks per second when `RL_FPS` is unset.
pub const DEFAULT_FPS: f64 = 30.0;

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
}
