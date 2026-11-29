//! The windowed backend: a winit event loop driving [`App`] at its fixed tick rate and presenting
//! through wgpu, or softbuffer when no adapter is found (or `RL_RENDER=cpu`).
//!
//! This is glue around the tested pieces ([`crate::present`], [`crate::keymap`], [`crate::gpu`],
//! [`InputTracker`], [`TickPacer::run_due`]); it needs a display, so it has no unit tests.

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
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, Ime, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::window::{CursorGrabMode, Fullscreen, WindowId};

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
}

impl<A: App> Handler<'_, A> {
    fn create_window(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let (w, h) = self.cfg.size;
        let attrs = WinitWindow::default_attributes()
            .with_title(self.win.title())
            .with_inner_size(LogicalSize::new(w, h))
            .with_min_inner_size(LogicalSize::new(320, 240));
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

    fn game_point(&self, x: f64, y: f64) -> (i32, i32) {
        window_to_game(x, y, self.vp, self.src_size.0, self.src_size.1)
    }

    fn sync_window(&mut self) {
        let Some(window) = &self.window else { return };
        if self.win.title() != self.applied.title {
            window.set_title(self.win.title());
            self.applied.title = self.win.title().to_owned();
        }
        if self.win.is_fullscreen() != self.applied.fullscreen {
            self.applied.fullscreen = self.win.is_fullscreen();
            let mode = self.applied.fullscreen.then(|| Fullscreen::Borderless(window.current_monitor()));
            window.set_fullscreen(mode);
        }
        if self.win.is_grabbed() != self.applied.grab {
            self.applied.grab = self.win.is_grabbed();
            // Only `Confined`: `Locked` (the only mode on macOS) stops `CursorMoved`, freezing the
            // game's mouse.
            let r = if self.applied.grab {
                window.set_cursor_grab(CursorGrabMode::Confined)
            } else {
                window.set_cursor_grab(CursorGrabMode::None)
            };
            if let Err(e) = r {
                eprintln!("warning: cursor grab: {e}");
            }
        }
        if self.win.is_cursor_hidden() != self.applied.cursor_hidden {
            self.applied.cursor_hidden = self.win.is_cursor_hidden();
            window.set_cursor_visible(!self.applied.cursor_hidden);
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
        let at = self.start.elapsed();
        match event {
            WindowEvent::CloseRequested => {
                self.tracker.push_quit();
                self.closing = true;
            }
            WindowEvent::Resized(size) => {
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
                if let PhysicalKey::Code(code) = event.physical_key
                    && let Some(key) = key_from_winit(code)
                {
                    self.tracker.push_key(key, down, event.repeat);
                }
                // While an input method composes, its result arrives as `Ime::Commit` instead.
                if down
                    && !self.ime_composing
                    && let Some(text) = &event.text
                {
                    self.tracker.push_text(&printable(text));
                }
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

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.window.is_none() {
            return;
        }
        // A close request gets one tick (with `Input::quit_requested`) and then ends the loop.
        if self.closing {
            self.tick();
            el.exit();
            return;
        }
        // Several ticks may run here (when presenting waits for vsync, or after a stall); each
        // requests a redraw, and winit merges them into one present. Input events queued before
        // this wakeup reach the first of them only.
        let interval = self.win.tick_interval();
        let mut pacer = self.pacer.clone();
        let keep = pacer.run_due(Instant::now, interval, MAX_CATCH_UP_TICKS, CATCH_UP_BUDGET, || self.tick());
        self.pacer = pacer;
        if !keep {
            el.exit();
            return;
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.pacer.next_deadline()));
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
    let mut handler = Handler {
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
    };
    event_loop.run_app(&mut handler).map_err(|e| e.to_string())?;
    if let Some(e) = handler.error.take() {
        return Err(e);
    }
    drop(device);
    Ok(handler.res)
}
