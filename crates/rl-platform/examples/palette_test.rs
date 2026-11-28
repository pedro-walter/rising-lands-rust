//! Windowed backend check: a palette test pattern with a host-drawn cursor.
//!
//! `cargo run -p rl-platform --example palette_test -- [800x600|640x480]`
//!
//! The screen shows 256 blocks (palette index = 16 * row + column), a white 1-pixel frame on the
//! outer edge, and a diagonal ramp. Indices 240..=254 cycle every tick (a palette effect, the pixels
//! do not change). Keys: `F11` switches 800x600 / 640x480, `Alt+Enter` full screen, `G` grab,
//! `V` shows a 24-bit (movie path) gradient instead, `Esc` quits. Key events, typed text (IME) and
//! clicks are printed. `RL_TICKS` / `RL_SECS` close it automatically; `RL_SCALE` and `RL_RENDER`
//! choose the scaling and the presenter.

use rl_platform::{App, Frame, Input, Key, RgbFrame, RunConfig, Sprite, Window, run_with};

const ARROW: [&str; 12] = [
    "X.........",
    "XX........",
    "X#X.......",
    "X##X......",
    "X###X.....",
    "X####X....",
    "X#####X...",
    "X######X..",
    "X###XXXXX.",
    "X#X#X.....",
    "XX.X#X....",
    "X...XX....",
];

struct PaletteTest {
    w: u32,
    h: u32,
    pixels: Vec<u8>,
    palette: [[u8; 3]; 256],
    rgb: Vec<u8>,
    movie: bool,
    arrow: Vec<u8>,
    mouse: (i32, i32),
    tick: u64,
}

impl PaletteTest {
    fn new(w: u32, h: u32) -> PaletteTest {
        let mut palette = [[0u8; 3]; 256];
        for (i, c) in palette.iter_mut().enumerate() {
            let (r, g) = ((i % 16) as u8 * 17, (i / 16) as u8 * 17);
            *c = [r, g, 255 - r / 2 - g / 2];
        }
        palette[255] = [255, 255, 255];
        let arrow = ARROW
            .iter()
            .flat_map(|row| row.bytes())
            .flat_map(|b| match b {
                b'X' => [0, 0, 0, 255],
                b'#' => [255, 255, 255, 255],
                _ => [0, 0, 0, 0],
            })
            .collect();
        let mut t = PaletteTest {
            w: 0,
            h: 0,
            pixels: Vec::new(),
            palette,
            rgb: Vec::new(),
            movie: false,
            arrow,
            mouse: (0, 0),
            tick: 0,
        };
        t.resize(w, h);
        t
    }

    fn resize(&mut self, w: u32, h: u32) {
        (self.w, self.h) = (w, h);
        self.pixels = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| {
                if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                    255
                } else if x * h / w == y || (x * h / w).abs_diff(y) == 1 {
                    // Diagonal ramp through the cycling range.
                    240 + (x * 16 / w) as u8
                } else {
                    ((y * 16 / h) * 16 + x * 16 / w) as u8
                }
            })
            .collect();
        self.rgb = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .flat_map(|(x, y)| [(x * 255 / w) as u8, (y * 255 / h) as u8, 128])
            .collect();
        eprintln!("frame {w}x{h}");
    }
}

impl App for PaletteTest {
    fn tick(&mut self, input: &Input, win: &mut Window) -> bool {
        if self.tick == 0 {
            win.set_title("rl-platform palette test");
            win.set_cursor_hidden(true);
        }
        self.tick += 1;
        self.mouse = input.mouse;
        for ev in &input.key_events {
            eprintln!("key {:?} vk={:?} down={} repeat={}", ev.key, ev.vk, ev.down, ev.repeat);
            if !ev.down || ev.repeat {
                continue;
            }
            match ev.key {
                Some(Key::Escape) => return false,
                Some(Key::F11) if (self.w, self.h) == (800, 600) => self.resize(640, 480),
                Some(Key::F11) => self.resize(800, 600),
                Some(Key::Enter) if input.modifiers.alt => {
                    win.toggle_fullscreen();
                    eprintln!("full screen {}", win.is_fullscreen());
                }
                Some(Key::G) => win.toggle_grab(),
                Some(Key::V) => self.movie = !self.movie,
                Some(Key::Backquote) => eprintln!("console key (Backquote)"),
                _ => {}
            }
        }
        if !input.text.is_empty() {
            eprintln!("text {:?}", input.text);
        }
        for ev in &input.mouse_events {
            eprintln!("mouse {:?} down={} dbl={} at ({}, {})", ev.button, ev.down, ev.double_click, ev.x, ev.y);
        }
        if input.wheel != (0.0, 0.0) {
            eprintln!("wheel {:?}", input.wheel);
        }
        if input.quit_requested {
            eprintln!("close requested after {} ticks", self.tick);
        }
        self.palette[240..255].rotate_left(1);
        true
    }

    fn frame(&mut self) -> Option<Frame<'_>> {
        let (x, y) = self.mouse;
        Some(Frame {
            pixels: &self.pixels,
            w: self.w,
            h: self.h,
            palette: &self.palette,
            cursor: Some(Sprite { rgba: &self.arrow, w: 10, h: 12, x, y }),
        })
    }

    fn movie_frame(&mut self) -> Option<RgbFrame<'_>> {
        self.movie.then_some(RgbFrame { rgb: &self.rgb, w: self.w, h: self.h })
    }
}

fn main() {
    let size = std::env::args().nth(1).unwrap_or_else(|| "800x600".into());
    let (w, h) = match size.as_str() {
        "640x480" => (640, 480),
        "800x600" => (800, 600),
        other => {
            eprintln!("usage: palette_test [800x600|640x480] (got {other:?})");
            std::process::exit(2);
        }
    };
    let mut app = PaletteTest::new(w, h);
    let res = run_with(&mut app, RunConfig::from_env(), None);
    eprintln!("ran {} ticks, presented {} frames", res.ticks, res.frames_rendered);
}
