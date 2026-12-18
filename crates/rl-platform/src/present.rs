//! Backend-independent presentation logic: scaling modes, the letterbox viewport, window-to-game
//! coordinate mapping, and the CPU (softbuffer) blit.
//!
//! The GPU shader (`gpu.rs`) uses the same integer formulas as [`blit_xrgb`], so both paths put the
//! same game pixel on the same window pixel.

use crate::frame::{Frame, RgbFrame, composite_sprite};

/// How the game image is scaled into the window (`RL_SCALE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScaleMode {
    /// Largest whole-number scale that fits, centred with black bars. Falls back to [`Self::Fit`]
    /// when the window is smaller than the game image.
    Integer,
    /// Largest scale that fits with the aspect ratio kept, centred with black bars (the default, as
    /// the first frontend did).
    #[default]
    Fit,
    /// Fills the whole window, ignoring the aspect ratio.
    Stretch,
}

impl ScaleMode {
    /// Parses `integer`, `fit` or `stretch` (case-insensitive).
    pub fn parse(s: &str) -> Option<ScaleMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "integer" | "int" => Some(ScaleMode::Integer),
            "fit" => Some(ScaleMode::Fit),
            "stretch" => Some(ScaleMode::Stretch),
            _ => None,
        }
    }
}

/// Which presenter the windowed backend uses (`RL_RENDER`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderMode {
    /// wgpu when an adapter is found, softbuffer otherwise (`auto` or `gpu`).
    #[default]
    Auto,
    /// Always softbuffer (`cpu`).
    Cpu,
}

impl RenderMode {
    /// Parses `auto`, `gpu` or `cpu` (case-insensitive).
    pub fn parse(s: &str) -> Option<RenderMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "gpu" | "wgpu" => Some(RenderMode::Auto),
            "cpu" | "soft" | "softbuffer" => Some(RenderMode::Cpu),
            _ => None,
        }
    }
}

/// Windowed backend settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowConfig {
    /// Scaling mode (`RL_SCALE`).
    pub scale: ScaleMode,
    /// Presenter choice (`RL_RENDER`).
    pub render: RenderMode,
    /// Initial window inner size in logical pixels.
    pub size: (u32, u32),
    /// Start in borderless full screen (`RL_FULLSCREEN`).
    pub fullscreen: bool,
    /// Where the window was last time (the user config); wins over `size` when set.
    pub geometry: Option<WindowGeometry>,
}

impl Default for WindowConfig {
    fn default() -> WindowConfig {
        WindowConfig {
            scale: ScaleMode::default(),
            render: RenderMode::default(),
            size: (800, 600),
            fullscreen: false,
            geometry: None,
        }
    }
}

/// The window's size, position and maximized state, kept in the user config between runs.
///
/// `size` and `pos` are physical pixels: the inner size and the outer top-left corner of the window
/// when it was neither maximized nor full screen (what it returns to when un-maximized).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowGeometry {
    pub size: Option<(u32, u32)>,
    pub pos: Option<(i32, i32)>,
    pub maximized: bool,
}

impl WindowGeometry {
    /// Reads `width`, `height`, `x`, `y` and `maximized` lines (`key=value`); anything else, or a
    /// value that does not parse, is ignored. A size needs both `width` and `height`, a position both
    /// `x` and `y`; sizes under 320x240 (the window minimum) are dropped.
    pub fn parse(text: &str) -> WindowGeometry {
        let (mut w, mut h, mut x, mut y) = (None, None, None, None);
        let mut g = WindowGeometry::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "width" => w = v.parse::<u32>().ok(),
                "height" => h = v.parse::<u32>().ok(),
                "x" => x = v.parse::<i32>().ok(),
                "y" => y = v.parse::<i32>().ok(),
                "maximized" => g.maximized = v == "1",
                _ => {}
            }
        }
        g.size = w.zip(h).filter(|&(w, h)| w >= 320 && h >= 240);
        g.pos = x.zip(y);
        g
    }

    pub fn to_text(self) -> String {
        let mut t = String::new();
        if let Some((w, h)) = self.size {
            t += &format!("width={w}\nheight={h}\n");
        }
        if let Some((x, y)) = self.pos {
            t += &format!("x={x}\ny={y}\n");
        }
        t + &format!("maximized={}\n", self.maximized as u8)
    }
}

impl WindowConfig {
    /// Reads `RL_SCALE`, `RL_RENDER` and `RL_FULLSCREEN`; unknown values warn and keep the default.
    pub fn from_env() -> WindowConfig {
        Self::from_vars(|k| std::env::var(k).ok())
    }

    fn from_vars(get: impl Fn(&str) -> Option<String>) -> WindowConfig {
        let mut cfg = WindowConfig::default();
        if let Some(v) = get("RL_SCALE") {
            match ScaleMode::parse(&v) {
                Some(m) => cfg.scale = m,
                None => eprintln!("warning: RL_SCALE={v:?} is not integer|fit|stretch; using fit"),
            }
        }
        if let Some(v) = get("RL_RENDER") {
            match RenderMode::parse(&v) {
                Some(m) => cfg.render = m,
                None => eprintln!("warning: RL_RENDER={v:?} is not auto|gpu|cpu; using auto"),
            }
        }
        cfg.fullscreen = get("RL_FULLSCREEN").is_some_and(|v| !matches!(v.trim(), "" | "0"));
        cfg
    }
}

/// An integer rectangle in window pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width (at least 1 when the window is not empty).
    pub w: u32,
    /// Height (at least 1 when the window is not empty).
    pub h: u32,
}

/// Where a `src_w x src_h` image lands in a `dst_w x dst_h` window under `mode`.
pub fn viewport(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32, mode: ScaleMode) -> Rect {
    let (sw, sh) = (u64::from(src_w.max(1)), u64::from(src_h.max(1)));
    let (dw, dh) = (u64::from(dst_w), u64::from(dst_h));
    if dw == 0 || dh == 0 {
        return Rect::default();
    }
    let (w, h) = match mode {
        ScaleMode::Stretch => (dw, dh),
        ScaleMode::Integer if dw >= sw && dh >= sh => {
            let k = (dw / sw).min(dh / sh);
            (sw * k, sh * k)
        }
        ScaleMode::Integer | ScaleMode::Fit => {
            if dw * sh <= dh * sw {
                (dw, ((sh * dw + sw / 2) / sw).clamp(1, dh))
            } else {
                (((sw * dh + sh / 2) / sh).clamp(1, dw), dh)
            }
        }
    };
    Rect { x: ((dw - w) / 2) as u32, y: ((dh - h) / 2) as u32, w: w as u32, h: h as u32 }
}

/// Maps a window position in physical pixels to game pixels (not clamped; [`crate::InputTracker`]
/// clamps).
pub fn window_to_game(px: f64, py: f64, vp: Rect, src_w: u32, src_h: u32) -> (i32, i32) {
    if vp.w == 0 || vp.h == 0 {
        return (0, 0);
    }
    // Whole window pixels, as the blit and the shader address them.
    let gx = ((px.floor() - f64::from(vp.x)) * f64::from(src_w) / f64::from(vp.w)).floor();
    let gy = ((py.floor() - f64::from(vp.y)) * f64::from(src_h) / f64::from(vp.h)).floor();
    (gx.clamp(i32::MIN as f64, i32::MAX as f64) as i32, gy.clamp(i32::MIN as f64, i32::MAX as f64) as i32)
}

/// Source column (or row) for window column `d` inside a viewport span starting at `start` of
/// length `len`: `(d - start) * src / len`. Shared with the WGSL shader.
#[inline]
pub fn src_coord(d: u32, start: u32, len: u32, src: u32) -> u32 {
    ((u64::from(d - start) * u64::from(src)) / u64::from(len.max(1))) as u32
}

/// What the app wants shown this frame, in a form both presenters accept.
#[derive(Clone, Copy, Debug)]
pub enum Source<'a> {
    /// The 8-bit indexed game frame.
    Indexed(Frame<'a>),
    /// A 24-bit movie frame.
    Rgb(RgbFrame<'a>),
}

impl Source<'_> {
    /// Image size in game pixels.
    pub fn size(&self) -> (u32, u32) {
        match self {
            Source::Indexed(f) => (f.w, f.h),
            Source::Rgb(f) => (f.w, f.h),
        }
    }

    /// Writes the image as tightly packed RGBA8 into `out` (resized to fit), cursor composited.
    pub fn to_rgba_into(&self, out: &mut Vec<u8>) {
        let (w, h) = self.size();
        let n = w as usize * h as usize;
        out.clear();
        out.reserve(n * 4);
        match self {
            Source::Indexed(f) => {
                for &idx in f.pixels.iter().take(n) {
                    let [r, g, b] = f.palette[idx as usize];
                    out.extend_from_slice(&[r, g, b, 255]);
                }
                out.resize(n * 4, 0);
                if let Some(cur) = f.cursor {
                    composite_sprite(out, w, h, cur);
                }
            }
            Source::Rgb(f) => {
                for px in f.rgb.as_chunks::<3>().0.iter().take(n) {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
                out.resize(n * 4, 0);
            }
        }
    }
}

/// Scales a `src_w x src_h` RGBA8 image into a `dst_w x dst_h` `0x00RRGGBB` buffer (softbuffer's
/// format) with nearest filtering, black outside `vp`.
pub fn blit_xrgb(rgba: &[u8], src_w: u32, src_h: u32, dst: &mut [u32], dst_w: u32, dst_h: u32, vp: Rect) {
    dst.fill(0);
    if src_w == 0 || src_h == 0 || vp.w == 0 || vp.h == 0 {
        return;
    }
    let cols: Vec<usize> = (vp.x..vp.x + vp.w).map(|x| src_coord(x, vp.x, vp.w, src_w) as usize).collect();
    let y_end = (vp.y + vp.h).min(dst_h);
    let x_end = (vp.x as usize + cols.len()).min(dst_w as usize);
    for y in vp.y..y_end {
        let sy = src_coord(y, vp.y, vp.h, src_h) as usize;
        let src_row = sy * src_w as usize * 4;
        let row = &mut dst[y as usize * dst_w as usize..][vp.x as usize..x_end];
        for (d, &sx) in row.iter_mut().zip(&cols) {
            let o = src_row + sx * 4;
            if let Some(p) = rgba.get(o..o + 3) {
                *d = (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn geometry_round_trips_and_ignores_junk() {
        let g = WindowGeometry { size: Some((1024, 768)), pos: Some((-20, 40)), maximized: true };
        assert_eq!(WindowGeometry::parse(&g.to_text()), g);
        assert_eq!(WindowGeometry::parse(""), WindowGeometry::default());
        let g = WindowGeometry::parse("width=100\nheight=700\nx=5\nfoo\nmaximized=2\n");
        assert_eq!(g, WindowGeometry { size: None, pos: None, maximized: false });
        let g = WindowGeometry::parse("width=640\nheight=480\nx=5\ny=oops\n");
        assert_eq!(g, WindowGeometry { size: Some((640, 480)), pos: None, maximized: false });
        assert_eq!(WindowGeometry { size: None, pos: None, maximized: false }.to_text(), "maximized=0\n");
    }

    use super::*;
    use crate::frame::Sprite;

    #[test]
    fn scale_and_render_modes_parse() {
        assert_eq!(ScaleMode::parse(" Integer "), Some(ScaleMode::Integer));
        assert_eq!(ScaleMode::parse("fit"), Some(ScaleMode::Fit));
        assert_eq!(ScaleMode::parse("STRETCH"), Some(ScaleMode::Stretch));
        assert_eq!(ScaleMode::parse("zoom"), None);
        assert_eq!(RenderMode::parse("cpu"), Some(RenderMode::Cpu));
        assert_eq!(RenderMode::parse("gpu"), Some(RenderMode::Auto));
        assert_eq!(RenderMode::parse("vulkan"), None);
    }

    #[test]
    fn window_config_reads_vars_and_keeps_defaults_on_bad_values() {
        let cfg = WindowConfig::from_vars(|k| match k {
            "RL_SCALE" => Some("integer".into()),
            "RL_RENDER" => Some("cpu".into()),
            "RL_FULLSCREEN" => Some("1".into()),
            _ => None,
        });
        assert_eq!(cfg.scale, ScaleMode::Integer);
        assert_eq!(cfg.render, RenderMode::Cpu);
        assert!(cfg.fullscreen);
        let bad = WindowConfig::from_vars(|k| match k {
            "RL_SCALE" | "RL_RENDER" => Some("bogus".into()),
            "RL_FULLSCREEN" => Some("0".into()),
            _ => None,
        });
        assert_eq!(bad, WindowConfig::default());
        assert_eq!(WindowConfig::from_env().size, (800, 600));
    }

    #[test]
    fn viewport_integer_fit_and_stretch() {
        // 1920x1080 window: integer is 1x (1080/600 = 1.8), fit is 1440x1080.
        assert_eq!(viewport(800, 600, 1920, 1080, ScaleMode::Integer), Rect { x: 560, y: 240, w: 800, h: 600 });
        assert_eq!(viewport(800, 600, 1920, 1080, ScaleMode::Fit), Rect { x: 240, y: 0, w: 1440, h: 1080 });
        assert_eq!(viewport(640, 480, 1920, 1080, ScaleMode::Integer), Rect { x: 320, y: 60, w: 1280, h: 960 });
        assert_eq!(viewport(640, 480, 2560, 1440, ScaleMode::Integer), Rect { x: 320, y: 0, w: 1920, h: 1440 });
        // Taller than wide: bars top and bottom.
        assert_eq!(viewport(800, 600, 800, 1000, ScaleMode::Fit), Rect { x: 0, y: 200, w: 800, h: 600 });
        // Window smaller than the game: integer falls back to fit.
        assert_eq!(viewport(800, 600, 400, 300, ScaleMode::Integer), Rect { x: 0, y: 0, w: 400, h: 300 });
        assert_eq!(viewport(800, 600, 1000, 700, ScaleMode::Stretch), Rect { x: 0, y: 0, w: 1000, h: 700 });
        assert_eq!(viewport(800, 600, 0, 700, ScaleMode::Fit), Rect::default());
        // Never zero-sized for a non-empty window.
        assert_eq!(viewport(800, 600, 1, 1000, ScaleMode::Fit), Rect { x: 0, y: 499, w: 1, h: 1 });
    }

    #[test]
    fn window_to_game_inverts_the_viewport() {
        let vp = viewport(800, 600, 1920, 1080, ScaleMode::Fit);
        assert_eq!(window_to_game(240.0, 0.0, vp, 800, 600), (0, 0));
        assert_eq!(window_to_game(1679.9, 1079.9, vp, 800, 600), (799, 599));
        assert_eq!(window_to_game(10.0, 5.0, vp, 800, 600), (-128, 2));
        assert_eq!(window_to_game(1.0, 1.0, Rect::default(), 800, 600), (0, 0));
        // Every window pixel maps back to the source pixel the blit drew there.
        for x in vp.x..vp.x + vp.w {
            let (gx, _) = window_to_game(f64::from(x) + 0.5, 0.0, vp, 800, 600);
            assert_eq!(gx as u32, src_coord(x, vp.x, vp.w, 800));
        }
    }

    #[test]
    fn sources_convert_to_rgba_with_cursor() {
        let mut pal = [[0u8; 3]; 256];
        pal[7] = [1, 2, 3];
        let px = [7u8; 4];
        let cur = [9u8, 9, 9, 255];
        let f = Frame {
            pixels: &px,
            w: 2,
            h: 2,
            palette: &pal,
            cursor: Some(Sprite { rgba: &cur, w: 1, h: 1, x: 1, y: 1 }),
        };
        let src = Source::Indexed(f);
        assert_eq!(src.size(), (2, 2));
        let mut out = Vec::new();
        src.to_rgba_into(&mut out);
        assert_eq!(out, [1, 2, 3, 255, 1, 2, 3, 255, 1, 2, 3, 255, 9, 9, 9, 255]);

        let rgb = [10u8, 20, 30, 40, 50, 60];
        let m = Source::Rgb(RgbFrame { rgb: &rgb, w: 2, h: 1 });
        assert_eq!(m.size(), (2, 1));
        m.to_rgba_into(&mut out);
        assert_eq!(out, [10, 20, 30, 255, 40, 50, 60, 255]);
    }

    #[test]
    fn blit_scales_nearest_and_letterboxes() {
        // 2x1 source: red, blue. Window 6x2, integer scale -> 2x (4x2 at x=1, y=0).
        let rgba = [255, 0, 0, 255, 0, 0, 255, 255];
        let mut dst = vec![0xdead_beef; 6 * 2];
        let vp = viewport(2, 1, 6, 2, ScaleMode::Integer);
        assert_eq!(vp, Rect { x: 1, y: 0, w: 4, h: 2 });
        blit_xrgb(&rgba, 2, 1, &mut dst, 6, 2, vp);
        let (r, b) = (0x00ff_0000, 0x0000_00ff);
        assert_eq!(dst, [0, r, r, b, b, 0, 0, r, r, b, b, 0]);
        // Empty source or viewport: all black.
        blit_xrgb(&rgba, 0, 1, &mut dst, 6, 2, vp);
        assert!(dst.iter().all(|&p| p == 0));
    }
}
