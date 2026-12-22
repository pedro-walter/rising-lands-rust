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
use winit::window::{CursorGrabMode, Fullscreen, WindowAttributes, WindowId};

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
}

impl Presents for CpuPresenter {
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

/// What the handler draws through: the wgpu or the softbuffer presenter.
trait Presents {
    fn resize(&mut self, _w: u32, _h: u32) {}
    fn present(&mut self, src: &Source<'_>, mode: ScaleMode, size: PhysicalSize<u32>) -> Result<(), String>;
}

impl Presents for GpuPresenter {
    fn resize(&mut self, w: u32, h: u32) {
        GpuPresenter::resize(self, w, h);
    }

    fn present(&mut self, src: &Source<'_>, mode: ScaleMode, size: PhysicalSize<u32>) -> Result<(), String> {
        GpuPresenter::present(self, src, mode, size.width, size.height);
        Ok(())
    }
}

/// What the handler asks of the OS window.
trait OsWindow {
    fn inner_size(&self) -> PhysicalSize<u32>;
    /// `None` where the platform does not tell (Wayland).
    fn position(&self) -> Option<(i32, i32)>;
    fn is_maximized(&self) -> bool;
    fn is_fullscreen(&self) -> bool;
    fn is_minimized(&self) -> bool;
    fn request_redraw(&self);
    fn set_title(&self, title: &str);
    fn set_fullscreen(&self, on: bool);
    fn set_grab(&self, on: bool) -> Result<(), String>;
    fn set_cursor_visible(&self, visible: bool);
}

impl OsWindow for WinitWindow {
    fn inner_size(&self) -> PhysicalSize<u32> {
        WinitWindow::inner_size(self)
    }

    fn position(&self) -> Option<(i32, i32)> {
        self.outer_position().ok().map(|p| (p.x, p.y))
    }

    fn is_maximized(&self) -> bool {
        WinitWindow::is_maximized(self)
    }

    fn is_fullscreen(&self) -> bool {
        self.fullscreen().is_some()
    }

    fn is_minimized(&self) -> bool {
        WinitWindow::is_minimized(self) == Some(true)
    }

    fn request_redraw(&self) {
        WinitWindow::request_redraw(self);
    }

    fn set_title(&self, title: &str) {
        WinitWindow::set_title(self, title);
    }

    fn set_fullscreen(&self, on: bool) {
        let mode = on.then(|| Fullscreen::Borderless(self.current_monitor()));
        WinitWindow::set_fullscreen(self, mode);
    }

    fn set_grab(&self, on: bool) -> Result<(), String> {
        // Only `Confined`: `Locked` (the only mode on macOS) stops `CursorMoved`, freezing the
        // game's mouse.
        let mode = if on { CursorGrabMode::Confined } else { CursorGrabMode::None };
        self.set_cursor_grab(mode).map_err(|e| e.to_string())
    }

    fn set_cursor_visible(&self, visible: bool) {
        WinitWindow::set_cursor_visible(self, visible);
    }
}

/// A monitor's position and size in physical pixels.
type MonitorRect = ((i32, i32), (u32, u32));

/// The attributes of the game window: `size` in logical pixels, or the saved `geometry`, whose
/// position counts only if it is on one of the `monitors` there are now.
fn window_attributes(
    title: &str,
    size: (u32, u32),
    geometry: Option<WindowGeometry>,
    monitors: &[MonitorRect],
) -> WindowAttributes {
    let mut attrs = WinitWindow::default_attributes()
        .with_title(title)
        .with_inner_size(LogicalSize::new(size.0, size.1))
        .with_min_inner_size(LogicalSize::new(320, 240));
    if let Some(g) = geometry {
        if let Some((w, h)) = g.size {
            attrs = attrs.with_inner_size(PhysicalSize::new(w, h));
        }
        // A saved position on a monitor that is gone would open the window out of reach.
        let on_screen = |(x, y): (i32, i32)| {
            monitors.iter().any(|&((px, py), (w, h))| x >= px && y >= py && x < px + w as i32 && y < py + h as i32)
        };
        if let Some((x, y)) = g.pos.filter(|&p| on_screen(p)) {
            attrs = attrs.with_position(PhysicalPosition::new(x, y));
        }
        attrs = attrs.with_maximized(g.maximized);
    }
    attrs
}

/// wgpu unless the user asked for the CPU path, softbuffer when wgpu cannot start.
fn choose_presenter<P: ?Sized>(
    render: RenderMode,
    gpu: impl FnOnce() -> Result<Box<P>, String>,
    cpu: impl FnOnce() -> Result<Box<P>, String>,
) -> Result<Box<P>, String> {
    let tried = match render {
        RenderMode::Cpu => Err("RL_RENDER=cpu".to_owned()),
        RenderMode::Auto => gpu(),
    };
    tried.or_else(|e| {
        eprintln!("present: softbuffer ({e})");
        cpu()
    })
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

struct Handler<'a, A: App, W: OsWindow = WinitWindow> {
    app: &'a mut A,
    cfg: WindowConfig,
    max_ticks: Option<u64>,
    win: Window,
    tracker: InputTracker,
    pacer: TickPacer,
    res: HeadlessResult,
    start: Instant,
    window: Option<Arc<W>>,
    presenter: Option<Box<dyn Presents>>,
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

impl<'a, A: App, W: OsWindow> Handler<'a, A, W> {
    fn new(app: &'a mut A, cfg: WindowConfig, max_ticks: Option<u64>, win: Window) -> Handler<'a, A, W> {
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
        if self.geometry.maximized || w.is_fullscreen() || w.is_minimized() {
            return;
        }
        let s = w.inner_size();
        if s.width > 0 && s.height > 0 {
            self.geometry.size = Some((s.width, s.height));
        }
        // No position on Wayland: the compositor places the window.
        if let Some(p) = w.position() {
            self.geometry.pos = Some(p);
        }
    }
}

impl<A: App> Handler<'_, A> {
    fn create_window(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        if let Some(g) = self.cfg.geometry {
            self.geometry = g;
        }
        let monitors: Vec<MonitorRect> = el
            .available_monitors()
            .map(|m| {
                let (p, s) = (m.position(), m.size());
                ((p.x, p.y), (s.width, s.height))
            })
            .collect();
        let attrs = window_attributes(self.win.title(), self.cfg.size, self.cfg.geometry, &monitors);
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        window.set_ime_allowed(true);
        self.win.set_scale_factor(window.scale_factor());
        self.applied.title = self.win.title().to_owned();
        self.presenter = Some(choose_presenter::<dyn Presents>(
            self.cfg.render,
            || {
                let p = GpuPresenter::new(window.clone())?;
                eprintln!("present: wgpu, {}", p.info);
                Ok(Box::new(p))
            },
            || Ok(Box::new(CpuPresenter::new(window.clone())?)),
        )?);
        self.window = Some(window);
        Ok(())
    }
}

impl<A: App, W: OsWindow> Handler<'_, A, W> {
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
                if let Some(p) = &mut self.presenter {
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
            window.set_fullscreen(fullscreen);
        }
        if let Some(grab) = changes.grab
            && let Err(e) = window.set_grab(grab)
        {
            eprintln!("warning: cursor grab: {e}");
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
        if size.width == 0 || size.height == 0 || self.occluded || window.is_minimized() {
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
        if let Err(e) = presenter.present(&src, self.cfg.scale, size) {
            eprintln!("warning: softbuffer present: {e}");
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

impl<A: App, W: OsWindow> Handler<'_, A, W> {
    /// The result of an ended run: what stopped the window from opening, or the counts and the
    /// window's geometry.
    fn finish(mut self) -> Result<HeadlessResult, String> {
        if let Some(e) = self.error.take() {
            return Err(e);
        }
        self.res.geometry = Some(self.geometry);
        Ok(self.res)
    }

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
    drop(device);
    handler.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Frame, RgbFrame};
    use crate::input::Input;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, TouchPhase};

    #[derive(Default)]
    struct Counter {
        ticks: u32,
        keep: bool,
        texts: Vec<String>,
        /// What `frame` shows: an indexed image of this size.
        screen: Option<(u32, u32)>,
        movie: Option<(u32, u32)>,
        pixels: Vec<u8>,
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
            static PALETTE: [[u8; 3]; 256] = [[0; 3]; 256];
            let (w, h) = self.screen?;
            self.pixels.resize((w * h) as usize, 0);
            Some(Frame { pixels: &self.pixels, w, h, palette: &PALETTE, cursor: None })
        }
        fn movie_frame(&mut self) -> Option<RgbFrame<'_>> {
            let (w, h) = self.movie?;
            self.pixels.resize((w * h * 3) as usize, 0);
            Some(RgbFrame { rgb: &self.pixels, w, h })
        }
    }

    /// A window that records what is asked of it.
    #[derive(Default)]
    struct FakeWindow {
        size: Cell<(u32, u32)>,
        pos: Cell<Option<(i32, i32)>>,
        maximized: Cell<bool>,
        fullscreen: Cell<bool>,
        minimized: Cell<bool>,
        grab_fails: Cell<bool>,
        redraws: Cell<u32>,
        calls: RefCell<Vec<String>>,
    }

    impl OsWindow for FakeWindow {
        fn inner_size(&self) -> PhysicalSize<u32> {
            self.size.get().into()
        }
        fn position(&self) -> Option<(i32, i32)> {
            self.pos.get()
        }
        fn is_maximized(&self) -> bool {
            self.maximized.get()
        }
        fn is_fullscreen(&self) -> bool {
            self.fullscreen.get()
        }
        fn is_minimized(&self) -> bool {
            self.minimized.get()
        }
        fn request_redraw(&self) {
            self.redraws.set(self.redraws.get() + 1);
        }
        fn set_title(&self, title: &str) {
            self.calls.borrow_mut().push(format!("title {title}"));
        }
        fn set_fullscreen(&self, on: bool) {
            self.calls.borrow_mut().push(format!("fullscreen {on}"));
        }
        fn set_grab(&self, on: bool) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("grab {on}"));
            if self.grab_fails.get() { Err("no".into()) } else { Ok(()) }
        }
        fn set_cursor_visible(&self, visible: bool) {
            self.calls.borrow_mut().push(format!("cursor {visible}"));
        }
    }

    type Log = Rc<RefCell<Vec<String>>>;

    struct FakePresenter(Log, bool);

    impl Presents for FakePresenter {
        fn resize(&mut self, w: u32, h: u32) {
            self.0.borrow_mut().push(format!("resize {w}x{h}"));
        }
        fn present(&mut self, src: &Source<'_>, mode: ScaleMode, size: PhysicalSize<u32>) -> Result<(), String> {
            let (w, h) = src.size();
            let kind = if matches!(src, Source::Rgb(_)) { "rgb" } else { "indexed" };
            self.0.borrow_mut().push(format!("{kind} {w}x{h} into {}x{} {mode:?}", size.width, size.height));
            if self.1 { Err("lost".into()) } else { Ok(()) }
        }
    }

    /// Gives the handler a window of `size` and a presenter; returns both to look at.
    // The handler holds an `Arc`, as winit wants; the fake is used on this thread only.
    #[allow(clippy::arc_with_non_send_sync)]
    fn attach(h: &mut Handler<'_, Counter, FakeWindow>, size: (u32, u32), fails: bool) -> (Arc<FakeWindow>, Log) {
        let window = Arc::new(FakeWindow::default());
        window.size.set(size);
        let log = Log::default();
        h.window = Some(window.clone());
        h.presenter = Some(Box::new(FakePresenter(log.clone(), fails)));
        (window, log)
    }

    fn handler(app: &mut Counter, max_ticks: Option<u64>) -> Handler<'_, Counter, FakeWindow> {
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

    fn app_buttons(h: &Handler<'_, Counter, FakeWindow>) -> [bool; 3] {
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

    #[test]
    fn saved_geometry_is_used_only_where_a_monitor_is() {
        let monitors = [((0, 0), (1920, 1080)), ((1920, -100), (1280, 1024))];
        let plain = window_attributes("t", (800, 600), None, &monitors);
        assert_eq!(plain.title, "t");
        assert_eq!(plain.inner_size, Some(LogicalSize::new(800, 600).into()));
        assert_eq!(plain.min_inner_size, Some(LogicalSize::new(320, 240).into()));
        assert_eq!((plain.position, plain.maximized), (None, false));
        let at = |pos, size| {
            let g = WindowGeometry { pos: Some(pos), size, maximized: true };
            window_attributes("t", (800, 600), Some(g), &monitors)
        };
        let saved = at((10, 20), Some((900, 700)));
        assert_eq!(saved.inner_size, Some(PhysicalSize::new(900, 700).into()));
        assert_eq!(saved.position, Some(PhysicalPosition::new(10, 20).into()));
        assert!(saved.maximized);
        assert_eq!(at((0, 0), None).inner_size, Some(LogicalSize::new(800, 600).into()));
        // The first pixel of each monitor counts, the first one past its edges does not.
        for (pos, on) in [
            ((0, 0), true),
            ((1919, 1079), true),
            ((1920, -100), true),
            ((3199, 923), true),
            ((-1, 0), false),
            ((0, -1), false),
            ((1919, 1080), false),
            ((1920, -101), false),
            ((3200, 0), false),
            ((2000, 924), false),
        ] {
            assert_eq!(at(pos, None).position.is_some(), on, "{pos:?}");
        }
    }

    #[test]
    fn softbuffer_is_used_when_asked_or_when_wgpu_fails() {
        let pick = |render, gpu: Result<u8, &str>, cpu: Result<u8, &str>| {
            let mut tried = false;
            let got = choose_presenter(
                render,
                || {
                    tried = true;
                    gpu.map(Box::new).map_err(str::to_owned)
                },
                || cpu.map(Box::new).map_err(str::to_owned),
            );
            (got.map(|b| *b), tried)
        };
        assert_eq!(pick(RenderMode::Auto, Ok(1), Ok(2)), (Ok(1), true));
        assert_eq!(pick(RenderMode::Auto, Err("no adapter"), Ok(2)), (Ok(2), true));
        assert_eq!(pick(RenderMode::Cpu, Ok(1), Ok(2)), (Ok(2), false));
        assert_eq!(pick(RenderMode::Auto, Err("a"), Err("b")), (Err("b".to_owned()), true));
    }

    #[test]
    fn geometry_is_remembered_only_for_a_normal_window() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        // No window yet: nothing to remember.
        h.on_event(WindowEvent::Moved(PhysicalPosition::new(1, 1)));
        assert_eq!(h.geometry, WindowGeometry::default());
        let (w, _) = attach(&mut h, (640, 480), false);
        w.pos.set(Some((5, 6)));
        h.on_event(WindowEvent::Moved(PhysicalPosition::new(5, 6)));
        let normal = WindowGeometry { pos: Some((5, 6)), size: Some((640, 480)), maximized: false };
        assert_eq!(h.geometry, normal);
        w.size.set((1000, 900));
        w.pos.set(Some((0, 0)));
        for state in [&w.fullscreen, &w.minimized] {
            state.set(true);
            h.track_geometry();
            assert_eq!(h.geometry, normal);
            state.set(false);
        }
        w.maximized.set(true);
        h.track_geometry();
        assert_eq!(h.geometry, WindowGeometry { maximized: true, ..normal });
        w.maximized.set(false);
        // A zero size is not kept, and a platform with no position keeps the old one.
        for size in [(0, 900), (1000, 0)] {
            w.size.set(size);
            w.pos.set(None);
            h.track_geometry();
            assert_eq!(h.geometry, normal, "{size:?}");
        }
        w.size.set((1000, 900));
        h.track_geometry();
        assert_eq!(h.geometry, WindowGeometry { size: Some((1000, 900)), ..normal });
    }

    #[test]
    fn resize_and_unocclude_ask_for_a_redraw() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        let (w, log) = attach(&mut h, (640, 480), false);
        h.on_event(WindowEvent::Resized(PhysicalSize::new(320, 200)));
        assert_eq!(*log.borrow(), ["resize 320x200"]);
        assert_eq!(w.redraws.get(), 1);
        assert_eq!(h.geometry.size, Some((640, 480)), "the window's own size");
        h.on_event(WindowEvent::Occluded(true));
        assert_eq!(w.redraws.get(), 1);
        h.on_event(WindowEvent::Occluded(false));
        assert_eq!(w.redraws.get(), 2);
    }

    #[test]
    fn window_changes_reach_the_window_once() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        let (w, _) = attach(&mut h, (640, 480), false);
        h.win.set_fullscreen(true);
        h.win.set_grab(true);
        h.win.set_cursor_hidden(true);
        assert!(h.tick());
        assert_eq!(*w.calls.borrow(), ["title test", "fullscreen true", "grab true", "cursor false"]);
        assert_eq!(w.redraws.get(), 1);
        w.calls.borrow_mut().clear();
        h.tick();
        assert!(w.calls.borrow().is_empty());
        // A refused grab is only a warning.
        w.grab_fails.set(true);
        h.win.set_grab(false);
        assert!(h.tick());
        assert_eq!(*w.calls.borrow(), ["grab false"]);
    }

    #[test]
    fn present_draws_the_movie_or_the_screen() {
        let mut app = Counter { keep: true, screen: Some((320, 200)), ..Default::default() };
        let mut h = handler(&mut app, None);
        let (_, log) = attach(&mut h, (640, 480), false);
        h.on_event(WindowEvent::RedrawRequested);
        assert_eq!(*log.borrow(), ["indexed 320x200 into 640x480 Fit"]);
        assert_eq!((h.res.frames_rendered, h.src_size), (1, (320, 200)));
        assert_eq!(h.vp, viewport(320, 200, 640, 480, ScaleMode::Fit));
        // A movie goes first; it does not move the game's mouse bounds.
        h.app.movie = Some((64, 48));
        h.present();
        assert_eq!(log.borrow()[1], "rgb 64x48 into 640x480 Fit");
        assert_eq!((h.res.frames_rendered, h.src_size), (2, (64, 48)));
        h.tracker.push_mouse_move(1000, 1000);
        h.tick();
        assert_eq!(h.app.last.as_ref().unwrap().mouse, (319, 199));
        h.app.movie = None;
        h.app.screen = None;
        h.present();
        assert_eq!(h.res.frames_rendered, 2);
        assert_eq!(log.borrow().len(), 2);
    }

    #[test]
    fn nothing_is_drawn_into_a_hidden_window() {
        let mut app = Counter { keep: true, screen: Some((320, 200)), ..Default::default() };
        let mut h = handler(&mut app, None);
        let (w, log) = attach(&mut h, (640, 480), false);
        for size in [(0, 480), (640, 0)] {
            w.size.set(size);
            h.present();
        }
        w.size.set((640, 480));
        w.minimized.set(true);
        h.present();
        w.minimized.set(false);
        h.on_event(WindowEvent::Occluded(true));
        h.present();
        assert!(log.borrow().is_empty());
        assert_eq!(h.res.frames_rendered, 0);
    }

    #[test]
    fn a_present_error_is_not_fatal() {
        let mut app = Counter { keep: true, screen: Some((2, 2)), ..Default::default() };
        let mut h = handler(&mut app, None);
        let (_, log) = attach(&mut h, (4, 4), true);
        h.present();
        h.present();
        assert_eq!(log.borrow().len(), 2);
        assert_eq!(h.res.frames_rendered, 2);
    }

    #[test]
    fn the_result_carries_the_geometry_or_the_error() {
        let mut app = Counter { keep: true, ..Default::default() };
        let mut h = handler(&mut app, None);
        h.tick();
        h.geometry.size = Some((5, 6));
        let res = h.finish().unwrap();
        assert_eq!((res.ticks, res.geometry.unwrap().size), (1, Some((5, 6))));
        let mut h = handler(&mut app, None);
        h.error = Some("no window".into());
        assert_eq!(h.finish(), Err("no window".to_owned()));
    }
}
