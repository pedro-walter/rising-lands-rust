//! The windowed backend: a winit event loop driving [`App`] at its fixed tick rate and presenting
//! through wgpu, or softbuffer when no adapter is found (or `RL_RENDER=cpu`).
//!
//! This is glue around the tested pieces ([`crate::present`], [`crate::keymap`], [`crate::gpu`],
//! [`InputTracker`], [`TickPacer::run_due`]). Opening the window and presenting need a display, so
//! the unit tests cover only the event and tick handling, which work without one.

use crate::gpu::GpuPresenter;
use crate::headless::HeadlessResult;
use crate::input::{InputTracker, MouseButton};
use crate::keymap::{key_from_winit, printable};
use crate::present::{Rect, RenderMode, ScaleMode, Source, WindowConfig, blit_xrgb, viewport, window_to_game};
use crate::window::{CATCH_UP_BUDGET, MAX_CATCH_UP_TICKS, TickPacer, Window};
use crate::{App, AudioDevice, AudioSource};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::window::{CursorGrabMode, Fullscreen, WindowId};

use crate::present::WindowGeometry;

type WinitWindow = winit::window::Window;

/// Pixels of a touchpad scroll that count as one wheel line.
const PIXELS_PER_LINE: f64 = 40.0;

struct CpuPresenter {
    surface: softbuffer::Surface<Arc<WinitWindow>, Arc<WinitWindow>>,
    _context: softbuffer::Context<Arc<WinitWindow>>,
    rgba: Vec<u8>,
}

impl CpuPresenter {
    fn new(window: Arc<WinitWindow>) -> Result<CpuPresenter, String> {
        let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface = softbuffer::Surface::new(&context, window).map_err(|e| e.to_string())?;
        Ok(CpuPresenter { surface, _context: context, rgba: Vec::new() })
    }

    fn present(&mut self, src: &Source<'_>, mode: ScaleMode, size: PhysicalSize<u32>) -> Result<(), String> {
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return Ok(()) };
        self.surface.resize(w, h).map_err(|e| e.to_string())?;
        let mut buf = self.surface.buffer_mut().map_err(|e| e.to_string())?;
        let (sw, sh) = src.size();
        src.to_rgba_into(&mut self.rgba);
        blit_xrgb(&self.rgba, sw, sh, &mut buf, w.get(), h.get(), viewport(sw, sh, w.get(), h.get(), mode));
        buf.present().map_err(|e| e.to_string())
    }
}

enum Presenter {
    Gpu(Box<GpuPresenter>),
    Cpu(CpuPresenter),
}

/// What has been applied to the OS window, to sync [`Window`] changes once per tick.
#[derive(Default)]
struct Applied {
    title: String,
    fullscreen: bool,
    grab: bool,
    cursor_hidden: bool,
}

/// What [`Handler::pending_changes`] found to apply to the OS window.
#[derive(Default, Debug, PartialEq)]
struct Changes {
    title: Option<String>,
    fullscreen: Option<bool>,
    grab: Option<bool>,
    cursor_hidden: Option<bool>,
}

struct Handler<'a, A: App> {
    app: &'a mut A,
    cfg: WindowConfig,
    max_ticks: Option<u64>,
    win: Window,
    tracker: InputTracker,
    pacer: TickPacer,
    res: HeadlessResult,
    start: Instant,
    window: Option<Arc<WinitWindow>>,
    presenter: Option<Presenter>,
    applied: Applied,
    vp: Rect,
    src_size: (u32, u32),
    mouse: (i32, i32),
    ime_composing: bool,
    occluded: bool,
    closing: bool,
    error: Option<String>,
    /// The last size and position seen while neither maximized nor full screen.
    geometry: WindowGeometry,
}

impl<'a, A: App> Handler<'a, A> {
    fn new(app: &'a mut A, cfg: WindowConfig, max_ticks: Option<u64>, win: Window) -> Handler<'a, A> {
        Handler {
            app,
            cfg,
            max_ticks,
            win,
            tracker: InputTracker::default(),
            pacer: TickPacer::new(Instant::now()),
            res: HeadlessResult::default(),
            start: Instant::now(),
            window: None,
            presenter: None,
            applied: Applied::default(),
            vp: Rect::default(),
            src_size: (800, 600),
            mouse: (0, 0),
            ime_composing: false,
            occluded: false,
            closing: false,
            error: None,
            geometry: WindowGeometry::default(),
        }
    }

    /// Remembers the window's size and position, unless it is maximized, full screen or minimized
    /// (those sizes are not the one to come back to).
    fn track_geometry(&mut self) {
        let Some(w) = &self.window else { return };
        self.geometry.maximized = w.is_maximized();
        if self.geometry.maximized || w.fullscreen().is_some() || w.is_minimized() == Some(true) {
            return;
        }
        let s = w.inner_size();
        if s.width > 0 && s.height > 0 {
            self.geometry.size = Some((s.width, s.height));
        }
        // No position on Wayland: the compositor places the window.
        if let Ok(p) = w.outer_position() {
            self.geometry.pos = Some((p.x, p.y));
        }
    }
}

impl<A: App> Handler<'_, A> {
    fn create_window(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let (w, h) = self.cfg.size;
        let mut attrs = WinitWindow::default_attributes()
            .with_title(self.win.title())
            .with_inner_size(LogicalSize::new(w, h))
            .with_min_inner_size(LogicalSize::new(320, 240));
        if let Some(g) = self.cfg.geometry {
            self.geometry = g;
            if let Some((w, h)) = g.size {
                attrs = attrs.with_inner_size(PhysicalSize::new(w, h));
            }
            // A saved position on a monitor that is gone would open the window out of reach.
            let on_screen = |(x, y): (i32, i32)| {
                el.available_monitors().any(|m| {
                    let (p, s) = (m.position(), m.size());
                    x >= p.x && y >= p.y && x < p.x + s.width as i32 && y < p.y + s.height as i32
                })
            };
            if let Some((x, y)) = g.pos.filter(|&p| on_screen(p)) {
                attrs = attrs.with_position(PhysicalPosition::new(x, y));
            }
            attrs = attrs.with_maximized(g.maximized);
        }
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        window.set_ime_allowed(true);
        self.win.set_scale_factor(window.scale_factor());
        self.applied.title = self.win.title().to_owned();
        let gpu = match self.cfg.render {
            RenderMode::Cpu => Err("RL_RENDER=cpu".to_owned()),
            RenderMode::Auto => GpuPresenter::new(window.clone()),
        };
        self.presenter = Some(match gpu {
            Ok(p) => {
                eprintln!("present: wgpu, {}", p.info);
                Presenter::Gpu(Box::new(p))
            }
            Err(e) => {
                eprintln!("present: softbuffer ({e})");
                Presenter::Cpu(CpuPresenter::new(window.clone())?)
            }
        });
        self.window = Some(window);
        Ok(())
    }

    /// Applies one window event to the input state (everything but the OS calls).
    fn on_event(&mut self, event: WindowEvent) {
        let at = self.start.elapsed();
        match event {
            WindowEvent::CloseRequested => {
                self.tracker.push_quit();
                self.closing = true;
            }
            WindowEvent::Moved(_) => self.track_geometry(),
            WindowEvent::Resized(size) => {
                self.track_geometry();
                if let Some(Presenter::Gpu(p)) = &mut self.presenter {
                    p.resize(size.width, size.height);
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                if let (false, Some(w)) = (occluded, &self.window) {
                    w.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => self.win.set_scale_factor(scale_factor),
            WindowEvent::Focused(true) => self.tracker.push_focus_gained(),
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                self.on_key(event.physical_key, down, event.repeat, event.text.as_deref());
            }
            WindowEvent::Ime(Ime::Preedit(text, _)) => self.ime_composing = !text.is_empty(),
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.ime_composing = false;
                self.tracker.push_text(&printable(&text));
            }
            WindowEvent::Ime(Ime::Disabled) => self.ime_composing = false,
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = self.game_point(position.x, position.y);
                self.tracker.push_mouse_move(self.mouse.0, self.mouse.1);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    winit::event::MouseButton::Left => MouseButton::Left,
                    winit::event::MouseButton::Right => MouseButton::Right,
                    winit::event::MouseButton::Middle => MouseButton::Middle,
                    _ => return,
                };
                let (x, y) = self.mouse;
                self.tracker.push_mouse_button(button, state == ElementState::Pressed, x, y, at, false);
            }
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(x, y) => self.tracker.push_wheel(x, y),
                MouseScrollDelta::PixelDelta(p) => {
                    self.tracker.push_wheel((p.x / PIXELS_PER_LINE) as f32, (p.y / PIXELS_PER_LINE) as f32)
                }
            },
            WindowEvent::RedrawRequested => self.present(),
            _ => {}
        }
    }

    fn on_key(&mut self, physical: PhysicalKey, down: bool, repeat: bool, text: Option<&str>) {
        if let PhysicalKey::Code(code) = physical
            && let Some(key) = key_from_winit(code)
        {
            self.tracker.push_key(key, down, repeat);
        }
        // While an input method composes, its result arrives as `Ime::Commit` instead.
        if down
            && !self.ime_composing
            && let Some(text) = text
        {
            self.tracker.push_text(&printable(text));
        }
    }

    fn game_point(&self, x: f64, y: f64) -> (i32, i32) {
        window_to_game(x, y, self.vp, self.src_size.0, self.src_size.1)
    }

    /// The window changes the app asked for since the last call; records them as applied.
    fn pending_changes(&mut self) -> Changes {
        let mut c = Changes::default();
        if self.win.title() != self.applied.title {
            self.applied.title = self.win.title().to_owned();
            c.title = Some(self.applied.title.clone());
        }
        if self.win.is_fullscreen() != self.applied.fullscreen {
            self.applied.fullscreen = self.win.is_fullscreen();
            c.fullscreen = Some(self.applied.fullscreen);
        }
        if self.win.is_grabbed() != self.applied.grab {
            self.applied.grab = self.win.is_grabbed();
            c.grab = Some(self.applied.grab);
        }
        if self.win.is_cursor_hidden() != self.applied.cursor_hidden {
            self.applied.cursor_hidden = self.win.is_cursor_hidden();
            c.cursor_hidden = Some(self.applied.cursor_hidden);
        }
        c
    }

    fn sync_window(&mut self) {
        if self.window.is_none() {
            return;
        }
        let changes = self.pending_changes();
        let Some(window) = &self.window else { return };
        if let Some(title) = changes.title {
            window.set_title(&title);
        }
        if let Some(fullscreen) = changes.fullscreen {
            let mode = fullscreen.then(|| Fullscreen::Borderless(window.current_monitor()));
            window.set_fullscreen(mode);
        }
        if let Some(grab) = changes.grab {
            // Only `Confined`: `Locked` (the only mode on macOS) stops `CursorMoved`, freezing the
            // game's mouse.
            let r = if grab {
                window.set_cursor_grab(CursorGrabMode::Confined)
            } else {
                window.set_cursor_grab(CursorGrabMode::None)
            };
            if let Err(e) = r {
                eprintln!("warning: cursor grab: {e}");
            }
        }
        if let Some(hidden) = changes.cursor_hidden {
            window.set_cursor_visible(!hidden);
        }
    }

    /// Runs one tick; returns `false` when the loop should end.
    fn tick(&mut self) -> bool {
        let input = self.tracker.finish_tick();
        let keep = self.app.tick(&input, &mut self.win);
        self.res.ticks += 1;
        self.sync_window();
        if let Some(w) = &self.window {
            w.request_redraw();
        }
        keep && !self.win.quit_requested() && !input.quit_requested && self.max_ticks.is_none_or(|m| self.res.ticks < m)
    }

    fn present(&mut self) {
        let (Some(window), Some(presenter)) = (&self.window, &mut self.presenter) else { return };
        let size = window.inner_size();
        // Nothing to draw into while minimised, and a hidden window may block the acquire.
        if size.width == 0 || size.height == 0 || self.occluded || window.is_minimized() == Some(true) {
            return;
        }
        let src = match self.app.movie_frame() {
            Some(m) => Source::Rgb(m),
            None => match self.app.frame() {
                Some(f) => Source::Indexed(f),
                None => return,
            },
        };
        let (sw, sh) = src.size();
        if let Source::Indexed(_) = src {
            self.tracker.set_screen_size(sw, sh);
        }
        self.src_size = (sw, sh);
        self.vp = viewport(sw, sh, size.width, size.height, self.cfg.scale);
        match presenter {
            Presenter::Gpu(p) => {
                p.present(&src, self.cfg.scale, size.width, size.height);
            }
            Presenter::Cpu(p) => {
                if let Err(e) = p.present(&src, self.cfg.scale, size) {
                    eprintln!("warning: softbuffer present: {e}");
                }
            }
        }
        self.res.frames_rendered += 1;
    }
}

impl<A: App> ApplicationHandler for Handler<'_, A> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_none()
            && let Err(e) = self.create_window(el)
        {
            self.error = Some(e);
            el.exit();
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        self.on_event(event);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.window.is_none() {
            return;
        }
        match self.advance(Instant::now) {
            Advance::Exit => el.exit(),
            Advance::WaitUntil(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
        }
    }
}

/// What the event loop should do after [`Handler::advance`].
#[derive(Debug, PartialEq)]
enum Advance {
    Exit,
    WaitUntil(Instant),
}

impl<A: App> Handler<'_, A> {
    /// Runs the ticks that are due at `clock`'s time.
    fn advance(&mut self, clock: impl FnMut() -> Instant) -> Advance {
        // A close request gets one tick (with `Input::quit_requested`) and then ends the loop.
        if self.closing {
            self.tick();
            return Advance::Exit;
        }
        // Several ticks may run here (when presenting waits for vsync, or after a stall); each
        // requests a redraw, and winit merges them into one present. Input events queued before
        // this wakeup reach the first of them only.
        let interval = self.win.tick_interval();
        let mut pacer = self.pacer.clone();
        let keep = pacer.run_due(clock, interval, MAX_CATCH_UP_TICKS, CATCH_UP_BUDGET, || self.tick());
        self.pacer = pacer;
        if !keep {
            return Advance::Exit;
        }
        Advance::WaitUntil(self.pacer.next_deadline())
    }
}

/// Runs `app` in a window until it quits, the window closes, or `max_ticks` ticks have run.
///
/// Fails when no window can be opened (no display) or no presenter works.
/// `audio_source` plays through the default output device (silently dropped when there is none).
pub fn run_windowed(
    app: &mut impl App,
    cfg: WindowConfig,
    fps: f64,
    max_ticks: Option<u64>,
    audio_source: Option<Box<dyn AudioSource>>,
) -> Result<HeadlessResult, String> {
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    let mut win = Window::new("Rising Lands", fps);
    win.set_fullscreen(cfg.fullscreen);
    // The source plays through the default cpal device; without one the game runs silently.
    let device = audio_source.and_then(|src| {
        let dev = AudioDevice::open(src);
        if dev.is_none() {
            eprintln!("warning: no audio device");
        }
        dev
    });
    let mut handler = Handler::new(app, cfg, max_ticks, win);
    event_loop.run_app(&mut handler).map_err(|e| e.to_string())?;
    if let Some(e) = handler.error.take() {
        return Err(e);
    }
    drop(device);
    handler.res.geometry = Some(handler.geometry);
    Ok(handler.res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Frame;
    use crate::input::Input;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, TouchPhase};

    #[derive(Default)]
    struct Counter {
        ticks: u32,
        keep: bool,
        texts: Vec<String>,
        last: Option<Input>,
    }

    impl App for Counter {
        fn tick(&mut self, input: &Input, _win: &mut Window) -> bool {
            self.ticks += 1;
            self.texts.push(input.text.clone());
            self.last = Some(input.clone());
            self.keep
        }
        fn frame(&mut self) -> Option<Frame<'_>> {
            None
        }
    }

    fn handler(app: &mut Counter, max_ticks: Option<u64>) -> Handler<'_, Counter> {
        Handler::new(app, WindowConfig::default(), max_ticks, Window::new("test", 30.0))
    }

    fn dev() -> DeviceId {
        DeviceId::dummy()
    }

    #[test]
    fn tick_runs_the_app_and_ends_on_quit_or_the_tick_limit() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, Some(2));
        assert!(h.tick());
        assert!(!h.tick(), "the second tick reaches max_ticks");
        assert_eq!(h.res.ticks, 2);
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        assert!(h.tick());
        h.win.request_quit();
        assert!(!h.tick());
        let mut app = Counter { keep: false, ..Default::default() };
        assert!(!handler(&mut app, None).tick());
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        h.tracker.push_quit();
        assert!(!h.tick());
        assert!(app.last.unwrap().quit_requested);
    }

    #[test]
    fn close_request_gets_a_quit_tick() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        h.on_event(WindowEvent::CloseRequested);
        assert!(h.closing);
        assert!(!h.tick());
    }

    #[test]
    fn text_focus_and_ime_events_reach_the_tracker() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        h.on_event(WindowEvent::Focused(true));
        h.on_event(WindowEvent::Focused(false));
        h.on_event(WindowEvent::Ime(Ime::Preedit("ka".into(), None)));
        assert!(h.ime_composing);
        h.on_event(WindowEvent::Ime(Ime::Commit("ab\u{7}c".into())));
        assert!(!h.ime_composing);
        h.on_event(WindowEvent::Ime(Ime::Preedit("x".into(), None)));
        h.on_event(WindowEvent::Ime(Ime::Disabled));
        assert!(!h.ime_composing);
        h.on_event(WindowEvent::Ime(Ime::Preedit(String::new(), None)));
        assert!(!h.ime_composing);
        h.on_event(WindowEvent::Ime(Ime::Enabled));
        h.tick();
        let input = app.last.unwrap();
        assert!(input.focus_gained);
        assert_eq!(input.text, "abc", "control characters are dropped");
    }

    #[test]
    fn pointer_events_map_through_the_viewport() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        // A 320x200 source shown at 2x with a 10 pixel border on the left and top.
        h.src_size = (320, 200);
        h.tracker.set_screen_size(320, 200);
        h.vp = Rect { x: 10, y: 10, w: 640, h: 400 };
        assert_eq!(h.game_point(110.0, 210.0), (50, 100));
        h.on_event(WindowEvent::CursorMoved { device_id: dev(), position: PhysicalPosition::new(110.0, 210.0) });
        assert_eq!(h.mouse, (50, 100));
        for (button, index) in [
            (winit::event::MouseButton::Left, 0),
            (winit::event::MouseButton::Right, 1),
            (winit::event::MouseButton::Middle, 2),
        ] {
            h.on_event(WindowEvent::MouseInput { device_id: dev(), state: ElementState::Pressed, button });
            h.tick();
            assert!(app_buttons(&h)[index], "button {index}");
            h.on_event(WindowEvent::MouseInput { device_id: dev(), state: ElementState::Released, button });
            h.tick();
            assert!(!app_buttons(&h)[index]);
        }
        // Other buttons are ignored.
        h.on_event(WindowEvent::MouseInput {
            device_id: dev(),
            state: ElementState::Pressed,
            button: winit::event::MouseButton::Back,
        });
        h.tick();
        assert_eq!(app_buttons(&h), [false; 3]);
        assert!(h.app.last.as_ref().unwrap().mouse_events.is_empty());
        assert_eq!(h.app.last.as_ref().unwrap().mouse, (50, 100));
    }

    fn app_buttons(h: &Handler<'_, Counter>) -> [bool; 3] {
        // The tick latches a short click, so the pressed state is seen on the tick it happened.
        h.app.last.as_ref().unwrap().mouse_buttons
    }

    #[test]
    fn wheel_events_are_in_lines() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        h.on_event(WindowEvent::MouseWheel {
            device_id: dev(),
            delta: MouseScrollDelta::LineDelta(1.0, -2.0),
            phase: TouchPhase::Moved,
        });
        h.on_event(WindowEvent::MouseWheel {
            device_id: dev(),
            delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(40.0, 80.0)),
            phase: TouchPhase::Moved,
        });
        h.tick();
        assert_eq!(app.last.unwrap().wheel, (2.0, 0.0));
    }

    #[test]
    fn window_state_events_without_a_window_are_harmless() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        h.on_event(WindowEvent::Resized(PhysicalSize::new(640, 480)));
        h.on_event(WindowEvent::Occluded(true));
        assert!(h.occluded);
        h.on_event(WindowEvent::Occluded(false));
        assert!(!h.occluded);
        h.on_event(WindowEvent::RedrawRequested);
        h.on_event(WindowEvent::Destroyed);
        h.sync_window();
        h.present();
        assert_eq!((h.res.frames_rendered, h.res.ticks), (0, 0));
    }

    #[test]
    fn pending_changes_are_reported_once() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        assert_eq!(h.pending_changes(), Changes { title: Some("test".into()), ..Default::default() });
        assert_eq!(h.pending_changes(), Changes::default());
        h.win.set_title("other");
        h.win.set_fullscreen(true);
        h.win.set_grab(true);
        h.win.set_cursor_hidden(true);
        let want = Changes {
            title: Some("other".into()),
            fullscreen: Some(true),
            grab: Some(true),
            cursor_hidden: Some(true),
        };
        assert_eq!(h.pending_changes(), want);
        assert_eq!(h.pending_changes(), Changes::default());
        h.win.set_fullscreen(false);
        h.win.set_grab(false);
        h.win.set_cursor_hidden(false);
        let back = Changes { fullscreen: Some(false), grab: Some(false), cursor_hidden: Some(false), title: None };
        assert_eq!(h.pending_changes(), back);
    }

    #[test]
    fn keys_and_typed_text() {
        use winit::keyboard::KeyCode;
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        h.on_key(PhysicalKey::Code(KeyCode::KeyA), true, false, Some("a"));
        h.on_key(PhysicalKey::Code(KeyCode::KeyA), false, false, None);
        // A key with no mapping still types its text; an unidentified one does too.
        h.on_key(PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified), true, false, Some("é"));
        // Text is ignored on release and while an input method composes.
        h.on_key(PhysicalKey::Code(KeyCode::KeyB), false, false, Some("b"));
        h.ime_composing = true;
        h.on_key(PhysicalKey::Code(KeyCode::KeyC), true, true, Some("c"));
        h.tick();
        let input = app.last.unwrap();
        assert_eq!(input.text, "aé");
        let downs: Vec<_> = input.key_events.iter().map(|e| (e.key, e.down, e.repeat)).collect();
        assert_eq!(downs.len(), 4);
        assert_eq!(downs[0], (key_from_winit(KeyCode::KeyA), true, false));
        assert_eq!(downs[3], (key_from_winit(KeyCode::KeyC), true, true));
    }

    #[test]
    fn advance_runs_due_ticks_and_schedules_the_next_wakeup() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        let t0 = h.pacer.next_deadline();
        let interval = h.win.tick_interval();
        // Nothing is due before the first deadline.
        let early = t0 - interval;
        assert_eq!(h.advance(|| early), Advance::WaitUntil(h.pacer.next_deadline()));
        assert_eq!(h.res.ticks, 0);
        // Two intervals later, two ticks have run.
        let later = t0 + interval;
        let Advance::WaitUntil(next) = h.advance(|| later) else { panic!("expected a wait") };
        assert_eq!(h.res.ticks, 2);
        assert!(next > later);
        // The tick limit ends the loop.
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, Some(1));
        let t0 = h.pacer.next_deadline();
        assert_eq!(h.advance(|| t0), Advance::Exit);
    }

    #[test]
    fn advance_gives_a_closing_window_one_last_tick() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        h.on_event(WindowEvent::CloseRequested);
        assert_eq!(h.advance(Instant::now), Advance::Exit);
        assert_eq!(h.res.ticks, 1);
        assert!(app.last.unwrap().quit_requested);
    }
}
