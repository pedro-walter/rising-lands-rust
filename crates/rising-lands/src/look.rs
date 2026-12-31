//! The look of the game for our own menus and notices (P6-66): its fonts, the wall of its menus and the stone of its
//! bar, read once from the player's own files. Outside a mission our texts stand on the wall ([`Pen::wall`]), as the
//! original's menus do; during one they are carved into a stone panel ([`Pen::panel`], [`Pen::carve`]), and a notice is
//! a strip of that stone. Without the files (or with others than expected) all of it is drawn with the 5x7 font and the
//! flat panel of `overlay`, in the same places.
//!
//! Places are in pixels of the game's frame; what is outside it is left out.

use crate::overlay;
use rl_assets::{Palette, cmp::SpriteArchive, lzs, pie};

/// The files, as the game names them; the palette is the loading picture's.
const FONTS: &str = "C:\\GRAPHICS\\OTHERS.CMP";
const STONE: &str = "C:\\PLATGAME.PIE";
const WALL: &str = "C:\\MENUPRIN.PIE";
const PALETTE: &str = "C:\\CHARGE.LZS";

/// The first sprite of each font: small, medium and large, each plain and in red. A font has a glyph for each code of
/// the code page (1252) from 0x20.
const FONT_AT: [[usize; 2]; 3] = [[1533, 1757], [1981, 2205], [2429, 2653]];
const FONT_GLYPHS: usize = 224;
/// The glyph whose width a space has (as in the game's `text_width`).
const SPACE: usize = 0x4c;
/// No glyph of the game is larger; a file with larger ones has something else there.
const GLYPH_MAX: u16 = 48;
/// The part of the bar's picture that is plain stone: left, top, width, height.
const PLAIN_STONE: [usize; 4] = [298, 549, 170, 48];
/// The pictures' size.
const PICTURE: (usize, usize) = (800, 600);
/// Where the game's own list is on the wall, clear of what moves there: left, top, right, bottom.
const MENU_LIST: [usize; 4] = [262, 232, 522, 452];

const BG: [u8; 4] = [20, 12, 8, 255];
const GOLD: [u8; 4] = [220, 170, 90, 255];
const TEXT: [u8; 4] = [230, 200, 140, 255];
const DIM: [u8; 4] = [120, 90, 50, 255];
const GREY: [u8; 4] = [120, 120, 120, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

/// What a text is, which says its font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// Large, gold.
    Title,
    /// Medium, gold.
    Head,
    /// Small, white: what can be chosen.
    Entry,
    /// The same, for what only explains (smaller in the 5x7 font).
    Note,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Plain,
    /// Red: under the pointer, or selected.
    Chosen,
    /// Less important, or not to be changed.
    Dim,
    /// Without colour: cannot be used.
    Grey,
    /// In this colour: a clan's.
    Tint([u8; 3]),
}

/// The ink of something that is selected or not.
pub fn ink(chosen: bool) -> Ink {
    if chosen { Ink::Chosen } else { Ink::Plain }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn has(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

/// An image, row by row; alpha 0 or 255.
struct Image {
    w: usize,
    h: usize,
    px: Vec<[u8; 4]>,
}

struct Art {
    /// By [`FONT_AT`].
    fonts: [[Vec<Image>; 2]; 3],
    wall: Image,
    stone: Image,
}

impl Art {
    fn read(file: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Art, String> {
        let get = |name: &str| file(name).ok_or(format!("{name} cannot be read"));
        let bad = |name: &'static str| move |e: rl_assets::Error| format!("{name}: {e}");
        // The pictures' own palettes are not what the game shows them with.
        let palette = lzs::parse(&get(PALETTE)?).map_err(bad(PALETTE))?.palette;
        let picture = |name: &'static str, [x, y, w, h]: [usize; 4]| {
            let p = pie::parse(&get(name)?).map_err(bad(name))?;
            if (p.width as usize, p.height as usize) != PICTURE || p.pixels.len() < PICTURE.0 * PICTURE.1 {
                return Err(format!("{name} is not {} x {}", PICTURE.0, PICTURE.1));
            }
            let rows = p.pixels.chunks(PICTURE.0).skip(y).take(h);
            Ok(Image { w, h, px: rows.flat_map(|r| &r[x..x + w]).map(|&i| palette.rgba(i)).collect() })
        };
        let all = SpriteArchive::parse(&get(FONTS)?).map_err(bad(FONTS))?;
        let font = |at: usize| (at..at + FONT_GLYPHS).map(|i| glyph(&all, i, &palette)).collect::<Result<Vec<_>, _>>();
        let pair = |[a, b]: [usize; 2]| Ok::<_, String>([font(a)?, font(b)?]);
        Ok(Art {
            fonts: [pair(FONT_AT[0])?, pair(FONT_AT[1])?, pair(FONT_AT[2])?],
            wall: picture(WALL, [0, 0, PICTURE.0, PICTURE.1])?,
            stone: picture(STONE, PLAIN_STONE)?,
        })
    }
}

fn glyph(all: &SpriteArchive, i: usize, palette: &Palette) -> Result<Image, String> {
    let bad = |why: &str| format!("{FONTS}: sprite {i} is no letter ({why})");
    let s = all.sprites.get(i).ok_or_else(|| bad("missing"))?;
    if s.width == 0 || s.width > GLYPH_MAX || s.height > GLYPH_MAX {
        return Err(bad("size"));
    }
    let b = s.decode().map_err(|e| bad(&e.to_string()))?;
    let px = b.pixels.iter().zip(&b.opaque).map(|(&p, &on)| if on { palette.rgba(p) } else { [0; 4] });
    Ok(Image { w: b.width.into(), h: b.height.into(), px: px.collect() })
}

/// The fonts and pictures, or the 5x7 font in their place.
#[derive(Default)]
pub struct Look {
    art: Option<Art>,
}

impl Look {
    /// Reads the art; `file` gives what a file of the game holds.
    pub fn read(file: impl Fn(&str) -> Option<Vec<u8>>) -> Look {
        let art = Art::read(file).inspect_err(|e| eprintln!("our menus are drawn plainly: {e}"));
        Look { art: art.ok() }
    }

    pub fn has_art(&self) -> bool {
        self.art.is_some()
    }

    /// The glyphs of a font: what is drawn, and what says how far the next letter is (the plain ones, as in the game).
    fn font(&self, face: Face, ink: Ink) -> Option<(&[Image], &[Image])> {
        let size = match face {
            Face::Title => 2,
            Face::Head => 1,
            Face::Entry | Face::Note => 0,
        };
        let [plain, red] = &self.art.as_ref()?.fonts[size];
        Some((if ink == Ink::Chosen { red } else { plain }, plain))
    }

    pub fn width(&self, text: &str, face: Face) -> i32 {
        match self.font(face, Ink::Plain) {
            Some((_, plain)) => text.chars().map(|c| plain[advance(c)].w as i32).sum(),
            None => overlay::text_width(text, plain_scale(face)) as i32,
        }
    }

    /// The height of a line.
    pub fn line(&self, face: Face) -> i32 {
        match face {
            Face::Title => 30,
            Face::Head => 20,
            Face::Entry | Face::Note => 16,
        }
    }

    /// `text` in at most `max` pixels: in a smaller font if it must be, and cut with dots if that is not enough.
    pub fn fit(&self, text: &str, face: Face, max: i32) -> (String, Face) {
        let smaller = [Face::Title, Face::Head, Face::Entry, Face::Note].into_iter().skip_while(|&f| f != face);
        let mut last = face;
        for f in smaller {
            if self.width(text, f) <= max {
                return (text.into(), f);
            }
            last = f;
        }
        let mut cut: Vec<char> = text.chars().collect();
        while cut.pop().is_some() {
            let t = cut.iter().collect::<String>().trim_end().to_string() + "...";
            if self.width(&t, last) <= max {
                return (t, last);
            }
        }
        (String::new(), last)
    }

    /// `text` in lines of at most `max` pixels, of about the same length. A word longer than a line is cut in two.
    pub fn wrap(&self, text: &str, face: Face, max: i32) -> Vec<String> {
        let lines = self.fill(text, face, max);
        let mut best = lines;
        let mut narrower = max - 16;
        while best.len() > 1 && narrower >= max / 2 {
            let tried = self.fill(text, face, narrower);
            if tried.len() > best.len() {
                break;
            }
            best = tried;
            narrower -= 16;
        }
        best
    }

    fn fill(&self, text: &str, face: Face, max: i32) -> Vec<String> {
        let mut lines = vec![String::new()];
        for word in text.split_whitespace() {
            let line = lines.last_mut().unwrap();
            let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if self.width(&longer, face) <= max {
                *line = longer;
                continue;
            }
            if !line.is_empty() {
                lines.push(String::new());
            }
            for c in word.chars() {
                let line = lines.last_mut().unwrap();
                line.push(c);
                if self.width(line, face) > max && line.chars().count() > 1 {
                    line.pop();
                    lines.push(c.into());
                }
            }
        }
        lines
    }
}

/// The glyph of `c`; a question mark's for what the code page has not, none for a space.
fn glyph_of(c: char) -> Option<usize> {
    let code = crate::cp1252(c).filter(|&c| c >= 0x20).unwrap_or(b'?');
    (code != b' ').then_some(code as usize - 0x20)
}

fn advance(c: char) -> usize {
    glyph_of(c).unwrap_or(SPACE)
}

/// A dot of a letter in its ink; red letters are drawn as they are.
fn inked([r, g, b, a]: [u8; 4], ink: Ink) -> [u8; 4] {
    let part = |v: u32, hundredths: u32| (v * hundredths / 100) as u8;
    let [red, green, blue] = [r, g, b].map(u32::from);
    match ink {
        Ink::Plain | Ink::Chosen => [r, g, b, a],
        Ink::Dim => [part(red, 72), part(green, 72), part(blue, 72), a],
        Ink::Grey => {
            let v = part((red * 30 + green * 59 + blue * 11) / 100, 62);
            [v, v, v, a]
        }
        Ink::Tint(c) => {
            let v = red.max(green).max(blue);
            let [r, g, b] = c.map(|part| (u32::from(part) * v / 255) as u8);
            [r, g, b, a]
        }
    }
}

/// The size of the 5x7 font for a face.
fn plain_scale(face: Face) -> usize {
    match face {
        Face::Title => 3,
        Face::Head | Face::Entry => 2,
        Face::Note => 1,
    }
}

/// Its colour.
fn plain_colour(face: Face, ink: Ink) -> [u8; 4] {
    match (face, ink) {
        (_, Ink::Tint([r, g, b])) => [r, g, b, 255],
        (Face::Title, _) | (_, Ink::Chosen) => WHITE,
        (Face::Note, Ink::Dim) => GOLD,
        (_, Ink::Dim) => DIM,
        (_, Ink::Grey) => GREY,
        (_, Ink::Plain) => TEXT,
    }
}

/// Where the title of a screen on the wall is, below the wall's own title.
pub fn wall_top(h: usize) -> i32 {
    (78 + (h as i32 - 480) / 3).max(0)
}

/// The top of the help line of a screen on the wall.
pub fn help_top(h: usize) -> i32 {
    h as i32 - 18
}

/// The width of a gauge, two pixels for each hundredth.
pub const GAUGE_W: i32 = 200;
pub const GAUGE_H: i32 = 14;
/// The width of the strip of a playback.
const STRIP_W: i32 = 480;
/// The width of the game's small map, at the top left, which it leaves free.
const SMALL_MAP: i32 = 130;
/// A gauge has ten of these.
const CELL: i32 = GAUGE_W / 10;

/// Draws on a `w` x `h` RGBA frame.
pub struct Pen<'a> {
    pub look: &'a Look,
    pub rgba: &'a mut [u8],
    pub w: usize,
    pub h: usize,
}

impl Pen<'_> {
    fn put(&mut self, x: i32, y: i32, c: [u8; 4]) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let o = (y as usize * self.w + x as usize) * 4;
            if let Some(px) = self.rgba.get_mut(o..o + 4) {
                px.copy_from_slice(&c);
            }
        }
    }

    pub fn fill(&mut self, r: Rect, c: [u8; 4]) {
        for y in r.y.max(0)..(r.y + r.h).min(self.h as i32) {
            for x in r.x.max(0)..(r.x + r.w).min(self.w as i32) {
                self.put(x, y, c);
            }
        }
    }

    /// Makes what is there darker or lighter by `num` hundredths.
    fn shade(&mut self, r: Rect, num: u32) {
        for y in r.y.max(0)..(r.y + r.h).min(self.h as i32) {
            for x in r.x.max(0)..(r.x + r.w).min(self.w as i32) {
                let o = (y as usize * self.w + x as usize) * 4;
                if let Some(px) = self.rgba.get_mut(o..o + 3) {
                    px.iter_mut().for_each(|v| *v = (u32::from(*v) * num / 100).min(255) as u8);
                }
            }
        }
    }

    pub fn text(&mut self, x: i32, y: i32, text: &str, face: Face, ink: Ink) {
        let look = self.look;
        let Some((drawn, plain)) = look.font(face, ink) else {
            let shown: String = text.chars().map(|c| overlay::letter(c).unwrap_or(' ')).collect();
            // The 5x7 font has no space above its letters.
            let (scale, colour) = (plain_scale(face), plain_colour(face, ink));
            for (i, c) in shown.chars().enumerate() {
                let x = x + (i * 6 * scale) as i32;
                overlay::dots(c, scale, |dx, dy| self.put(x + dx as i32, y + 1 + dy as i32, colour));
            }
            return;
        };
        let mut x = x;
        for c in text.chars() {
            if let Some(g) = glyph_of(c).map(|i| &drawn[i]) {
                for (i, &px) in g.px.iter().enumerate().filter(|(_, p)| p[3] != 0) {
                    self.put(x + (i % g.w) as i32, y + (i / g.w) as i32, inked(px, ink));
                }
            }
            x += plain[advance(c)].w as i32;
        }
    }

    /// Around `cx`.
    pub fn centred(&mut self, cx: i32, y: i32, text: &str, face: Face, ink: Ink) {
        self.text(cx - self.look.width(text, face) / 2, y, text, face, ink);
    }

    /// Up to `x`.
    pub fn right(&mut self, x: i32, y: i32, text: &str, face: Face, ink: Ink) {
        self.text(x - self.look.width(text, face), y, text, face, ink);
    }

    /// Around `cx` in at most `max` pixels ([`Look::fit`]).
    pub fn fitted(&mut self, cx: i32, y: i32, text: &str, face: Face, ink: Ink, max: i32) {
        let (t, f) = self.look.fit(text, face, max);
        // A smaller letter stands in the middle of the line.
        self.centred(cx, y + (self.look.line(face) - self.look.line(f)) / 2, &t, f, ink);
    }

    /// Around `cx`, in as many lines as it takes; the top of what comes after them.
    pub fn lines(&mut self, cx: i32, mut y: i32, text: &str, face: Face, ink: Ink, max: i32) -> i32 {
        for t in self.look.wrap(text, face, max) {
            self.centred(cx, y, &t, face, ink);
            y += self.look.line(face);
        }
        y
    }

    /// The title of a screen.
    pub fn title(&mut self, cx: i32, y: i32, text: &str) {
        self.fitted(cx, y, text, Face::Title, Ink::Plain, self.w.min(600) as i32 - 20);
    }

    /// The menu's wall under a screen: over the list of the game's own menu alone (`menu`), so that what moves on the
    /// wall goes on, else over the whole frame. Without art, a panel from above the title to the frame's end.
    pub fn wall(&mut self, menu: bool) {
        let look = self.look;
        let Some(art) = &look.art else {
            let top = wall_top(self.h) - 14;
            return self.panel(Rect::new(self.w as i32 / 2 - 320, top, 640, self.h as i32 - top));
        };
        let whole = [0, 0, self.w, self.h];
        let [x0, y0, x1, y1] = if menu && (self.w, self.h) == PICTURE { MENU_LIST } else { whole };
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x * art.wall.w / self.w, y * art.wall.h / self.h);
                self.put(x as i32, y as i32, art.wall.px[py * art.wall.w + px]);
            }
        }
    }

    /// The line of help at the foot of the wall.
    pub fn help(&mut self, text: &str) {
        self.centred(self.w as i32 / 2, help_top(self.h), text, Face::Note, Ink::Dim);
    }

    /// A panel of the bar's stone, with its shadow.
    pub fn panel(&mut self, r: Rect) {
        let look = self.look;
        let Some(art) = &look.art else {
            self.fill(r, BG);
            self.fill(Rect { h: 2, ..r }, GOLD);
            self.fill(Rect { y: r.y + r.h - 2, h: 2, ..r }, GOLD);
            return;
        };
        self.shadow(r);
        // Turned over at each seam, so that none shows.
        let turned = |v: i32, n: usize| {
            let v = v as usize % (2 * n);
            if v < n { v } else { 2 * n - 1 - v }
        };
        for y in 0..r.h {
            for x in 0..r.w {
                let (sx, sy) = (turned(x, art.stone.w), turned(y, art.stone.h));
                self.put(r.x + x, r.y + y, art.stone.px[sy * art.stone.w + sx]);
            }
        }
        self.edge(r, [20, 20, 20, 255], [20, 20, 20, 255]);
        let inner = Rect::new(r.x + 1, r.y + 1, r.w - 2, r.h - 2);
        self.edge(inner, [150, 150, 150, 255], [52, 52, 52, 255]);
    }

    /// The shadow of a panel, to its right and below, softer to its edge.
    fn shadow(&mut self, panel: Rect) {
        const SOFT: i32 = 8;
        let (left, right) = (panel.x + SOFT, panel.x + SOFT + panel.w - 1);
        let (top, bottom) = (panel.y + SOFT, panel.y + SOFT + panel.h - 1);
        for y in (top - SOFT).max(0)..=(bottom + SOFT).min(self.h as i32 - 1) {
            for x in (left - SOFT).max(0)..=(right + SOFT).min(self.w as i32 - 1) {
                let away = (left - x).max(x - right).max(top - y).max(y - bottom).max(0);
                let o = (y as usize * self.w + x as usize) * 4;
                // Only over the game's own picture.
                if !panel.has(x, y) && self.rgba.get(o + 3) == Some(&0) {
                    self.rgba[o + 3] = ((SOFT - away) * 18) as u8;
                }
            }
        }
    }

    /// The four sides of a rectangle: the top and left ones, and the others.
    fn edge(&mut self, r: Rect, top: [u8; 4], bottom: [u8; 4]) {
        self.fill(Rect { h: 1, ..r }, top);
        self.fill(Rect { w: 1, ..r }, top);
        self.fill(Rect { y: r.y + r.h - 1, h: 1, ..r }, bottom);
        self.fill(Rect { x: r.x + r.w - 1, w: 1, ..r }, bottom);
    }

    /// Carves a dark place into a panel.
    pub fn carve(&mut self, r: Rect) {
        if !self.look.has_art() {
            return;
        }
        self.shade(r, 45);
        for i in 0..6 {
            let dark = 40 + 10 * i as u32;
            self.shade(Rect::new(r.x + i, r.y + i, r.w - i, 1), dark);
            self.shade(Rect::new(r.x + i, r.y + i + 1, 1, r.h - i - 1), dark);
        }
        self.fill(Rect::new(r.x, r.y + r.h, r.w + 1, 1), [150, 150, 150, 255]);
        self.fill(Rect::new(r.x + r.w, r.y, 1, r.h), [130, 130, 130, 255]);
    }

    /// The line under a text that is typed on the wall.
    pub fn underline(&mut self, x: i32, y: i32, w: i32) {
        self.fill(Rect::new(x, y + 1, w, 1), [30, 18, 10, 255]);
        self.fill(Rect::new(x, y, w, 1), [200, 160, 110, 255]);
    }

    /// A value between the arrows that change it.
    pub fn stepper(&mut self, cx: i32, y: i32, text: &str, ink: Ink) {
        self.centred(cx, y, text, Face::Head, ink);
        if ink != Ink::Dim {
            self.centred(cx - 95, y, "<", Face::Head, Ink::Plain);
            self.centred(cx + 95, y, ">", Face::Head, Ink::Plain);
        }
    }

    /// A gauge of ten cells ([`GAUGE_W`] x [`GAUGE_H`]) with `percent` of it full.
    pub fn gauge(&mut self, x: i32, y: i32, percent: u8, chosen: bool) {
        let full = i32::from(percent.min(100)) * GAUGE_W / 100;
        if !self.look.has_art() {
            self.fill(Rect::new(x, y, GAUGE_W, GAUGE_H), DIM);
            return self.fill(Rect::new(x, y, full, GAUGE_H), if chosen { GOLD } else { TEXT });
        }
        let r = Rect::new(x - 2, y - 2, GAUGE_W + 4, GAUGE_H + 4);
        self.fill(r, [12, 8, 6, 255]);
        self.edge(r, [120, 92, 66, 255], [120, 92, 66, 255]);
        for i in 0..10 {
            let left = i * CELL + 2;
            let w = (CELL - 4).min(full - left);
            if w <= 0 {
                break;
            }
            let cell = Rect::new(x + left, y + 1, w, GAUGE_H - 2);
            self.fill(cell, [132, 166, 218, 255]);
            self.fill(Rect { h: 1, ..cell }, [184, 206, 240, 255]);
            self.fill(Rect { w: 1, ..cell }, [184, 206, 240, 255]);
            self.fill(Rect { y: cell.y + cell.h - 1, h: 1, ..cell }, [78, 104, 156, 255]);
        }
    }

    /// A panel in the middle of the frame with what to type, and the text typed so far: its end, if it is too long.
    pub fn text_box(&mut self, label: &str, typed: &str) {
        let w = (self.w as i32 - 16).min(560);
        let label = self.look.wrap(label, Face::Entry, w - 32);
        let line = self.look.line(Face::Entry);
        let h = 58 + line * label.len() as i32;
        let r = Rect::new((self.w as i32 - w) / 2, (self.h as i32 - h) / 2, w, h);
        self.panel(r);
        for (i, t) in label.iter().enumerate() {
            self.centred(r.x + w / 2, r.y + 10 + i as i32 * line, t, Face::Entry, Ink::Plain);
        }
        let field = Rect::new(r.x + 16, r.y + h - 40, w - 32, 28);
        self.carve(field);
        let mut typed = format!("{typed}_");
        while self.look.width(&typed, Face::Head) > field.w - 16 && typed.len() > 1 {
            typed.remove(0);
        }
        self.text(field.x + 8, field.y + 4, &typed, Face::Head, Ink::Plain);
    }

    /// The strip at the top while a recording plays: `left`, a gauge with `percent` of it full, `right`, and below
    /// them `help`, if there is any.
    pub fn progress(&mut self, left: &str, percent: u8, right: &str, help: Option<&str>) {
        let line = self.look.line(Face::Entry);
        let w = self.w as i32;
        let x = ((w - STRIP_W) / 2).max(SMALL_MAP + 8).min(w - STRIP_W - 8);
        let r = Rect::new(x, 6, STRIP_W, 34 + if help.is_some() { line + 2 } else { 0 });
        self.panel(r);
        self.carve(Rect::new(r.x + 6, r.y + 6, r.w - 12, 22));
        let (y, side) = (r.y + 9, (STRIP_W - GAUGE_W) / 2 - 8);
        self.fitted(r.x + 8 + side / 2, y, left, Face::Entry, Ink::Plain, side - 8);
        self.gauge(r.x + (r.w - GAUGE_W) / 2, y + 1, percent, false);
        self.fitted(r.x + r.w - 8 - side / 2, y, right, Face::Entry, Ink::Plain, side - 8);
        if let Some(t) = help {
            self.fitted(r.x + r.w / 2, r.y + 31, t, Face::Note, Ink::Plain, r.w - 16);
        }
    }

    /// A notice: a strip of the stone at the top, or without it the flat one in the corner.
    pub fn notice(&mut self, text: &str) {
        let w = self.w as i32;
        let lines = self.look.wrap(text, Face::Entry, (w - 60).min(700));
        // A message of the game's can be of any length.
        let lines = &lines[..lines.len().min(8)];
        let line = self.look.line(Face::Entry);
        let wide = lines.iter().map(|t| self.look.width(t, Face::Entry)).max().unwrap_or(0);
        let high = line * lines.len() as i32;
        if !self.look.has_art() {
            self.fill(Rect::new(8, 8, wide + 20, high + 10), BG);
            for (i, t) in lines.iter().enumerate() {
                self.text(18, 13 + i as i32 * line, t, Face::Entry, Ink::Plain);
            }
            return;
        }
        self.panel(Rect::new((w - wide) / 2 - 18, 8, wide + 36, high + 14));
        for (i, t) in lines.iter().enumerate() {
            self.centred(w / 2, 15 + i as i32 * line, t, Face::Entry, Ink::Plain);
        }
    }
}

#[cfg(test)]
#[path = "look_tests.rs"]
pub mod tests;
